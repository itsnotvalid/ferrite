// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import Foundation
import Observation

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
    public var searchQuery: String = ""
    public var channels: [ChannelRecord] = []

    // Phase 2: EPG, What's On & Catch-up state
    public var nowTimestamp: Int64 = Int64(Date().timeIntervalSince1970)
    public var nowPlayingByChannel: [Int64: NowPlayingItem] = [:]
    public var channelSchedule: [ChannelProgrammeRecord] = []
    public var programmeSearchQuery: String = ""
    public var programmeSearchHits: [ProgrammeSearchHit] = []
    public var isShowingEPGInspector: Bool = false
    public var isSyncingEPG: Bool = false
    public var epgStatusText: String?

    public var isShowingImportSheet: Bool = false
    public var bannerError: String?

    private var clockTimerTask: Task<Void, Never>?

    public init() {
        do {
            self.catalog = try RustCatalogBridge.openDefault()
        } catch {
            self.catalog = try? RustCatalogBridge(databaseURL: nil)
            self.bannerError = error.localizedDescription
        }

        primaryPlayer.onCatchupFinished = { [weak self] channel, finishedCtx in
            self?.advanceAfterCatchup(channel: channel, finished: finishedCtx)
        }

        reloadAll()
        startLiveGuideClock()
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
            let slot2 = HybridPlayerCoordinator()
            let slot3 = HybridPlayerCoordinator()
            let slot4 = HybridPlayerCoordinator()
            multiViewSlots = [primaryPlayer, slot2, slot3, slot4]
            isMultiViewEnabled = true
            focusMultiViewSlot(primaryPlayer.currentChannel == nil ? 0 : 1)
        }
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
            if !trimmed.isEmpty {
                channels = try catalog.searchChannels(query: trimmed, limit: 300)
                return
            }

            switch sidebarFilter {
            case .allChannels:
                channels = try catalog.listChannels(
                    playlistId: selectedPlaylistId,
                    groupName: nil,
                    favoritesOnly: false
                )
            case .favorites:
                channels = try catalog.listChannels(
                    playlistId: selectedPlaylistId,
                    groupName: nil,
                    favoritesOnly: true
                )
            case .group(let grp):
                channels = try catalog.listChannels(
                    playlistId: selectedPlaylistId,
                    groupName: grp,
                    favoritesOnly: false
                )
            }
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

    public func importFromURL(name: String, urlString: String) async {
        guard let catalog else { return }
        guard let url = URL(string: urlString.trimmingCharacters(in: .whitespacesAndNewlines)) else {
            bannerError = "Invalid playlist URL"
            return
        }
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
        do {
            let summary = try await catalog.importXtreamAccount(
                name: name,
                serverURL: serverURL,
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

        guard !validURLs.isEmpty else { return }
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
        guard let catalog, let src = playlist.sourceUrl, let url = URL(string: src) else { return }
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
        reloadAll()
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
}
