// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import CFerrite
import Foundation
import Observation

@Observable
@MainActor
public final class HybridPlayerCoordinator: Identifiable {
    public let id = UUID()
    public let rustEngine = RustSampleBufferEngine()
    public let avEngine = AVPlayerFallbackEngine()

    public var enginePreference: EnginePreference = .autoHybrid
    public var hdrPreference: HdrModePreference = .auto
    public var currentChannel: ChannelRecord?
    public var availableRoutes: [StreamRoute] = []
    public var activeRouteIndex: Int = 0
    public var availableAudioTracks: [AudioTrackItem] = []
    public var selectedAudioTrackIndex: Int = 0
    public var activeCatchup: CatchupPlaybackContext?

    public var isPlaying: Bool = false
    public var isLoading: Bool = false
    public var isMuted: Bool = false {
        didSet { applyEffectiveVolume() }
    }
    public var volume: Float = 1.0 {
        didSet { applyEffectiveVolume() }
    }
    public var errorMessage: String?
    public var showDiagnosticsHUD: Bool = true
    public var diagnostics = PlaybackDiagnostics()

    public var onCatchupFinished: ((ChannelRecord, CatchupPlaybackContext) -> Void)?

    private var watchdogTask: Task<Void, Never>?
    private var activeAttemptURL: URL?
    private var activeUserAgent: String?
    private var activeReferer: String?

    public init() {
        rustEngine.delegate = self
        avEngine.delegate = self
    }

    private func applyEffectiveVolume() {
        let effective: Float = isMuted ? 0.0 : volume
        rustEngine.setVolume(effective)
        avEngine.setVolume(effective)
    }

    public func prewarmHover(channel: ChannelRecord) {
        guard let url = URL(string: channel.activeUrl) else { return }
        rustEngine.prewarmOriginConnection(for: url)
    }

    public func play(
        channel: ChannelRecord,
        routes: [StreamRoute],
        routeIndex: Int? = nil
    ) {
        currentChannel = channel
        availableRoutes = routes
        activeCatchup = nil
        let chosenIdx = min(
            max(0, routeIndex ?? channel.preferredStreamIdx),
            max(0, routes.count - 1)
        )
        activeRouteIndex = chosenIdx

        if routes.indices.contains(chosenIdx) {
            let route = routes[chosenIdx]
            startRoute(urlStr: route.url, userAgent: route.userAgent, referer: route.referer)
        } else {
            startRoute(
                urlStr: channel.activeUrl,
                userAgent: channel.activeUserAgent,
                referer: channel.activeReferer
            )
        }
    }

    public func playCatchup(
        channel: ChannelRecord,
        routes: [StreamRoute],
        context: CatchupPlaybackContext
    ) {
        currentChannel = channel
        availableRoutes = routes
        let chosenIdx = min(max(0, channel.preferredStreamIdx), max(0, routes.count - 1))
        activeRouteIndex = chosenIdx
        activeCatchup = context

        let ua = routes.indices.contains(chosenIdx)
            ? routes[chosenIdx].userAgent
            : channel.activeUserAgent
        let ref = routes.indices.contains(chosenIdx)
            ? routes[chosenIdx].referer
            : channel.activeReferer

        startRoute(urlStr: context.catchupUrl, userAgent: ua, referer: ref)
    }

    public func returnToLive() {
        guard let ch = currentChannel else { return }
        play(channel: ch, routes: availableRoutes, routeIndex: activeRouteIndex)
    }

    public func switchRoute(to index: Int, persistIn catalog: RustCatalogBridge?) {
        guard let ch = currentChannel, availableRoutes.indices.contains(index) else { return }
        activeRouteIndex = index
        activeCatchup = nil
        catalog?.setPreferredStream(channelId: ch.id, streamIndex: index)
        let route = availableRoutes[index]
        startRoute(urlStr: route.url, userAgent: route.userAgent, referer: route.referer)
    }

    public func setEnginePreference(_ pref: EnginePreference) {
        enginePreference = pref
        if let ch = currentChannel {
            if let catchup = activeCatchup {
                playCatchup(channel: ch, routes: availableRoutes, context: catchup)
            } else {
                play(channel: ch, routes: availableRoutes, routeIndex: activeRouteIndex)
            }
        }
    }

    public func setHdrPreference(_ pref: HdrModePreference, persistIn catalog: RustCatalogBridge? = nil) {
        guard hdrPreference != pref else { return }
        hdrPreference = pref
        if let catalog {
            _ = try? catalog.updateSettings(patchJSON: "{\"hdrPreference\":\"\(pref.code)\"}")
        }
        if let ch = currentChannel {
            if let catchup = activeCatchup {
                playCatchup(channel: ch, routes: availableRoutes, context: catchup)
            } else {
                play(channel: ch, routes: availableRoutes, routeIndex: activeRouteIndex)
            }
        }
    }

    public func selectAudioTrack(_ index: Int) {
        guard index >= 0 else { return }
        selectedAudioTrackIndex = index
        if diagnostics.activeEngine == .rustSampleBuffer {
            rustEngine.selectAudioTrack(index)
        }
    }

    public func togglePlayPause() {
        guard diagnostics.activeEngine != .idle else { return }
        isPlaying.toggle()
        switch diagnostics.activeEngine {
        case .rustSampleBuffer:
            rustEngine.setPaused(!isPlaying)
        case .avPlayer:
            avEngine.setPaused(!isPlaying)
        case .idle:
            break
        }
    }

    public func togglePiP() {
        if diagnostics.activeEngine == .rustSampleBuffer {
            rustEngine.togglePictureInPicture()
        }
    }

    public func stop() {
        watchdogTask?.cancel()
        watchdogTask = nil
        rustEngine.stop()
        avEngine.stop()
        activeCatchup = nil
        availableAudioTracks = []
        selectedAudioTrackIndex = 0
        isPlaying = false
        isLoading = false
        diagnostics = PlaybackDiagnostics()
    }

    // MARK: - Hybrid Routing & Circuit-Breaker Fallback

    private func startRoute(urlStr: String, userAgent: String?, referer: String?) {
        watchdogTask?.cancel()
        rustEngine.stop()
        avEngine.stop()
        errorMessage = nil

        guard let url = URL(string: urlStr) else {
            errorMessage = "Invalid stream URL: \(urlStr)"
            isLoading = false
            isPlaying = false
            return
        }

        activeAttemptURL = url
        activeUserAgent = userAgent
        activeReferer = referer
        availableAudioTracks = []
        selectedAudioTrackIndex = 0
        isLoading = true
        isPlaying = true
        diagnostics = PlaybackDiagnostics()
        applyEffectiveVolume()

        let probeCode = urlStr.withCString { uCStr in
            ferrite_probe_stream(uCStr, nil, nil, 0)
        }

        if enginePreference == .forceAVPlayer
            && probeCode != FERRITE_ROUTE_RUST_UDP_RTP
            && probeCode != FERRITE_ROUTE_RUST_FLV
        {
            launchAVPlayer(url: url, userAgent: userAgent, referer: referer, reason: "forced_by_user")
            return
        }

        switch probeCode {
        case FERRITE_ROUTE_RUST_HLS,
             FERRITE_ROUTE_RUST_MPEG_TS,
             FERRITE_ROUTE_RUST_FLV,
             FERRITE_ROUTE_RUST_UDP_RTP:
            launchRustEngine(url: url, mode: probeCode, userAgent: userAgent, referer: referer)
        default:
            let pathLower = url.path.lowercased()
            if enginePreference == .autoHybrid
                && (pathLower.hasSuffix(".mp4") || pathLower.hasSuffix(".m4v") || pathLower.hasSuffix(".mov"))
            {
                launchAVPlayer(url: url, userAgent: userAgent, referer: referer, reason: "mp4_vod_direct")
            } else {
                launchRustEngine(url: url, mode: FERRITE_ROUTE_RUST_MPEG_TS, userAgent: userAgent, referer: referer)
            }
        }
    }

    private func launchRustEngine(url: URL, mode: Int32, userAgent: String?, referer: String?) {
        diagnostics.activeEngine = .rustSampleBuffer
        diagnostics.fallbackReason = nil
        rustEngine.start(
            url: url,
            mode: mode,
            userAgent: userAgent,
            referer: referer,
            hdrPreference: hdrPreference
        )

        let canFallbackToAVPlayer = enginePreference == .autoHybrid
            && mode != FERRITE_ROUTE_RUST_UDP_RTP
            && mode != FERRITE_ROUTE_RUST_FLV
        guard canFallbackToAVPlayer else { return }

        watchdogTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 3_500_000_000)
            guard !Task.isCancelled, let self else { return }
            if self.diagnostics.activeEngine == .rustSampleBuffer && self.diagnostics.startupLatencyMs == nil {
                self.fallbackFromRustToAVPlayer(reason: "startup_watchdog_timeout")
            }
        }
    }

    private func launchAVPlayer(url: URL, userAgent: String?, referer: String?, reason: String?) {
        watchdogTask?.cancel()
        rustEngine.stop()
        diagnostics.activeEngine = .avPlayer
        diagnostics.fallbackReason = reason
        diagnostics.videoCodec = "Apple AVPlayer"
        diagnostics.playbackRate = 1.0
        avEngine.start(url: url, userAgent: userAgent, referer: referer)
    }

    fileprivate func fallbackFromRustToAVPlayer(reason: String) {
        let scheme = activeAttemptURL?.scheme?.lowercased() ?? ""
        let canUseAV = (scheme == "http" || scheme == "https") && enginePreference != .forceRust
        guard canUseAV, let url = activeAttemptURL else {
            errorMessage = "Rust engine unable to decode stream (\(reason))"
            isLoading = false
            return
        }
        launchAVPlayer(url: url, userAgent: activeUserAgent, referer: activeReferer, reason: reason)
    }

    fileprivate func handleTerminalStreamFailure(_ message: String) {
        if activeCatchup == nil {
            let nextIdx = activeRouteIndex + 1
            if availableRoutes.indices.contains(nextIdx) {
                activeRouteIndex = nextIdx
                let next = availableRoutes[nextIdx]
                startRoute(urlStr: next.url, userAgent: next.userAgent, referer: next.referer)
                return
            }
        }
        isLoading = false
        isPlaying = false
        errorMessage = message
    }
}

extension HybridPlayerCoordinator: RustSampleBufferEngineDelegate {
    nonisolated public func rustEngineDidRenderFirstKeyframe(
        startupMs: Double,
        usingMetalDeinterlacer: Bool
    ) {
        Task { @MainActor in
            self.watchdogTask?.cancel()
            self.isLoading = false
            self.diagnostics.startupLatencyMs = startupMs
            self.diagnostics.usingMetalDeinterlacer = usingMetalDeinterlacer
        }
    }

    nonisolated public func rustEngineDidUpdateMetrics(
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
    ) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .rustSampleBuffer else { return }
            self.diagnostics.videoCodec = videoCodec
            self.diagnostics.width = width
            self.diagnostics.height = height
            self.diagnostics.bitDepth = bitDepth
            self.diagnostics.isInterlaced = isInterlaced
            self.diagnostics.usingMetalDeinterlacer = usingMetalDeinterlacer
            self.diagnostics.hdrBadge = hdrBadge
            self.diagnostics.audioSummary = audioSummary
            if self.availableAudioTracks != audioTracks {
                self.availableAudioTracks = audioTracks
            }
            self.selectedAudioTrackIndex = selectedAudioTrackIndex
            self.diagnostics.playbackRate = rate
            self.diagnostics.bufferedMs = bufferedMs
            self.diagnostics.bitrateMbps = bitrateMbps
            self.diagnostics.tsPackets = stats.ts_packets
            self.diagnostics.ccDiscontinuities = stats.cc_discontinuities
        }
    }

    nonisolated public func rustEngineRequiresFallback(reason: String) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .rustSampleBuffer else { return }
            self.fallbackFromRustToAVPlayer(reason: reason)
        }
    }

    nonisolated public func rustEngineDidFail(message: String) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .rustSampleBuffer else { return }
            let scheme = self.activeAttemptURL?.scheme?.lowercased() ?? ""
            if self.enginePreference == .autoHybrid && (scheme == "http" || scheme == "https") {
                self.fallbackFromRustToAVPlayer(reason: "network_or_demux_error")
            } else {
                self.handleTerminalStreamFailure(message)
            }
        }
    }
}

extension HybridPlayerCoordinator: AVPlayerFallbackEngineDelegate {
    nonisolated public func avPlayerDidBecomeReady(startupMs: Double, width: UInt32, height: UInt32) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .avPlayer else { return }
            self.isLoading = false
            self.diagnostics.startupLatencyMs = startupMs
            self.diagnostics.width = width
            self.diagnostics.height = height
        }
    }

    nonisolated public func avPlayerDidUpdateBitrate(mbps: Double) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .avPlayer else { return }
            self.diagnostics.bitrateMbps = mbps
        }
    }

    nonisolated public func avPlayerDidFinishPlaying() {
        Task { @MainActor in
            guard let ch = self.currentChannel, let ctx = self.activeCatchup else { return }
            self.onCatchupFinished?(ch, ctx)
        }
    }

    nonisolated public func avPlayerDidFail(message: String) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .avPlayer else { return }
            self.handleTerminalStreamFailure(message)
        }
    }
}
