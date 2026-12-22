// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI
#if os(macOS)
import AppKit
#endif
#if os(iOS) || os(macOS)
import UniformTypeIdentifiers
#endif

/// Universal Media Library Hub (Apple Liquid Glass HIG):
/// - Opens videos in the dedicated **Video** tab (never hijacks Live TV) with full VOD scrubbing & resume
/// - Full Delete options: single-item delete (context menu, card menu, & detail sheet) + Clear Library / Clear Share
/// - M3U8 Streams filter & `.m3u8` / `.m3u` local file importer support
public struct MediaLibraryView: View {
    @Bindable public var viewModel: AppViewModel
    @State private var selectedFilter: LibraryFilter = .all
    @State private var selectedItem: MediaItemRecord?
    @State private var itemPendingDelete: MediaItemRecord?
    @State private var showClearLibraryAlert = false
    @State private var showNewCollectionSheet = false
    @State private var newCollectionName = ""
    @State private var newCollectionShuffle = false
    @State private var newCollectionLoop = "off"
    @State private var openSubsQuery = ""
    @State private var showOpenSubsSheet = false
    @State private var importedNotice: String?
    #if os(iOS)
    @State private var showIOSMediaImporter = false
    #endif

    private enum LibraryFilter: String, CaseIterable, Identifiable {
        case all = "All"
        case movies = "Movies"
        case shows = "TV Shows"
        case m3u8 = "M3U8 Streams"
        case collections = "Collections"
        case favorites = "Favorites"
        var id: String { rawValue }

        var icon: String {
            switch self {
            case .all: return "square.grid.2x2"
            case .movies: return "film"
            case .shows: return "tv"
            case .m3u8: return "waveform.badge.magnifyingglass"
            case .collections: return "rectangle.stack"
            case .favorites: return "star.fill"
            }
        }
    }

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    private static func isM3u8Item(_ item: MediaItemRecord) -> Bool {
        if let ext = item.containerExt?.lowercased(), ext == "m3u8" || ext == "m3u" {
            return true
        }
        let lower = item.streamUrl.lowercased()
        return lower.contains(".m3u8") || lower.hasSuffix(".m3u") || lower.contains("format=m3u8")
    }

    private var filteredItems: [MediaItemRecord] {
        let base = viewModel.universal.mediaItems
        switch selectedFilter {
        case .all: return base
        case .movies: return base.filter { $0.mediaKind == "movie" }
        case .shows: return base.filter { $0.mediaKind == "episode" }
        case .m3u8: return base.filter { Self.isM3u8Item($0) }
        case .favorites: return base.filter { $0.isFavorite }
        case .collections: return base
        }
    }

    public var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    // Liquid Glass Filter Strip (including M3U8 Streams filter)
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            ForEach(LibraryFilter.allCases) { f in
                                LiquidGlassChip(
                                    title: f.rawValue,
                                    systemImage: f.icon,
                                    isSelected: selectedFilter == f,
                                    accent: viewModel.universal.accentPalette.color
                                ) {
                                    selectedFilter = f
                                }
                            }
                        }
                        .padding(.horizontal)
                    }

                    if let importedNotice {
                        Label(importedNotice, systemImage: "checkmark.circle.fill")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(.green)
                            .padding(.horizontal)
                    }

                    if !viewModel.universal.continueWatching.isEmpty && selectedFilter == .all {
                        sectionHeader("Continue Watching", icon: "play.circle.fill")
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 14) {
                                ForEach(viewModel.universal.continueWatching) { item in
                                    posterCard(item, width: 170)
                                }
                            }
                            .padding(.horizontal)
                        }
                    }

                    if selectedFilter == .collections {
                        HStack {
                            sectionHeader("Collections & Playlists", icon: "square.stack.fill")
                            Spacer()
                            Button {
                                showNewCollectionSheet = true
                            } label: {
                                Label("New Playlist", systemImage: "plus")
                            }
                            .buttonStyle(.borderedProminent)
                            .padding(.trailing)
                        }

                        if viewModel.universal.collections.isEmpty {
                            ContentUnavailableView(
                                "No Collections Yet",
                                systemImage: "rectangle.stack.badge.plus",
                                description: Text("Create playlists of movies, TV shows, M3U8 streams, and live channels with Shuffle & Loop.")
                            )
                        } else {
                            LazyVStack(spacing: 10) {
                                ForEach(viewModel.universal.collections) { col in
                                    collectionRow(col)
                                }
                            }
                            .padding(.horizontal)
                        }
                    } else if filteredItems.isEmpty {
                        ContentUnavailableView(
                            selectedFilter == .m3u8 ? "No M3U8 Streams in Library" : "Your Media Library Is Empty",
                            systemImage: selectedFilter == .m3u8 ? "waveform.badge.magnifyingglass" : "film.stack",
                            description: Text("Add local videos, .m3u8 streams, NAS/SMB/WebDAV shares, Plex, Jellyfin, Emby, or cloud drives in Files & Shares — or drag & drop a file here.")
                        )
                        .padding(.top, 40)
                    } else {
                        HStack {
                            sectionHeader(selectedFilter == .all ? "Library (\(filteredItems.count))" : "\(selectedFilter.rawValue) (\(filteredItems.count))", icon: "film")
                            Spacer()
                            if !viewModel.universal.mediaItems.isEmpty {
                                Button(role: .destructive) {
                                    showClearLibraryAlert = true
                                } label: {
                                    Label("Clear Library…", systemImage: "trash")
                                        .font(.caption.weight(.medium))
                                }
                                .ferriteBorderlessButton()
                                .padding(.trailing)
                            }
                        }
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 158, maximum: 215), spacing: 16)], spacing: 18) {
                            ForEach(filteredItems) { item in
                                posterCard(item, width: 166)
                            }
                        }
                        .padding(.horizontal)
                    }
                }
                .padding(.vertical)
            }
            .navigationTitle("Media Library")
            .searchable(text: $viewModel.universal.librarySearchQuery, prompt: "Search movies, shows, .m3u8, genres...")
            .onChange(of: viewModel.universal.librarySearchQuery) { _, _ in
                viewModel.universal.reloadAll(catalog: viewModel.catalog)
            }
            .toolbar {
                ToolbarItemGroup(placement: .automatic) {
                    Button {
                        addLocalFileOrFolder()
                    } label: {
                        Label("Add Media / M3U8", systemImage: "plus.circle")
                    }

                    Button {
                        viewModel.universal.reloadAll(catalog: viewModel.catalog)
                    } label: {
                        Label("Refresh", systemImage: "arrow.clockwise")
                    }

                    if !viewModel.universal.mediaItems.isEmpty {
                        Button(role: .destructive) {
                            showClearLibraryAlert = true
                        } label: {
                            Label("Clear Library", systemImage: "trash")
                        }
                    }
                }
            }
            #if os(macOS)
            .onDrop(of: [.fileURL], isTargeted: nil) { providers in
                for p in providers {
                    _ = p.loadObject(ofClass: URL.self) { url, _ in
                        guard let url else { return }
                        Task { @MainActor in
                            if (try? viewModel.catalog?.importLocalMediaPath(url.path)) != nil {
                                importedNotice = "Added \(url.lastPathComponent)"
                                viewModel.universal.reloadAll(catalog: viewModel.catalog)
                            }
                        }
                    }
                }
                return true
            }
            #endif
            #if os(iOS)
            .fileImporter(
                isPresented: $showIOSMediaImporter,
                allowedContentTypes: VideoPlayerTabView.supportedVideoAndM3U8Types,
                allowsMultipleSelection: true
            ) { result in
                if case .success(let urls) = result {
                    for u in urls {
                        let ok = u.startAccessingSecurityScopedResource()
                        defer { if ok { u.stopAccessingSecurityScopedResource() } }
                        _ = try? viewModel.catalog?.importLocalMediaPath(u.path)
                    }
                    importedNotice = "Imported \(urls.count) item(s)"
                    viewModel.universal.reloadAll(catalog: viewModel.catalog)
                }
            }
            #endif
            .sheet(item: $selectedItem) { item in
                mediaDetailSheet(item)
            }
            .sheet(isPresented: $showNewCollectionSheet) {
                newCollectionSheet
            }
            .sheet(isPresented: $showOpenSubsSheet) {
                openSubtitlesSheet
            }
            .alert(
                "Delete from Library?",
                isPresented: Binding(
                    get: { itemPendingDelete != nil },
                    set: { if !$0 { itemPendingDelete = nil } }
                ),
                presenting: itemPendingDelete
            ) { item in
                Button("Delete", role: .destructive) {
                    if selectedItem?.id == item.id {
                        selectedItem = nil
                    }
                    viewModel.deleteLibraryItem(item)
                    importedNotice = "Deleted '\(item.cleanTitle)' from Library"
                    itemPendingDelete = nil
                }
                Button("Cancel", role: .cancel) {
                    itemPendingDelete = nil
                }
            } message: { item in
                Text("Remove '\(item.cleanTitle)' from your Ferrite Library? Your original media file on disk or network share is untouched.")
            }
            .alert("Clear Entire Library?", isPresented: $showClearLibraryAlert) {
                Button("Clear All Items", role: .destructive) {
                    viewModel.clearLibraryItems(shareId: nil)
                    importedNotice = "Cleared all indexed items from Library"
                }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Remove all \(viewModel.universal.mediaItems.count) indexed media entries from Ferrite? Connected shares and files on disk are preserved.")
            }
        }
        .onAppear {
            viewModel.universal.reloadAll(catalog: viewModel.catalog)
        }
    }

    private func sectionHeader(_ title: String, icon: String) -> some View {
        Label(title, systemImage: icon)
            .font(.headline)
            .padding(.horizontal)
    }

    private func posterCard(_ item: MediaItemRecord, width: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            ZStack(alignment: .bottomLeading) {
                Button {
                    selectedItem = item
                } label: {
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .fill(Color.secondary.opacity(0.14))
                        .frame(width: width, height: width * 1.42)
                        .overlay {
                            if let p = item.posterUrl, let u = URL(string: p) {
                                AsyncImage(url: u) { img in
                                    img.resizable().scaledToFill()
                                } placeholder: {
                                    Image(systemName: "film").font(.largeTitle).foregroundStyle(.secondary)
                                }
                                .frame(width: width, height: width * 1.42)
                                .clipped()
                            } else {
                                Image(systemName: Self.isM3u8Item(item) ? "sparkles.tv" : (item.mediaKind == "episode" ? "tv" : "film"))
                                    .font(.system(size: 36))
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .strokeBorder(Color.white.opacity(0.16), lineWidth: 0.8)
                        )
                }
                .buttonStyle(.plain)

                HStack(spacing: 4) {
                    if Self.isM3u8Item(item) {
                        badge("M3U8", color: .teal)
                    }
                    if let res = item.resolutionTag {
                        badge(res, color: .blue)
                    }
                    if let hdr = item.hdrTag {
                        badge(hdr, color: .orange)
                    }
                }
                .padding(7)

                // Top-right Quick Play & Delete Action Overlay
                VStack {
                    HStack(spacing: 5) {
                        if item.isWatched {
                            Image(systemName: "checkmark.circle.fill")
                                .foregroundStyle(.green)
                                .padding(6)
                        }
                        Spacer()
                        Button {
                            itemPendingDelete = item
                        } label: {
                            Image(systemName: "trash")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(.white)
                                .padding(6)
                                .background(Color.black.opacity(0.55), in: Circle())
                        }
                        .buttonStyle(.plain)
                        .help("Delete from Library")
                        .padding(6)
                    }
                    Spacer()
                }
            }

            if item.progressFraction > 0.01 && !item.isWatched {
                ProgressView(value: item.progressFraction)
                    .tint(viewModel.universal.accentPalette.color)
                    .frame(width: width)
            }

            HStack(spacing: 4) {
                Text(item.cleanTitle)
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)
                Spacer(minLength: 2)
                Button {
                    viewModel.playLibraryItem(item, resume: true)
                } label: {
                    Image(systemName: "play.circle.fill")
                        .foregroundStyle(viewModel.universal.accentPalette.color)
                }
                .buttonStyle(.plain)
                .help("Play in Video Tab")
            }
            .frame(width: width)

            HStack(spacing: 4) {
                if let y = item.year {
                    Text(String(y)).font(.caption2).foregroundStyle(.secondary)
                }
                if let aud = item.audioTag {
                    Text(aud).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                }
            }
        }
        #if !os(tvOS)
        .contextMenu {
            Button {
                viewModel.playLibraryItem(item, resume: true)
            } label: {
                Label(item.positionMs > 1000 && !item.isWatched ? "Resume in Video Tab" : "Play in Video Tab", systemImage: "play.fill")
            }
            if item.positionMs > 1000 {
                Button {
                    viewModel.playLibraryItem(item, resume: false)
                } label: {
                    Label("Play from Beginning", systemImage: "backward.end.fill")
                }
            }
            Button {
                selectedItem = item
            } label: {
                Label("Details & Subtitles…", systemImage: "info.circle")
            }
            Button {
                viewModel.catalog?.setMediaFavorite(itemId: item.id, isFavorite: !item.isFavorite)
                viewModel.universal.reloadAll(catalog: viewModel.catalog)
            } label: {
                Label(item.isFavorite ? "Remove Favorite" : "Add to Favorites", systemImage: item.isFavorite ? "star.slash" : "star")
            }
            Divider()
            Button(role: .destructive) {
                itemPendingDelete = item
            } label: {
                Label("Delete from Library", systemImage: "trash")
            }
        }
        #endif
    }

    private func badge(_ text: String, color: Color) -> some View {
        Text(text)
            .font(.system(size: 8.5, weight: .bold))
            .foregroundStyle(.white)
            .padding(.horizontal, 5)
            .padding(.vertical, 2)
            .background(color.opacity(0.88), in: RoundedRectangle(cornerRadius: 5, style: .continuous))
    }

    private func collectionRow(_ col: CollectionRecord) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 3) {
                Text(col.name).font(.headline)
                Text("\(col.itemCount) item(s) · Loop: \(col.loopMode.uppercased()) · Shuffle: \(col.shuffleEnabled ? "ON" : "OFF")")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            Button {
                _ = try? viewModel.catalog?.upsertCollection(
                    id: col.id, name: col.name, kind: col.kind,
                    shuffleEnabled: !col.shuffleEnabled, loopMode: col.loopMode
                )
                viewModel.universal.reloadAll(catalog: viewModel.catalog)
            } label: {
                Image(systemName: "shuffle")
            }
            .buttonStyle(.bordered)
            .tint(col.shuffleEnabled ? .accentColor : .secondary)

            Button {
                let nextLoop = col.loopMode == "off" ? "all" : (col.loopMode == "all" ? "one" : "off")
                _ = try? viewModel.catalog?.upsertCollection(
                    id: col.id, name: col.name, kind: col.kind,
                    shuffleEnabled: col.shuffleEnabled, loopMode: nextLoop
                )
                viewModel.universal.reloadAll(catalog: viewModel.catalog)
            } label: {
                Image(systemName: col.loopMode == "one" ? "repeat.1" : "repeat")
            }
            .buttonStyle(.bordered)
            .tint(col.loopMode == "off" ? .secondary : .accentColor)

            Button(role: .destructive) {
                viewModel.catalog?.deleteCollection(id: col.id)
                viewModel.universal.reloadAll(catalog: viewModel.catalog)
            } label: {
                Image(systemName: "trash")
            }
            .buttonStyle(.bordered)
        }
        .padding(14)
        .liquidGlassCard(cornerRadius: 16)
    }

    private func mediaDetailSheet(_ item: MediaItemRecord) -> some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    Text(item.title).font(.title2.bold())
                    HStack(spacing: 8) {
                        if Self.isM3u8Item(item) { badge("M3U8", color: .teal) }
                        if let y = item.year { badge(String(y), color: .gray) }
                        if let r = item.resolutionTag { badge(r, color: .blue) }
                        if let h = item.hdrTag { badge(h, color: .orange) }
                        if let a = item.audioTag { badge(a, color: .purple) }
                        if let cr = item.contentRating { badge(cr, color: .red) }
                    }
                    if let ov = item.overview, !ov.isEmpty {
                        Text(ov).font(.body).foregroundStyle(.secondary)
                    } else {
                        Text("Tap 'Fetch Metadata' to automatically download poster art, synopsis, and an HD video trailer.")
                            .font(.callout).foregroundStyle(.secondary)
                    }

                    HStack(spacing: 10) {
                        Button {
                            viewModel.playLibraryItem(item, resume: true)
                            selectedItem = nil
                        } label: {
                            Label(item.positionMs > 1000 && !item.isWatched ? "Resume in Video Tab" : "Play in Video Tab", systemImage: "play.fill")
                        }
                        .buttonStyle(.borderedProminent)

                        if item.positionMs > 1000 && !item.isWatched {
                            Button {
                                viewModel.playLibraryItem(item, resume: false)
                                selectedItem = nil
                            } label: {
                                Label("From Start", systemImage: "backward.end.fill")
                            }
                            .buttonStyle(.bordered)
                        }

                        if let trailer = item.trailerUrl, !trailer.isEmpty {
                            Button {
                                viewModel.playDirectVideoStream(url: trailer, title: "\(item.cleanTitle) — Trailer")
                                selectedItem = nil
                            } label: {
                                Label("Watch Trailer", systemImage: "film.fill")
                            }
                            .buttonStyle(.bordered)
                        }

                        Button {
                            let cat = viewModel.catalog
                            let itemId = item.id
                            Task.detached {
                                _ = try? cat?.enrichMediaItem(id: itemId)
                                await MainActor.run {
                                    viewModel.universal.reloadAll(catalog: viewModel.catalog)
                                }
                            }
                        } label: {
                            Label("Fetch Metadata", systemImage: "sparkles")
                        }
                        .buttonStyle(.bordered)
                    }

                    HStack(spacing: 10) {
                        Button {
                            openSubsQuery = item.cleanTitle
                            showOpenSubsSheet = true
                        } label: {
                            Label("OpenSubtitles", systemImage: "captions.bubble")
                        }
                        .buttonStyle(.bordered)

                        Button {
                            viewModel.catalog?.setMediaFavorite(itemId: item.id, isFavorite: !item.isFavorite)
                            viewModel.universal.reloadAll(catalog: viewModel.catalog)
                        } label: {
                            Label(item.isFavorite ? "Favorited" : "Favorite", systemImage: item.isFavorite ? "star.fill" : "star")
                        }
                        .buttonStyle(.bordered)

                        Button {
                            viewModel.catalog?.updateMediaProgress(itemId: item.id, positionMs: item.durationMs, durationMs: item.durationMs, markWatched: !item.isWatched)
                            viewModel.universal.reloadAll(catalog: viewModel.catalog)
                        } label: {
                            Label(item.isWatched ? "Unwatched" : "Mark Watched", systemImage: "checkmark")
                        }
                        .buttonStyle(.bordered)

                        Spacer()

                        Button(role: .destructive) {
                            itemPendingDelete = item
                        } label: {
                            Label("Delete from Library", systemImage: "trash")
                        }
                        .buttonStyle(.bordered)
                    }
                }
                .padding()
            }
            .navigationTitle("Details")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { selectedItem = nil }
                }
            }
        }
        .frame(minWidth: 500, minHeight: 340)
    }

    private var newCollectionSheet: some View {
        NavigationStack {
            Form {
                TextField("Collection / Playlist Name", text: $newCollectionName)
                Toggle("Shuffle Playback", isOn: $newCollectionShuffle)
                Picker("Loop Mode", selection: $newCollectionLoop) {
                    Text("Off").tag("off")
                    Text("Loop All").tag("all")
                    Text("Loop One").tag("one")
                }
            }
            .navigationTitle("New Collection")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { showNewCollectionSheet = false }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        let name = newCollectionName.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !name.isEmpty else { return }
                        _ = try? viewModel.catalog?.upsertCollection(
                            name: name, kind: "playlist",
                            shuffleEnabled: newCollectionShuffle, loopMode: newCollectionLoop
                        )
                        newCollectionName = ""
                        viewModel.universal.reloadAll(catalog: viewModel.catalog)
                        showNewCollectionSheet = false
                    }
                }
            }
        }
        .frame(minWidth: 360, minHeight: 240)
    }

    private var openSubtitlesSheet: some View {
        NavigationStack {
            VStack(spacing: 12) {
                HStack {
                    #if !os(tvOS)
                    TextField("Search movie or TV episode...", text: $openSubsQuery)
                        .textFieldStyle(.roundedBorder)
                    #else
                    TextField("Search movie or TV episode...", text: $openSubsQuery)
                    #endif
                    Button("Search") {
                        let cat = viewModel.catalog
                        let query = openSubsQuery
                        Task.detached {
                            let res = (try? cat?.searchOpenSubtitles(query: query)) ?? []
                            await MainActor.run { viewModel.universal.subtitleCandidates = res }
                        }
                    }
                    .buttonStyle(.borderedProminent)
                }
                .padding(.horizontal)

                List(viewModel.universal.subtitleCandidates) { cand in
                    HStack {
                        VStack(alignment: .leading) {
                            Text(cand.release).font(.subheadline.weight(.medium)).lineLimit(1)
                            Text("\(cand.language.uppercased()) · \(cand.format.uppercased()) · \(cand.provider)")
                                .font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button("Use") {
                            let cat = viewModel.catalog
                            let candId = cand.id
                            let candRelease = cand.release
                            let candLang = cand.language
                            Task.detached {
                                if let srt = cat?.downloadOpenSubtitlesText(idOrUrl: candId) {
                                    await MainActor.run {
                                        viewModel.primaryPlayer.loadExternalSubtitleText(srt, label: candRelease, language: candLang)
                                        viewModel.universal.statusToast = "Loaded subtitle: \(candRelease)"
                                        showOpenSubsSheet = false
                                    }
                                }
                            }
                        }
                        .buttonStyle(.bordered)
                    }
                }
            }
            .padding(.top)
            .navigationTitle("OpenSubtitles One-Tap")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { showOpenSubsSheet = false }
                }
            }
        }
        .frame(minWidth: 460, minHeight: 360)
    }

    private func addLocalFileOrFolder() {
        #if os(macOS)
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.allowedContentTypes = VideoPlayerTabView.supportedVideoAndM3U8Types + [.folder]
        if panel.runModal() == .OK {
            for u in panel.urls {
                if u.hasDirectoryPath {
                    if let s = try? viewModel.catalog?.upsertMediaShare(name: u.lastPathComponent, protocolCode: "local", endpointUrl: u.path) {
                        _ = try? viewModel.catalog?.scanMediaShare(id: s.id)
                    }
                } else {
                    _ = try? viewModel.catalog?.importLocalMediaPath(u.path)
                }
            }
            importedNotice = "Added \(panel.urls.count) item(s) to Library"
            viewModel.universal.reloadAll(catalog: viewModel.catalog)
        }
        #elseif os(iOS)
        showIOSMediaImporter = true
        #else
        importedNotice = "Use the :8765 Send-to-TV Web Portal or Files & Shares tab to add media."
        #endif
    }
}

/// Network Shares, Media Servers (Plex / Emby / Jellyfin), and Cloud Drives Connector View.
public struct FilesAndSharesView: View {
    @Bindable public var viewModel: AppViewModel
    @State private var showAddSheet = false
    @State private var name = ""
    @State private var selectedProto: SupportedShareProtocol = SupportedShareProtocol.all[4]
    @State private var endpointUrl = ""
    @State private var username = ""
    @State private var secretToken = ""
    @State private var isLocked = false
    @State private var scanMessage: String?

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if let scanMessage {
                        Label(scanMessage, systemImage: "info.circle")
                            .font(.callout)
                            .padding(12)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .liquidGlassCard(cornerRadius: 14)
                    }

                    LiquidGlassSettingsCard(
                        title: "Connected Shares, Media Servers & Cloud Drives",
                        systemImage: "externaldrive.connected.to.line.below",
                        subtitle: "Local folders, SMB/NFS, WebDAV/OpenList, Plex, Jellyfin, Emby, DLNA, FTP, and Cloud storage"
                    ) {
                        if viewModel.universal.shares.isEmpty {
                            Text("No shares connected yet. Click 'Add Share' to connect Local folders, SMB/NFS, WebDAV/OpenList, Plex, Jellyfin, Emby, DLNA, FTP, or Cloud drives.")
                                .font(.callout)
                                .foregroundStyle(.secondary)
                        } else {
                            ForEach(viewModel.universal.shares) { share in
                                HStack(spacing: 12) {
                                    VStack(alignment: .leading, spacing: 3) {
                                        HStack(spacing: 6) {
                                            Text(share.name).font(.headline)
                                            Text(share.protocolName.uppercased())
                                                .font(.system(size: 9, weight: .bold))
                                                .padding(.horizontal, 6)
                                                .padding(.vertical, 2)
                                                .background(Color.accentColor.opacity(0.2), in: Capsule())
                                            if share.isLocked {
                                                Image(systemName: "lock.fill").font(.caption2).foregroundStyle(.orange)
                                            }
                                        }
                                        Text(share.endpointUrl)
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                        Text("\(share.itemCount) indexed item(s)")
                                            .font(.caption2)
                                            .foregroundStyle(.tertiary)
                                    }
                                    Spacer()
                                    Button("Scan") {
                                        scanMessage = "Scanning \(share.name)..."
                                        let cat = viewModel.catalog
                                        let shareId = share.id
                                        Task.detached {
                                            do {
                                                let sum = try cat?.scanMediaShare(id: shareId)
                                                await MainActor.run {
                                                    scanMessage = sum?.message ?? "Scan completed"
                                                    viewModel.universal.reloadAll(catalog: viewModel.catalog)
                                                }
                                            } catch {
                                                await MainActor.run { scanMessage = error.localizedDescription }
                                            }
                                        }
                                    }
                                    .buttonStyle(.borderedProminent)
                                    .ferriteSmallControl()

                                    if share.itemCount > 0 {
                                        Button("Clear Items") {
                                            viewModel.clearLibraryItems(shareId: share.id)
                                            scanMessage = "Cleared indexed items for \(share.name)"
                                        }
                                        .buttonStyle(.bordered)
                                        .ferriteSmallControl()
                                    }

                                    Button(role: .destructive) {
                                        viewModel.catalog?.deleteMediaShare(id: share.id)
                                        viewModel.universal.reloadAll(catalog: viewModel.catalog)
                                    } label: {
                                        Image(systemName: "trash")
                                    }
                                    .buttonStyle(.bordered)
                                    .ferriteSmallControl()
                                }
                                .padding(.vertical, 4)
                            }
                        }
                    }
                }
                .padding(20)
                .frame(maxWidth: 920)
                .frame(maxWidth: .infinity)
            }
            .navigationTitle("Files & Shares")
            .toolbar {
                ToolbarItem(placement: .automatic) {
                    Button {
                        showAddSheet = true
                    } label: {
                        Label("Add Share", systemImage: "plus")
                    }
                }
            }
            .sheet(isPresented: $showAddSheet) {
                NavigationStack {
                    Form {
                        Picker("Provider / Protocol", selection: $selectedProto) {
                            ForEach(SupportedShareProtocol.all) { p in
                                Text("\(p.category): \(p.label)").tag(p)
                            }
                        }
                        TextField("Display Name", text: $name)
                        TextField(selectedProto.placeholderURL, text: $endpointUrl)
                        TextField("Username (optional)", text: $username)
                        SecureField("Password / API Token / OAuth Token", text: $secretToken)
                        Toggle("Lock Behind Parental PIN", isOn: $isLocked)
                    }
                    .navigationTitle("Add Server or Cloud")
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel") { showAddSheet = false }
                        }
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Save") {
                                let ep = endpointUrl.trimmingCharacters(in: .whitespacesAndNewlines)
                                let dn = name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? selectedProto.label : name
                                if !ep.isEmpty,
                                   (try? viewModel.catalog?.upsertMediaShare(
                                       name: dn,
                                       protocolCode: selectedProto.code,
                                       endpointUrl: ep,
                                       username: username,
                                       secretToken: secretToken,
                                       isLocked: isLocked
                                   )) != nil {
                                    viewModel.universal.reloadAll(catalog: viewModel.catalog)
                                    name = ""; endpointUrl = ""; username = ""; secretToken = ""
                                    showAddSheet = false
                                }
                            }
                        }
                    }
                }
                .frame(minWidth: 460, minHeight: 360)
            }
        }
    }
}
