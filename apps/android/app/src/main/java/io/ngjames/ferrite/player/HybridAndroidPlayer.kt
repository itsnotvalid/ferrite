// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite.player

import android.content.Context
import android.os.Build
import android.os.Debug
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Surface
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.VideoSize
import androidx.media3.common.text.CueGroup
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import io.ngjames.ferrite.CatalogRepository
import io.ngjames.ferrite.ChannelRecord
import io.ngjames.ferrite.NativeBridge
import io.ngjames.ferrite.StreamRoute
import java.io.File
import java.util.Locale

private class AndroidSystemTelemetrySampler {
    private var lastWallMs: Long = 0L
    private var lastCpuTicks: Long = 0L
    private var lastCpuPct: Float = 0f

    fun sample(): Triple<Float, Double, Double?> {
        val nowMs = SystemClock.elapsedRealtime()
        var cpuPct = lastCpuPct
        runCatching {
            val stat = File("/proc/self/stat").readText()
            val rparen = stat.lastIndexOf(')')
            if (rparen > 0 && rparen + 2 < stat.length) {
                val fields = stat.substring(rparen + 2).trim().split(Regex("\\s+"))
                if (fields.size > 12) {
                    val ticks = (fields[11].toLongOrNull() ?: 0L) + (fields[12].toLongOrNull() ?: 0L)
                    if (lastWallMs > 0L) {
                        val dtSec = (nowMs - lastWallMs) / 1000.0
                        if (dtSec >= 0.25) {
                            val dCpuSec = ((ticks - lastCpuTicks).coerceAtLeast(0L)) / 100.0
                            cpuPct = ((dCpuSec / dtSec) * 100.0).toFloat().coerceIn(0f, 1600f)
                            lastWallMs = nowMs
                            lastCpuTicks = ticks
                            lastCpuPct = cpuPct
                        }
                    } else {
                        lastWallMs = nowMs
                        lastCpuTicks = ticks
                    }
                }
            }
        }
        val mi = Debug.MemoryInfo()
        Debug.getMemoryInfo(mi)
        val ramMb = mi.totalPss / 1024.0
        val vramMb: Double? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            mi.getMemoryStat("summary.graphics")?.toDoubleOrNull()?.takeIf { it > 0.0 }?.div(1024.0)
        } else null
        return Triple(cpuPct, ramMb, vramMb)
    }
}

/**
 * Coordinates hybrid playback on Android & Android TV:
 * 1. Primary path: Rust `ferrite-media` demuxer + hardware/software `MediaCodec` (`Surface`) + `AudioTrack` PI rate sync
 * 2. Automatic circuit-breaker fallback: `androidx.media3.exoplayer.ExoPlayer` for DRM, AES-128/fMP4 HLS, MP4 VOD,
 *    or unsupported profiles, plus `SmartRouter` latency-probed multi-line & split-proxy failover.
 */
@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
class HybridAndroidPlayer(private val context: Context) : FerriteCodecEngine.Listener {

    enum class EngineMode { AUTO_HYBRID, FORCE_RUST, FORCE_EXOPLAYER }

    var catalogRef: CatalogRepository? = null
    var onStateChanged: ((PlaybackTelemetry, String?) -> Unit)? = null
    var engineMode: EngineMode = EngineMode.AUTO_HYBRID
    var hdrPreference: String = "auto"
    var decodeMode: String = "auto"
    var audioOutputMode: String = "auto"
    var backgroundPlayOffscreen: Boolean = false
    var subtitlesEnabled: Boolean = true
    var subtitleDelayMs: Int = 0
    var ipStackMode: String = "auto"
    var smartRoutingEnabled: Boolean = true
    var proxyMode: String = "off"
    var proxyUrl: String = ""

    private val mainHandler = Handler(Looper.getMainLooper())
    private val probeExecutor = java.util.concurrent.Executors.newFixedThreadPool(2)
    private val rustEngine = FerriteCodecEngine(context.applicationContext).also { it.listener = this }
    private var exoPlayer: ExoPlayer? = null
    private val sysSampler = AndroidSystemTelemetrySampler()

    var currentChannel: ChannelRecord? = null
        private set
    var routes: List<StreamRoute> = emptyList()
        private set
    var activeRouteIdx: Int = 0
        private set
    var selectedAudioTrackIndex: Int = 0
        private set
    var selectedSubtitleTrackIndex: Int = 0
        private set

    private var boundSurface: Surface? = null
    private var activeUrl: String? = null
    private var activeUserAgent: String? = null
    private var activeReferer: String? = null
    private var activeRouteViaProxy: Boolean = false
    private var activeRouteProxyOverride: String? = null
    private var startupMillisSnapshot: Long? = null
    @Volatile private var playGeneration: Long = 0L
    private val triedRouteIndices = HashSet<Int>()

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

    private val liveTelemetryRunnable = object : Runnable {
        override fun run() {
            if (telemetry.engineName == "IDLE") return
            val (cpuPct, ramMb, vramMb) = sysSampler.sample()
            val p = exoPlayer
            if (p != null && telemetry.engineName.startsWith("EXOPLAYER")) {
                val vf = p.videoFormat
                val af = p.audioFormat
                val vCodec = formatMimeName(vf?.sampleMimeType) ?: telemetry.videoCodec
                val w = vf?.width?.takeIf { it > 0 } ?: telemetry.width
                val h = vf?.height?.takeIf { it > 0 } ?: telemetry.height
                val fps = vf?.frameRate?.takeIf { it > 0f } ?: telemetry.fps
                val hdr = when (vf?.colorInfo?.colorTransfer) {
                    C.COLOR_TRANSFER_ST2084 -> "HDR10 (PQ)"
                    C.COLOR_TRANSFER_HLG -> "HLG"
                    else -> if (vf?.sampleMimeType == "video/dolby-vision") "Dolby Vision" else "SDR"
                }
                val depth = if (hdr != "SDR") 10 else 8
                val aCodec = formatMimeName(af?.sampleMimeType)
                val aCh = when (af?.channelCount) {
                    1 -> "1.0"
                    2 -> "2.0"
                    6 -> "5.1"
                    8 -> "7.1"
                    else -> af?.channelCount?.takeIf { it > 0 }?.let { "${it}ch" } ?: ""
                }
                val aRate = af?.sampleRate?.takeIf { it > 0 }?.let { String.format(Locale.US, "%.1f kHz", it / 1000.0) } ?: ""
                val aSummary = listOfNotNull(aCodec, aCh.ifEmpty { null }, aRate.ifEmpty { null })
                    .joinToString(" · ")
                    .ifEmpty { telemetry.audioSummary }
                val bitrateBps = ((vf?.bitrate?.takeIf { it > 0 } ?: 0) + (af?.bitrate?.takeIf { it > 0 } ?: 0)).toDouble()
                val mbps = if (bitrateBps > 0.0) bitrateBps / 1_000_000.0 else telemetry.bitrateMbps
                val bufMs = p.totalBufferedDuration.coerceAtLeast(0L).toDouble()
                val drops = p.videoDecoderCounters?.droppedBufferCount?.toLong() ?: telemetry.droppedFrames
                val rate = if (p.isPlaying) p.playbackParameters.speed else 0f
                telemetry = telemetry.copy(
                    videoCodec = vCodec,
                    width = w,
                    height = h,
                    fps = fps,
                    bitDepth = depth,
                    hdrBadge = hdr,
                    decoderName = "Media3 ExoPlayer (MediaCodec)",
                    audioSummary = aSummary,
                    playbackRate = rate,
                    bufferedMs = bufMs,
                    bitrateMbps = mbps,
                    droppedFrames = drops,
                    cpuPercent = cpuPct,
                    memoryMb = ramMb,
                    vramMb = vramMb
                )
            } else {
                val decName = if (telemetry.decoderName.isEmpty()) {
                    if (decodeMode.equals("software", ignoreCase = true)) "MediaCodec SW" else "MediaCodec HW"
                } else telemetry.decoderName
                telemetry = telemetry.copy(
                    decoderName = decName,
                    cpuPercent = cpuPct,
                    memoryMb = ramMb,
                    vramMb = vramMb
                )
            }
            onStateChanged?.invoke(telemetry, null)
            mainHandler.postDelayed(this, 1000L)
        }
    }

    private fun formatMimeName(mime: String?): String? = when (mime?.lowercase(Locale.US)) {
        "video/avc" -> "H.264 (AVC)"
        "video/hevc" -> "H.265 (HEVC)"
        "video/av01" -> "AV1"
        "video/x-vnd.on2.vp9" -> "VP9"
        "video/dolby-vision" -> "Dolby Vision"
        "video/mpeg2" -> "MPEG-2"
        "audio/mp4a-latm" -> "AAC"
        "audio/ac3" -> "AC-3"
        "audio/eac3" -> "E-AC-3"
        "audio/eac3-joc" -> "E-AC-3 Atmos"
        "audio/ac4" -> "AC-4"
        "audio/mpeg" -> "MP3"
        "audio/flac" -> "FLAC"
        "audio/opus" -> "Opus"
        "audio/vnd.dts" -> "DTS"
        "audio/vnd.dts.hd" -> "DTS-HD"
        "audio/true-hd" -> "TrueHD"
        else -> mime?.substringAfter('/')?.uppercase(Locale.US)
    }

    private fun startLiveTelemetryLoop() {
        mainHandler.removeCallbacks(liveTelemetryRunnable)
        mainHandler.postDelayed(liveTelemetryRunnable, 500L)
    }

    fun attachSurface(surface: Surface?) {
        boundSurface = surface
        rustEngine.updateSurface(surface)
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

    fun getSubtitleTracksJson(): String = rustEngine.getSubtitleTracksJson()

    fun selectSubtitleTrack(index: Int): Boolean {
        subtitlesEnabled = index >= 0
        selectedSubtitleTrackIndex = index
        rustEngine.selectSubtitleTrack(index)
        exoPlayer?.let { p ->
            p.trackSelectionParameters = p.trackSelectionParameters
                .buildUpon()
                .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, !subtitlesEnabled)
                .build()
        }
        if (!subtitlesEnabled) {
            telemetry = telemetry.copy(activeSubtitle = "")
            onStateChanged?.invoke(telemetry, null)
        }
        return true
    }

    fun setSubtitlesActive(enabled: Boolean) {
        selectSubtitleTrack(if (enabled) selectedSubtitleTrackIndex.coerceAtLeast(0) else -1)
    }

    fun updateSubtitleDelay(delayMs: Int) {
        subtitleDelayMs = delayMs
        rustEngine.setSubtitleDelayMs(delayMs)
    }

    fun playChannel(
        channel: ChannelRecord,
        streamRoutes: List<StreamRoute>,
        overrideUrl: String? = null,
        routeIndex: Int? = null
    ) {
        val gen = ++playGeneration
        currentChannel = channel
        routes = streamRoutes
        selectedAudioTrackIndex = 0
        selectedSubtitleTrackIndex = if (subtitlesEnabled) 0 else -1
        triedRouteIndices.clear()

        val idx = (routeIndex ?: channel.preferredStreamIdx).coerceIn(0, (streamRoutes.size - 1).coerceAtLeast(0))
        activeRouteIdx = idx
        activeRouteViaProxy = proxyMode.equals("all", ignoreCase = true) && proxyUrl.isNotBlank()
        activeRouteProxyOverride = null

        val cat = catalogRef
        val shouldProbeSmart = overrideUrl == null &&
            routeIndex == null &&
            smartRoutingEnabled &&
            cat != null &&
            (streamRoutes.size > 1 || (proxyMode.equals("smart", ignoreCase = true) && proxyUrl.isNotBlank()))

        if (shouldProbeSmart && cat != null) {
            probeExecutor.execute {
                val picked = cat.selectSmartRoute(channel.id, idx, 750)
                mainHandler.post {
                    if (gen != playGeneration) return@post
                    val selIdx = (picked?.selectedIndex ?: idx).coerceIn(0, (streamRoutes.size - 1).coerceAtLeast(0))
                    activeRouteIdx = selIdx
                    triedRouteIndices.add(selIdx)
                    activeRouteViaProxy = picked?.viaProxy ?: activeRouteViaProxy
                    activeRouteProxyOverride = picked?.proxyUrl
                    val chosenRoute = streamRoutes.getOrNull(selIdx)
                    val targetUrl = picked?.url ?: chosenRoute?.url ?: channel.activeUrl
                    val ua = chosenRoute?.userAgent ?: channel.activeUserAgent
                    val ref = chosenRoute?.referer ?: channel.activeReferer
                    startUrl(targetUrl, ua, ref)
                }
            }
            return
        }

        triedRouteIndices.add(idx)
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

    fun setPlaying(play: Boolean) {
        if (isPlaying == play) return
        isPlaying = play
        rustEngine.setPaused(!isPlaying)
        if (isPlaying) exoPlayer?.play() else exoPlayer?.pause()
    }

    fun stop() {
        playGeneration++
        mainHandler.removeCallbacks(watchdogRunnable)
        mainHandler.removeCallbacks(liveTelemetryRunnable)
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
        mainHandler.removeCallbacks(liveTelemetryRunnable)
        rustEngine.stop()
        exoPlayer?.stop()

        val surface = boundSurface
        if (surface == null && !backgroundPlayOffscreen) {
            return
        }
        activeUrl = url
        activeUserAgent = userAgent
        activeReferer = referer
        startupMillisSnapshot = null
        isPlaying = true

        val effectiveProxyMode = when {
            activeRouteViaProxy -> "all"
            proxyMode.equals("all", ignoreCase = true) -> "all"
            else -> "off"
        }
        val effectiveProxyUrl = activeRouteProxyOverride?.takeIf { it.isNotBlank() } ?: proxyUrl
        val isLocal = url.startsWith("file://") || url.startsWith("/")
        val exoTransportBlocked = !isLocal && (
            (effectiveProxyMode != "off" && effectiveProxyUrl.isNotBlank()) ||
                ipStackMode.equals("ipv4_only", ignoreCase = true) ||
                ipStackMode.equals("ipv6_only", ignoreCase = true)
            )

        val probe = NativeBridge.nativeProbeStream(url, null, null)
        val isUdpOrFlv = probe == NativeBridge.ROUTE_RUST_UDP_RTP || probe == NativeBridge.ROUTE_RUST_FLV

        if (engineMode == EngineMode.FORCE_EXOPLAYER && !isUdpOrFlv) {
            if (exoTransportBlocked) {
                isPlaying = false
                onStateChanged?.invoke(
                    telemetry,
                    "ExoPlayer cannot enforce the configured proxy or strict IPv4/IPv6 stack; switch Engine to Auto/Rust in Preferences."
                )
                return
            }
            launchExoPlayer(url, userAgent, referer, "forced_by_user")
            return
        }

        val lower = url.substringBefore('?').lowercase()
        if (engineMode == EngineMode.AUTO_HYBRID &&
            !exoTransportBlocked &&
            (lower.endsWith(".mp4") || lower.endsWith(".m4v") || (probe == NativeBridge.ROUTE_NATIVE_FALLBACK && lower.endsWith(".mpd")))
        ) {
            launchExoPlayer(url, userAgent, referer, "direct_vod_or_dash")
            return
        }

        val effectiveMode = if (probe == NativeBridge.ROUTE_NATIVE_FALLBACK) {
            NativeBridge.ROUTE_RUST_MPEG_TS
        } else {
            probe
        }

        val initEngineName = when {
            surface == null -> "RUST + OFFSCREEN AUDIO"
            decodeMode.equals("software", ignoreCase = true) -> "RUST + SW MEDIACODEC"
            else -> "RUST + HW MEDIACODEC"
        }
        telemetry = PlaybackTelemetry(
            engineName = initEngineName,
            decodeBadge = if (decodeMode.equals("software", ignoreCase = true)) "SW" else "HW",
            decoderName = if (decodeMode.equals("software", ignoreCase = true)) "MediaCodec SW" else "MediaCodec HW",
            networkBadge = ipStackMode.uppercase() + if (effectiveProxyMode != "off" && effectiveProxyUrl.isNotBlank()) " · PROXY" else ""
        )
        onStateChanged?.invoke(telemetry, null)
        startLiveTelemetryLoop()

        rustEngine.setVolume(if (isMuted) 0f else volumeLevel)
        rustEngine.start(
            url = url,
            routeMode = effectiveMode,
            surface = surface,
            userAgent = userAgent,
            referer = referer,
            hdrPreference = hdrPreference,
            decodeMode = decodeMode,
            ipStackMode = ipStackMode,
            proxyMode = effectiveProxyMode,
            proxyUrl = effectiveProxyUrl,
            subtitlesEnabled = subtitlesEnabled,
            subtitleDelayMs = subtitleDelayMs,
            audioOutputMode = audioOutputMode
        )

        if (engineMode == EngineMode.AUTO_HYBRID && !isUdpOrFlv && !exoTransportBlocked) {
            mainHandler.postDelayed(watchdogRunnable, 3_800L)
        }
    }

    private fun launchExoPlayer(url: String, userAgent: String?, referer: String?, reason: String?) {
        mainHandler.removeCallbacks(watchdogRunnable)
        rustEngine.stop()
        val gen = playGeneration

        val startMs = System.currentTimeMillis()
        val headers = HashMap<String, String>()
        if (!referer.isNullOrBlank()) headers["Referer"] = referer

        val httpFactory = DefaultHttpDataSource.Factory()
            .setUserAgent(userAgent?.takeIf { it.isNotBlank() } ?: CatalogRepository.DEFAULT_USER_AGENT)
            .setDefaultRequestProperties(headers)
            .setAllowCrossProtocolRedirects(false)

        exoPlayer?.release()
        val player = ExoPlayer.Builder(context)
            .setMediaSourceFactory(DefaultMediaSourceFactory(context).setDataSourceFactory(httpFactory))
            .build()
            .also { exoPlayer = it }

        player.trackSelectionParameters = player.trackSelectionParameters
            .buildUpon()
            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, !subtitlesEnabled)
            .build()
        player.volume = if (isMuted) 0f else volumeLevel
        player.setVideoSurface(boundSurface)
        player.addListener(object : Player.Listener {
            override fun onVideoSizeChanged(videoSize: VideoSize) {
                if (gen != playGeneration) return
                val zapMs = startupMillisSnapshot ?: (System.currentTimeMillis() - startMs).also {
                    startupMillisSnapshot = it
                    reportRouteOutcome(url, true, it)
                }
                telemetry = telemetry.copy(
                    engineName = "EXOPLAYER FALLBACK",
                    fallbackReason = reason,
                    decoderName = "Media3 ExoPlayer (MediaCodec)",
                    width = videoSize.width,
                    height = videoSize.height,
                    startupMs = zapMs
                )
                onStateChanged?.invoke(telemetry, null)
            }

            override fun onCues(cueGroup: CueGroup) {
                if (gen != playGeneration) return
                val text = if (subtitlesEnabled) {
                    cueGroup.cues.mapNotNull { it.text?.toString()?.trim() }
                        .filter { it.isNotEmpty() }
                        .joinToString("\n")
                } else ""
                telemetry = telemetry.copy(activeSubtitle = text)
                onStateChanged?.invoke(telemetry, null)
            }

            override fun onPlayerError(error: PlaybackException) {
                if (gen != playGeneration) return
                failoverNextLineOrReport(error.localizedMessage ?: "ExoPlayer playback failed")
            }
        })

        telemetry = PlaybackTelemetry(
            engineName = "EXOPLAYER FALLBACK",
            fallbackReason = reason,
            videoCodec = "Media3 ExoPlayer",
            decoderName = "Media3 ExoPlayer (MediaCodec)",
            networkBadge = ipStackMode.uppercase()
        )
        onStateChanged?.invoke(telemetry, null)
        startLiveTelemetryLoop()

        player.setMediaItem(MediaItem.fromUri(url))
        player.prepare()
        player.play()
    }

    private fun fallbackToExoPlayer(reason: String) {
        val url = activeUrl ?: return
        val scheme = url.substringBefore("://").lowercase()
        val isLocal = url.startsWith("file://") || url.startsWith("/")
        val effectiveProxyUrl = activeRouteProxyOverride?.takeIf { it.isNotBlank() } ?: proxyUrl
        val proxyActive = (activeRouteViaProxy || proxyMode.equals("all", ignoreCase = true)) && effectiveProxyUrl.isNotBlank()
        val strictIp = ipStackMode.equals("ipv4_only", ignoreCase = true) || ipStackMode.equals("ipv6_only", ignoreCase = true)
        val exoTransportBlocked = !isLocal && (proxyActive || strictIp)

        if ((scheme == "http" || scheme == "https") && engineMode != EngineMode.FORCE_RUST && !exoTransportBlocked) {
            launchExoPlayer(url, activeUserAgent, activeReferer, reason)
        } else {
            val msg = if (exoTransportBlocked) {
                "Rust engine failed ($reason); ExoPlayer fallback skipped to honor proxy / IP stack"
            } else {
                "Rust video decoder unsupported ($reason)"
            }
            failoverNextLineOrReport(msg)
        }
    }

    private fun failoverNextLineOrReport(errorMsg: String) {
        activeUrl?.let { reportRouteOutcome(it, false, 4_000L) }
        val ch = currentChannel
        if (ch != null && routes.size > 1) {
            var candidateIdx = if (smartRoutingEnabled) {
                catalogRef?.selectFailoverRouteIndex(ch.id, activeRouteIdx) ?: -1
            } else -1

            if (candidateIdx !in routes.indices || triedRouteIndices.contains(candidateIdx)) {
                candidateIdx = routes.indices.firstOrNull { !triedRouteIndices.contains(it) } ?: -1
            }

            if (candidateIdx in routes.indices) {
                triedRouteIndices.add(candidateIdx)
                activeRouteIdx = candidateIdx
                val r = routes[candidateIdx]
                startUrl(r.url, r.userAgent, r.referer)
                return
            }
        }
        onStateChanged?.invoke(telemetry, errorMsg)
    }

    private fun reportRouteOutcome(url: String, success: Boolean, latencyMs: Long) {
        val cat = catalogRef ?: return
        val viaProxy = activeRouteViaProxy
        probeExecutor.execute {
            runCatching { cat.reportSmartRoute(url, success, latencyMs, viaProxy) }
        }
    }

    override fun onFirstVideoFrame(startupMs: Long) {
        val gen = playGeneration
        mainHandler.post {
            if (gen != playGeneration || !telemetry.engineName.startsWith("RUST")) return@post
            mainHandler.removeCallbacks(watchdogRunnable)
            startupMillisSnapshot = startupMs
            activeUrl?.let { reportRouteOutcome(it, true, startupMs) }
            telemetry = telemetry.copy(startupMs = startupMs)
            onStateChanged?.invoke(telemetry, null)
        }
    }

    override fun onTelemetryUpdated(telemetry: PlaybackTelemetry) {
        val gen = playGeneration
        mainHandler.post {
            if (gen != playGeneration || !this.telemetry.engineName.startsWith("RUST")) return@post
            val prev = this.telemetry
            this.telemetry = telemetry.copy(
                startupMs = startupMillisSnapshot,
                decoderName = telemetry.decoderName.ifEmpty {
                    if (decodeMode.equals("software", ignoreCase = true)) "MediaCodec SW" else "MediaCodec HW"
                },
                cpuPercent = prev.cpuPercent,
                memoryMb = prev.memoryMb,
                vramMb = prev.vramMb
            )
            onStateChanged?.invoke(this.telemetry, null)
        }
    }

    override fun onFallbackRequired(reason: String) {
        val gen = playGeneration
        mainHandler.post {
            if (gen != playGeneration || !telemetry.engineName.startsWith("RUST")) return@post
            fallbackToExoPlayer(reason)
        }
    }

    override fun onStreamError(message: String) {
        val gen = playGeneration
        mainHandler.post {
            if (gen != playGeneration || !telemetry.engineName.startsWith("RUST")) return@post
            val url = activeUrl ?: ""
            if (engineMode == EngineMode.AUTO_HYBRID && (url.startsWith("http://") || url.startsWith("https://"))) {
                fallbackToExoPlayer("network_or_demux_error")
            } else {
                failoverNextLineOrReport(message)
            }
        }
    }
}
