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
        decodeBackendBadge: String,
        width: UInt32,
        height: UInt32,
        bitDepth: UInt8,
        isInterlaced: Bool,
        usingMetalDeinterlacer: Bool,
        hdrBadge: String,
        audioSummary: String,
        audioTracks: [AudioTrackItem],
        selectedAudioTrackIndex: Int,
        subtitleTracks: [SubtitleTrackItem],
        selectedSubtitleTrackIndex: Int,
        activeSubtitleText: String,
        incomingCodec: String,
        playbackFormat: String,
        rate: Float,
        bufferedMs: Double,
        bitrateMbps: Double,
        stats: FerriteDemuxStats
    )
    func rustEngineDidDiscoverHlsVariants(_ variants: [HlsVariantOption])
    func rustEngineRequiresFallback(reason: String)
    func rustEngineDidFail(message: String)
}

/// Low-latency custom playback engine supporting:
/// - HTTP-TS, HLS-TS, HTTP-FLV (`AVC`, `HEVC`, `AV1`, `Dolby Vision`), and native IPv4/IPv6 UDP/RTP Multicast sockets
/// - Hardware (`AVSampleBufferVideoRenderer` / `VTDecompressionSession`) & Software (`VideoToolbox` CPU) decode switch
/// - Subtitles & Closed Captions (`CEA-608`, `EBU Teletext`, `HLS WebVTT`, `SubRip SRT`) with live PTS delay offset
/// - Off-screen audio-only playback (suspending GPU video presentation while backgrounded)
/// - Interlaced 1080i automatic GPU motion-adaptive deinterlacing (`MetalDeinterlaceEngine`)
/// - 12 native CoreAudio formats + live PMT multi-track switching
public final class RustSampleBufferEngine: NSObject {
    public let displayLayer = AVSampleBufferDisplayLayer()
    public let metalDeinterlacer = MetalDeinterlaceEngine()
    public let audioRenderer = AVSampleBufferAudioRenderer()
    public let synchronizer = AVSampleBufferRenderSynchronizer()

    public weak var delegate: RustSampleBufferEngineDelegate?

    private let mediaQueue = DispatchQueue(label: "io.ngjames.ferrite.rust-media", qos: .userInteractive)
    private var urlSession: URLSession!
    private var activeProxySignature: String = "off|"

    private var sessionHandle: OpaquePointer?
    private var udpSessionHandle: OpaquePointer?
    private var activeDataTask: URLSessionDataTask?
    private var hlsLoopTask: Task<Void, Never>?
    private var hlsSubtitleTask: Task<Void, Never>?
    private var metricsTimer: DispatchSourceTimer?

    private var videoFormatDesc: CMVideoFormatDescription?
    private var audioFormatDesc: CMAudioFormatDescription?
    private var hdrMode: HdrModePreference = .auto
    private var decodeMode: DecodeModePreference = .auto
    private var ipStackMode: IpStackPreference = .auto
    private var proxyMode: ProxyModePreference = .off
    private var proxyURLString: String = ""
    private var hlsMaxHeight: UInt32 = 0
    private var audioOutputModeCode: String = "auto"

    private var offscreenVideoSuspended: Bool = false
    private var awaitingKeyframeAfterResume: Bool = false

    private var subtitlesEnabled: Bool = true
    private var subtitleDelayMs: Int64 = 0
    private var subtitleCueWindow: [SubtitleCueItem] = []
    private var hlsSubtitleRenditions: [Int: HlsSubtitleRenditionItem] = [:]

    private var videoCodecLabel: String = "—"
    private var decodeBadgeLabel: String = "HW"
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
        rebuildURLSessionLocked(proxyMode: .off, proxyURL: "")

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
        urlSession?.invalidateAndCancel()
    }

    private func rebuildURLSessionLocked(proxyMode: ProxyModePreference, proxyURL: String) {
        let sig = "\(proxyMode.code)|\(proxyURL)"
        if urlSession != nil && sig == activeProxySignature {
            return
        }
        urlSession?.invalidateAndCancel()
        activeProxySignature = sig
        let cfg = URLSessionConfiguration.default
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        cfg.timeoutIntervalForRequest = 12
        cfg.httpMaximumConnectionsPerHost = 2
        if let proxyDict = RustCatalogBridge.makeConnectionProxyDictionary(
            proxyMode: proxyMode,
            proxyURLString: proxyURL
        ) {
            cfg.connectionProxyDictionary = proxyDict
        }
        let opQueue = OperationQueue()
        opQueue.underlyingQueue = mediaQueue
        opQueue.maxConcurrentOperationCount = 1
        urlSession = URLSession(configuration: cfg, delegate: self, delegateQueue: opQueue)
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
        decodePreference: DecodeModePreference = .auto,
        ipStackPreference: IpStackPreference = .auto,
        proxyMode: ProxyModePreference = .off,
        proxyURL: String = "",
        subtitlesEnabled: Bool = true,
        subtitleDelayMs: Int = 0,
        hlsMaxHeight: UInt32 = 0,
        audioOutputMode: String = "auto",
        targetBufferMs: Double = 550.0
    ) {
        #if os(macOS) || os(iOS)
        displayLayer.wantsExtendedDynamicRangeContent = (hdrPreference != .forceSdr)
        #endif

        mediaQueue.async { [weak self] in
            guard let self else { return }
            self.teardownLocked()
            self.hdrMode = hdrPreference
            self.decodeMode = decodePreference
            self.ipStackMode = ipStackPreference
            self.proxyMode = proxyMode
            self.proxyURLString = proxyURL
            self.subtitlesEnabled = subtitlesEnabled
            self.subtitleDelayMs = Int64(subtitleDelayMs)
            self.hlsMaxHeight = hlsMaxHeight
            self.audioOutputModeCode = audioOutputMode
            self.rebuildURLSessionLocked(proxyMode: proxyMode, proxyURL: proxyURL)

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
                let ipCode = ipStackPreference.code
                self.udpSessionHandle = url.absoluteString.withCString { urlCStr in
                    ipCode.withCString { ipCStr in
                        ferrite_udp_session_start_with_ip_stack(urlCStr, targetBufferMs, ipCStr, callbacks)
                    }
                }
                if let u = self.udpSessionHandle, !subtitlesEnabled {
                    _ = ferrite_udp_session_select_subtitle_track(u, -1)
                }
                if self.udpSessionHandle == nil {
                    self.notifyFailure("Failed to bind UDP/RTP socket (\(ipCode)) for \(url.absoluteString)")
                }
                return
            }

            self.sessionHandle = url.absoluteString.withCString { urlCStr in
                ferrite_media_session_new(urlCStr, targetBufferMs, callbacks)
            }
            if let h = self.sessionHandle, !subtitlesEnabled {
                _ = ferrite_media_session_select_subtitle_track(h, -1)
            }

            if mode == FERRITE_ROUTE_RUST_HLS {
                self.startHlsLoopLocked(
                    manifestURL: url,
                    userAgent: userAgent,
                    referer: referer,
                    hdrPreferenceCode: hdrPreference.code,
                    maxHeight: hlsMaxHeight,
                    proxyMode: proxyMode,
                    proxyURL: proxyURL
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

    public func selectSubtitleTrack(_ index: Int) {
        mediaQueue.async { [weak self] in
            guard let self else { return }
            self.subtitlesEnabled = (index >= 0)
            self.subtitleCueWindow.removeAll()
            if let h = self.sessionHandle {
                _ = ferrite_media_session_select_subtitle_track(h, Int32(index))
            } else if let u = self.udpSessionHandle {
                _ = ferrite_udp_session_select_subtitle_track(u, Int32(index))
            }
            if let rend = self.hlsSubtitleRenditions[index] {
                self.startHlsSubtitleFetcherLocked(rendition: rend)
            } else {
                self.hlsSubtitleTask?.cancel()
                self.hlsSubtitleTask = nil
            }
        }
    }

    public func setSubtitleDelayMs(_ delayMs: Int) {
        mediaQueue.async { [weak self] in
            self?.subtitleDelayMs = Int64(delayMs)
        }
    }

    public func setOffscreenVideoSuspended(_ suspended: Bool) {
        mediaQueue.async { [weak self] in
            guard let self, self.offscreenVideoSuspended != suspended else { return }
            self.offscreenVideoSuspended = suspended
            if suspended {
                self.displayLayer.sampleBufferRenderer.flush(removingDisplayedImage: false, completionHandler: nil)
            } else {
                self.awaitingKeyframeAfterResume = true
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
        hlsSubtitleTask?.cancel()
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
        hlsSubtitleTask?.cancel()
        hlsSubtitleTask = nil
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
        awaitingKeyframeAfterResume = false
        highestEnqueuedPTS90k = nil
        subtitleCueWindow.removeAll()
        hlsSubtitleRenditions.removeAll()
        videoCodecLabel = "—"
        decodeBadgeLabel = "HW"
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

    private static func makeAsyncSession(proxyMode: ProxyModePreference, proxyURL: String) -> URLSession {
        guard let proxyDict = RustCatalogBridge.makeConnectionProxyDictionary(
            proxyMode: proxyMode,
            proxyURLString: proxyURL
        ) else {
            return URLSession.shared
        }
        let cfg = URLSessionConfiguration.ephemeral
        cfg.connectionProxyDictionary = proxyDict
        return URLSession(configuration: cfg)
    }

    // MARK: - Low-Latency HLS-TS & HLS WebVTT Subtitle Driver

    private func startHlsLoopLocked(
        manifestURL: URL,
        userAgent: String?,
        referer: String?,
        hdrPreferenceCode: String,
        maxHeight: UInt32,
        proxyMode: ProxyModePreference,
        proxyURL: String
    ) {
        hlsLoopTask = Task.detached(priority: .userInitiated) { [weak self] in
            guard let hlsHandle = ferrite_hls_session_new(2) else { return }
            defer { ferrite_hls_session_free(hlsHandle) }

            let fetchSession = Self.makeAsyncSession(proxyMode: proxyMode, proxyURL: proxyURL)
            defer {
                if fetchSession !== URLSession.shared {
                    fetchSession.finishTasksAndInvalidate()
                }
            }
            var currentManifestURL = manifestURL
            var registeredSubRenditions = false
            var fetchedInitMapURI: String? = nil

            while !Task.isCancelled {
                guard let self else { return }
                do {
                    var mReq = URLRequest(url: currentManifestURL)
                    mReq.cachePolicy = .reloadIgnoringLocalCacheData
                    Self.applyCustomHeaders(&mReq, userAgent: userAgent, referer: referer)
                    let (mData, mResp) = try await fetchSession.data(for: mReq)
                    if let http = mResp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                        self.notifyFailure("HLS HTTP \(http.statusCode)")
                        return
                    }
                    let effectiveManifestURL = mResp.url ?? currentManifestURL
                    currentManifestURL = effectiveManifestURL
                    guard let mText = String(data: mData, encoding: .utf8) else {
                        self.notifyFallback("invalid_hls_utf8")
                        return
                    }

                    if !registeredSubRenditions && mText.contains("#EXT-X-MEDIA:") {
                        registeredSubRenditions = true
                        let subPtr = effectiveManifestURL.absoluteString.withCString { uCStr in
                            mText.withCString { tCStr in
                                ferrite_hls_parse_subtitles_json(uCStr, tCStr)
                            }
                        }
                        if let subPtr {
                            let subJson = String(cString: subPtr)
                            ferrite_string_free(subPtr)
                            if let rends = try? JSONDecoder().decode([HlsSubtitleRenditionItem].self, from: Data(subJson.utf8)),
                               !rends.isEmpty
                            {
                                self.mediaQueue.sync {
                                    guard let h = self.sessionHandle else { return }
                                    var defaultRend: HlsSubtitleRenditionItem?
                                    for r in rends {
                                        let idx = r.name.withCString { nCStr in
                                            (r.language ?? "").withCString { lCStr in
                                                "vtt".withCString { fCStr in
                                                    Int(ferrite_media_session_register_external_subtitle(h, nCStr, lCStr, fCStr))
                                                }
                                            }
                                        }
                                        if idx >= 0 {
                                            self.hlsSubtitleRenditions[idx] = r
                                            if (r.isDefault || defaultRend == nil) && self.subtitlesEnabled {
                                                defaultRend = r
                                                _ = ferrite_media_session_select_subtitle_track(h, Int32(idx))
                                            }
                                        }
                                    }
                                    if let chosen = defaultRend {
                                        self.startHlsSubtitleFetcherLocked(rendition: chosen)
                                    }
                                }
                            }
                        }
                    }

                    if mText.contains("#EXT-X-STREAM-INF:") {
                        let varPtr = effectiveManifestURL.absoluteString.withCString { uCStr in
                            mText.withCString { tCStr in
                                ferrite_hls_parse_variants_json(uCStr, tCStr)
                            }
                        }
                        if let varPtr {
                            let varJson = String(cString: varPtr)
                            ferrite_string_free(varPtr)
                            if let opts = try? JSONDecoder().decode([HlsVariantOption].self, from: Data(varJson.utf8)), !opts.isEmpty {
                                DispatchQueue.main.async { [weak self] in
                                    self?.delegate?.rustEngineDidDiscoverHlsVariants(opts)
                                }
                            }
                        }
                    }

                    let rawPtr = effectiveManifestURL.absoluteString.withCString { uCStr in
                        mText.withCString { tCStr in
                            hdrPreferenceCode.withCString { hdrCStr in
                                ferrite_hls_session_ingest_with_options_json(hlsHandle, uCStr, tCStr, 0, maxHeight, hdrCStr)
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

                    if let mapURI = action.initMapUri, mapURI != fetchedInitMapURI {
                        guard let mapURL = URL(string: mapURI) else {
                            self.notifyFallback("fmp4_hls")
                            return
                        }
                        var mapReq = URLRequest(url: mapURL)
                        Self.applyCustomHeaders(&mapReq, userAgent: userAgent, referer: referer)
                        let (mapBytes, mapResp) = try await fetchSession.data(for: mapReq)
                        if Task.isCancelled { return }
                        guard let http = mapResp as? HTTPURLResponse,
                              (200..<300).contains(http.statusCode), !mapBytes.isEmpty else {
                            self.notifyFallback("fmp4_hls")
                            return
                        }
                        let ready = self.mediaQueue.sync {
                            guard !Task.isCancelled, let h = self.sessionHandle else { return false }
                            return mapBytes.withUnsafeBytes { rawBuf in
                                ferrite_media_session_set_fmp4_init(
                                    h, rawBuf.bindMemory(to: UInt8.self).baseAddress, rawBuf.count
                                )
                            }
                        }
                        guard ready else {
                            if !Task.isCancelled { self.notifyFallback("fmp4_hls") }
                            return
                        }
                        fetchedInitMapURI = mapURI
                    }

                    let segments = action.segments ?? []
                    for seg in segments {
                        if Task.isCancelled { return }
                        guard let segURL = URL(string: seg.uri) else { continue }

                        var segReq = URLRequest(url: segURL)
                        Self.applyCustomHeaders(&segReq, userAgent: userAgent, referer: referer)
                        let (byteStream, segResp) = try await fetchSession.bytes(for: segReq)
                        if let http = segResp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                            continue
                        }
                        if Task.isCancelled { return }

                        self.mediaQueue.sync {
                            guard let h = self.sessionHandle else { return }
                            ferrite_media_session_notify_segment(h, seg.discontinuity)
                        }

                        var chunk = [UInt8]()
                        chunk.reserveCapacity(32 * 1024)
                        for try await byte in byteStream {
                            if Task.isCancelled { return }
                            chunk.append(byte)
                            if chunk.count >= 32 * 1024 {
                                let toPush = chunk
                                chunk.removeAll(keepingCapacity: true)
                                self.mediaQueue.sync {
                                    guard let h = self.sessionHandle else { return }
                                    toPush.withUnsafeBufferPointer { buf in
                                        if let base = buf.baseAddress {
                                            _ = ferrite_media_session_push(h, base, buf.count)
                                        }
                                    }
                                }
                            }
                        }
                        if Task.isCancelled { return }
                        self.mediaQueue.sync {
                            guard let h = self.sessionHandle else { return }
                            if !chunk.isEmpty {
                                chunk.withUnsafeBufferPointer { buf in
                                    if let base = buf.baseAddress {
                                        _ = ferrite_media_session_push(h, base, buf.count)
                                    }
                                }
                            }
                            _ = ferrite_media_session_flush(h)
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

    private func startHlsSubtitleFetcherLocked(rendition: HlsSubtitleRenditionItem) {
        hlsSubtitleTask?.cancel()
        guard let playlistURL = URL(string: rendition.uri) else { return }
        let pMode = proxyMode
        let pURL = proxyURLString

        hlsSubtitleTask = Task.detached(priority: .utility) { [weak self] in
            guard let subHls = ferrite_hls_session_new(2) else { return }
            defer { ferrite_hls_session_free(subHls) }
            let fetchSession = Self.makeAsyncSession(proxyMode: pMode, proxyURL: pURL)

            while !Task.isCancelled {
                guard let self else { return }
                do {
                    var req = URLRequest(url: playlistURL)
                    req.cachePolicy = .reloadIgnoringLocalCacheData
                    let (data, _) = try await fetchSession.data(for: req)
                    guard let body = String(data: data, encoding: .utf8) else { break }

                    if body.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix("WEBVTT") {
                        self.mediaQueue.sync {
                            guard let h = self.sessionHandle else { return }
                            let basePts = self.highestEnqueuedPTS90k ?? 0
                            _ = body.withCString { cStr in
                                ferrite_media_session_push_subtitle_text(h, cStr, basePts)
                            }
                        }
                        return
                    }

                    let rawPtr = playlistURL.absoluteString.withCString { uCStr in
                        body.withCString { bCStr in
                            ferrite_hls_session_ingest_json(subHls, uCStr, bCStr, 0)
                        }
                    }
                    guard let rawPtr else { break }
                    let jsonStr = String(cString: rawPtr)
                    ferrite_string_free(rawPtr)
                    let action = try JSONDecoder().decode(HlsIngestResponse.self, from: Data(jsonStr.utf8))
                    for seg in action.segments ?? [] {
                        if Task.isCancelled { return }
                        guard let segURL = URL(string: seg.uri) else { continue }
                        let (vttData, _) = try await fetchSession.data(from: segURL)
                        if let vttText = String(data: vttData, encoding: .utf8) {
                            self.mediaQueue.sync {
                                guard let h = self.sessionHandle else { return }
                                let basePts = self.highestEnqueuedPTS90k ?? 0
                                _ = vttText.withCString { cStr in
                                    ferrite_media_session_push_subtitle_text(h, cStr, basePts)
                                }
                            }
                        }
                    }
                    if action.isEndlist == true { return }
                    let delay = max(1.0, (action.targetDuration ?? 4.0) * 0.75)
                    try await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
                } catch {
                    return
                }
            }
        }
    }

    // MARK: - Telemetry, Subtitles & PI Live-Edge Rate Loop

    private func startMetricsLoopLocked() {
        let timer = DispatchSource.makeTimerSource(queue: mediaQueue)
        timer.schedule(deadline: .now() + .milliseconds(200), repeating: .milliseconds(200))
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
        var subtitleTracks: [SubtitleTrackItem] = []
        var selectedSubIdx = -1
        var incomingCodecStr = "—"
        var playbackFormatStr = "—"

        if let h = sessionHandle {
            if let fPtr = audioOutputModeCode.withCString({ ferrite_media_session_format_stats_json(h, $0) }) {
                let raw = String(cString: fPtr)
                ferrite_string_free(fPtr)
                if let tel = try? JSONDecoder().decode(StreamFormatStatsRecord.self, from: Data(raw.utf8)) {
                    incomingCodecStr = tel.incomingCodec
                    playbackFormatStr = tel.playbackFormat
                }
            }
            stats = ferrite_media_session_stats(h)
            if let tPtr = ferrite_media_session_audio_tracks_json(h) {
                let raw = String(cString: tPtr)
                ferrite_string_free(tPtr)
                if let resp = try? JSONDecoder().decode(AudioTrackListResponse.self, from: Data(raw.utf8)) {
                    audioTracks = resp.tracks
                    selectedAudioIdx = resp.selectedIndex
                }
            }
            if let stPtr = ferrite_media_session_subtitle_tracks_json(h) {
                let raw = String(cString: stPtr)
                ferrite_string_free(stPtr)
                if let resp = try? JSONDecoder().decode(SubtitleTrackListResponse.self, from: Data(raw.utf8)) {
                    subtitleTracks = resp.tracks
                    selectedSubIdx = resp.selectedIndex
                }
            }
            if let cPtr = ferrite_media_session_poll_subtitles_json(h) {
                let raw = String(cString: cPtr)
                ferrite_string_free(cPtr)
                if raw != "[]", let newly = try? JSONDecoder().decode([SubtitleCueItem].self, from: Data(raw.utf8)) {
                    appendSubtitleCuesLocked(newly)
                }
            }
        } else if let u = udpSessionHandle {
            stats = ferrite_udp_session_stats(u)
            if let fPtr = audioOutputModeCode.withCString({ ferrite_udp_session_format_stats_json(u, $0) }) {
                let raw = String(cString: fPtr)
                ferrite_string_free(fPtr)
                if let tel = try? JSONDecoder().decode(StreamFormatStatsRecord.self, from: Data(raw.utf8)) {
                    incomingCodecStr = tel.incomingCodec
                    playbackFormatStr = tel.playbackFormat
                }
            }
            if let tPtr = ferrite_udp_session_audio_tracks_json(u) {
                let raw = String(cString: tPtr)
                ferrite_string_free(tPtr)
                if let resp = try? JSONDecoder().decode(AudioTrackListResponse.self, from: Data(raw.utf8)) {
                    audioTracks = resp.tracks
                    selectedAudioIdx = resp.selectedIndex
                }
            }
            if let stPtr = ferrite_udp_session_subtitle_tracks_json(u) {
                let raw = String(cString: stPtr)
                ferrite_string_free(stPtr)
                if let resp = try? JSONDecoder().decode(SubtitleTrackListResponse.self, from: Data(raw.utf8)) {
                    subtitleTracks = resp.tracks
                    selectedSubIdx = resp.selectedIndex
                }
            }
            if let cPtr = ferrite_udp_session_poll_subtitles_json(u) {
                let raw = String(cString: cPtr)
                ferrite_string_free(cPtr)
                if raw != "[]", let newly = try? JSONDecoder().decode([SubtitleCueItem].self, from: Data(raw.utf8)) {
                    appendSubtitleCuesLocked(newly)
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
        var activeCaption = ""
        if hasLockedClock {
            let currentSec = CMTimeGetSeconds(synchronizer.currentTime())
            if currentSec.isFinite {
                if let maxPTS90k = highestEnqueuedPTS90k {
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
                if subtitlesEnabled {
                    let targetMs = Int64(currentSec * 1000.0) - subtitleDelayMs
                    activeCaption = evaluateActiveSubtitleLocked(atMs: targetMs)
                }
            }
        }

        let codec = videoCodecLabel
        let decBadge = decodeBadgeLabel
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
                decodeBackendBadge: decBadge,
                width: w,
                height: hPx,
                bitDepth: depth,
                isInterlaced: interlaced,
                usingMetalDeinterlacer: metal,
                hdrBadge: hdr,
                audioSummary: audio,
                audioTracks: audioTracks,
                selectedAudioTrackIndex: selectedAudioIdx,
                subtitleTracks: subtitleTracks,
                selectedSubtitleTrackIndex: selectedSubIdx,
                activeSubtitleText: activeCaption,
                incomingCodec: incomingCodecStr,
                playbackFormat: playbackFormatStr,
                rate: activeRate,
                bufferedMs: bufferedMs,
                bitrateMbps: mbps,
                stats: stats
            )
        }
    }

    private func appendSubtitleCuesLocked(_ cues: [SubtitleCueItem]) {
        for cue in cues {
            if cue.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                // CEA-608 EDM / clear active screen cue
                subtitleCueWindow.removeAll { $0.startMs <= cue.startMs && $0.endMs > cue.startMs }
            } else {
                subtitleCueWindow.append(cue)
            }
        }
        if subtitleCueWindow.count > 160 {
            subtitleCueWindow.removeFirst(subtitleCueWindow.count - 160)
        }
    }

    private func evaluateActiveSubtitleLocked(atMs nowMs: Int64) -> String {
        subtitleCueWindow.removeAll { $0.endMs + 5_000 < nowMs }
        if let hit = subtitleCueWindow.last(where: { nowMs >= $0.startMs && nowMs <= $0.endMs }) {
            return hit.text
        }
        return ""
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
            videoCodecLabel = "AV1"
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

        let wantsSoftwareVT = (decodeMode == .software)
        if (isInterlaced || wantsSoftwareVT), let desc, metalDeinterlacer.isAvailable {
            useMetalPath = metalDeinterlacer.configure(
                formatDescription: desc,
                isHdr: isHdr,
                isHlg: isHlg,
                enableHardwareDecode: !wantsSoftwareVT,
                applyDeinterlace: isInterlaced
            )
            decodeBadgeLabel = useMetalPath ? (wantsSoftwareVT ? "SW VT" : "HW Metal") : "HW Direct"
        } else {
            useMetalPath = false
            decodeBadgeLabel = "HW Direct"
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
        lockSynchronizerClockIfNeeded(pts90k: pts90k)
        highestEnqueuedPTS90k = max(highestEnqueuedPTS90k ?? pts90k, pts90k)

        if offscreenVideoSuspended {
            return
        }
        if awaitingKeyframeAfterResume {
            if !isKeyframe { return }
            awaitingKeyframeAfterResume = false
        }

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
            let currentDec = decodeMode
            let currentIp = ipStackMode
            let currentPMode = proxyMode
            let currentPURL = proxyURLString
            let currentSubs = subtitlesEnabled
            let currentSubDelay = Int(subtitleDelayMs)
            let currentMaxH = hlsMaxHeight
            let currentAudMode = audioOutputModeCode
            completionHandler(.cancel)
            if let url = response.url ?? originalReq?.url {
                start(
                    url: url,
                    mode: FERRITE_ROUTE_RUST_HLS,
                    userAgent: originalReq?.value(forHTTPHeaderField: "User-Agent"),
                    referer: originalReq?.value(forHTTPHeaderField: "Referer"),
                    hdrPreference: currentHdr,
                    decodePreference: currentDec,
                    ipStackPreference: currentIp,
                    proxyMode: currentPMode,
                    proxyURL: currentPURL,
                    subtitlesEnabled: currentSubs,
                    subtitleDelayMs: currentSubDelay,
                    hlsMaxHeight: currentMaxH,
                    audioOutputMode: currentAudMode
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
