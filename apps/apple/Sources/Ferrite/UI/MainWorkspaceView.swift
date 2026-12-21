// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import CoreMedia
import SwiftUI

public struct MainWorkspaceView: View {
    @Bindable public var viewModel: AppViewModel
    @Environment(\.scenePhase) private var scenePhase
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    #endif
    @State private var mobileActivePane: MobilePane = .channels
    @State private var showMobileControlsOverlay: Bool = true

    private enum MobilePane: String, CaseIterable, Identifiable {
        case channels = "Channels"
        case groups = "Groups"
        case guide = "Guide"
        var id: String { rawValue }
    }

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    private var isCompactPhoneLayout: Bool {
        #if os(iOS)
        return horizontalSizeClass == .compact
        #else
        return false
        #endif
    }

    public var body: some View {
        VStack(spacing: 0) {
            if !isCompactPhoneLayout {
                HStack(spacing: 6) {
                    ForEach(WorkspaceTab.allCases) { tab in
                        Button {
                            viewModel.universal.activeTab = tab
                        } label: {
                            Label(tab.rawValue, systemImage: tab.systemImage)
                                .font(.subheadline.weight(viewModel.universal.activeTab == tab ? .semibold : .regular))
                                .padding(.horizontal, 12)
                                .padding(.vertical, 6)
                                .background(
                                    viewModel.universal.activeTab == tab
                                        ? viewModel.universal.accentPalette.color.opacity(0.22)
                                        : Color.clear,
                                    in: RoundedRectangle(cornerRadius: 8)
                                )
                        }
                        .buttonStyle(.plain)
                    }
                    Spacer()
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .ferriteBarBackground()
                Divider()
            }

            Group {
                switch viewModel.universal.activeTab {
                case .library:
                    MediaLibraryView(viewModel: viewModel)
                case .tvGuide:
                    TVGuideGridView(viewModel: viewModel)
                case .shares:
                    FilesAndSharesView(viewModel: viewModel)
                case .plugins:
                    PluginsManagerView(viewModel: viewModel)
                case .settings:
                    SettingsTabView(viewModel: viewModel)
                case .liveTV:
                    if isCompactPhoneLayout {
                        compactPhoneWorkspace
                    } else {
                        splitDesktopAndTabletWorkspace
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            if isCompactPhoneLayout {
                Divider()
                HStack(spacing: 0) {
                    ForEach(WorkspaceTab.allCases) { tab in
                        Button {
                            viewModel.universal.activeTab = tab
                        } label: {
                            VStack(spacing: 2) {
                                Image(systemName: tab.systemImage).font(.callout)
                                Text(tab.rawValue).font(.system(size: 9)).lineLimit(1)
                            }
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 6)
                            .foregroundStyle(viewModel.universal.activeTab == tab ? viewModel.universal.accentPalette.color : .secondary)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .ferriteBarBackground()
            }
        }
        .preferredColorScheme(viewModel.universal.themeMode.colorScheme)
        .tint(viewModel.universal.accentPalette.color)
        .background(viewModel.universal.themeMode == .amoledBlack ? Color.black : Color.clear)
        .onChange(of: scenePhase) { _, newPhase in
            viewModel.handleSceneActivityChange(isActive: newPhase == .active)
        }
        .sheet(isPresented: $viewModel.isShowingImportSheet) {
            ImportPlaylistSheet(viewModel: viewModel)
        }
        .sheet(isPresented: $viewModel.isShowingCastSheet) {
            CastControlSheet(viewModel: viewModel)
        }
        .sheet(isPresented: $viewModel.isShowingNetworkSheet) {
            NetworkProxySheet(viewModel: viewModel)
        }
        .alert(
            "Ferrite Notice",
            isPresented: Binding(
                get: { viewModel.bannerError != nil },
                set: { if !$0 { viewModel.bannerError = nil } }
            )
        ) {
            Button("OK", role: .cancel) { viewModel.bannerError = nil }
        } message: {
            Text(viewModel.bannerError ?? "")
        }
    }

    // MARK: - Desktop (macOS) & Tablet (iPadOS) 3-Column Workspace

    @ViewBuilder
    private var splitDesktopAndTabletWorkspace: some View {
        let split = NavigationSplitView {
            sidebarColumn
                .navigationSplitViewColumnWidth(min: 190, ideal: 220, max: 280)
        } content: {
            channelListColumn
                .navigationSplitViewColumnWidth(min: 270, ideal: 330, max: 440)
        } detail: {
            playerStageColumn
        }

        #if !os(tvOS)
        split.inspector(isPresented: $viewModel.isShowingEPGInspector) {
            EPGInspectorView(viewModel: viewModel)
                .inspectorColumnWidth(min: 290, ideal: 340, max: 460)
        }
        #else
        split
        #endif
    }

    // MARK: - Compact iPhone Layout (16:9 Docked Stage + Swipe-to-Zap + Tabbed Browser)

    private var compactPhoneWorkspace: some View {
        VStack(spacing: 0) {
            ZStack {
                Color.black

                if viewModel.isMultiViewEnabled {
                    MultiViewGridStage(viewModel: viewModel)
                } else {
                    singleVideoStage
                }

                if viewModel.player.isLoading && !viewModel.isMultiViewEnabled {
                    ProgressView().tint(.white)
                }

                if viewModel.player.showDiagnosticsHUD && viewModel.player.diagnostics.activeEngine != .idle {
                    VStack {
                        HStack {
                            Spacer()
                            DiagnosticsHUDView(diagnostics: viewModel.player.diagnostics)
                                .scaleEffect(0.86, anchor: .topTrailing)
                        }
                        Spacer()
                    }
                    .padding(8)
                }

                if viewModel.player.subtitlesEnabled && !viewModel.player.activeSubtitleText.isEmpty && !viewModel.isMultiViewEnabled {
                    VStack {
                        Spacer()
                        SubtitleOverlayView(
                            text: viewModel.player.activeSubtitleText,
                            scale: viewModel.player.subtitleScale * 0.85,
                            bgOpacity: viewModel.player.subtitleBgOpacity
                        )
                        .padding(.bottom, showMobileControlsOverlay ? 50 : 12)
                    }
                }

                if showMobileControlsOverlay, let current = viewModel.player.currentChannel {
                    VStack {
                        Spacer()
                        compactPhoneControlBar(for: current)
                    }
                    .padding(8)
                }
            }
            .aspectRatio(16.0 / 9.0, contentMode: .fit)
            .contentShape(Rectangle())
            .onTapGesture(count: 2) {
                viewModel.player.togglePlayPause()
            }
            .onTapGesture {
                showMobileControlsOverlay.toggle()
            }
            #if !os(tvOS)
            .gesture(
                DragGesture(minimumDistance: 36)
                    .onEnded { value in
                        if abs(value.translation.height) > abs(value.translation.width) {
                            // Vertical swipe on video stage zaps channels quickly on iPhone
                            viewModel.zapRelative(delta: value.translation.height < 0 ? 1 : -1)
                        }
                    }
            )
            #endif

            HStack(spacing: 8) {
                Picker("Pane", selection: $mobileActivePane) {
                    ForEach(MobilePane.allCases) { pane in
                        Text(pane.rawValue).tag(pane)
                    }
                }
                .pickerStyle(.segmented)

                Button {
                    viewModel.isShowingImportSheet = true
                } label: {
                    Image(systemName: "plus.circle.fill")
                        .font(.title3)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)

            switch mobileActivePane {
            case .channels:
                NavigationStack {
                    channelListColumn
                        .navigationTitle("Channels")
                        #if os(iOS)
                        .navigationBarTitleDisplayMode(.inline)
                        #endif
                }
            case .groups:
                sidebarColumn
            case .guide:
                EPGInspectorView(viewModel: viewModel)
            }
        }
    }

    private func compactPhoneControlBar(for channel: ChannelRecord) -> some View {
        HStack(spacing: 11) {
            Button {
                viewModel.player.togglePlayPause()
            } label: {
                Image(systemName: viewModel.player.isPlaying ? "pause.fill" : "play.fill")
            }

            Text(channel.name)
                .font(.subheadline.weight(.semibold))
                .lineLimit(1)

            Spacer()

            if viewModel.player.activeCatchup != nil {
                Button("LIVE") {
                    viewModel.player.returnToLive()
                }
                .font(.caption.bold())
                .foregroundStyle(.red)
            }

            Button {
                viewModel.player.setSubtitlesEnabled(!viewModel.player.subtitlesEnabled, persistIn: viewModel.catalog)
            } label: {
                Image(systemName: viewModel.player.subtitlesEnabled ? "captions.bubble.fill" : "captions.bubble")
            }

            Button {
                viewModel.isShowingCastSheet = true
            } label: {
                Image(systemName: "airplayvideo")
            }

            Button {
                viewModel.toggleMultiView()
            } label: {
                Image(systemName: viewModel.isMultiViewEnabled ? "square.grid.2x2.fill" : "square.grid.2x2")
            }

            if viewModel.player.diagnostics.activeEngine == .rustSampleBuffer
                && !viewModel.player.diagnostics.usingMetalDeinterlacer
                && !viewModel.isMultiViewEnabled
            {
                Button {
                    viewModel.player.togglePiP()
                } label: {
                    Image(systemName: "pip.enter")
                }
            }

            Button {
                viewModel.player.showDiagnosticsHUD.toggle()
            } label: {
                Image(systemName: "waveform.path.ecg.rectangle")
            }
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(.ultraThinMaterial, in: Capsule())
    }

    // MARK: - Column 1: Groups & Playlists Sidebar

    private var sidebarColumn: some View {
        List(selection: Binding(
            get: { viewModel.sidebarFilter },
            set: { newVal in
                if let newVal {
                    viewModel.sidebarFilter = newVal
                    viewModel.reloadChannels()
                    if isCompactPhoneLayout {
                        mobileActivePane = .channels
                    }
                }
            }
        )) {
            Section("Library") {
                Label("All Channels", systemImage: "tv")
                    .tag(SidebarFilter.allChannels)
                Label("Favorites", systemImage: "star.fill")
                    .tag(SidebarFilter.favorites)
            }

            Section("Preferences") {
                Toggle(
                    "Off-Screen Background Play",
                    isOn: Binding(
                        get: { viewModel.primaryPlayer.backgroundPlayOffscreen },
                        set: { viewModel.primaryPlayer.setBackgroundPlayOffscreen($0, persistIn: viewModel.catalog) }
                    )
                )
                .font(.caption)
                .help("Continues live audio playback while suspending GPU video presentation when minimized or off-screen.")

                Toggle(
                    "Live Channel Snapshots",
                    isOn: Binding(
                        get: { viewModel.snapshots.isEnabled },
                        set: { viewModel.snapshots.isEnabled = $0 }
                    )
                )
                .font(.caption)
                .help("Captures 1 hardware-decoded keyframe for visible channels (respects 1-connection limits).")

                Button {
                    viewModel.isShowingNetworkSheet = true
                } label: {
                    Label(
                        "Network & Proxy (\(viewModel.ipStackPreference.code.uppercased()))",
                        systemImage: "network"
                    )
                    .font(.caption)
                }
                .buttonStyle(.plain)

                Button {
                    viewModel.isShowingCastSheet = true
                } label: {
                    Label(
                        viewModel.castSession.active
                            ? "Casting: \(viewModel.castSession.deviceName ?? "Active")"
                            : "Cast / AirPlay / DLNA",
                        systemImage: "airplayvideo"
                    )
                    .font(.caption)
                }
                .buttonStyle(.plain)

                Toggle(
                    "MCP Server (:\(viewModel.mcpPort))",
                    isOn: Binding(
                        get: { viewModel.isMcpEnabled },
                        set: { viewModel.setMcpEnabled($0) }
                    )
                )
                .font(.caption)
                .help("Exposes an embedded Model Context Protocol (MCP) server to control playback, sources, channels, and settings.")

                if viewModel.isMcpEnabled {
                    Toggle(
                        "Allow LAN MCP Access",
                        isOn: Binding(
                            get: { viewModel.mcpAllowLan },
                            set: { viewModel.setMcpAllowLan($0) }
                        )
                    )
                    .font(.caption2)

                    Button {
                        viewModel.copyMcpEndpointToPasteboard()
                    } label: {
                        Label(viewModel.mcpEndpointURL, systemImage: "doc.on.doc")
                            .font(.system(size: 10, weight: .medium, design: .monospaced))
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.secondary)
                    .help("Click to copy MCP Streamable HTTP endpoint URL")
                }
            }

            if !viewModel.playlists.isEmpty {
                Section("Sources") {
                    Picker("Source", selection: Binding(
                        get: { viewModel.selectedPlaylistId ?? 0 },
                        set: { val in
                            viewModel.selectedPlaylistId = (val == 0) ? nil : val
                            viewModel.reloadAll()
                        }
                    )) {
                        Text("All Sources").tag(Int64(0))
                        ForEach(viewModel.playlists) { pl in
                            Text("\(pl.name) (\(pl.channelCount))").tag(pl.id)
                        }
                    }
                    .labelsHidden()

                    if let activePl = viewModel.playlists.first(where: { $0.id == viewModel.selectedPlaylistId }) {
                        HStack(spacing: 8) {
                            Text(activePl.sourceKind.uppercased())
                                .font(.system(size: 9, weight: .bold, design: .monospaced))
                                .foregroundStyle(.secondary)
                            if activePl.maxConnections > 1 {
                                Text("\(activePl.maxConnections) conn")
                                    .font(.system(size: 9, design: .monospaced))
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            if activePl.sourceUrl != nil || activePl.epgUrl != nil {
                                Button("Sync") {
                                    Task { await viewModel.refreshPlaylist(activePl) }
                                }
                                .ferriteBorderlessButton()
                                .font(.caption)
                            }
                            Button("Remove", role: .destructive) {
                                viewModel.deletePlaylist(activePl)
                            }
                            .ferriteBorderlessButton()
                            .font(.caption)
                        }
                    }
                }
            }

            if !viewModel.groups.isEmpty {
                Section("Groups (\(viewModel.groups.count))") {
                    ForEach(viewModel.groups) { grp in
                        HStack {
                            Text(grp.name)
                                .lineLimit(1)
                            Spacer()
                            Text("\(grp.channelCount)")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        .tag(SidebarFilter.group(grp.name))
                    }
                }
            }
        }
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                Button {
                    viewModel.isShowingImportSheet = true
                } label: {
                    Label("Add Source", systemImage: "plus")
                }
                .help("Add M3U Playlist or Xtream Codes Account")

                Button {
                    viewModel.toggleMultiView()
                } label: {
                    Label("Multi-View", systemImage: viewModel.isMultiViewEnabled ? "square.grid.2x2.fill" : "square.grid.2x2")
                }
                .help("Toggle 4-Stream Multi-View Grid")

                Button {
                    viewModel.isShowingEPGInspector.toggle()
                } label: {
                    Label("Guide", systemImage: "sidebar.right")
                }
                .help("Toggle Programme Guide & Catch-up Inspector")
            }
        }
    }

    // MARK: - Column 2: FTS5 Channel List with Hardware CGImage Snapshots & Now Playing

    private var channelListColumn: some View {
        List(viewModel.channels) { channel in
            channelRow(channel)
        }
        .searchable(
            text: Binding(
                get: { viewModel.searchQuery },
                set: { q in
                    viewModel.searchQuery = q
                    viewModel.reloadChannels()
                }
            ),
            prompt: "Search channels & groups (FTS5)…"
        )
        .overlay {
            if viewModel.channels.isEmpty {
                ContentUnavailableView {
                    Label(
                        viewModel.playlists.isEmpty ? "No IPTV Sources Loaded" : "No Matching Channels",
                        systemImage: "tv.slash"
                    )
                } description: {
                    Text(
                        viewModel.playlists.isEmpty
                            ? "Add an M3U playlist or Xtream Codes account to start watching."
                            : "Try another group or clear your search filter."
                    )
                } actions: {
                    if viewModel.playlists.isEmpty {
                        Button("Add IPTV Source…") {
                            viewModel.isShowingImportSheet = true
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func channelRow(_ channel: ChannelRecord) -> some View {
        let isCurrent = viewModel.player.currentChannel?.id == channel.id
        let nowItem = viewModel.nowPlayingByChannel[channel.id]
        let snapshotCG = viewModel.snapshots.thumbnails[channel.id]

        let button = Button {
            viewModel.selectChannel(channel)
        } label: {
            HStack(spacing: 10) {
                if let snapshotCG {
                    Image(decorative: snapshotCG, scale: 1.0)
                        .resizable()
                        .aspectRatio(16.0 / 9.0, contentMode: .fill)
                        .frame(width: 56, height: 32)
                        .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 5, style: .continuous)
                                .strokeBorder(isCurrent ? Color.accentColor : .white.opacity(0.15), lineWidth: 1)
                        )
                } else {
                    Image(systemName: isCurrent ? "play.circle.fill" : "tv.circle")
                        .font(.title3)
                        .foregroundStyle(isCurrent ? Color.accentColor : .secondary)
                }

                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 5) {
                        Text(channel.name)
                            .font(.body.weight(isCurrent ? .semibold : .regular))
                            .lineLimit(1)

                        if channel.hasCatchup {
                            Image(systemName: "clock.arrow.circlepath")
                                .font(.system(size: 10))
                                .foregroundStyle(.orange)
                                .help("Catch-up Archive (\(channel.catchupDays)d)")
                        }
                    }

                    if let nowItem {
                        Text(nowItem.title)
                            .font(.caption)
                            .foregroundStyle(.primary.opacity(0.82))
                            .lineLimit(1)

                        ProgressView(value: nowItem.progress(at: viewModel.nowTimestamp))
                            .progressViewStyle(.linear)
                            .tint(isCurrent ? .accentColor : .secondary)
                            .scaleEffect(x: 1, y: 0.55, anchor: .center)
                    } else {
                        HStack(spacing: 6) {
                            Text(channel.groupName)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)

                            if channel.streamCount > 1 {
                                Text("\(channel.streamCount) lines")
                                    .font(.system(size: 10, weight: .medium))
                                    .padding(.horizontal, 5)
                                    .padding(.vertical, 1)
                                    .background(.quaternary, in: Capsule())
                            }
                        }
                    }
                }

                Spacer()

                Button {
                    viewModel.toggleFavorite(channel)
                } label: {
                    Image(systemName: channel.isFavorite ? "star.fill" : "star")
                        .foregroundStyle(channel.isFavorite ? .yellow : .secondary)
                }
                .buttonStyle(.plain)
            }
            .padding(.vertical, 3)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onAppear {
            viewModel.snapshots.requestSnapshotIfEligible(
                for: channel,
                isActivelyPlayingAnotherStream: viewModel.player.diagnostics.activeEngine != .idle,
                sourceMaxConnections: viewModel.maxConnectionsForPlaylist(channel.playlistId)
            )
        }

        #if !os(tvOS)
        button.onHover { hovering in
            if hovering {
                viewModel.player.prewarmHover(channel: channel)
            }
        }
        #else
        button
        #endif
    }

    // MARK: - Column 3: Hybrid Hardware Video Stage & OSD

    private var playerStageColumn: some View {
        ZStack {
            Color.black.ignoresSafeArea()

            if viewModel.isMultiViewEnabled {
                MultiViewGridStage(viewModel: viewModel)
                    .ignoresSafeArea()
            } else {
                singleVideoStage
            }

            if viewModel.player.isLoading && !viewModel.isMultiViewEnabled {
                ProgressView()
                    .tint(.white)
            }

            if let err = viewModel.player.errorMessage, !viewModel.isMultiViewEnabled {
                VStack(spacing: 10) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.largeTitle)
                        .foregroundStyle(.orange)
                    Text(err)
                        .font(.callout)
                        .multilineTextAlignment(.center)
                        .foregroundStyle(.white)
                    if let ch = viewModel.player.currentChannel {
                        Button("Retry") {
                            viewModel.selectChannel(ch)
                        }
                        .buttonStyle(.borderedProminent)
                    }
                }
                .padding(20)
                .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 14))
            }

            if viewModel.player.showDiagnosticsHUD && viewModel.player.diagnostics.activeEngine != .idle {
                VStack {
                    HStack {
                        Spacer()
                        DiagnosticsHUDView(diagnostics: viewModel.player.diagnostics)
                    }
                    Spacer()
                }
                .padding(16)
            }

            if viewModel.player.subtitlesEnabled && !viewModel.player.activeSubtitleText.isEmpty && !viewModel.isMultiViewEnabled {
                VStack {
                    Spacer()
                    SubtitleOverlayView(
                        text: viewModel.player.activeSubtitleText,
                        scale: viewModel.player.subtitleScale,
                        bgOpacity: viewModel.player.subtitleBgOpacity
                    )
                    .padding(.bottom, 76)
                }
            }

            if let seg = viewModel.universal.activeSkipSegments,
               let endMs = seg.introEndMs,
               viewModel.universal.skipIntroMode != .off,
               !viewModel.isMultiViewEnabled
            {
                VStack {
                    Spacer()
                    HStack {
                        Spacer()
                        Button {
                            let target = CMTime(value: endMs, timescale: 1000)
                            viewModel.primaryPlayer.avEngine.player.seek(to: target)
                            viewModel.universal.activeSkipSegments = nil
                        } label: {
                            Label("Skip Intro", systemImage: "forward.end.fill")
                                .font(.subheadline.bold())
                                .padding(.horizontal, 14)
                                .padding(.vertical, 8)
                        }
                        .buttonStyle(.borderedProminent)
                        .padding(.trailing, 20)
                        .padding(.bottom, 82)
                    }
                }
            }

            if let current = viewModel.player.currentChannel {
                VStack {
                    Spacer()
                    controlBar(for: current)
                }
                .padding(16)
            }
        }
    }

    @ViewBuilder
    private var singleVideoStage: some View {
        switch viewModel.primaryPlayer.diagnostics.activeEngine {
        case .rustSampleBuffer:
            if viewModel.primaryPlayer.diagnostics.usingMetalDeinterlacer {
                MetalVideoLayerView(metalLayer: viewModel.primaryPlayer.rustEngine.metalDeinterlacer.metalLayer)
                    .ignoresSafeArea()
            } else {
                RustSampleBufferLayerView(displayLayer: viewModel.primaryPlayer.rustEngine.displayLayer)
                    .ignoresSafeArea()
            }
        case .avPlayer:
            AVPlayerContainerView(player: viewModel.primaryPlayer.avEngine.player)
                .ignoresSafeArea()
        case .idle:
            VStack(spacing: 12) {
                Image(systemName: "play.tv")
                    .font(.system(size: 48))
                    .foregroundStyle(.white.opacity(0.35))
                Text("Select a channel to start playback")
                    .font(.headline)
                    .foregroundStyle(.white.opacity(0.6))
                Text("HTTP-TS · HLS · HTTP-FLV · IPv4/IPv6 UDP/RTP → HW/SW CoreMedia EDR / Metal 1080i → AirPlay / DLNA / Cast")
                    .font(.caption)
                    .foregroundStyle(.white.opacity(0.38))
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 16)
            }
        }
    }

    private func controlBar(for channel: ChannelRecord) -> some View {
        let nowItem = viewModel.nowPlayingByChannel[channel.id]
        return HStack(spacing: 12) {
            Button {
                viewModel.player.togglePlayPause()
            } label: {
                Image(systemName: viewModel.player.isPlaying ? "pause.fill" : "play.fill")
                    .font(.title3)
            }
            .buttonStyle(.plain)

            Button {
                viewModel.zapRelative(delta: -1)
            } label: {
                Image(systemName: "chevron.up")
            }
            .buttonStyle(.plain)
            .help("Previous Channel")

            Button {
                viewModel.zapRelative(delta: 1)
            } label: {
                Image(systemName: "chevron.down")
            }
            .buttonStyle(.plain)
            .help("Next Channel")

            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(channel.name)
                        .font(.headline)
                        .lineLimit(1)

                    if viewModel.isMultiViewEnabled {
                        Text("SLOT \(viewModel.focusedSlotIndex + 1)")
                            .font(.system(size: 9, weight: .bold))
                            .padding(.horizontal, 5)
                            .padding(.vertical, 1)
                            .background(Color.accentColor.opacity(0.25), in: Capsule())
                            .foregroundStyle(Color.accentColor)
                    }

                    if viewModel.player.activeCatchup != nil {
                        Text("CATCH-UP")
                            .font(.system(size: 9, weight: .bold))
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(Color.orange.opacity(0.25), in: Capsule())
                            .foregroundStyle(.orange)
                    }
                }

                if let catchup = viewModel.player.activeCatchup {
                    Text(catchup.title)
                        .font(.caption)
                        .foregroundStyle(.orange)
                        .lineLimit(1)
                } else if let nowItem {
                    Text("Now: \(nowItem.title)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                } else {
                    Text(channel.groupName)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }

            if viewModel.player.activeCatchup != nil {
                Button("Back to Live") {
                    viewModel.player.returnToLive()
                }
                .buttonStyle(.borderedProminent)
                .tint(.red)
                .ferriteSmallControl()
            }

            Spacer()

            if viewModel.player.availableRoutes.count > 1 {
                Menu {
                    ForEach(viewModel.player.availableRoutes) { route in
                        Button {
                            viewModel.player.switchRoute(to: route.index, persistIn: viewModel.catalog)
                        } label: {
                            HStack {
                                Text(route.displayTitle)
                                if route.index == viewModel.player.activeRouteIndex {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                } label: {
                    Label(
                        viewModel.player.availableRoutes[viewModel.player.activeRouteIndex].displayTitle,
                        systemImage: "arrow.triangle.branch"
                    )
                    .font(.caption)
                }
                .ferriteCompactMenu()
                .fixedSize()
            }

            if viewModel.player.availableAudioTracks.count > 1 {
                let currentTrackTitle = viewModel.player.availableAudioTracks
                    .first(where: { $0.index == viewModel.player.selectedAudioTrackIndex })?
                    .displayTitle ?? "Audio"
                Menu {
                    ForEach(viewModel.player.availableAudioTracks) { track in
                        Button {
                            viewModel.player.selectAudioTrack(track.index)
                        } label: {
                            HStack {
                                Text(track.displayTitle)
                                if track.index == viewModel.player.selectedAudioTrackIndex {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                } label: {
                    Label(currentTrackTitle, systemImage: "waveform")
                        .font(.caption)
                }
                .ferriteCompactMenu()
                .fixedSize()
            }

            // Subtitles & Closed Captions Menu (Tracks, Delay, Font Scale)
            Menu {
                Button {
                    viewModel.player.selectSubtitleTrack(-1, persistIn: viewModel.catalog)
                } label: {
                    HStack {
                        Text("Off")
                        if !viewModel.player.subtitlesEnabled || viewModel.player.selectedSubtitleTrackIndex < 0 {
                            Image(systemName: "checkmark")
                        }
                    }
                }

                if viewModel.player.availableSubtitleTracks.isEmpty {
                    Button {
                        viewModel.player.setSubtitlesEnabled(true, persistIn: viewModel.catalog)
                    } label: {
                        HStack {
                            Text("Auto (CC / Teletext / WebVTT)")
                            if viewModel.player.subtitlesEnabled {
                                Image(systemName: "checkmark")
                            }
                        }
                    }
                } else {
                    ForEach(viewModel.player.availableSubtitleTracks) { sub in
                        Button {
                            viewModel.player.selectSubtitleTrack(sub.index, persistIn: viewModel.catalog)
                        } label: {
                            HStack {
                                Text(sub.displayTitle)
                                if viewModel.player.subtitlesEnabled && sub.index == viewModel.player.selectedSubtitleTrackIndex {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                }

                Divider()
                Button("Delay −250 ms (\(viewModel.player.subtitleDelayMs) ms)") {
                    viewModel.player.adjustSubtitleDelay(deltaMs: -250, persistIn: viewModel.catalog)
                }
                Button("Delay +250 ms") {
                    viewModel.player.adjustSubtitleDelay(deltaMs: 250, persistIn: viewModel.catalog)
                }
                Button("Reset Subtitle Delay") {
                    viewModel.player.adjustSubtitleDelay(deltaMs: 0, reset: true, persistIn: viewModel.catalog)
                }
                Divider()
                Button("Font Size: Small (0.85×)") {
                    viewModel.player.setSubtitleScale(0.85, persistIn: viewModel.catalog)
                }
                Button("Font Size: Standard (1.0×)") {
                    viewModel.player.setSubtitleScale(1.0, persistIn: viewModel.catalog)
                }
                Button("Font Size: Large (1.3×)") {
                    viewModel.player.setSubtitleScale(1.3, persistIn: viewModel.catalog)
                }
            } label: {
                Label("CC", systemImage: viewModel.player.subtitlesEnabled ? "captions.bubble.fill" : "captions.bubble")
                    .font(.caption)
            }
            .ferriteCompactMenu()
            .fixedSize()

            // Hardware / Software Decode Mode & HDR Menu
            Menu {
                Section("Video Decoder") {
                    ForEach(DecodeModePreference.allCases) { dec in
                        Button {
                            viewModel.player.setDecodePreference(dec, persistIn: viewModel.catalog)
                        } label: {
                            HStack {
                                Text(dec.rawValue)
                                if dec == viewModel.player.decodePreference {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                }
                Section("HDR & Dynamic Range") {
                    ForEach(HdrModePreference.allCases) { hdrPref in
                        Button {
                            viewModel.player.setHdrPreference(hdrPref, persistIn: viewModel.catalog)
                        } label: {
                            HStack {
                                Text(hdrPref.rawValue)
                                if hdrPref == viewModel.player.hdrPreference {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                }
                Section("Pipeline Engine") {
                    ForEach(EnginePreference.allCases) { pref in
                        Button {
                            viewModel.player.setEnginePreference(pref)
                        } label: {
                            HStack {
                                Text(pref.rawValue)
                                if pref == viewModel.player.enginePreference {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                }
            } label: {
                Label(
                    !viewModel.player.diagnostics.hdrBadge.isEmpty
                        ? "\(viewModel.player.decodePreference.shortBadge) · \(viewModel.player.diagnostics.hdrBadge)"
                        : viewModel.player.decodePreference.shortBadge,
                    systemImage: "cpu"
                )
                .font(.caption)
            }
            .ferriteCompactMenu()
            .fixedSize()

            #if !os(tvOS)
            Slider(
                value: Binding(
                    get: { Double(viewModel.player.volume) },
                    set: { viewModel.player.volume = Float($0) }
                ),
                in: 0...1
            )
            .frame(width: 72)
            #endif

            AirPlayRoutePickerButton()
                .frame(width: 24, height: 24)
                .help("AirPlay 2 Route Picker")

            Button {
                viewModel.isShowingCastSheet = true
            } label: {
                Image(systemName: viewModel.castSession.active ? "tv.and.mediabox.fill" : "tv.and.mediabox")
                    .foregroundStyle(viewModel.castSession.active ? Color.accentColor : .primary)
            }
            .buttonStyle(.plain)
            .help("Cast via DLNA / AirPlay / Google Cast")

            Button {
                viewModel.isShowingNetworkSheet = true
            } label: {
                Image(systemName: "network")
                    .foregroundStyle(viewModel.proxyMode != .off ? Color.accentColor : .primary)
            }
            .buttonStyle(.plain)
            .help("IPv4/IPv6 Stack, Smart Routing & Proxy")

            Button {
                viewModel.toggleMultiView()
            } label: {
                Image(systemName: viewModel.isMultiViewEnabled ? "square.grid.2x2.fill" : "square.grid.2x2")
                    .foregroundStyle(viewModel.isMultiViewEnabled ? Color.accentColor : .primary)
            }
            .buttonStyle(.plain)
            .help("Toggle Multi-View Grid")

            Button {
                viewModel.isShowingEPGInspector.toggle()
            } label: {
                Image(systemName: "list.bullet.rectangle")
                    .foregroundStyle(viewModel.isShowingEPGInspector ? Color.accentColor : .primary)
            }
            .buttonStyle(.plain)
            .help("Toggle Programme Guide & Catch-up")

            if viewModel.player.diagnostics.activeEngine == .rustSampleBuffer
                && !viewModel.player.diagnostics.usingMetalDeinterlacer
                && !viewModel.isMultiViewEnabled
            {
                Button {
                    viewModel.player.togglePiP()
                } label: {
                    Image(systemName: "pip.enter")
                }
                .buttonStyle(.plain)
                .help("Picture in Picture")
            }

            Button {
                viewModel.player.showDiagnosticsHUD.toggle()
            } label: {
                Image(systemName: "waveform.path.ecg.rectangle")
                    .foregroundStyle(viewModel.player.showDiagnosticsHUD ? Color.accentColor : .primary)
            }
            .buttonStyle(.plain)
            .help("Toggle Diagnostics HUD")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(.white.opacity(0.14), lineWidth: 1)
        )
    }
}
