// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite.player

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaCodecList
import android.media.MediaFormat
import android.media.PlaybackParams
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Process
import android.view.Surface
import io.ngjames.ferrite.CatalogRepository
import io.ngjames.ferrite.NativeBridge
import org.json.JSONArray
import org.json.JSONObject
import java.net.URI
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs

/**
 * Purely local in-memory stream and decoder statistics snapshot (zero user data collection).
 */
data class PlaybackStats(
    val engineName: String = "IDLE",
    val fallbackReason: String? = null,
    val videoCodec: String = "—",
    val incomingVideoCodec: String = "",
    val incomingAudioCodec: String = "",
    val incomingCodec: String = "",
    val playbackFormat: String = "",
    val width: Int = 0,
    val height: Int = 0,
    val fps: Float = 0f,
    val bitDepth: Int = 8,
    val isInterlaced: Boolean = false,
    val hdrBadge: String = "",
    val decodeBadge: String = "HW",
    val decoderName: String = "",
    val networkBadge: String = "",
    val activeSubtitle: String = "",
    val audioSummary: String = "—",
    val playbackRate: Float = 1.0f,
    val positionMs: Long = 0L,
    val durationMs: Long = 0L,
    val availableHlsHeights: List<Int> = emptyList(),
    val activeHlsMaxHeight: Int = 0,
    val bufferedMs: Double = 0.0,
    val bitrateMbps: Double = 0.0,
    val tsPackets: Long = 0L,
    val ccDiscontinuities: Long = 0L,
    val droppedFrames: Long = 0L,
    val cpuPercent: Float = 0f,
    val memoryMb: Double = 0.0,
    val vramMb: Double? = null,
    val startupMs: Long? = null
)

/**
 * Custom Android playback engine powered by `ferrite-media` over zero-GC DirectByteBuffer JNI:
 * - Supports raw HTTP-TS, HLS-TS (with resolution cap & variant discovery), HTTP-FLV, and IPv4/IPv6 `udp://` / `rtp://`
 * - Configures `BT.2020`, `SMPTE ST 2084 PQ`, `ITU-R BT.2100 HLG`, and 25-byte `CTA-861.3` `KEY_HDR_STATIC_INFO`
 * - Supports explicit Hardware / Software `MediaCodec` decoder switching (`auto`, `hardware`, `software`)
 * - Supports off-screen audio-only background continuation (`updateSurface(null)` suspends video decode/render cleanly)
 * - Reports local Incoming Codec & Playback Format statistics for the on-screen Statistics pane
 */
class FerriteCodecEngine(private val appContext: Context) {

    interface Listener {
        fun onFirstVideoFrame(startupMs: Long)
        fun onStatsUpdated(stats: PlaybackStats)
        fun onFallbackRequired(reason: String)
        fun onStreamError(message: String)
    }

    private data class SelectedDecoder(val name: String, val isSoftware: Boolean)

    private data class SubtitleCueRecord(
        val startMs: Long,
        val endMs: Long,
        val text: String
    )

    private data class HlsSubRendition(
        val trackIdx: Int,
        val uri: String,
        val language: String?,
        val name: String
    )

    private class PendingEncodedSample(
        val data: ByteArray,
        val ptsUs: Long,
        val flags: Int
    )

    private class PendingVideoConfig(
        val mime: String,
        val isDolbyVisionMime: Boolean,
        val baseLabel: String,
        val width: Int,
        val height: Int,
        val csd0: ByteArray,
        val csd1: ByteArray?,
        val hdrFormat: Int,
        val colorPrimaries: Int,
        val transferChar: Int,
        val fullRange: Boolean,
        val cta25: ByteArray?
    )

    var listener: Listener? = null

    private val running = AtomicBoolean(false)
    private val paused = AtomicBoolean(false)
    @Volatile private var volume: Float = 1.0f
    @Volatile private var activeHdrPreference: String = "auto"
    @Volatile private var activeDecodeMode: String = "auto"
    @Volatile private var activeHlsMaxHeight: Int = 0
    @Volatile private var discoveredHlsHeights: List<Int> = emptyList()
    @Volatile private var activeDecoderIsSoftware: Boolean = false
    @Volatile private var activeDecoderCodecName: String = ""
    @Volatile private var activeIpStackMode: String = "auto"
    @Volatile private var activeProxyMode: String = "off"
    @Volatile private var activeProxyUrl: String = ""
    @Volatile private var subtitlesEnabled: Boolean = true
    @Volatile private var subtitleDelayMs: Int = 0
    @Volatile private var activeSubtitleTrackIdx: Int = 0
    @Volatile private var directLpcmMode: Boolean = false
    @Volatile private var directPassthroughMode: Boolean = false
    @Volatile private var activeAudioOutputMode: String = "auto"

    @Volatile private var currentSurface: Surface? = null
    @Volatile private var offscreenVideoSuspended: Boolean = false
    @Volatile private var surfaceDirtyForRebind = AtomicBoolean(false)

    private val subtitleCues = ArrayList<SubtitleCueRecord>()
    @Volatile private var hlsSubtitleRenditions: List<HlsSubRendition> = emptyList()
    private val fetchedVttUrls = HashSet<String>()

    private var networkThread: Thread? = null
    @Volatile private var hlsAudioThread: Thread? = null
    private var decoderThread: Thread? = null
    private var multicastLock: WifiManager.MulticastLock? = null

    @Volatile private var sessionHandle: Long = 0L
    private val sessionLock = Any()
    @Volatile private var activeHttpConn: java.net.HttpURLConnection? = null
    @Volatile private var activeAudioHttpConn: java.net.HttpURLConnection? = null
    @Volatile private var latestPlayedPtsUs: Long = Long.MIN_VALUE
    @Volatile private var highestQueuedPtsUs: Long = Long.MIN_VALUE
    @Volatile private var isHlsStream: Boolean = false
    @Volatile private var isVodHlsStream: Boolean = false
    @Volatile private var hlsTargetDurationSec: Double = 2.0
    private var videoCodec: MediaCodec? = null
    private var audioCodec: MediaCodec? = null
    @Volatile private var audioTrack: AudioTrack? = null

    fun start(
        url: String,
        routeMode: Int,
        surface: Surface?,
        userAgent: String? = null,
        referer: String? = null,
        hdrPreference: String = "auto",
        decodeMode: String = "auto",
        hlsMaxHeight: Int = 0,
        ipStackMode: String = "auto",
        proxyMode: String = "off",
        proxyUrl: String = "",
        subtitlesEnabled: Boolean = true,
        subtitleDelayMs: Int = 0,
        targetBufferMs: Double = 550.0,
        audioOutputMode: String = "auto"
    ) {
        stop()
        activeHdrPreference = hdrPreference
        activeDecodeMode = decodeMode.lowercase()
        activeHlsMaxHeight = hlsMaxHeight.coerceAtLeast(0)
        discoveredHlsHeights = emptyList()
        activeDecoderIsSoftware = activeDecodeMode == "software"
        activeDecoderCodecName = ""
        activeIpStackMode = ipStackMode.lowercase()
        activeProxyMode = proxyMode.lowercase()
        activeProxyUrl = proxyUrl
        activeAudioOutputMode = audioOutputMode.lowercase()
        this.subtitlesEnabled = subtitlesEnabled
        this.subtitleDelayMs = subtitleDelayMs
        activeSubtitleTrackIdx = if (subtitlesEnabled) 0 else -1
        currentSurface = surface
        offscreenVideoSuspended = (surface == null)
        surfaceDirtyForRebind.set(false)
        synchronized(subtitleCues) { subtitleCues.clear() }
        hlsSubtitleRenditions = emptyList()
        synchronized(fetchedVttUrls) { fetchedVttUrls.clear() }
        directLpcmMode = false
        directPassthroughMode = false
        latestPlayedPtsUs = Long.MIN_VALUE
        highestQueuedPtsUs = Long.MIN_VALUE
        isHlsStream = (routeMode == NativeBridge.ROUTE_RUST_HLS)
        isVodHlsStream = false
        hlsTargetDurationSec = 2.0

        running.set(true)
        paused.set(false)
        val startNs = System.nanoTime()

        val createdHandle: Long = if (routeMode == NativeBridge.ROUTE_RUST_UDP_RTP) {
            acquireMulticastLockIfNeeded()
            val udpHandle = NativeBridge.nativeSessionStartUdpWithIpStack(url, targetBufferMs, activeIpStackMode)
            if (udpHandle == 0L) {
                running.set(false)
                listener?.onStreamError("Unable to bind UDP/RTP multicast socket ($activeIpStackMode) for $url")
                return
            }
            udpHandle
        } else {
            NativeBridge.nativeSessionCreate(url, targetBufferMs)
        }
        synchronized(sessionLock) {
            sessionHandle = createdHandle
        }
        if (routeMode != NativeBridge.ROUTE_RUST_UDP_RTP) {
            startNetworkFeeder(url, routeMode, userAgent, referer, createdHandle)
        }

        if (!subtitlesEnabled && createdHandle != 0L) {
            synchronized(sessionLock) {
                if (sessionHandle == createdHandle) {
                    NativeBridge.nativeSessionSelectSubtitleTrack(createdHandle, -1)
                }
            }
        }

        decoderThread = Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            runDecodeAndRenderLoop(startNs)
        }, "ferrite-mediacodec").also { it.start() }
    }

    fun updateSurface(newSurface: Surface?) {
        currentSurface = newSurface
        if (newSurface == null) {
            offscreenVideoSuspended = true
        } else {
            offscreenVideoSuspended = false
            surfaceDirtyForRebind.set(true)
        }
    }

    fun getAudioTracksJson(): String = synchronized(sessionLock) {
        val h = sessionHandle
        if (h != 0L) NativeBridge.nativeSessionGetAudioTracksJson(h) else "{\"selectedIndex\":0,\"tracks\":[]}"
    }

    fun selectAudioTrack(index: Int): Boolean = synchronized(sessionLock) {
        val h = sessionHandle
        if (h == 0L || index < 0) return false
        val rc = NativeBridge.nativeSessionSelectAudioTrack(h, index)
        if (rc == 0) {
            try { audioTrack?.flush() } catch (_: Throwable) {}
            true
        } else {
            false
        }
    }

    fun getSubtitleTracksJson(): String = synchronized(sessionLock) {
        val h = sessionHandle
        if (h != 0L) NativeBridge.nativeSessionGetSubtitleTracksJson(h) else "{\"selectedIndex\":-1,\"tracks\":[]}"
    }

    fun selectSubtitleTrack(index: Int): Boolean {
        synchronized(sessionLock) {
            val h = sessionHandle
            if (index < 0) {
                subtitlesEnabled = false
                activeSubtitleTrackIdx = -1
                if (h != 0L) NativeBridge.nativeSessionSelectSubtitleTrack(h, -1)
            } else {
                subtitlesEnabled = true
                activeSubtitleTrackIdx = index
                if (h != 0L) NativeBridge.nativeSessionSelectSubtitleTrack(h, index)
            }
        }
        synchronized(subtitleCues) { subtitleCues.clear() }
        return true
    }

    fun setSubtitlesEnabled(enabled: Boolean) {
        if (enabled) {
            selectSubtitleTrack(activeSubtitleTrackIdx.coerceAtLeast(0))
        } else {
            selectSubtitleTrack(-1)
        }
    }

    fun setSubtitleDelayMs(delayMs: Int) {
        subtitleDelayMs = delayMs
    }

    fun setPaused(isPaused: Boolean) {
        paused.set(isPaused)
        try {
            if (isPaused) audioTrack?.pause() else audioTrack?.play()
        } catch (_: Throwable) {}
    }

    fun setVolume(vol: Float) {
        volume = vol.coerceIn(0f, 1f)
        try {
            audioTrack?.setVolume(volume)
        } catch (_: Throwable) {}
    }

    fun stop() {
        running.set(false)
        paused.set(false)
        val connToClose = activeHttpConn
        activeHttpConn = null
        val audioConnToClose = activeAudioHttpConn
        activeAudioHttpConn = null
        if (connToClose != null) {
            Thread({ try { connToClose.disconnect() } catch (_: Throwable) {} }, "ferrite-conn-close").start()
        }
        if (audioConnToClose != null) {
            Thread({ try { audioConnToClose.disconnect() } catch (_: Throwable) {} }, "ferrite-aud-conn-close").start()
        }
        try {
            audioTrack?.let {
                it.pause()
                it.flush()
                it.stop()
            }
        } catch (_: Throwable) {}
        networkThread?.interrupt()
        hlsAudioThread?.interrupt()
        decoderThread?.interrupt()
        val netT = networkThread
        val audT = hlsAudioThread
        val decT = decoderThread
        try { netT?.join(2_500) } catch (_: InterruptedException) {}
        try { audT?.join(2_500) } catch (_: InterruptedException) {}
        try { decT?.join(2_500) } catch (_: InterruptedException) {}
        val workersStillAlive = (netT?.isAlive == true) || (audT?.isAlive == true) || (decT?.isAlive == true)
        networkThread = null
        hlsAudioThread = null
        decoderThread = null

        releaseMulticastLock()
        directLpcmMode = false
        synchronized(subtitleCues) { subtitleCues.clear() }
        hlsSubtitleRenditions = emptyList()
        synchronized(fetchedVttUrls) { fetchedVttUrls.clear() }

        val oldHandle: Long
        val oldVideo: MediaCodec?
        val oldAudio: MediaCodec?
        val oldTrack: AudioTrack?
        synchronized(sessionLock) {
            oldHandle = sessionHandle
            sessionHandle = 0L
            oldVideo = videoCodec
            videoCodec = null
            oldAudio = audioCodec
            audioCodec = null
            oldTrack = audioTrack
            audioTrack = null
        }
        val releaseSnapshot = {
            try { oldVideo?.run { stop(); release() } } catch (_: Throwable) {}
            try { oldAudio?.run { stop(); release() } } catch (_: Throwable) {}
            try { oldTrack?.run { stop(); release() } } catch (_: Throwable) {}
            if (oldHandle != 0L) {
                NativeBridge.nativeSessionDestroy(oldHandle)
            }
        }
        if (!workersStillAlive) {
            releaseSnapshot()
        } else {
            Thread({
                try { netT?.join(10_000) } catch (_: InterruptedException) {}
                audT?.join()
                try { decT?.join(10_000) } catch (_: InterruptedException) {}
                releaseSnapshot()
            }, "ferrite-teardown-reaper").start()
        }
    }

    private fun startNetworkFeeder(
        urlStr: String,
        routeMode: Int,
        userAgent: String?,
        referer: String?,
        expectedHandle: Long
    ) {
        networkThread = Thread({
            try {
                if (routeMode == NativeBridge.ROUTE_RUST_HLS) {
                    runHlsLoop(urlStr, userAgent, referer, expectedHandle)
                } else {
                    runContinuousHttpPush(urlStr, userAgent, referer, expectedHandle)
                }
            } catch (t: Throwable) {
                if (running.get() && sessionHandle == expectedHandle) {
                    listener?.onStreamError(t.message ?: "Network stream interrupted")
                }
            }
        }, "ferrite-net-ingest").also { it.start() }
    }

    private fun waitForBufferHeadroom(highWaterMs: Double) {
        while (running.get() && !Thread.currentThread().isInterrupted) {
            val hi = highestQueuedPtsUs
            val played = latestPlayedPtsUs
            val aheadMs = if (hi != Long.MIN_VALUE && played != Long.MIN_VALUE) {
                (hi - played) / 1000.0
            } else 0.0
            val overLimit = aheadMs >= highWaterMs || (paused.get() && aheadMs >= 2_500.0)
            if (!overLimit) return
            try {
                Thread.sleep(60)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
                return
            }
        }
    }

    private fun runContinuousHttpPush(
        urlStr: String,
        userAgent: String?,
        referer: String?,
        expectedHandle: Long
    ) {
        val conn = CatalogRepository.openConnectionWithPolicy(
            urlStr = urlStr,
            timeoutMs = 12_000,
            ipStackMode = activeIpStackMode,
            proxyMode = activeProxyMode,
            proxyUrl = activeProxyUrl,
            userAgent = userAgent,
            referer = referer
        )
        activeHttpConn = conn
        try {
            val code = conn.responseCode
            if (code !in 200..299) {
                if (running.get() && sessionHandle == expectedHandle) {
                    listener?.onStreamError("Stream HTTP $code")
                }
                return
            }
            val ct = conn.contentType?.lowercase() ?: ""
            if (ct.contains("mpegurl")) {
                val resolvedUrl = conn.url?.toString() ?: urlStr
                conn.disconnect()
                isHlsStream = true
                runHlsLoop(resolvedUrl, userAgent, referer, expectedHandle)
                return
            }

            val buf = ByteArray(32_768)
            conn.inputStream.use { input ->
                while (running.get() && !Thread.currentThread().isInterrupted && sessionHandle == expectedHandle) {
                    waitForBufferHeadroom(6_000.0)
                    if (!running.get() || Thread.currentThread().isInterrupted || sessionHandle != expectedHandle) break
                    val n = input.read(buf)
                    if (n < 0) break
                    if (n > 0 && sessionHandle == expectedHandle && expectedHandle != 0L) {
                        NativeBridge.nativeSessionPush(expectedHandle, buf, 0, n)
                    }
                }
            }
            if (sessionHandle == expectedHandle && expectedHandle != 0L) {
                NativeBridge.nativeSessionFlush(expectedHandle)
            }
        } finally {
            if (activeHttpConn === conn) activeHttpConn = null
            conn.disconnect()
        }
    }

    private fun runHlsLoop(initialManifestUrl: String, userAgent: String?, referer: String?, expectedHandle: Long) {
        val hlsHandle = NativeBridge.nativeHlsCreate(3)
        if (hlsHandle == 0L) return
        try {
            var manifestUrl = initialManifestUrl
            var fetchedInitMapUri: String? = null
            while (running.get() && !Thread.currentThread().isInterrupted) {
                val pollStartNs = System.nanoTime()
                val (effectiveUrl, rawBytes) = fetchWithFinalUrl(manifestUrl, userAgent, referer)
                if (!running.get() || sessionHandle != expectedHandle || Thread.currentThread().isInterrupted) return
                manifestUrl = effectiveUrl
                val mText = String(rawBytes, Charsets.UTF_8)

                // Discover available HLS variant resolutions on master playlist
                if (discoveredHlsHeights.isEmpty() && mText.contains("#EXT-X-STREAM-INF")) {
                    runCatching {
                        val varsArr = JSONArray(NativeBridge.nativeHlsParseVariantsJson(manifestUrl, mText))
                        val heights = ArrayList<Int>(varsArr.length())
                        for (i in 0 until varsArr.length()) {
                            val hVal = varsArr.getJSONObject(i).optInt("height", 0)
                            if (hVal > 0 && !heights.contains(hVal)) {
                                heights.add(hVal)
                            }
                        }
                        if (heights.isNotEmpty()) {
                            discoveredHlsHeights = heights.sortedDescending()
                        }
                    }
                }

                // Discover `#EXT-X-MEDIA:TYPE=SUBTITLES` renditions on master HLS playlists
                if (hlsSubtitleRenditions.isEmpty() && mText.contains("#EXT-X-MEDIA")) {
                    runCatching {
                        val subArr = JSONArray(NativeBridge.nativeHlsParseSubtitlesJson(manifestUrl, mText))
                        val h = sessionHandle
                        val parsed = ArrayList<HlsSubRendition>(subArr.length())
                        for (i in 0 until subArr.length()) {
                            val o = subArr.getJSONObject(i)
                            val name = o.optString("name", "Subtitles ${i + 1}")
                            val lang = o.optString("language", "").takeIf { it.isNotBlank() }
                            val uri = o.optString("uri", "")
                            if (uri.isNotBlank()) {
                                val trIdx = if (h != 0L) {
                                    NativeBridge.nativeSessionRegisterExternalSubtitle(h, name, lang, "webvtt")
                                } else i
                                parsed.add(HlsSubRendition(trIdx, uri, lang, name))
                            }
                        }
                        if (parsed.isNotEmpty()) {
                            hlsSubtitleRenditions = parsed
                        }
                    }
                }

                val action = JSONObject(
                    NativeBridge.nativeHlsIngestWithOptionsJson(
                        hlsHandle,
                        manifestUrl,
                        mText,
                        0L,
                        activeHlsMaxHeight,
                        activeHdrPreference
                    )
                )
                when (action.optString("kind")) {
                    "variant" -> {
                        val audioUri = action.optString("audioUri", "").takeIf { it.isNotBlank() && it != "null" }
                        if (audioUri != null) {
                            startHlsExternalAudioLoop(audioUri, userAgent, referer, expectedHandle)
                        }
                        manifestUrl = action.getString("uri")
                        continue
                    }
                    "fallback" -> {
                        listener?.onFallbackRequired(action.optString("reason", "hls_fallback"))
                        return
                    }
                    "segments" -> {
                        val targetDur = action.optDouble("targetDuration", 2.0).coerceAtLeast(0.5)
                        val isVod = action.optBoolean("isEndlist")
                        hlsTargetDurationSec = targetDur
                        isVodHlsStream = isVod

                        val initMapUri = action.optString("initMapUri", "").takeIf { it.isNotBlank() && it != "null" }
                        if (initMapUri != null && initMapUri != fetchedInitMapUri) {
                            val hInit = sessionHandle
                            val initBytes = try {
                                fetchWithHeaders(initMapUri, userAgent, referer)
                            } catch (_: Exception) {
                                null
                            }
                            if (!running.get() || Thread.currentThread().isInterrupted ||
                                hInit == 0L || hInit != sessionHandle) return
                            if (initBytes == null || initBytes.isEmpty() ||
                                NativeBridge.nativeSessionSetFmp4Init(hInit, initBytes) != 0) {
                                listener?.onFallbackRequired("fmp4_hls")
                                return
                            }
                            fetchedInitMapUri = initMapUri
                        }
                        val segs = action.optJSONArray("segments")
                        val count = segs?.length() ?: 0
                        val highWaterMs = if (isVod) 10_000.0 else (targetDur * 2_500.0).coerceAtLeast(8_000.0)
                        for (i in 0 until count) {
                            if (!running.get()) return
                            waitForBufferHeadroom(highWaterMs)
                            if (!running.get()) return
                            val seg = segs!!.getJSONObject(i)
                            streamSegmentToSession(
                                urlStr = seg.getString("uri"),
                                discontinuity = seg.optBoolean("discontinuity"),
                                userAgent = userAgent,
                                referer = referer
                            )
                        }
                        if (subtitlesEnabled && hlsSubtitleRenditions.isNotEmpty()) {
                            pollActiveHlsSubtitles(userAgent, referer)
                        }
                        if (isVod) return
                        val elapsedMs = (System.nanoTime() - pollStartNs) / 1_000_000L
                        val minPollPeriodMs = if (count == 0) {
                            (targetDur * 250.0).toLong().coerceIn(350L, 1_000L)
                        } else {
                            (targetDur * 450.0).toLong().coerceIn(450L, 2_000L)
                        }
                        val remainingMs = minPollPeriodMs - elapsedMs
                        if (remainingMs > 50L) {
                            Thread.sleep(remainingMs)
                        }
                    }
                }
            }
        } finally {
            NativeBridge.nativeHlsDestroy(hlsHandle)
        }
    }

    private fun startHlsExternalAudioLoop(audioUrl: String, userAgent: String?, referer: String?, expectedHandle: Long) {
        if (!running.get() || sessionHandle != expectedHandle || Thread.currentThread().isInterrupted) return
        hlsAudioThread?.interrupt()
        val t = Thread({
            fun fallback(reason: String = "hls_external_audio") {
                if (running.get() && sessionHandle == expectedHandle && hlsAudioThread === Thread.currentThread()) {
                    listener?.onFallbackRequired(reason)
                }
            }
            val audioHls = NativeBridge.nativeHlsCreate(3)
            if (audioHls == 0L) return@Thread fallback()
            try {
                var currentAudioUrl = audioUrl
                var fetchedAudioInitMapUri: String? = null
                var consecutiveErrors = 0
                while (running.get() && !Thread.currentThread().isInterrupted && sessionHandle == expectedHandle) {
                    val pollStartNs = System.nanoTime()
                    val mText: String
                    try {
                        val (finalUrl, bodyBytes) = fetchWithFinalUrl(currentAudioUrl, userAgent, referer)
                        currentAudioUrl = finalUrl
                        mText = String(bodyBytes, Charsets.UTF_8)
                        consecutiveErrors = 0
                    } catch (_: InterruptedException) {
                        return@Thread
                    } catch (_: Exception) {
                        consecutiveErrors += 1
                        if (consecutiveErrors >= 4) return@Thread fallback()
                        try { Thread.sleep(400L) } catch (_: InterruptedException) { return@Thread }
                        continue
                    }
                    if (!running.get() || sessionHandle != expectedHandle) return@Thread

                    if (!mText.trimStart('\uFEFF').trimStart().startsWith("#EXTM3U")) return@Thread fallback()
                    val action = JSONObject(
                        NativeBridge.nativeHlsIngestJson(audioHls, currentAudioUrl, mText, 0L)
                    )
                    when (action.optString("kind")) {
                        "fallback" -> return@Thread fallback(action.optString("reason", "hls_external_audio"))
                        "segments" -> {
                            val targetDur = action.optDouble("targetDuration", 2.0).coerceAtLeast(0.5)
                            val isVod = action.optBoolean("isEndlist")
                            val initMapUri = action.optString("initMapUri", "").takeIf { it.isNotBlank() && it != "null" }
                            if (initMapUri != null && initMapUri != fetchedAudioInitMapUri) {
                                val initBytes = try {
                                    fetchWithHeaders(initMapUri, userAgent, referer)
                                } catch (_: Exception) {
                                    null
                                }
                                if (!running.get() || Thread.currentThread().isInterrupted || sessionHandle != expectedHandle) return@Thread
                                if (initBytes == null || initBytes.isEmpty() ||
                                    NativeBridge.nativeSessionSetExternalAudioFmp4Init(expectedHandle, initBytes) != 0) {
                                    return@Thread fallback("fmp4_hls")
                                }
                                fetchedAudioInitMapUri = initMapUri
                            }
                            val segs = action.optJSONArray("segments")
                            val count = segs?.length() ?: 0
                            val highWaterMs = if (isVod) 10_000.0 else (targetDur * 2_500.0).coerceAtLeast(8_000.0)
                            for (i in 0 until count) {
                                if (!running.get() || sessionHandle != expectedHandle) return@Thread
                                waitForBufferHeadroom(highWaterMs)
                                if (!running.get() || sessionHandle != expectedHandle) return@Thread
                                val seg = segs!!.getJSONObject(i)
                                streamExternalAudioSegmentToSession(
                                    expectedHandle = expectedHandle,
                                    urlStr = seg.getString("uri"),
                                    discontinuity = seg.optBoolean("discontinuity"),
                                    userAgent = userAgent,
                                    referer = referer
                                )
                            }
                            if (isVod) return@Thread
                            val elapsedMs = (System.nanoTime() - pollStartNs) / 1_000_000L
                            val minPollPeriodMs = if (count == 0) {
                                (targetDur * 250.0).toLong().coerceIn(350L, 1_000L)
                            } else {
                                (targetDur * 450.0).toLong().coerceIn(450L, 2_000L)
                            }
                            val remainingMs = minPollPeriodMs - elapsedMs
                            if (remainingMs > 50L) {
                                try { Thread.sleep(remainingMs) } catch (_: InterruptedException) { return@Thread }
                            }
                        }
                        else -> return@Thread fallback()
                    }
                }
            } catch (_: Exception) {
                fallback()
            } finally {
                NativeBridge.nativeHlsDestroy(audioHls)
            }
        }, "ferrite-hls-audio")
        hlsAudioThread = t
        t.start()
    }

    private fun streamExternalAudioSegmentToSession(
        expectedHandle: Long,
        urlStr: String,
        discontinuity: Boolean,
        userAgent: String?,
        referer: String?
    ) {
        val conn = CatalogRepository.openConnectionWithPolicy(
            urlStr = urlStr,
            timeoutMs = 15_000,
            ipStackMode = activeIpStackMode,
            proxyMode = activeProxyMode,
            proxyUrl = activeProxyUrl,
            userAgent = userAgent,
            referer = referer
        )
        activeAudioHttpConn = conn
        try {
            val code = conn.responseCode
            check(code in 200..299)
            if (sessionHandle != expectedHandle || !running.get() || Thread.currentThread().isInterrupted) return
            NativeBridge.nativeSessionNotifyExternalAudioSegment(expectedHandle, discontinuity)
            val buf = ByteArray(32 * 1024)
            conn.inputStream.use { input ->
                while (running.get() && !Thread.currentThread().isInterrupted && sessionHandle == expectedHandle) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    if (sessionHandle == expectedHandle) {
                        check(NativeBridge.nativeSessionPushExternalAudio(expectedHandle, buf, 0, n) == 0)
                    }
                }
            }
            if (sessionHandle == expectedHandle && running.get() && !Thread.currentThread().isInterrupted) {
                check(NativeBridge.nativeSessionFlushExternalAudio(expectedHandle) == 0)
            }
        } finally {
            if (activeAudioHttpConn === conn) activeAudioHttpConn = null
            conn.disconnect()
        }
    }

    private fun pollActiveHlsSubtitles(userAgent: String?, referer: String?) {
        val rends = hlsSubtitleRenditions
        if (rends.isEmpty()) return
        val target = rends.firstOrNull { it.trackIdx == activeSubtitleTrackIdx } ?: rends.first()
        runCatching {
            val playlistText = String(fetchWithHeaders(target.uri, userAgent, referer), Charsets.UTF_8)
            val h = sessionHandle
            if (h == 0L) return
            val playedUs = latestPlayedPtsUs
            val pts90k = if (playedUs != Long.MIN_VALUE) (playedUs * 90L / 1000L) else 0L
            if (playlistText.trimStart().startsWith("WEBVTT")) {
                val pushOnce = synchronized(fetchedVttUrls) { fetchedVttUrls.add(target.uri) }
                if (pushOnce) {
                    NativeBridge.nativeSessionPushSubtitleText(h, playlistText, pts90k)
                }
                return
            }
            val baseUri = URI(target.uri)
            val segUris = playlistText.lineSequence()
                .map { it.trim() }
                .filter { it.isNotEmpty() && !it.startsWith("#") }
                .mapNotNull { line -> runCatching { baseUri.resolve(line).toString() }.getOrNull() }
                .toList()
                .takeLast(3)

            for (vttUrl in segUris) {
                val unseen = synchronized(fetchedVttUrls) {
                    if (fetchedVttUrls.size > 240) fetchedVttUrls.clear()
                    fetchedVttUrls.add(vttUrl)
                }
                if (unseen && running.get()) {
                    val vttText = String(fetchWithHeaders(vttUrl, userAgent, referer), Charsets.UTF_8)
                    val curH = sessionHandle
                    if (curH != 0L && vttText.isNotBlank()) {
                        val curPtsUs = latestPlayedPtsUs
                        val curPts90k = if (curPtsUs != Long.MIN_VALUE) (curPtsUs * 90L / 1000L) else 0L
                        NativeBridge.nativeSessionPushSubtitleText(curH, vttText, curPts90k)
                    }
                }
            }
        }
    }

    private fun fetchWithHeaders(urlStr: String, userAgent: String?, referer: String?): ByteArray {
        return fetchWithFinalUrl(urlStr, userAgent, referer).second
    }

    private fun fetchWithFinalUrl(urlStr: String, userAgent: String?, referer: String?): Pair<String, ByteArray> {
        val conn = CatalogRepository.openConnectionWithPolicy(
            urlStr = urlStr,
            timeoutMs = 12_000,
            ipStackMode = activeIpStackMode,
            proxyMode = activeProxyMode,
            proxyUrl = activeProxyUrl,
            userAgent = userAgent,
            referer = referer
        )
        try {
            val code = conn.responseCode
            if (code !in 200..299) throw IllegalStateException("HTTP $code")
            val finalUrl = conn.url?.toString() ?: urlStr
            return finalUrl to conn.inputStream.use { CatalogRepository.readBoundedResponse(it) }
        } finally {
            conn.disconnect()
        }
    }

    private fun streamSegmentToSession(
        urlStr: String,
        discontinuity: Boolean,
        userAgent: String?,
        referer: String?
    ) {
        val conn = CatalogRepository.openConnectionWithPolicy(
            urlStr = urlStr,
            timeoutMs = 15_000,
            ipStackMode = activeIpStackMode,
            proxyMode = activeProxyMode,
            proxyUrl = activeProxyUrl,
            userAgent = userAgent,
            referer = referer
        )
        activeHttpConn = conn
        try {
            val code = conn.responseCode
            if (code !in 200..299) return
            val h0 = sessionHandle
            if (h0 != 0L) {
                NativeBridge.nativeSessionNotifySegment(h0, discontinuity)
            }
            val buf = ByteArray(32 * 1024)
            conn.inputStream.use { input ->
                while (running.get() && !Thread.currentThread().isInterrupted && sessionHandle == h0) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    if (h0 != 0L && sessionHandle == h0) {
                        NativeBridge.nativeSessionPush(h0, buf, 0, n)
                    }
                }
            }
            if (h0 != 0L && sessionHandle == h0) {
                NativeBridge.nativeSessionFlush(h0)
            }
        } finally {
            if (activeHttpConn === conn) activeHttpConn = null
            conn.disconnect()
        }
    }

    private fun runDecodeAndRenderLoop(startNs: Long) {
        var directBuf = ByteBuffer.allocateDirect(2 * 1024 * 1024).order(ByteOrder.LITTLE_ENDIAN)
        val vInfo = MediaCodec.BufferInfo()
        val aInfo = MediaCodec.BufferInfo()
        val pendingVideo = ArrayDeque<PendingEncodedSample>(64)
        val pendingAudio = ArrayDeque<PendingEncodedSample>(128)

        var reportedFirstFrame = false
        var baseMediaPtsUs = Long.MIN_VALUE
        var baseWallNs = 0L
        var highestInputPtsUs = Long.MIN_VALUE
        var currentPlayedPtsUs = Long.MIN_VALUE
        latestPlayedPtsUs = Long.MIN_VALUE
        highestQueuedPtsUs = Long.MIN_VALUE
        var wasPaused = false
        var awaitingKeyframe = false
        var pendingVideoConfig: PendingVideoConfig? = null

        var vCodecLabel = "—"
        var vWidth = 0
        var vHeight = 0
        var vDepth = 8
        var vInterlaced = false
        var vHdrBadge = ""
        var aSummary = "—"
        var activeRate = 1.0f

        var lastStatsNs = System.nanoTime()
        var lastBytes = 0L

        while (running.get() && !Thread.currentThread().isInterrupted) {
            if (paused.get()) {
                wasPaused = true
                Thread.sleep(16)
                continue
            }
            if (wasPaused) {
                wasPaused = false
                if (currentPlayedPtsUs != Long.MIN_VALUE) {
                    baseMediaPtsUs = currentPlayedPtsUs
                    baseWallNs = System.nanoTime()
                }
            }

            val h = sessionHandle
            if (h == 0L) break

            if (surfaceDirtyForRebind.getAndSet(false)) {
                val surf = currentSurface
                if (surf != null && surf.isValid) {
                    val vc = videoCodec
                    if (vc != null) {
                        val reboundOk = try {
                            vc.setOutputSurface(surf)
                            vc.flush()
                            true
                        } catch (_: Throwable) {
                            false
                        }
                        if (!reboundOk) {
                            try { vc.stop(); vc.release() } catch (_: Throwable) {}
                            videoCodec = null
                        }
                    }
                    if (videoCodec == null && pendingVideoConfig != null) {
                        val cfg = pendingVideoConfig!!
                        val label = configureVideoCodecWithFallback(cfg, surf)
                        if (label != null) {
                            vCodecLabel = label
                        }
                    }
                    pendingVideo.clear()
                    awaitingKeyframe = true
                }
            }

            // Drain any previously deferred samples into MediaCodec without dropping frames.
            while (pendingVideo.isNotEmpty()) {
                val head = pendingVideo.first()
                if (!tryQueueEncodedSample(videoCodec, head.data, head.ptsUs, head.flags)) break
                pendingVideo.removeFirst()
            }
            while (pendingAudio.isNotEmpty()) {
                val head = pendingAudio.first()
                if (!tryQueueEncodedSample(audioCodec, head.data, head.ptsUs, head.flags)) break
                pendingAudio.removeFirst()
            }

            var n = 0
            if (pendingVideo.size < 48 && pendingAudio.size < 96) {
                n = NativeBridge.nativeSessionDrainDirect(h, directBuf)
                if (n < -2) {
                    val needed = (-n).coerceAtLeast(4 * 1024 * 1024)
                    directBuf = ByteBuffer.allocateDirect(needed).order(ByteOrder.LITTLE_ENDIAN)
                    continue
                }
            }

            if (n >= 4) {
                when (directBuf.getInt(0)) {
                    NativeBridge.EVENT_VIDEO_FORMAT -> {
                        if (n < 28) continue
                        val codecId = directBuf.getInt(4)
                        vWidth = directBuf.getInt(8)
                        vHeight = directBuf.getInt(12)
                        val flags = directBuf.getInt(16)
                        vDepth = flags and 0xFF
                        vInterlaced = (flags and (1 shl 8)) != 0
                        val fullRange = (flags and (1 shl 9)) != 0
                        val hdrFormat = (flags ushr 12) and 0x0F
                        val dvProfile = (flags ushr 16) and 0xFF
                        val csd0Len = directBuf.getInt(20)
                        val csd1Len = directBuf.getInt(24)
                        if (csd0Len < 0 || csd1Len < 0 || 28L + csd0Len.toLong() + csd1Len.toLong() > n.toLong()) {
                            continue
                        }

                        val csd0 = ByteArray(csd0Len)
                        directBuf.position(28)
                        directBuf.get(csd0)
                        val csd1 = if (csd1Len > 0) ByteArray(csd1Len).also { directBuf.get(it) } else null

                        var colorPrimaries = 2
                        var transferChar = 2
                        var cta25: ByteArray? = null
                        val extPos = 28 + csd0Len + csd1Len
                        if (n >= extPos + 4) {
                            colorPrimaries = directBuf.get(extPos).toInt() and 0xFF
                            transferChar = directBuf.get(extPos + 1).toInt() and 0xFF
                            val hasCta = (directBuf.get(extPos + 3).toInt() and 0xFF) != 0
                            if (hasCta && n >= extPos + 4 + 25) {
                                cta25 = ByteArray(25).also {
                                    directBuf.position(extPos + 4)
                                    directBuf.get(it)
                                }
                            }
                        }

                        val forceSdr = activeHdrPreference == "sdr"
                        val peakNits = if (cta25 != null) {
                            val cll = ((cta25[22].toInt() and 0xFF) shl 8) or (cta25[21].toInt() and 0xFF)
                            val lum = ((cta25[18].toInt() and 0xFF) shl 8) or (cta25[17].toInt() and 0xFF)
                            if (cll > 0) cll else lum
                        } else 0

                        vHdrBadge = if (forceSdr) {
                            if (vDepth > 8) "${vDepth}-bit SDR" else ""
                        } else {
                            when (hdrFormat) {
                                NativeBridge.HDR_FORMAT_DOLBY_VISION ->
                                    if (dvProfile > 0) "Dolby Vision P$dvProfile" else "Dolby Vision"
                                NativeBridge.HDR_FORMAT_HDR10_PLUS ->
                                    if (peakNits > 0) "HDR10+ · $peakNits nits" else "HDR10+"
                                NativeBridge.HDR_FORMAT_HDR10 ->
                                    if (peakNits > 0) "HDR10 · $peakNits nits" else "HDR10"
                                NativeBridge.HDR_FORMAT_HLG -> "HLG · BT.2100"
                                NativeBridge.HDR_FORMAT_HDR_VIVID -> "HDR Vivid"
                                NativeBridge.HDR_FORMAT_SL_HDR -> "SL-HDR"
                                else -> if (vDepth > 8) "${vDepth}-bit SDR" else ""
                            }
                        }

                        var isDvMime = false
                        val (baseLabel, mime) = when (codecId) {
                            NativeBridge.VIDEO_CODEC_AV1 -> "AV1" to MediaFormat.MIMETYPE_VIDEO_AV1
                            NativeBridge.VIDEO_CODEC_HEVC -> {
                                if (!forceSdr &&
                                    hdrFormat == NativeBridge.HDR_FORMAT_DOLBY_VISION &&
                                    findVideoDecoder(MediaFormat.MIMETYPE_VIDEO_DOLBY_VISION, activeDecodeMode) != null
                                ) {
                                    isDvMime = true
                                    "Dolby Vision" to MediaFormat.MIMETYPE_VIDEO_DOLBY_VISION
                                } else {
                                    "HEVC" to MediaFormat.MIMETYPE_VIDEO_HEVC
                                }
                            }
                            else -> "H.264" to MediaFormat.MIMETYPE_VIDEO_AVC
                        }

                        val cfg = PendingVideoConfig(
                            mime = mime,
                            isDolbyVisionMime = isDvMime,
                            baseLabel = baseLabel,
                            width = vWidth,
                            height = vHeight,
                            csd0 = csd0,
                            csd1 = csd1,
                            hdrFormat = if (forceSdr) NativeBridge.HDR_FORMAT_SDR else hdrFormat,
                            colorPrimaries = colorPrimaries,
                            transferChar = transferChar,
                            fullRange = fullRange,
                            cta25 = if (forceSdr) null else cta25
                        )
                        pendingVideoConfig = cfg

                        val surf = currentSurface
                        if (surf != null && surf.isValid && !offscreenVideoSuspended) {
                            val configuredLabel = configureVideoCodecWithFallback(cfg, surf)
                            if (configuredLabel != null) {
                                vCodecLabel = configuredLabel
                                awaitingKeyframe = false
                            } else {
                                listener?.onFallbackRequired("no_${activeDecodeMode}_video_decoder")
                                return
                            }
                        } else {
                            vCodecLabel = "$baseLabel (Off-Screen Audio)"
                        }
                    }

                    NativeBridge.EVENT_VIDEO_SAMPLE -> {
                        if (n < 24) continue
                        val ptsUs = directBuf.getLong(8)
                        val isKey = (directBuf.getInt(16) and 1) != 0
                        val payloadLen = directBuf.getInt(20)
                        if (payloadLen < 0 || 24L + payloadLen.toLong() > n.toLong()) continue
                        if (baseMediaPtsUs == Long.MIN_VALUE) {
                            baseMediaPtsUs = ptsUs
                            baseWallNs = System.nanoTime()
                        }
                        highestInputPtsUs = maxOf(highestInputPtsUs, ptsUs)
                        highestQueuedPtsUs = maxOf(highestQueuedPtsUs, ptsUs)
                        if (offscreenVideoSuspended || currentSurface == null) {
                            currentPlayedPtsUs = maxOf(currentPlayedPtsUs, ptsUs)
                            latestPlayedPtsUs = currentPlayedPtsUs
                            if (!reportedFirstFrame) {
                                reportedFirstFrame = true
                                listener?.onFirstVideoFrame((System.nanoTime() - startNs) / 1_000_000L)
                            }
                        } else {
                            if (awaitingKeyframe && !isKey) {
                                // Wait for IDR/CRA keyframe after surface re-attachment
                            } else {
                                awaitingKeyframe = false
                                val flags = if (isKey) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                                val queued = if (pendingVideo.isEmpty()) {
                                    queueCodecSample(
                                        codec = videoCodec,
                                        directBuf = directBuf,
                                        offset = 24,
                                        length = payloadLen,
                                        ptsUs = ptsUs,
                                        flags = flags
                                    )
                                } else false
                                if (!queued && videoCodec != null) {
                                    val copy = ByteArray(payloadLen)
                                    directBuf.position(24)
                                    directBuf.get(copy)
                                    pendingVideo.addLast(PendingEncodedSample(copy, ptsUs, flags))
                                }
                            }
                        }
                    }

                    NativeBridge.EVENT_AUDIO_FORMAT -> {
                        if (n < 24) continue
                        val codecId = directBuf.getInt(4)
                        val sampleRate = directBuf.getInt(8)
                        val channels = directBuf.getInt(12)
                        val csdLen = directBuf.getInt(20)
                        if (csdLen < 0 || 24L + csdLen.toLong() > n.toLong()) continue
                        val csd = if (csdLen > 0) {
                            ByteArray(csdLen).also {
                                directBuf.position(24)
                                directBuf.get(it)
                            }
                        } else null
                        aSummary = configureAudioPipeline(codecId, sampleRate, channels, csd)
                    }

                    NativeBridge.EVENT_AUDIO_SAMPLE -> {
                        if (n < 24) continue
                        val ptsUs = directBuf.getLong(8)
                        val payloadLen = directBuf.getInt(20)
                        if (payloadLen < 0 || 24L + payloadLen.toLong() > n.toLong()) continue
                        if (baseMediaPtsUs == Long.MIN_VALUE) {
                            baseMediaPtsUs = ptsUs
                            baseWallNs = System.nanoTime()
                        }
                        highestInputPtsUs = maxOf(highestInputPtsUs, ptsUs)
                        highestQueuedPtsUs = maxOf(highestQueuedPtsUs, ptsUs)
                        if ((directLpcmMode || directPassthroughMode) && payloadLen > 0) {
                            val rawSlice = directBuf.duplicate()
                            rawSlice.position(24)
                            rawSlice.limit(24 + payloadLen.coerceAtMost(rawSlice.capacity() - 24))
                            audioTrack?.write(rawSlice, rawSlice.remaining(), AudioTrack.WRITE_BLOCKING)
                            currentPlayedPtsUs = maxOf(currentPlayedPtsUs, ptsUs)
                            latestPlayedPtsUs = currentPlayedPtsUs
                        } else {
                            val queued = if (pendingAudio.isEmpty()) {
                                queueCodecSample(
                                    codec = audioCodec,
                                    directBuf = directBuf,
                                    offset = 24,
                                    length = payloadLen,
                                    ptsUs = ptsUs,
                                    flags = 0
                                )
                            } else false
                            if (!queued && audioCodec != null) {
                                val copy = ByteArray(payloadLen)
                                directBuf.position(24)
                                directBuf.get(copy)
                                pendingAudio.addLast(PendingEncodedSample(copy, ptsUs, 0))
                            }
                        }
                    }

                    NativeBridge.EVENT_FALLBACK -> {
                        if (n < 8) {
                            listener?.onFallbackRequired("native_fallback")
                            return
                        }
                        val reasonLen = directBuf.getInt(4).coerceIn(0, (n - 8).coerceAtLeast(0))
                        val bytes = ByteArray(reasonLen)
                        directBuf.position(8)
                        directBuf.get(bytes)
                        listener?.onFallbackRequired(String(bytes, Charsets.UTF_8))
                        return
                    }

                    NativeBridge.EVENT_SUBTITLE -> {
                        if (n < 28) continue
                        val startUs = directBuf.getLong(8)
                        val endUs = directBuf.getLong(16)
                        val txtLen = directBuf.getInt(24)
                        if (txtLen == 0) {
                            synchronized(subtitleCues) { subtitleCues.clear() }
                        } else if (txtLen > 0 && 28L + txtLen.toLong() <= n.toLong()) {
                            val bytes = ByteArray(txtLen)
                            directBuf.position(28)
                            directBuf.get(bytes)
                            val cueText = String(bytes, Charsets.UTF_8).trim()
                            if (cueText.isNotEmpty()) {
                                val sMs = startUs / 1000L
                                val eMs = (endUs / 1000L).coerceAtLeast(sMs + 1_200L)
                                synchronized(subtitleCues) {
                                    subtitleCues.add(SubtitleCueRecord(sMs, eMs, cueText))
                                    if (subtitleCues.size > 160) {
                                        subtitleCues.subList(0, subtitleCues.size - 120).clear()
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Drain decoded PCM audio into AudioTrack (blocking write paces cleanly without dropping audio)
            audioCodec?.let { ac ->
                while (running.get() && !paused.get()) {
                    val outIdx = try { ac.dequeueOutputBuffer(aInfo, 0) } catch (_: Throwable) { break }
                    if (outIdx >= 0) {
                        val outBuf = ac.getOutputBuffer(outIdx)
                        if (outBuf != null && aInfo.size > 0) {
                            outBuf.position(aInfo.offset)
                            outBuf.limit(aInfo.offset + aInfo.size)
                            audioTrack?.write(outBuf, aInfo.size, AudioTrack.WRITE_BLOCKING)
                            currentPlayedPtsUs = maxOf(currentPlayedPtsUs, aInfo.presentationTimeUs)
                            latestPlayedPtsUs = currentPlayedPtsUs
                        }
                        ac.releaseOutputBuffer(outIdx, false)
                    } else if (outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                        val newFmt = ac.outputFormat
                        ensurePcmAudioTrack(
                            sampleRate = newFmt.getInteger(MediaFormat.KEY_SAMPLE_RATE),
                            channels = newFmt.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                        )
                    } else {
                        break
                    }
                }
            }

            // Drain decoded video frames onto Surface synchronized to live clock (suspended off-screen)
            if (!offscreenVideoSuspended && currentSurface != null) {
                videoCodec?.let { vc ->
                    while (running.get() && !paused.get()) {
                        val outIdx = try { vc.dequeueOutputBuffer(vInfo, 0) } catch (_: Throwable) { break }
                        if (outIdx >= 0) {
                            currentPlayedPtsUs = maxOf(currentPlayedPtsUs, vInfo.presentationTimeUs)
                            latestPlayedPtsUs = currentPlayedPtsUs
                            val nowNs = System.nanoTime()
                            val renderTimestampNs = if (baseMediaPtsUs != Long.MIN_VALUE) {
                                val safeRate = activeRate.coerceAtLeast(0.1f)
                                val deltaMediaNs = ((vInfo.presentationTimeUs - baseMediaPtsUs) * 1000L / safeRate).toLong()
                                val targetNs = baseWallNs + deltaMediaNs
                                // If playback stalled or jumped by > 600ms, re-anchor clock cleanly so frames aren't dumped.
                                if (nowNs - targetNs > 600_000_000L || targetNs - nowNs > 10_000_000_000L) {
                                    baseMediaPtsUs = vInfo.presentationTimeUs
                                    baseWallNs = nowNs
                                    nowNs
                                } else {
                                    // Pace presentation if frame is > 120ms ahead so Surface doesn't overflow/drop.
                                    val aheadNs = targetNs - nowNs
                                    if (aheadNs > 120_000_000L) {
                                        val sleepMs = ((aheadNs - 80_000_000L) / 1_000_000L).coerceAtMost(40L)
                                        if (sleepMs > 0L) Thread.sleep(sleepMs)
                                    }
                                    targetNs.coerceAtLeast(System.nanoTime() - 40_000_000L)
                                }
                            } else {
                                nowNs
                            }
                            try {
                                vc.releaseOutputBuffer(outIdx, renderTimestampNs)
                            } catch (_: Throwable) {
                                break
                            }
                            if (!reportedFirstFrame) {
                                reportedFirstFrame = true
                                listener?.onFirstVideoFrame((System.nanoTime() - startNs) / 1_000_000L)
                            }
                        } else {
                            break
                        }
                    }
                }
            }

            if (n == 0) {
                Thread.sleep(3)
            }

            // 250 ms PI Live-Edge Rate, Subtitle PTS Evaluation & Local Stream Statistics Tick
            val nowNs = System.nanoTime()
            if (nowNs - lastStatsNs >= 250_000_000L) {
                val dtSecs = (nowNs - lastStatsNs) / 1_000_000_000.0
                lastStatsNs = nowNs

                val bufferedMs = if (highestInputPtsUs != Long.MIN_VALUE && currentPlayedPtsUs != Long.MIN_VALUE) {
                    ((highestInputPtsUs - currentPlayedPtsUs) / 1000.0).coerceAtLeast(0.0)
                } else 0.0

                val recRate = when {
                    isVodHlsStream -> 1.0f
                    isHlsStream -> {
                        val lowThresh = (hlsTargetDurationSec * 350.0).coerceAtLeast(600.0)
                        val highThresh = (hlsTargetDurationSec * 3_500.0).coerceAtLeast(14_000.0)
                        when {
                            bufferedMs < lowThresh -> 0.97f
                            bufferedMs > highThresh -> 1.02f
                            else -> 1.00f
                        }
                    }
                    else -> NativeBridge.nativeSessionRecommendedRate(h, bufferedMs, dtSecs)
                }
                if (abs(recRate - activeRate) >= 0.005f) {
                    activeRate = recRate
                    try {
                        audioTrack?.playbackParams = PlaybackParams().setSpeed(activeRate).setPitch(1.0f)
                    } catch (_: Throwable) {}
                }

                val st = JSONObject(NativeBridge.nativeSessionStatsJson(h))
                val fmtObj = runCatching {
                    JSONObject(NativeBridge.nativeSessionFormatStatsJson(h, activeAudioOutputMode))
                }.getOrNull()
                val rxBytes = st.optLong("bytesReceived")
                val deltaBytes = (rxBytes - lastBytes).coerceAtLeast(0L)
                lastBytes = rxBytes
                val mbps = (deltaBytes * 8.0) / (dtSecs * 1_000_000.0)

                val activeSub = if (!subtitlesEnabled || currentPlayedPtsUs == Long.MIN_VALUE) {
                    ""
                } else {
                    val queryMs = (currentPlayedPtsUs / 1000L) - subtitleDelayMs.toLong()
                    synchronized(subtitleCues) {
                        subtitleCues.lastOrNull { queryMs in it.startMs..it.endMs }?.text ?: ""
                    }
                }

                val decTag = if (offscreenVideoSuspended) "AUDIO" else if (activeDecoderIsSoftware) "SW" else "HW"
                val engName = when {
                    offscreenVideoSuspended -> "RUST + OFFSCREEN AUDIO"
                    activeDecoderIsSoftware -> "RUST + SW MEDIACODEC"
                    else -> "RUST + HW MEDIACODEC"
                }
                val netBadge = buildString {
                    append(activeIpStackMode.uppercase())
                    if (activeProxyMode != "off" && activeProxyUrl.isNotBlank()) {
                        append(" · PROXY")
                    }
                }
                val posMs = if (currentPlayedPtsUs != Long.MIN_VALUE && baseMediaPtsUs != Long.MIN_VALUE) {
                    ((currentPlayedPtsUs - baseMediaPtsUs) / 1000L).coerceAtLeast(0L)
                } else 0L

                listener?.onStatsUpdated(
                    PlaybackStats(
                        engineName = engName,
                        videoCodec = vCodecLabel,
                        incomingVideoCodec = fmtObj?.optString("incomingVideoCodec", "") ?: "",
                        incomingAudioCodec = fmtObj?.optString("incomingAudioCodec", "") ?: "",
                        incomingCodec = fmtObj?.optString("incomingCodec", "") ?: "",
                        playbackFormat = fmtObj?.optString("playbackFormat", "") ?: "",
                        width = vWidth,
                        height = vHeight,
                        bitDepth = vDepth,
                        isInterlaced = vInterlaced,
                        hdrBadge = vHdrBadge,
                        decodeBadge = decTag,
                        decoderName = activeDecoderCodecName,
                        networkBadge = netBadge,
                        activeSubtitle = activeSub,
                        audioSummary = aSummary,
                        playbackRate = activeRate,
                        positionMs = posMs,
                        availableHlsHeights = discoveredHlsHeights,
                        activeHlsMaxHeight = activeHlsMaxHeight,
                        bufferedMs = bufferedMs,
                        bitrateMbps = mbps,
                        tsPackets = st.optLong("tsPackets"),
                        ccDiscontinuities = st.optLong("ccDiscontinuities"),
                        startupMs = if (reportedFirstFrame) 1L else null
                    )
                )
            }
        }
    }

    private fun configureVideoCodecWithFallback(cfg: PendingVideoConfig, surface: Surface): String? {
        if (configureVideoCodec(
                mime = cfg.mime,
                width = cfg.width,
                height = cfg.height,
                csd0 = cfg.csd0,
                csd1 = cfg.csd1,
                hdrFormat = cfg.hdrFormat,
                colorPrimaries = cfg.colorPrimaries,
                transferChar = cfg.transferChar,
                fullRange = cfg.fullRange,
                cta25 = cfg.cta25,
                surface = surface
            )
        ) {
            val suffix = if (activeDecoderIsSoftware) "SW" else "HW"
            return "${cfg.baseLabel} ($suffix)"
        }
        if (cfg.isDolbyVisionMime &&
            configureVideoCodec(
                mime = MediaFormat.MIMETYPE_VIDEO_HEVC,
                width = cfg.width,
                height = cfg.height,
                csd0 = cfg.csd0,
                csd1 = cfg.csd1,
                hdrFormat = NativeBridge.HDR_FORMAT_HDR10,
                colorPrimaries = cfg.colorPrimaries,
                transferChar = cfg.transferChar,
                fullRange = cfg.fullRange,
                cta25 = cfg.cta25,
                surface = surface
            )
        ) {
            val suffix = if (activeDecoderIsSoftware) "SW" else "HW"
            return "HEVC + DV Base ($suffix)"
        }
        return null
    }

    private fun configureVideoCodec(
        mime: String,
        width: Int,
        height: Int,
        csd0: ByteArray,
        csd1: ByteArray?,
        hdrFormat: Int,
        colorPrimaries: Int,
        transferChar: Int,
        fullRange: Boolean,
        cta25: ByteArray?,
        surface: Surface
    ): Boolean {
        val selected = findVideoDecoder(mime, activeDecodeMode) ?: return false
        try {
            videoCodec?.run { stop(); release() }
        } catch (_: Throwable) {}

        return try {
            val isHdr = hdrFormat != NativeBridge.HDR_FORMAT_SDR
            val fmt = MediaFormat.createVideoFormat(mime, width.coerceAtLeast(16), height.coerceAtLeast(16)).apply {
                if (csd0.isNotEmpty()) {
                    setByteBuffer("csd-0", ByteBuffer.wrap(csd0))
                }
                if (csd1 != null && csd1.isNotEmpty()) {
                    setByteBuffer("csd-1", ByteBuffer.wrap(csd1))
                }
                setInteger(
                    MediaFormat.KEY_COLOR_STANDARD,
                    if (colorPrimaries == 9 || isHdr) MediaFormat.COLOR_STANDARD_BT2020 else MediaFormat.COLOR_STANDARD_BT709
                )
                setInteger(
                    MediaFormat.KEY_COLOR_RANGE,
                    if (fullRange) MediaFormat.COLOR_RANGE_FULL else MediaFormat.COLOR_RANGE_LIMITED
                )
                val transfer = when {
                    transferChar == 18 || hdrFormat == NativeBridge.HDR_FORMAT_HLG -> MediaFormat.COLOR_TRANSFER_HLG
                    transferChar == 16 || isHdr -> MediaFormat.COLOR_TRANSFER_ST2084
                    else -> MediaFormat.COLOR_TRANSFER_SDR_VIDEO
                }
                setInteger(MediaFormat.KEY_COLOR_TRANSFER, transfer)
                if (cta25 != null && cta25.size == 25) {
                    setByteBuffer(MediaFormat.KEY_HDR_STATIC_INFO, ByteBuffer.wrap(cta25))
                }
                if (!selected.isSoftware && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                }
            }
            var codec: MediaCodec? = null
            try {
                codec = MediaCodec.createByCodecName(selected.name)
                codec.configure(fmt, surface, null, 0)
                codec.start()
                videoCodec = codec
                activeDecoderIsSoftware = selected.isSoftware
                activeDecoderCodecName = selected.name
                true
            } catch (_: Throwable) {
                try { codec?.release() } catch (_: Throwable) {}
                false
            }
        } catch (_: Throwable) {
            false
        }
    }

    private fun findVideoDecoder(mime: String, decodeMode: String): SelectedDecoder? {
        val list = MediaCodecList(MediaCodecList.REGULAR_CODECS)
        val hw = ArrayList<String>()
        val sw = ArrayList<String>()

        for (info in list.codecInfos) {
            if (info.isEncoder) continue
            if (!info.supportedTypes.any { it.equals(mime, ignoreCase = true) }) continue
            val isHw = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                info.isHardwareAccelerated && !info.isSoftwareOnly
            } else {
                val n = info.name.lowercase()
                !n.startsWith("omx.google.") && !n.startsWith("c2.android.") && !n.contains(".sw.")
            }
            if (isHw) {
                hw.add(info.name)
            } else {
                sw.add(info.name)
            }
        }

        return when (decodeMode.lowercase()) {
            "hardware" -> hw.firstOrNull()?.let { SelectedDecoder(it, false) }
            "software" -> sw.firstOrNull()?.let { SelectedDecoder(it, true) }
            else -> hw.firstOrNull()?.let { SelectedDecoder(it, false) }
                ?: sw.firstOrNull()?.let { SelectedDecoder(it, true) }
        }
    }

    private fun configureAudioPipeline(
        codecId: Int,
        sampleRate: Int,
        channels: Int,
        csd0: ByteArray?
    ): String {
        try { audioCodec?.run { stop(); release() } } catch (_: Throwable) {}
        audioCodec = null
        directPassthroughMode = false

        if (codecId == NativeBridge.AUDIO_CODEC_LPCM) {
            directLpcmMode = true
            ensurePcmAudioTrack(sampleRate, channels)
            return "LPCM · ${sampleRate / 1000} kHz · ${channels}ch"
        }
        directLpcmMode = false

        if (activeAudioOutputMode == "passthrough") {
            val ptEnc = when (codecId) {
                NativeBridge.AUDIO_CODEC_AC3 -> AudioFormat.ENCODING_AC3 to "AC-3 Passthrough"
                NativeBridge.AUDIO_CODEC_EAC3 -> AudioFormat.ENCODING_E_AC3 to "E-AC-3 Passthrough"
                NativeBridge.AUDIO_CODEC_EAC3_ATMOS ->
                    (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) AudioFormat.ENCODING_E_AC3_JOC else AudioFormat.ENCODING_E_AC3) to "Atmos (E-AC-3 JOC) Passthrough"
                NativeBridge.AUDIO_CODEC_DTS -> AudioFormat.ENCODING_DTS to "DTS Passthrough"
                NativeBridge.AUDIO_CODEC_DTS_HD -> AudioFormat.ENCODING_DTS_HD to "DTS-HD / DTS:X Passthrough"
                NativeBridge.AUDIO_CODEC_TRUEHD ->
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N_MR1) AudioFormat.ENCODING_DOLBY_TRUEHD to "TrueHD Passthrough" else null
                NativeBridge.AUDIO_CODEC_AC4 ->
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) AudioFormat.ENCODING_AC4 to "AC-4 Passthrough" else null
                else -> null
            }
            if (ptEnc != null && ensurePassthroughAudioTrack(ptEnc.first, sampleRate, channels)) {
                directPassthroughMode = true
                return "${ptEnc.second} · ${sampleRate / 1000} kHz"
            }
        }

        if (codecId == NativeBridge.AUDIO_CODEC_AC4) {
            return "AC-4 (Enable HDMI Passthrough)"
        }

        val (primaryMime, fallbackMime, label) = when (codecId) {
            NativeBridge.AUDIO_CODEC_AAC_LC -> Triple(MediaFormat.MIMETYPE_AUDIO_AAC, null, "AAC-LC")
            NativeBridge.AUDIO_CODEC_HE_AAC_V1 -> Triple(MediaFormat.MIMETYPE_AUDIO_AAC, null, "HE-AAC v1")
            NativeBridge.AUDIO_CODEC_HE_AAC_V2 -> Triple(MediaFormat.MIMETYPE_AUDIO_AAC, null, "HE-AAC v2")
            NativeBridge.AUDIO_CODEC_MP3 -> Triple(MediaFormat.MIMETYPE_AUDIO_MPEG, null, "MP3")
            NativeBridge.AUDIO_CODEC_MP2 -> Triple("audio/mpeg-L2", MediaFormat.MIMETYPE_AUDIO_MPEG, "MP2")
            NativeBridge.AUDIO_CODEC_AC3 -> Triple(MediaFormat.MIMETYPE_AUDIO_AC3, null, "AC-3")
            NativeBridge.AUDIO_CODEC_EAC3 -> Triple(MediaFormat.MIMETYPE_AUDIO_EAC3, null, "E-AC-3")
            NativeBridge.AUDIO_CODEC_EAC3_ATMOS ->
                Triple(MediaFormat.MIMETYPE_AUDIO_EAC3, null, "E-AC-3 (5.1/7.1 Bed)")
            NativeBridge.AUDIO_CODEC_DTS -> Triple("audio/vnd.dts", null, "DTS")
            NativeBridge.AUDIO_CODEC_DTS_HD -> Triple("audio/vnd.dts.hd", "audio/vnd.dts", "DTS-HD MA (Core 7.1)")
            NativeBridge.AUDIO_CODEC_FLAC -> Triple(MediaFormat.MIMETYPE_AUDIO_FLAC, null, "FLAC")
            NativeBridge.AUDIO_CODEC_OPUS -> Triple(MediaFormat.MIMETYPE_AUDIO_OPUS, null, "Opus")
            NativeBridge.AUDIO_CODEC_TRUEHD -> Triple("audio/vnd.dolby.mlp", null, "Dolby TrueHD (Core 7.1)")
            else -> return "Unsupported Audio"
        }

        val candidates = listOfNotNull(primaryMime, fallbackMime)
        for (mime in candidates) {
            var ac: MediaCodec? = null
            try {
                val fmt = MediaFormat.createAudioFormat(mime, sampleRate, channels).apply {
                    if (csd0 != null && csd0.isNotEmpty()) {
                        setByteBuffer("csd-0", ByteBuffer.wrap(csd0))
                    }
                    if (codecId == NativeBridge.AUDIO_CODEC_OPUS) {
                        val csd1 = ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(0L).also { it.flip() }
                        val csd2 = ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(80_000_000L).also { it.flip() }
                        setByteBuffer("csd-1", csd1)
                        setByteBuffer("csd-2", csd2)
                    }
                }
                ac = MediaCodec.createDecoderByType(mime)
                ac.configure(fmt, null, null, 0)
                ac.start()
                audioCodec = ac
                ensurePcmAudioTrack(sampleRate, channels)
                return "$label · ${sampleRate / 1000} kHz · ${channels}ch"
            } catch (_: Throwable) {
                try { ac?.release() } catch (_: Throwable) {}
                continue
            }
        }
        return "$label (enable HDMI passthrough or FFmpeg)"
    }

    private fun ensurePassthroughAudioTrack(encoding: Int, sampleRate: Int, channels: Int): Boolean {
        try { audioTrack?.run { stop(); release() } } catch (_: Throwable) {}
        audioTrack = null
        var track: AudioTrack? = null
        return try {
            val chMask = when (channels) {
                1 -> AudioFormat.CHANNEL_OUT_MONO
                6 -> AudioFormat.CHANNEL_OUT_5POINT1
                8 -> AudioFormat.CHANNEL_OUT_7POINT1_SURROUND
                else -> AudioFormat.CHANNEL_OUT_STEREO
            }
            val minBuf = AudioTrack.getMinBufferSize(sampleRate, chMask, encoding).coerceAtLeast(16_384)
            track = AudioTrack.Builder()
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                        .build()
                )
                .setAudioFormat(
                    AudioFormat.Builder()
                        .setEncoding(encoding)
                        .setSampleRate(sampleRate)
                        .setChannelMask(chMask)
                        .build()
                )
                .setBufferSizeInBytes(minBuf * 2)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .build()
            track.play()
            audioTrack = track
            true
        } catch (_: Throwable) {
            try { track?.release() } catch (_: Throwable) {}
            audioTrack = null
            false
        }
    }

    private fun ensurePcmAudioTrack(sampleRate: Int, channels: Int) {
        try { audioTrack?.run { stop(); release() } } catch (_: Throwable) {}
        audioTrack = null
        val safeRate = sampleRate.coerceIn(8_000, 192_000)
        val chMask = when (channels) {
            1 -> AudioFormat.CHANNEL_OUT_MONO
            6 -> AudioFormat.CHANNEL_OUT_5POINT1
            8 -> AudioFormat.CHANNEL_OUT_7POINT1_SURROUND
            else -> AudioFormat.CHANNEL_OUT_STEREO
        }
        var track: AudioTrack? = null
        try {
            val minBuf = AudioTrack.getMinBufferSize(safeRate, chMask, AudioFormat.ENCODING_PCM_16BIT)
                .coerceAtLeast(8192)

            track = AudioTrack.Builder()
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                        .build()
                )
                .setAudioFormat(
                    AudioFormat.Builder()
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .setSampleRate(safeRate)
                        .setChannelMask(chMask)
                        .build()
                )
                .setBufferSizeInBytes(minBuf * 4)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_NONE)
                .build()
            track.setVolume(volume)
            track.play()
            audioTrack = track
        } catch (_: Throwable) {
            try { track?.release() } catch (_: Throwable) {}
            audioTrack = null
        }
    }

    private fun tryQueueEncodedSample(
        codec: MediaCodec?,
        data: ByteArray,
        ptsUs: Long,
        flags: Int
    ): Boolean {
        if (codec == null || data.isEmpty()) return true
        val inIdx = try { codec.dequeueInputBuffer(0) } catch (_: Throwable) { -1 }
        if (inIdx < 0) return false
        val dst = try { codec.getInputBuffer(inIdx) } catch (_: Throwable) { null } ?: return false
        dst.clear()
        val safeLen = data.size.coerceAtMost(dst.remaining())
        dst.put(data, 0, safeLen)
        return try {
            codec.queueInputBuffer(inIdx, 0, safeLen, ptsUs, flags)
            true
        } catch (_: Throwable) {
            false
        }
    }

    private fun queueCodecSample(
        codec: MediaCodec?,
        directBuf: ByteBuffer,
        offset: Int,
        length: Int,
        ptsUs: Long,
        flags: Int
    ): Boolean {
        if (codec == null || length <= 0 || offset < 0 || offset >= directBuf.capacity()) return true
        val inIdx = try { codec.dequeueInputBuffer(0) } catch (_: Throwable) { -1 }
        if (inIdx < 0) return false
        val dst = try { codec.getInputBuffer(inIdx) } catch (_: Throwable) { null } ?: return false
        dst.clear()
        val slice = directBuf.duplicate()
        val safeLen = length
            .coerceAtMost(dst.remaining())
            .coerceAtMost((slice.capacity() - offset).coerceAtLeast(0))
        if (safeLen <= 0) {
            try { codec.queueInputBuffer(inIdx, 0, 0, ptsUs, 0) } catch (_: Throwable) {}
            return true
        }
        slice.position(offset)
        slice.limit(offset + safeLen)
        val actualLen = slice.remaining()
        dst.put(slice)
        return try {
            codec.queueInputBuffer(inIdx, 0, actualLen, ptsUs, flags)
            true
        } catch (_: Throwable) {
            false
        }
    }

    private fun releaseCodecs() {
        try { videoCodec?.run { stop(); release() } } catch (_: Throwable) {}
        try { audioCodec?.run { stop(); release() } } catch (_: Throwable) {}
        try { audioTrack?.run { stop(); release() } } catch (_: Throwable) {}
        videoCodec = null
        audioCodec = null
        audioTrack = null
    }

    private fun acquireMulticastLockIfNeeded() {
        try {
            val wm = appContext.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
            multicastLock = wm?.createMulticastLock("ferrite-iptv-multicast")?.apply {
                setReferenceCounted(false)
                acquire()
            }
        } catch (_: Throwable) {}
    }

    private fun releaseMulticastLock() {
        try {
            if (multicastLock?.isHeld == true) multicastLock?.release()
        } catch (_: Throwable) {}
        multicastLock = null
    }
}
