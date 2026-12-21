// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite.player

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.media.PlaybackParams
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Process
import android.view.Surface
import io.ngjames.ferrite.CatalogRepository
import io.ngjames.ferrite.NativeBridge
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs

data class PlaybackTelemetry(
    val engineName: String = "IDLE",
    val fallbackReason: String? = null,
    val videoCodec: String = "—",
    val width: Int = 0,
    val height: Int = 0,
    val bitDepth: Int = 8,
    val isInterlaced: Boolean = false,
    val hdrBadge: String = "",
    val audioSummary: String = "—",
    val playbackRate: Float = 1.0f,
    val bufferedMs: Double = 0.0,
    val bitrateMbps: Double = 0.0,
    val tsPackets: Long = 0L,
    val ccDiscontinuities: Long = 0L,
    val startupMs: Long? = null
)

/**
 * Hardware-only custom Android playback engine powered by `ferrite-media` over zero-GC DirectByteBuffer JNI:
 * - Supports raw HTTP-TS, HLS-TS, HTTP-FLV (`AVC`, `HEVC`, `AV1`, `Dolby Vision`), and `udp://` / `rtp://` multicast
 * - Configures `BT.2020`, `SMPTE ST 2084 PQ`, `ITU-R BT.2100 HLG`, and 25-byte `CTA-861.3` `KEY_HDR_STATIC_INFO`
 * - Enforces hardware-accelerated `MediaCodec` (`isHardwareAccelerated`) rendering directly onto `Surface`
 * - Supports 15 broadcast, object, surround & lossless audio formats + live PMT multi-track switching
 */
class FerriteCodecEngine(private val appContext: Context) {

    interface Listener {
        fun onFirstVideoFrame(startupMs: Long)
        fun onTelemetryUpdated(telemetry: PlaybackTelemetry)
        fun onFallbackRequired(reason: String)
        fun onStreamError(message: String)
    }

    var listener: Listener? = null

    private val running = AtomicBoolean(false)
    private val paused = AtomicBoolean(false)
    @Volatile private var volume: Float = 1.0f
    @Volatile private var activeHdrPreference: String = "auto"
    @Volatile private var directLpcmMode: Boolean = false

    private var networkThread: Thread? = null
    private var decoderThread: Thread? = null
    private var multicastLock: WifiManager.MulticastLock? = null

    @Volatile private var sessionHandle: Long = 0L
    private var videoCodec: MediaCodec? = null
    private var audioCodec: MediaCodec? = null
    private var audioTrack: AudioTrack? = null

    fun start(
        url: String,
        routeMode: Int,
        surface: Surface,
        userAgent: String? = null,
        referer: String? = null,
        hdrPreference: String = "auto",
        targetBufferMs: Double = 550.0
    ) {
        stop()
        activeHdrPreference = hdrPreference
        directLpcmMode = false
        running.set(true)
        paused.set(false)
        val startNs = System.nanoTime()

        if (routeMode == NativeBridge.ROUTE_RUST_UDP_RTP) {
            acquireMulticastLockIfNeeded()
            val udpHandle = NativeBridge.nativeSessionStartUdp(url, targetBufferMs)
            if (udpHandle == 0L) {
                running.set(false)
                listener?.onStreamError("Unable to bind UDP/RTP multicast socket for $url")
                return
            }
            sessionHandle = udpHandle
        } else {
            sessionHandle = NativeBridge.nativeSessionCreate(url, targetBufferMs)
            startNetworkFeeder(url, routeMode, userAgent, referer)
        }

        decoderThread = Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            runDecodeAndRenderLoop(surface, startNs)
        }, "ferrite-hw-mediacodec").also { it.start() }
    }

    fun getAudioTracksJson(): String {
        val h = sessionHandle
        return if (h != 0L) NativeBridge.nativeSessionGetAudioTracksJson(h) else "{\"selectedIndex\":0,\"tracks\":[]}"
    }

    fun selectAudioTrack(index: Int): Boolean {
        val h = sessionHandle
        if (h == 0L || index < 0) return false
        val rc = NativeBridge.nativeSessionSelectAudioTrack(h, index)
        if (rc == 0) {
            try { audioTrack?.flush() } catch (_: Throwable) {}
            return true
        }
        return false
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
        networkThread?.interrupt()
        decoderThread?.interrupt()
        try { networkThread?.join(600) } catch (_: InterruptedException) {}
        try { decoderThread?.join(600) } catch (_: InterruptedException) {}
        networkThread = null
        decoderThread = null

        releaseCodecs()
        releaseMulticastLock()
        directLpcmMode = false

        val h = sessionHandle
        sessionHandle = 0L
        if (h != 0L) {
            NativeBridge.nativeSessionDestroy(h)
        }
    }

    private fun startNetworkFeeder(
        urlStr: String,
        routeMode: Int,
        userAgent: String?,
        referer: String?
    ) {
        networkThread = Thread({
            try {
                if (routeMode == NativeBridge.ROUTE_RUST_HLS) {
                    runHlsLoop(urlStr, userAgent, referer)
                } else {
                    runContinuousHttpPush(urlStr, userAgent, referer)
                }
            } catch (t: Throwable) {
                if (running.get()) {
                    listener?.onStreamError(t.message ?: "Network stream interrupted")
                }
            }
        }, "ferrite-net-ingest").also { it.start() }
    }

    private fun runContinuousHttpPush(urlStr: String, userAgent: String?, referer: String?) {
        val conn = (URL(urlStr).openConnection() as HttpURLConnection).apply {
            connectTimeout = 10_000
            readTimeout = 12_000
            instanceFollowRedirects = true
            setRequestProperty("User-Agent", userAgent?.takeIf { it.isNotBlank() } ?: CatalogRepository.DEFAULT_USER_AGENT)
            if (!referer.isNullOrBlank()) setRequestProperty("Referer", referer)
        }
        try {
            val code = conn.responseCode
            if (code !in 200..299) {
                listener?.onStreamError("Stream HTTP $code")
                return
            }
            val ct = conn.contentType?.lowercase() ?: ""
            if (ct.contains("mpegurl")) {
                val resolvedUrl = conn.url?.toString() ?: urlStr
                conn.disconnect()
                runHlsLoop(resolvedUrl, userAgent, referer)
                return
            }

            val buf = ByteArray(32_768)
            conn.inputStream.use { input ->
                while (running.get() && !Thread.currentThread().isInterrupted) {
                    val n = input.read(buf)
                    if (n < 0) break
                    val h = sessionHandle
                    if (n > 0 && h != 0L) {
                        NativeBridge.nativeSessionPush(h, buf, 0, n)
                    }
                }
            }
            val h = sessionHandle
            if (h != 0L) NativeBridge.nativeSessionFlush(h)
        } finally {
            conn.disconnect()
        }
    }

    private fun runHlsLoop(initialManifestUrl: String, userAgent: String?, referer: String?) {
        val hlsHandle = NativeBridge.nativeHlsCreate(2)
        if (hlsHandle == 0L) return
        try {
            var manifestUrl = initialManifestUrl
            while (running.get() && !Thread.currentThread().isInterrupted) {
                val mText = String(fetchWithHeaders(manifestUrl, userAgent, referer), Charsets.UTF_8)
                val action = JSONObject(
                    NativeBridge.nativeHlsIngestWithHdrJson(
                        hlsHandle,
                        manifestUrl,
                        mText,
                        0L,
                        activeHdrPreference
                    )
                )
                when (action.optString("kind")) {
                    "variant" -> {
                        manifestUrl = action.getString("uri")
                        continue
                    }
                    "fallback" -> {
                        listener?.onFallbackRequired(action.optString("reason", "hls_fallback"))
                        return
                    }
                    "segments" -> {
                        val segs = action.optJSONArray("segments")
                        val count = segs?.length() ?: 0
                        for (i in 0 until count) {
                            if (!running.get()) return
                            val seg = segs!!.getJSONObject(i)
                            val segBytes = fetchWithHeaders(seg.getString("uri"), userAgent, referer)
                            val h = sessionHandle
                            if (h != 0L && segBytes.isNotEmpty()) {
                                NativeBridge.nativeSessionNotifySegment(h, seg.optBoolean("discontinuity"))
                                NativeBridge.nativeSessionPush(h, segBytes, 0, segBytes.size)
                                NativeBridge.nativeSessionFlush(h)
                            }
                        }
                        if (action.optBoolean("isEndlist")) return
                        val targetDur = action.optDouble("targetDuration", 2.0)
                        val sleepMs = ((if (count == 0) targetDur * 0.5 else targetDur * 0.75) * 1000.0)
                            .toLong()
                            .coerceAtLeast(350L)
                        Thread.sleep(sleepMs)
                    }
                }
            }
        } finally {
            NativeBridge.nativeHlsDestroy(hlsHandle)
        }
    }

    private fun fetchWithHeaders(urlStr: String, userAgent: String?, referer: String?): ByteArray {
        val conn = (URL(urlStr).openConnection() as HttpURLConnection).apply {
            connectTimeout = 10_000
            readTimeout = 12_000
            instanceFollowRedirects = true
            useCaches = false
            setRequestProperty("User-Agent", userAgent?.takeIf { it.isNotBlank() } ?: CatalogRepository.DEFAULT_USER_AGENT)
            if (!referer.isNullOrBlank()) setRequestProperty("Referer", referer)
        }
        try {
            val code = conn.responseCode
            if (code !in 200..299) throw IllegalStateException("HTTP $code")
            return conn.inputStream.use { it.readBytes() }
        } finally {
            conn.disconnect()
        }
    }

    private fun runDecodeAndRenderLoop(surface: Surface, startNs: Long) {
        var directBuf = ByteBuffer.allocateDirect(2 * 1024 * 1024).order(ByteOrder.LITTLE_ENDIAN)
        val vInfo = MediaCodec.BufferInfo()
        val aInfo = MediaCodec.BufferInfo()

        var reportedFirstFrame = false
        var baseMediaPtsUs = Long.MIN_VALUE
        var baseWallNs = 0L
        var highestInputPtsUs = Long.MIN_VALUE
        var currentPlayedPtsUs = Long.MIN_VALUE

        var vCodecLabel = "—"
        var vWidth = 0
        var vHeight = 0
        var vDepth = 8
        var vInterlaced = false
        var vHdrBadge = ""
        var aSummary = "—"
        var activeRate = 1.0f

        var lastTelemetryNs = System.nanoTime()
        var lastBytes = 0L

        while (running.get() && !Thread.currentThread().isInterrupted) {
            if (paused.get()) {
                Thread.sleep(16)
                continue
            }

            val h = sessionHandle
            if (h == 0L) break

            val n = NativeBridge.nativeSessionDrainDirect(h, directBuf)
            if (n < -2) {
                val needed = (-n).coerceAtLeast(4 * 1024 * 1024)
                directBuf = ByteBuffer.allocateDirect(needed).order(ByteOrder.LITTLE_ENDIAN)
                continue
            }

            if (n > 0) {
                when (directBuf.getInt(0)) {
                    NativeBridge.EVENT_VIDEO_FORMAT -> {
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

                        val mime = when (codecId) {
                            NativeBridge.VIDEO_CODEC_AV1 -> {
                                vCodecLabel = "AV1 (HW)"
                                MediaFormat.MIMETYPE_VIDEO_AV1
                            }
                            NativeBridge.VIDEO_CODEC_HEVC -> {
                                if (!forceSdr &&
                                    hdrFormat == NativeBridge.HDR_FORMAT_DOLBY_VISION &&
                                    findHardwareDecoder(MediaFormat.MIMETYPE_VIDEO_DOLBY_VISION) != null
                                ) {
                                    vCodecLabel = "Dolby Vision (HW)"
                                    MediaFormat.MIMETYPE_VIDEO_DOLBY_VISION
                                } else {
                                    vCodecLabel = "HEVC (HW)"
                                    MediaFormat.MIMETYPE_VIDEO_HEVC
                                }
                            }
                            else -> {
                                vCodecLabel = "H.264 (HW)"
                                MediaFormat.MIMETYPE_VIDEO_AVC
                            }
                        }

                        if (!configureHardwareVideoCodec(
                                mime = mime,
                                width = vWidth,
                                height = vHeight,
                                csd0 = csd0,
                                csd1 = csd1,
                                hdrFormat = if (forceSdr) NativeBridge.HDR_FORMAT_SDR else hdrFormat,
                                colorPrimaries = colorPrimaries,
                                transferChar = transferChar,
                                fullRange = fullRange,
                                cta25 = if (forceSdr) null else cta25,
                                surface = surface
                            )
                        ) {
                            // If Dolby Vision profile configuration rejected CSD, retry backward-compatible HEVC base layer
                            if (mime == MediaFormat.MIMETYPE_VIDEO_DOLBY_VISION &&
                                configureHardwareVideoCodec(
                                    mime = MediaFormat.MIMETYPE_VIDEO_HEVC,
                                    width = vWidth,
                                    height = vHeight,
                                    csd0 = csd0,
                                    csd1 = csd1,
                                    hdrFormat = NativeBridge.HDR_FORMAT_HDR10,
                                    colorPrimaries = colorPrimaries,
                                    transferChar = transferChar,
                                    fullRange = fullRange,
                                    cta25 = cta25,
                                    surface = surface
                                )
                            ) {
                                vCodecLabel = "HEVC + DV Base (HW)"
                            } else {
                                listener?.onFallbackRequired("no_hardware_video_decoder")
                                return
                            }
                        }
                    }

                    NativeBridge.EVENT_VIDEO_SAMPLE -> {
                        val ptsUs = directBuf.getLong(8)
                        val isKey = (directBuf.getInt(16) and 1) != 0
                        val payloadLen = directBuf.getInt(20)
                        if (baseMediaPtsUs == Long.MIN_VALUE) {
                            baseMediaPtsUs = ptsUs
                            baseWallNs = System.nanoTime()
                        }
                        highestInputPtsUs = maxOf(highestInputPtsUs, ptsUs)
                        queueCodecSample(
                            codec = videoCodec,
                            directBuf = directBuf,
                            offset = 24,
                            length = payloadLen,
                            ptsUs = ptsUs,
                            flags = if (isKey) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                        )
                    }

                    NativeBridge.EVENT_AUDIO_FORMAT -> {
                        val codecId = directBuf.getInt(4)
                        val sampleRate = directBuf.getInt(8)
                        val channels = directBuf.getInt(12)
                        val csdLen = directBuf.getInt(20)
                        val csd = if (csdLen > 0) {
                            ByteArray(csdLen).also {
                                directBuf.position(24)
                                directBuf.get(it)
                            }
                        } else null
                        aSummary = configureAudioPipeline(codecId, sampleRate, channels, csd)
                    }

                    NativeBridge.EVENT_AUDIO_SAMPLE -> {
                        val ptsUs = directBuf.getLong(8)
                        val payloadLen = directBuf.getInt(20)
                        if (baseMediaPtsUs == Long.MIN_VALUE) {
                            baseMediaPtsUs = ptsUs
                            baseWallNs = System.nanoTime()
                        }
                        highestInputPtsUs = maxOf(highestInputPtsUs, ptsUs)
                        if (directLpcmMode && payloadLen > 0) {
                            val pcmSlice = directBuf.duplicate()
                            pcmSlice.position(24)
                            pcmSlice.limit(24 + payloadLen.coerceAtMost(pcmSlice.capacity() - 24))
                            audioTrack?.write(pcmSlice, pcmSlice.remaining(), AudioTrack.WRITE_NON_BLOCKING)
                            currentPlayedPtsUs = maxOf(currentPlayedPtsUs, ptsUs)
                        } else {
                            queueCodecSample(
                                codec = audioCodec,
                                directBuf = directBuf,
                                offset = 24,
                                length = payloadLen,
                                ptsUs = ptsUs,
                                flags = 0
                            )
                        }
                    }

                    NativeBridge.EVENT_FALLBACK -> {
                        val reasonLen = directBuf.getInt(4)
                        val bytes = ByteArray(reasonLen)
                        directBuf.position(8)
                        directBuf.get(bytes)
                        listener?.onFallbackRequired(String(bytes, Charsets.UTF_8))
                        return
                    }
                }
            }

            // Drain decoded PCM audio into low-latency AudioTrack
            audioCodec?.let { ac ->
                while (running.get()) {
                    val outIdx = try { ac.dequeueOutputBuffer(aInfo, 0) } catch (_: Throwable) { break }
                    if (outIdx >= 0) {
                        val outBuf = ac.getOutputBuffer(outIdx)
                        if (outBuf != null && aInfo.size > 0) {
                            outBuf.position(aInfo.offset)
                            outBuf.limit(aInfo.offset + aInfo.size)
                            audioTrack?.write(outBuf, aInfo.size, AudioTrack.WRITE_NON_BLOCKING)
                            currentPlayedPtsUs = maxOf(currentPlayedPtsUs, aInfo.presentationTimeUs)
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

            // Drain hardware-decoded video frames directly onto Surface synchronized to live clock
            videoCodec?.let { vc ->
                while (running.get()) {
                    val outIdx = try { vc.dequeueOutputBuffer(vInfo, 0) } catch (_: Throwable) { break }
                    if (outIdx >= 0) {
                        currentPlayedPtsUs = maxOf(currentPlayedPtsUs, vInfo.presentationTimeUs)
                        val renderTimestampNs = if (baseMediaPtsUs != Long.MIN_VALUE) {
                            val deltaMediaNs = ((vInfo.presentationTimeUs - baseMediaPtsUs) * 1000L / activeRate).toLong()
                            (baseWallNs + deltaMediaNs).coerceAtLeast(System.nanoTime() - 40_000_000L)
                        } else {
                            System.nanoTime()
                        }
                        vc.releaseOutputBuffer(outIdx, renderTimestampNs)
                        if (!reportedFirstFrame) {
                            reportedFirstFrame = true
                            listener?.onFirstVideoFrame((System.nanoTime() - startNs) / 1_000_000L)
                        }
                    } else {
                        break
                    }
                }
            }

            if (n == 0) {
                Thread.sleep(3)
            }

            // 250 ms PI Live-Edge Rate & Telemetry Tick
            val nowNs = System.nanoTime()
            if (nowNs - lastTelemetryNs >= 250_000_000L) {
                val dtSecs = (nowNs - lastTelemetryNs) / 1_000_000_000.0
                lastTelemetryNs = nowNs

                val bufferedMs = if (highestInputPtsUs != Long.MIN_VALUE && currentPlayedPtsUs != Long.MIN_VALUE) {
                    ((highestInputPtsUs - currentPlayedPtsUs) / 1000.0).coerceAtLeast(0.0)
                } else 0.0

                val recRate = NativeBridge.nativeSessionRecommendedRate(h, bufferedMs, dtSecs)
                if (abs(recRate - activeRate) >= 0.005f) {
                    activeRate = recRate
                    try {
                        audioTrack?.playbackParams = PlaybackParams().setSpeed(activeRate).setPitch(1.0f)
                    } catch (_: Throwable) {}
                }

                val st = JSONObject(NativeBridge.nativeSessionStatsJson(h))
                val rxBytes = st.optLong("bytesReceived")
                val deltaBytes = (rxBytes - lastBytes).coerceAtLeast(0L)
                lastBytes = rxBytes
                val mbps = (deltaBytes * 8.0) / (dtSecs * 1_000_000.0)

                listener?.onTelemetryUpdated(
                    PlaybackTelemetry(
                        engineName = "RUST + HW MEDIACODEC",
                        videoCodec = vCodecLabel,
                        width = vWidth,
                        height = vHeight,
                        bitDepth = vDepth,
                        isInterlaced = vInterlaced,
                        hdrBadge = vHdrBadge,
                        audioSummary = aSummary,
                        playbackRate = activeRate,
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

    private fun configureHardwareVideoCodec(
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
        val hwDecoderName = findHardwareDecoder(mime) ?: return false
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
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                }
            }
            val codec = MediaCodec.createByCodecName(hwDecoderName)
            codec.configure(fmt, surface, null, 0)
            codec.start()
            videoCodec = codec
            true
        } catch (_: Throwable) {
            false
        }
    }

    /**
     * Strictly filters for silicon vendor hardware decoders — never falls back silently to
     * CPU software `c2.android.*` or `OMX.google.*` video decoders on TV sticks!
     */
    private fun findHardwareDecoder(mime: String): String? {
        val list = MediaCodecList(MediaCodecList.REGULAR_CODECS)
        for (info in list.codecInfos) {
            if (info.isEncoder) continue
            if (!info.supportedTypes.any { it.equals(mime, ignoreCase = true) }) continue
            val isHw = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                info.isHardwareAccelerated && !info.isSoftwareOnly
            } else {
                val n = info.name.lowercase()
                !n.startsWith("omx.google.") && !n.startsWith("c2.android.")
            }
            if (isHw) return info.name
        }
        return null
    }

    private fun configureAudioPipeline(
        codecId: Int,
        sampleRate: Int,
        channels: Int,
        csd0: ByteArray?
    ): String {
        try { audioCodec?.run { stop(); release() } } catch (_: Throwable) {}
        audioCodec = null

        if (codecId == NativeBridge.AUDIO_CODEC_LPCM) {
            directLpcmMode = true
            ensurePcmAudioTrack(sampleRate, channels)
            return "LPCM · ${sampleRate / 1000} kHz · ${channels}ch"
        }
        directLpcmMode = false

        val (primaryMime, fallbackMime, label) = when (codecId) {
            NativeBridge.AUDIO_CODEC_AAC_LC -> Triple(MediaFormat.MIMETYPE_AUDIO_AAC, null, "AAC-LC")
            NativeBridge.AUDIO_CODEC_HE_AAC_V1 -> Triple(MediaFormat.MIMETYPE_AUDIO_AAC, null, "HE-AAC v1")
            NativeBridge.AUDIO_CODEC_HE_AAC_V2 -> Triple(MediaFormat.MIMETYPE_AUDIO_AAC, null, "HE-AAC v2")
            NativeBridge.AUDIO_CODEC_MP3 -> Triple(MediaFormat.MIMETYPE_AUDIO_MPEG, null, "MP3")
            NativeBridge.AUDIO_CODEC_MP2 -> Triple("audio/mpeg-L2", MediaFormat.MIMETYPE_AUDIO_MPEG, "MP2")
            NativeBridge.AUDIO_CODEC_AC3 -> Triple(MediaFormat.MIMETYPE_AUDIO_AC3, null, "Dolby AC-3")
            NativeBridge.AUDIO_CODEC_EAC3 -> Triple(MediaFormat.MIMETYPE_AUDIO_EAC3, null, "Dolby E-AC-3")
            NativeBridge.AUDIO_CODEC_EAC3_ATMOS ->
                Triple(MediaFormat.MIMETYPE_AUDIO_EAC3_JOC, MediaFormat.MIMETYPE_AUDIO_EAC3, "Dolby Atmos (E-AC-3 JOC)")
            NativeBridge.AUDIO_CODEC_AC4 -> Triple("audio/ac4", null, "Dolby AC-4")
            NativeBridge.AUDIO_CODEC_DTS -> Triple("audio/vnd.dts", null, "DTS")
            NativeBridge.AUDIO_CODEC_DTS_HD -> Triple("audio/vnd.dts.hd", "audio/vnd.dts", "DTS-HD")
            NativeBridge.AUDIO_CODEC_FLAC -> Triple(MediaFormat.MIMETYPE_AUDIO_FLAC, null, "FLAC")
            NativeBridge.AUDIO_CODEC_OPUS -> Triple(MediaFormat.MIMETYPE_AUDIO_OPUS, null, "Opus")
            NativeBridge.AUDIO_CODEC_TRUEHD -> Triple("audio/vnd.dolby.mlp", null, "Dolby TrueHD")
            else -> return "Unsupported Audio"
        }

        val candidates = listOfNotNull(primaryMime, fallbackMime)
        for (mime in candidates) {
            try {
                val fmt = MediaFormat.createAudioFormat(mime, sampleRate, channels).apply {
                    if (csd0 != null && csd0.isNotEmpty()) {
                        setByteBuffer("csd-0", ByteBuffer.wrap(csd0))
                    }
                    if (codecId == NativeBridge.AUDIO_CODEC_OPUS) {
                        // Android c2.android.opus.decoder requires 8-byte LE pre-skip (csd-1) and seek pre-roll (csd-2) in ns
                        val csd1 = ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(0L).also { it.flip() }
                        val csd2 = ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(80_000_000L).also { it.flip() }
                        setByteBuffer("csd-1", csd1)
                        setByteBuffer("csd-2", csd2)
                    }
                }
                val ac = MediaCodec.createDecoderByType(mime)
                ac.configure(fmt, null, null, 0)
                ac.start()
                audioCodec = ac
                ensurePcmAudioTrack(sampleRate, channels)
                return "$label · ${sampleRate / 1000} kHz · ${channels}ch"
            } catch (_: Throwable) {
                continue
            }
        }
        return "$label (passthrough/unavailable)"
    }

    private fun ensurePcmAudioTrack(sampleRate: Int, channels: Int) {
        try { audioTrack?.run { stop(); release() } } catch (_: Throwable) {}
        val chMask = when (channels) {
            1 -> AudioFormat.CHANNEL_OUT_MONO
            6 -> AudioFormat.CHANNEL_OUT_5POINT1
            8 -> AudioFormat.CHANNEL_OUT_7POINT1_SURROUND
            else -> AudioFormat.CHANNEL_OUT_STEREO
        }
        val minBuf = AudioTrack.getMinBufferSize(sampleRate, chMask, AudioFormat.ENCODING_PCM_16BIT)
            .coerceAtLeast(8192)

        val track = AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                    .build()
            )
            .setAudioFormat(
                AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(sampleRate)
                    .setChannelMask(chMask)
                    .build()
            )
            .setBufferSizeInBytes(minBuf * 2)
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .build()
        track.setVolume(volume)
        track.play()
        audioTrack = track
    }

    private fun queueCodecSample(
        codec: MediaCodec?,
        directBuf: ByteBuffer,
        offset: Int,
        length: Int,
        ptsUs: Long,
        flags: Int
    ) {
        if (codec == null || length <= 0) return
        val inIdx = try { codec.dequeueInputBuffer(4_000) } catch (_: Throwable) { -1 }
        if (inIdx < 0) return
        val dst = codec.getInputBuffer(inIdx) ?: return
        dst.clear()
        val slice = directBuf.duplicate()
        slice.position(offset)
        slice.limit(offset + length.coerceAtMost(dst.remaining()))
        val actualLen = slice.remaining()
        dst.put(slice)
        codec.queueInputBuffer(inIdx, 0, actualLen, ptsUs, flags)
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
