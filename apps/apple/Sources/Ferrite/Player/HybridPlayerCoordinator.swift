// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import CFerrite
import Darwin
import Foundation
#if canImport(Metal)
import Metal
#endif
import Observation

private struct ExternalSubtitleCue: Sendable {
    let startSec: Double
    let endSec: Double
    let text: String
}

private final class AppleSystemTelemetrySampler {
    private var lastWall: CFAbsoluteTime = 0
    private var lastCpuSecs: Double = 0
    private var lastCpuPct: Double = 0

    func sample() -> (cpuPct: Double, memoryMb: Double, vramMb: Double?) {
        let now = CFAbsoluteTimeGetCurrent()
        var ru = rusage()
        var cpuPct = lastCpuPct
        if getrusage(RUSAGE_SELF, &ru) == 0 {
            let cpuNow = Double(ru.ru_utime.tv_sec) + Double(ru.ru_utime.tv_usec) * 1e-6
                + Double(ru.ru_stime.tv_sec) + Double(ru.ru_stime.tv_usec) * 1e-6
            if lastWall > 0 {
                let dt = now - lastWall
                if dt >= 0.2 {
                    cpuPct = min(3200.0, max(0.0, ((cpuNow - lastCpuSecs) / dt) * 100.0))
                    lastWall = now
                    lastCpuSecs = cpuNow
                    lastCpuPct = cpuPct
                }
            } else {
                lastWall = now
                lastCpuSecs = cpuNow
            }
        }

        var memMb = 0.0
        var info = mach_task_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout<mach_task_basic_info>.size / MemoryLayout<natural_t>.size)
        let kr: kern_return_t = withUnsafeMutablePointer(to: &info) { ptr in
            ptr.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { intPtr in
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), intPtr, &count)
            }
        }
        if kr == KERN_SUCCESS {
            memMb = Double(info.resident_size) / (1024.0 * 1024.0)
        }

        var vramMb: Double? = nil
        #if canImport(Metal)
        if let dev = MTLCreateSystemDefaultDevice() {
            let bytes = dev.currentAllocatedSize
            if bytes > 0 {
                vramMb = Double(bytes) / (1024.0 * 1024.0)
            }
        }
        #endif
        return (cpuPct, memMb, vramMb)
    }
}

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
    public var subtitleColor: String = "#FFFFFF"
    public var subtitleStyle: String = "boxed"
    public var subtitleFontFamily: String = "system"
    public var subtitleBold: Bool = true
    public var subtitlePosition: String = "bottom"
    public var availableSubtitleTracks: [SubtitleTrackItem] = []
    public var selectedSubtitleTrackIndex: Int = -1
    public var activeSubtitleText: String = ""

    public var currentChannel: ChannelRecord?
    public var availableRoutes: [StreamRoute] = []
    public var activeRouteIndex: Int = 0
    public var availableAudioTracks: [AudioTrackItem] = []
    public var selectedAudioTrackIndex: Int = 0
    public var activeCatchup: CatchupPlaybackContext?

    // Dedicated VOD & M3U8 Resolution State
    public var isVodPlayback: Bool = false
    public var activeMediaItemId: Int64?
    public var playbackPositionSec: Double = 0
    public var playbackDurationSec: Double = 0
    public var playbackSpeed: Float = 1.0
    public var hlsMaxHeight: Int = 0
    public var availableHlsVariants: [HlsVariantOption] = []
    public var audioOutputModeCode: String = "auto"
    private var pendingVodSeekMs: Int64 = 0
    private var lastProgressPersistedAt: CFAbsoluteTime = 0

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
    public var onUnencryptedHTTPNotice: ((URL) -> Void)?

    private var watchdogTask: Task<Void, Never>?
    private var smartRouteTask: Task<Void, Never>?
    private var systemTelemetryTask: Task<Void, Never>?
    private var externalSubtitleTask: Task<Void, Never>?
    private let systemSampler = AppleSystemTelemetrySampler()
    private var externalCues: [ExternalSubtitleCue] = []
    private var playbackStartedAt: CFAbsoluteTime = 0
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
        isVodPlayback = false
        activeMediaItemId = nil
        pendingVodSeekMs = 0
        playbackPositionSec = 0
        playbackDurationSec = 0
        availableHlsVariants = []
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
                await MainActor.run { [weak self] in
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
        isVodPlayback = false
        activeMediaItemId = nil
        pendingVodSeekMs = 0
        attemptedRouteIndices.removeAll()
        availableHlsVariants = []
        currentChannel = channel
        availableRoutes = routes
        let chosenIdx = min(max(0, channel.preferredStreamIdx), max(0, routes.count - 1))
        activeRouteIndex = chosenIdx
        attemptedRouteIndices.insert(chosenIdx)
        activeCatchup = context

        let ua = routes.indices.contains(chosenIdx)
            ? routes[chosenIdx].userAgent
            : channel.activeUserAgent
        let ref = routes.indices.contains(chosenIdx)
            ? routes[chosenIdx].referer
            : channel.activeReferer

        startRoute(urlStr: context.catchupUrl, userAgent: ua, referer: ref)
    }

    /// Plays a VOD movie, TV episode, local file, trailer, or `.m3u8` VOD stream in the dedicated Video tab
    /// without routing into Live TV, supporting automatic resume seeking and periodic SQLite progress sync.
    public func playVod(
        url: String,
        title: String,
        mediaItemId: Int64? = nil,
        resumePositionMs: Int64 = 0
    ) {
        smartRouteTask?.cancel()
        isVodPlayback = true
        activeMediaItemId = mediaItemId
        pendingVodSeekMs = max(0, resumePositionMs)
        playbackPositionSec = Double(max(0, resumePositionMs)) / 1000.0
        playbackDurationSec = 0
        availableHlsVariants = []
        activeCatchup = nil
        attemptedRouteIndices = [0]

        let vodRecord = ChannelRecord(
            id: -(mediaItemId ?? 1),
            playlistId: 0,
            name: title,
            groupName: "Video",
            tvgId: nil,
            matchedEpgId: nil,
            logoUrl: nil,
            hasCatchup: false,
            catchupDays: 0,
            isFavorite: false,
            preferredStreamIdx: 0,
            activeUrl: url,
            activeUserAgent: nil,
            activeReferer: nil,
            streamCount: 1
        )
        let route = StreamRoute(index: 0, url: url, label: "Direct", userAgent: nil, referer: nil)
        currentChannel = vodRecord
        availableRoutes = [route]
        activeRouteIndex = 0
        startRoute(urlStr: url, userAgent: nil, referer: nil)
    }

    public func seek(toSeconds seconds: Double) {
        let clamped = max(0.0, seconds)
        playbackPositionSec = clamped
        if diagnostics.activeEngine == .avPlayer {
            avEngine.seek(toSeconds: clamped)
        }
    }

    public func skip(bySeconds delta: Double) {
        if diagnostics.activeEngine == .avPlayer {
            avEngine.skip(bySeconds: delta)
            playbackPositionSec = avEngine.currentTimeSeconds()
        }
    }

    public func setPlaybackSpeed(_ speed: Float) {
        playbackSpeed = max(0.25, min(4.0, speed))
        if diagnostics.activeEngine == .avPlayer {
            avEngine.setPlaybackSpeed(playbackSpeed)
        } else if diagnostics.activeEngine == .rustSampleBuffer {
            rustEngine.setPlaybackSpeed(playbackSpeed)
        }
    }

    public func setHlsMaxHeight(_ maxHeight: Int, persistIn catalog: RustCatalogBridge? = nil) {
        let normalized = maxHeight <= 0 ? 0 : max(144, min(8640, maxHeight))
        guard hlsMaxHeight != normalized else { return }
        hlsMaxHeight = normalized
        persistSettingsPatch(["hlsMaxHeight": normalized], catalog: catalog)
        if diagnostics.activeEngine == .avPlayer {
            avEngine.setMaxResolutionHeight(normalized)
        } else if diagnostics.activeEngine == .rustSampleBuffer {
            restartActiveStreamIfPlaying()
        }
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

    private func persistSettingsPatch(_ dict: [String: Any], catalog: RustCatalogBridge?) {
        guard let catalog,
              let data = try? JSONSerialization.data(withJSONObject: dict),
              let json = String(data: data, encoding: .utf8)
        else { return }
        _ = try? catalog.updateSettings(patchJSON: json)
    }

    public func setHdrPreference(_ pref: HdrModePreference, persistIn catalog: RustCatalogBridge? = nil) {
        guard hdrPreference != pref else { return }
        hdrPreference = pref
        persistSettingsPatch(["hdrPreference": pref.code], catalog: catalog)
        restartActiveStreamIfPlaying()
    }

    public func setDecodePreference(_ pref: DecodeModePreference, persistIn catalog: RustCatalogBridge? = nil) {
        guard decodePreference != pref else { return }
        decodePreference = pref
        persistSettingsPatch(["decodeMode": pref.code], catalog: catalog)
        restartActiveStreamIfPlaying()
    }

    public func setBackgroundPlayOffscreen(_ enabled: Bool, persistIn catalog: RustCatalogBridge? = nil) {
        backgroundPlayOffscreen = enabled
        persistSettingsPatch(["backgroundPlayOffscreen": enabled], catalog: catalog)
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
        } else if diagnostics.activeEngine == .avPlayer {
            avEngine.selectAudioTrack(index: index)
        }
    }

    public func selectSubtitleTrack(_ index: Int, persistIn catalog: RustCatalogBridge? = nil) {
        selectedSubtitleTrackIndex = index
        subtitlesEnabled = (index >= 0)
        if index < 0 {
            activeSubtitleText = ""
            externalSubtitleTask?.cancel()
            externalSubtitleTask = nil
        }
        persistSettingsPatch(["subtitlesEnabled": subtitlesEnabled], catalog: catalog)
        if diagnostics.activeEngine == .rustSampleBuffer {
            rustEngine.selectSubtitleTrack(index)
        } else if diagnostics.activeEngine == .avPlayer {
            if index < 0 {
                avEngine.selectSubtitleTrack(index: -1)
            } else if !externalCues.isEmpty && availableSubtitleTracks.indices.contains(index) && availableSubtitleTracks[index].pid == 0 {
                avEngine.selectSubtitleTrack(index: -1)
                startExternalSubtitleSyncLoop()
            } else {
                avEngine.selectSubtitleTrack(index: index)
                applyCurrentAVSubtitleStyle()
            }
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
        let cues = Self.parseTimedSubtitleCues(raw)
        externalCues = cues
        let track = SubtitleTrackItem(
            index: availableSubtitleTracks.count,
            pid: 0,
            formatId: 5,
            format: "SRT/VTT",
            language: language,
            label: label,
            hearingImpaired: false,
            teletextPage: nil
        )
        availableSubtitleTracks.append(track)
        selectedSubtitleTrackIndex = track.index
        if !cues.isEmpty {
            startExternalSubtitleSyncLoop()
            activeSubtitleText = cues.first?.text ?? ""
        } else {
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
    }

    public func adjustSubtitleDelay(deltaMs: Int, reset: Bool = false, persistIn catalog: RustCatalogBridge? = nil) {
        if reset {
            subtitleDelayMs = 0
        } else {
            subtitleDelayMs = max(-15_000, min(15_000, subtitleDelayMs + deltaMs))
        }
        rustEngine.setSubtitleDelayMs(subtitleDelayMs)
        persistSettingsPatch(["subtitleDelayMs": subtitleDelayMs], catalog: catalog)
    }

    public func setSubtitleScale(_ scale: Float, persistIn catalog: RustCatalogBridge? = nil) {
        subtitleScale = max(0.6, min(2.2, scale))
        applyCurrentAVSubtitleStyle()
        persistSettingsPatch(["subtitleScale": Double(subtitleScale)], catalog: catalog)
    }

    public func setSubtitleBgOpacity(_ opacity: Float, persistIn catalog: RustCatalogBridge? = nil) {
        subtitleBgOpacity = max(0.0, min(1.0, opacity))
        applyCurrentAVSubtitleStyle()
        persistSettingsPatch(["subtitleBgOpacity": Double(subtitleBgOpacity)], catalog: catalog)
    }

    public func setSubtitleColor(_ colorHex: String, persistIn catalog: RustCatalogBridge? = nil) {
        subtitleColor = colorHex
        applyCurrentAVSubtitleStyle()
        persistSettingsPatch(["subtitleColor": colorHex], catalog: catalog)
    }

    public func setSubtitleStyle(_ style: String, persistIn catalog: RustCatalogBridge? = nil) {
        subtitleStyle = style
        applyCurrentAVSubtitleStyle()
        persistSettingsPatch(["subtitleStyle": style], catalog: catalog)
    }

    public func setSubtitleFontFamily(_ family: String, persistIn catalog: RustCatalogBridge? = nil) {
        subtitleFontFamily = family
        applyCurrentAVSubtitleStyle()
        persistSettingsPatch(["subtitleFontFamily": family], catalog: catalog)
    }

    public func setSubtitleBold(_ bold: Bool, persistIn catalog: RustCatalogBridge? = nil) {
        subtitleBold = bold
        applyCurrentAVSubtitleStyle()
        persistSettingsPatch(["subtitleBold": bold], catalog: catalog)
    }

    public func setSubtitlePosition(_ position: String, persistIn catalog: RustCatalogBridge? = nil) {
        subtitlePosition = position
        persistSettingsPatch(["subtitlePosition": position], catalog: catalog)
    }

    private func applyCurrentAVSubtitleStyle() {
        avEngine.applySubtitleStyle(
            colorHex: subtitleColor,
            style: subtitleStyle,
            fontFamily: subtitleFontFamily,
            bold: subtitleBold,
            scale: subtitleScale,
            bgOpacity: subtitleBgOpacity
        )
    }

    private func startSystemTelemetryLoop() {
        systemTelemetryTask?.cancel()
        let first = systemSampler.sample()
        diagnostics.cpuPercent = first.cpuPct
        diagnostics.memoryMb = first.memoryMb
        diagnostics.vramMb = first.vramMb
        systemTelemetryTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                guard !Task.isCancelled, let self else { return }
                guard self.diagnostics.activeEngine != .idle else { return }
                let s = self.systemSampler.sample()
                self.diagnostics.cpuPercent = s.cpuPct
                self.diagnostics.memoryMb = s.memoryMb
                self.diagnostics.vramMb = s.vramMb
            }
        }
    }

    private func startExternalSubtitleSyncLoop() {
        externalSubtitleTask?.cancel()
        guard !externalCues.isEmpty else { return }
        externalSubtitleTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 150_000_000)
                guard !Task.isCancelled, let self else { return }
                guard self.subtitlesEnabled else {
                    if !self.activeSubtitleText.isEmpty { self.activeSubtitleText = "" }
                    continue
                }
                let nowSec: Double = {
                    if self.diagnostics.activeEngine == .avPlayer {
                        return self.avEngine.currentTimeSeconds()
                    }
                    let syncSec = self.rustEngine.synchronizer.currentTime().seconds
                    if syncSec.isFinite && syncSec >= 0 {
                        return syncSec
                    }
                    return max(0.0, CFAbsoluteTimeGetCurrent() - self.playbackStartedAt)
                }()
                let adjusted = nowSec - (Double(self.subtitleDelayMs) / 1000.0)
                let hit = self.externalCues.first(where: { adjusted >= $0.startSec && adjusted <= $0.endSec })
                let newText = hit?.text ?? ""
                if self.activeSubtitleText != newText {
                    self.activeSubtitleText = newText
                }
            }
        }
    }

    private static func parseTimedSubtitleCues(_ raw: String) -> [ExternalSubtitleCue] {
        let normalized = raw.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
        let blocks = normalized.components(separatedBy: "\n\n")
        var out: [ExternalSubtitleCue] = []
        for block in blocks {
            let lines = block.components(separatedBy: "\n").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
            guard let tsIdx = lines.firstIndex(where: { $0.contains("-->") }) else { continue }
            let parts = lines[tsIdx].components(separatedBy: "-->")
            guard parts.count >= 2,
                  let start = parseCueTimestamp(parts[0]),
                  let end = parseCueTimestamp(parts[1].components(separatedBy: " ").first ?? parts[1])
            else { continue }
            let textLines = lines.dropFirst(tsIdx + 1).joined(separator: "\n")
                .replacingOccurrences(of: "<[^>]+>", with: "", options: .regularExpression)
            if !textLines.isEmpty {
                out.append(ExternalSubtitleCue(startSec: start, endSec: max(start + 0.2, end), text: textLines))
            }
        }
        return out
    }

    private static func parseCueTimestamp(_ raw: String) -> Double? {
        let clean = raw.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: ",", with: ".")
        let parts = clean.split(separator: ":")
        if parts.count == 3,
           let h = Double(parts[0]), let m = Double(parts[1]), let s = Double(parts[2])
        {
            return h * 3600.0 + m * 60.0 + s
        } else if parts.count == 2,
                  let m = Double(parts[0]), let s = Double(parts[1])
        {
            return m * 60.0 + s
        }
        return nil
    }

    private func restartActiveStreamIfPlaying() {
        guard let ch = currentChannel else { return }
        if isVodPlayback {
            let resumeMs = Int64(playbackPositionSec * 1000.0)
            playVod(url: ch.activeUrl, title: ch.name, mediaItemId: activeMediaItemId, resumePositionMs: resumeMs)
        } else if let catchup = activeCatchup {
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
        systemTelemetryTask?.cancel()
        systemTelemetryTask = nil
        externalSubtitleTask?.cancel()
        externalSubtitleTask = nil
        externalCues = []
        rustEngine.stop()
        avEngine.stop()
        activeCatchup = nil
        availableAudioTracks = []
        selectedAudioTrackIndex = 0
        availableSubtitleTracks = []
        selectedSubtitleTrackIndex = -1
        activeSubtitleText = ""
        availableHlsVariants = []
        playbackPositionSec = 0
        playbackDurationSec = 0
        pendingVodSeekMs = 0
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
        externalSubtitleTask?.cancel()
        externalSubtitleTask = nil
        externalCues = []
        rustEngine.stop()
        avEngine.stop()
        errorMessage = nil

        let parsedURL: URL? = {
            if urlStr.hasPrefix("file://") {
                return URL(string: urlStr) ?? URL(fileURLWithPath: String(urlStr.dropFirst("file://".count)))
            } else if urlStr.hasPrefix("/") {
                return URL(fileURLWithPath: urlStr)
            } else {
                return URL(string: urlStr)
            }
        }()
        guard let url = parsedURL else {
            errorMessage = "Invalid stream URL: \(urlStr)"
            isLoading = false
            isPlaying = false
            return
        }

        if url.scheme?.lowercased() == "http" {
            onUnencryptedHTTPNotice?(url)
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

        let isRustNativeStream = probeCode == FERRITE_ROUTE_RUST_HLS
            || probeCode == FERRITE_ROUTE_RUST_MPEG_TS
            || probeCode == FERRITE_ROUTE_RUST_FLV
            || probeCode == FERRITE_ROUTE_RUST_UDP_RTP

        if (url.isFileURL || enginePreference == .forceAVPlayer || enginePreference == .mpv || (isVodPlayback && !isRustNativeStream && enginePreference != .forceRust))
            && probeCode != FERRITE_ROUTE_RUST_UDP_RTP
            && probeCode != FERRITE_ROUTE_RUST_FLV
        {
            if avTransportBlocked {
                errorMessage = "AVPlayer cannot enforce the configured proxy or strict IPv4/IPv6 stack; switch Engine to Auto or Rust in Preferences."
                isLoading = false
                isPlaying = false
                return
            }
            let rsn = url.isFileURL ? "local_media_direct" : (enginePreference == .mpv ? "mpv_fallback_avplayer" : (isVodPlayback && !isRustNativeStream ? "vod_container_direct" : "forced_by_user"))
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
        playbackStartedAt = CFAbsoluteTimeGetCurrent()
        diagnostics.activeEngine = .rustSampleBuffer
        diagnostics.decoderName = decodePreference == .software ? "VideoToolbox SW" : "VideoToolbox HW"
        diagnostics.fallbackReason = nil
        startSystemTelemetryLoop()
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
            subtitleDelayMs: subtitleDelayMs,
            hlsMaxHeight: UInt32(max(0, hlsMaxHeight)),
            audioOutputMode: audioOutputModeCode
        )

        let avTransportBlocked = !url.isFileURL
            && (activeViaProxy || ipStackPreference == .ipv4Only || ipStackPreference == .ipv6Only)
        let canFallbackToAVPlayer = enginePreference == .autoHybrid
            && !avTransportBlocked
            && mode != FERRITE_ROUTE_RUST_UDP_RTP
            && mode != FERRITE_ROUTE_RUST_FLV
        guard canFallbackToAVPlayer else { return }

        watchdogTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 10_000_000_000)
            guard !Task.isCancelled, let self else { return }
            if self.diagnostics.activeEngine == .rustSampleBuffer && self.diagnostics.startupLatencyMs == nil {
                self.fallbackFromRustToAVPlayer(reason: "startup_watchdog_timeout")
            }
        }
    }

    private func launchAVPlayer(url: URL, userAgent: String?, referer: String?, reason: String?) {
        watchdogTask?.cancel()
        rustEngine.stop()
        playbackStartedAt = CFAbsoluteTimeGetCurrent()
        diagnostics.activeEngine = .avPlayer
        diagnostics.fallbackReason = reason
        diagnostics.videoCodec = "Apple AVPlayer"
        diagnostics.decodeBackendBadge = "HW AV"
        diagnostics.decoderName = "AVFoundation HW"
        diagnostics.playbackRate = 1.0
        startSystemTelemetryLoop()
        avEngine.start(
            url: url,
            userAgent: userAgent,
            referer: referer,
            subtitlesEnabled: subtitlesEnabled,
            preferredSubtitleLanguage: preferredSubtitleLanguage,
            subtitleColor: subtitleColor,
            subtitleStyle: subtitleStyle,
            subtitleFontFamily: subtitleFontFamily,
            subtitleBold: subtitleBold,
            subtitleScale: subtitleScale,
            subtitleBgOpacity: subtitleBgOpacity,
            initialSeekMs: pendingVodSeekMs,
            playbackSpeed: playbackSpeed,
            maxResolutionHeight: hlsMaxHeight
        )
        pendingVodSeekMs = 0
    }

    fileprivate func fallbackFromRustToAVPlayer(reason: String) {
        let scheme = activeAttemptURL?.scheme?.lowercased() ?? ""
        let avTransportBlocked = !(activeAttemptURL?.isFileURL ?? false)
            && (activeViaProxy || ipStackPreference == .ipv4Only || ipStackPreference == .ipv6Only)
        let canUseAV = (scheme == "http" || scheme == "https")
            && enginePreference != .forceRust
            && !avTransportBlocked
        guard canUseAV, let url = activeAttemptURL else {
            let msg = avTransportBlocked
                ? "Rust engine unable to decode stream (\(reason)); AVPlayer fallback skipped to honor proxy / IP stack."
                : "Rust engine unable to decode stream (\(reason))"
            handleTerminalStreamFailure(msg)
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
        if diagnostics.activeEngine == .rustSampleBuffer {
            watchdogTask?.cancel()
            systemTelemetryTask?.cancel()
            rustEngine.stop()
            diagnostics.activeEngine = .idle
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
            guard self.diagnostics.activeEngine == .rustSampleBuffer else { return }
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
        incomingCodec: String,
        playbackFormat: String,
        rate: Float,
        bufferedMs: Double,
        bitrateMbps: Double,
        stats: FerriteDemuxStats
    ) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .rustSampleBuffer else { return }
            self.diagnostics.videoCodec = videoCodec
            self.diagnostics.incomingCodec = incomingCodec
            self.diagnostics.playbackFormat = playbackFormat
            self.diagnostics.decodeBackendBadge = decodeBackendBadge
            self.diagnostics.decoderName = usingMetalDeinterlacer
                ? "VideoToolbox + Metal Deinterlace"
                : (decodeBackendBadge.contains("SW") ? "VideoToolbox SW" : "VideoToolbox HW")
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
            if self.externalCues.isEmpty {
                if self.availableSubtitleTracks != subtitleTracks {
                    self.availableSubtitleTracks = subtitleTracks
                }
                self.selectedSubtitleTrackIndex = selectedSubtitleTrackIndex
                if self.activeSubtitleText != activeSubtitleText {
                    self.activeSubtitleText = activeSubtitleText
                }
            }
            self.diagnostics.playbackRate = rate
            self.diagnostics.bufferedMs = bufferedMs
            self.diagnostics.bitrateMbps = bitrateMbps
            self.diagnostics.tsPackets = stats.ts_packets
            self.diagnostics.ccDiscontinuities = stats.cc_discontinuities
        }
    }

    nonisolated public func rustEngineDidDiscoverHlsVariants(_ variants: [HlsVariantOption]) {
        Task { @MainActor in
            if self.availableHlsVariants != variants {
                self.availableHlsVariants = variants
            }
        }
    }

    public func rustEngineRequiresFallback(reason: String) {
        guard diagnostics.activeEngine == .rustSampleBuffer else { return }
        fallbackFromRustToAVPlayer(reason: reason)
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

    nonisolated public func avPlayerDidUpdateTelemetry(_ snapshot: AVPlayerTelemetrySnapshot) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .avPlayer else { return }
            self.diagnostics.videoCodec = snapshot.videoCodec
            self.diagnostics.incomingCodec = snapshot.incomingCodec
            self.diagnostics.playbackFormat = snapshot.playbackFormat
            self.diagnostics.decoderName = snapshot.decoderName
            self.playbackPositionSec = snapshot.currentPositionSec
            self.playbackDurationSec = snapshot.durationSec
            if self.isVodPlayback,
               let mid = self.activeMediaItemId,
               snapshot.currentPositionSec > 1.0,
               CFAbsoluteTimeGetCurrent() - self.lastProgressPersistedAt >= 5.0
            {
                self.lastProgressPersistedAt = CFAbsoluteTimeGetCurrent()
                self.catalogRef?.updateMediaProgress(
                    itemId: mid,
                    positionMs: Int64(snapshot.currentPositionSec * 1000.0),
                    durationMs: Int64(max(0.0, snapshot.durationSec) * 1000.0)
                )
            }
            if snapshot.width > 0 { self.diagnostics.width = snapshot.width }
            if snapshot.height > 0 { self.diagnostics.height = snapshot.height }
            self.diagnostics.fps = snapshot.fps
            self.diagnostics.bitDepth = snapshot.bitDepth
            self.diagnostics.hdrBadge = snapshot.hdrBadge
            self.diagnostics.audioCodec = snapshot.audioCodec
            self.diagnostics.audioChannels = snapshot.audioChannels
            self.diagnostics.audioSampleRateHz = snapshot.audioSampleRateHz
            if !snapshot.audioCodec.isEmpty {
                self.diagnostics.audioSummary = self.diagnostics.formattedAudioSpec
            }
            if snapshot.bitrateMbps > 0 {
                self.diagnostics.bitrateMbps = snapshot.bitrateMbps
            }
            self.diagnostics.bufferedMs = snapshot.bufferedMs
            self.diagnostics.droppedFrames = snapshot.droppedFrames
            self.diagnostics.playbackRate = snapshot.playbackRate
        }
    }

    nonisolated public func avPlayerDidDiscoverTracks(
        audio: [AudioTrackItem],
        selectedAudio: Int,
        subtitles: [SubtitleTrackItem],
        selectedSubtitle: Int
    ) {
        Task { @MainActor in
            guard self.diagnostics.activeEngine == .avPlayer else { return }
            if !audio.isEmpty {
                self.availableAudioTracks = audio
                self.selectedAudioTrackIndex = selectedAudio
            }
            if self.externalCues.isEmpty {
                self.availableSubtitleTracks = subtitles
                self.selectedSubtitleTrackIndex = selectedSubtitle
            }
        }
    }

    nonisolated public func avPlayerDidDiscoverHlsVariants(_ variants: [HlsVariantOption]) {
        Task { @MainActor in
            if self.availableHlsVariants != variants {
                self.availableHlsVariants = variants
            }
        }
    }

    nonisolated public func avPlayerDidFinishPlaying() {
        Task { @MainActor in
            if self.isVodPlayback, let mid = self.activeMediaItemId {
                let durMs = Int64(max(0.0, self.playbackDurationSec) * 1000.0)
                self.catalogRef?.updateMediaProgress(
                    itemId: mid,
                    positionMs: durMs,
                    durationMs: durMs,
                    markWatched: true
                )
                self.isPlaying = false
                return
            }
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
