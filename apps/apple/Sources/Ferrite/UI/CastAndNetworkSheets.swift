// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI

/// Unified AirPlay 2, DLNA / UPnP `AVTransport`, and Google Cast discovery & remote playback sheet.
public struct CastControlSheet: View {
    @Bindable public var viewModel: AppViewModel
    @Environment(\.dismiss) private var dismiss

    @State private var manualName: String = ""
    @State private var manualProtocol: String = "dlna"
    @State private var manualEndpoint: String = ""

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        NavigationStack {
            Form {
                Section("Apple AirPlay 2") {
                    HStack {
                        VStack(alignment: .leading, spacing: 3) {
                            Text("System AirPlay 2 Route")
                                .font(.subheadline.weight(.semibold))
                            Text("Route audio/video directly to Apple TV, HomePod, or AirPlay 2 Smart TVs.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        Spacer()
                        AirPlayRoutePickerButton()
                            .frame(width: 34, height: 34)
                    }
                }

                if viewModel.castSession.active {
                    Section("Active Remote Cast Session") {
                        VStack(alignment: .leading, spacing: 8) {
                            HStack {
                                Label(
                                    viewModel.castSession.deviceName ?? "Remote Receiver",
                                    systemImage: "tv.and.mediabox"
                                )
                                .font(.headline)
                                Spacer()
                                Text((viewModel.castSession.protocolCode ?? "cast").uppercased())
                                    .font(.caption2.bold())
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(Color.accentColor.opacity(0.22), in: Capsule())
                            }
                            if let title = viewModel.castSession.title {
                                Text(title)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            HStack(spacing: 12) {
                                Button(viewModel.castSession.isPlaying ? "Pause" : "Resume") {
                                    viewModel.controlCastSession(
                                        action: viewModel.castSession.isPlaying ? "pause" : "play"
                                    )
                                }
                                Button("Stop Casting", role: .destructive) {
                                    viewModel.controlCastSession(action: "stop")
                                }
                            }
                        }
                    }
                }

                Section {
                    if viewModel.isDiscoveringCast {
                        HStack(spacing: 10) {
                            ProgressView()
                            Text("Scanning LAN (SSDP IPv4/IPv6 + mDNS AirPlay & Google Cast)…")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    } else if viewModel.castDevices.isEmpty {
                        Text("No DLNA, AirPlay, or Chromecast receivers discovered yet.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }

                    ForEach(viewModel.castDevices) { dev in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(dev.name)
                                    .font(.body.weight(.medium))
                                Text("\(dev.protocolName) · \(dev.host):\(dev.port)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            Button("Cast") {
                                viewModel.castCurrentStream(to: dev)
                            }
                            .buttonStyle(.borderedProminent)
                        }
                    }

                    Button {
                        viewModel.refreshCastDevices(discoverOnLan: true)
                    } label: {
                        Label("Rescan Local Network", systemImage: "arrow.clockwise")
                    }
                } header: {
                    Text("DLNA / AirPlay / Google Cast Receivers")
                }

                Section("Add Manual Receiver (Cross-VLAN / Unicast)") {
                    Picker("Protocol", selection: $manualProtocol) {
                        Text("DLNA / UPnP").tag("dlna")
                        Text("AirPlay").tag("airplay")
                        Text("Google Cast").tag("google_cast")
                    }
                    TextField("Friendly Name (e.g. Living Room TV)", text: $manualName)
                    TextField("Host:Port or DLNA desc.xml URL", text: $manualEndpoint)
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        #endif

                    Button("Register Receiver") {
                        viewModel.addManualCastTarget(
                            name: manualName,
                            protocolCode: manualProtocol,
                            endpoint: manualEndpoint
                        )
                        manualName = ""
                        manualEndpoint = ""
                    }
                    .disabled(manualEndpoint.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .navigationTitle("Cast & AirPlay")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .onAppear {
                viewModel.refreshCastDevices(discoverOnLan: true)
            }
        }
        #if os(macOS)
        .frame(minWidth: 500, minHeight: 460)
        #endif
    }
}

/// Dual-Stack IPv4/IPv6, Smart Multi-Route Failover, and HTTP / SOCKS5 / SOCKS5h Proxy Configuration Sheet.
public struct NetworkProxySheet: View {
    @Bindable public var viewModel: AppViewModel
    @Environment(\.dismiss) private var dismiss

    @State private var ipStack: IpStackPreference = .auto
    @State private var smartRouting: Bool = true
    @State private var proxyMode: ProxyModePreference = .off
    @State private var proxyURL: String = ""
    @State private var noProxy: String = ""

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        NavigationStack {
            Form {
                Section("IPv4 / IPv6 Network Stack") {
                    Picker("IP Address Family", selection: $ipStack) {
                        ForEach(IpStackPreference.allCases) { mode in
                            Text(mode.rawValue).tag(mode)
                        }
                    }

                    Toggle("Smart Multi-Route Probing & Auto-Failover", isOn: $smartRouting)
                }

                Section("HTTP / HTTPS / SOCKS5 / SOCKS5h Proxy") {
                    Picker("Proxy Routing Mode", selection: $proxyMode) {
                        ForEach(ProxyModePreference.allCases) { pm in
                            Text(pm.rawValue).tag(pm)
                        }
                    }

                    TextField("Proxy URL (e.g. socks5h://127.0.0.1:1080 or http://host:8080)", text: $proxyURL)
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        #endif

                    TextField("Bypass Hosts (NO_PROXY, comma-separated)", text: $noProxy)
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        #endif
                }
            }
            .navigationTitle("Network, IPv6 & Proxy")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Apply") {
                        viewModel.saveNetworkAndProxySettings(
                            ipStack: ipStack,
                            smartRouting: smartRouting,
                            proxyRouting: proxyMode,
                            proxyURLString: proxyURL,
                            noProxyString: noProxy
                        )
                        dismiss()
                    }
                }
            }
            .onAppear {
                ipStack = viewModel.ipStackPreference
                smartRouting = viewModel.smartRoutingEnabled
                proxyMode = viewModel.proxyMode
                proxyURL = viewModel.proxyURL
                noProxy = viewModel.noProxy
            }
        }
        #if os(macOS)
        .frame(minWidth: 500, minHeight: 380)
        #endif
    }
}
