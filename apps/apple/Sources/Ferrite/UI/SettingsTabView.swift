// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI
#if os(macOS)
import AppKit
#elseif os(iOS)
import UniformTypeIdentifiers
#endif

/// Responsive, centered **Apple Liquid Glass Settings** view across macOS, iOS/iPadOS, and tvOS.
/// Clamps maximum container width (`920pt`) and adapts smoothly between 1 and 2 balanced Liquid Glass cards
/// instead of stretching controls edge-to-edge at 100% window width.
public struct SettingsTabView: View {
    @Bindable public var viewModel: AppViewModel
    @State private var parentalPinInput = ""
    @State private var backupStatus: String?
    #if os(iOS)
    @State private var showExportDoc = false
    @State private var showImportDoc = false
    @State private var exportDocument = FerriteBackupFileDocument(data: Data())
    #endif

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    if let toast = backupStatus ?? viewModel.universal.statusToast {
                        HStack(spacing: 10) {
                            Image(systemName: "checkmark.circle.fill")
                                .foregroundStyle(.green)
                            Text(toast)
                                .font(.callout)
                            Spacer()
                            Button("Dismiss") {
                                backupStatus = nil
                                viewModel.universal.statusToast = nil
                            }
                            .ferriteBorderlessButton()
                            .font(.caption)
                        }
                        .padding(14)
                        .liquidGlassCard(cornerRadius: 16)
                    }

                    LazyVGrid(
                        columns: [GridItem(.adaptive(minimum: 390, maximum: 920), spacing: 18, alignment: .top)],
                        alignment: .leading,
                        spacing: 18
                    ) {
                        engineAndResolutionCard
                        appearanceAndLayoutCard
                        subtitlesCard
                        playbackAndPipCard
                        audioAndUpscalingCard
                        sendToTvAndBackupCard
                        metadataAndCloudSyncCard
                        parentalAndMcpCard
                        codecPolicyAndPrivacyCard
                    }
                }
                .padding(.horizontal, 22)
                .padding(.vertical, 20)
                .frame(maxWidth: 920)
                .frame(maxWidth: .infinity)
            }
            .navigationTitle("Settings")
            #if os(iOS)
            .fileExporter(
                isPresented: $showExportDoc,
                document: exportDocument,
                contentType: .json,
                defaultFilename: "ferrite-backup.ferritebackup.json"
            ) { result in
                switch result {
                case .success(let url): backupStatus = "Exported backup to \(url.lastPathComponent)"
                case .failure(let err): backupStatus = err.localizedDescription
                }
            }
            .fileImporter(
                isPresented: $showImportDoc,
                allowedContentTypes: [.json],
                allowsMultipleSelection: false
            ) { result in
                if case .success(let urls) = result, let u = urls.first {
                    let ok = u.startAccessingSecurityScopedResource()
                    defer { if ok { u.stopAccessingSecurityScopedResource() } }
                    if let raw = try? String(contentsOf: u, encoding: .utf8),
                       let sum = try? viewModel.catalog?.importBackupJSONString(raw, merge: true) {
                        backupStatus = "Restored \(sum.mediaItemsRestored) items, \(sum.sharesRestored) shares"
                        viewModel.reloadAll()
                        viewModel.universal.reloadAll(catalog: viewModel.catalog)
                    }
                }
            }
            #endif
        }
    }

    // MARK: - Responsive Liquid Glass Bento Cards

    private var engineAndResolutionCard: some View {
        LiquidGlassSettingsCard(
            title: "Player Engine, M3U8 Resolution & HDR",
            systemImage: "sparkles.tv",
            subtitle: "Hardware decoding, default M3U8 stream cap, and dynamic range"
        ) {
            labeledRow("Player Engine") {
                Picker("Player Engine", selection: Binding(
                    get: { viewModel.player.enginePreference },
                    set: { pref in
                        viewModel.player.setEnginePreference(pref)
                        viewModel.universal.persistPatch(["enginePreference": pref.code], catalog: viewModel.catalog)
                    }
                )) {
                    ForEach(EnginePreference.allCases) { pref in
                        Text(pref.rawValue).tag(pref)
                    }
                }
                .labelsHidden()
            }

            Text(viewModel.universal.isMpvAvailable ? "libmpv runtime detected — ready for IINA-style playback." : "Optional libmpv runtime not installed (Hybrid Rust + AVFoundation active).")
                .font(.caption2)
                .foregroundStyle(.secondary)

            labeledRow("Decode Mode") {
                Picker("Decode Mode", selection: Binding(
                    get: { viewModel.player.decodePreference },
                    set: { viewModel.player.setDecodePreference($0, persistIn: viewModel.catalog) }
                )) {
                    ForEach(DecodeModePreference.allCases) { mode in
                        Text(mode.rawValue).tag(mode)
                    }
                }
                .labelsHidden()
            }

            labeledRow("M3U8 / HLS Resolution") {
                Picker("M3U8 Resolution", selection: Binding(
                    get: { viewModel.player.hlsMaxHeight },
                    set: { viewModel.player.setHlsMaxHeight($0, persistIn: viewModel.catalog) }
                )) {
                    Text("Auto (Default)").tag(0)
                    Text("2160p (4K UHD)").tag(2160)
                    Text("1440p (QHD)").tag(1440)
                    Text("1080p (Full HD)").tag(1080)
                    Text("720p (HD)").tag(720)
                    Text("480p (SD)").tag(480)
                    Text("360p (Data Saver)").tag(360)
                }
                .labelsHidden()
            }

            labeledRow("HDR Mode") {
                Picker("HDR Mode", selection: Binding(
                    get: { viewModel.player.hdrPreference },
                    set: { viewModel.player.setHdrPreference($0, persistIn: viewModel.catalog) }
                )) {
                    ForEach(HdrModePreference.allCases) { hdr in
                        Text(hdr.rawValue).tag(hdr)
                    }
                }
                .labelsHidden()
            }
        }
    }

    private var appearanceAndLayoutCard: some View {
        LiquidGlassSettingsCard(
            title: "Liquid Glass Appearance & Workspace",
            systemImage: "paintbrush.pointed.fill",
            subtitle: "Theme, accent color, resizable sidebar width, and compact statistics"
        ) {
            labeledRow("Theme") {
                Picker("Theme", selection: Binding(
                    get: { viewModel.universal.themeMode },
                    set: { val in
                        viewModel.universal.themeMode = val
                        viewModel.universal.persistPatch(["themeMode": val.rawValue], catalog: viewModel.catalog)
                    }
                )) {
                    ForEach(AppThemeMode.allCases) { t in Text(t.displayName).tag(t) }
                }
                .labelsHidden()
            }

            labeledRow("Accent Color") {
                Picker("Accent Color", selection: Binding(
                    get: { viewModel.universal.accentPalette },
                    set: { val in
                        viewModel.universal.accentPalette = val
                        viewModel.universal.persistPatch(["accentColor": val.rawValue], catalog: viewModel.catalog)
                    }
                )) {
                    ForEach(AccentPalette.allCases) { a in Text(a.displayName).tag(a) }
                }
                .labelsHidden()
            }

            #if !os(tvOS)
            HStack {
                Text("Sidebar Width")
                    .font(.subheadline)
                Slider(
                    value: Binding(
                        get: { Double(viewModel.sidebarWidth) },
                        set: { viewModel.persistSidebarWidth(CGFloat($0)) }
                    ),
                    in: 180...420,
                    step: 4
                )
                Text("\(Int(viewModel.sidebarWidth)) pt")
                    .font(.caption.monospacedDigit())
                    .frame(width: 48, alignment: .trailing)
                Button("Reset") {
                    viewModel.persistSidebarWidth(240)
                }
                .ferriteSmallControl()
            }
            #endif

            Toggle("Show On-Screen Playback Statistics Pane", isOn: Binding(
                get: { viewModel.player.showDiagnosticsHUD },
                set: { val in
                    viewModel.player.showDiagnosticsHUD = val
                    viewModel.universal.persistPatch(["showDiagnosticsHud": val], catalog: viewModel.catalog)
                }
            ))
        }
    }

    private var subtitlesCard: some View {
        LiquidGlassSettingsCard(
            title: "Subtitles & Closed Captions",
            systemImage: "captions.bubble.fill",
            subtitle: "Typography, colors, timing offset, and live preview"
        ) {
            Toggle("Enable Subtitles / Closed Captions", isOn: Binding(
                get: { viewModel.player.subtitlesEnabled },
                set: { viewModel.player.setSubtitlesEnabled($0, persistIn: viewModel.catalog) }
            ))

            labeledRow("Text Color") {
                Picker("Text Color", selection: Binding(
                    get: { SubtitleColorPreset(rawValue: viewModel.player.subtitleColor) ?? .white },
                    set: { viewModel.player.setSubtitleColor($0.rawValue, persistIn: viewModel.catalog) }
                )) {
                    ForEach(SubtitleColorPreset.allCases) { preset in
                        Text(preset.displayName).tag(preset)
                    }
                }
                .labelsHidden()
            }

            labeledRow("Style & Font") {
                HStack(spacing: 8) {
                    Picker("Style", selection: Binding(
                        get: { SubtitleStylePreset(rawValue: viewModel.player.subtitleStyle) ?? .boxed },
                        set: { viewModel.player.setSubtitleStyle($0.rawValue, persistIn: viewModel.catalog) }
                    )) {
                        ForEach(SubtitleStylePreset.allCases) { style in
                            Text(style.displayName).tag(style)
                        }
                    }
                    .labelsHidden()

                    Picker("Font", selection: Binding(
                        get: { SubtitleFontFamilyOption(rawValue: viewModel.player.subtitleFontFamily) ?? .system },
                        set: { viewModel.player.setSubtitleFontFamily($0.rawValue, persistIn: viewModel.catalog) }
                    )) {
                        ForEach(SubtitleFontFamilyOption.allCases) { family in
                            Text(family.displayName).tag(family)
                        }
                    }
                    .labelsHidden()
                }
            }

            HStack {
                Toggle("Bold", isOn: Binding(
                    get: { viewModel.player.subtitleBold },
                    set: { viewModel.player.setSubtitleBold($0, persistIn: viewModel.catalog) }
                ))
                Spacer()
                Picker("Position", selection: Binding(
                    get: { SubtitlePositionOption(rawValue: viewModel.player.subtitlePosition) ?? .bottom },
                    set: { viewModel.player.setSubtitlePosition($0.rawValue, persistIn: viewModel.catalog) }
                )) {
                    ForEach(SubtitlePositionOption.allCases) { pos in
                        Text(pos.displayName).tag(pos)
                    }
                }
                .frame(maxWidth: 160)
            }

            #if !os(tvOS)
            HStack {
                Text("Size").font(.subheadline)
                Slider(value: Binding(
                    get: { Double(viewModel.player.subtitleScale) },
                    set: { viewModel.player.setSubtitleScale(Float($0), persistIn: viewModel.catalog) }
                ), in: 0.6...2.2, step: 0.05)
                Text(String(format: "%.0f%%", viewModel.player.subtitleScale * 100))
                    .font(.caption.monospacedDigit())
            }

            HStack {
                Text("Backdrop").font(.subheadline)
                Slider(value: Binding(
                    get: { Double(viewModel.player.subtitleBgOpacity) },
                    set: { viewModel.player.setSubtitleBgOpacity(Float($0), persistIn: viewModel.catalog) }
                ), in: 0.0...1.0, step: 0.05)
                Text(String(format: "%.0f%%", viewModel.player.subtitleBgOpacity * 100))
                    .font(.caption.monospacedDigit())
            }
            #endif

            HStack {
                Text("Delay: \(viewModel.player.subtitleDelayMs) ms").font(.caption)
                Spacer()
                Button("-250 ms") {
                    viewModel.player.adjustSubtitleDelay(deltaMs: -250, persistIn: viewModel.catalog)
                }
                .ferriteSmallControl()
                Button("Reset") {
                    viewModel.player.adjustSubtitleDelay(deltaMs: 0, reset: true, persistIn: viewModel.catalog)
                }
                .ferriteSmallControl()
                Button("+250 ms") {
                    viewModel.player.adjustSubtitleDelay(deltaMs: 250, persistIn: viewModel.catalog)
                }
                .ferriteSmallControl()
            }

            ZStack {
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(Color.black.opacity(0.85))
                    .frame(height: 58)
                SubtitleOverlayView(
                    text: "Ferrite Liquid Glass — 4K HDR",
                    scale: min(1.25, viewModel.player.subtitleScale),
                    bgOpacity: viewModel.player.subtitleBgOpacity,
                    colorHex: viewModel.player.subtitleColor,
                    style: viewModel.player.subtitleStyle,
                    fontFamily: viewModel.player.subtitleFontFamily,
                    bold: viewModel.player.subtitleBold
                )
            }
        }
    }

    private var playbackAndPipCard: some View {
        LiquidGlassSettingsCard(
            title: "Playback, PiP & Intro Skip",
            systemImage: "pip",
            subtitle: "Background audio, Picture-in-Picture, and IntroDB markers"
        ) {
            Toggle("Background Playback (Off-Screen Audio)", isOn: Binding(
                get: { viewModel.player.backgroundPlayOffscreen },
                set: { viewModel.player.setBackgroundPlayOffscreen($0, persistIn: viewModel.catalog) }
            ))

            Toggle("Picture-in-Picture (PiP)", isOn: Binding(
                get: { viewModel.universal.pipEnabled },
                set: { val in
                    viewModel.universal.pipEnabled = val
                    viewModel.universal.persistPatch(["pipEnabled": val], catalog: viewModel.catalog)
                }
            ))

            Toggle("Auto-Enter PiP When Backgrounded", isOn: Binding(
                get: { viewModel.universal.autoPipOnBackground },
                set: { val in
                    viewModel.universal.autoPipOnBackground = val
                    viewModel.universal.persistPatch(["autoPipOnBackground": val], catalog: viewModel.catalog)
                }
            ))

            labeledRow("Skip Intros") {
                Picker("Skip Intros", selection: Binding(
                    get: { viewModel.universal.skipIntroMode },
                    set: { val in
                        viewModel.universal.skipIntroMode = val
                        viewModel.universal.persistPatch(["skipIntroMode": val.rawValue], catalog: viewModel.catalog)
                    }
                )) {
                    ForEach(SkipSegmentMode.allCases) { m in Text(m.displayName).tag(m) }
                }
                .labelsHidden()
            }

            labeledRow("Skip Credits") {
                Picker("Skip Credits", selection: Binding(
                    get: { viewModel.universal.skipCreditsMode },
                    set: { val in
                        viewModel.universal.skipCreditsMode = val
                        viewModel.universal.persistPatch(["skipCreditsMode": val.rawValue], catalog: viewModel.catalog)
                    }
                )) {
                    ForEach(SkipSegmentMode.allCases) { m in Text(m.displayName).tag(m) }
                }
                .labelsHidden()
            }
        }
    }

    private var audioAndUpscalingCard: some View {
        LiquidGlassSettingsCard(
            title: "Audio Output, Upscaling & Previews",
            systemImage: "hifispeaker.2.fill",
            subtitle: "PCM / HDMI IEC 61937 passthrough and spatial sharpening"
        ) {
            labeledRow("Audio Output") {
                Picker("Output Mode", selection: Binding(
                    get: { viewModel.universal.audioOutputMode },
                    set: { val in
                        viewModel.universal.audioOutputMode = val
                        viewModel.primaryPlayer.audioOutputModeCode = val.rawValue
                        viewModel.universal.persistPatch(["audioOutputMode": val.rawValue], catalog: viewModel.catalog)
                    }
                )) {
                    ForEach(AudioOutputMode.allCases) { m in Text(m.displayName).tag(m) }
                }
                .labelsHidden()
            }

            Text("Use HDMI Passthrough (IEC 61937) for Dolby AC-4 and intact 3D Atmos / DTS:X objects to an external AVR.")
                .font(.caption2)
                .foregroundStyle(.secondary)

            labeledRow("Upscaling") {
                Picker("Upscaling Mode", selection: Binding(
                    get: { viewModel.universal.upscalingMode },
                    set: { val in
                        viewModel.universal.upscalingMode = val
                        viewModel.universal.persistPatch(["upscalingMode": val.rawValue], catalog: viewModel.catalog)
                    }
                )) {
                    ForEach(UpscalingMode.allCases) { m in Text(m.displayName).tag(m) }
                }
                .labelsHidden()
            }

            if viewModel.universal.upscalingMode != .off {
                #if !os(tvOS)
                HStack {
                    Text("Sharpness").font(.subheadline)
                    Slider(value: Binding(
                        get: { viewModel.universal.upscalingSharpness },
                        set: { val in
                            viewModel.universal.upscalingSharpness = val
                            viewModel.universal.persistPatch(["upscalingSharpness": val], catalog: viewModel.catalog)
                        }
                    ), in: 0.0...1.0)
                    Text("\(Int(viewModel.universal.upscalingSharpness * 100))%")
                        .font(.caption.monospacedDigit())
                }
                #endif
            }

            Toggle("Live Channel Snapshots & Hover Previews", isOn: Binding(
                get: { viewModel.universal.previewEnabled },
                set: { val in
                    viewModel.universal.previewEnabled = val
                    viewModel.snapshots.isEnabled = val
                    viewModel.universal.persistPatch(["previewEnabled": val, "liveSnapshotsEnabled": val], catalog: viewModel.catalog)
                }
            ))
        }
    }

    private var sendToTvAndBackupCard: some View {
        LiquidGlassSettingsCard(
            title: "Send to TV, Cast & Local Backup",
            systemImage: "tv.and.mediabox",
            subtitle: "Per-session LAN transfer portal and JSON backup/restore"
        ) {
            Toggle("Enable LAN Send-to-TV Portal (:\(viewModel.universal.sendToTvPort))", isOn: Binding(
                get: { viewModel.universal.sendToTvEnabled },
                set: { val in
                    viewModel.universal.sendToTvEnabled = val
                    if val {
                        viewModel.universal.startSendToTvServer(catalog: viewModel.catalog) { cmd in
                            viewModel.handleSendToTvCommand(cmd)
                        }
                    } else {
                        viewModel.universal.stopSendToTvServer()
                    }
                }
            ))

            Text(viewModel.universal.sendToTvStatus)
                .font(.caption2)
                .foregroundStyle(.secondary)

            HStack(spacing: 10) {
                Button("Discover LAN TVs") {
                    let cat = viewModel.catalog
                    Task.detached {
                        let peers = cat?.discoverSendToTvPeers() ?? []
                        await MainActor.run {
                            viewModel.universal.sendToTvPeers = peers
                            backupStatus = peers.isEmpty ? "No Ferrite TV peers found on LAN" : "Found \(peers.count) TV receiver(s)"
                        }
                    }
                }
                .buttonStyle(.bordered)
                .ferriteSmallControl()

                Button("AirPlay / DLNA / Cast…") {
                    viewModel.isShowingCastSheet = true
                }
                .buttonStyle(.bordered)
                .ferriteSmallControl()
            }

            ForEach(viewModel.universal.sendToTvPeers) { peer in
                HStack {
                    VStack(alignment: .leading) {
                        Text(peer.name).font(.caption.weight(.semibold))
                        Text(peer.endpointUrl).font(.caption2).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Send Current") {
                        guard let ch = viewModel.player.currentChannel else {
                            backupStatus = "Start playing a video or channel first"
                            return
                        }
                        let cat = viewModel.catalog
                        Task.detached {
                            let res = (try? cat?.pushToTvPeer(endpoint: peer.endpointUrl, url: ch.activeUrl, title: ch.name)) != nil
                            await MainActor.run {
                                backupStatus = res ? "Sent '\(ch.name)' to \(peer.name)" : "Failed sending to \(peer.name)"
                            }
                        }
                    }
                    .buttonStyle(.borderedProminent)
                    .ferriteSmallControl()
                }
            }

            Divider().opacity(0.3)

            HStack(spacing: 10) {
                Button {
                    exportBackupToLocalFile()
                } label: {
                    Label("Export Backup", systemImage: "square.and.arrow.up")
                }
                .buttonStyle(.bordered)
                .ferriteSmallControl()

                Button {
                    importBackupFromLocalFile()
                } label: {
                    Label("Restore Backup", systemImage: "square.and.arrow.down")
                }
                .buttonStyle(.bordered)
                .ferriteSmallControl()
            }
        }
    }

    private var metadataAndCloudSyncCard: some View {
        LiquidGlassSettingsCard(
            title: "Metadata, OpenSubtitles, Trakt & Sync",
            systemImage: "icloud.and.arrow.up",
            subtitle: "Optional API keys and encrypted WebDAV / iCloud sync"
        ) {
            Toggle("Auto-Fetch Artwork & Trailers", isOn: Binding(
                get: { viewModel.universal.metadataAutoFetch },
                set: { val in
                    viewModel.universal.metadataAutoFetch = val
                    viewModel.universal.persistPatch(["metadataAutoFetch": val], catalog: viewModel.catalog)
                }
            ))

            SecureField("OpenSubtitles API Key (optional)", text: $viewModel.universal.opensubtitlesApiKey)
                .ferriteRoundedTextField()
                .onChange(of: viewModel.universal.opensubtitlesApiKey) { _, v in
                    viewModel.universal.persistPatch(["opensubtitlesApiKey": v], catalog: viewModel.catalog)
                }

            SecureField("TMDB API Key (optional — iTunes/TVMaze free)", text: $viewModel.universal.tmdbApiKey)
                .ferriteRoundedTextField()
                .onChange(of: viewModel.universal.tmdbApiKey) { _, v in
                    viewModel.universal.persistPatch(["tmdbApiKey": v], catalog: viewModel.catalog)
                }

            HStack(spacing: 8) {
                TextField("Trakt Client ID", text: $viewModel.universal.traktClientId)
                    .ferriteRoundedTextField()
                    .onChange(of: viewModel.universal.traktClientId) { _, v in
                        viewModel.universal.persistPatch(["traktClientId": v], catalog: viewModel.catalog)
                    }
                SecureField("Trakt Token", text: $viewModel.universal.traktAccessToken)
                    .ferriteRoundedTextField()
                    .onChange(of: viewModel.universal.traktAccessToken) { _, v in
                        viewModel.universal.persistPatch(["traktAccessToken": v], catalog: viewModel.catalog)
                    }
            }

            labeledRow("Cloud Sync") {
                Picker("Cloud Sync", selection: Binding(
                    get: { viewModel.universal.cloudSyncMode },
                    set: { val in
                        viewModel.universal.cloudSyncMode = val
                        viewModel.universal.persistPatch(["cloudSyncMode": val.rawValue], catalog: viewModel.catalog)
                    }
                )) {
                    ForEach(CloudSyncMode.allCases) { m in Text(m.displayName).tag(m) }
                }
                .labelsHidden()
            }

            if viewModel.universal.cloudSyncMode == .webdav {
                TextField("WebDAV Sync URL (https://dav.example.com/ferrite)", text: $viewModel.universal.cloudSyncUrl)
                    .ferriteRoundedTextField()
                    .onChange(of: viewModel.universal.cloudSyncUrl) { _, v in
                        viewModel.universal.persistPatch(["cloudSyncUrl": v], catalog: viewModel.catalog)
                    }
                HStack(spacing: 8) {
                    TextField("Username", text: $viewModel.universal.cloudSyncUsername)
                        .ferriteRoundedTextField()
                        .onChange(of: viewModel.universal.cloudSyncUsername) { _, v in
                            viewModel.universal.persistPatch(["cloudSyncUsername": v], catalog: viewModel.catalog)
                        }
                    SecureField("Password", text: $viewModel.universal.cloudSyncPassword)
                        .ferriteRoundedTextField()
                        .onChange(of: viewModel.universal.cloudSyncPassword) { _, v in
                            viewModel.universal.persistPatch(["cloudSyncPassword": v], catalog: viewModel.catalog)
                        }
                }
            }

            HStack(spacing: 10) {
                Button("Push Sync Now") {
                    viewModel.universal.syncCloudNow(catalog: viewModel.catalog, push: true)
                }
                .buttonStyle(.bordered)
                .ferriteSmallControl()

                Button("Pull Sync Now") {
                    viewModel.universal.syncCloudNow(catalog: viewModel.catalog, push: false)
                }
                .buttonStyle(.bordered)
                .ferriteSmallControl()
            }
        }
    }

    private var parentalAndMcpCard: some View {
        LiquidGlassSettingsCard(
            title: "Parental Controls, Network & MCP",
            systemImage: "lock.shield",
            subtitle: "PIN rating lock, dual-stack proxy routing, and Bearer-protected MCP"
        ) {
            Toggle("Enable Parental Controls", isOn: Binding(
                get: { viewModel.universal.parentalControlsEnabled },
                set: { val in
                    viewModel.universal.parentalControlsEnabled = val
                    viewModel.universal.persistPatch(["parentalControlsEnabled": val], catalog: viewModel.catalog)
                }
            ))

            labeledRow("Maximum Rating") {
                Picker("Maximum Rating", selection: Binding(
                    get: { viewModel.universal.parentalMaxRating },
                    set: { val in
                        viewModel.universal.parentalMaxRating = val
                        viewModel.universal.persistPatch(["parentalMaxRating": val], catalog: viewModel.catalog)
                    }
                )) {
                    Text("Unrestricted").tag("unrestricted")
                    Text("G / TV-Y").tag("G")
                    Text("PG / TV-PG").tag("PG")
                    Text("PG-13 / TV-14").tag("PG-13")
                    Text("R / TV-MA").tag("R")
                }
                .labelsHidden()
            }

            HStack(spacing: 8) {
                SecureField("Set 4-digit PIN", text: $parentalPinInput)
                    .ferriteRoundedTextField()
                Button("Save PIN") {
                    viewModel.catalog?.setParentalPin(parentalPinInput)
                    backupStatus = parentalPinInput.isEmpty ? "Parental PIN cleared" : "Parental PIN saved"
                    parentalPinInput = ""
                }
                .buttonStyle(.bordered)
                .ferriteSmallControl()
            }

            Divider().opacity(0.3)

            HStack(spacing: 10) {
                Button("IPv4/IPv6 & Proxy…") {
                    viewModel.isShowingNetworkSheet = true
                }
                .buttonStyle(.bordered)
                .ferriteSmallControl()

                Button("Plugins (\(viewModel.universal.plugins.count))") {
                    viewModel.universal.activeTab = .plugins
                }
                .buttonStyle(.bordered)
                .ferriteSmallControl()
            }

            Toggle("Enable MCP Server (:\(viewModel.mcpPort))", isOn: Binding(
                get: { viewModel.isMcpEnabled },
                set: { viewModel.setMcpEnabled($0) }
            ))

            Toggle("Require MCP Bearer Auth Token", isOn: Binding(
                get: { viewModel.mcpAuthEnabled || viewModel.mcpAllowLan },
                set: { viewModel.setMcpAuthEnabled($0) }
            ))
            .disabled(viewModel.mcpAllowLan)

            Toggle("Allow LAN MCP Connections", isOn: Binding(
                get: { viewModel.mcpAllowLan },
                set: { viewModel.setMcpAllowLan($0) }
            ))

            if viewModel.isMcpEnabled {
                HStack {
                    Text(viewModel.mcpEndpointURL)
                        .font(.caption2.monospaced())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                    Spacer()
                    Button("Copy URL") {
                        viewModel.copyMcpEndpointToPasteboard()
                        backupStatus = "Copied MCP URL"
                    }
                    .buttonStyle(.bordered)
                    .ferriteSmallControl()
                }
            }

            if viewModel.mcpAuthEnabled || viewModel.mcpAllowLan {
                HStack {
                    let masked: String = {
                        let t = viewModel.mcpAuthToken
                        if t.isEmpty { return "Generating…" }
                        if t.count <= 10 { return "••••" }
                        return "\(t.prefix(6))••••\(t.suffix(4))"
                    }()
                    Text("Token: \(masked)")
                        .font(.caption2.monospaced())
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("Copy") {
                        viewModel.copyMcpTokenToPasteboard()
                        backupStatus = "Copied MCP Bearer token"
                    }
                    .buttonStyle(.bordered)
                    .ferriteSmallControl()
                    .disabled(viewModel.mcpAuthToken.isEmpty)
                    Button("Rotate") {
                        viewModel.regenerateMcpAuthToken()
                        backupStatus = "Rotated MCP Bearer token"
                    }
                    .buttonStyle(.bordered)
                    .ferriteSmallControl()
                }
            }
        }
    }

    private var codecPolicyAndPrivacyCard: some View {
        LiquidGlassSettingsCard(
            title: "Codec Policy & Privacy",
            systemImage: "hand.raised.fill",
            subtitle: "Private by Design — Zero ads, zero tracking, zero user stats collection"
        ) {
            let caps = viewModel.universal.engineCapabilities
            HStack {
                Text("Video & HDR Defaults").font(.caption)
                Spacer()
                Text("\(caps?.videoFormatCount ?? 33) Video · \(caps?.hdrDefaultCount ?? 5) HDR")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
            }
            HStack {
                Text("Opt-In Patent Flags").font(.caption)
                Spacer()
                Text("VVC: \(caps?.vvcEnabled == true ? "ON" : "OFF") · SL-HDR/Vivid: \(caps?.patentHdrEnabled == true ? "ON" : "OFF")")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Text(caps?.dolbyVisionPolicy ?? "Single-Layer P5 & P8 (P7 FEL UNSPEC63 -> HDR10 Base)")
                .font(.caption2).foregroundStyle(.secondary)
            Text(caps?.ac4Policy ?? "HDMI IEC 61937 Passthrough Only (SW Decode Cut)")
                .font(.caption2).foregroundStyle(.secondary)

            Divider().opacity(0.3)

            Label("Private by Design — Zero ads, zero tracking, zero user data collection.", systemImage: "checkmark.shield.fill")
                .font(.caption.weight(.medium))
            Text("Ferrite v0.3 · 100% Free & Open Source (MITNC-1.0)")
                .font(.caption2)
                .foregroundStyle(.secondary)
        }
    }

    private func labeledRow<Control: View>(_ title: String, @ViewBuilder control: () -> Control) -> some View {
        HStack {
            Text(title)
                .font(.subheadline)
            Spacer(minLength: 12)
            control()
        }
    }

    private func exportBackupToLocalFile() {
        do {
            let json = try viewModel.catalog?.exportBackupJSONString() ?? "{}"
            #if os(macOS)
            let panel = NSSavePanel()
            panel.nameFieldStringValue = "ferrite-backup.ferritebackup.json"
            panel.allowedContentTypes = [.json]
            if panel.runModal() == .OK, let url = panel.url {
                try json.write(to: url, atomically: true, encoding: .utf8)
                backupStatus = "Saved backup to \(url.lastPathComponent)"
            }
            #elseif os(iOS)
            exportDocument = FerriteBackupFileDocument(data: Data(json.utf8))
            showExportDoc = true
            #else
            backupStatus = "Use the :8765 Send-to-TV Web Portal or iCloud/WebDAV Sync on Apple TV."
            #endif
        } catch {
            backupStatus = error.localizedDescription
        }
    }

    private func importBackupFromLocalFile() {
        #if os(macOS)
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [.json]
        if panel.runModal() == .OK, let url = panel.url {
            if let raw = try? String(contentsOf: url, encoding: .utf8),
               let sum = try? viewModel.catalog?.importBackupJSONString(raw, merge: true) {
                backupStatus = "Restored \(sum.mediaItemsRestored) items & \(sum.sharesRestored) shares"
                viewModel.reloadAll()
                viewModel.universal.reloadAll(catalog: viewModel.catalog)
            }
        }
        #elseif os(iOS)
        showImportDoc = true
        #else
        backupStatus = "Upload .ferritebackup.json via the :8765 Send-to-TV Web Portal or pull iCloud/WebDAV Sync."
        #endif
    }
}

#if os(iOS)
struct FerriteBackupFileDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.json] }
    var data: Data

    init(data: Data) { self.data = data }
    init(configuration: ReadConfiguration) throws {
        self.data = configuration.file.regularFileContents ?? Data()
    }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: data)
    }
}
#endif
