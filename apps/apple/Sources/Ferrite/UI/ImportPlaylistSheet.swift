// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI
import UniformTypeIdentifiers

#if os(macOS)
import AppKit
#endif

public struct ImportPlaylistSheet: View {
    @Environment(\.dismiss) private var dismiss
    public let viewModel: AppViewModel

    private enum ImportTab: String, CaseIterable, Identifiable {
        case url = "M3U / M3U8 URL"
        case xtream = "Xtream Codes"
        #if !os(tvOS)
        case paste = "Paste Text"
        #endif
        case lan = "LAN Web Drop"
        var id: String { rawValue }
    }

    @State private var activeTab: ImportTab = .url
    @State private var playlistName: String = ""

    @State private var urlInput: String = ""
    @State private var optionalEPGURL: String = ""

    @State private var xtreamServer: String = ""
    @State private var xtreamUsername: String = ""
    @State private var xtreamPassword: String = ""

    @State private var rawTextInput: String = ""
    @State private var isImporting: Bool = false
    @State private var isShowingFileImporter: Bool = false
    @State private var lanServer = LanRemoteImportServer()

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public static var m3u8AllowedContentTypes: [UTType] {
        var types: [UTType] = [.m3uPlaylist, .plainText, .data]
        for ext in ["m3u8", "m3u", "txt", "pls"] {
            if let ut = UTType(filenameExtension: ext), !types.contains(ut) {
                types.insert(ut, at: 0)
            }
        }
        return types
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Add IPTV / M3U8 Source")
                .font(.title3.weight(.semibold))

            Picker("Import Mode", selection: $activeTab) {
                ForEach(ImportTab.allCases) { tab in
                    Text(tab.rawValue).tag(tab)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()

            if activeTab != .lan {
                TextField("Source Name (e.g. Living Room M3U8)", text: $playlistName)
                    .ferriteRoundedTextField()
            }

            switch activeTab {
            case .url:
                TextField("Playlist URL (https://example.com/playlist.m3u8)", text: $urlInput)
                    .ferriteRoundedTextField()

                TextField("Optional XMLTV EPG URL (.xml or .xml.gz)", text: $optionalEPGURL)
                    .ferriteRoundedTextField()

                #if os(macOS)
                Button {
                    pickLocalFileMacOS()
                } label: {
                    Label("Choose Local .m3u8 / .m3u / .txt File…", systemImage: "doc.badge.plus")
                }
                #elseif os(iOS)
                Button {
                    isShowingFileImporter = true
                } label: {
                    Label("Import .m3u8 / .m3u / .txt from Files…", systemImage: "doc.badge.plus")
                }
                #endif

            case .xtream:
                TextField("Server URL (e.g. http://panel.example.com:8080)", text: $xtreamServer)
                    .ferriteRoundedTextField()

                HStack(spacing: 10) {
                    TextField("Username", text: $xtreamUsername)
                        .ferriteRoundedTextField()
                    SecureField("Password", text: $xtreamPassword)
                        .ferriteRoundedTextField()
                }

                Text("Automatically imports live categories, dual MPEG-TS + HLS (.m3u8) lines, connection limits, catch-up archive rules, and XMLTV guide.")
                    .font(.caption)
                    .foregroundStyle(.secondary)

            #if !os(tvOS)
            case .paste:
                TextEditor(text: $rawTextInput)
                    .font(.system(.caption, design: .monospaced))
                    .frame(minHeight: 150)
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .strokeBorder(.quaternary, lineWidth: 1)
                    )
            #endif

            case .lan:
                VStack(alignment: .leading, spacing: 10) {
                    Text("Send M3U8 Playlists from Phone or Computer")
                        .font(.headline)
                    Text("Open this address in Safari or Chrome on any device connected to the same Wi-Fi network:")
                        .font(.caption)
                        .foregroundStyle(.secondary)

                    if let url = lanServer.listeningURL {
                        Text(url)
                            .font(.system(.title3, design: .monospaced).weight(.bold))
                            .foregroundStyle(Color.accentColor)
                            .padding(10)
                            .background(.quaternary, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                    } else {
                        Text("Starting LAN web receiver…")
                            .font(.caption)
                    }

                    if let status = lanServer.lastSubmissionStatus {
                        Text(status)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.green)
                    }
                }
                .onAppear {
                    lanServer.attach(viewModel: viewModel)
                    lanServer.start()
                }
            }

            HStack {
                Spacer()
                Button("Close") {
                    lanServer.stop()
                    dismiss()
                }
                #if !os(tvOS)
                .keyboardShortcut(.cancelAction)
                #endif

                if activeTab != .lan {
                    Button(isImporting ? "Importing…" : "Import") {
                        submitImport()
                    }
                    #if !os(tvOS)
                    .keyboardShortcut(.defaultAction)
                    #endif
                    .buttonStyle(.borderedProminent)
                    .disabled(isImporting || !canSubmit)
                }
            }
        }
        .padding(22)
        #if os(macOS)
        .frame(width: 540)
        #endif
        #if os(iOS)
        .fileImporter(
            isPresented: $isShowingFileImporter,
            allowedContentTypes: Self.m3u8AllowedContentTypes,
            allowsMultipleSelection: false
        ) { result in
            if case .success(let urls) = result, let fileURL = urls.first {
                let accessed = fileURL.startAccessingSecurityScopedResource()
                defer {
                    if accessed { fileURL.stopAccessingSecurityScopedResource() }
                }
                importLocalFileURL(fileURL)
            }
        }
        #endif
        .onDisappear {
            lanServer.stop()
        }
    }

    private var canSubmit: Bool {
        switch activeTab {
        case .url:
            return !urlInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        case .xtream:
            return !xtreamServer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && !xtreamUsername.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && !xtreamPassword.isEmpty
        #if !os(tvOS)
        case .paste:
            return !rawTextInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        #endif
        case .lan:
            return false
        }
    }

    private func submitImport() {
        let trimmedName = playlistName.trimmingCharacters(in: .whitespacesAndNewlines)

        switch activeTab {
        case .url:
            let resolvedName = trimmedName.isEmpty ? "M3U8 Playlist" : trimmedName
            let extraEPG = optionalEPGURL.trimmingCharacters(in: .whitespacesAndNewlines)
            isImporting = true
            Task {
                await viewModel.importFromURL(name: resolvedName, urlString: urlInput)
                if !extraEPG.isEmpty {
                    await viewModel.syncEPGURLs([extraEPG])
                }
                isImporting = false
                dismiss()
            }

        case .xtream:
            let resolvedName = trimmedName.isEmpty ? "Xtream IPTV" : trimmedName
            isImporting = true
            Task {
                await viewModel.importFromXtream(
                    name: resolvedName,
                    serverURL: xtreamServer,
                    username: xtreamUsername,
                    password: xtreamPassword
                )
                isImporting = false
                dismiss()
            }

        #if !os(tvOS)
        case .paste:
            let resolvedName = trimmedName.isEmpty ? "Custom Playlist" : trimmedName
            viewModel.importFromText(name: resolvedName, rawText: rawTextInput)
            dismiss()
        #endif

        case .lan:
            break
        }
    }

    private func importLocalFileURL(_ fileURL: URL) {
        guard let data = try? Data(contentsOf: fileURL),
              let text = String(data: data, encoding: .utf8) ?? String(data: data, encoding: .isoLatin1)
        else { return }
        let name = playlistName.isEmpty
            ? fileURL.deletingPathExtension().lastPathComponent
            : playlistName
        // If this is a single HLS Media/Master stream manifest (#EXT-X-TARGETDURATION or #EXT-X-STREAM-INF),
        // play it directly in the dedicated Video tab; otherwise import the channel lineup into Live TV!
        if text.contains("#EXT-X-TARGETDURATION") || text.contains("#EXT-X-STREAM-INF") {
            viewModel.playDirectVideoStream(url: fileURL.path, title: name)
        } else {
            viewModel.importFromText(name: name, rawText: text)
            let extraEPG = optionalEPGURL.trimmingCharacters(in: .whitespacesAndNewlines)
            if !extraEPG.isEmpty {
                Task { await viewModel.syncEPGURLs([extraEPG]) }
            }
        }
        dismiss()
    }

    #if os(macOS)
    private func pickLocalFileMacOS() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.allowedContentTypes = Self.m3u8AllowedContentTypes
        if panel.runModal() == .OK, let fileURL = panel.url {
            importLocalFileURL(fileURL)
        }
    }
    #endif
}
