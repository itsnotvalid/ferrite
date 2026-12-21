// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite.player

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.view.Surface
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.VideoSize
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import io.ngjames.ferrite.CatalogRepository
import io.ngjames.ferrite.ChannelRecord
import io.ngjames.ferrite.NativeBridge
import io.ngjames.ferrite.StreamRoute

/**
 * Coordinates hybrid playback on Android & Android TV:
 * 1. Primary path: Rust `ferrite-media` demuxer + hardware `MediaCodec` (`Surface`) + `AudioTrack` PI rate sync
 * 2. Automatic circuit-breaker fallback: `androidx.media3.exoplayer.ExoPlayer` for DRM, AES-128/fMP4 HLS, MP4 VOD,
 *    or unsupported hardware profiles, plus automatic multi-line route failover.
 */
@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
class HybridAndroidPlayer(private val context: Context) : FerriteCodecEngine.Listener {

    enum class EngineMode { AUTO_HYBRID, FORCE_RUST, FORCE_EXOPLAYER }

    var onStateChanged: ((PlaybackTelemetry, String?) -> Unit)? = null
    var engineMode: EngineMode = EngineMode.AUTO_HYBRID
    var hdrPreference: String = "auto"

    private val mainHandler = Handler(Looper.getMainLooper())
    private val rustEngine = FerriteCodecEngine(context.applicationContext).also { it.listener = this }
    private var exoPlayer: ExoPlayer? = null

    var currentChannel: ChannelRecord? = null
        private set
    var routes: List<StreamRoute> = emptyList()
        private set
    var activeRouteIdx: Int = 0
        private set
    var selectedAudioTrackIndex: Int = 0
        private set

    private var boundSurface: Surface? = null
    private var activeUrl: String? = null
    private var activeUserAgent: String? = null
    private var activeReferer: String? = null
    private var startupMillisSnapshot: Long? = null

    var isPlaying: Boolean = false
        private set
    var volumeLevel: Float = 1.0f
        set(value) {
            field = value.coerceIn(0f, 1f)
            applyEffectiveVolume()
        }
    var isMuted: Boolean = false
        set(value) {
            field = value
            applyEffectiveVolume()
        }

    private fun applyEffectiveVolume() {
        val vol = if (isMuted) 0f else volumeLevel
        rustEngine.setVolume(vol)
        exoPlayer?.volume = vol
    }

    var telemetry = PlaybackTelemetry()
        private set

    private val watchdogRunnable = Runnable {
        if (telemetry.engineName.startsWith("RUST") && startupMillisSnapshot == null) {
            fallbackToExoPlayer("startup_watchdog_timeout")
        }
    }

    fun attachSurface(surface: Surface?) {
        boundSurface = surface
        exoPlayer?.setVideoSurface(surface)
    }

    fun getAudioTracksJson(): String = rustEngine.getAudioTracksJson()

    fun selectAudioTrack(index: Int): Boolean {
        if (rustEngine.selectAudioTrack(index)) {
            selectedAudioTrackIndex = index
            return true
        }
        return false
    }

    fun playChannel(
        channel: ChannelRecord,
        streamRoutes: List<StreamRoute>,
        overrideUrl: String? = null,
        routeIndex: Int? = null
    ) {
        currentChannel = channel
        routes = streamRoutes
        selectedAudioTrackIndex = 0
        val idx = (routeIndex ?: channel.preferredStreamIdx).coerceIn(0, (streamRoutes.size - 1).coerceAtLeast(0))
        activeRouteIdx = idx

        val targetUrl = overrideUrl ?: streamRoutes.getOrNull(idx)?.url ?: channel.activeUrl
        val ua = streamRoutes.getOrNull(idx)?.userAgent ?: channel.activeUserAgent
        val ref = streamRoutes.getOrNull(idx)?.referer ?: channel.activeReferer
        startUrl(targetUrl, ua, ref)
    }

    fun togglePlayPause() {
        isPlaying = !isPlaying
        rustEngine.setPaused(!isPlaying)
        if (isPlaying) exoPlayer?.play() else exoPlayer?.pause()
    }

    fun stop() {
        mainHandler.removeCallbacks(watchdogRunnable)
        rustEngine.stop()
        exoPlayer?.stop()
        exoPlayer?.release()
        exoPlayer = null
        isPlaying = false
        selectedAudioTrackIndex = 0
        startupMillisSnapshot = null
        telemetry = PlaybackTelemetry()
        onStateChanged?.invoke(telemetry, null)
    }

    private fun startUrl(url: String, userAgent: String?, referer: String?) {
        mainHandler.removeCallbacks(watchdogRunnable)
        rustEngine.stop()
        exoPlayer?.stop()

        val surface = boundSurface ?: return
        activeUrl = url
        activeUserAgent = userAgent
        activeReferer = referer
        startupMillisSnapshot = null
        isPlaying = true

        val probe = NativeBridge.nativeProbeStream(url, null, null)
        val isUdpOrFlv = probe == NativeBridge.ROUTE_RUST_UDP_RTP || probe == NativeBridge.ROUTE_RUST_FLV

        if (engineMode == EngineMode.FORCE_EXOPLAYER && !isUdpOrFlv) {
            launchExoPlayer(url, userAgent, referer, "forced_by_user")
            return
        }

        val lower = url.substringBefore('?').lowercase()
        if (engineMode == EngineMode.AUTO_HYBRID &&
            (lower.endsWith(".mp4") || lower.endsWith(".m4v") || probe == NativeBridge.ROUTE_NATIVE_FALLBACK && lower.endsWith(".mpd"))
        ) {
            launchExoPlayer(url, userAgent, referer, "direct_vod_or_dash")
            return
        }

        val effectiveMode = if (probe == NativeBridge.ROUTE_NATIVE_FALLBACK) {
            NativeBridge.ROUTE_RUST_MPEG_TS
        } else {
            probe
        }

        telemetry = PlaybackTelemetry(engineName = "RUST + HW MEDIACODEC")
        onStateChanged?.invoke(telemetry, null)

        rustEngine.setVolume(if (isMuted) 0f else volumeLevel)
        rustEngine.start(url, effectiveMode, surface, userAgent, referer, hdrPreference = hdrPreference)

        if (engineMode == EngineMode.AUTO_HYBRID && !isUdpOrFlv) {
            mainHandler.postDelayed(watchdogRunnable, 3_500L)
        }
    }

    private fun launchExoPlayer(url: String, userAgent: String?, referer: String?, reason: String?) {
        mainHandler.removeCallbacks(watchdogRunnable)
        rustEngine.stop()

        val startMs = System.currentTimeMillis()
        val headers = HashMap<String, String>()
        if (!referer.isNullOrBlank()) headers["Referer"] = referer

        val httpFactory = DefaultHttpDataSource.Factory()
            .setUserAgent(userAgent?.takeIf { it.isNotBlank() } ?: CatalogRepository.DEFAULT_USER_AGENT)
            .setDefaultRequestProperties(headers)
            .setAllowCrossProtocolRedirects(true)

        val player = (exoPlayer ?: ExoPlayer.Builder(context)
            .setMediaSourceFactory(DefaultMediaSourceFactory(context).setDataSourceFactory(httpFactory))
            .build().also { exoPlayer = it })

        player.volume = if (isMuted) 0f else 1f
        player.setVideoSurface(boundSurface)
        player.addListener(object : Player.Listener {
            override fun onVideoSizeChanged(videoSize: VideoSize) {
                val zapMs = startupMillisSnapshot ?: (System.currentTimeMillis() - startMs).also {
                    startupMillisSnapshot = it
                }
                telemetry = PlaybackTelemetry(
                    engineName = "EXOPLAYER FALLBACK",
                    fallbackReason = reason,
                    videoCodec = "Media3 ExoPlayer",
                    width = videoSize.width,
                    height = videoSize.height,
                    startupMs = zapMs
                )
                onStateChanged?.invoke(telemetry, null)
            }

            override fun onPlayerError(error: PlaybackException) {
                failoverNextLineOrReport(error.localizedMessage ?: "ExoPlayer playback failed")
            }
        })

        telemetry = PlaybackTelemetry(
            engineName = "EXOPLAYER FALLBACK",
            fallbackReason = reason,
            videoCodec = "Media3 ExoPlayer"
        )
        onStateChanged?.invoke(telemetry, null)

        player.setMediaItem(MediaItem.fromUri(url))
        player.prepare()
        player.play()
    }

    private fun fallbackToExoPlayer(reason: String) {
        val url = activeUrl ?: return
        val scheme = url.substringBefore("://").lowercase()
        if ((scheme == "http" || scheme == "https") && engineMode != EngineMode.FORCE_RUST) {
            launchExoPlayer(url, activeUserAgent, activeReferer, reason)
        } else {
            failoverNextLineOrReport("Rust hardware decoder unsupported ($reason)")
        }
    }

    private fun failoverNextLineOrReport(errorMsg: String) {
        val next = activeRouteIdx + 1
        val ch = currentChannel
        if (ch != null && next < routes.size) {
            activeRouteIdx = next
            val r = routes[next]
            startUrl(r.url, r.userAgent, r.referer)
            return
        }
        onStateChanged?.invoke(telemetry, errorMsg)
    }

    override fun onFirstVideoFrame(startupMs: Long) {
        mainHandler.post {
            mainHandler.removeCallbacks(watchdogRunnable)
            startupMillisSnapshot = startupMs
            telemetry = telemetry.copy(startupMs = startupMs)
            onStateChanged?.invoke(telemetry, null)
        }
    }

    override fun onTelemetryUpdated(telemetry: PlaybackTelemetry) {
        mainHandler.post {
            this.telemetry = telemetry.copy(startupMs = startupMillisSnapshot)
            onStateChanged?.invoke(this.telemetry, null)
        }
    }

    override fun onFallbackRequired(reason: String) {
        mainHandler.post { fallbackToExoPlayer(reason) }
    }

    override fun onStreamError(message: String) {
        mainHandler.post {
            val url = activeUrl ?: ""
            if (engineMode == EngineMode.AUTO_HYBRID && (url.startsWith("http://") || url.startsWith("https://"))) {
                fallbackToExoPlayer("network_or_demux_error")
            } else {
                failoverNextLineOrReport(message)
            }
        }
    }
}
