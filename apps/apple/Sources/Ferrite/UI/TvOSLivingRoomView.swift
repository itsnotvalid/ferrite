// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI

#if os(tvOS)
/// 10-foot Apple TV (`tvOS 17+`) Liquid Glass living-room experience designed for Siri Remote focus:
/// - Full-bleed hardware `AVSampleBufferDisplayLayer` / Metal 1080i / `AVPlayer` stage or 4-stream Multi-View wall
/// - Separate `Video` VOD sheet/tab + M3U8 filter chips + M3U8 resolution selector (`Auto` default)
/// - Translucent Liquid Glass Live Guide drawer (`Menu`/`Back` toggles guide overlay)
public struct TvOSLivingRoomView: View {
    @Bindable public var viewModel: AppViewModel
    @Environment(\.scenePhase) private var scenePhase
    @State private var isGuideOverlayVisible: Bool = true

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()

            if viewModel.isMultiViewEnabled {
                MultiViewGridStage(viewModel: viewModel)
                    .ignoresSafeArea()
            } else {
                tvVideoStage
            }

            if viewModel.player.subtitlesEnabled && !viewModel.player.activeSubtitleText.isEmpty && !viewModel.isMultiViewEnabled {
                VStack {
                    if viewModel.player.subtitlePosition != "top" {
                        Spacer()
                    }
                    SubtitleOverlayView(
                        text: viewModel.player.activeSubtitleText,
                        scale: viewModel.player.subtitleScale * 1.25,
                        bgOpacity: viewModel.player.subtitleBgOpacity,
                        colorHex: viewModel.player.subtitleColor,
                        style: viewModel.player.subtitleStyle,
                        fontFamily: viewModel.player.subtitleFontFamily,
                        bold: viewModel.player.subtitleBold
                    )
                    .padding(.top, viewModel.player.subtitlePosition == "top" ? 80 : 0)
                    .padding(.bottom, viewModel.player.subtitlePosition == "bottom" ? 120 : 0)
                    if viewModel.player.subtitlePosition != "bottom" {
                        Spacer()
                    }
                }
            }

            // Top-right Compact Liquid Glass Statistics HUD
            if viewModel.player.showDiagnosticsHUD && viewModel.player.diagnostics.activeEngine != .idle {
                VStack {
                    HStack {
                        Spacer()
                        DiagnosticsHUDView(diagnostics: viewModel.player.diagnostics)
                    }
                    Spacer()
                }
                .padding(44)
            }

            if isGuideOverlayVisible || viewModel.player.currentChannel == nil {
                guideDrawerOverlay
            } else if let current = viewModel.player.currentChannel {
                VStack {
                    Spacer()
                    HStack {
                        Text(current.name)
                            .font(.headline)
                        if let now = viewModel.nowPlayingByChannel[current.id] {
                            Text("· \(now.title)")
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button("Open Guide") {
                            isGuideOverlayVisible = true
                        }
                    }
                    .padding(.horizontal, 28)
                    .padding(.vertical, 16)
                    .liquidGlassCapsule()
                    .padding(40)
                }
            }

            if isGuideOverlayVisible || viewModel.player.currentChannel == nil {
                VStack {
                    HStack(spacing: 14) {
                        ForEach(WorkspaceTab.allCases) { tab in
                            if tab != .liveTV {
                                Button {
                                    viewModel.universal.activeTab = tab
                                } label: {
                                    Label(tab.rawValue, systemImage: tab.systemImage)
                                        .font(.caption.weight(.semibold))
                                }
                                .buttonStyle(.bordered)
                            }
                        }
                        Spacer()
                    }
                    .padding(.horizontal, 44)
                    .padding(.top, 24)
                    Spacer()
                }
            }

            if let toast = viewModel.transientToastMessage, !toast.isEmpty {
                VStack {
                    HStack(spacing: 10) {
                        Image(systemName: "exclamationmark.shield.fill")
                            .foregroundStyle(.orange)
                        Text(toast)
                            .font(.callout.weight(.medium))
                            .lineLimit(2)
                    }
                    .padding(.horizontal, 22)
                    .padding(.vertical, 12)
                    .liquidGlassCapsule(tint: .orange, interactive: false)
                    .padding(.top, 36)
                    Spacer()
                }
                .allowsHitTesting(false)
                .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .animation(.spring(response: 0.28, dampingFraction: 0.86), value: viewModel.transientToastMessage)
        .preferredColorScheme(viewModel.universal.themeMode.colorScheme)
        .tint(viewModel.universal.accentPalette.color)
        .onChange(of: scenePhase) { _, newPhase in
            viewModel.handleSceneActivityChange(isActive: newPhase == .active)
        }
        .onPlayPauseCommand {
            viewModel.player.togglePlayPause()
        }
        .onExitCommand {
            if viewModel.universal.activeTab != .liveTV {
                viewModel.universal.activeTab = .liveTV
            } else if viewModel.player.currentChannel != nil {
                isGuideOverlayVisible.toggle()
            }
        }
        .sheet(isPresented: Binding(
            get: { viewModel.universal.activeTab != .liveTV },
            set: { if !$0 { viewModel.universal.activeTab = .liveTV } }
        )) {
            switch viewModel.universal.activeTab {
            case .library: MediaLibraryView(viewModel: viewModel)
            case .video: VideoPlayerTabView(viewModel: viewModel)
            case .tvGuide: TVGuideGridView(viewModel: viewModel)
            case .shares: FilesAndSharesView(viewModel: viewModel)
            case .plugins: PluginsManagerView(viewModel: viewModel)
            case .settings: SettingsTabView(viewModel: viewModel)
            case .liveTV: EmptyView()
            }
        }
        .sheet(isPresented: $viewModel.isShowingImportSheet) {
            ImportPlaylistSheet(viewModel: viewModel)
        }
        .sheet(isPresented: $viewModel.isShowingEPGInspector) {
            EPGInspectorView(viewModel: viewModel)
        }
        .sheet(isPresented: $viewModel.isShowingCastSheet) {
            CastControlSheet(viewModel: viewModel)
        }
        .sheet(isPresented: $viewModel.isShowingNetworkSheet) {
            NetworkProxySheet(viewModel: viewModel)
        }
    }

    @ViewBuilder
    private var tvVideoStage: some View {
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
            Color.black.ignoresSafeArea()
        }
    }

    private var guideDrawerOverlay: some View {
        HStack(spacing: 24) {
            VStack(alignment: .leading, spacing: 12) {
                Text("Ferrite TV")
                    .font(.title2.bold())

                Button {
                    viewModel.isShowingImportSheet = true
                } label: {
                    Label("Add / LAN Drop", systemImage: "qrcode.viewfinder")
                }

                Button {
                    viewModel.toggleMultiView()
                } label: {
                    Label(
                        viewModel.isMultiViewEnabled ? "Single View" : "4-Stream Grid",
                        systemImage: "square.grid.2x2"
                    )
                }

                Button {
                    viewModel.isShowingEPGInspector = true
                } label: {
                    Label("EPG & Catch-up", systemImage: "calendar.day.timeline.leading")
                }

                Button {
                    let tiers = [0, 2160, 1080, 720, 480]
                    let idx = tiers.firstIndex(of: viewModel.player.hlsMaxHeight) ?? 0
                    let next = tiers[(idx + 1) % tiers.count]
                    viewModel.player.setHlsMaxHeight(next, persistIn: viewModel.catalog)
                } label: {
                    let label = viewModel.player.hlsMaxHeight <= 0 ? "Auto" : "\(viewModel.player.hlsMaxHeight)p"
                    Label("M3U8 Res: \(label)", systemImage: "sparkles.tv")
                }

                Button {
                    viewModel.player.setSubtitlesEnabled(!viewModel.player.subtitlesEnabled, persistIn: viewModel.catalog)
                } label: {
                    Label(
                        viewModel.player.subtitlesEnabled ? "Subtitles: ON" : "Subtitles: OFF",
                        systemImage: viewModel.player.subtitlesEnabled ? "captions.bubble.fill" : "captions.bubble"
                    )
                }

                if viewModel.player.availableAudioTracks.count > 1 {
                    Button {
                        let count = viewModel.player.availableAudioTracks.count
                        let nextIdx = (viewModel.player.selectedAudioTrackIndex + 1) % count
                        viewModel.player.selectAudioTrack(nextIdx)
                    } label: {
                        let curTitle = viewModel.player.availableAudioTracks
                            .first(where: { $0.index == viewModel.player.selectedAudioTrackIndex })?
                            .displayTitle ?? "Audio"
                        Label("Audio: \(curTitle)", systemImage: "waveform")
                    }
                }

                Button {
                    viewModel.isShowingCastSheet = true
                } label: {
                    Label("Cast / AirPlay", systemImage: "airplayvideo")
                }

                Button {
                    viewModel.player.showDiagnosticsHUD.toggle()
                } label: {
                    Label("Stats HUD", systemImage: "waveform.path.ecg.rectangle")
                }

                Button {
                    viewModel.universal.activeTab = .settings
                } label: {
                    Label("Preferences", systemImage: "gearshape")
                }

                if viewModel.player.currentChannel != nil {
                    Button {
                        isGuideOverlayVisible = false
                    } label: {
                        Label("Full Screen TV", systemImage: "arrow.up.left.and.arrow.down.right")
                    }
                }

                Divider()

                ScrollView {
                    VStack(alignment: .leading, spacing: 8) {
                        groupButton(title: "All Channels", filter: .allChannels)
                        groupButton(title: "Favorites", filter: .favorites)
                        ForEach(viewModel.groups) { grp in
                            groupButton(title: "\(grp.name) (\(grp.channelCount))", filter: .group(grp.name))
                        }
                    }
                }
            }
            .frame(width: 340)
            .padding(28)
            .liquidGlassCard(cornerRadius: 28)

            VStack(alignment: .leading, spacing: 14) {
                TextField(
                    "Search channels (FTS5)…",
                    text: Binding(
                        get: { viewModel.searchQuery },
                        set: {
                            viewModel.searchQuery = $0
                            viewModel.reloadChannels()
                        }
                    )
                )

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 10) {
                        ForEach(StreamProtocolFilter.allCases) { f in
                            Button {
                                viewModel.streamFilter = f
                                viewModel.reloadChannels()
                            } label: {
                                Text(viewModel.streamFilter == f ? "✓ \(f.rawValue)" : f.rawValue)
                                    .font(.caption.weight(.semibold))
                            }
                            .buttonStyle(.bordered)
                        }
                    }
                }

                if viewModel.channels.isEmpty {
                    ContentUnavailableView(
                        viewModel.playlists.isEmpty ? "Welcome to Ferrite for Apple TV" : "No Channels Found",
                        systemImage: "appletv.fill",
                        description: Text("Choose 'Add / LAN Drop' to beam an M3U8 playlist or Xtream account from your phone.")
                    )
                } else {
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 12) {
                            ForEach(viewModel.channels) { channel in
                                Button {
                                    viewModel.selectChannel(channel)
                                    if !viewModel.isMultiViewEnabled {
                                        isGuideOverlayVisible = false
                                    }
                                } label: {
                                    HStack(spacing: 16) {
                                        Image(systemName: viewModel.player.currentChannel?.id == channel.id ? "play.circle.fill" : "tv")
                                            .font(.title3)
                                        VStack(alignment: .leading, spacing: 4) {
                                            HStack {
                                                Text(channel.name)
                                                    .font(.headline)
                                                    .lineLimit(1)
                                                if channel.hasCatchup {
                                                    Image(systemName: "clock.arrow.circlepath")
                                                        .foregroundStyle(.orange)
                                                }
                                            }
                                            if let now = viewModel.nowPlayingByChannel[channel.id] {
                                                Text(now.title)
                                                    .font(.caption)
                                                    .foregroundStyle(.secondary)
                                                    .lineLimit(1)
                                            } else {
                                                Text(channel.groupName)
                                                    .font(.caption)
                                                    .foregroundStyle(.secondary)
                                            }
                                        }
                                        Spacer()
                                    }
                                    .padding(.horizontal, 18)
                                    .padding(.vertical, 12)
                                }
                            }
                        }
                    }
                }
            }
            .frame(width: 600)
            .padding(28)
            .liquidGlassCard(cornerRadius: 28)

            Spacer()
        }
        .padding(44)
    }

    private func groupButton(title: String, filter: SidebarFilter) -> some View {
        Button {
            viewModel.sidebarFilter = filter
            viewModel.reloadChannels()
        } label: {
            HStack {
                Text(title).lineLimit(1)
                Spacer()
                if viewModel.sidebarFilter == filter {
                    Image(systemName: "checkmark")
                }
            }
        }
    }
}
#endif
