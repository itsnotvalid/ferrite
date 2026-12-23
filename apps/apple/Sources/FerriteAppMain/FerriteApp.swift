// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

#if canImport(Ferrite)
import Ferrite
#endif
import Foundation
import SwiftUI

@main
struct FerriteApp: App {
    @State private var viewModel: AppViewModel

    init() {
        #if os(macOS)
        let args = CommandLine.arguments
        if args.contains("--mcp-stdio") {
            var port: UInt16 = 9876
            if let idx = args.firstIndex(of: "--mcp-port"),
               idx + 1 < args.count,
               let parsed = UInt16(args[idx + 1])
            {
                port = parsed
            }
            let code = RustCatalogBridge.runMcpStdioProxy(host: "127.0.0.1", port: port)
            exit(code)
        }
        #endif
        _viewModel = State(initialValue: AppViewModel())
    }

    var body: some Scene {
        #if os(macOS)
        WindowGroup("Ferrite") {
            MainWorkspaceView(viewModel: viewModel)
                .frame(minWidth: 960, minHeight: 600)
        }
        .windowStyle(.titleBar)
        .windowToolbarStyle(.unified(showsTitle: false))
        .windowResizability(.contentMinSize)
        .defaultSize(width: 1380, height: 840)
        .commands {
            CommandGroup(replacing: .appSettings) {
                Button("Preferences…") {
                    viewModel.exitVideoFullscreen()
                    viewModel.universal.activeTab = .settings
                }
                .keyboardShortcut(",", modifiers: [.command])
            }

            CommandGroup(after: .newItem) {
                Button("Add IPTV Source…") {
                    viewModel.isShowingImportSheet = true
                }
                .keyboardShortcut("o", modifiers: [.command])
            }

            CommandMenu("Playback") {
                Button(viewModel.player.isPlaying ? "Pause" : "Play") {
                    viewModel.player.togglePlayPause()
                }
                .keyboardShortcut(.space, modifiers: [.option])

                Button("Previous Channel") {
                    viewModel.zapRelative(delta: -1)
                }
                .keyboardShortcut(.upArrow, modifiers: [.option])

                Button("Next Channel") {
                    viewModel.zapRelative(delta: 1)
                }
                .keyboardShortcut(.downArrow, modifiers: [.option])

                if viewModel.player.activeCatchup != nil {
                    Button("Return to Live Broadcast") {
                        viewModel.player.returnToLive()
                    }
                    .keyboardShortcut("l", modifiers: [.command])
                }

                Divider()

                Button(viewModel.isMultiViewEnabled ? "Exit Multi-View Grid" : "Enter Multi-View Grid (4 Streams)") {
                    viewModel.toggleMultiView()
                }
                .keyboardShortcut("m", modifiers: [.command])

                Button("Toggle Programme Guide & Catch-up") {
                    if viewModel.isVideoFullscreen {
                        viewModel.exitVideoFullscreen()
                    }
                    viewModel.isShowingEPGInspector.toggle()
                }
                .keyboardShortcut("g", modifiers: [.command])

                Button("Toggle Picture in Picture") {
                    viewModel.player.togglePiP()
                }
                .keyboardShortcut("p", modifiers: [.command, .shift])

                Button("Toggle Diagnostics HUD") {
                    viewModel.player.showDiagnosticsHUD.toggle()
                }
                .keyboardShortcut("i", modifiers: [.command])

                Button("Skip Backward 10s") {
                    viewModel.primaryPlayer.skip(bySeconds: -10)
                }
                .keyboardShortcut(.leftArrow, modifiers: [.command])

                Button("Skip Forward 10s") {
                    viewModel.primaryPlayer.skip(bySeconds: 10)
                }
                .keyboardShortcut(.rightArrow, modifiers: [.command])

                Button(viewModel.isVideoFullscreen ? "Exit Full Screen" : "Enter Player Full Screen") {
                    viewModel.toggleVideoFullscreen()
                }
                .keyboardShortcut("f", modifiers: [.command, .option])

                if viewModel.isVideoFullscreen {
                    Button("Leave Full Screen") {
                        viewModel.exitVideoFullscreen()
                    }
                    .keyboardShortcut(.escape, modifiers: [])
                }

                Divider()

                Menu("Subtitles & Captions") {
                    Toggle(
                        "Enable Subtitles / Closed Captions",
                        isOn: Binding(
                            get: { viewModel.player.subtitlesEnabled },
                            set: { viewModel.player.setSubtitlesEnabled($0, persistIn: viewModel.catalog) }
                        )
                    )
                    if !viewModel.player.availableSubtitleTracks.isEmpty {
                        Divider()
                        ForEach(viewModel.player.availableSubtitleTracks) { sub in
                            Button {
                                viewModel.player.selectSubtitleTrack(sub.index, persistIn: viewModel.catalog)
                            } label: {
                                if viewModel.player.subtitlesEnabled && sub.index == viewModel.player.selectedSubtitleTrackIndex {
                                    Text("✓ \(sub.displayTitle)")
                                } else {
                                    Text(sub.displayTitle)
                                }
                            }
                        }
                    }
                    Divider()
                    Button("Subtitle Delay −250 ms (\(viewModel.player.subtitleDelayMs) ms)") {
                        viewModel.player.adjustSubtitleDelay(deltaMs: -250, persistIn: viewModel.catalog)
                    }
                    Button("Subtitle Delay +250 ms") {
                        viewModel.player.adjustSubtitleDelay(deltaMs: 250, persistIn: viewModel.catalog)
                    }
                    Button("Reset Subtitle Delay") {
                        viewModel.player.adjustSubtitleDelay(deltaMs: 0, reset: true, persistIn: viewModel.catalog)
                    }
                }

                if !viewModel.player.availableAudioTracks.isEmpty {
                    Menu("Audio Track") {
                        ForEach(viewModel.player.availableAudioTracks) { track in
                            Button {
                                viewModel.player.selectAudioTrack(track.index)
                            } label: {
                                if track.index == viewModel.player.selectedAudioTrackIndex {
                                    Text("✓ \(track.displayTitle)")
                                } else {
                                    Text(track.displayTitle)
                                }
                            }
                        }
                    }
                }

                Divider()

                Button("Cast / AirPlay / DLNA / Google Cast…") {
                    viewModel.isShowingCastSheet = true
                }
                .keyboardShortcut("k", modifiers: [.command])
            }

            CommandMenu("Preferences") {
                Button("Open Preferences…") {
                    viewModel.universal.activeTab = .settings
                }

                Divider()

                Menu("Video Decoder (HW / SW)") {
                    ForEach(DecodeModePreference.allCases) { dec in
                        Button {
                            viewModel.player.setDecodePreference(dec, persistIn: viewModel.catalog)
                        } label: {
                            if dec == viewModel.player.decodePreference {
                                Text("✓ \(dec.rawValue)")
                            } else {
                                Text(dec.rawValue)
                            }
                        }
                    }
                }

                Menu("M3U8 / HLS Resolution") {
                    Button {
                        viewModel.player.setHlsMaxHeight(0, persistIn: viewModel.catalog)
                    } label: {
                        Text(viewModel.player.hlsMaxHeight <= 0 ? "✓ Auto (Default)" : "Auto (Default)")
                    }
                    Divider()
                    ForEach([2160, 1440, 1080, 720, 480, 360], id: \.self) { h in
                        Button {
                            viewModel.player.setHlsMaxHeight(h, persistIn: viewModel.catalog)
                        } label: {
                            Text(viewModel.player.hlsMaxHeight == h ? "✓ \(h)p" : "\(h)p")
                        }
                    }
                }

                Menu("HDR & Dynamic Range") {
                    ForEach(HdrModePreference.allCases) { hdrPref in
                        Button {
                            viewModel.player.setHdrPreference(hdrPref, persistIn: viewModel.catalog)
                        } label: {
                            if hdrPref == viewModel.player.hdrPreference {
                                Text("✓ \(hdrPref.rawValue)")
                            } else {
                                Text(hdrPref.rawValue)
                            }
                        }
                    }
                }

                Toggle(
                    "Off-Screen Background Playback",
                    isOn: Binding(
                        get: { viewModel.primaryPlayer.backgroundPlayOffscreen },
                        set: { viewModel.primaryPlayer.setBackgroundPlayOffscreen($0, persistIn: viewModel.catalog) }
                    )
                )

                Divider()

                Button("Network, IPv6, Smart Routing & Proxy…") {
                    viewModel.isShowingNetworkSheet = true
                }
                .keyboardShortcut(",", modifiers: [.command, .shift])

                Divider()

                Menu("MCP Server & Auth") {
                    Toggle(
                        "Enable MCP Server (:\(viewModel.mcpPort))",
                        isOn: Binding(
                            get: { viewModel.isMcpEnabled },
                            set: { viewModel.setMcpEnabled($0) }
                        )
                    )
                    .keyboardShortcut("m", modifiers: [.command, .shift])

                    Toggle(
                        "Require Bearer Token Auth",
                        isOn: Binding(
                            get: { viewModel.mcpAuthEnabled || viewModel.mcpAllowLan },
                            set: { viewModel.setMcpAuthEnabled($0) }
                        )
                    )
                    .disabled(viewModel.mcpAllowLan)

                    Toggle(
                        "Allow LAN Connections (Auth Required)",
                        isOn: Binding(
                            get: { viewModel.mcpAllowLan },
                            set: { viewModel.setMcpAllowLan($0) }
                        )
                    )

                    Divider()

                    Text(
                        viewModel.isMcpEnabled
                            ? "Active: \(viewModel.mcpEndpointURL)"
                            : "Status: Stopped (port \(viewModel.mcpPort))"
                    )

                    Button("Copy MCP Endpoint URL") {
                        viewModel.copyMcpEndpointToPasteboard()
                    }
                    .disabled(!viewModel.isMcpEnabled)

                    Button("Copy MCP Bearer Token") {
                        viewModel.copyMcpTokenToPasteboard()
                    }
                    .disabled(viewModel.mcpAuthToken.isEmpty)

                    Button("Regenerate MCP Bearer Token") {
                        viewModel.regenerateMcpAuthToken()
                    }
                }
            }
        }
        #elseif os(tvOS)
        WindowGroup {
            TvOSLivingRoomView(viewModel: viewModel)
        }
        #else
        WindowGroup {
            MainWorkspaceView(viewModel: viewModel)
        }
        #endif
    }
}
