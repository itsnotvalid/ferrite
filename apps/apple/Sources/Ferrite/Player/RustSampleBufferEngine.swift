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
    @MainActor func rustEngineRequiresFallback(reason: String)
    func rustEngineDidFail(message: String)
}

private struct QueuedMediaSample {
    let buffer: CMSampleBuffer
    let pts90k: Int64
    let isKeyframe: Bool
    var startsDiscontinuity: Bool
}

/// Persistent HTTP/2 & Keep-Alive chunked streaming client for HLS manifests and fMP4/TS segments.
/// Yields native OS-sized `Data` buffers directly from `URLSessionDataDelegate` with zero per-byte
/// Swift `AsyncBytes` overhead, allowing progressive CMAF `mdat` demuxing and instant cancellation.
private final class ChunkedHLSClient: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var session: URLSession!
    private var continuations: [Int: AsyncThrowingStream<Data, Error>.Continuation] = [:]
    private var responseContinuations: [Int: CheckedContinuation<URLResponse, Error>] = [:]
    private var tasks: [Int: URLSessionDataTask] = [:]

    init(proxyMode: ProxyModePreference, proxyURL: String) {
        super.init()
        let cfg = URLSessionConfiguration.ephemeral
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        cfg.timeoutIntervalForRequest = 15
        cfg.httpMaximumConnectionsPerHost = 4
        if let proxyDict = RustCatalogBridge.makeConnectionProxyDictionary(
            proxyMode: proxyMode,
            proxyURLString: proxyURL
        ) {
            cfg.connectionProxyDictionary = proxyDict
        }
        let opQueue = OperationQueue()
        opQueue.maxConcurrentOperationCount = 1
        opQueue.qualityOfService = .userInitiated
        session = URLSession(configuration: cfg, delegate: self, delegateQueue: opQueue)
    }

    func fetchData(for request: URLRequest) async throws -> (Data, URLResponse) {
        try await session.data(for: request)
    }

    func streamChunks(for request: URLRequest) async throws -> (AsyncThrowingStream<Data, Error>, URLResponse) {
        let task = session.dataTask(with: request)
        let taskId = task.taskIdentifier

        var streamContinuation: AsyncThrowingStream<Data, Error>.Continuation!
        let stream = AsyncThrowingStream<Data, Error>(bufferingPolicy: .unbounded) { cont in
            streamContinuation = cont
            cont.onTermination = { [weak self] _ in
                self?.cancelTask(id: taskId)
            }
        }

        let response: URLResponse = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { respCont in
                self.lock.lock()
                self.continuations[taskId] = streamContinuation
                self.responseContinuations[taskId] = respCont
                self.tasks[taskId] = task
                self.lock.unlock()
                task.resume()
            }
        } onCancel: {
            self.cancelTask(id: taskId)
        }

        return (stream, response)
    }

    func invalidateAndCancel() {
        lock.lock()
        let activeResps = responseContinuations
        let activeConts = continuations
        responseContinuations.removeAll()
        continuations.removeAll()
        tasks.removeAll()
        lock.unlock()

        for (_, rc) in activeResps {
            rc.resume(throwing: CancellationError())
        }
        for (_, cont) in activeConts {
            cont.finish()
        }
        session.invalidateAndCancel()
    }

    private func cancelTask(id: Int) {
        lock.lock()
        let task = tasks.removeValue(forKey: id)
        let rc = responseContinuations.removeValue(forKey: id)
        continuations.removeValue(forKey: id)
        lock.unlock()
        rc?.resume(throwing: CancellationError())
        task?.cancel()
    }

    func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        let id = dataTask.taskIdentifier
        lock.lock()
        let rc = responseContinuations.removeValue(forKey: id)
        lock.unlock()
        rc?.resume(returning: response)
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard !data.isEmpty else { return }
        let id = dataTask.taskIdentifier
        lock.lock()
        let cont = continuations[id]
        lock.unlock()
        cont?.yield(data)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let id = task.taskIdentifier
        lock.lock()
        tasks.removeValue(forKey: id)
        let rc = responseContinuations.removeValue(forKey: id)
        let cont = continuations.removeValue(forKey: id)
        lock.unlock()

        if let error {
            rc?.resume(throwing: error)
            cont?.finish(throwing: error)
        } else {
            rc?.resume(throwing: URLError(.badServerResponse))
            cont?.finish()
        }
    }
}

/// Low-latency custom playback engine supporting:
/// - HTTP-TS, HLS-TS, CMAF/fMP4 HLS, HTTP-FLV (`AVC`, `HEVC`, `AV1`, `Dolby Vision`), and native IPv4/IPv6 UDP/RTP Multicast sockets
/// - Pull-driven `AVSampleBufferVideoRenderer` & `AVSampleBufferAudioRenderer` sample queues with zero-drop backpressure
/// - Hardware (`AVSampleBufferVideoRenderer` / `VTDecompressionSession`) & Software (`VideoToolbox` CPU) decode switch
/// - Subtitles & Closed Captions (`CEA-608`, `EBU Teletext`, `HLS WebVTT`, `SubRip SRT`) with live PTS delay offset
/// - Off-screen audio-only playback (suspending GPU video presentation while backgrounded)
/// - Interlaced 1080i automatic GPU motion-adaptive deinterlacing (`MetalDeinterlaceEngine`)
/// - 12 native CoreAudio formats + live PMT multi-track switching
///
/// Mutable engine state is confined to `mediaQueue` (the `...Locked` methods) or the main queue,
/// and the format descriptions are guarded by `formatDescLock`, which is why the engine is
/// `@unchecked Sendable`.
public final class RustSampleBufferEngine: NSObject, @unchecked Sendable {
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
    private var isDataTaskSuspended: Bool = false
    private var hlsLoopTask: Task<Void, Never>?
    private var hlsExternalAudioTask: Task<Void, Never>?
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

    // Pull-driven FIFO sample queues (protected by `mediaQueue`) to absorb burst downloads
    // without dropping frames when `isReadyForMoreMediaData` is temporarily false.
    private var videoQueue: [QueuedMediaSample] = []
    private var videoQueueHead: Int = 0
    private var audioQueue: [QueuedMediaSample] = []
    private var audioQueueHead: Int = 0

    private var startTimestamp: CFTimeInterval = 0
    private var firstSampleTimestamp: CFTimeInterval = 0
    private var rebufferStartedTimestamp: CFTimeInterval = 0
    private var lastMetricsDispatchTimestamp: CFTimeInterval = 0
    private var hasLockedClock = false
    private var isRebuffering = false
    private var hasReportedFirstFrame = false
    private var isPaused = false
    private var isHlsStream = false
    private var isVodHlsStream = false
    private var hlsTargetDurationSec: Double = 2.0
    private var isEndOfStream = false
    private var userPlaybackSpeed: Float = 1.0
    private var configuredTargetBufferMs: Double = 550.0
    private var markNextVideoDiscontinuity = false
    private var markNextAudioDiscontinuity = false

    private var firstVideoPTS90k: Int64?
    private var firstAudioPTS90k: Int64?
    private var highestBufferedVideoPTS90k: Int64?
    private var highestBufferedAudioPTS90k: Int64?
    private var highestEnqueuedVideoPTS90k: Int64?
    private var highestEnqueuedAudioPTS90k: Int64?
    private var lastMetricsTimestamp: CFTimeInterval = 0
    private var lastBytesSnapshot: UInt64 = 0

    private var prewarmedOrigins = Set<String>()
    private var pipController: AVPictureInPictureController?
    private var sessionGeneration: UInt64 = 0

    // Forwarding proxy for URLSessionDataDelegate (which inherits Sendable).
    // URLSession invokes delegate callbacks serially on opQueue (underlyingQueue = mediaQueue,
    // maxConcurrentOperationCount = 1). `target` is only written in init, and weak loads are
    // thread-safe, so reading it from the delegate queue needs no extra locking.
    private final class WeakURLSessionDelegateProxy: NSObject, URLSessionDataDelegate, @unchecked Sendable {
        private weak var target: RustSampleBufferEngine?

        init(target: RustSampleBufferEngine) {
            self.target = target
        }

        func urlSession(
            _ session: URLSession,
            dataTask: URLSessionDataTask,
            didReceive response: URLResponse,
            completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
        ) {
            if let target {
                target.handleURLSessionResponseLocked(
                    session,
                    dataTask: dataTask,
                    didReceive: response,
                    completionHandler: completionHandler
                )
            } else {
                completionHandler(.cancel)
            }
        }
        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
            target?.handleURLSessionDataLocked(session, dataTask: dataTask, didReceive: data)
        }
        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
            target?.handleURLSessionCompleteLocked(session, task: task, didCompleteWithError: error)
        }
    }

    private var videoQueueCount: Int { videoQueue.count - videoQueueHead }
    private var audioQueueCount: Int { audioQueue.count - audioQueueHead }
    private var isVideoQueueEmpty: Bool { videoQueueHead >= videoQueue.count }
    private var isAudioQueueEmpty: Bool { audioQueueHead >= audioQueue.count }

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
        let proxy = WeakURLSessionDelegateProxy(target: self)
        urlSession = URLSession(configuration: cfg, delegate: proxy, delegateQueue: opQueue)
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

    private let mediaQueueKey = DispatchSpecificKey<UInt8>()

    private func ensureMediaQueueTagged() {
        if mediaQueue.getSpecific(key: mediaQueueKey) == nil {
            mediaQueue.setSpecific(key: mediaQueueKey, value: 1)
        }
    }

    private var isOnMediaQueue: Bool {
        DispatchQueue.getSpecific(key: mediaQueueKey) == 1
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
        ensureMediaQueueTagged()
        #if os(macOS) || os(iOS)
        let enableEdr = (hdrPreference != .forceSdr)
        if Thread.isMainThread {
            displayLayer.wantsExtendedDynamicRangeContent = enableEdr
        } else {
            DispatchQueue.main.async { [weak self] in
                self?.displayLayer.wantsExtendedDynamicRangeContent = enableEdr
            }
        }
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
            self.isHlsStream = (mode == FERRITE_ROUTE_RUST_HLS)
            self.isVodHlsStream = false
            self.hlsTargetDurationSec = 2.0
            self.isEndOfStream = false
            self.configuredTargetBufferMs = max(350.0, targetBufferMs)
            self.rebuildURLSessionLocked(proxyMode: proxyMode, proxyURL: proxyURL)

            self.startTimestamp = CACurrentMediaTime()
            self.firstSampleTimestamp = 0
            self.rebufferStartedTimestamp = 0
            self.lastMetricsTimestamp = self.startTimestamp
            self.lastMetricsDispatchTimestamp = self.startTimestamp
            self.lastBytesSnapshot = 0
            self.isPaused = false
            self.isRebuffering = false
            self.isDataTaskSuspended = false

            let selfPtr = Unmanaged.passUnretained(self).toOpaque()
            let callbacks = FerriteMediaCallbacks(
                user_ctx: selfPtr,
                on_video_format: rustOnVideoFormatCallback,
                on_video_sample: rustOnVideoSampleCallback,
                on_audio_format: rustOnAudioFormatCallback,
                on_audio_sample: rustOnAudioSampleCallback,
                on_fallback_required: rustOnFallbackCallback
            )

            // Register pull-driven renderer callbacks so AVSampleBufferVideoRenderer and
            // AVSampleBufferAudioRenderer pull smoothly from our FIFO queues without ever
            // dropping frames during burst downloads.
            self.displayLayer.sampleBufferRenderer.requestMediaDataWhenReady(on: self.mediaQueue) { [weak self] in
                self?.drainVideoQueueLocked()
            }
            self.audioRenderer.requestMediaDataWhenReady(on: self.mediaQueue) { [weak self] in
                self?.drainAudioQueueLocked()
            }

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
                self.audioQueue.removeAll(keepingCapacity: true)
                self.audioQueueHead = 0
                self.highestBufferedAudioPTS90k = nil
                self.highestEnqueuedAudioPTS90k = nil
                self.audioRenderer.flush()
                self.setAudioFormatDesc(nil)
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
                self.videoQueue.removeAll(keepingCapacity: true)
                self.videoQueueHead = 0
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
            if paused {
                self.synchronizer.rate = 0.0
            } else if self.hasLockedClock && !self.isRebuffering {
                self.synchronizer.rate = self.effectivePlaybackRateLocked()
            }
        }
    }

    public func setPlaybackSpeed(_ speed: Float) {
        let clamped = max(0.25, min(4.0, speed))
        mediaQueue.async { [weak self] in
            guard let self else { return }
            self.userPlaybackSpeed = clamped
            if self.hasLockedClock && !self.isPaused && !self.isRebuffering {
                self.synchronizer.rate = clamped
            }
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
        hlsExternalAudioTask?.cancel()
        hlsSubtitleTask?.cancel()
        activeDataTask?.cancel()
        metricsTimer?.cancel()
        displayLayer.sampleBufferRenderer.stopRequestingMediaData()
        audioRenderer.stopRequestingMediaData()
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
        sessionGeneration &+= 1
        hlsLoopTask?.cancel()
        hlsLoopTask = nil
        hlsExternalAudioTask?.cancel()
        hlsExternalAudioTask = nil
        hlsSubtitleTask?.cancel()
        hlsSubtitleTask = nil
        activeDataTask?.cancel()
        activeDataTask = nil
        isDataTaskSuspended = false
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
        displayLayer.sampleBufferRenderer.stopRequestingMediaData()
        audioRenderer.stopRequestingMediaData()
        displayLayer.sampleBufferRenderer.flush(removingDisplayedImage: false, completionHandler: nil)
        audioRenderer.flush()
        metalDeinterlacer.flushAndReset()

        videoQueue.removeAll(keepingCapacity: false)
        videoQueueHead = 0
        audioQueue.removeAll(keepingCapacity: false)
        audioQueueHead = 0

        setVideoFormatDesc(nil)
        setAudioFormatDesc(nil)
        hasLockedClock = false
        isRebuffering = false
        hasReportedFirstFrame = false
        awaitingKeyframeAfterResume = false
        isHlsStream = false
        isVodHlsStream = false
        isEndOfStream = false
        markNextVideoDiscontinuity = false
        markNextAudioDiscontinuity = false
        firstSampleTimestamp = 0
        rebufferStartedTimestamp = 0
        firstVideoPTS90k = nil
        firstAudioPTS90k = nil
        highestBufferedVideoPTS90k = nil
        highestBufferedAudioPTS90k = nil
        highestEnqueuedVideoPTS90k = nil
        highestEnqueuedAudioPTS90k = nil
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

    // MARK: - Paced HLS-TS / CMAF fMP4 & HLS WebVTT Subtitle Driver

    private func waitForHlsBufferHeadroom(highWaterMs: Double) async {
        while !Task.isCancelled {
            let shouldWait: Bool = mediaQueue.sync {
                guard self.sessionHandle != nil else { return false }
                let queuedCount = self.videoQueueCount
                if queuedCount >= 480 {
                    return true
                }
                let aheadMs = self.totalBufferedAheadMsLocked()
                if self.isPaused && aheadMs >= 2_500.0 {
                    return true
                }
                return aheadMs >= highWaterMs
            }
            if !shouldWait {
                return
            }
            try? await Task.sleep(nanoseconds: 80_000_000)
        }
    }

    private func waitForAudioBufferHeadroom(highWaterMs: Double) async {
        while !Task.isCancelled {
            let shouldWait: Bool = mediaQueue.sync {
                guard self.sessionHandle != nil else { return false }
                if self.audioQueueCount >= 900 {
                    return true
                }
                guard let maxAudPTS = self.highestBufferedAudioPTS90k else {
                    return false
                }
                let audioAheadMs: Double
                if self.hasLockedClock {
                    let curSec = CMTimeGetSeconds(self.synchronizer.currentTime())
                    audioAheadMs = curSec.isFinite ? max(0.0, (Double(maxAudPTS) / 90_000.0 - curSec) * 1000.0) : 0.0
                } else if let anchor = self.firstAudioPTS90k {
                    audioAheadMs = max(0.0, Double(maxAudPTS - anchor) / 90.0)
                } else {
                    audioAheadMs = 0.0
                }
                if self.isPaused && audioAheadMs >= 2_500.0 {
                    return true
                }
                return audioAheadMs >= highWaterMs
            }
            if !shouldWait {
                return
            }
            try? await Task.sleep(nanoseconds: 80_000_000)
        }
    }

    private func startHlsLoopLocked(
        manifestURL: URL,
        userAgent: String?,
        referer: String?,
        hdrPreferenceCode: String,
        maxHeight: UInt32,
        proxyMode: ProxyModePreference,
        proxyURL: String
    ) {
        let gen = sessionGeneration
        hlsLoopTask = Task.detached(priority: .userInitiated) { [weak self] in
            guard let hlsHandle = ferrite_hls_session_new(3) else { return }
            defer { ferrite_hls_session_free(hlsHandle) }

            let client = ChunkedHLSClient(proxyMode: proxyMode, proxyURL: proxyURL)
            defer { client.invalidateAndCancel() }

            var currentManifestURL = manifestURL
            var registeredSubRenditions = false
            var fetchedInitMapURI: String? = nil
            var consecutiveManifestErrors = 0

            while !Task.isCancelled {
                guard let self else { return }
                let pollStartedAt = CACurrentMediaTime()
                do {
                    var mReq = URLRequest(url: currentManifestURL)
                    mReq.cachePolicy = .reloadIgnoringLocalCacheData
                    Self.applyCustomHeaders(&mReq, userAgent: userAgent, referer: referer)
                    let (mData, mResp) = try await client.fetchData(for: mReq)
                    if let http = mResp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                        consecutiveManifestErrors += 1
                        if consecutiveManifestErrors >= 3 {
                            let stillCurrent = self.mediaQueue.sync { self.sessionGeneration == gen }
                            if stillCurrent && !Task.isCancelled {
                                self.notifyFailure("HLS HTTP \(http.statusCode)")
                            }
                            return
                        }
                        try await Task.sleep(nanoseconds: 400_000_000)
                        continue
                    }
                    consecutiveManifestErrors = 0
                    let effectiveManifestURL = mResp.url ?? currentManifestURL
                    currentManifestURL = effectiveManifestURL
                    guard let mText = String(data: mData, encoding: .utf8) else {
                        if !Task.isCancelled { self.notifyFallback("invalid_hls_utf8", generation: gen) }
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
                                    guard self.sessionGeneration == gen, let h = self.sessionHandle else { return }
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
                                let stillCurrent = self.mediaQueue.sync { self.sessionGeneration == gen }
                                if stillCurrent {
                                    DispatchQueue.main.async { [weak self] in
                                        self?.delegate?.rustEngineDidDiscoverHlsVariants(opts)
                                    }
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
                        if let audioURI = action.audioUri {
                            guard let audioURL = URL(string: audioURI) else {
                                if !Task.isCancelled { self.notifyFallback("hls_external_audio", generation: gen) }
                                return
                            }
                            self.mediaQueue.async { [weak self] in
                                guard let self, self.sessionGeneration == gen else { return }
                                self.startHlsExternalAudioFetcherLocked(
                                    audioManifestURL: audioURL,
                                    userAgent: userAgent,
                                    referer: referer,
                                    proxyMode: proxyMode,
                                    proxyURL: proxyURL
                                )
                            }
                        }
                        currentManifestURL = nextURL
                        continue
                    }

                    if action.kind == "fallback" {
                        if !Task.isCancelled { self.notifyFallback(action.reason ?? "hls_fallback", generation: gen) }
                        return
                    }

                    let targetDur = max(0.5, action.targetDuration ?? 2.0)
                    let isVod = (action.isEndlist == true)
                    self.mediaQueue.async { [weak self] in
                        guard let self, self.sessionGeneration == gen else { return }
                        self.hlsTargetDurationSec = targetDur
                        self.isVodHlsStream = isVod
                    }

                    if let mapURI = action.initMapUri, mapURI != fetchedInitMapURI {
                        guard let mapURL = URL(string: mapURI) else {
                            if !Task.isCancelled { self.notifyFallback("fmp4_hls", generation: gen) }
                            return
                        }
                        var mapReq = URLRequest(url: mapURL)
                        Self.applyCustomHeaders(&mapReq, userAgent: userAgent, referer: referer)
                        let (mapBytes, mapResp) = try await client.fetchData(for: mapReq)
                        if Task.isCancelled { return }
                        guard let http = mapResp as? HTTPURLResponse,
                              (200..<300).contains(http.statusCode), !mapBytes.isEmpty else {
                            if !Task.isCancelled { self.notifyFallback("fmp4_hls", generation: gen) }
                            return
                        }
                        let ready = self.mediaQueue.sync {
                            guard !Task.isCancelled, self.sessionGeneration == gen, let h = self.sessionHandle else { return false }
                            return mapBytes.withUnsafeBytes { rawBuf in
                                ferrite_media_session_set_fmp4_init(
                                    h, rawBuf.bindMemory(to: UInt8.self).baseAddress, rawBuf.count
                                )
                            }
                        }
                        guard ready else {
                            if !Task.isCancelled { self.notifyFallback("fmp4_hls", generation: gen) }
                            return
                        }
                        fetchedInitMapURI = mapURI
                    }

                    let segments = action.segments ?? []
                    let highWaterMs = isVod
                        ? 10_000.0
                        : max(8_000.0, targetDur * 2.5 * 1000.0)

                    for seg in segments {
                        if Task.isCancelled { return }
                        await self.waitForHlsBufferHeadroom(highWaterMs: highWaterMs)
                        if Task.isCancelled { return }
                        guard let segURL = URL(string: seg.uri) else { continue }

                        var segReq = URLRequest(url: segURL)
                        Self.applyCustomHeaders(&segReq, userAgent: userAgent, referer: referer)
                        let (chunkStream, segResp): (AsyncThrowingStream<Data, Error>, URLResponse)
                        do {
                            (chunkStream, segResp) = try await client.streamChunks(for: segReq)
                        } catch {
                            if Task.isCancelled { return }
                            continue
                        }
                        if let http = segResp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                            continue
                        }
                        if Task.isCancelled { return }

                        let segAlive: Bool = self.mediaQueue.sync {
                            guard self.sessionGeneration == gen, let h = self.sessionHandle else { return false }
                            if seg.discontinuity {
                                self.markNextVideoDiscontinuity = true
                                self.markNextAudioDiscontinuity = true
                            }
                            ferrite_media_session_notify_segment(h, seg.discontinuity)
                            return true
                        }
                        if !segAlive { return }

                        do {
                            for try await dataChunk in chunkStream {
                                if Task.isCancelled { return }
                                if dataChunk.isEmpty { continue }
                                let pushed: Bool = self.mediaQueue.sync {
                                    guard self.sessionGeneration == gen, let h = self.sessionHandle else { return false }
                                    dataChunk.withUnsafeBytes { rawBuf in
                                        if let base = rawBuf.bindMemory(to: UInt8.self).baseAddress {
                                            _ = ferrite_media_session_push(h, base, rawBuf.count)
                                        }
                                    }
                                    return true
                                }
                                if !pushed { return }
                            }
                        } catch {
                            if Task.isCancelled { return }
                            continue
                        }

                        if Task.isCancelled { return }
                        let flushed: Bool = self.mediaQueue.sync {
                            guard self.sessionGeneration == gen, let h = self.sessionHandle else { return false }
                            _ = ferrite_media_session_flush(h)
                            return true
                        }
                        if !flushed { return }
                    }

                    if isVod {
                        self.mediaQueue.async { [weak self] in
                            guard let self, self.sessionGeneration == gen else { return }
                            self.isEndOfStream = true
                            self.evaluateClockAndBufferingLocked(now: CACurrentMediaTime())
                        }
                        return
                    }

                    // Measure reload interval from when the manifest request STARTED (RFC 8216),
                    // never sleeping a full `targetDuration` after segment downloads finish.
                    let elapsed = CACurrentMediaTime() - pollStartedAt
                    let minPollPeriod = segments.isEmpty
                        ? max(0.35, min(1.0, targetDur * 0.25))
                        : max(0.45, min(2.0, targetDur * 0.45))
                    let remainingSleep = minPollPeriod - elapsed
                    if remainingSleep > 0.05 {
                        try await Task.sleep(nanoseconds: UInt64(remainingSleep * 1_000_000_000))
                    }
                } catch {
                    if Task.isCancelled { return }
                    consecutiveManifestErrors += 1
                    if consecutiveManifestErrors >= 3 {
                        let stillCurrent = self.mediaQueue.sync { self.sessionGeneration == gen }
                        if stillCurrent && !Task.isCancelled {
                            self.notifyFailure(error.localizedDescription)
                        }
                        return
                    }
                    try? await Task.sleep(nanoseconds: 400_000_000)
                }
            }
        }
    }

    private func startHlsExternalAudioFetcherLocked(
        audioManifestURL: URL,
        userAgent: String?,
        referer: String?,
        proxyMode: ProxyModePreference,
        proxyURL: String
    ) {
        hlsExternalAudioTask?.cancel()
        let gen = sessionGeneration
        hlsExternalAudioTask = Task.detached(priority: .userInitiated) { [weak self] in
            var failure: String? = "hls_external_audio"
            defer {
                if let failure, !Task.isCancelled {
                    self?.notifyFallback(failure, generation: gen)
                }
            }
            guard let audioHls = ferrite_hls_session_new(3) else { return }
            defer { ferrite_hls_session_free(audioHls) }

            let client = ChunkedHLSClient(proxyMode: proxyMode, proxyURL: proxyURL)
            defer { client.invalidateAndCancel() }

            var currentAudioURL = audioManifestURL
            var fetchedAudioInitMapURI: String? = nil
            var consecutiveErrors = 0

            while !Task.isCancelled {
                guard let self else { return }
                let pollStartedAt = CACurrentMediaTime()
                do {
                    var req = URLRequest(url: currentAudioURL)
                    req.cachePolicy = .reloadIgnoringLocalCacheData
                    Self.applyCustomHeaders(&req, userAgent: userAgent, referer: referer)
                    let (mData, mResp) = try await client.fetchData(for: req)
                    if let http = mResp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                        consecutiveErrors += 1
                        if consecutiveErrors >= 4 { return }
                        try await Task.sleep(nanoseconds: 400_000_000)
                        continue
                    }
                    let effectiveURL = mResp.url ?? currentAudioURL
                    currentAudioURL = effectiveURL
                    guard let mText = String(data: mData, encoding: .utf8),
                          mText.trimmingCharacters(in: .whitespacesAndNewlines.union(CharacterSet(charactersIn: "\u{FEFF}"))).hasPrefix("#EXTM3U")
                    else { return }

                    let rawPtr = effectiveURL.absoluteString.withCString { uCStr in
                        mText.withCString { tCStr in
                            ferrite_hls_session_ingest_json(audioHls, uCStr, tCStr, 0)
                        }
                    }
                    guard let rawPtr else { return }
                    let jsonStr = String(cString: rawPtr)
                    ferrite_string_free(rawPtr)

                    let action = try JSONDecoder().decode(HlsIngestResponse.self, from: Data(jsonStr.utf8))
                    guard action.kind == "segments" else {
                        failure = action.reason ?? "hls_external_audio"
                        return
                    }
                    consecutiveErrors = 0

                    let targetDur = max(0.5, action.targetDuration ?? 2.0)
                    let isVod = (action.isEndlist == true)

                    if let mapURI = action.initMapUri, mapURI != fetchedAudioInitMapURI {
                        guard let mapURL = URL(string: mapURI) else { return }
                        var mapReq = URLRequest(url: mapURL)
                        Self.applyCustomHeaders(&mapReq, userAgent: userAgent, referer: referer)
                        // Ingestion already consumed the segment list. A re-poll cannot recover it.
                        guard let (mapBytes, mapResp) = try? await client.fetchData(for: mapReq) else { return }
                        if Task.isCancelled { return }
                        guard let http = mapResp as? HTTPURLResponse,
                              (200..<300).contains(http.statusCode), !mapBytes.isEmpty else {
                            return
                        }
                        let ready = self.mediaQueue.sync {
                            guard !Task.isCancelled, self.sessionGeneration == gen, let h = self.sessionHandle else { return false }
                            return mapBytes.withUnsafeBytes { rawBuf in
                                ferrite_media_session_set_external_audio_fmp4_init(
                                    h, rawBuf.bindMemory(to: UInt8.self).baseAddress, rawBuf.count
                                )
                            }
                        }
                        if !ready { return }
                        fetchedAudioInitMapURI = mapURI
                    }

                    let segments = action.segments ?? []
                    let highWaterMs = isVod
                        ? 10_000.0
                        : max(8_000.0, targetDur * 2.5 * 1000.0)

                    for seg in segments {
                        if Task.isCancelled { return }
                        await self.waitForAudioBufferHeadroom(highWaterMs: highWaterMs)
                        if Task.isCancelled { return }
                        guard let segURL = URL(string: seg.uri) else { return }

                        var segReq = URLRequest(url: segURL)
                        Self.applyCustomHeaders(&segReq, userAgent: userAgent, referer: referer)
                        let (chunkStream, segResp): (AsyncThrowingStream<Data, Error>, URLResponse)
                        do {
                            (chunkStream, segResp) = try await client.streamChunks(for: segReq)
                        } catch {
                            return
                        }
                        if let http = segResp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                            return
                        }
                        if Task.isCancelled { return }

                        let segAlive: Bool = self.mediaQueue.sync {
                            guard self.sessionGeneration == gen, let h = self.sessionHandle else { return false }
                            if seg.discontinuity {
                                self.markNextAudioDiscontinuity = true
                            }
                            ferrite_media_session_notify_external_audio_segment(h, seg.discontinuity)
                            return true
                        }
                        if !segAlive { return }

                        do {
                            for try await dataChunk in chunkStream {
                                if Task.isCancelled { return }
                                if dataChunk.isEmpty { continue }
                                let pushed: Bool = self.mediaQueue.sync {
                                    guard self.sessionGeneration == gen, let h = self.sessionHandle else { return false }
                                    return dataChunk.withUnsafeBytes { rawBuf in
                                        ferrite_media_session_push_external_audio(
                                            h, rawBuf.bindMemory(to: UInt8.self).baseAddress, rawBuf.count
                                        ) == 0
                                    }
                                }
                                if !pushed { return }
                            }
                        } catch {
                            return
                        }

                        if Task.isCancelled { return }
                        let flushed: Bool = self.mediaQueue.sync {
                            guard self.sessionGeneration == gen, let h = self.sessionHandle else { return false }
                            return ferrite_media_session_flush_external_audio(h) == 0
                        }
                        if !flushed { return }
                    }

                    if isVod {
                        failure = nil
                        return
                    }

                    let elapsed = CACurrentMediaTime() - pollStartedAt
                    let minPollPeriod = segments.isEmpty
                        ? max(0.35, min(1.0, targetDur * 0.25))
                        : max(0.45, min(2.0, targetDur * 0.45))
                    let remainingSleep = minPollPeriod - elapsed
                    if remainingSleep > 0.05 {
                        try await Task.sleep(nanoseconds: UInt64(remainingSleep * 1_000_000_000))
                    }
                } catch {
                    if Task.isCancelled { return }
                    consecutiveErrors += 1
                    if consecutiveErrors >= 4 { return }
                    try? await Task.sleep(nanoseconds: 400_000_000)
                }
            }
        }
    }

    private func startHlsSubtitleFetcherLocked(rendition: HlsSubtitleRenditionItem) {
        hlsSubtitleTask?.cancel()
        guard let playlistURL = URL(string: rendition.uri) else { return }
        let pMode = proxyMode
        let pURL = proxyURLString
        let gen = sessionGeneration

        hlsSubtitleTask = Task.detached(priority: .utility) { [weak self] in
            guard let subHls = ferrite_hls_session_new(2) else { return }
            defer { ferrite_hls_session_free(subHls) }
            let fetchSession = Self.makeAsyncSession(proxyMode: pMode, proxyURL: pURL)
            defer {
                if fetchSession !== URLSession.shared {
                    fetchSession.finishTasksAndInvalidate()
                }
            }

            while !Task.isCancelled {
                guard let self else { return }
                do {
                    var req = URLRequest(url: playlistURL)
                    req.cachePolicy = .reloadIgnoringLocalCacheData
                    let (data, _) = try await fetchSession.data(for: req)
                    guard let body = String(data: data, encoding: .utf8) else { break }

                    if body.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix("WEBVTT") {
                        self.mediaQueue.sync {
                            guard self.sessionGeneration == gen, let h = self.sessionHandle else { return }
                            let basePts = self.highestBufferedVideoPTS90k ?? self.highestBufferedAudioPTS90k ?? 0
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
                            let alive: Bool = self.mediaQueue.sync {
                                guard self.sessionGeneration == gen, let h = self.sessionHandle else { return false }
                                let basePts = self.highestBufferedVideoPTS90k ?? self.highestBufferedAudioPTS90k ?? 0
                                _ = vttText.withCString { cStr in
                                    ferrite_media_session_push_subtitle_text(h, cStr, basePts)
                                }
                                return true
                            }
                            if !alive { return }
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

    // MARK: - Telemetry, Buffering State Machine & Live-Edge Rate Loop

    private func startMetricsLoopLocked() {
        let timer = DispatchSource.makeTimerSource(queue: mediaQueue)
        timer.schedule(deadline: .now() + .milliseconds(40), repeating: .milliseconds(40))
        timer.setEventHandler { [weak self] in
            self?.tickMetricsAndRateLocked()
        }
        metricsTimer = timer
        timer.resume()
    }

    private func effectivePlaybackRateLocked() -> Float {
        if isVodHlsStream {
            return userPlaybackSpeed
        }
        if abs(userPlaybackSpeed - 1.0) > 0.01 {
            return userPlaybackSpeed
        }
        return 1.0
    }

    private func effectiveHighestBufferedPTS90kLocked() -> Int64? {
        switch (highestBufferedVideoPTS90k, highestBufferedAudioPTS90k) {
        case let (v?, a?):
            // Use the minimum track frontier so we don't over-report buffer while fMP4 video
            // precedes audio in mdat, unless one track stopped/drifted by >10s.
            if abs(v - a) > 10 * 90_000 {
                return v
            }
            return min(v, a)
        case let (v?, nil):
            return v
        case let (nil, a?):
            return a
        case (nil, nil):
            return nil
        }
    }

    private func earliestAnchorPTS90kLocked() -> Int64? {
        switch (firstVideoPTS90k, firstAudioPTS90k) {
        case let (v?, a?):
            return abs(v - a) > 10 * 90_000 ? v : min(v, a)
        case let (v?, nil):
            return v
        case let (nil, a?):
            return a
        case (nil, nil):
            return nil
        }
    }

    private func totalBufferedAheadMsLocked() -> Double {
        guard let maxPTS = effectiveHighestBufferedPTS90kLocked() else { return 0.0 }
        if hasLockedClock {
            let curSec = CMTimeGetSeconds(synchronizer.currentTime())
            guard curSec.isFinite else { return 0.0 }
            return max(0.0, (Double(maxPTS) / 90_000.0 - curSec) * 1000.0)
        } else if let anchor = earliestAnchorPTS90kLocked() {
            return max(0.0, Double(maxPTS - anchor) / 90.0)
        }
        return 0.0
    }

    private func queuedSpanMsLocked() -> Double {
        var spanMs = 0.0
        if !isVideoQueueEmpty {
            let first = videoQueue[videoQueueHead].pts90k
            let last = videoQueue[videoQueue.count - 1].pts90k
            if last > first {
                spanMs = max(spanMs, Double(last - first) / 90.0)
            }
        }
        if !isAudioQueueEmpty {
            let first = audioQueue[audioQueueHead].pts90k
            let last = audioQueue[audioQueue.count - 1].pts90k
            if last > first {
                spanMs = max(spanMs, Double(last - first) / 90.0)
            }
        }
        return spanMs
    }

    private func maybeSuspendOrResumeDataTaskLocked() {
        guard let task = activeDataTask else { return }
        let aheadMs = totalBufferedAheadMsLocked()
        if !isDataTaskSuspended && (aheadMs >= 6_000.0 || videoQueueCount >= 360 || audioQueueCount >= 600) {
            isDataTaskSuspended = true
            task.suspend()
        } else if isDataTaskSuspended && aheadMs <= 3_000.0 && videoQueueCount <= 180 && audioQueueCount <= 300 {
            isDataTaskSuspended = false
            task.resume()
        }
    }

    private func compactVideoQueueIfNeededLocked() {
        if videoQueueHead >= videoQueue.count {
            videoQueue.removeAll(keepingCapacity: true)
            videoQueueHead = 0
        } else if videoQueueHead >= 256 && videoQueueHead * 2 >= videoQueue.count {
            videoQueue.removeFirst(videoQueueHead)
            videoQueueHead = 0
        }
    }

    private func compactAudioQueueIfNeededLocked() {
        if audioQueueHead >= audioQueue.count {
            audioQueue.removeAll(keepingCapacity: true)
            audioQueueHead = 0
        } else if audioQueueHead >= 256 && audioQueueHead * 2 >= audioQueue.count {
            audioQueue.removeFirst(audioQueueHead)
            audioQueueHead = 0
        }
    }

    private func handleDiscontinuityBarrierIfReadyLocked() -> Bool {
        let videoAtBarrier = !isVideoQueueEmpty && videoQueue[videoQueueHead].startsDiscontinuity
        let audioAtBarrier = !isAudioQueueEmpty && audioQueue[audioQueueHead].startsDiscontinuity
        guard videoAtBarrier || audioAtBarrier else { return false }

        if hasLockedClock {
            let curSec = CMTimeGetSeconds(synchronizer.currentTime())
            let enqEndSec = Double(highestEnqueuedVideoPTS90k ?? highestEnqueuedAudioPTS90k ?? 0) / 90_000.0
            if curSec.isFinite && enqEndSec - curSec > 0.12 {
                // Let the pre-discontinuity frames finish rendering before flushing and re-anchoring.
                return true
            }
        }

        let newPTS: Int64
        if videoAtBarrier {
            videoQueue[videoQueueHead].startsDiscontinuity = false
            newPTS = videoQueue[videoQueueHead].pts90k
            if audioAtBarrier {
                audioQueue[audioQueueHead].startsDiscontinuity = false
            }
        } else {
            audioQueue[audioQueueHead].startsDiscontinuity = false
            newPTS = audioQueue[audioQueueHead].pts90k
        }

        displayLayer.sampleBufferRenderer.flush(removingDisplayedImage: false, completionHandler: nil)
        audioRenderer.flush()
        highestEnqueuedVideoPTS90k = newPTS
        highestEnqueuedAudioPTS90k = newPTS
        synchronizer.setRate(
            (isPaused || isRebuffering) ? 0.0 : effectivePlaybackRateLocked(),
            time: CMTime(value: newPTS, timescale: 90_000)
        )
        return false
    }

    private func drainVideoQueueLocked() {
        if useMetalPath {
            drainMetalVideoQueueLocked()
            return
        }
        let renderer = displayLayer.sampleBufferRenderer
        while !isVideoQueueEmpty && renderer.isReadyForMoreMediaData {
            if renderer.status == .failed {
                notifyFallback("sample_buffer_renderer_failed")
                return
            }
            if videoQueue[videoQueueHead].startsDiscontinuity {
                if handleDiscontinuityBarrierIfReadyLocked() {
                    break
                }
            }
            let item = videoQueue[videoQueueHead]
            videoQueueHead += 1
            if !offscreenVideoSuspended {
                renderer.enqueue(item.buffer)
            }
            highestEnqueuedVideoPTS90k = max(highestEnqueuedVideoPTS90k ?? item.pts90k, item.pts90k)
        }
        compactVideoQueueIfNeededLocked()
        maybeSuspendOrResumeDataTaskLocked()
    }

    private func drainMetalVideoQueueLocked() {
        guard useMetalPath else { return }
        if !hasLockedClock {
            // Render the very first keyframe immediately for instant startup preview.
            if !isVideoQueueEmpty && !hasReportedFirstFrame && videoQueue[videoQueueHead].isKeyframe {
                let item = videoQueue[videoQueueHead]
                videoQueueHead += 1
                metalDeinterlacer.decodeAndDeinterlace(sampleBuffer: item.buffer)
                highestEnqueuedVideoPTS90k = item.pts90k
                compactVideoQueueIfNeededLocked()
            }
            return
        }
        guard !isPaused && !isRebuffering else { return }
        let curSec = CMTimeGetSeconds(synchronizer.currentTime())
        guard curSec.isFinite else { return }
        let curPts90k = Int64(curSec * 90_000.0)
        var presented = 0
        while !isVideoQueueEmpty && presented < 4 {
            let item = videoQueue[videoQueueHead]
            if item.startsDiscontinuity {
                if handleDiscontinuityBarrierIfReadyLocked() {
                    break
                }
                return
            }
            if item.pts90k > curPts90k + 3_000 { // > 33ms in the future
                break
            }
            videoQueueHead += 1
            if !offscreenVideoSuspended {
                metalDeinterlacer.decodeAndDeinterlace(sampleBuffer: item.buffer)
            }
            highestEnqueuedVideoPTS90k = max(highestEnqueuedVideoPTS90k ?? item.pts90k, item.pts90k)
            presented += 1
        }
        compactVideoQueueIfNeededLocked()
        maybeSuspendOrResumeDataTaskLocked()
    }

    private func drainAudioQueueLocked() {
        while !isAudioQueueEmpty && audioRenderer.isReadyForMoreMediaData {
            if audioRenderer.status == .failed {
                audioRenderer.flush()
                break
            }
            if audioQueue[audioQueueHead].startsDiscontinuity {
                if handleDiscontinuityBarrierIfReadyLocked() {
                    break
                }
            }
            let item = audioQueue[audioQueueHead]
            audioQueueHead += 1
            audioRenderer.enqueue(item.buffer)
            highestEnqueuedAudioPTS90k = max(highestEnqueuedAudioPTS90k ?? item.pts90k, item.pts90k)
        }
        compactAudioQueueIfNeededLocked()
        maybeSuspendOrResumeDataTaskLocked()
    }

    private func evaluateClockAndBufferingLocked(now: CFTimeInterval) {
        if !hasLockedClock {
            guard let anchorPTS = earliestAnchorPTS90kLocked() else { return }
            let prebufferMs = totalBufferedAheadMsLocked()
            let waitedSec = firstSampleTimestamp > 0 ? (now - firstSampleTimestamp) : 0.0
            let initialTargetMs = isHlsStream ? 700.0 : min(configuredTargetBufferMs, 400.0)
            // If video arrived first (e.g. fMP4 where video precedes audio in mdat), wait briefly
            // for audio to arrive too so A/V start in sync without audio catch-up glitches.
            let waitingForAudioPartner = (videoFormatDesc != nil && audioFormatDesc != nil
                && highestBufferedAudioPTS90k == nil && waitedSec < 0.30 && !isEndOfStream)
            if !waitingForAudioPartner && (prebufferMs >= initialTargetMs || isEndOfStream || waitedSec >= 0.75) {
                hasLockedClock = true
                isRebuffering = false
                let startRate: Float = isPaused ? 0.0 : effectivePlaybackRateLocked()
                synchronizer.setRate(startRate, time: CMTime(value: anchorPTS, timescale: 90_000))
                drainVideoQueueLocked()
                drainAudioQueueLocked()
            }
            return
        }

        guard !isPaused else { return }
        let curSec = CMTimeGetSeconds(synchronizer.currentTime())
        guard curSec.isFinite else { return }

        let aheadMs = totalBufferedAheadMsLocked()

        if !isRebuffering {
            if !isEndOfStream && isVideoQueueEmpty && isAudioQueueEmpty && aheadMs <= 35.0 {
                // Renderers ran dry: pause the clock so it does not run ahead of incoming segments.
                isRebuffering = true
                rebufferStartedTimestamp = now
                synchronizer.rate = 0.0
            }
        } else {
            let rebufferWait = now - rebufferStartedTimestamp
            let resumeTargetMs: Double = isHlsStream
                ? (rebufferWait > 1.5 ? 450.0 : 1_000.0)
                : (rebufferWait > 1.5 ? 250.0 : 500.0)
            let pendingSpan = queuedSpanMsLocked()
            let nextPendingPTS: Int64? = {
                switch (
                    isVideoQueueEmpty ? nil : videoQueue[videoQueueHead].pts90k,
                    isAudioQueueEmpty ? nil : audioQueue[audioQueueHead].pts90k
                ) {
                case let (v?, a?): return abs(v - a) > 10 * 90_000 ? v : min(v, a)
                case let (v?, nil): return v
                case let (nil, a?): return a
                case (nil, nil): return nil
                }
            }()

            if aheadMs >= resumeTargetMs || pendingSpan >= resumeTargetMs || isEndOfStream {
                isRebuffering = false
                if let npts = nextPendingPTS {
                    let nextSec = Double(npts) / 90_000.0
                    if abs(nextSec - curSec) > 0.65 {
                        displayLayer.sampleBufferRenderer.flush(removingDisplayedImage: false, completionHandler: nil)
                        audioRenderer.flush()
                        highestEnqueuedVideoPTS90k = npts
                        highestEnqueuedAudioPTS90k = npts
                        synchronizer.setRate(effectivePlaybackRateLocked(), time: CMTime(value: npts, timescale: 90_000))
                        drainVideoQueueLocked()
                        drainAudioQueueLocked()
                        return
                    }
                }
                synchronizer.rate = effectivePlaybackRateLocked()
                drainVideoQueueLocked()
                drainAudioQueueLocked()
            }
        }
    }

    private func tickMetricsAndRateLocked() {
        guard sessionHandle != nil || udpSessionHandle != nil else { return }
        let now = CACurrentMediaTime()

        if !useMetalPath && displayLayer.sampleBufferRenderer.status == .failed {
            notifyFallback("sample_buffer_renderer_failed")
            return
        }

        drainVideoQueueLocked()
        drainAudioQueueLocked()
        evaluateClockAndBufferingLocked(now: now)

        // Dispatch UI metrics & PI rate adjustments at ~200ms intervals while keeping the
        // 40ms timer responsive for rebuffering/discontinuity/Metal frame pacing.
        let metricsDt = now - lastMetricsDispatchTimestamp
        guard metricsDt >= 0.19 else { return }
        let dt = max(0.05, now - lastMetricsTimestamp)
        lastMetricsTimestamp = now
        lastMetricsDispatchTimestamp = now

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

        let bufferedMs = totalBufferedAheadMsLocked()
        var activeRate = synchronizer.rate
        var activeCaption = ""
        if hasLockedClock {
            let currentSec = CMTimeGetSeconds(synchronizer.currentTime())
            if currentSec.isFinite {
                if !isPaused && !isRebuffering && abs(userPlaybackSpeed - 1.0) <= 0.01 {
                    let recRate: Float
                    if isVodHlsStream {
                        recRate = 1.0
                    } else if isHlsStream {
                        // HLS naturally sawtooth-buffers 1-3 segments; avoid speeding up to 1.03x
                        // on normal segment bursts (which would starve the live edge).
                        let lowThresh = max(600.0, hlsTargetDurationSec * 350.0)
                        let highThresh = max(14_000.0, hlsTargetDurationSec * 3_500.0)
                        if bufferedMs < lowThresh {
                            recRate = 0.97
                        } else if bufferedMs > highThresh {
                            recRate = 1.02
                        } else {
                            recRate = 1.00
                        }
                    } else if let h = sessionHandle {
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

    private let formatDescLock = NSLock()

    private func setVideoFormatDesc(_ desc: CMVideoFormatDescription?) {
        formatDescLock.lock()
        videoFormatDesc = desc
        formatDescLock.unlock()
    }

    private func currentVideoFormatDesc() -> CMVideoFormatDescription? {
        formatDescLock.lock()
        let desc = videoFormatDesc
        formatDescLock.unlock()
        return desc
    }

    private func setAudioFormatDesc(_ desc: CMAudioFormatDescription?) {
        formatDescLock.lock()
        audioFormatDesc = desc
        formatDescLock.unlock()
    }

    private func currentAudioFormatDesc() -> CMAudioFormatDescription? {
        formatDescLock.lock()
        let desc = audioFormatDesc
        formatDescLock.unlock()
        return desc
    }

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
        let forceSdr = (hdrMode == .forceSdr)
        let badge = CMSampleBufferBuilder.hdrBadge(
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
        if desc != nil || Int32(codecId) != FERRITE_VIDEO_CODEC_AV1 {
            setVideoFormatDesc(desc)
        }
        let isHdr = !forceSdr && (hdrMeta.map { Int32($0.pointee.hdr_format) != FERRITE_HDR_FORMAT_SDR } ?? false)
        let isHlg = hdrMeta.map {
            Int32($0.pointee.hdr_format) == FERRITE_HDR_FORMAT_HLG || $0.pointee.transfer_characteristics == 18
        } ?? false

        let apply: () -> Void = { [weak self] in
            guard let self else { return }
            switch Int32(codecId) {
            case FERRITE_VIDEO_CODEC_HEVC:
                self.videoCodecLabel = "HEVC (H.265)"
            case FERRITE_VIDEO_CODEC_AV1:
                self.videoCodecLabel = "AV1"
            default:
                self.videoCodecLabel = "AVC (H.264)"
            }
            self.videoWidth = width
            self.videoHeight = height
            self.videoBitDepth = bitDepth
            self.videoInterlaced = isInterlaced
            self.hdrBadgeLabel = badge
            if desc == nil && Int32(codecId) == FERRITE_VIDEO_CODEC_AV1 {
                self.notifyFallback("av1_no_hw_decoder")
                return
            }

            let wantsSoftwareVT = (self.decodeMode == .software)
            if (isInterlaced || wantsSoftwareVT), let desc, self.metalDeinterlacer.isAvailable {
                self.useMetalPath = self.metalDeinterlacer.configure(
                    formatDescription: desc,
                    isHdr: isHdr,
                    isHlg: isHlg,
                    enableHardwareDecode: !wantsSoftwareVT,
                    applyDeinterlace: isInterlaced
                )
                self.decodeBadgeLabel = self.useMetalPath ? (wantsSoftwareVT ? "SW VT" : "HW Metal") : "HW Direct"
            } else {
                self.useMetalPath = false
                self.decodeBadgeLabel = "HW Direct"
            }
        }
        if isOnMediaQueue {
            apply()
        } else {
            mediaQueue.async(execute: apply)
        }
    }

    fileprivate func handleVideoSample(
        dataPtr: UnsafePointer<UInt8>,
        dataLen: Int,
        pts90k: Int64,
        dts90k: Int64,
        isKeyframe: Bool
    ) {
        guard let fmt = currentVideoFormatDesc() else { return }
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

        let enqueue: () -> Void = { [weak self] in
            guard let self else { return }
            let now = CACurrentMediaTime()
            if self.firstSampleTimestamp == 0 {
                self.firstSampleTimestamp = now
            }
            if self.firstVideoPTS90k == nil {
                self.firstVideoPTS90k = pts90k
            }
            let prevMax = self.highestBufferedVideoPTS90k
            var startsDisc = self.markNextVideoDiscontinuity
            if let prev = prevMax, abs(pts90k - prev) > 10 * 90_000 {
                startsDisc = true
            }
            self.markNextVideoDiscontinuity = false
            self.highestBufferedVideoPTS90k = startsDisc ? pts90k : max(prevMax ?? pts90k, pts90k)

            if self.offscreenVideoSuspended {
                self.highestEnqueuedVideoPTS90k = self.highestBufferedVideoPTS90k
                self.evaluateClockAndBufferingLocked(now: now)
                return
            }
            if self.awaitingKeyframeAfterResume {
                if !isKeyframe { return }
                self.awaitingKeyframeAfterResume = false
            }

            // Hard safety cap (~30s at 60fps) for non-flow-controlled UDP bursts; drops only up to next keyframe.
            if self.videoQueueCount >= 1800 {
                var dropIdx = self.videoQueueHead + 1
                while dropIdx < self.videoQueue.count && !self.videoQueue[dropIdx].isKeyframe {
                    dropIdx += 1
                }
                if dropIdx < self.videoQueue.count {
                    self.videoQueueHead = dropIdx
                    self.compactVideoQueueIfNeededLocked()
                }
            }

            self.videoQueue.append(QueuedMediaSample(
                buffer: sample,
                pts90k: pts90k,
                isKeyframe: isKeyframe,
                startsDiscontinuity: startsDisc
            ))
            self.drainVideoQueueLocked()
            self.evaluateClockAndBufferingLocked(now: now)

            if isFirstFrame && !self.hasReportedFirstFrame {
                self.hasReportedFirstFrame = true
                let elapsedMs = (now - self.startTimestamp) * 1000.0
                let metal = self.useMetalPath
                DispatchQueue.main.async { [weak self] in
                    self?.pipController?.invalidatePlaybackState()
                    self?.delegate?.rustEngineDidRenderFirstKeyframe(
                        startupMs: elapsedMs,
                        usingMetalDeinterlacer: metal
                    )
                }
            }
        }
        if isOnMediaQueue {
            enqueue()
        } else {
            mediaQueue.async(execute: enqueue)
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
        let summary = "\(codecName) · \(sampleRate / 1000) kHz · \(channels)ch"
        let desc: CMAudioFormatDescription?
        if CMSampleBufferBuilder.isAppleAudioToolboxSupported(codecId) {
            desc = CMSampleBufferBuilder.makeAudioFormatDescription(
                codecId: codecId,
                sampleRate: sampleRate,
                channels: channels,
                samplesPerFrame: samplesPerFrame,
                cookiePtr: cookiePtr,
                cookieLen: cookieLen
            )
        } else {
            desc = nil
        }
        setAudioFormatDesc(desc)

        let apply: () -> Void = { [weak self] in
            guard let self else { return }
            self.audioSummaryLabel = summary
        }
        if isOnMediaQueue {
            apply()
        } else {
            mediaQueue.async(execute: apply)
        }
    }

    fileprivate func handleAudioSample(
        dataPtr: UnsafePointer<UInt8>,
        dataLen: Int,
        pts90k: Int64,
        sampleCount: UInt32
    ) {
        guard let fmt = currentAudioFormatDesc() else { return }
        guard let sample = CMSampleBufferBuilder.makeAudioSampleBuffer(
            formatDescription: fmt,
            dataPtr: dataPtr,
            dataLen: dataLen,
            pts90k: pts90k,
            sampleCount: sampleCount
        ) else { return }

        let enqueue: () -> Void = { [weak self] in
            guard let self else { return }
            let now = CACurrentMediaTime()
            if self.firstSampleTimestamp == 0 {
                self.firstSampleTimestamp = now
            }
            if self.firstAudioPTS90k == nil {
                self.firstAudioPTS90k = pts90k
            }
            let prevMax = self.highestBufferedAudioPTS90k
            var startsDisc = self.markNextAudioDiscontinuity
            if let prev = prevMax, abs(pts90k - prev) > 10 * 90_000 {
                startsDisc = true
            }
            self.markNextAudioDiscontinuity = false
            self.highestBufferedAudioPTS90k = startsDisc ? pts90k : max(prevMax ?? pts90k, pts90k)

            if self.audioQueueCount >= 2400 {
                self.audioQueueHead += 120
                self.compactAudioQueueIfNeededLocked()
            }

            self.audioQueue.append(QueuedMediaSample(
                buffer: sample,
                pts90k: pts90k,
                isKeyframe: true,
                startsDiscontinuity: startsDisc
            ))
            self.drainAudioQueueLocked()
            self.evaluateClockAndBufferingLocked(now: now)
        }
        if isOnMediaQueue {
            enqueue()
        } else {
            mediaQueue.async(execute: enqueue)
        }
    }

    fileprivate func notifyFallback(_ reason: String, generation: UInt64? = nil) {
        let expected = generation ?? (isOnMediaQueue ? sessionGeneration : nil)
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            if let expected, !self.mediaQueue.sync(execute: { self.sessionGeneration == expected }) { return }
            self.delegate?.rustEngineRequiresFallback(reason: reason)
        }
    }

    private func notifyFailure(_ message: String) {
        DispatchQueue.main.async { [weak self] in
            self?.delegate?.rustEngineDidFail(message: message)
        }
    }
}

// MARK: - URLSession Push Stream Handlers (invoked via WeakURLSessionDelegateProxy on mediaQueue)

extension RustSampleBufferEngine {
    fileprivate func handleURLSessionResponseLocked(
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

    fileprivate func handleURLSessionDataLocked(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive data: Data
    ) {
        guard dataTask == activeDataTask, let h = sessionHandle, !data.isEmpty else { return }
        data.withUnsafeBytes { rawBuf in
            if let base = rawBuf.bindMemory(to: UInt8.self).baseAddress {
                _ = ferrite_media_session_push(h, base, rawBuf.count)
            }
        }
        maybeSuspendOrResumeDataTaskLocked()
    }

    fileprivate func handleURLSessionCompleteLocked(
        _ session: URLSession,
        task: URLSessionTask,
        didCompleteWithError error: Error?
    ) {
        guard task == activeDataTask else { return }
        isDataTaskSuspended = false
        if let nsErr = error as NSError?, nsErr.code == NSURLErrorCancelled {
            return
        }
        if let error {
            notifyFailure(error.localizedDescription)
        } else if let h = sessionHandle {
            _ = ferrite_media_session_flush(h)
            isEndOfStream = true
            evaluateClockAndBufferingLocked(now: CACurrentMediaTime())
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
