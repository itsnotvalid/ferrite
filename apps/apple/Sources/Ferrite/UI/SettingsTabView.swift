// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI
#if os(macOS)
import AppKit
#elseif os(iOS)
import UniformTypeIdentifiers
#endif

/// Dedicated full-featured **Settings Tab** for Ferrite across macOS, iOS/iPadOS, and tvOS.
/// Every feature is 100% free & open source — zero paywall, zero tracking.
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
            Form {
                if let toast = backupStatus ?? viewModel.universal.statusToast {
                    Section {
                        Label(toast, systemImage: "checkmark.circle")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }

                // 1. Send to TV & Browser Drag-and-Drop Portal (per-session opt-in)
                Section("Send to TV & Drag-and-Drop Transfers") {
                    Toggle("Enable LAN Send-to-TV & Web Portal (:\(viewModel.universal.sendToTvPort), this session)", isOn: Binding(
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
                        .font(.caption)
                        .foregroundStyle(.secondary)

                    Button("Discover LAN Ferrite TVs") {
                        let cat = viewModel.catalog
                        Task.detached {
                            let peers = cat?.discoverSendToTvPeers() ?? []
                            await MainActor.run {
                                viewModel.universal.sendToTvPeers = peers
                                backupStatus = peers.isEmpty ? "No Ferrite TV peers found on LAN" : "Found \(peers.count) TV receiver(s)"
                            }
                        }
                    }

                    ForEach(viewModel.universal.sendToTvPeers) { peer in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(peer.name).font(.subheadline.weight(.medium))
                                Text("\(peer.platform.uppercased()) · \(peer.endpointUrl)")
                                    .font(.caption2).foregroundStyle(.secondary)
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

                    Button("Open AirPlay / DLNA / Google Cast Devices") {
                        viewModel.isShowingCastSheet = true
                    }
                }

                // 2. Backup & Restore (Local File Read & Write)
                Section("Backup & Restore (Local File)") {
                    Button {
                        exportBackupToLocalFile()
                    } label: {
                        Label("Export Backup to Local File (.ferritebackup.json)", systemImage: "square.and.arrow.up")
                    }

                    Button {
                        importBackupFromLocalFile()
                    } label: {
                        Label("Restore Backup from Local File", systemImage: "square.and.arrow.down")
                    }
                }

                // 3. Player Engine & Decoding
                Section("Player Engine & Decoding") {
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
                    Text(viewModel.universal.isMpvAvailable ? "libmpv runtime detected — ready for IINA-style playback." : "Optional libmpv runtime not installed (install via Homebrew/package to enable).")
                        .font(.caption2)
                        .foregroundStyle(.secondary)

                    Picker("Decode Mode", selection: Binding(
                        get: { viewModel.player.decodePreference },
                        set: { mode in
                            viewModel.player.setDecodePreference(mode, persistIn: viewModel.catalog)
                        }
                    )) {
                        ForEach(DecodeModePreference.allCases) { mode in
                            Text(mode.rawValue).tag(mode)
                        }
                    }

                    Picker("HDR Mode", selection: Binding(
                        get: { viewModel.player.hdrPreference },
                        set: { hdr in
                            viewModel.player.setHdrPreference(hdr, persistIn: viewModel.catalog)
                        }
                    )) {
                        ForEach(HdrModePreference.allCases) { hdr in
                            Text(hdr.rawValue).tag(hdr)
                        }
                    }
                }

                // 3b. Customizable Subtitles & Captions
                Section("Subtitles & Captions") {
                    Toggle("Enable Subtitles / Closed Captions", isOn: Binding(
                        get: { viewModel.player.subtitlesEnabled },
                        set: { viewModel.player.setSubtitlesEnabled($0, persistIn: viewModel.catalog) }
                    ))

                    Picker("Text Color", selection: Binding(
                        get: { SubtitleColorPreset(rawValue: viewModel.player.subtitleColor) ?? .white },
                        set: { viewModel.player.setSubtitleColor($0.rawValue, persistIn: viewModel.catalog) }
                    )) {
                        ForEach(SubtitleColorPreset.allCases) { preset in
                            Text(preset.displayName).tag(preset)
                        }
                    }

                    Picker("Style", selection: Binding(
                        get: { SubtitleStylePreset(rawValue: viewModel.player.subtitleStyle) ?? .boxed },
                        set: { viewModel.player.setSubtitleStyle($0.rawValue, persistIn: viewModel.catalog) }
                    )) {
                        ForEach(SubtitleStylePreset.allCases) { style in
                            Text(style.displayName).tag(style)
                        }
                    }

                    Picker("Font Family", selection: Binding(
                        get: { SubtitleFontFamilyOption(rawValue: viewModel.player.subtitleFontFamily) ?? .system },
                        set: { viewModel.player.setSubtitleFontFamily($0.rawValue, persistIn: viewModel.catalog) }
                    )) {
                        ForEach(SubtitleFontFamilyOption.allCases) { family in
                            Text(family.displayName).tag(family)
                        }
                    }

                    Toggle("Bold Text", isOn: Binding(
                        get: { viewModel.player.subtitleBold },
                        set: { viewModel.player.setSubtitleBold($0, persistIn: viewModel.catalog) }
                    ))

                    Picker("Position", selection: Binding(
                        get: { SubtitlePositionOption(rawValue: viewModel.player.subtitlePosition) ?? .bottom },
                        set: { viewModel.player.setSubtitlePosition($0.rawValue, persistIn: viewModel.catalog) }
                    )) {
                        ForEach(SubtitlePositionOption.allCases) { pos in
                            Text(pos.displayName).tag(pos)
                        }
                    }

                    HStack {
                        Text("Font Size")
                        #if !os(tvOS)
                        Slider(value: Binding(
                            get: { Double(viewModel.player.subtitleScale) },
                            set: { viewModel.player.setSubtitleScale(Float($0), persistIn: viewModel.catalog) }
                        ), in: 0.6...2.2, step: 0.05)
                        #else
                        Button("-") {
                            viewModel.player.setSubtitleScale(viewModel.player.subtitleScale - 0.1, persistIn: viewModel.catalog)
                        }
                        Button("+") {
                            viewModel.player.setSubtitleScale(viewModel.player.subtitleScale + 0.1, persistIn: viewModel.catalog)
                        }
                        #endif
                        Text(String(format: "%.0f%%", viewModel.player.subtitleScale * 100))
                            .font(.caption.monospacedDigit())
                    }

                    HStack {
                        Text("Background Opacity")
                        #if !os(tvOS)
                        Slider(value: Binding(
                            get: { Double(viewModel.player.subtitleBgOpacity) },
                            set: { viewModel.player.setSubtitleBgOpacity(Float($0), persistIn: viewModel.catalog) }
                        ), in: 0.0...1.0, step: 0.05)
                        #else
                        Button("-") {
                            viewModel.player.setSubtitleBgOpacity(viewModel.player.subtitleBgOpacity - 0.1, persistIn: viewModel.catalog)
                        }
                        Button("+") {
                            viewModel.player.setSubtitleBgOpacity(viewModel.player.subtitleBgOpacity + 0.1, persistIn: viewModel.catalog)
                        }
                        #endif
                        Text(String(format: "%.0f%%", viewModel.player.subtitleBgOpacity * 100))
                            .font(.caption.monospacedDigit())
                    }

                    HStack {
                        Text("Timing Delay: \(viewModel.player.subtitleDelayMs) ms")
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
                        RoundedRectangle(cornerRadius: 8)
                            .fill(Color.black.opacity(0.85))
                            .frame(height: 64)
                        SubtitleOverlayView(
                            text: "Ferrite Subtitle Preview — 4K HDR",
                            scale: min(1.3, viewModel.player.subtitleScale),
                            bgOpacity: viewModel.player.subtitleBgOpacity,
                            colorHex: viewModel.player.subtitleColor,
                            style: viewModel.player.subtitleStyle,
                            fontFamily: viewModel.player.subtitleFontFamily,
                            bold: viewModel.player.subtitleBold
                        )
                    }
                }

                // 4. Playback, Background Play, Picture-in-Picture & Skip Intros
                Section("Playback, Background & Picture-in-Picture") {
                    Toggle("Background Playback (Off-Screen Audio)", isOn: Binding(
                        get: { viewModel.player.backgroundPlayOffscreen },
                        set: { val in
                            viewModel.player.setBackgroundPlayOffscreen(val, persistIn: viewModel.catalog)
                        }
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

                    Picker("Skip Intros (IntroDB)", selection: Binding(
                        get: { viewModel.universal.skipIntroMode },
                        set: { val in
                            viewModel.universal.skipIntroMode = val
                            viewModel.universal.persistPatch(["skipIntroMode": val.rawValue], catalog: viewModel.catalog)
                        }
                    )) {
                        ForEach(SkipSegmentMode.allCases) { m in Text(m.displayName).tag(m) }
                    }

                    Picker("Skip Credits", selection: Binding(
                        get: { viewModel.universal.skipCreditsMode },
                        set: { val in
                            viewModel.universal.skipCreditsMode = val
                            viewModel.universal.persistPatch(["skipCreditsMode": val.rawValue], catalog: viewModel.catalog)
                        }
                    )) {
                        ForEach(SkipSegmentMode.allCases) { m in Text(m.displayName).tag(m) }
                    }
                }

                // 5. Audio Output
                Section("Audio Output") {
                    Picker("Output Mode", selection: Binding(
                        get: { viewModel.universal.audioOutputMode },
                        set: { val in
                            viewModel.universal.audioOutputMode = val
                            viewModel.universal.persistPatch(["audioOutputMode": val.rawValue], catalog: viewModel.catalog)
                        }
                    )) {
                        ForEach(AudioOutputMode.allCases) { m in Text(m.displayName).tag(m) }
                    }
                    Text("Local decoding plays 5.1/7.1 bed channels only. Use HDMI Passthrough (IEC 61937) for Dolby AC-4 and intact 3D Atmos / DTS:X objects to an external AVR.")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }

                // 6. Video Upscaling & Preview
                Section("AI Video Upscaling & Previews") {
                    Picker("Upscaling Mode", selection: Binding(
                        get: { viewModel.universal.upscalingMode },
                        set: { val in
                            viewModel.universal.upscalingMode = val
                            viewModel.universal.persistPatch(["upscalingMode": val.rawValue], catalog: viewModel.catalog)
                        }
                    )) {
                        ForEach(UpscalingMode.allCases) { m in Text(m.displayName).tag(m) }
                    }

                    if viewModel.universal.upscalingMode != .off {
                        HStack {
                            Text("Sharpness")
                            #if !os(tvOS)
                            Slider(value: Binding(
                                get: { viewModel.universal.upscalingSharpness },
                                set: { val in
                                    viewModel.universal.upscalingSharpness = val
                                    viewModel.universal.persistPatch(["upscalingSharpness": val], catalog: viewModel.catalog)
                                }
                            ), in: 0.0...1.0)
                            #else
                            Button("-") {
                                let nv = max(0.0, viewModel.universal.upscalingSharpness - 0.1)
                                viewModel.universal.upscalingSharpness = nv
                                viewModel.universal.persistPatch(["upscalingSharpness": nv], catalog: viewModel.catalog)
                            }
                            Button("+") {
                                let nv = min(1.0, viewModel.universal.upscalingSharpness + 0.1)
                                viewModel.universal.upscalingSharpness = nv
                                viewModel.universal.persistPatch(["upscalingSharpness": nv], catalog: viewModel.catalog)
                            }
                            #endif
                            Text("\(Int(viewModel.universal.upscalingSharpness * 100))%")
                                .font(.caption.monospacedDigit())
                        }
                    }

                    Toggle("Preview On/Off (Live Snapshots & Hover Previews)", isOn: Binding(
                        get: { viewModel.universal.previewEnabled },
                        set: { val in
                            viewModel.universal.previewEnabled = val
                            viewModel.snapshots.isEnabled = val
                            viewModel.universal.persistPatch(["previewEnabled": val, "liveSnapshotsEnabled": val], catalog: viewModel.catalog)
                        }
                    ))
                }

                // 7. Theme & Appearance
                Section("Theme & Appearance") {
                    Picker("Theme", selection: Binding(
                        get: { viewModel.universal.themeMode },
                        set: { val in
                            viewModel.universal.themeMode = val
                            viewModel.universal.persistPatch(["themeMode": val.rawValue], catalog: viewModel.catalog)
                        }
                    )) {
                        ForEach(AppThemeMode.allCases) { t in Text(t.displayName).tag(t) }
                    }

                    Picker("Accent Color", selection: Binding(
                        get: { viewModel.universal.accentPalette },
                        set: { val in
                            viewModel.universal.accentPalette = val
                            viewModel.universal.persistPatch(["accentColor": val.rawValue], catalog: viewModel.catalog)
                        }
                    )) {
                        ForEach(AccentPalette.allCases) { a in Text(a.displayName).tag(a) }
                    }
                }

                // 8. OpenSubtitles Integration
                Section("OpenSubtitles") {
                    SecureField("OpenSubtitles API Key (optional)", text: $viewModel.universal.opensubtitlesApiKey)
                        .onChange(of: viewModel.universal.opensubtitlesApiKey) { _, v in
                            viewModel.universal.persistPatch(["opensubtitlesApiKey": v], catalog: viewModel.catalog)
                        }
                }

                // 9. Metadata, Trakt.tv & Cross-Device Cloud Sync
                Section("Metadata, Trakt.tv & Cloud Sync") {
                    Toggle("Auto-Fetch Artwork & Trailers", isOn: Binding(
                        get: { viewModel.universal.metadataAutoFetch },
                        set: { val in
                            viewModel.universal.metadataAutoFetch = val
                            viewModel.universal.persistPatch(["metadataAutoFetch": val], catalog: viewModel.catalog)
                        }
                    ))
                    SecureField("TMDB API Key (optional — iTunes/TVMaze work free)", text: $viewModel.universal.tmdbApiKey)
                        .onChange(of: viewModel.universal.tmdbApiKey) { _, v in
                            viewModel.universal.persistPatch(["tmdbApiKey": v], catalog: viewModel.catalog)
                        }
                    TextField("Trakt Client ID", text: $viewModel.universal.traktClientId)
                        .onChange(of: viewModel.universal.traktClientId) { _, v in
                            viewModel.universal.persistPatch(["traktClientId": v], catalog: viewModel.catalog)
                        }
                    SecureField("Trakt Access Token", text: $viewModel.universal.traktAccessToken)
                        .onChange(of: viewModel.universal.traktAccessToken) { _, v in
                            viewModel.universal.persistPatch(["traktAccessToken": v], catalog: viewModel.catalog)
                        }

                    Picker("Cross-Device Sync", selection: Binding(
                        get: { viewModel.universal.cloudSyncMode },
                        set: { val in
                            viewModel.universal.cloudSyncMode = val
                            viewModel.universal.persistPatch(["cloudSyncMode": val.rawValue], catalog: viewModel.catalog)
                        }
                    )) {
                        ForEach(CloudSyncMode.allCases) { m in Text(m.displayName).tag(m) }
                    }

                    if viewModel.universal.cloudSyncMode == .webdav {
                        TextField("WebDAV Sync URL (e.g. https://dav.example.com/ferrite)", text: $viewModel.universal.cloudSyncUrl)
                            .onChange(of: viewModel.universal.cloudSyncUrl) { _, v in
                                viewModel.universal.persistPatch(["cloudSyncUrl": v], catalog: viewModel.catalog)
                            }
                        TextField("WebDAV Username", text: $viewModel.universal.cloudSyncUsername)
                            .onChange(of: viewModel.universal.cloudSyncUsername) { _, v in
                                viewModel.universal.persistPatch(["cloudSyncUsername": v], catalog: viewModel.catalog)
                            }
                        SecureField("WebDAV Password", text: $viewModel.universal.cloudSyncPassword)
                            .onChange(of: viewModel.universal.cloudSyncPassword) { _, v in
                                viewModel.universal.persistPatch(["cloudSyncPassword": v], catalog: viewModel.catalog)
                            }
                    }

                    HStack {
                        Button("Push Sync Now") {
                            viewModel.universal.syncCloudNow(catalog: viewModel.catalog, push: true)
                        }
                        .buttonStyle(.bordered)
                        Button("Pull Sync Now") {
                            viewModel.universal.syncCloudNow(catalog: viewModel.catalog, push: false)
                        }
                        .buttonStyle(.bordered)
                    }
                }

                // 10. Parental Controls
                Section("Parental Controls") {
                    Toggle("Enable Parental Controls", isOn: Binding(
                        get: { viewModel.universal.parentalControlsEnabled },
                        set: { val in
                            viewModel.universal.parentalControlsEnabled = val
                            viewModel.universal.persistPatch(["parentalControlsEnabled": val], catalog: viewModel.catalog)
                        }
                    ))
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
                    HStack {
                        SecureField("Set 4-digit PIN", text: $parentalPinInput)
                        Button("Save PIN") {
                            viewModel.catalog?.setParentalPin(parentalPinInput)
                            backupStatus = parentalPinInput.isEmpty ? "Parental PIN cleared" : "Parental PIN saved"
                            parentalPinInput = ""
                        }
                        .buttonStyle(.bordered)
                    }
                }

                // 11. Network, Plugins & MCP
                Section("Network, Plugins & MCP Server") {
                    Button("Configure IPv4/IPv6 Stack, Smart Routing & Proxy") {
                        viewModel.isShowingNetworkSheet = true
                    }
                    Button("Manage IINA-Style Plugins (\(viewModel.universal.plugins.count))") {
                        viewModel.universal.activeTab = .plugins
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
                    Toggle("Allow LAN MCP Connections (Requires Bearer Auth)", isOn: Binding(
                        get: { viewModel.mcpAllowLan },
                        set: { viewModel.setMcpAllowLan($0) }
                    ))
                    if viewModel.isMcpEnabled {
                        HStack {
                            Text(viewModel.mcpEndpointURL)
                                .font(.caption.monospaced())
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
                            let maskedToken: String = {
                                let t = viewModel.mcpAuthToken
                                if t.isEmpty { return "Generating…" }
                                if t.count <= 10 { return "••••" }
                                return "\(t.prefix(6))••••\(t.suffix(4))"
                            }()
                            Text("Token: \(maskedToken)")
                                .font(.caption2.monospaced())
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                            Spacer()
                            Button("Copy Token") {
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
                        Text("Send `Authorization: Bearer <token>` on HTTP/SSE requests, or set `FERRITE_MCP_TOKEN` for `--mcp-stdio`.")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }

                // 12. Codec Policy & Engine Capabilities
                Section("Codec Policy & Engine Capabilities") {
                    let caps = viewModel.universal.engineCapabilities
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Engine Core").font(.caption.weight(.semibold))
                        Text(caps?.engineBackend ?? "Rust SIMD (memchr · bytes · crc32fast · Symphonia · quick-xml · flate2 · serde_json)")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                    HStack {
                        Text("Video & HDR Defaults")
                        Spacer()
                        Text("\(caps?.videoFormatCount ?? 33) Video · \(caps?.hdrDefaultCount ?? 5) HDR")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    HStack {
                        Text("Opt-In Patent Flags")
                        Spacer()
                        Text("VVC: \(caps?.vvcEnabled == true ? "ON" : "OFF") · SL-HDR/Vivid: \(caps?.patentHdrEnabled == true ? "ON" : "OFF")")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Dolby Vision & Discs").font(.caption.weight(.semibold))
                        Text(caps?.dolbyVisionPolicy ?? "Single-Layer P5 & P8 (P7 FEL UNSPEC63 -> HDR10 Base)")
                            .font(.caption2).foregroundStyle(.secondary)
                        Text(caps?.discPolicy ?? "Unencrypted BDMV/DVD/ISO Only (AACS/BD+/CSS Rejected)")
                            .font(.caption2).foregroundStyle(.secondary)
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Audio & Passthrough (\(caps?.audioSoftwareBedCount ?? 17) SW/Bed)").font(.caption.weight(.semibold))
                        Text(caps?.ac4Policy ?? "HDMI IEC 61937 Passthrough Only (SW Decode Cut)")
                            .font(.caption2).foregroundStyle(.secondary)
                        Text(caps?.spatialObjectsPolicy ?? "5.1/7.1 Bed Decode Locally · 3D Atmos/DTS:X via IEC 61937 Passthrough")
                            .font(.caption2).foregroundStyle(.secondary)
                    }
                    HStack {
                        Text("FFmpeg / libmpv Fallback")
                        Spacer()
                        Text(viewModel.universal.isMpvAvailable ? "Ready" : "Optional")
                            .font(.caption)
                            .foregroundStyle(viewModel.universal.isMpvAvailable ? .green : .secondary)
                    }
                }

                // 13. Private by Design
                Section("Privacy & License") {
                    Label("Private by Design — Zero ads, zero tracking, zero telemetry.", systemImage: "hand.raised.fill")
                        .font(.callout)
                    Text("Ferrite v0.3 · 100% Free & Open Source (MITNC-1.0)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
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
