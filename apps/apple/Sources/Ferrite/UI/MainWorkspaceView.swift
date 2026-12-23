// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import CoreMedia
import SwiftUI

/// Primary Apple Liquid Glass Workspace (`macOS 14+`, `iOS 17+`, `iPadOS 17+`):
/// - Floating Liquid Glass navigation capsule bar with dedicated **Video** tab separate from **Live TV**
/// - User-resizable sidebar & channel list columns with `LiquidGlassVerticalSplitter`
/// - M3U8 / HLS / MPEG-TS / UDP / Catch-up / Multi-Line filter chips
/// - M3U8 variant resolution menu (`Auto` default)
/// - Explicit **Full Screen** and **Exit Full Screen** player buttons (never hijacks OS window maximize)
public struct MainWorkspaceView: View {
    @Bindable public var viewModel: AppViewModel
    @Environment(\.scenePhase) private var scenePhase
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    #endif
    @State private var mobileActivePane: MobilePane = .channels
    @State private var showMobileControlsOverlay: Bool = true
    @State private var isSidebarCollapsed: Bool = false
    @State private var isPlayerHudVisible: Bool = true
    @State private var hudAutoHideTask: Task<Void, Never>?
    @State private var editingPlaylist: PlaylistSummary? = nil
    @State private var editFeedName: String = ""
    @State private var editFeedUrl: String = ""
    @State private var editFeedEpgUrl: String = ""
    @State private var isSavingFeedEdit: Bool = false
    @Namespace private var tabBarNamespace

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

    private var isIPadLayout: Bool {
        #if os(iOS)
        return UIDevice.current.userInterfaceIdiom == .pad
        #else
        return false
        #endif
    }

    @ViewBuilder
    private func tabDestinationView(for tab: WorkspaceTab) -> some View {
        switch tab {
        case .library:
            MediaLibraryView(viewModel: viewModel)
        case .video:
            VideoPlayerTabView(viewModel: viewModel)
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
                resizableDesktopAndTabletWorkspace
            }
        }
    }

    public var body: some View {
        Group {
            if viewModel.isVideoFullscreen {
                Group {
                    if viewModel.universal.activeTab == .video || viewModel.primaryPlayer.isVodPlayback {
                        VideoPlayerTabView(viewModel: viewModel)
                    } else {
                        playerStageColumn
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .ignoresSafeArea()
                .transition(.opacity.combined(with: .scale(scale: 0.985)))
            } else {
                #if os(iOS)
                if #available(iOS 18.0, *), isIPadLayout {
                    // Native Apple iPadOS 18/26 HIG: sidebarAdaptable floating Liquid Glass top tab bar
                    // that seamlessly morphs into a collapsible sidebar and adapts in Split View / Stage Manager.
                    TabView(selection: Binding(
                        get: { viewModel.universal.activeTab },
                        set: { newTab in
                            withAnimation(.spring(response: 0.30, dampingFraction: 0.85)) {
                                viewModel.universal.activeTab = newTab
                            }
                        }
                    )) {
                        ForEach(WorkspaceTab.allCases) { tab in
                            Tab(tab.rawValue, systemImage: tab.systemImage, value: tab) {
                                tabDestinationView(for: tab)
                                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                            }
                        }
                    }
                    .tabViewStyle(.sidebarAdaptable)
                } else {
                    standardChromeLayout
                }
                #else
                standardChromeLayout
                #endif
            }
        }
        .animation(.spring(response: 0.30, dampingFraction: 0.86), value: viewModel.isVideoFullscreen)
        .preferredColorScheme(viewModel.universal.themeMode.colorScheme)
        .tint(viewModel.universal.accentPalette.color)
        .background(viewModel.universal.themeMode == .amoledBlack ? Color.black : Color.clear)
        .onChange(of: scenePhase) { _, newPhase in
            viewModel.handleSceneActivityChange(isActive: newPhase == .active)
        }
        .sheet(isPresented: $viewModel.isShowingImportSheet) {
            ImportPlaylistSheet(viewModel: viewModel)
        }
        .sheet(item: $editingPlaylist) { playlist in
            editLiveFeedSheet(for: playlist)
        }
        .sheet(isPresented: $viewModel.isShowingCastSheet) {
            CastControlSheet(viewModel: viewModel)
        }
        .sheet(isPresented: $viewModel.isShowingNetworkSheet) {
            NetworkProxySheet(viewModel: viewModel)
        }
        .overlay(alignment: .top) {
            if let toast = viewModel.transientToastMessage, !toast.isEmpty {
                HStack(spacing: 8) {
                    Image(systemName: "exclamationmark.shield.fill")
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(.orange)
                    Text(toast)
                        .font(.caption.weight(.medium))
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .liquidGlassCapsule(tint: .orange, interactive: false)
                .padding(.top, 12)
                .padding(.horizontal, 16)
                .allowsHitTesting(false)
                .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .animation(.spring(response: 0.28, dampingFraction: 0.86), value: viewModel.transientToastMessage)
        #if os(macOS)
        .toolbar {
            ToolbarItem(placement: .navigation) {
                if viewModel.universal.activeTab == .liveTV {
                    Button {
                        withAnimation(.spring(response: 0.26, dampingFraction: 0.84)) {
                            isSidebarCollapsed.toggle()
                        }
                    } label: {
                        Label(
                            isSidebarCollapsed ? "Show Sidebar" : "Hide Sidebar",
                            systemImage: "sidebar.left"
                        )
                    }
                    .help(isSidebarCollapsed ? "Show Resizable Sidebar" : "Hide Resizable Sidebar")
                }
            }

            ToolbarItem(placement: .principal) {
                Picker("Workspace", selection: Binding(
                    get: { viewModel.universal.activeTab },
                    set: { newTab in
                        withAnimation(.spring(response: 0.28, dampingFraction: 0.84)) {
                            viewModel.universal.activeTab = newTab
                        }
                    }
                )) {
                    ForEach(WorkspaceTab.allCases) { tab in
                        Text(tab.shortToolbarTitle)
                            .tag(tab)
                    }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
            }

            ToolbarItemGroup(placement: .primaryAction) {
                if viewModel.universal.activeTab == .liveTV {
                    Button {
                        viewModel.isShowingImportSheet = true
                    } label: {
                        Label("Add Feed", systemImage: "plus")
                    }
                    .help("Add M3U / Xtream Live Feed")

                    Button {
                        viewModel.toggleMultiView()
                    } label: {
                        Label(
                            "Multi-View",
                            systemImage: viewModel.isMultiViewEnabled ? "square.grid.2x2.fill" : "square.grid.2x2"
                        )
                    }
                    .help("Toggle 4-Stream Multi-View Grid")

                    Button {
                        viewModel.isShowingEPGInspector.toggle()
                    } label: {
                        Label("Programme Guide", systemImage: "sidebar.right")
                    }
                    .help("Toggle Programme Guide & Catch-up Inspector")
                }
            }
        }
        .toolbar(viewModel.isVideoFullscreen ? .hidden : .visible, for: .windowToolbar)
        .background(MacWindowChromeConfigurator(isFullscreen: viewModel.isVideoFullscreen))
        #endif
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

    private var standardChromeLayout: some View {
        VStack(spacing: 0) {
            #if !os(macOS)
            if !isCompactPhoneLayout {
                liquidGlassTopTabHeader
            }
            #endif

            ZStack {
                tabDestinationView(for: viewModel.universal.activeTab)
                    .id(viewModel.universal.activeTab)
                    .transition(.opacity.combined(with: .scale(scale: 0.992)))
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .animation(.spring(response: 0.28, dampingFraction: 0.86), value: viewModel.universal.activeTab)

            if isCompactPhoneLayout {
                liquidGlassCompactBottomBar
            }
        }
    }

    // MARK: - Liquid Glass Floating Navigation Bars

    private var liquidGlassTopTabHeader: some View {
        LiquidGlassGroup(spacing: 8) {
            HStack(spacing: 8) {
                if viewModel.universal.activeTab == .liveTV {
                    Button {
                        withAnimation(.spring(response: 0.26, dampingFraction: 0.84)) {
                            isSidebarCollapsed.toggle()
                        }
                    } label: {
                        Image(systemName: "sidebar.left")
                            .font(.callout.weight(.semibold))
                            .padding(7)
                    }
                    .buttonStyle(.plain)
                    .liquidGlassCapsule()
                    .ferritePointerHover()
                    .help(isSidebarCollapsed ? "Show Resizable Sidebar" : "Hide Resizable Sidebar")
                }

                // Horizontally scrollable Liquid Glass tab bar so ALL 7 tabs (including Settings)
                // remain reachable and clickable even at the 960x600 minimum desktop window size.
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 3) {
                        ForEach(WorkspaceTab.allCases) { tab in
                            let isSelected = viewModel.universal.activeTab == tab
                            Button {
                                withAnimation(.spring(response: 0.28, dampingFraction: 0.84)) {
                                    viewModel.universal.activeTab = tab
                                }
                            } label: {
                                HStack(spacing: 5) {
                                    Image(systemName: tab.systemImage)
                                        .font(.caption.weight(.semibold))
                                    Text(tab.rawValue)
                                        .font(.subheadline.weight(isSelected ? .semibold : .medium))
                                        .lineLimit(1)
                                    if tab == .video && viewModel.primaryPlayer.isVodPlayback && viewModel.primaryPlayer.isPlaying {
                                        Circle()
                                            .fill(viewModel.universal.accentPalette.color)
                                            .frame(width: 6, height: 6)
                                    }
                                }
                                .padding(.horizontal, 10)
                                .padding(.vertical, 6)
                                .foregroundStyle(isSelected ? viewModel.universal.accentPalette.color : .primary.opacity(0.84))
                                .background {
                                    if isSelected {
                                        Capsule(style: .continuous)
                                            .fill(viewModel.universal.accentPalette.color.opacity(0.20))
                                            .overlay(
                                                Capsule(style: .continuous)
                                                    .strokeBorder(viewModel.universal.accentPalette.color.opacity(0.45), lineWidth: 0.8)
                                            )
                                            .liquidGlassMorphID("activeWorkspaceTab", in: tabBarNamespace)
                                    }
                                }
                            }
                            .buttonStyle(.plain)
                            .ferritePointerHover()
                        }
                    }
                    .padding(4)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .liquidGlassCapsule(interactive: false)

                if viewModel.universal.activeTab == .liveTV {
                    HStack(spacing: 6) {
                        Button {
                            viewModel.isShowingImportSheet = true
                        } label: {
                            Label("Add Feed", systemImage: "plus")
                                .font(.caption.weight(.semibold))
                                .padding(.horizontal, 10)
                                .padding(.vertical, 6)
                        }
                        .buttonStyle(.plain)
                        .liquidGlassCapsule()
                        .ferritePointerHover()
                        .help("Add M3U / Xtream Live Feed")

                        Button {
                            viewModel.toggleMultiView()
                        } label: {
                            Image(systemName: viewModel.isMultiViewEnabled ? "square.grid.2x2.fill" : "square.grid.2x2")
                                .font(.callout)
                                .padding(7)
                        }
                        .buttonStyle(.plain)
                        .liquidGlassCapsule(tint: viewModel.isMultiViewEnabled ? viewModel.universal.accentPalette.color : nil)
                        .ferritePointerHover()
                        .help("Toggle 4-Stream Multi-View Grid")

                        Button {
                            viewModel.isShowingEPGInspector.toggle()
                        } label: {
                            Image(systemName: "sidebar.right")
                                .font(.callout)
                                .padding(7)
                        }
                        .buttonStyle(.plain)
                        .liquidGlassCapsule(tint: viewModel.isShowingEPGInspector ? viewModel.universal.accentPalette.color : nil)
                        .ferritePointerHover()
                        .help("Toggle Programme Guide & Catch-up Inspector")
                    }
                    .fixedSize()
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .ferriteBarBackground()
    }

    private func beginEditingFeed(_ playlist: PlaylistSummary) {
        editFeedName = playlist.name
        editFeedUrl = playlist.sourceUrl ?? ""
        editFeedEpgUrl = playlist.epgUrl ?? ""
        editingPlaylist = playlist
    }

    private func editLiveFeedSheet(for playlist: PlaylistSummary) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Label("Edit Live Feed", systemImage: "antenna.radiowaves.left.and.right")
                    .font(.title3.weight(.semibold))
                Spacer()
                Text(playlist.sourceKind.uppercased())
                    .font(.caption2.weight(.bold).monospaced())
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(.quaternary, in: Capsule())
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Feed Name").font(.caption).foregroundStyle(.secondary)
                TextField("My IPTV Feed", text: $editFeedName)
                    .ferriteRoundedTextField()
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("M3U / M3U8 Playlist URL").font(.caption).foregroundStyle(.secondary)
                TextField("https://example.com/playlist.m3u8", text: $editFeedUrl)
                    .ferriteRoundedTextField()
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Custom XMLTV EPG URL (optional)").font(.caption).foregroundStyle(.secondary)
                TextField("https://example.com/epg.xml.gz", text: $editFeedEpgUrl)
                    .ferriteRoundedTextField()
            }

            HStack {
                Button("Remove Feed", role: .destructive) {
                    viewModel.deletePlaylist(playlist)
                    editingPlaylist = nil
                }
                Spacer()
                Button("Cancel") {
                    editingPlaylist = nil
                }
                Button(isSavingFeedEdit ? "Saving…" : "Save & Sync") {
                    isSavingFeedEdit = true
                    Task {
                        await viewModel.updateLiveFeed(
                            playlist,
                            name: editFeedName,
                            urlString: editFeedUrl,
                            epgUrlString: editFeedEpgUrl
                        )
                        isSavingFeedEdit = false
                        editingPlaylist = nil
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(isSavingFeedEdit || editFeedUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(22)
        #if os(macOS)
        .frame(width: 480)
        #endif
    }

    private var liquidGlassCompactBottomBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                ForEach(WorkspaceTab.allCases) { tab in
                    let isSelected = viewModel.universal.activeTab == tab
                    Button {
                        withAnimation(.spring(response: 0.28, dampingFraction: 0.85)) {
                            viewModel.universal.activeTab = tab
                        }
                    } label: {
                        VStack(spacing: 2) {
                            Image(systemName: tab.systemImage).font(.callout)
                            Text(tab.rawValue).font(.system(size: 9.5, weight: isSelected ? .semibold : .regular)).lineLimit(1)
                        }
                        .padding(.horizontal, 11)
                        .padding(.vertical, 6)
                        .foregroundStyle(isSelected ? viewModel.universal.accentPalette.color : .secondary)
                        .background(
                            isSelected ? viewModel.universal.accentPalette.color.opacity(0.18) : Color.clear,
                            in: Capsule(style: .continuous)
                        )
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
        }
        .ferriteBarBackground()
    }

    // MARK: - Resizable Desktop (macOS) & Tablet (iPadOS) 3-Column Live TV Workspace

    @ViewBuilder
    private var resizableDesktopAndTabletWorkspace: some View {
        let workspace = HStack(spacing: 0) {
            #if !os(tvOS)
            if !isSidebarCollapsed {
                sidebarColumn
                    .frame(width: viewModel.sidebarWidth)
                LiquidGlassVerticalSplitter(
                    width: $viewModel.sidebarWidth,
                    minWidth: 180,
                    maxWidth: 420,
                    defaultWidth: 240
                ) { committed in
                    viewModel.persistSidebarWidth(committed)
                }
            }

            channelListColumn
                .frame(width: viewModel.channelListWidth)

            LiquidGlassVerticalSplitter(
                width: $viewModel.channelListWidth,
                minWidth: 260,
                maxWidth: 480,
                defaultWidth: 330
            )
            #endif

            playerStageColumn
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }

        #if !os(tvOS)
        workspace.inspector(isPresented: $viewModel.isShowingEPGInspector) {
            EPGInspectorView(viewModel: viewModel)
                .inspectorColumnWidth(min: 290, ideal: 340, max: 460)
        }
        #else
        workspace
        #endif
    }

    // MARK: - Compact iPhone Layout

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
                        if viewModel.player.subtitlePosition != "top" {
                            Spacer()
                        }
                        SubtitleOverlayView(
                            text: viewModel.player.activeSubtitleText,
                            scale: viewModel.player.subtitleScale * 0.85,
                            bgOpacity: viewModel.player.subtitleBgOpacity,
                            colorHex: viewModel.player.subtitleColor,
                            style: viewModel.player.subtitleStyle,
                            fontFamily: viewModel.player.subtitleFontFamily,
                            bold: viewModel.player.subtitleBold
                        )
                        .padding(.top, viewModel.player.subtitlePosition == "top" ? 12 : 0)
                        .padding(.bottom, viewModel.player.subtitlePosition == "bottom" ? (showMobileControlsOverlay ? 50 : 12) : 0)
                        if viewModel.player.subtitlePosition != "bottom" {
                            Spacer()
                        }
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
                channelListColumn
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

            liveHlsResolutionCompactMenu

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
                viewModel.player.showDiagnosticsHUD.toggle()
            } label: {
                Image(systemName: "waveform.path.ecg.rectangle")
            }

            Button {
                if viewModel.isVideoFullscreen {
                    viewModel.exitVideoFullscreen()
                } else {
                    viewModel.enterVideoFullscreen()
                }
            } label: {
                Image(systemName: viewModel.isVideoFullscreen
                    ? "arrow.down.right.and.arrow.up.left"
                    : "arrow.up.left.and.arrow.down.right")
            }
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .liquidGlassCapsule()
    }

    // MARK: - Column 1: Resizable Groups & Playlists Sidebar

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
            Section("Live Catalog") {
                Label("All Channels", systemImage: "tv")
                    .tag(SidebarFilter.allChannels)
                Label("Favorites", systemImage: "star.fill")
                    .tag(SidebarFilter.favorites)
            }

            Section("Live Feeds") {
                Button {
                    viewModel.isShowingImportSheet = true
                } label: {
                    Label("Add Live Feed (M3U / Xtream)…", systemImage: "plus.circle.fill")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(viewModel.universal.accentPalette.color)
                }
                .buttonStyle(.plain)

                if !viewModel.playlists.isEmpty {
                    Picker("Active Feed", selection: Binding(
                        get: { viewModel.selectedPlaylistId ?? 0 },
                        set: { val in
                            viewModel.selectedPlaylistId = (val == 0) ? nil : val
                            viewModel.reloadAll()
                        }
                    )) {
                        Text("All Feeds (\(viewModel.playlists.count))").tag(Int64(0))
                        ForEach(viewModel.playlists) { pl in
                            Text("\(pl.name) (\(pl.channelCount))").tag(pl.id)
                        }
                    }
                    .labelsHidden()

                    ForEach(viewModel.playlists) { pl in
                        let isFocusedFeed = viewModel.selectedPlaylistId == pl.id
                        HStack(spacing: 6) {
                            Button {
                                viewModel.selectedPlaylistId = isFocusedFeed ? nil : pl.id
                                viewModel.reloadAll()
                            } label: {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(pl.name)
                                        .font(.caption.weight(isFocusedFeed ? .semibold : .regular))
                                        .foregroundStyle(isFocusedFeed ? viewModel.universal.accentPalette.color : .primary)
                                        .lineLimit(1)
                                    Text("\(pl.sourceKind.uppercased()) · \(pl.channelCount) ch")
                                        .font(.system(size: 9, design: .monospaced))
                                        .foregroundStyle(.secondary)
                                }
                            }
                            .buttonStyle(.plain)

                            Spacer(minLength: 4)

                            Button {
                                beginEditingFeed(pl)
                            } label: {
                                Image(systemName: "pencil")
                                    .font(.caption2)
                            }
                            .ferriteBorderlessButton()
                            .help("Edit Live Feed")

                            if pl.sourceUrl != nil || pl.epgUrl != nil {
                                Button {
                                    Task { await viewModel.refreshPlaylist(pl) }
                                } label: {
                                    Image(systemName: "arrow.clockwise")
                                        .font(.caption2)
                                }
                                .ferriteBorderlessButton()
                                .help("Sync Live Feed")
                            }

                            Button(role: .destructive) {
                                viewModel.deletePlaylist(pl)
                            } label: {
                                Image(systemName: "trash")
                                    .font(.caption2)
                            }
                            .ferriteBorderlessButton()
                            .help("Remove Live Feed")
                        }
                        .contextMenu {
                            Button {
                                beginEditingFeed(pl)
                            } label: {
                                Label("Edit Live Feed…", systemImage: "pencil")
                            }
                            if let src = pl.sourceUrl, !src.isEmpty {
                                Button {
                                    viewModel.copyTextToClipboard(src)
                                } label: {
                                    Label("Copy Feed URL", systemImage: "doc.on.doc")
                                }
                            }
                            if pl.sourceUrl != nil || pl.epgUrl != nil {
                                Button {
                                    Task { await viewModel.refreshPlaylist(pl) }
                                } label: {
                                    Label("Sync Now", systemImage: "arrow.clockwise")
                                }
                            }
                            Divider()
                            Button(role: .destructive) {
                                viewModel.deletePlaylist(pl)
                            } label: {
                                Label("Remove Feed", systemImage: "trash")
                            }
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
        #if !os(tvOS)
        .listStyle(.sidebar)
        #else
        .listStyle(.grouped)
        #endif
    }

    // MARK: - Column 2: Searchable & M3U8-Filterable Channel List

    private var channelListColumn: some View {
        VStack(spacing: 0) {
            // Search box + M3U8 / Protocol Filter Chips
            VStack(spacing: 8) {
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass")
                        .foregroundStyle(.secondary)
                        .font(.caption)
                    TextField(
                        "Search channels & groups…",
                        text: Binding(
                            get: { viewModel.searchQuery },
                            set: { q in
                                viewModel.searchQuery = q
                                viewModel.reloadChannels()
                            }
                        )
                    )
                    .textFieldStyle(.plain)
                    if !viewModel.searchQuery.isEmpty {
                        Button {
                            viewModel.searchQuery = ""
                            viewModel.reloadChannels()
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .liquidGlassCapsule(interactive: false)

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(StreamProtocolFilter.allCases) { filt in
                            LiquidGlassChip(
                                title: filt.rawValue,
                                systemImage: filt.systemImage,
                                isSelected: viewModel.streamFilter == filt,
                                accent: viewModel.universal.accentPalette.color
                            ) {
                                viewModel.streamFilter = filt
                                viewModel.reloadChannels()
                            }
                        }
                    }
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)

            Divider().opacity(0.25)

            List(viewModel.channels) { channel in
                channelRow(channel)
            }
            .listStyle(.plain)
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
                                ? "Add an M3U / M3U8 playlist or Xtream Codes account to start watching."
                                : "Try another group, switch M3U8 filter to All, or clear your search."
                        )
                    } actions: {
                        if viewModel.playlists.isEmpty {
                            Button("Add IPTV / M3U8 Source…") {
                                viewModel.isShowingImportSheet = true
                            }
                        } else if viewModel.streamFilter != .all || !viewModel.searchQuery.isEmpty {
                            Button("Reset Filters") {
                                viewModel.streamFilter = .all
                                viewModel.searchQuery = ""
                                viewModel.reloadChannels()
                            }
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func channelRow(_ channel: ChannelRecord) -> some View {
        let isCurrent = !viewModel.primaryPlayer.isVodPlayback && viewModel.player.currentChannel?.id == channel.id
        let nowItem = viewModel.nowPlayingByChannel[channel.id]
        let snapshotCG = viewModel.snapshots.thumbnails[channel.id]
        let isM3u8 = channel.activeUrl.lowercased().contains(".m3u8") || channel.activeUrl.lowercased().contains("output=hls")

        let button = Button {
            viewModel.selectChannel(channel)
        } label: {
            HStack(spacing: 10) {
                if let snapshotCG {
                    Image(decorative: snapshotCG, scale: 1.0)
                        .resizable()
                        .aspectRatio(16.0 / 9.0, contentMode: .fill)
                        .frame(width: 56, height: 32)
                        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 6, style: .continuous)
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

                        if isM3u8 {
                            Text("HLS")
                                .font(.system(size: 8.5, weight: .bold, design: .monospaced))
                                .padding(.horizontal, 4)
                                .padding(.vertical, 1)
                                .background(Color.teal.opacity(0.22), in: Capsule())
                                .foregroundStyle(.teal)
                        }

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
        .contextMenu {
            Button {
                viewModel.selectChannel(channel)
            } label: {
                Label("Play Channel", systemImage: "play.fill")
            }

            Button {
                viewModel.copyTextToClipboard(channel.activeUrl)
            } label: {
                Label("Copy Stream Link", systemImage: "link")
            }

            Button {
                viewModel.toggleFavorite(channel)
            } label: {
                Label(
                    channel.isFavorite ? "Remove from Favorites" : "Add to Favorites",
                    systemImage: channel.isFavorite ? "star.slash" : "star"
                )
            }

            if !viewModel.isMultiViewEnabled {
                Button {
                    viewModel.toggleMultiView()
                    viewModel.selectChannel(channel)
                } label: {
                    Label("Open in Multi-View Grid", systemImage: "square.grid.2x2")
                }
            }

            if let pl = viewModel.playlists.first(where: { $0.id == channel.playlistId }) {
                Divider()
                Button {
                    beginEditingFeed(pl)
                } label: {
                    Label("Edit Live Feed (\(pl.name))…", systemImage: "pencil")
                }
            }
        }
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

    // MARK: - Column 3: Live TV Hybrid Video Stage & Liquid Glass OSD

    private func revealLiveHud(scheduleHide: Bool = true) {
        hudAutoHideTask?.cancel()
        if !isPlayerHudVisible {
            withAnimation(.easeOut(duration: 0.18)) {
                isPlayerHudVisible = true
            }
        }
        guard scheduleHide, viewModel.player.isPlaying, viewModel.player.diagnostics.activeEngine != .idle else {
            return
        }
        hudAutoHideTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            guard !Task.isCancelled else { return }
            if viewModel.player.isPlaying && viewModel.player.diagnostics.activeEngine != .idle {
                withAnimation(.easeInOut(duration: 0.35)) {
                    isPlayerHudVisible = false
                }
            }
        }
    }

    private var playerStageColumn: some View {
        let hudVisible = isPlayerHudVisible || !viewModel.player.isPlaying || viewModel.player.diagnostics.activeEngine == .idle

        let baseStage = ZStack {
            Color.black.ignoresSafeArea()

            if viewModel.isMultiViewEnabled {
                MultiViewGridStage(viewModel: viewModel)
                    .ignoresSafeArea()
            } else {
                singleVideoStage
            }
        }
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
        .clipped()
        .contentShape(Rectangle())
        .onTapGesture {
            if isPlayerHudVisible && viewModel.player.isPlaying && viewModel.player.diagnostics.activeEngine != .idle {
                hudAutoHideTask?.cancel()
                withAnimation(.easeInOut(duration: 0.25)) {
                    isPlayerHudVisible = false
                }
            } else {
                revealLiveHud(scheduleHide: true)
            }
        }
        .overlay {
            ZStack {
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
                    .frame(maxWidth: 420)
                    .liquidGlassCard(cornerRadius: 18)
                }

                // Top Overlay: Explicit Exit Full Screen Pill (left, auto-fades) + Compact Wrapping Statistics HUD (right)
                VStack {
                    HStack(alignment: .top) {
                        if viewModel.isVideoFullscreen {
                            Button {
                                viewModel.exitVideoFullscreen()
                            } label: {
                                Label("Exit Full Screen", systemImage: "arrow.down.right.and.arrow.up.left")
                                    .font(.callout.weight(.semibold))
                                    .padding(.horizontal, 14)
                                    .padding(.vertical, 8)
                            }
                            .buttonStyle(.plain)
                            .foregroundStyle(.white)
                            .liquidGlassCapsule(tint: viewModel.universal.accentPalette.color)
                            .opacity(hudVisible ? 1 : 0)
                            .allowsHitTesting(hudVisible)
                        }
                        Spacer(minLength: 8)
                        if viewModel.player.showDiagnosticsHUD && viewModel.player.diagnostics.activeEngine != .idle {
                            DiagnosticsHUDView(diagnostics: viewModel.player.diagnostics)
                        }
                    }
                    Spacer()
                }
                .padding(16)

                if viewModel.player.subtitlesEnabled && !viewModel.player.activeSubtitleText.isEmpty && !viewModel.isMultiViewEnabled {
                    VStack {
                        if viewModel.player.subtitlePosition != "top" {
                            Spacer()
                        }
                        SubtitleOverlayView(
                            text: viewModel.player.activeSubtitleText,
                            scale: viewModel.player.subtitleScale,
                            bgOpacity: viewModel.player.subtitleBgOpacity,
                            colorHex: viewModel.player.subtitleColor,
                            style: viewModel.player.subtitleStyle,
                            fontFamily: viewModel.player.subtitleFontFamily,
                            bold: viewModel.player.subtitleBold
                        )
                        .padding(.top, viewModel.player.subtitlePosition == "top" ? 28 : 0)
                        .padding(.bottom, viewModel.player.subtitlePosition == "bottom" ? (hudVisible ? 76 : 24) : 0)
                        if viewModel.player.subtitlePosition != "bottom" {
                            Spacer()
                        }
                    }
                    .allowsHitTesting(false)
                }

                if let current = viewModel.player.currentChannel, !viewModel.primaryPlayer.isVodPlayback {
                    VStack {
                        Spacer()
                        controlBar(for: current)
                    }
                    .padding(12)
                    .opacity(hudVisible ? 1 : 0)
                    .allowsHitTesting(hudVisible)
                }
            }
            .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
        }
        .onAppear {
            revealLiveHud(scheduleHide: true)
        }
        .onDisappear {
            hudAutoHideTask?.cancel()
        }
        .onChange(of: viewModel.player.isPlaying) { _, playing in
            revealLiveHud(scheduleHide: playing)
        }
        .onChange(of: viewModel.player.currentChannel?.id) { _, _ in
            revealLiveHud(scheduleHide: true)
        }

        #if !os(tvOS)
        return baseStage.onContinuousHover { phase in
            switch phase {
            case .active:
                revealLiveHud(scheduleHide: true)
            case .ended:
                if viewModel.player.isPlaying && viewModel.player.diagnostics.activeEngine != .idle {
                    revealLiveHud(scheduleHide: true)
                }
            }
        }
        #else
        return baseStage.onMoveCommand { _ in
            revealLiveHud(scheduleHide: true)
        }
        #endif
    }

    @ViewBuilder
    private var singleVideoStage: some View {
        if viewModel.primaryPlayer.isVodPlayback {
            VStack(spacing: 14) {
                Image(systemName: "play.rectangle.fill")
                    .font(.system(size: 46))
                    .foregroundStyle(viewModel.universal.accentPalette.color)
                Text("Video is playing in the dedicated Video tab")
                    .font(.headline)
                    .foregroundStyle(.white.opacity(0.88))
                HStack(spacing: 12) {
                    Button("Switch to Video Tab") {
                        viewModel.universal.activeTab = .video
                    }
                    .buttonStyle(.borderedProminent)
                    if let firstCh = viewModel.channels.first {
                        Button("Play Live TV Here") {
                            viewModel.selectChannel(firstCh)
                        }
                        .buttonStyle(.bordered)
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            switch viewModel.primaryPlayer.diagnostics.activeEngine {
            case .rustSampleBuffer:
                if viewModel.primaryPlayer.diagnostics.usingMetalDeinterlacer {
                    MetalVideoLayerView(metalLayer: viewModel.primaryPlayer.rustEngine.metalDeinterlacer.metalLayer)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .ignoresSafeArea()
                } else {
                    RustSampleBufferLayerView(displayLayer: viewModel.primaryPlayer.rustEngine.displayLayer)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .ignoresSafeArea()
                }
            case .avPlayer:
                AVPlayerContainerView(player: viewModel.primaryPlayer.avEngine.player)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .ignoresSafeArea()
            case .idle:
                VStack(spacing: 12) {
                    Image(systemName: "play.tv")
                        .font(.system(size: 48))
                        .foregroundStyle(.white.opacity(0.35))
                    Text("Select a Live TV channel to start broadcast playback")
                        .font(.headline)
                        .foregroundStyle(.white.opacity(0.62))
                    Text("M3U8 HLS · MPEG-TS · HTTP-FLV · IPv4/IPv6 UDP/RTP → Liquid Glass CoreMedia EDR / Metal 1080i")
                        .font(.caption)
                        .foregroundStyle(.white.opacity(0.38))
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 16)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private var liveHlsResolutionCompactMenu: some View {
        let p = viewModel.player
        let label = p.hlsMaxHeight <= 0 ? "Auto" : "\(p.hlsMaxHeight)p"
        return Menu {
            Button {
                p.setHlsMaxHeight(0, persistIn: viewModel.catalog)
            } label: {
                HStack {
                    Text("Auto (Default)")
                    if p.hlsMaxHeight <= 0 { Image(systemName: "checkmark") }
                }
            }
            Divider()
            if !p.availableHlsVariants.isEmpty {
                ForEach(p.availableHlsVariants) { opt in
                    Button {
                        p.setHlsMaxHeight(opt.height, persistIn: viewModel.catalog)
                    } label: {
                        HStack {
                            Text(opt.displayTitle)
                            if p.hlsMaxHeight == opt.height { Image(systemName: "checkmark") }
                        }
                    }
                }
            } else {
                ForEach([2160, 1440, 1080, 720, 480, 360], id: \.self) { h in
                    Button {
                        p.setHlsMaxHeight(h, persistIn: viewModel.catalog)
                    } label: {
                        HStack {
                            Text("\(h)p")
                            if p.hlsMaxHeight == h { Image(systemName: "checkmark") }
                        }
                    }
                }
            }
        } label: {
            Label(label, systemImage: "sparkles.tv")
                .font(.caption.weight(.semibold))
        }
        .ferriteCompactMenu()
        .fixedSize()
        .help("M3U8 Resolution (Default: Auto)")
    }

    private func controlBar(for channel: ChannelRecord) -> some View {
        let nowItem = viewModel.nowPlayingByChannel[channel.id]
        return ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 10) {
                Button {
                    viewModel.player.togglePlayPause()
                    revealLiveHud(scheduleHide: true)
                } label: {
                    Image(systemName: viewModel.player.isPlaying ? "pause.fill" : "play.fill")
                        .font(.title3)
                }
                .buttonStyle(.plain)
                .help(viewModel.player.isPlaying ? "Pause" : "Play")

                Button {
                    viewModel.zapRelative(delta: -1)
                    revealLiveHud(scheduleHide: true)
                } label: {
                    Image(systemName: "chevron.up")
                }
                .buttonStyle(.plain)
                .help("Previous Channel")

                Button {
                    viewModel.zapRelative(delta: 1)
                    revealLiveHud(scheduleHide: true)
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
                .frame(maxWidth: 200, alignment: .leading)

                if viewModel.player.activeCatchup != nil {
                    Button("Back to Live") {
                        viewModel.player.returnToLive()
                        revealLiveHud(scheduleHide: true)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(.red)
                    .ferriteSmallControl()
                }

                liveHlsResolutionCompactMenu

                if viewModel.player.availableRoutes.count > 1 {
                    let activeRouteTitle = viewModel.player.availableRoutes.indices.contains(viewModel.player.activeRouteIndex)
                        ? viewModel.player.availableRoutes[viewModel.player.activeRouteIndex].displayTitle
                        : (viewModel.player.availableRoutes.first?.displayTitle ?? "Route")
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
                        Label(activeRouteTitle, systemImage: "arrow.triangle.branch")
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
                    Button("Customize Subtitles in Settings…") {
                        viewModel.exitVideoFullscreen()
                        viewModel.universal.activeTab = .settings
                    }
                } label: {
                    Label("CC", systemImage: viewModel.player.subtitlesEnabled ? "captions.bubble.fill" : "captions.bubble")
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
                .frame(width: 66)
                #endif

                AirPlayRoutePickerButton()
                    .frame(width: 22, height: 22)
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
                    viewModel.player.showDiagnosticsHUD.toggle()
                } label: {
                    Image(systemName: "waveform.path.ecg.rectangle")
                        .foregroundStyle(viewModel.player.showDiagnosticsHUD ? Color.accentColor : .primary)
                }
                .buttonStyle(.plain)
                .help("Toggle Statistics Pane")

                // Explicit Full Screen / Exit Full Screen Button
                Button {
                    if viewModel.isVideoFullscreen {
                        viewModel.exitVideoFullscreen()
                    } else {
                        viewModel.enterVideoFullscreen()
                    }
                } label: {
                    Label(
                        viewModel.isVideoFullscreen ? "Exit Full Screen" : "Full Screen",
                        systemImage: viewModel.isVideoFullscreen
                            ? "arrow.down.right.and.arrow.up.left"
                            : "arrow.up.left.and.arrow.down.right"
                    )
                    .font(.caption.weight(.semibold))
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(Color.primary.opacity(0.10), in: Capsule())
                }
                .buttonStyle(.plain)
                .help(viewModel.isVideoFullscreen ? "Exit Full Screen (Esc)" : "Enter Full Screen")
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
        .frame(maxWidth: .infinity)
        .liquidGlassCard(cornerRadius: 18, variant: .clear)
    }
}
