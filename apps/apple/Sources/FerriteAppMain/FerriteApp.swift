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
                .frame(minWidth: 1040, minHeight: 620)
        }
        .commands {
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
                .keyboardShortcut(.space, modifiers: [])

                Button("Previous Channel") {
                    viewModel.zapRelative(delta: -1)
                }
                .keyboardShortcut(.upArrow, modifiers: [])

                Button("Next Channel") {
                    viewModel.zapRelative(delta: 1)
                }
                .keyboardShortcut(.downArrow, modifiers: [])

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

                Divider()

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
            }

            CommandMenu("MCP Server") {
                Toggle(
                    "Enable MCP Server",
                    isOn: Binding(
                        get: { viewModel.isMcpEnabled },
                        set: { viewModel.setMcpEnabled($0) }
                    )
                )
                .keyboardShortcut("m", modifiers: [.command, .shift])

                Toggle(
                    "Allow LAN Connections",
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
