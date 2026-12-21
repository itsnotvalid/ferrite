// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import AVFoundation
import AVKit
import CFerrite
import CoreMedia
import Foundation
import QuartzCore

public protocol RustSampleBufferEngineDelegate: AnyObject {
    func rustEngineDidRenderFirstKeyframe(startupMs: Double, usingMetalDeinterlacer: Bool)
    func rustEngineDidUpdateMetrics(
        videoCodec: String,
        width: UInt32,
        height: UInt32,
        bitDepth: UInt8,
        isInterlaced: Bool,
        usingMetalDeinterlacer: Bool,
        hdrBadge: String,
        audioSummary: String,
        audioTracks: [AudioTrackItem],
        selectedAudioTrackIndex: Int,
        rate: Float,
        bufferedMs: Double,
        bitrateMbps: Double,
        stats: FerriteDemuxStats
    )
    func rustEngineRequiresFallback(reason: String)
    func rustEngineDidFail(message: String)
}

/// Low-latency custom playback engine supporting:
/// - HTTP-TS, HLS-TS, HTTP-FLV (`AVC`, `HEVC`, `AV1`, `Dolby Vision`), and native UDP/RTP Multicast sockets
/// - Progressive direct WindowServer EDR plane (`AVSampleBufferVideoRenderer`) + HDR10 / HDR10+ / HLG / Dolby Vision / HDR Vivid + Native PiP
/// - Interlaced 1080i automatic GPU motion-adaptive deinterlacing (`MetalDeinterlaceEngine`)
/// - 12 native CoreAudio formats (`AAC-LC`, `HE-AAC v1/v2`, `AC-3`, `E-AC-3`, `Dolby Atmos JOC`, `AC-4`, `FLAC`, `Opus`, `LPCM`, `MP2`, `MP3`) + live PMT multi-track switching
public final class RustSampleBufferEngine: NSObject {
    public let displayLayer = AVSampleBufferDisplayLayer()
    public let metalDeinterlacer = MetalDeinterlaceEngine()
    public let audioRenderer = AVSampleBufferAudioRenderer()
    public let synchronizer = AVSampleBufferRenderSynchronizer()

    public weak var delegate: RustSampleBufferEngineDelegate?

    private let mediaQueue = DispatchQueue(label: "io.ngjames.ferrite.rust-media", qos: .userInteractive)
    private lazy var urlSession: URLSession = {
        let cfg = URLSessionConfiguration.default
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        cfg.timeoutIntervalForRequest = 12
        cfg.httpMaximumConnectionsPerHost = 2
        let opQueue = OperationQueue()
        opQueue.underlyingQueue = mediaQueue
        opQueue.maxConcurrentOperationCount = 1
        return URLSession(configuration: cfg, delegate: self, delegateQueue: opQueue)
    }()

    private var sessionHandle: OpaquePointer?
    private var udpSessionHandle: OpaquePointer?
    private var activeDataTask: URLSessionDataTask?
    private var hlsLoopTask: Task<Void, Never>?
    private var metricsTimer: DispatchSourceTimer?

    private var videoFormatDesc: CMVideoFormatDescription?
    private var audioFormatDesc: CMAudioFormatDescription?
    private var hdrMode: HdrModePreference = .auto

    private var videoCodecLabel: String = "—"
    private var videoWidth: UInt32 = 0
    private var videoHeight: UInt32 = 0
    private var videoBitDepth: UInt8 = 0
    private var videoInterlaced: Bool = false
    private var useMetalPath: Bool = false
    private var hdrBadgeLabel: String = ""
    private var audioSummaryLabel: String = "—"

    private var startTimestamp: CFTimeInterval = 0
    private var hasLockedClock = false
    private var hasReportedFirstFrame = false
    private var isPaused = false
    private var highestEnqueuedPTS90k: Int64?
    private var lastMetricsTimestamp: CFTimeInterval = 0
    private var lastBytesSnapshot: UInt64 = 0

    private var prewarmedOrigins = Set<String>()
    private var pipController: AVPictureInPictureController?

    public override init() {
        super.init()
        #if os(iOS) || os(tvOS)
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .moviePlayback)
        try? AVAudioSession.sharedInstance().setActive(true)
        #endif
        displayLayer.videoGravity = .resizeAspect
        #if os(macOS) || os(iOS)
        displayLayer.wantsExtendedDynamicRangeContent = true
        #endif
        audioRenderer.audioTimePitchAlgorithm = .timeDomain
        synchronizer.addRenderer(displayLayer.sampleBufferRenderer)
        synchronizer.addRenderer(audioRenderer)

        if AVPictureInPictureController.isPictureInPictureSupported() {
            let source = AVPictureInPictureController.ContentSource(
                sampleBufferDisplayLayer: displayLayer,
                playbackDelegate: self
            )
            pipController = AVPictureInPictureController(contentSource: source)
        }
    }

    deinit {
        stopSync()
    }

    public func prewarmOriginConnection(for streamURL: URL) {
        guard let scheme = streamURL.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let host = streamURL.host
        else { return }

        let portPart = streamURL.port.map { ":\($0)" } ?? ""
        let origin = "\(scheme)://\(host)\(portPart)/"

        mediaQueue.async { [weak self] in
            guard let self else { return }
            if self.prewarmedOrigins.contains(origin) { return }
            self.prewarmedOrigins.insert(origin)

            guard let originURL = URL(string: origin) else { return }
            var req = URLRequest(url: originURL)
            req.httpMethod = "HEAD"
            req.timeoutInterval = 4
            let task = self.urlSession.dataTask(with: req) { _, _, _ in }
            task.resume()
        }
    }

    public func start(
        url: URL,
        mode: Int32,
        userAgent: String?,
        referer: String?,
        hdrPreference: HdrModePreference = .auto,
        targetBufferMs: Double = 550.0
    ) {
        #if os(macOS) || os(iOS)
        displayLayer.wantsExtendedDynamicRangeContent = (hdrPreference != .forceSdr)
        #endif

        mediaQueue.async { [weak self] in
            guard let self else { return }
            self.teardownLocked()
            self.hdrMode = hdrPreference

            self.startTimestamp = CACurrentMediaTime()
            self.lastMetricsTimestamp = self.startTimestamp
            self.lastBytesSnapshot = 0
            self.isPaused = false

            let selfPtr = Unmanaged.passUnretained(self).toOpaque()
            let callbacks = FerriteMediaCallbacks(
                user_ctx: selfPtr,
                on_video_format: rustOnVideoFormatCallback,
                on_video_sample: rustOnVideoSampleCallback,
                on_audio_format: rustOnAudioFormatCallback,
                on_audio_sample: rustOnAudioSampleCallback,
                on_fallback_required: rustOnFallbackCallback
            )

            self.startMetricsLoopLocked()

            if mode == FERRITE_ROUTE_RUST_UDP_RTP {
                self.udpSessionHandle = url.absoluteString.withCString { urlCStr in
                    ferrite_udp_session_start(urlCStr, targetBufferMs, callbacks)
                }
                if self.udpSessionHandle == nil {
                    self.notifyFailure("Failed to bind UDP/RTP multicast socket for \(url.absoluteString)")
                }
                return
            }

            self.sessionHandle = url.absoluteString.withCString { urlCStr in
                ferrite_media_session_new(urlCStr, targetBufferMs, callbacks)
            }

            if mode == FERRITE_ROUTE_RUST_HLS {
                self.startHlsLoopLocked(
                    manifestURL: url,
                    userAgent: userAgent,
                    referer: referer,
                    hdrPreferenceCode: hdrPreference.code
                )
            } else {
                var req = URLRequest(url: url)
                Self.applyCustomHeaders(&req, userAgent: userAgent, referer: referer)
                let task = self.urlSession.dataTask(with: req)
                self.activeDataTask = task
                task.resume()
            }
        }
    }

    public func selectAudioTrack(_ index: Int) {
        mediaQueue.async { [weak self] in
            guard let self, index >= 0 else { return }
            var switched = false
            if let h = self.sessionHandle {
                switched = (ferrite_media_session_select_audio_track(h, index) == 0)
            } else if let u = self.udpSessionHandle {
                switched = (ferrite_udp_session_select_audio_track(u, index) == 0)
            }
            if switched {
                self.audioRenderer.flush()
                self.audioFormatDesc = nil
            }
        }
    }

    public func setPaused(_ paused: Bool) {
        mediaQueue.async { [weak self] in
            guard let self else { return }
            self.isPaused = paused
            self.synchronizer.rate = paused ? 0.0 : 1.0
        }
    }

    public func setVolume(_ volume: Float) {
        audioRenderer.volume = max(0.0, min(1.0, volume))
    }

    public func togglePictureInPicture() {
        guard !useMetalPath, let pip = pipController else { return }
        if pip.isPictureInPictureActive {
            pip.stopPictureInPicture()
        } else {
            pip.startPictureInPicture()
        }
    }

    public func stop() {
        mediaQueue.async { [weak self] in
            self?.teardownLocked()
        }
    }

    private func stopSync() {
        hlsLoopTask?.cancel()
        activeDataTask?.cancel()
        metricsTimer?.cancel()
        if let u = udpSessionHandle {
            ferrite_udp_session_stop(u)
            udpSessionHandle = nil
        }
        if let h = sessionHandle {
            ferrite_media_session_free(h)
            sessionHandle = nil
        }
        metalDeinterlacer.flushAndReset()
    }

    private func teardownLocked() {
        hlsLoopTask?.cancel()
        hlsLoopTask = nil
        activeDataTask?.cancel()
        activeDataTask = nil
        metricsTimer?.cancel()
        metricsTimer = nil

        if let u = udpSessionHandle {
            ferrite_udp_session_stop(u)
            udpSessionHandle = nil
        }
        if let h = sessionHandle {
            ferrite_media_session_free(h)
            sessionHandle = nil
        }

        synchronizer.rate = 0.0
        displayLayer.sampleBufferRenderer.flush(removingDisplayedImage: false, completionHandler: nil)
        audioRenderer.flush()
        metalDeinterlacer.flushAndReset()

        videoFormatDesc = nil
        audioFormatDesc = nil
        hasLockedClock = false
        hasReportedFirstFrame = false
        highestEnqueuedPTS90k = nil
        videoCodecLabel = "—"
        videoWidth = 0
        videoHeight = 0
        videoBitDepth = 0
        videoInterlaced = false
        useMetalPath = false
        hdrBadgeLabel = ""
        audioSummaryLabel = "—"
    }

    private static func applyCustomHeaders(
        _ req: inout URLRequest,
        userAgent: String?,
        referer: String?
    ) {
        let ua = (userAgent?.isEmpty == false) ? userAgent! : FerritePlatform.defaultUserAgent
        req.setValue(ua, forHTTPHeaderField: "User-Agent")
        if let referer, !referer.isEmpty {
            req.setValue(referer, forHTTPHeaderField: "Referer")
        }
    }

    // MARK: - Low-Latency HLS-TS Driver

    private func startHlsLoopLocked(
        manifestURL: URL,
        userAgent: String?,
        referer: String?,
        hdrPreferenceCode: String
    ) {
        hlsLoopTask = Task.detached(priority: .userInitiated) { [weak self] in
            guard let hlsHandle = ferrite_hls_session_new(2) else { return }
            defer { ferrite_hls_session_free(hlsHandle) }

            var currentManifestURL = manifestURL

            while !Task.isCancelled {
                guard let self else { return }
                do {
                    var mReq = URLRequest(url: currentManifestURL)
                    mReq.cachePolicy = .reloadIgnoringLocalCacheData
                    Self.applyCustomHeaders(&mReq, userAgent: userAgent, referer: referer)
                    let (mData, mResp) = try await URLSession.shared.data(for: mReq)
                    if let http = mResp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                        self.notifyFailure("HLS HTTP \(http.statusCode)")
                        return
                    }
                    guard let mText = String(data: mData, encoding: .utf8) else {
                        self.notifyFallback("invalid_hls_utf8")
                        return
                    }

                    let rawPtr = currentManifestURL.absoluteString.withCString { uCStr in
                        mText.withCString { tCStr in
                            hdrPreferenceCode.withCString { hdrCStr in
                                ferrite_hls_session_ingest_with_hdr_json(hlsHandle, uCStr, tCStr, 0, hdrCStr)
                            }
                        }
                    }
                    guard let rawPtr else { return }
                    let jsonStr = String(cString: rawPtr)
                    ferrite_string_free(rawPtr)

                    let action = try JSONDecoder().decode(
                        HlsIngestResponse.self,
                        from: Data(jsonStr.utf8)
                    )

                    if action.kind == "variant", let variantURI = action.uri, let nextURL = URL(string: variantURI) {
                        currentManifestURL = nextURL
                        continue
                    }

                    if action.kind == "fallback" {
                        self.notifyFallback(action.reason ?? "hls_fallback")
                        return
                    }

                    let segments = action.segments ?? []
                    for seg in segments {
                        if Task.isCancelled { return }
                        guard let segURL = URL(string: seg.uri) else { continue }

                        var segReq = URLRequest(url: segURL)
                        Self.applyCustomHeaders(&segReq, userAgent: userAgent, referer: referer)
                        let (segBytes, _) = try await URLSession.shared.data(for: segReq)
                        if Task.isCancelled { return }

                        self.mediaQueue.sync {
                            guard let h = self.sessionHandle else { return }
                            ferrite_media_session_notify_segment(h, seg.discontinuity)
                            segBytes.withUnsafeBytes { rawBuf in
                                if let base = rawBuf.bindMemory(to: UInt8.self).baseAddress {
                                    _ = ferrite_media_session_push(h, base, rawBuf.count)
                                    _ = ferrite_media_session_flush(h)
                                }
                            }
                        }
                    }

                    if action.isEndlist == true {
                        return
                    }

                    let reloadDelay = segments.isEmpty
                        ? max(0.5, (action.targetDuration ?? 2.0) * 0.5)
                        : max(0.4, (action.targetDuration ?? 2.0) * 0.75)
                    try await Task.sleep(nanoseconds: UInt64(reloadDelay * 1_000_000_000))
                } catch {
                    if !Task.isCancelled {
                        self.notifyFailure(error.localizedDescription)
                    }
                    return
                }
            }
        }
    }

    // MARK: - Telemetry & PI Live-Edge Rate Loop

    private func startMetricsLoopLocked() {
        let timer = DispatchSource.makeTimerSource(queue: mediaQueue)
        timer.schedule(deadline: .now() + .milliseconds(250), repeating: .milliseconds(250))
        timer.setEventHandler { [weak self] in
            self?.tickMetricsAndRateLocked()
        }
        metricsTimer = timer
        timer.resume()
    }

    private func tickMetricsAndRateLocked() {
        guard sessionHandle != nil || udpSessionHandle != nil else { return }
        let now = CACurrentMediaTime()
        let dt = max(0.05, now - lastMetricsTimestamp)
        lastMetricsTimestamp = now

        if !useMetalPath && displayLayer.sampleBufferRenderer.status == .failed {
            notifyFallback("sample_buffer_renderer_failed")
            return
        }

        let stats: FerriteDemuxStats
        var audioTracks: [AudioTrackItem] = []
        var selectedAudioIdx = 0
        if let h = sessionHandle {
            stats = ferrite_media_session_stats(h)
            if let tPtr = ferrite_media_session_audio_tracks_json(h) {
                let raw = String(cString: tPtr)
                ferrite_string_free(tPtr)
                if let resp = try? JSONDecoder().decode(AudioTrackListResponse.self, from: Data(raw.utf8)) {
                    audioTracks = resp.tracks
                    selectedAudioIdx = resp.selectedIndex
                }
            }
        } else if let u = udpSessionHandle {
            stats = ferrite_udp_session_stats(u)
            if let tPtr = ferrite_udp_session_audio_tracks_json(u) {
                let raw = String(cString: tPtr)
                ferrite_string_free(tPtr)
                if let resp = try? JSONDecoder().decode(AudioTrackListResponse.self, from: Data(raw.utf8)) {
                    audioTracks = resp.tracks
                    selectedAudioIdx = resp.selectedIndex
                }
            }
        } else {
            return
        }

        let deltaBytes = stats.bytes_received >= lastBytesSnapshot
            ? (stats.bytes_received - lastBytesSnapshot)
            : 0
        lastBytesSnapshot = stats.bytes_received
        let mbps = (Double(deltaBytes) * 8.0) / (dt * 1_000_000.0)

        var bufferedMs = 0.0
        var activeRate = synchronizer.rate
        if hasLockedClock, let maxPTS90k = highestEnqueuedPTS90k {
            let currentSec = CMTimeGetSeconds(synchronizer.currentTime())
            if currentSec.isFinite {
                let maxSec = Double(maxPTS90k) / 90_000.0
                bufferedMs = max(0.0, (maxSec - currentSec) * 1000.0)
                if !isPaused {
                    let recRate: Float
                    if let h = sessionHandle {
                        recRate = ferrite_media_session_recommended_rate(h, bufferedMs, dt)
                    } else if let u = udpSessionHandle {
                        recRate = ferrite_udp_session_recommended_rate(u, bufferedMs, dt)
                    } else {
                        recRate = 1.0
                    }
                    if abs(synchronizer.rate - recRate) >= 0.005 {
                        synchronizer.rate = recRate
                    }
                    activeRate = synchronizer.rate
                }
            }
        }

        let codec = videoCodecLabel
        let w = videoWidth
        let hPx = videoHeight
        let depth = videoBitDepth
        let interlaced = videoInterlaced
        let metal = useMetalPath
        let hdr = hdrBadgeLabel
        let audio = audioSummaryLabel

        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.delegate?.rustEngineDidUpdateMetrics(
                videoCodec: codec,
                width: w,
                height: hPx,
                bitDepth: depth,
                isInterlaced: interlaced,
                usingMetalDeinterlacer: metal,
                hdrBadge: hdr,
                audioSummary: audio,
                audioTracks: audioTracks,
                selectedAudioTrackIndex: selectedAudioIdx,
                rate: activeRate,
                bufferedMs: bufferedMs,
                bitrateMbps: mbps,
                stats: stats
            )
        }
    }

    // MARK: - C-ABI Event Handlers (thread-safe across `mediaQueue` & `ferrite-udp-rtp` worker)

    fileprivate func handleVideoFormat(
        codecId: UInt32,
        width: UInt32,
        height: UInt32,
        bitDepth: UInt8,
        isInterlaced: Bool,
        hdrMeta: UnsafePointer<FerriteVideoHdrMetadata>?,
        paramPtrs: UnsafePointer<UnsafePointer<UInt8>?>,
        paramSizes: UnsafePointer<Int>,
        paramCount: Int
    ) {
        switch Int32(codecId) {
        case FERRITE_VIDEO_CODEC_HEVC:
            videoCodecLabel = "HEVC (H.265)"
        case FERRITE_VIDEO_CODEC_AV1:
            videoCodecLabel = "AV1 (HW)"
        default:
            videoCodecLabel = "AVC (H.264)"
        }
        videoWidth = width
        videoHeight = height
        videoBitDepth = bitDepth
        videoInterlaced = isInterlaced

        let forceSdr = (hdrMode == .forceSdr)
        hdrBadgeLabel = CMSampleBufferBuilder.hdrBadge(
            from: hdrMeta,
            bitDepth: bitDepth,
            forceSdr: forceSdr
        )

        let desc = CMSampleBufferBuilder.makeVideoFormatDescription(
            codecId: codecId,
            width: width,
            height: height,
            hdrMeta: hdrMeta,
            forceSdrToneMap: forceSdr,
            paramSetPtrs: paramPtrs,
            paramSetSizes: paramSizes,
            paramSetCount: paramCount
        )
        if desc == nil && Int32(codecId) == FERRITE_VIDEO_CODEC_AV1 {
            notifyFallback("av1_no_hw_decoder")
            return
        }
        videoFormatDesc = desc

        let isHdr = !forceSdr && (hdrMeta.map { Int32($0.pointee.hdr_format) != FERRITE_HDR_FORMAT_SDR } ?? false)
        let isHlg = hdrMeta.map {
            Int32($0.pointee.hdr_format) == FERRITE_HDR_FORMAT_HLG || $0.pointee.transfer_characteristics == 18
        } ?? false

        if isInterlaced, let desc, metalDeinterlacer.isAvailable {
            useMetalPath = metalDeinterlacer.configure(
                formatDescription: desc,
                isHdr: isHdr,
                isHlg: isHlg
            )
        } else {
            useMetalPath = false
        }
    }

    fileprivate func handleVideoSample(
        dataPtr: UnsafePointer<UInt8>,
        dataLen: Int,
        pts90k: Int64,
        dts90k: Int64,
        isKeyframe: Bool
    ) {
        guard let fmt = videoFormatDesc else { return }
        let isFirstFrame = !hasReportedFirstFrame && isKeyframe

        guard let sample = CMSampleBufferBuilder.makeVideoSampleBuffer(
            formatDescription: fmt,
            dataPtr: dataPtr,
            dataLen: dataLen,
            pts90k: pts90k,
            dts90k: dts90k,
            isKeyframe: isKeyframe,
            displayImmediately: isFirstFrame
        ) else { return }

        lockSynchronizerClockIfNeeded(pts90k: pts90k)
        highestEnqueuedPTS90k = max(highestEnqueuedPTS90k ?? pts90k, pts90k)

        if useMetalPath {
            metalDeinterlacer.decodeAndDeinterlace(sampleBuffer: sample)
        } else if displayLayer.sampleBufferRenderer.isReadyForMoreMediaData {
            displayLayer.sampleBufferRenderer.enqueue(sample)
        }

        if isFirstFrame {
            hasReportedFirstFrame = true
            let elapsedMs = (CACurrentMediaTime() - startTimestamp) * 1000.0
            let metal = useMetalPath
            DispatchQueue.main.async { [weak self] in
                self?.pipController?.invalidatePlaybackState()
                self?.delegate?.rustEngineDidRenderFirstKeyframe(
                    startupMs: elapsedMs,
                    usingMetalDeinterlacer: metal
                )
            }
        }
    }

    fileprivate func handleAudioFormat(
        codecId: UInt32,
        sampleRate: UInt32,
        channels: UInt8,
        samplesPerFrame: UInt32,
        cookiePtr: UnsafePointer<UInt8>?,
        cookieLen: Int
    ) {
        let codecName = CMSampleBufferBuilder.audioCodecDisplayName(codecId)
        audioSummaryLabel = "\(codecName) · \(sampleRate / 1000) kHz · \(channels)ch"
        if !CMSampleBufferBuilder.isAppleAudioToolboxSupported(codecId) {
            audioFormatDesc = nil
            return
        }
        audioFormatDesc = CMSampleBufferBuilder.makeAudioFormatDescription(
            codecId: codecId,
            sampleRate: sampleRate,
            channels: channels,
            samplesPerFrame: samplesPerFrame,
            cookiePtr: cookiePtr,
            cookieLen: cookieLen
        )
    }

    fileprivate func handleAudioSample(
        dataPtr: UnsafePointer<UInt8>,
        dataLen: Int,
        pts90k: Int64,
        sampleCount: UInt32
    ) {
        guard let fmt = audioFormatDesc else { return }
        guard let sample = CMSampleBufferBuilder.makeAudioSampleBuffer(
            formatDescription: fmt,
            dataPtr: dataPtr,
            dataLen: dataLen,
            pts90k: pts90k,
            sampleCount: sampleCount
        ) else { return }

        lockSynchronizerClockIfNeeded(pts90k: pts90k)
        highestEnqueuedPTS90k = max(highestEnqueuedPTS90k ?? pts90k, pts90k)

        if audioRenderer.isReadyForMoreMediaData {
            audioRenderer.enqueue(sample)
        }
    }

    private func lockSynchronizerClockIfNeeded(pts90k: Int64) {
        guard !hasLockedClock else { return }
        hasLockedClock = true
        let initialPTS = CMTime(value: pts90k, timescale: 90_000)
        synchronizer.setRate(isPaused ? 0.0 : 0.96, time: initialPTS)
    }

    fileprivate func notifyFallback(_ reason: String) {
        DispatchQueue.main.async { [weak self] in
            self?.delegate?.rustEngineRequiresFallback(reason: reason)
        }
    }

    private func notifyFailure(_ message: String) {
        DispatchQueue.main.async { [weak self] in
            self?.delegate?.rustEngineDidFail(message: message)
        }
    }
}

// MARK: - URLSessionDataDelegate (Continuous HTTP-TS & HTTP-FLV Push Stream)

extension RustSampleBufferEngine: URLSessionDataDelegate {
    public func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        guard dataTask == activeDataTask else {
            completionHandler(.allow)
            return
        }
        if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            completionHandler(.cancel)
            notifyFailure("Stream HTTP \(http.statusCode)")
            return
        }
        if let mime = response.mimeType?.lowercased(), mime.contains("mpegurl") {
            let originalReq = dataTask.originalRequest
            let currentHdr = hdrMode
            completionHandler(.cancel)
            if let url = response.url ?? originalReq?.url {
                start(
                    url: url,
                    mode: FERRITE_ROUTE_RUST_HLS,
                    userAgent: originalReq?.value(forHTTPHeaderField: "User-Agent"),
                    referer: originalReq?.value(forHTTPHeaderField: "Referer"),
                    hdrPreference: currentHdr
                )
            }
            return
        }
        completionHandler(.allow)
    }

    public func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard dataTask == activeDataTask, let h = sessionHandle, !data.isEmpty else { return }
        data.withUnsafeBytes { rawBuf in
            if let base = rawBuf.bindMemory(to: UInt8.self).baseAddress {
                _ = ferrite_media_session_push(h, base, rawBuf.count)
            }
        }
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didCompleteWithError error: Error?
    ) {
        guard task == activeDataTask else { return }
        if let nsErr = error as NSError?, nsErr.code == NSURLErrorCancelled {
            return
        }
        if let error {
            notifyFailure(error.localizedDescription)
        } else if let h = sessionHandle {
            _ = ferrite_media_session_flush(h)
        }
    }
}

extension RustSampleBufferEngine: AVPictureInPictureSampleBufferPlaybackDelegate {
    public func pictureInPictureController(
        _ pictureInPictureController: AVPictureInPictureController,
        setPlaying playing: Bool
    ) {
        setPaused(!playing)
    }

    public func pictureInPictureControllerTimeRangeForPlayback(
        _ pictureInPictureController: AVPictureInPictureController
    ) -> CMTimeRange {
        CMTimeRange(start: .negativeInfinity, duration: .positiveInfinity)
    }

    public func pictureInPictureControllerIsPlaybackPaused(
        _ pictureInPictureController: AVPictureInPictureController
    ) -> Bool {
        isPaused
    }

    public func pictureInPictureController(
        _ pictureInPictureController: AVPictureInPictureController,
        didTransitionToRenderSize newRenderSize: CMVideoDimensions
    ) {}

    public func pictureInPictureController(
        _ pictureInPictureController: AVPictureInPictureController,
        skipByInterval skipInterval: CMTime,
        completion completionHandler: @escaping () -> Void
    ) {
        completionHandler()
    }
}

// MARK: - C Function-Pointer Trampolines

private func rustOnVideoFormatCallback(
    userCtx: UnsafeMutableRawPointer?,
    codecId: UInt32,
    width: UInt32,
    height: UInt32,
    bitDepth: UInt8,
    isInterlaced: Bool,
    hdrMeta: UnsafePointer<FerriteVideoHdrMetadata>?,
    paramPtrs: UnsafePointer<UnsafePointer<UInt8>?>?,
    paramSizes: UnsafePointer<Int>?,
    paramCount: Int
) {
    guard let userCtx, let paramPtrs, let paramSizes else { return }
    let engine = Unmanaged<RustSampleBufferEngine>.fromOpaque(userCtx).takeUnretainedValue()
    engine.handleVideoFormat(
        codecId: codecId,
        width: width,
        height: height,
        bitDepth: bitDepth,
        isInterlaced: isInterlaced,
        hdrMeta: hdrMeta,
        paramPtrs: paramPtrs,
        paramSizes: paramSizes,
        paramCount: paramCount
    )
}

private func rustOnVideoSampleCallback(
    userCtx: UnsafeMutableRawPointer?,
    codecId: UInt32,
    dataPtr: UnsafePointer<UInt8>?,
    dataLen: Int,
    pts90k: Int64,
    dts90k: Int64,
    isKeyframe: Bool
) {
    guard let userCtx, let dataPtr else { return }
    let engine = Unmanaged<RustSampleBufferEngine>.fromOpaque(userCtx).takeUnretainedValue()
    engine.handleVideoSample(
        dataPtr: dataPtr,
        dataLen: dataLen,
        pts90k: pts90k,
        dts90k: dts90k,
        isKeyframe: isKeyframe
    )
}

private func rustOnAudioFormatCallback(
    userCtx: UnsafeMutableRawPointer?,
    codecId: UInt32,
    sampleRate: UInt32,
    channels: UInt8,
    samplesPerFrame: UInt32,
    cookiePtr: UnsafePointer<UInt8>?,
    cookieLen: Int
) {
    guard let userCtx else { return }
    let engine = Unmanaged<RustSampleBufferEngine>.fromOpaque(userCtx).takeUnretainedValue()
    engine.handleAudioFormat(
        codecId: codecId,
        sampleRate: sampleRate,
        channels: channels,
        samplesPerFrame: samplesPerFrame,
        cookiePtr: cookiePtr,
        cookieLen: cookieLen
    )
}

private func rustOnAudioSampleCallback(
    userCtx: UnsafeMutableRawPointer?,
    codecId: UInt32,
    dataPtr: UnsafePointer<UInt8>?,
    dataLen: Int,
    pts90k: Int64,
    sampleCount: UInt32
) {
    guard let userCtx, let dataPtr else { return }
    let engine = Unmanaged<RustSampleBufferEngine>.fromOpaque(userCtx).takeUnretainedValue()
    engine.handleAudioSample(
        dataPtr: dataPtr,
        dataLen: dataLen,
        pts90k: pts90k,
        sampleCount: sampleCount
    )
}

private func rustOnFallbackCallback(
    userCtx: UnsafeMutableRawPointer?,
    reasonCStr: UnsafePointer<CChar>?
) {
    guard let userCtx else { return }
    let reason = reasonCStr.map { String(cString: $0) } ?? "fallback"
    let engine = Unmanaged<RustSampleBufferEngine>.fromOpaque(userCtx).takeUnretainedValue()
    engine.notifyFallback(reason)
}
