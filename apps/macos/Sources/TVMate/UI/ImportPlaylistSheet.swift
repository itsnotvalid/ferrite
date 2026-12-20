// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import AppKit
import SwiftUI
import UniformTypeIdentifiers

public struct ImportPlaylistSheet: View {
    @Environment(\.dismiss) private var dismiss
    public let viewModel: AppViewModel

    private enum ImportTab: String, CaseIterable, Identifiable {
        case url = "M3U URL / File"
        case xtream = "Xtream Codes"
        case paste = "Paste M3U / TXT"
        var id: String { rawValue }
    }

    @State private var activeTab: ImportTab = .url
    @State private var playlistName: String = ""

    // M3U URL + optional custom EPG
    @State private var urlInput: String = ""
    @State private var optionalEPGURL: String = ""

    // Xtream Codes credentials
    @State private var xtreamServer: String = ""
    @State private var xtreamUsername: String = ""
    @State private var xtreamPassword: String = ""

    // Raw M3U / TXT paste
    @State private var rawTextInput: String = ""
    @State private var isImporting: Bool = false

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Add IPTV Source")
                .font(.title3.weight(.semibold))

            Picker("Import Mode", selection: $activeTab) {
                ForEach(ImportTab.allCases) { tab in
                    Text(tab.rawValue).tag(tab)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()

            TextField("Source Name (e.g. Living Room IPTV)", text: $playlistName)
                .textFieldStyle(.roundedBorder)

            switch activeTab {
            case .url:
                TextField("Playlist URL (https://example.com/playlist.m3u8)", text: $urlInput)
                    .textFieldStyle(.roundedBorder)

                TextField("Optional XMLTV EPG URL (.xml or .xml.gz)", text: $optionalEPGURL)
                    .textFieldStyle(.roundedBorder)

                Button("Choose Local .m3u / .m3u8 / .txt File…") {
                    pickLocalFile()
                }

            case .xtream:
                TextField("Server URL (e.g. http://panel.example.com:8080)", text: $xtreamServer)
                    .textFieldStyle(.roundedBorder)

                HStack(spacing: 10) {
                    TextField("Username", text: $xtreamUsername)
                        .textFieldStyle(.roundedBorder)
                    SecureField("Password", text: $xtreamPassword)
                        .textFieldStyle(.roundedBorder)
                }

                Text("Automatically imports live categories, dual MPEG-TS + HLS lines, connection limits, catch-up archive rules, and XMLTV guide.")
                    .font(.caption)
                    .foregroundStyle(.secondary)

            case .paste:
                TextEditor(text: $rawTextInput)
                    .font(.system(.caption, design: .monospaced))
                    .frame(minHeight: 160)
                    .overlay(
                        RoundedRectangle(cornerRadius: 6)
                            .strokeBorder(.quaternary, lineWidth: 1)
                    )
            }

            HStack {
                Spacer()
                Button("Cancel") {
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)

                Button(isImporting ? "Importing…" : "Import") {
                    submitImport()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(isImporting || !canSubmit)
            }
        }
        .padding(20)
        .frame(width: 510)
    }

    private var canSubmit: Bool {
        switch activeTab {
        case .url:
            return !urlInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        case .xtream:
            return !xtreamServer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && !xtreamUsername.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && !xtreamPassword.isEmpty
        case .paste:
            return !rawTextInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
    }

    private func submitImport() {
        let trimmedName = playlistName.trimmingCharacters(in: .whitespacesAndNewlines)

        switch activeTab {
        case .url:
            let resolvedName = trimmedName.isEmpty ? "M3U Playlist" : trimmedName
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

        case .paste:
            let resolvedName = trimmedName.isEmpty ? "Custom Playlist" : trimmedName
            viewModel.importFromText(name: resolvedName, rawText: rawTextInput)
            dismiss()
        }
    }

    private func pickLocalFile() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [.m3uPlaylist, .plainText, .item]
        if panel.runModal() == .OK, let fileURL = panel.url {
            if let text = try? String(contentsOf: fileURL, encoding: .utf8)
                ?? (try? String(contentsOf: fileURL, encoding: .isoLatin1))
            {
                let name = playlistName.isEmpty
                    ? fileURL.deletingPathExtension().lastPathComponent
                    : playlistName
                viewModel.importFromText(name: name, rawText: text)
                let extraEPG = optionalEPGURL.trimmingCharacters(in: .whitespacesAndNewlines)
                if !extraEPG.isEmpty {
                    Task { await viewModel.syncEPGURLs([extraEPG]) }
                }
                dismiss()
            }
        }
    }
}
