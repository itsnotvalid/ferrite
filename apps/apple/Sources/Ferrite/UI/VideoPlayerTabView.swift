// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import CoreMedia
import SwiftUI
#if os(macOS)
import AppKit
#endif
#if os(iOS) || os(macOS)
import UniformTypeIdentifiers
#endif

/// Dedicated **Video** tab for VOD, Library items, Network Shares, Local Files, Trailers, and `.m3u8` VOD streams.
/// Decouples video playback completely from Live TV and provides full timeline scrubbing, skip -10s/+10s,
/// playback speed (0.5x–2.0x), M3U8 variant resolution selector (default Auto), subtitles, audio tracks,
/// compact Liquid Glass Diagnostics HUD, and explicit Full Screen / Exit Full Screen buttons.
public struct VideoPlayerTabView: View {
    @Bindable public var viewModel: AppViewModel
    @State private var isScrubbing: Bool = false
    @State private var scrubSeconds: Double = 0
    @State private var isShowingURLSheet: Bool = false
    @State private var directURLInput: String = ""
    @State private var directTitleInput: String = ""
    @State private var isShowingQueueSidebar: Bool = true
    @State private var isPlayerHudVisible: Bool = true
    @State private var hudAutoHideTask: Task<Void, Never>?
    #if os(iOS)
    @State private var isShowingFileImporter: Bool = false
    #endif

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    private var player: HybridPlayerCoordinator {
        viewModel.primaryPlayer
    }

    private func revealVideoHud(scheduleHide: Bool = true) {
        hudAutoHideTask?.cancel()
        if !isPlayerHudVisible {
            withAnimation(.easeOut(duration: 0.18)) {
                isPlayerHudVisible = true
            }
        }
        guard scheduleHide, player.isPlaying, !isScrubbing, player.diagnostics.activeEngine != .idle else {
            return
        }
        hudAutoHideTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            guard !Task.isCancelled else { return }
            if player.isPlaying && !isScrubbing && player.diagnostics.activeEngine != .idle {
                withAnimation(.easeInOut(duration: 0.35)) {
                    isPlayerHudVisible = false
                }
            }
        }
    }

    public var body: some View {
        let hudVisible = isPlayerHudVisible || !player.isPlaying || isScrubbing || player.diagnostics.activeEngine == .idle

        let baseVideoStage = ZStack {
            Color.black.ignoresSafeArea()
            videoSurface
        }
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
        .clipped()
        .contentShape(Rectangle())
        .onTapGesture {
            if isPlayerHudVisible && player.isPlaying && !isScrubbing && player.diagnostics.activeEngine != .idle {
                hudAutoHideTask?.cancel()
                withAnimation(.easeInOut(duration: 0.25)) {
                    isPlayerHudVisible = false
                }
            } else {
                revealVideoHud(scheduleHide: true)
            }
        }
        .overlay {
            ZStack {
                if player.isLoading {
                    ProgressView()
                        .tint(.white)
                        .scaleEffect(1.15)
                }

                if let err = player.errorMessage {
                    VStack(spacing: 12) {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .font(.largeTitle)
                            .foregroundStyle(.orange)
                        Text(err)
                            .font(.callout)
                            .multilineTextAlignment(.center)
                            .foregroundStyle(.white)
                        HStack(spacing: 10) {
                            if let item = viewModel.universal.activeMediaItem {
                                Button("Retry") {
                                    viewModel.playLibraryItem(item, resume: true)
                                }
                                .buttonStyle(.borderedProminent)
                            }
                            Button("Dismiss") {
                                player.errorMessage = nil
                            }
                            .buttonStyle(.bordered)
                        }
                    }
                    .padding(22)
                    .frame(maxWidth: 420)
                    .liquidGlassCard(cornerRadius: 18)
                }

                // Top Bar: Sidebar toggle, Active Video Title, Explicit Exit Full Screen (auto-fades) + Compact HUD
                VStack {
                    HStack(alignment: .top, spacing: 12) {
                        HStack(spacing: 8) {
                            #if !os(tvOS)
                            if !viewModel.isVideoFullscreen {
                                Button {
                                    withAnimation(.spring(response: 0.26, dampingFraction: 0.85)) {
                                        isShowingQueueSidebar.toggle()
                                    }
                                    revealVideoHud(scheduleHide: true)
                                } label: {
                                    Image(systemName: "sidebar.left")
                                        .font(.callout.weight(.semibold))
                                        .padding(8)
                                }
                                .buttonStyle(.plain)
                                .liquidGlassCapsule()
                                .help(isShowingQueueSidebar ? "Hide Media Drawer" : "Show Media Drawer")
                            }
                            #endif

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
                            }

                            if let title = activeVideoTitle {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(title)
                                        .font(.subheadline.weight(.semibold))
                                        .foregroundStyle(.white)
                                        .lineLimit(1)
                                    if let subtitle = activeVideoSubtitle {
                                        Text(subtitle)
                                            .font(.caption2)
                                            .foregroundStyle(.white.opacity(0.72))
                                            .lineLimit(1)
                                    }
                                }
                                .padding(.horizontal, 14)
                                .padding(.vertical, 7)
                                .frame(maxWidth: 320, alignment: .leading)
                                .liquidGlassCapsule(interactive: false)
                            }
                        }
                        .opacity(hudVisible ? 1 : 0)
                        .allowsHitTesting(hudVisible)

                        Spacer(minLength: 8)

                        if player.showDiagnosticsHUD && player.diagnostics.activeEngine != .idle {
                            DiagnosticsHUDView(diagnostics: player.diagnostics)
                        }
                    }
                    Spacer()
                }
                .padding(16)

                // Subtitles Overlay
                if player.subtitlesEnabled && !player.activeSubtitleText.isEmpty {
                    VStack {
                        if player.subtitlePosition != "top" { Spacer() }
                        SubtitleOverlayView(
                            text: player.activeSubtitleText,
                            scale: player.subtitleScale,
                            bgOpacity: player.subtitleBgOpacity,
                            colorHex: player.subtitleColor,
                            style: player.subtitleStyle,
                            fontFamily: player.subtitleFontFamily,
                            bold: player.subtitleBold
                        )
                        .padding(.top, player.subtitlePosition == "top" ? (hudVisible ? 64 : 24) : 0)
                        .padding(.bottom, player.subtitlePosition == "bottom" ? (hudVisible ? 112 : 24) : 0)
                        if player.subtitlePosition != "bottom" { Spacer() }
                    }
                    .allowsHitTesting(false)
                }

                // Skip Intro / Skip Credits Pill
                if let seg = viewModel.universal.activeSkipSegments,
                   let endMs = seg.introEndMs,
                   viewModel.universal.skipIntroMode != .off
                {
                    VStack {
                        Spacer()
                        HStack {
                            Spacer()
                            Button {
                                player.seek(toSeconds: Double(endMs) / 1000.0)
                                viewModel.universal.activeSkipSegments = nil
                            } label: {
                                Label("Skip Intro", systemImage: "forward.end.fill")
                                    .font(.subheadline.bold())
                                    .padding(.horizontal, 16)
                                    .padding(.vertical, 9)
                            }
                            .buttonStyle(.plain)
                            .foregroundStyle(.white)
                            .liquidGlassCapsule(tint: viewModel.universal.accentPalette.color)
                            .padding(.trailing, 20)
                            .padding(.bottom, hudVisible ? 118 : 28)
                        }
                    }
                }

                // Bottom Liquid Glass VOD Transport & Scrubber Deck
                if player.diagnostics.activeEngine != .idle || player.currentChannel != nil {
                    VStack {
                        Spacer()
                        vodControlDeck
                    }
                    .padding(12)
                    .opacity(hudVisible ? 1 : 0)
                    .allowsHitTesting(hudVisible)
                }
            }
            .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
        }
        .onAppear {
            revealVideoHud(scheduleHide: true)
        }
        .onDisappear {
            hudAutoHideTask?.cancel()
        }
        .onChange(of: player.isPlaying) { _, playing in
            revealVideoHud(scheduleHide: playing)
        }
        .onChange(of: isScrubbing) { _, scrubbing in
            revealVideoHud(scheduleHide: !scrubbing)
        }

        return HStack(spacing: 0) {
            #if !os(tvOS)
            if isShowingQueueSidebar && !viewModel.isVideoFullscreen {
                videoLibrarySidebar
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
            #endif

            #if !os(tvOS)
            baseVideoStage.onContinuousHover { phase in
                switch phase {
                case .active:
                    revealVideoHud(scheduleHide: true)
                case .ended:
                    if player.isPlaying && !isScrubbing && player.diagnostics.activeEngine != .idle {
                        revealVideoHud(scheduleHide: true)
                    }
                }
            }
            #else
            baseVideoStage.onMoveCommand { _ in
                revealVideoHud(scheduleHide: true)
            }
            #endif
        }
        .sheet(isPresented: $isShowingURLSheet) {
            openStreamURLSheet
        }
        #if os(iOS)
        .fileImporter(
            isPresented: $isShowingFileImporter,
            allowedContentTypes: Self.supportedVideoAndM3U8Types,
            allowsMultipleSelection: false
        ) { result in
            if case .success(let urls) = result, let fileURL = urls.first {
                let ok = fileURL.startAccessingSecurityScopedResource()
                defer { if ok { fileURL.stopAccessingSecurityScopedResource() } }
                if let item = try? viewModel.catalog?.importLocalMediaPath(fileURL.path) {
                    viewModel.universal.reloadAll(catalog: viewModel.catalog)
                    viewModel.playLibraryItem(item, resume: true)
                } else {
                    viewModel.playDirectVideoStream(
                        url: fileURL.absoluteString,
                        title: fileURL.deletingPathExtension().lastPathComponent
                    )
                }
            }
        }
        #endif
    }

    private var activeVideoTitle: String? {
        if let item = viewModel.universal.activeMediaItem {
            return item.cleanTitle
        }
        if player.isVodPlayback, let ch = player.currentChannel {
            return ch.name
        }
        return player.currentChannel?.name
    }

    private var activeVideoSubtitle: String? {
        if let item = viewModel.universal.activeMediaItem {
            var parts: [String] = []
            if let y = item.year { parts.append(String(y)) }
            if let r = item.resolutionTag { parts.append(r) }
            if let h = item.hdrTag { parts.append(h) }
            if let a = item.audioTag { parts.append(a) }
            return parts.isEmpty ? nil : parts.joined(separator: " · ")
        }
        return nil
    }

    // MARK: - Resizable Recent / Library Media Drawer

    private var videoLibrarySidebar: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Label("Video Queue", systemImage: "film.stack")
                    .font(.subheadline.weight(.semibold))
                Spacer()
                Button {
                    openLocalVideoFile()
                } label: {
                    Image(systemName: "folder.badge.plus")
                }
                .ferriteBorderlessButton()
                .help("Open Local Video or .m3u8 File")

                Button {
                    isShowingURLSheet = true
                } label: {
                    Image(systemName: "link.badge.plus")
                }
                .ferriteBorderlessButton()
                .help("Open Direct Video or .m3u8 Stream URL")
            }
            .padding(.horizontal, 12)
            .padding(.top, 12)

            if viewModel.universal.mediaItems.isEmpty {
                VStack(spacing: 10) {
                    Spacer()
                    Image(systemName: "play.rectangle.on.rectangle")
                        .font(.title)
                        .foregroundStyle(.secondary)
                    Text("No videos in Library yet")
                        .font(.caption.weight(.medium))
                        .foregroundStyle(.secondary)
                    Button("Open Video / M3U8…") {
                        openLocalVideoFile()
                    }
                    .buttonStyle(.borderedProminent)
                    .ferriteSmallControl()
                    Spacer()
                }
                .frame(maxWidth: .infinity)
                .padding()
            } else {
                List(viewModel.universal.mediaItems) { item in
                    let isActive = viewModel.universal.activeMediaItem?.id == item.id
                    Button {
                        viewModel.playLibraryItem(item, resume: true)
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: isActive ? "play.circle.fill" : "film")
                                .foregroundStyle(isActive ? viewModel.universal.accentPalette.color : .secondary)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(item.cleanTitle)
                                    .font(.callout.weight(isActive ? .semibold : .regular))
                                    .lineLimit(1)
                                HStack(spacing: 4) {
                                    if let res = item.resolutionTag {
                                        Text(res).font(.caption2).foregroundStyle(.secondary)
                                    }
                                    if item.positionMs > 1000 && !item.isWatched {
                                        Text("· \(Self.formatTime(Double(item.positionMs) / 1000.0))")
                                            .font(.caption2)
                                            .foregroundStyle(viewModel.universal.accentPalette.color)
                                    }
                                }
                            }
                            Spacer()
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    #if !os(tvOS)
                    .contextMenu {
                        Button("Play from Beginning") {
                            viewModel.playLibraryItem(item, resume: false)
                        }
                        Button("Delete from Library", role: .destructive) {
                            viewModel.deleteLibraryItem(item)
                        }
                    }
                    #endif
                }
                .listStyle(.plain)
            }
        }
        .ferriteBarBackground()
    }

    // MARK: - Video Surface & Idle State

    @ViewBuilder
    private var videoSurface: some View {
        switch player.diagnostics.activeEngine {
        case .rustSampleBuffer:
            if player.diagnostics.usingMetalDeinterlacer {
                MetalVideoLayerView(metalLayer: player.rustEngine.metalDeinterlacer.metalLayer)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .ignoresSafeArea()
            } else {
                RustSampleBufferLayerView(displayLayer: player.rustEngine.displayLayer)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .ignoresSafeArea()
            }
        case .avPlayer:
            AVPlayerContainerView(player: player.avEngine.player)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .ignoresSafeArea()
        case .idle:
            VStack(spacing: 16) {
                Image(systemName: "play.rectangle.fill")
                    .font(.system(size: 52))
                    .foregroundStyle(.white.opacity(0.45))
                Text("Dedicated Video & M3U8 VOD Player")
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(.white.opacity(0.88))
                Text("Select any movie, episode, or stream from Library or Files & Shares — or open a local video / .m3u8 URL directly.")
                    .font(.callout)
                    .foregroundStyle(.white.opacity(0.55))
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 460)

                HStack(spacing: 12) {
                    Button {
                        openLocalVideoFile()
                    } label: {
                        Label("Open File / .m3u8…", systemImage: "folder")
                            .padding(.horizontal, 14)
                            .padding(.vertical, 8)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.white)
                    .liquidGlassCapsule(tint: viewModel.universal.accentPalette.color)

                    Button {
                        isShowingURLSheet = true
                    } label: {
                        Label("Open Stream URL…", systemImage: "link")
                            .padding(.horizontal, 14)
                            .padding(.vertical, 8)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.white)
                    .liquidGlassCapsule()

                    Button {
                        viewModel.universal.activeTab = .library
                    } label: {
                        Label("Browse Library", systemImage: "film.stack")
                            .padding(.horizontal, 14)
                            .padding(.vertical, 8)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.white)
                    .liquidGlassCapsule()
                }
            }
            .padding(28)
        }
    }

    // MARK: - Full VOD Playback Control Deck

    private var vodControlDeck: some View {
        let duration = max(0, player.playbackDurationSec)
        let currentPos = isScrubbing ? scrubSeconds : player.playbackPositionSec
        let hasSeekableDuration = duration > 0.5

        return VStack(spacing: 10) {
            // Row 1: Timeline Scrubber + Elapsed / Total Duration
            HStack(spacing: 10) {
                Text(Self.formatTime(currentPos))
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.white.opacity(0.9))
                    .frame(minWidth: 48, alignment: .leading)

                #if !os(tvOS)
                if hasSeekableDuration {
                    Slider(
                        value: Binding(
                            get: { min(duration, max(0, isScrubbing ? scrubSeconds : player.playbackPositionSec)) },
                            set: { newVal in
                                scrubSeconds = newVal
                                if !isScrubbing {
                                    isScrubbing = true
                                }
                            }
                        ),
                        in: 0...max(1.0, duration),
                        onEditingChanged: { editing in
                            isScrubbing = editing
                            if !editing {
                                player.seek(toSeconds: scrubSeconds)
                                viewModel.persistActiveVodProgress()
                            }
                        }
                    )
                    .tint(viewModel.universal.accentPalette.color)
                } else {
                    ProgressView(value: player.isPlaying ? 1.0 : 0.0)
                        .tint(viewModel.universal.accentPalette.color)
                }
                #else
                ProgressView(value: hasSeekableDuration ? min(1.0, currentPos / duration) : 1.0)
                    .tint(viewModel.universal.accentPalette.color)
                #endif

                Text(hasSeekableDuration ? Self.formatTime(duration) : "STREAM")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.white.opacity(0.75))
                    .frame(minWidth: 54, alignment: .trailing)
            }

            // Row 2: Transport, Speed, M3U8 Resolution, Audio, Subtitles, Volume, HUD & Full Screen
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 12) {
                    Button {
                        player.skip(bySeconds: -10)
                        revealVideoHud(scheduleHide: true)
                    } label: {
                        Image(systemName: "gobackward.10")
                            .font(.callout.weight(.semibold))
                    }
                    .buttonStyle(.plain)
                    .help("Rewind 10 Seconds")

                    Button {
                        player.togglePlayPause()
                        revealVideoHud(scheduleHide: true)
                    } label: {
                        Image(systemName: player.isPlaying ? "pause.fill" : "play.fill")
                            .font(.title3.weight(.bold))
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.plain)
                    .help(player.isPlaying ? "Pause" : "Play")

                    Button {
                        player.skip(bySeconds: 10)
                        revealVideoHud(scheduleHide: true)
                    } label: {
                        Image(systemName: "goforward.10")
                            .font(.callout.weight(.semibold))
                    }
                    .buttonStyle(.plain)
                    .help("Forward 10 Seconds")

                    Button {
                        viewModel.persistActiveVodProgress()
                        player.stop()
                    } label: {
                        Image(systemName: "stop.fill")
                            .font(.callout)
                    }
                    .buttonStyle(.plain)
                    .help("Stop Playback")

                    Divider().frame(height: 18).opacity(0.35)

                    // Playback Speed Selector (0.5x – 2.0x)
                    Menu {
                        ForEach([Float(0.5), 0.75, 1.0, 1.25, 1.5, 2.0], id: \.self) { rate in
                            Button {
                                player.setPlaybackSpeed(rate)
                            } label: {
                                HStack {
                                    Text(String(format: "%.2g×", rate))
                                    if abs(player.playbackSpeed - rate) < 0.02 {
                                        Image(systemName: "checkmark")
                                    }
                                }
                            }
                        }
                    } label: {
                        Label(String(format: "%.2g×", player.playbackSpeed), systemImage: "speedometer")
                            .font(.caption.weight(.semibold))
                    }
                    .ferriteCompactMenu()
                    .fixedSize()

                    // M3U8 / HLS Resolution Selector (Default: Auto)
                    hlsResolutionMenu

                    // Audio Track Menu
                    if player.availableAudioTracks.count > 1 {
                        Menu {
                            ForEach(player.availableAudioTracks) { track in
                                Button {
                                    player.selectAudioTrack(track.index)
                                } label: {
                                    HStack {
                                        Text(track.displayTitle)
                                        if track.index == player.selectedAudioTrackIndex {
                                            Image(systemName: "checkmark")
                                        }
                                    }
                                }
                            }
                        } label: {
                            Label("Audio", systemImage: "waveform")
                                .font(.caption)
                        }
                        .ferriteCompactMenu()
                        .fixedSize()
                    }

                    // Subtitles Menu
                    Menu {
                        Button {
                            player.selectSubtitleTrack(-1, persistIn: viewModel.catalog)
                        } label: {
                            HStack {
                                Text("Off")
                                if !player.subtitlesEnabled || player.selectedSubtitleTrackIndex < 0 {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                        ForEach(player.availableSubtitleTracks) { sub in
                            Button {
                                player.selectSubtitleTrack(sub.index, persistIn: viewModel.catalog)
                            } label: {
                                HStack {
                                    Text(sub.displayTitle)
                                    if player.subtitlesEnabled && sub.index == player.selectedSubtitleTrackIndex {
                                        Image(systemName: "checkmark")
                                    }
                                }
                            }
                        }
                        Divider()
                        Button("Delay −250 ms (\(player.subtitleDelayMs) ms)") {
                            player.adjustSubtitleDelay(deltaMs: -250, persistIn: viewModel.catalog)
                        }
                        Button("Delay +250 ms") {
                            player.adjustSubtitleDelay(deltaMs: 250, persistIn: viewModel.catalog)
                        }
                        Button("Reset Delay") {
                            player.adjustSubtitleDelay(deltaMs: 0, reset: true, persistIn: viewModel.catalog)
                        }
                    } label: {
                        Label("CC", systemImage: player.subtitlesEnabled ? "captions.bubble.fill" : "captions.bubble")
                            .font(.caption)
                    }
                    .ferriteCompactMenu()
                    .fixedSize()

                    // Mute + Volume Slider
                    Button {
                        player.isMuted.toggle()
                    } label: {
                        Image(systemName: player.isMuted || player.volume <= 0.001 ? "speaker.slash.fill" : "speaker.wave.2.fill")
                    }
                    .buttonStyle(.plain)

                    #if !os(tvOS)
                    Slider(
                        value: Binding(
                            get: { Double(player.isMuted ? 0 : player.volume) },
                            set: {
                                player.isMuted = false
                                player.volume = Float($0)
                            }
                        ),
                        in: 0...1
                    )
                    .frame(width: 72)
                    #endif

                    AirPlayRoutePickerButton()
                        .frame(width: 22, height: 22)

                    Button {
                        player.showDiagnosticsHUD.toggle()
                    } label: {
                        Image(systemName: "waveform.path.ecg.rectangle")
                            .foregroundStyle(player.showDiagnosticsHUD ? viewModel.universal.accentPalette.color : .white)
                    }
                    .buttonStyle(.plain)
                    .help("Toggle Statistics HUD")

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
                        .background(Color.white.opacity(0.14), in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .help(viewModel.isVideoFullscreen ? "Exit Full Screen" : "Enter Full Screen")
                }
                .foregroundStyle(.white)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity)
        .liquidGlassCard(cornerRadius: 20, variant: .clear)
    }

    private var hlsResolutionMenu: some View {
        let currentLabel = player.hlsMaxHeight <= 0 ? "Auto" : "\(player.hlsMaxHeight)p"
        let tiers: [Int] = {
            if !player.availableHlsVariants.isEmpty {
                return player.availableHlsVariants.map(\.height)
            }
            return [2160, 1440, 1080, 720, 480, 360]
        }()

        return Menu {
            Button {
                player.setHlsMaxHeight(0, persistIn: viewModel.catalog)
            } label: {
                HStack {
                    Text("Auto (Default)")
                    if player.hlsMaxHeight <= 0 {
                        Image(systemName: "checkmark")
                    }
                }
            }
            Divider()
            if !player.availableHlsVariants.isEmpty {
                ForEach(player.availableHlsVariants) { opt in
                    Button {
                        player.setHlsMaxHeight(opt.height, persistIn: viewModel.catalog)
                    } label: {
                        HStack {
                            Text(opt.displayTitle)
                            if player.hlsMaxHeight == opt.height {
                                Image(systemName: "checkmark")
                            }
                        }
                    }
                }
            } else {
                ForEach(tiers, id: \.self) { h in
                    Button {
                        player.setHlsMaxHeight(h, persistIn: viewModel.catalog)
                    } label: {
                        HStack {
                            Text(h == 2160 ? "2160p (4K)" : (h == 1440 ? "1440p (QHD)" : (h == 1080 ? "1080p (FHD)" : (h == 720 ? "720p (HD)" : "\(h)p"))))
                            if player.hlsMaxHeight == h {
                                Image(systemName: "checkmark")
                            }
                        }
                    }
                }
            }
        } label: {
            Label(currentLabel, systemImage: "sparkles.tv")
                .font(.caption.weight(.semibold))
        }
        .ferriteCompactMenu()
        .fixedSize()
        .help("M3U8 / HLS Resolution Control (Default: Auto)")
    }

    private var openStreamURLSheet: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Play Video or M3U8 Stream")
                .font(.title3.weight(.semibold))
            TextField("Title (optional)", text: $directTitleInput)
                .ferriteRoundedTextField()
            TextField("https://example.com/master.m3u8 or .mp4 / .mkv", text: $directURLInput)
                .ferriteRoundedTextField()
            HStack {
                Spacer()
                Button("Cancel") {
                    isShowingURLSheet = false
                }
                Button("Play in Video Tab") {
                    let u = directURLInput.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !u.isEmpty else { return }
                    let t = directTitleInput.trimmingCharacters(in: .whitespacesAndNewlines)
                    viewModel.playDirectVideoStream(url: u, title: t.isEmpty ? "Direct Stream" : t)
                    directURLInput = ""
                    directTitleInput = ""
                    isShowingURLSheet = false
                }
                .buttonStyle(.borderedProminent)
                .disabled(directURLInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(20)
        #if os(macOS)
        .frame(width: 460)
        #endif
    }

    #if os(iOS) || os(macOS)
    public static var supportedVideoAndM3U8Types: [UTType] {
        var types: [UTType] = [.movie, .video, .mpeg4Movie, .quickTimeMovie, .avi, .m3uPlaylist, .audio, .data]
        for ext in ["m3u8", "m3u", "mkv", "ts", "m2ts", "webm", "flv", "mp4", "mov"] {
            if let ut = UTType(filenameExtension: ext), !types.contains(ut) {
                types.append(ut)
            }
        }
        return types
    }
    #endif

    private func openLocalVideoFile() {
        #if os(macOS)
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = Self.supportedVideoAndM3U8Types
        if panel.runModal() == .OK, let url = panel.url {
            if let item = try? viewModel.catalog?.importLocalMediaPath(url.path) {
                viewModel.universal.reloadAll(catalog: viewModel.catalog)
                viewModel.playLibraryItem(item, resume: true)
            } else {
                viewModel.playDirectVideoStream(url: url.path, title: url.deletingPathExtension().lastPathComponent)
            }
        }
        #elseif os(iOS)
        isShowingFileImporter = true
        #endif
    }

    public static func formatTime(_ seconds: Double) -> String {
        guard seconds.isFinite && seconds > 0 else { return "0:00" }
        let total = Int(seconds.rounded())
        let h = total / 3600
        let m = (total % 3600) / 60
        let s = total % 60
        if h > 0 {
            return String(format: "%d:%02d:%02d", h, m, s)
        }
        return String(format: "%d:%02d", m, s)
    }
}
