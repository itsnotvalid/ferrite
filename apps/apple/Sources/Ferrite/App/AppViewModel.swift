// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import Foundation
import Observation
#if os(macOS)
import AppKit
#elseif os(iOS)
import UIKit
#endif

private final class NotificationObserverToken {
    private let observer: NSObjectProtocol

    init(_ observer: NSObjectProtocol) {
        self.observer = observer
    }

    deinit {
        NotificationCenter.default.removeObserver(observer)
    }
}

public enum SidebarFilter: Hashable {
    case allChannels
    case favorites
    case group(String)
}

@Observable
@MainActor
public final class AppViewModel {
    public let catalog: RustCatalogBridge?
    public let primaryPlayer = HybridPlayerCoordinator()
    public let snapshots = ChannelSnapshotService()
    public var universal = UniversalMediaState()

    // Embedded Model Context Protocol (MCP) Server state
    public var isMcpEnabled: Bool = false
    public var mcpAllowLan: Bool = false
    public var mcpAuthEnabled: Bool = false
    public var mcpAuthToken: String = ""
    public var mcpPort: UInt16 = 9876
    public var mcpEndpointURL: String = "http://127.0.0.1:9876/mcp"
    private var mcpServer: RustMcpServerBridge?
    private var mcpPollTask: Task<Void, Never>?

    // Phase 3: Multi-View (up to 4 simultaneous hardware-decoded tiles)
    public var isMultiViewEnabled: Bool = false
    public var multiViewSlots: [HybridPlayerCoordinator] = []
    public var focusedSlotIndex: Int = 0

    /// Returns whichever player slot currently owns focus (primary player in single-view, or focused tile in Multi-View).
    public var player: HybridPlayerCoordinator {
        if isMultiViewEnabled && multiViewSlots.indices.contains(focusedSlotIndex) {
            return multiViewSlots[focusedSlotIndex]
        }
        return primaryPlayer
    }

    public var playlists: [PlaylistSummary] = []
    public var selectedPlaylistId: Int64?
    public var groups: [GroupSummary] = []
    public var sidebarFilter: SidebarFilter = .allChannels
    public var streamFilter: StreamProtocolFilter = .all
    public var searchQuery: String = ""
    public var channels: [ChannelRecord] = []

    // User-resizable sidebar & channel column widths
    public var sidebarWidth: CGFloat = 240
    public var channelListWidth: CGFloat = 330

    // Phase 2: EPG, What's On & Catch-up state
    public var nowTimestamp: Int64 = Int64(Date().timeIntervalSince1970)
    public var nowPlayingByChannel: [Int64: NowPlayingItem] = [:]
    public var channelSchedule: [ChannelProgrammeRecord] = []
    public var programmeSearchQuery: String = ""
    public var programmeSearchHits: [ProgrammeSearchHit] = []
    public var isShowingEPGInspector: Bool = false
    public var isSyncingEPG: Bool = false
    public var epgStatusText: String?

    // Network Stack (IPv4/IPv6), Smart Routing, Proxy & Casting (AirPlay / DLNA / Google Cast)
    public var ipStackPreference: IpStackPreference = .auto
    public var smartRoutingEnabled: Bool = true
    public var proxyMode: ProxyModePreference = .off
    public var proxyURL: String = ""
    public var noProxy: String = "localhost,127.0.0.1,::1,.local,.lan"

    public var isShowingImportSheet: Bool = false
    public var isShowingCastSheet: Bool = false
    public var isShowingNetworkSheet: Bool = false
    public var isVideoFullscreen: Bool = false
    private var playerTriggeredNativeFullscreen: Bool = false
    public var isDiscoveringCast: Bool = false
    public var castDevices: [CastDeviceItem] = []
    public var castSession = CastSessionRecord()
    public var bannerError: String?
    public var transientToastMessage: String?

    private var clockTimerTask: Task<Void, Never>?
    private var transientToastTask: Task<Void, Never>?
    @ObservationIgnored private var notificationObservers: [NotificationObserverToken] = []

    public init() {
        do {
            self.catalog = try RustCatalogBridge.openDefault()
        } catch {
            self.catalog = try? RustCatalogBridge(databaseURL: nil)
            self.bannerError = error.localizedDescription
        }

        primaryPlayer.catalogRef = self.catalog
        primaryPlayer.onCatchupFinished = { [weak self] channel, finishedCtx in
            self?.advanceAfterCatchup(channel: channel, finished: finishedCtx)
        }
        primaryPlayer.onUnencryptedHTTPNotice = { [weak self] url in
            self?.notifyIfUnencryptedHTTP(url, context: "stream")
        }

        loadPersistedSettings()
        reloadAll()
        universal.loadFromCatalog(self.catalog)
        startLiveGuideClock()

        // NOTE: Do NOT observe `NSWindow.didEnterFullScreenNotification` to auto-enable `isVideoFullscreen`!
        // Clicking the macOS green window traffic-light button must keep normal app tabs & resizable sidebar intact.
        // Only Ferrite's explicit Full Screen / Exit Full Screen buttons control chromeless `isVideoFullscreen`.
        #if os(macOS)
        let exitObs = NotificationCenter.default.addObserver(
            forName: NSWindow.didExitFullScreenNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self else { return }
                if self.playerTriggeredNativeFullscreen {
                    self.playerTriggeredNativeFullscreen = false
                    self.isVideoFullscreen = false
                }
            }
        }
        notificationObservers = [NotificationObserverToken(exitObs)]
        #endif
    }

    public func enterVideoFullscreen() {
        guard !isVideoFullscreen else { return }
        isVideoFullscreen = true
        #if os(macOS)
        if let win = NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first,
           !win.styleMask.contains(.fullScreen)
        {
            playerTriggeredNativeFullscreen = true
            win.toggleFullScreen(nil)
        } else {
            playerTriggeredNativeFullscreen = false
        }
        #endif
    }

    public func toggleVideoFullscreen() {
        if isVideoFullscreen {
            exitVideoFullscreen()
        } else {
            enterVideoFullscreen()
        }
    }

    public func exitVideoFullscreen() {
        guard isVideoFullscreen else { return }
        isVideoFullscreen = false
        #if os(macOS)
        if playerTriggeredNativeFullscreen,
           let win = NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first,
           win.styleMask.contains(.fullScreen)
        {
            playerTriggeredNativeFullscreen = false
            win.toggleFullScreen(nil)
        } else {
            playerTriggeredNativeFullscreen = false
        }
        #endif
    }

    public func persistSidebarWidth(_ width: CGFloat) {
        let clamped = Int(min(520, max(160, width.rounded())))
        sidebarWidth = CGFloat(clamped)
        universal.persistPatch(["sidebarWidth": clamped], catalog: catalog)
    }

    // MARK: - Dedicated Video Tab Playback & Library Deletion Helpers

    public func playLibraryItem(_ item: MediaItemRecord, resume: Bool = true) {
        persistActiveVodProgress()
        if isMultiViewEnabled {
            toggleMultiView()
        }
        universal.activeMediaItem = item
        universal.activeTab = .video
        let resumeMs: Int64 = (resume && item.positionMs > 1000 && !item.isWatched) ? item.positionMs : 0
        primaryPlayer.playVod(
            url: item.streamUrl,
            title: item.cleanTitle,
            mediaItemId: item.id,
            resumePositionMs: resumeMs
        )
        let cat = catalog
        let itemId = item.id
        let pct = Float(item.progressFraction * 100.0)
        Task.detached { [weak self] in
            if let segs = try? cat?.resolveSkipSegments(itemId: itemId) {
                await MainActor.run { [weak self] in self?.universal.activeSkipSegments = segs }
            }
            _ = cat?.traktScrobble(itemId: itemId, action: "start", progressPct: pct)
        }
    }

    public func playDirectVideoStream(url: String, title: String) {
        persistActiveVodProgress()
        if isMultiViewEnabled {
            toggleMultiView()
        }
        universal.activeMediaItem = nil
        universal.activeSkipSegments = nil
        universal.activeTab = .video
        primaryPlayer.playVod(url: url, title: title, mediaItemId: nil, resumePositionMs: 0)
    }

    public func persistActiveVodProgress() {
        guard primaryPlayer.isVodPlayback,
              let mid = primaryPlayer.activeMediaItemId,
              primaryPlayer.playbackPositionSec > 1.0
        else { return }
        catalog?.updateMediaProgress(
            itemId: mid,
            positionMs: Int64(primaryPlayer.playbackPositionSec * 1000.0),
            durationMs: Int64(max(0.0, primaryPlayer.playbackDurationSec) * 1000.0)
        )
        universal.reloadAll(catalog: catalog)
    }

    public func deleteLibraryItem(_ item: MediaItemRecord) {
        if universal.activeMediaItem?.id == item.id {
            primaryPlayer.stop()
            universal.activeMediaItem = nil
            universal.activeSkipSegments = nil
        }
        _ = catalog?.deleteMediaItem(itemId: item.id)
        universal.reloadAll(catalog: catalog)
    }

    public func clearLibraryItems(shareId: Int64? = nil) {
        if let active = universal.activeMediaItem,
           shareId == nil || active.shareId == shareId
        {
            primaryPlayer.stop()
            universal.activeMediaItem = nil
            universal.activeSkipSegments = nil
        }
        let removed = catalog?.clearMediaItems(shareId: shareId) ?? 0
        universal.statusToast = "Removed \(removed) item(s) from Library"
        universal.reloadAll(catalog: catalog)
    }

    // MARK: - Phase 3 Multi-View Management

    public var hasSingleConnectionLimitWarning: Bool {
        guard isMultiViewEnabled else { return false }
        let activeCount = multiViewSlots.filter { $0.diagnostics.activeEngine != .idle }.count
        guard activeCount > 1 else { return false }
        return playlists.contains { $0.sourceKind == "xtream" && $0.maxConnections <= 1 }
    }

    public func toggleMultiView() {
        if isMultiViewEnabled {
            // Collapse back to single view, keeping the focused tile's channel playing on primaryPlayer if different
            for (idx, slot) in multiViewSlots.enumerated() where slot !== primaryPlayer {
                if idx == focusedSlotIndex, let ch = slot.currentChannel {
                    let routes = slot.availableRoutes
                    let rIdx = slot.activeRouteIndex
                    slot.stop()
                    primaryPlayer.isMuted = false
                    primaryPlayer.play(channel: ch, routes: routes, routeIndex: rIdx)
                } else {
                    slot.stop()
                }
            }
            primaryPlayer.isMuted = false
            multiViewSlots = []
            focusedSlotIndex = 0
            isMultiViewEnabled = false
        } else {
            let slot2 = makeConfiguredSecondarySlot()
            let slot3 = makeConfiguredSecondarySlot()
            let slot4 = makeConfiguredSecondarySlot()
            multiViewSlots = [primaryPlayer, slot2, slot3, slot4]
            isMultiViewEnabled = true
            focusMultiViewSlot(primaryPlayer.currentChannel == nil ? 0 : 1)
        }
    }

    private func makeConfiguredSecondarySlot() -> HybridPlayerCoordinator {
        let s = HybridPlayerCoordinator()
        s.catalogRef = catalog
        s.enginePreference = primaryPlayer.enginePreference
        s.hdrPreference = primaryPlayer.hdrPreference
        s.decodePreference = primaryPlayer.decodePreference
        s.ipStackPreference = ipStackPreference
        s.smartRoutingEnabled = smartRoutingEnabled
        s.proxyMode = proxyMode
        s.proxyURL = proxyURL
        s.backgroundPlayOffscreen = primaryPlayer.backgroundPlayOffscreen
        s.subtitlesEnabled = primaryPlayer.subtitlesEnabled
        s.subtitleDelayMs = primaryPlayer.subtitleDelayMs
        s.subtitleScale = primaryPlayer.subtitleScale
        s.subtitleBgOpacity = primaryPlayer.subtitleBgOpacity
        s.subtitleColor = primaryPlayer.subtitleColor
        s.subtitleStyle = primaryPlayer.subtitleStyle
        s.subtitleFontFamily = primaryPlayer.subtitleFontFamily
        s.subtitleBold = primaryPlayer.subtitleBold
        s.subtitlePosition = primaryPlayer.subtitlePosition
        s.hlsMaxHeight = primaryPlayer.hlsMaxHeight
        s.audioOutputModeCode = primaryPlayer.audioOutputModeCode
        s.onUnencryptedHTTPNotice = { [weak self] url in
            self?.notifyIfUnencryptedHTTP(url, context: "stream")
        }
        return s
    }

    public func focusMultiViewSlot(_ index: Int) {
        guard multiViewSlots.indices.contains(index) else { return }
        focusedSlotIndex = index
        for (i, slot) in multiViewSlots.enumerated() {
            slot.isMuted = (i != index)
        }
        reloadSelectedChannelSchedule()
    }

    public func maxConnectionsForPlaylist(_ playlistId: Int64) -> Int {
        playlists.first(where: { $0.id == playlistId })?.maxConnections ?? 1
    }

    // MARK: - Catalog & EPG Reloads

    public func reloadAll() {
        guard let catalog else { return }
        do {
            playlists = try catalog.listPlaylists()
            if let sel = selectedPlaylistId, !playlists.contains(where: { $0.id == sel }) {
                selectedPlaylistId = nil
            }
            groups = try catalog.listGroups(playlistId: selectedPlaylistId)
            reloadChannels()
            reloadNowPlaying()
            reloadSelectedChannelSchedule()
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func reloadChannels() {
        guard let catalog else { return }
        do {
            let trimmed = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
            let grp: String?
            let favOnly: Bool
            switch sidebarFilter {
            case .allChannels:
                grp = nil
                favOnly = false
            case .favorites:
                grp = nil
                favOnly = true
            case .group(let g):
                grp = g
                favOnly = false
            }
            channels = try catalog.listChannelsFiltered(
                playlistId: selectedPlaylistId,
                groupName: grp,
                favoritesOnly: favOnly,
                streamFilter: streamFilter.code,
                searchQuery: trimmed.isEmpty ? nil : trimmed
            )
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func reloadNowPlaying() {
        guard let catalog else { return }
        nowTimestamp = Int64(Date().timeIntervalSince1970)
        if let items = try? catalog.listNowPlaying(playlistId: selectedPlaylistId, nowTs: nowTimestamp) {
            var map: [Int64: NowPlayingItem] = [:]
            map.reserveCapacity(items.count)
            for item in items {
                map[item.channelId] = item
            }
            nowPlayingByChannel = map
        }
    }

    public func reloadSelectedChannelSchedule() {
        guard let catalog, let ch = player.currentChannel else {
            channelSchedule = []
            return
        }
        let now = Int64(Date().timeIntervalSince1970)
        let lookbackDays = max(1, ch.catchupDays > 0 ? ch.catchupDays : 2)
        let fromTs = now - Int64(lookbackDays) * 86_400
        let toTs = now + 2 * 86_400
        channelSchedule = (try? catalog.listChannelProgrammes(
            channelId: ch.id,
            fromTs: fromTs,
            toTs: toTs,
            nowTs: now
        )) ?? []
    }

    public func updateProgrammeSearch(_ query: String) {
        programmeSearchQuery = query
        guard let catalog else { return }
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty {
            programmeSearchHits = []
            return
        }
        let now = Int64(Date().timeIntervalSince1970)
        programmeSearchHits = (try? catalog.searchProgrammes(query: trimmed, nowTs: now, limit: 120)) ?? []
    }

    public func selectChannel(_ channel: ChannelRecord) {
        let routes = (try? catalog?.getStreams(channelId: channel.id)) ?? []
        let target = player
        if isMultiViewEnabled {
            target.isMuted = false
            for (i, slot) in multiViewSlots.enumerated() {
                slot.isMuted = (i != focusedSlotIndex)
            }
        }
        target.play(channel: channel, routes: routes)
        reloadSelectedChannelSchedule()
    }

    public func playProgramme(_ prog: ChannelProgrammeRecord, on channel: ChannelRecord) {
        if prog.isLive && prog.catchupUrl == nil {
            selectChannel(channel)
            return
        }
        guard let catchupUrl = prog.catchupUrl else {
            selectChannel(channel)
            return
        }
        let routes = (try? catalog?.getStreams(channelId: channel.id)) ?? []
        let ctx = CatchupPlaybackContext(
            programmeId: prog.id,
            title: prog.title,
            startTs: prog.startTs,
            stopTs: prog.stopTs,
            catchupUrl: catchupUrl
        )
        player.playCatchup(channel: channel, routes: routes, context: ctx)
        reloadSelectedChannelSchedule()
    }

    public func playSearchHit(_ hit: ProgrammeSearchHit) {
        let candidate = channels.first(where: { $0.id == hit.channelId })
            ?? (try? catalog?.listChannels(playlistId: nil, groupName: nil, favoritesOnly: false))?
                .first(where: { $0.id == hit.channelId })
        guard let channel = candidate else { return }

        if hit.isLive {
            selectChannel(channel)
        } else if let catchupUrl = hit.catchupUrl {
            let routes = (try? catalog?.getStreams(channelId: channel.id)) ?? []
            let ctx = CatchupPlaybackContext(
                programmeId: hit.programmeId,
                title: hit.title,
                startTs: hit.startTs,
                stopTs: hit.stopTs,
                catchupUrl: catchupUrl
            )
            player.playCatchup(channel: channel, routes: routes, context: ctx)
            reloadSelectedChannelSchedule()
        }
    }

    public func zapRelative(delta: Int) {
        guard !channels.isEmpty else { return }
        guard let currentId = player.currentChannel?.id,
              let idx = channels.firstIndex(where: { $0.id == currentId })
        else {
            selectChannel(channels[0])
            return
        }
        let nextIdx = (idx + delta + channels.count) % channels.count
        selectChannel(channels[nextIdx])
    }

    public func toggleFavorite(_ channel: ChannelRecord) {
        guard let catalog else { return }
        let newState = !channel.isFavorite
        catalog.setFavorite(channelId: channel.id, isFavorite: newState)
        if let idx = channels.firstIndex(where: { $0.id == channel.id }) {
            channels[idx].isFavorite = newState
        }
        if player.currentChannel?.id == channel.id {
            player.currentChannel?.isFavorite = newState
        }
        if sidebarFilter == .favorites {
            reloadChannels()
        }
    }

    // MARK: - Playlist, Xtream & XMLTV Imports

    public func importFromText(name: String, rawText: String) {
        guard let catalog else { return }
        do {
            let summary = try catalog.importPlaylistText(name: name, rawText: rawText)
            selectedPlaylistId = summary.id
            sidebarFilter = .allChannels
            reloadAll()
            autoSyncPlaylistEPG(summary)
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func handleSendToTvCommand(_ cmd: SendToTvCommandRecord) {
        switch cmd.kind {
        case "play_url":
            if let urlStr = cmd.url, !urlStr.isEmpty, let parsedUrl = URL(string: urlStr), Self.isSafeHttpURL(parsedUrl) {
                let title = cmd.title ?? "Send to TV"
                universal.activeMediaItem = nil
                universal.activeTab = .video
                primaryPlayer.playVod(
                    url: urlStr,
                    title: title,
                    mediaItemId: nil,
                    resumePositionMs: max(0, cmd.positionMs)
                )
            }
        case "reload_catalog", "reload_library", "restore_backup":
            if cmd.kind == "restore_backup", let st = try? catalog?.getSettings() {
                applyRuntimeSettings(st)
            }
            reloadAll()
            universal.reloadAll(catalog: catalog)
        default:
            break
        }
    }

    private static func isSafeHttpURL(_ url: URL) -> Bool {
        guard let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let host = url.host,
              !host.isEmpty
        else { return false }
        return true
    }

    public nonisolated static func isUnencryptedHTTPURL(_ url: URL) -> Bool {
        guard let scheme = url.scheme?.lowercased(),
              scheme == "http",
              let host = url.host,
              !host.isEmpty
        else { return false }
        return true
    }

    public func showTransientToast(_ message: String, durationSeconds: Double = 3.5) {
        let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        transientToastTask?.cancel()
        transientToastMessage = trimmed
        let nanos = UInt64(max(0.15, durationSeconds) * 1_000_000_000.0)
        transientToastTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: nanos)
            guard !Task.isCancelled else { return }
            self?.transientToastMessage = nil
        }
    }

    public func notifyIfUnencryptedHTTP(_ url: URL, context: String = "stream") {
        guard Self.isUnencryptedHTTPURL(url) else { return }
        let host = url.host ?? "remote server"
        showTransientToast("Unencrypted HTTP \(context) (\(host)) — continuing without HTTPS", durationSeconds: 3.5)
    }

    public func importFromURL(name: String, urlString: String) async {
        guard let catalog else { return }
        guard let url = URL(string: urlString.trimmingCharacters(in: .whitespacesAndNewlines)),
              Self.isSafeHttpURL(url)
        else {
            bannerError = "Invalid playlist URL (only http:// and https:// are supported)"
            return
        }
        notifyIfUnencryptedHTTP(url, context: "playlist")
        do {
            let summary = try await catalog.importPlaylistFromURL(name: name, url: url)
            selectedPlaylistId = summary.id
            sidebarFilter = .allChannels
            reloadAll()
            autoSyncPlaylistEPG(summary)
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func importFromXtream(
        name: String,
        serverURL: String,
        username: String,
        password: String
    ) async {
        guard let catalog else { return }
        let trimmedSrv = serverURL.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let parsedSrv = URL(string: trimmedSrv), Self.isSafeHttpURL(parsedSrv) else {
            bannerError = "Invalid Xtream server URL (only http:// and https:// are supported)"
            return
        }
        notifyIfUnencryptedHTTP(parsedSrv, context: "Xtream server")
        do {
            let summary = try await catalog.importXtreamAccount(
                name: name,
                serverURL: trimmedSrv,
                username: username,
                password: password
            )
            selectedPlaylistId = summary.id
            sidebarFilter = .allChannels
            reloadAll()
            autoSyncPlaylistEPG(summary)
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func syncEPGURLs(_ urlStrings: [String]) async {
        guard let catalog else { return }
        let validURLs = urlStrings
            .flatMap { $0.split(separator: ",").map(String.init) }
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .compactMap(URL.init(string:))
            .filter(Self.isSafeHttpURL)

        guard !validURLs.isEmpty else { return }
        if let firstHttp = validURLs.first(where: Self.isUnencryptedHTTPURL) {
            notifyIfUnencryptedHTTP(firstHttp, context: "EPG guide")
        }
        isSyncingEPG = true
        epgStatusText = "Syncing XMLTV guide…"

        var totalProgs = 0
        var lastMatched = 0
        for url in validURLs {
            do {
                let sum = try await catalog.syncEPGFromURL(url)
                totalProgs += sum.programmesImported
                lastMatched = max(lastMatched, sum.matchedChannels)
            } catch {
                epgStatusText = "EPG sync warning: \(error.localizedDescription)"
            }
        }

        isSyncingEPG = false
        if totalProgs > 0 {
            epgStatusText = "\(totalProgs) programmes · \(lastMatched) channels matched"
        }
        reloadAll()
    }

    public func refreshPlaylist(_ playlist: PlaylistSummary) async {
        guard let catalog,
              let src = playlist.sourceUrl,
              let url = URL(string: src),
              Self.isSafeHttpURL(url)
        else { return }
        notifyIfUnencryptedHTTP(url, context: "playlist")
        if playlist.sourceKind == "m3u" {
            do {
                let sum = try await catalog.importPlaylistFromURL(
                    existingId: playlist.id,
                    name: playlist.name,
                    url: url
                )
                reloadAll()
                autoSyncPlaylistEPG(sum)
            } catch {
                bannerError = error.localizedDescription
            }
        } else if let epg = playlist.epgUrl {
            await syncEPGURLs([epg])
        }
    }

    public func deletePlaylist(_ playlist: PlaylistSummary) {
        catalog?.deletePlaylist(playlistId: playlist.id)
        if selectedPlaylistId == playlist.id {
            selectedPlaylistId = nil
        }
        reloadAll()
    }

    public func updateLiveFeed(
        _ playlist: PlaylistSummary,
        name: String,
        urlString: String,
        epgUrlString: String?
    ) async {
        guard let catalog else { return }
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalName = trimmedName.isEmpty ? playlist.name : trimmedName
        let trimmedUrl = urlString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: trimmedUrl), Self.isSafeHttpURL(url) else {
            bannerError = "Invalid Live Feed URL (only http:// and https:// are supported)"
            return
        }
        notifyIfUnencryptedHTTP(url, context: "playlist")
        do {
            let sum = try await catalog.importPlaylistFromURL(
                existingId: playlist.id,
                name: finalName,
                url: url
            )
            selectedPlaylistId = sum.id
            reloadAll()
            let trimmedEpg = epgUrlString?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if !trimmedEpg.isEmpty {
                await syncEPGURLs([trimmedEpg])
            } else {
                autoSyncPlaylistEPG(sum)
            }
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func copyTextToClipboard(_ text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        #if os(macOS)
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(trimmed, forType: .string)
        #elseif os(iOS)
        UIPasteboard.general.string = trimmed
        #endif
    }

    private func autoSyncPlaylistEPG(_ summary: PlaylistSummary) {
        guard let epg = summary.epgUrl, !epg.isEmpty else { return }
        Task {
            await syncEPGURLs([epg])
        }
    }

    private func advanceAfterCatchup(channel: ChannelRecord, finished: CatchupPlaybackContext) {
        reloadSelectedChannelSchedule()
        if let nextProg = channelSchedule.first(where: { $0.startTs >= finished.stopTs }) {
            if nextProg.isLive {
                primaryPlayer.returnToLive()
            } else if nextProg.catchupUrl != nil {
                playProgramme(nextProg, on: channel)
            }
        }
    }

    private func startLiveGuideClock() {
        clockTimerTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 30_000_000_000)
                guard !Task.isCancelled, let self else { return }
                self.reloadNowPlaying()
            }
        }
    }

    // MARK: - Persistent Settings & Embedded MCP Server Control

    private func loadPersistedSettings() {
        guard let settings = try? catalog?.getSettings() else {
            return
        }
        mcpPort = UInt16(clamping: max(1024, min(65535, settings.mcpPort)))
        mcpAllowLan = settings.mcpAllowLan
        mcpAuthEnabled = settings.mcpAuthEnabled ?? false
        mcpAuthToken = settings.mcpAuthToken ?? ""
        applyRuntimeSettings(settings)
        if settings.mcpEnabled {
            startEmbeddedMcpServer()
        }
    }

    private func applyRuntimeSettings(_ settings: AppSettingsRecord) {
        primaryPlayer.volume = settings.defaultVolume
        primaryPlayer.showDiagnosticsHUD = settings.showDiagnosticsHud
        snapshots.isEnabled = settings.liveSnapshotsEnabled

        if let rawDec = settings.decodeMode {
            primaryPlayer.decodePreference = DecodeModePreference.fromCode(rawDec)
        }
        if let bgPlay = settings.backgroundPlayOffscreen {
            primaryPlayer.backgroundPlayOffscreen = bgPlay
        }
        if let subsOn = settings.subtitlesEnabled {
            primaryPlayer.subtitlesEnabled = subsOn
            primaryPlayer.selectedSubtitleTrackIndex = subsOn ? 0 : -1
        }
        if let subLang = settings.preferredSubtitleLanguage {
            primaryPlayer.preferredSubtitleLanguage = subLang
        }
        if let subDelay = settings.subtitleDelayMs {
            primaryPlayer.subtitleDelayMs = subDelay
            primaryPlayer.rustEngine.setSubtitleDelayMs(subDelay)
        }
        if let subScale = settings.subtitleScale {
            primaryPlayer.subtitleScale = subScale
        }
        if let subBg = settings.subtitleBgOpacity {
            primaryPlayer.subtitleBgOpacity = subBg
        }
        if let subColor = settings.subtitleColor, !subColor.isEmpty {
            primaryPlayer.subtitleColor = subColor
        }
        if let subStyle = settings.subtitleStyle, !subStyle.isEmpty {
            primaryPlayer.subtitleStyle = subStyle
        }
        if let subFont = settings.subtitleFontFamily, !subFont.isEmpty {
            primaryPlayer.subtitleFontFamily = subFont
        }
        if let subBold = settings.subtitleBold {
            primaryPlayer.subtitleBold = subBold
        }
        if let subPos = settings.subtitlePosition, !subPos.isEmpty {
            primaryPlayer.subtitlePosition = subPos
        }
        if let rawIp = settings.ipStackMode {
            ipStackPreference = IpStackPreference.fromCode(rawIp)
            primaryPlayer.ipStackPreference = ipStackPreference
        }
        if let sr = settings.smartRoutingEnabled {
            smartRoutingEnabled = sr
            primaryPlayer.smartRoutingEnabled = sr
        }
        if let rawPMode = settings.proxyMode {
            proxyMode = ProxyModePreference.fromCode(rawPMode)
            primaryPlayer.proxyMode = proxyMode
        }
        if let pUrl = settings.proxyUrl {
            proxyURL = pUrl
            primaryPlayer.proxyURL = pUrl
        }
        if let np = settings.noProxy, !np.isEmpty {
            noProxy = np
        }
        if let maxH = settings.hlsMaxHeight {
            primaryPlayer.hlsMaxHeight = max(0, maxH)
        }
        if let sbw = settings.sidebarWidth, sbw >= 160 {
            sidebarWidth = CGFloat(min(520, sbw))
        }
        primaryPlayer.audioOutputModeCode = universal.audioOutputMode.rawValue

        let mappedPref = mapEnginePreference(settings.enginePreference)
        if primaryPlayer.enginePreference != mappedPref {
            primaryPlayer.setEnginePreference(mappedPref)
        }
        if let rawHdr = settings.hdrPreference {
            let mappedHdr = HdrModePreference.fromCode(rawHdr)
            if primaryPlayer.hdrPreference != mappedHdr {
                primaryPlayer.setHdrPreference(mappedHdr)
            }
        }
    }

    public func handleSceneActivityChange(isActive: Bool) {
        let isOffscreen = !isActive
        if isMultiViewEnabled {
            for slot in multiViewSlots {
                slot.handleOffscreenTransition(isOffscreen: isOffscreen)
            }
        } else {
            primaryPlayer.handleOffscreenTransition(isOffscreen: isOffscreen)
        }
    }

    public func saveNetworkAndProxySettings(
        ipStack: IpStackPreference,
        smartRouting: Bool,
        proxyRouting: ProxyModePreference,
        proxyURLString: String,
        noProxyString: String
    ) {
        ipStackPreference = ipStack
        smartRoutingEnabled = smartRouting
        proxyMode = proxyRouting
        proxyURL = proxyURLString.trimmingCharacters(in: .whitespacesAndNewlines)
        noProxy = noProxyString.trimmingCharacters(in: .whitespacesAndNewlines)

        let allSlots = isMultiViewEnabled ? multiViewSlots : [primaryPlayer]
        for slot in allSlots {
            slot.ipStackPreference = ipStackPreference
            slot.smartRoutingEnabled = smartRoutingEnabled
            slot.proxyMode = proxyMode
            slot.proxyURL = proxyURL
        }

        let payload: [String: Any] = [
            "ipStackMode": ipStackPreference.code,
            "smartRoutingEnabled": smartRoutingEnabled,
            "proxyMode": proxyMode.code,
            "proxyUrl": proxyURL,
            "noProxy": noProxy
        ]
        if let data = try? JSONSerialization.data(withJSONObject: payload),
           let jsonStr = String(data: data, encoding: .utf8)
        {
            _ = try? catalog?.updateSettings(patchJSON: jsonStr)
        }

        if let ch = player.currentChannel {
            selectChannel(ch)
        }
    }

    // MARK: - AirPlay / DLNA / Google Cast Discovery & Control

    public var currentActiveStreamURL: String? {
        let p = player
        if let cu = p.activeCatchup {
            return cu.catchupUrl
        } else if p.availableRoutes.indices.contains(p.activeRouteIndex) {
            return p.availableRoutes[p.activeRouteIndex].url
        } else {
            return p.currentChannel?.activeUrl
        }
    }

    public func refreshCastDevices(discoverOnLan: Bool = true) {
        guard let catalog else { return }
        if discoverOnLan {
            isDiscoveringCast = true
        }
        let timeout: UInt32 = discoverOnLan ? 1300 : 0
        Task.detached(priority: .userInitiated) { [weak self] in
            let resp = try? catalog.discoverCastDevices(timeoutMs: timeout)
            await MainActor.run { [weak self] in
                guard let self else { return }
                self.isDiscoveringCast = false
                if let resp {
                    self.castDevices = resp.devices
                    self.castSession = resp.session
                }
            }
        }
    }

    public func addManualCastTarget(name: String, protocolCode: String, endpoint: String) {
        guard let catalog else { return }
        do {
            _ = try catalog.addManualCastDevice(name: name, protocolCode: protocolCode, endpoint: endpoint)
            refreshCastDevices(discoverOnLan: false)
        } catch {
            bannerError = error.localizedDescription
        }
    }

    public func castCurrentStream(to device: CastDeviceItem) {
        guard let catalog else { return }
        guard let streamURL = currentActiveStreamURL, !streamURL.isEmpty else {
            bannerError = "Play or select a channel first before casting to \(device.name)."
            return
        }
        let title = player.activeCatchup?.title ?? player.currentChannel?.name ?? "Ferrite Live TV"
        let logo = player.currentChannel?.logoUrl
        Task.detached(priority: .userInitiated) { [weak self] in
            do {
                let st = try catalog.startCasting(
                    deviceId: device.id,
                    streamURL: streamURL,
                    title: title,
                    logoURL: logo
                )
                await MainActor.run { [weak self] in
                    self?.castSession = st
                }
            } catch {
                await MainActor.run { [weak self] in
                    self?.bannerError = error.localizedDescription
                }
            }
        }
    }

    public func controlCastSession(action: String, volume: Float? = nil) {
        guard let catalog else { return }
        Task.detached(priority: .userInitiated) { [weak self] in
            if let st = try? catalog.controlCasting(action: action, volume: volume) {
                await MainActor.run { [weak self] in
                    self?.castSession = st
                }
            }
        }
    }

    private func mapEnginePreference(_ raw: String) -> EnginePreference {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "rust", "force_rust", "force rust core":
            return .forceRust
        case "native_fallback", "avplayer", "force_avplayer", "force avplayer":
            return .forceAVPlayer
        case "mpv", "libmpv":
            return .mpv
        default:
            return .autoHybrid
        }
    }

    private func enginePreferenceCode(_ pref: EnginePreference) -> String {
        switch pref {
        case .autoHybrid:
            return "auto"
        case .forceRust:
            return "rust"
        case .forceAVPlayer:
            return "native_fallback"
        case .mpv:
            return "mpv"
        }
    }

    public func toggleMcpServer() {
        setMcpEnabled(!isMcpEnabled)
    }

    public func setMcpEnabled(_ enabled: Bool) {
        guard enabled != isMcpEnabled else { return }
        if enabled {
            startEmbeddedMcpServer()
            if isMcpEnabled {
                _ = try? catalog?.updateSettings(patchJSON: "{\"mcpEnabled\":true}")
            }
        } else {
            stopEmbeddedMcpServer()
            _ = try? catalog?.updateSettings(patchJSON: "{\"mcpEnabled\":false}")
        }
    }

    public func setMcpAllowLan(_ allowLan: Bool) {
        guard allowLan != mcpAllowLan else { return }
        mcpAllowLan = allowLan
        if let updated = try? catalog?.updateSettings(patchJSON: "{\"mcpAllowLan\":\(allowLan ? "true" : "false")}") {
            mcpAuthToken = updated.mcpAuthToken ?? mcpAuthToken
        }
        if isMcpEnabled {
            stopEmbeddedMcpServer()
            startEmbeddedMcpServer()
        }
    }

    public func setMcpAuthEnabled(_ enabled: Bool) {
        guard enabled != mcpAuthEnabled else { return }
        mcpAuthEnabled = enabled
        if let updated = try? catalog?.updateSettings(patchJSON: "{\"mcpAuthEnabled\":\(enabled ? "true" : "false")}") {
            mcpAuthEnabled = updated.mcpAuthEnabled ?? enabled
            mcpAuthToken = updated.mcpAuthToken ?? mcpAuthToken
        }
    }

    public func regenerateMcpAuthToken() {
        if let updated = try? catalog?.updateSettings(patchJSON: "{\"regenerateMcpAuthToken\":true}") {
            mcpAuthToken = updated.mcpAuthToken ?? mcpAuthToken
        }
    }

    public func copyMcpEndpointToPasteboard() {
        #if os(macOS)
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(mcpEndpointURL, forType: .string)
        #elseif os(iOS)
        UIPasteboard.general.string = mcpEndpointURL
        #endif
    }

    public func copyMcpTokenToPasteboard() {
        guard !mcpAuthToken.isEmpty else { return }
        #if os(macOS)
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(mcpAuthToken, forType: .string)
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"))
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.TransientType"))
        #elseif os(iOS)
        UIPasteboard.general.setItems(
            [[UIPasteboard.typeAutomatic: mcpAuthToken]],
            options: [
                .localOnly: true,
                .expirationDate: Date().addingTimeInterval(120)
            ]
        )
        #endif
    }

    private func startEmbeddedMcpServer() {
        stopEmbeddedMcpServer()
        guard let server = catalog?.startMcpServer(port: mcpPort, allowLan: mcpAllowLan) else {
            isMcpEnabled = false
            bannerError = "Failed to bind MCP Server on port \(mcpPort) (port may already be in use)."
            return
        }
        mcpServer = server
        mcpPort = server.port
        mcpEndpointURL = server.endpointURL
        isMcpEnabled = true
        if let latest = try? catalog?.getSettings(), let tok = latest.mcpAuthToken, !tok.isEmpty {
            mcpAuthToken = tok
        }
        pushCurrentStatusToMcp()

        mcpPollTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 250_000_000)
                guard !Task.isCancelled, let self, let srv = self.mcpServer else { return }
                let commands = srv.pollCommands()
                for cmd in commands {
                    self.executeMcpCommand(cmd)
                }
                self.pushCurrentStatusToMcp()
            }
        }
    }

    private func stopEmbeddedMcpServer() {
        mcpPollTask?.cancel()
        mcpPollTask = nil
        mcpServer?.stop()
        mcpServer = nil
        isMcpEnabled = false
    }

    private func pushCurrentStatusToMcp() {
        guard let mcpServer else { return }
        let p = player
        let ch = p.currentChannel
        let currentURL = currentActiveStreamURL
        let resSummary = p.diagnostics.resolutionSummary
        let hdrBadge = p.diagnostics.hdrBadge
        let audioSummary = p.diagnostics.audioSummary
        let payload = McpPlayerStatusPayload(
            isPlaying: p.isPlaying,
            isMuted: p.isMuted,
            volume: p.volume,
            enginePreference: enginePreferenceCode(p.enginePreference),
            hdrPreference: p.hdrPreference.code,
            activeEngine: p.diagnostics.activeEngine.rawValue,
            multiViewEnabled: isMultiViewEnabled,
            focusedSlot: focusedSlotIndex,
            showDiagnosticsHud: p.showDiagnosticsHUD,
            showEpg: isShowingEPGInspector,
            currentChannelId: ch?.id,
            currentChannelName: ch?.name,
            currentGroupName: ch?.groupName,
            currentStreamUrl: currentURL,
            activeRouteIndex: p.activeRouteIndex,
            catchupTitle: p.activeCatchup?.title,
            bitrateMbps: p.diagnostics.bitrateMbps,
            resolution: resSummary == "—" ? nil : resSummary,
            hdrFormat: hdrBadge.isEmpty ? nil : hdrBadge,
            audioCodec: audioSummary == "—" ? nil : audioSummary,
            audioTrackIndex: p.selectedAudioTrackIndex,
            activeTab: universal.activeTab.code,
            isFullscreen: isVideoFullscreen,
            playbackSpeed: p.playbackSpeed,
            positionMs: Int64(max(0.0, p.playbackPositionSec) * 1000.0),
            durationMs: Int64(max(0.0, p.playbackDurationSec) * 1000.0),
            hlsMaxHeight: p.hlsMaxHeight,
            incomingCodec: p.diagnostics.effectiveIncomingCodec == "—" ? nil : p.diagnostics.effectiveIncomingCodec,
            playbackFormat: p.diagnostics.effectivePlaybackFormat == "—" ? nil : p.diagnostics.effectivePlaybackFormat,
            currentMediaItemId: universal.activeMediaItem?.id
        )
        mcpServer.updatePlayerStatus(payload)
    }

    private func executeMcpCommand(_ cmd: McpCommandRecord) {
        switch cmd.cmd {
        case "play_channel":
            guard let cid = cmd.channelId else { return }
            if let slot = cmd.slot, isMultiViewEnabled, multiViewSlots.indices.contains(slot) {
                focusMultiViewSlot(slot)
            }
            let found = channels.first(where: { $0.id == cid })
                ?? (try? catalog?.listChannels(playlistId: nil, groupName: nil, favoritesOnly: false))?
                    .first(where: { $0.id == cid })
            guard let channel = found else { return }
            let routes = (try? catalog?.getStreams(channelId: channel.id)) ?? []
            player.play(channel: channel, routes: routes, routeIndex: cmd.routeIndex)
            reloadSelectedChannelSchedule()

        case "playback_control":
            switch cmd.action {
            case "play":
                if !player.isPlaying { player.togglePlayPause() }
            case "pause":
                if player.isPlaying { player.togglePlayPause() }
            case "toggle_play_pause":
                player.togglePlayPause()
            case "stop":
                player.stop()
            case "next_channel":
                zapRelative(delta: 1)
            case "previous_channel":
                zapRelative(delta: -1)
            case "return_to_live":
                player.returnToLive()
            case "toggle_pip":
                player.togglePiP()
            case "enter_fullscreen":
                enterVideoFullscreen()
            case "exit_fullscreen":
                exitVideoFullscreen()
            case "toggle_fullscreen":
                toggleVideoFullscreen()
            case "seek":
                if let pos = cmd.positionMs {
                    player.seek(toSeconds: Double(max(0, pos)) / 1000.0)
                }
            case "skip_forward":
                let delta = Double(cmd.deltaMs ?? 10_000) / 1000.0
                player.skip(bySeconds: delta)
            case "skip_backward":
                let delta = Double(cmd.deltaMs ?? 10_000) / 1000.0
                player.skip(bySeconds: -delta)
            case "set_speed":
                if let sp = cmd.speed {
                    player.setPlaybackSpeed(Float(sp))
                }
            default:
                break
            }

        case "set_audio":
            if let vol = cmd.volume {
                player.volume = Float(min(1.0, max(0.0, vol)))
            }
            if let muted = cmd.muted {
                player.isMuted = muted
            }

        case "set_options":
            if let mv = cmd.multiViewEnabled, mv != isMultiViewEnabled {
                toggleMultiView()
            }
            if let slot = cmd.focusedSlot, isMultiViewEnabled {
                focusMultiViewSlot(slot)
            }
            if let eng = cmd.enginePreference {
                player.setEnginePreference(mapEnginePreference(eng))
            }
            if let hdr = cmd.hdrPreference {
                player.setHdrPreference(HdrModePreference.fromCode(hdr), persistIn: catalog)
            }
            if let dec = cmd.decodeMode {
                player.setDecodePreference(DecodeModePreference.fromCode(dec), persistIn: catalog)
            }
            if let bg = cmd.backgroundPlayOffscreen {
                player.setBackgroundPlayOffscreen(bg, persistIn: catalog)
            }
            if let subIdx = cmd.subtitleTrackIndex {
                player.selectSubtitleTrack(subIdx, persistIn: catalog)
            } else if let subsOn = cmd.subtitlesEnabled {
                player.setSubtitlesEnabled(subsOn, persistIn: catalog)
            }
            if let sDelay = cmd.subtitleDelayMs {
                player.subtitleDelayMs = sDelay
                player.rustEngine.setSubtitleDelayMs(sDelay)
            }
            if let aIdx = cmd.audioTrackIndex {
                player.selectAudioTrack(aIdx)
            }
            if let rIdx = cmd.routeIndex {
                player.switchRoute(to: rIdx, persistIn: catalog)
            }
            if let hud = cmd.showDiagnosticsHud {
                player.showDiagnosticsHUD = hud
            }
            if let epg = cmd.showEpg {
                isShowingEPGInspector = epg
            }
            if let mh = cmd.hlsMaxHeight {
                player.setHlsMaxHeight(mh, persistIn: catalog)
            }
            if let sp = cmd.playbackSpeed {
                player.setPlaybackSpeed(Float(sp))
            }

        case "play_catchup":
            guard let cid = cmd.channelId,
                  let catchupURL = cmd.catchupUrl,
                  let parsedCatchupURL = URL(string: catchupURL),
                  Self.isSafeHttpURL(parsedCatchupURL)
            else { return }
            let found = channels.first(where: { $0.id == cid })
                ?? (try? catalog?.listChannels(playlistId: nil, groupName: nil, favoritesOnly: false))?
                    .first(where: { $0.id == cid })
            guard let channel = found else { return }
            let routes = (try? catalog?.getStreams(channelId: channel.id)) ?? []
            let ctx = CatchupPlaybackContext(
                programmeId: 0,
                title: cmd.title ?? "Catch-up Archive",
                startTs: cmd.startTs ?? 0,
                stopTs: cmd.stopTs ?? 0,
                catchupUrl: catchupURL
            )
            player.playCatchup(channel: channel, routes: routes, context: ctx)
            reloadSelectedChannelSchedule()

        case "import_m3u_url":
            guard let urlStr = cmd.url else { return }
            let name = cmd.name ?? "MCP Playlist"
            let extraEpg = cmd.epgUrl
            Task {
                await importFromURL(name: name, urlString: urlStr)
                if let extraEpg, !extraEpg.isEmpty {
                    await syncEPGURLs([extraEpg])
                }
            }

        case "import_xtream":
            guard let srv = cmd.serverUrl,
                  let usr = cmd.username,
                  let pwd = cmd.password
            else { return }
            let name = cmd.name ?? "Xtream IPTV"
            Task {
                await importFromXtream(name: name, serverURL: srv, username: usr, password: pwd)
            }

        case "sync_epg_url":
            if let urlStr = cmd.url, !urlStr.isEmpty {
                Task {
                    await syncEPGURLs([urlStr])
                }
            }

        case "refresh_playlist":
            if let pid = cmd.playlistId, let pl = playlists.first(where: { $0.id == pid }) {
                Task {
                    await refreshPlaylist(pl)
                }
            }

        case "reload_catalog":
            reloadAll()
            universal.reloadAll(catalog: catalog)

        case "apply_settings":
            if let st = cmd.settings {
                applyRuntimeSettings(st)
                if st.mcpEnabled != isMcpEnabled {
                    if st.mcpEnabled {
                        startEmbeddedMcpServer()
                    } else {
                        stopEmbeddedMcpServer()
                    }
                }
            }

        default:
            break
        }
    }
}
