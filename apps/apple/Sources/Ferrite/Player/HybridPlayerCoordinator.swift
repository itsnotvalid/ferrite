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
    public weak var catalogRef: RustCatalogBridge?

    public var enginePreference: EnginePreference = .autoHybrid
    public var hdrPreference: HdrModePreference = .auto
    public var decodePreference: DecodeModePreference = .auto
    public var ipStackPreference: IpStackPreference = .auto
    public var proxyMode: ProxyModePreference = .off
    public var proxyURL: String = ""
    public var smartRoutingEnabled: Bool = true
    public var backgroundPlayOffscreen: Bool = false {
        didSet { avEngine.setBackgroundPlayAllowed(backgroundPlayOffscreen) }
    }

    public var subtitlesEnabled: Bool = true
    public var preferredSubtitleLanguage: String = ""
    public var subtitleDelayMs: Int = 0
    public var subtitleScale: Float = 1.0
    public var subtitleBgOpacity: Float = 0.68
    public var availableSubtitleTracks: [SubtitleTrackItem] = []
    public var selectedSubtitleTrackIndex: Int = -1
    public var activeSubtitleText: String = ""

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
    private var smartRouteTask: Task<Void, Never>?
    private var activeAttemptURL: URL?
    private var activeUserAgent: String?
    private var activeReferer: String?
    private var activeViaProxy: Bool = false
    private var attemptedRouteIndices = Set<Int>()
    private var pausedDueToOffscreen: Bool = false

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
        smartRouteTask?.cancel()
        currentChannel = channel
        availableRoutes = routes
        activeCatchup = nil
        attemptedRouteIndices.removeAll()

        let chosenIdx = min(
            max(0, routeIndex ?? channel.preferredStreamIdx),
            max(0, routes.count - 1)
        )
        activeRouteIndex = chosenIdx

        if routeIndex == nil,
           smartRoutingEnabled,
           routes.count > 1,
           let catalog = catalogRef
        {
            isLoading = true
            let chId = channel.id
            smartRouteTask = Task.detached(priority: .userInitiated) { [weak self] in
                let sel = try? catalog.selectSmartRoute(
                    channelId: chId,
                    preferredIndex: chosenIdx,
                    timeoutMs: 850
                )
                await MainActor.run {
                    guard let self, self.currentChannel?.id == chId else { return }
                    if let sel, self.availableRoutes.indices.contains(sel.selectedIndex) {
                        self.activeRouteIndex = sel.selectedIndex
                        self.attemptedRouteIndices.insert(sel.selectedIndex)
                        let r = self.availableRoutes[sel.selectedIndex]
                        let badge = "\(sel.ipFamily)\(sel.viaProxy ? " · Proxy" : "")\(sel.latencyMs > 0 ? " · \(sel.latencyMs)ms" : "")"
                        self.startRoute(
                            urlStr: r.url,
                            userAgent: r.userAgent,
                            referer: r.referer,
                            networkBadge: badge,
                            overrideProxyURL: sel.viaProxy ? (sel.proxyUrl ?? self.proxyURL) : (self.proxyMode == .all ? self.proxyURL : "")
                        )
                    } else if self.availableRoutes.indices.contains(chosenIdx) {
                        let r = self.availableRoutes[chosenIdx]
                        self.attemptedRouteIndices.insert(chosenIdx)
                        self.startRoute(urlStr: r.url, userAgent: r.userAgent, referer: r.referer)
                    }
                }
            }
            return
        }

        if routes.indices.contains(chosenIdx) {
            attemptedRouteIndices.insert(chosenIdx)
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
        smartRouteTask?.cancel()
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
        smartRouteTask?.cancel()
        activeRouteIndex = index
        activeCatchup = nil
        attemptedRouteIndices = [index]
        catalog?.setPreferredStream(channelId: ch.id, streamIndex: index)
        let route = availableRoutes[index]
        startRoute(urlStr: route.url, userAgent: route.userAgent, referer: route.referer)
    }

    public func setEnginePreference(_ pref: EnginePreference) {
        enginePreference = pref
        restartActiveStreamIfPlaying()
    }

    public func setHdrPreference(_ pref: HdrModePreference, persistIn catalog: RustCatalogBridge? = nil) {
        guard hdrPreference != pref else { return }
        hdrPreference = pref
        if let catalog {
            _ = try? catalog.updateSettings(patchJSON: "{\"hdrPreference\":\"\(pref.code)\"}")
        }
        restartActiveStreamIfPlaying()
    }

    public func setDecodePreference(_ pref: DecodeModePreference, persistIn catalog: RustCatalogBridge? = nil) {
        guard decodePreference != pref else { return }
        decodePreference = pref
        if let catalog {
            _ = try? catalog.updateSettings(patchJSON: "{\"decodeMode\":\"\(pref.code)\"}")
        }
        restartActiveStreamIfPlaying()
    }

    public func setBackgroundPlayOffscreen(_ enabled: Bool, persistIn catalog: RustCatalogBridge? = nil) {
        backgroundPlayOffscreen = enabled
        if let catalog {
            _ = try? catalog.updateSettings(patchJSON: "{\"backgroundPlayOffscreen\":\(enabled ? "true" : "false")}")
        }
    }

    public func handleOffscreenTransition(isOffscreen: Bool) {
        guard diagnostics.activeEngine != .idle else { return }
        if isOffscreen {
            if backgroundPlayOffscreen {
                rustEngine.setOffscreenVideoSuspended(true)
            } else if isPlaying {
                pausedDueToOffscreen = true
                togglePlayPause()
            }
        } else {
            rustEngine.setOffscreenVideoSuspended(false)
            if pausedDueToOffscreen && !isPlaying {
                pausedDueToOffscreen = false
                togglePlayPause()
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

    public func selectSubtitleTrack(_ index: Int, persistIn catalog: RustCatalogBridge? = nil) {
        selectedSubtitleTrackIndex = index
        subtitlesEnabled = (index >= 0)
        if index < 0 {
            activeSubtitleText = ""
        }
        if let catalog {
            _ = try? catalog.updateSettings(patchJSON: "{\"subtitlesEnabled\":\(subtitlesEnabled ? "true" : "false")}")
        }
        if diagnostics.activeEngine == .rustSampleBuffer {
            rustEngine.selectSubtitleTrack(index)
        } else if diagnostics.activeEngine == .avPlayer {
            avEngine.setSubtitlesEnabled(subtitlesEnabled, preferredLanguage: preferredSubtitleLanguage)
        }
    }

    public func setSubtitlesEnabled(_ enabled: Bool, persistIn catalog: RustCatalogBridge? = nil) {
        if enabled {
            let targetIdx = availableSubtitleTracks.first?.index ?? 0
            selectSubtitleTrack(targetIdx, persistIn: catalog)
        } else {
            selectSubtitleTrack(-1, persistIn: catalog)
        }
    }

    public func loadExternalSubtitleText(_ raw: String, label: String, language: String) {
        subtitlesEnabled = true
        let track = SubtitleTrackItem(
            index: availableSubtitleTracks.count,
            pid: 0,
            formatId: 5,
            format: "SRT",
            language: language,
            label: label,
            hearingImpaired: false,
            teletextPage: nil
        )
        availableSubtitleTracks.append(track)
        selectedSubtitleTrackIndex = track.index
        let firstLine = raw
            .components(separatedBy: .newlines)
            .first(where: { line in
                let t = line.trimmingCharacters(in: .whitespaces)
                return !t.isEmpty && !t.contains("-->") && Int(t) == nil
            })
        if let firstLine {
            activeSubtitleText = firstLine
        }
    }

    public func adjustSubtitleDelay(deltaMs: Int, reset: Bool = false, persistIn catalog: RustCatalogBridge? = nil) {
        if reset {
            subtitleDelayMs = 0
        } else {
            subtitleDelayMs = max(-15_000, min(15_000, subtitleDelayMs + deltaMs))
        }
        rustEngine.setSubtitleDelayMs(subtitleDelayMs)
        if let catalog {
            _ = try? catalog.updateSettings(patchJSON: "{\"subtitleDelayMs\":\(subtitleDelayMs)}")
        }
    }

    public func setSubtitleScale(_ scale: Float, persistIn catalog: RustCatalogBridge? = nil) {
        subtitleScale = max(0.6, min(2.2, scale))
        if let catalog {
            _ = try? catalog.updateSettings(patchJSON: String(format: "{\"subtitleScale\":%.2f}", subtitleScale))
        }
    }

    private func restartActiveStreamIfPlaying() {
        guard let ch = currentChannel else { return }
        if let catchup = activeCatchup {
            playCatchup(channel: ch, routes: availableRoutes, context: catchup)
        } else {
            play(channel: ch, routes: availableRoutes, routeIndex: activeRouteIndex)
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
        smartRouteTask?.cancel()
        smartRouteTask = nil
        rustEngine.stop()
        avEngine.stop()
        activeCatchup = nil
        availableAudioTracks = []
        selectedAudioTrackIndex = 0
        availableSubtitleTracks = []
        selectedSubtitleTrackIndex = -1
        activeSubtitleText = ""
        isPlaying = false
        isLoading = false
        diagnostics = PlaybackDiagnostics()
    }

    // MARK: - Hybrid Routing & Circuit-Breaker Fallback

    private func startRoute(
        urlStr: String,
        userAgent: String?,
        referer: String?,
        networkBadge: String? = nil,
        overrideProxyURL: String? = nil
    ) {
        watchdogTask?.cancel()
        rustEngine.stop()
        avEngine.stop()
        errorMessage = nil

        let parsedURL: URL? = (urlStr.hasPrefix("/") || urlStr.hasPrefix("file://"))
            ? URL(fileURLWithPath: urlStr.replacingOccurrences(of: "file://", with: ""))
            : URL(string: urlStr)
        guard let url = parsedURL else {
            errorMessage = "Invalid stream URL: \(urlStr)"
            isLoading = false
            isPlaying = false
            return
        }

        activeAttemptURL = url
        activeUserAgent = userAgent
        activeReferer = referer
        let effectiveProxyURL = overrideProxyURL ?? proxyURL
        let effectiveProxyMode: ProxyModePreference = (overrideProxyURL != nil && !(overrideProxyURL!.isEmpty))
            ? .all
            : (overrideProxyURL == "" ? .off : proxyMode)
        activeViaProxy = (effectiveProxyMode != .off && !effectiveProxyURL.isEmpty)

        availableAudioTracks = []
        selectedAudioTrackIndex = 0
        availableSubtitleTracks = []
        selectedSubtitleTrackIndex = subtitlesEnabled ? 0 : -1
        activeSubtitleText = ""
        isLoading = true
        isPlaying = true
        var freshDiag = PlaybackDiagnostics()
        freshDiag.decodeBackendBadge = decodePreference.shortBadge
        freshDiag.networkBadge = networkBadge ?? "\(ipStackPreference.code.uppercased())\(activeViaProxy ? " · Proxy" : "")"
        diagnostics = freshDiag
        applyEffectiveVolume()

        let probeCode = urlStr.withCString { uCStr in
            ferrite_probe_stream(uCStr, nil, nil, 0)
        }
        let avTransportBlocked = !url.isFileURL
            && (activeViaProxy || ipStackPreference == .ipv4Only || ipStackPreference == .ipv6Only)

        if (url.isFileURL || enginePreference == .forceAVPlayer || enginePreference == .mpv)
            && probeCode != FERRITE_ROUTE_RUST_UDP_RTP
            && probeCode != FERRITE_ROUTE_RUST_FLV
        {
            if avTransportBlocked {
                errorMessage = "AVPlayer cannot enforce the configured proxy or strict IPv4/IPv6 stack; switch Engine to Auto or Rust in Preferences."
                isLoading = false
                isPlaying = false
                return
            }
            let rsn = url.isFileURL ? "local_media_direct" : (enginePreference == .mpv ? "mpv_fallback_avplayer" : "forced_by_user")
            launchAVPlayer(url: url, userAgent: userAgent, referer: referer, reason: rsn)
            return
        }

        switch probeCode {
        case FERRITE_ROUTE_RUST_HLS,
             FERRITE_ROUTE_RUST_MPEG_TS,
             FERRITE_ROUTE_RUST_FLV,
             FERRITE_ROUTE_RUST_UDP_RTP:
            launchRustEngine(
                url: url,
                mode: probeCode,
                userAgent: userAgent,
                referer: referer,
                effectiveProxyMode: effectiveProxyMode,
                effectiveProxyURL: effectiveProxyURL
            )
        default:
            let pathLower = url.path.lowercased()
            if enginePreference == .autoHybrid
                && !avTransportBlocked
                && (pathLower.hasSuffix(".mp4")
                    || pathLower.hasSuffix(".m4v")
                    || pathLower.hasSuffix(".mov")
                    || pathLower.hasSuffix(".mkv")
                    || pathLower.hasSuffix(".webm")
                    || pathLower.hasSuffix(".flac")
                    || pathLower.hasSuffix(".mp3")
                    || pathLower.hasSuffix(".wav")
                    || probeCode == FERRITE_ROUTE_NATIVE_FALLBACK)
            {
                launchAVPlayer(url: url, userAgent: userAgent, referer: referer, reason: "universal_media_direct")
            } else {
                launchRustEngine(
                    url: url,
                    mode: FERRITE_ROUTE_RUST_MPEG_TS,
                    userAgent: userAgent,
                    referer: referer,
                    effectiveProxyMode: effectiveProxyMode,
                    effectiveProxyURL: effectiveProxyURL
                )
            }
        }
    }

    private func launchRustEngine(
        url: URL,
        mode: Int32,
        userAgent: String?,
        referer: String?,
        effectiveProxyMode: ProxyModePreference,
        effectiveProxyURL: String
    ) {
        diagnostics.activeEngine = .rustSampleBuffer
        diagnostics.fallbackReason = nil
        rustEngine.start(
            url: url,
            mode: mode,
            userAgent: userAgent,
            referer: referer,
            hdrPreference: hdrPreference,
            decodePreference: decodePreference,
            ipStackPreference: ipStackPreference,
            proxyMode: effectiveProxyMode,
            proxyURL: effectiveProxyURL,
            subtitlesEnabled: subtitlesEnabled,
            subtitleDelayMs: subtitleDelayMs
        )

        let avTransportBlocked = !url.isFileURL
            && (activeViaProxy || ipStackPreference == .ipv4Only || ipStackPreference == .ipv6Only)
        let canFallbackToAVPlayer = enginePreference == .autoHybrid
            && !avTransportBlocked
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
        diagnostics.decodeBackendBadge = "HW AV"
        diagnostics.playbackRate = 1.0
        avEngine.start(
            url: url,
            userAgent: userAgent,
            referer: referer,
            subtitlesEnabled: subtitlesEnabled,
            preferredSubtitleLanguage: preferredSubtitleLanguage
        )
    }

    fileprivate func fallbackFromRustToAVPlayer(reason: String) {
        let scheme = activeAttemptURL?.scheme?.lowercased() ?? ""
        let avTransportBlocked = !(activeAttemptURL?.isFileURL ?? false)
            && (activeViaProxy || ipStackPreference == .ipv4Only || ipStackPreference == .ipv6Only)
        let canUseAV = (scheme == "http" || scheme == "https")
            && enginePreference != .forceRust
            && !avTransportBlocked
        guard canUseAV, let url = activeAttemptURL else {
            errorMessage = avTransportBlocked
                ? "Rust engine unable to decode stream (\(reason)); AVPlayer fallback skipped to honor proxy / IP stack."
                : "Rust engine unable to decode stream (\(reason))"
            isLoading = false
            return
        }
        launchAVPlayer(url: url, userAgent: activeUserAgent, referer: activeReferer, reason: reason)
    }

    fileprivate func handleTerminalStreamFailure(_ message: String) {
        if let failedURL = activeAttemptURL?.absoluteString {
            catalogRef?.reportSmartRouteResult(
                url: failedURL,
                success: false,
                latencyMs: 3_000,
                usedProxy: activeViaProxy
            )
        }
        if activeCatchup == nil, let ch = currentChannel, availableRoutes.count > 1 {
            if let failover = catalogRef?.selectFailoverRoute(channelId: ch.id, failedIndex: activeRouteIndex),
               failover.selectedIndex >= 0,
               !attemptedRouteIndices.contains(failover.selectedIndex),
               availableRoutes.indices.contains(failover.selectedIndex)
            {
                let nextIdx = failover.selectedIndex
                activeRouteIndex = nextIdx
                attemptedRouteIndices.insert(nextIdx)
                let next = availableRoutes[nextIdx]
                startRoute(
                    urlStr: next.url,
                    userAgent: next.userAgent,
                    referer: next.referer,
                    networkBadge: "Failover #\(nextIdx + 1)"
                )
                return
            }
            let seqIdx = activeRouteIndex + 1
            if availableRoutes.indices.contains(seqIdx), !attemptedRouteIndices.contains(seqIdx) {
                activeRouteIndex = seqIdx
                attemptedRouteIndices.insert(seqIdx)
                let next = availableRoutes[seqIdx]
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
            if let okURL = self.activeAttemptURL?.absoluteString {
                self.catalogRef?.reportSmartRouteResult(
                    url: okURL,
                    success: true,
                    latencyMs: UInt64(max(1.0, startupMs)),
                    usedProxy: self.activeViaProxy
                )
            }
        }
    }

    nonisolated public func rustEngineDidUpdateMetrics(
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
        rate: Float,
        bufferedMs: Double,
        bitrateMbps: Double,
        stats: FerriteDemuxStats
    ) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .rustSampleBuffer else { return }
            self.diagnostics.videoCodec = videoCodec
            self.diagnostics.decodeBackendBadge = decodeBackendBadge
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
            if self.availableSubtitleTracks != subtitleTracks {
                self.availableSubtitleTracks = subtitleTracks
            }
            self.selectedSubtitleTrackIndex = selectedSubtitleTrackIndex
            if self.activeSubtitleText != activeSubtitleText {
                self.activeSubtitleText = activeSubtitleText
            }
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
            if let okURL = self.activeAttemptURL?.absoluteString {
                self.catalogRef?.reportSmartRouteResult(
                    url: okURL,
                    success: true,
                    latencyMs: UInt64(max(1.0, startupMs)),
                    usedProxy: self.activeViaProxy
                )
            }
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
