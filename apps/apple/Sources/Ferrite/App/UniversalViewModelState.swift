// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import Foundation
import Observation
import SwiftUI

#if os(macOS)
import AppKit
#elseif os(iOS)
import UIKit
#endif

/// Observable Universal Media Player state (v0.3): Library, Shares, Collections, 2D TV Guide,
/// OpenSubtitles, Skip Intros/Credits, Trakt, iCloud/WebDAV Sync, Parental Controls, Send-to-TV,
/// IINA-style Plugins, Theme, Audio Output, PiP, Preview, and AI Upscaling.
@Observable
@MainActor
public final class UniversalMediaState {
    public var activeTab: WorkspaceTab = .liveTV

    // Appearance & Theme
    public var themeMode: AppThemeMode = .darkCinema
    public var accentPalette: AccentPalette = .amber

    // Player Enhancements
    public var pipEnabled: Bool = true
    public var autoPipOnBackground: Bool = false
    public var audioOutputMode: AudioOutputMode = .auto
    public var previewEnabled: Bool = true
    public var upscalingMode: UpscalingMode = .off
    public var upscalingSharpness: Double = 0.65
    public var skipIntroMode: SkipSegmentMode = .button
    public var skipCreditsMode: SkipSegmentMode = .button
    public var metadataAutoFetch: Bool = true

    // API Keys & Cloud Sync
    public var tmdbApiKey: String = ""
    public var opensubtitlesApiKey: String = ""
    public var traktClientId: String = ""
    public var traktAccessToken: String = ""
    public var cloudSyncMode: CloudSyncMode = .off
    public var cloudSyncUrl: String = ""
    public var cloudSyncUsername: String = ""
    public var cloudSyncPassword: String = ""

    // Parental Controls
    public var parentalControlsEnabled: Bool = false
    public var parentalMaxRating: String = "unrestricted"
    public var isParentalUnlocked: Bool = false

    // Send to TV (strictly per-session opt-in — never auto-started on launch)
    public var sendToTvEnabled: Bool = false
    public var sendToTvPort: UInt16 = 8765
    public var sendToTvPeers: [SendToTvPeerRecord] = []
    public var sendToTvStatus: String = "Off (enable per session in Preferences)"
    private var sendToTvServer: RustSendToTvBridge?
    private var sendToTvPollTask: Task<Void, Never>?

    // Media Library, Shares, Collections, TV Guide & Plugins
    public var shares: [MediaShareRecord] = []
    public var mediaItems: [MediaItemRecord] = []
    public var continueWatching: [MediaItemRecord] = []
    public var collections: [CollectionRecord] = []
    public var librarySearchQuery: String = ""
    public var tvGuideRows: [TvGuideChannelRow] = []
    public var plugins: [PluginRecord] = []

    // Active VOD / Skip / OpenSubtitles State
    public var activeMediaItem: MediaItemRecord?
    public var activeSkipSegments: SkipSegmentsRecord?
    public var subtitleCandidates: [SubtitleCandidateRecord] = []
    public var statusToast: String?
    public var isMpvAvailable: Bool = false
    public var engineCapabilities: EngineCapabilitiesRecord?

    public init() {
        self.isMpvAvailable = RustCatalogBridge.isMpvRuntimeAvailable
        self.engineCapabilities = RustCatalogBridge.fetchEngineCapabilities()
    }

    public func loadFromCatalog(_ catalog: RustCatalogBridge?) {
        guard let catalog else { return }
        let raw = catalog.fetchRawSettingsJSON()
        if let v = raw["themeMode"] as? String { themeMode = AppThemeMode(rawValue: v) ?? .darkCinema }
        if let v = raw["accentColor"] as? String { accentPalette = AccentPalette(rawValue: v) ?? .amber }
        if let v = raw["pipEnabled"] as? Bool { pipEnabled = v }
        if let v = raw["autoPipOnBackground"] as? Bool { autoPipOnBackground = v }
        if let v = raw["audioOutputMode"] as? String { audioOutputMode = AudioOutputMode(rawValue: v) ?? .auto }
        if let v = raw["previewEnabled"] as? Bool { previewEnabled = v }
        if let v = raw["upscalingMode"] as? String { upscalingMode = UpscalingMode(rawValue: v) ?? .off }
        if let v = raw["upscalingSharpness"] as? Double { upscalingSharpness = v }
        if let v = raw["skipIntroMode"] as? String { skipIntroMode = SkipSegmentMode(rawValue: v) ?? .button }
        if let v = raw["skipCreditsMode"] as? String { skipCreditsMode = SkipSegmentMode(rawValue: v) ?? .button }
        if let v = raw["metadataAutoFetch"] as? Bool { metadataAutoFetch = v }
        if let v = raw["tmdbApiKey"] as? String { tmdbApiKey = v }
        if let v = raw["opensubtitlesApiKey"] as? String { opensubtitlesApiKey = v }
        if let v = raw["traktClientId"] as? String { traktClientId = v }
        if let v = raw["traktAccessToken"] as? String { traktAccessToken = v }
        if let v = raw["cloudSyncMode"] as? String { cloudSyncMode = CloudSyncMode(rawValue: v) ?? .off }
        if let v = raw["cloudSyncUrl"] as? String { cloudSyncUrl = v }
        if let v = raw["cloudSyncUsername"] as? String { cloudSyncUsername = v }
        if let v = raw["cloudSyncPassword"] as? String { cloudSyncPassword = v }
        if let v = raw["parentalControlsEnabled"] as? Bool { parentalControlsEnabled = v }
        if let v = raw["parentalMaxRating"] as? String { parentalMaxRating = v }
        if let v = raw["sendToTvPort"] as? Int, v >= 1024 { sendToTvPort = UInt16(v) }
        // Never auto-open the LAN Send-to-TV receiver on startup; require per-session opt-in.
        sendToTvEnabled = false
        sendToTvStatus = "Off (enable per session in Preferences)"
        if (raw["sendToTvEnabled"] as? Bool) == true {
            persistPatch(["sendToTvEnabled": false], catalog: catalog)
        }

        reloadAll(catalog: catalog)
    }

    public func persistPatch(_ patch: [String: Any], catalog: RustCatalogBridge?) {
        catalog?.patchSettingsDictionary(patch)
    }

    public func reloadAll(catalog: RustCatalogBridge?) {
        guard let catalog else { return }
        shares = (try? catalog.listMediaShares()) ?? []
        let q = librarySearchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        if q.isEmpty {
            mediaItems = (try? catalog.listMediaItems(limit: 200)) ?? []
        } else {
            mediaItems = (try? catalog.searchMediaItems(query: q, limit: 200)) ?? []
        }
        continueWatching = (try? catalog.listMediaItems(continueWatching: true, limit: 30)) ?? []
        collections = (try? catalog.listCollections()) ?? []
        plugins = (try? catalog.listPlugins()) ?? []
        reloadTvGuideGrid(catalog: catalog)
    }

    public func reloadTvGuideGrid(catalog: RustCatalogBridge?, playlistId: Int64? = nil, groupName: String? = nil) {
        guard let catalog else { return }
        let now = Int64(Date().timeIntervalSince1970)
        tvGuideRows = (try? catalog.listTvGuideGrid(
            playlistId: playlistId,
            groupName: groupName,
            fromTs: now - 3_600,
            toTs: now + 5 * 3_600,
            nowTs: now,
            maxChannels: 60
        )) ?? []
    }

    public func startSendToTvServer(catalog: RustCatalogBridge?, onCommand: ((SendToTvCommandRecord) -> Void)? = nil) {
        stopSendToTvServer()
        let name: String = {
            #if os(macOS)
            return Host.current().localizedName ?? "Ferrite Mac"
            #elseif os(tvOS)
            return "Ferrite Apple TV"
            #else
            return UIDevice.current.name
            #endif
        }()
        guard let server = catalog?.startSendToTvServer(port: sendToTvPort, deviceName: name) else {
            sendToTvStatus = "Could not bind port \(sendToTvPort)"
            return
        }
        self.sendToTvServer = server
        sendToTvStatus = "Portal active on :\(server.port)"
        sendToTvPollTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(450))
                guard let self, let srv = self.sendToTvServer else { break }
                let cmds = srv.pollCommands()
                for c in cmds {
                    if let msg = c.message { self.statusToast = msg }
                    onCommand?(c)
                    if c.kind == "reload_library" || c.kind == "restore_backup" {
                        self.reloadAll(catalog: catalog)
                    }
                }
            }
        }
    }

    public func stopSendToTvServer() {
        sendToTvPollTask?.cancel()
        sendToTvPollTask = nil
        sendToTvServer?.stop()
        sendToTvServer = nil
        sendToTvStatus = "Stopped"
    }

    public func syncCloudNow(catalog: RustCatalogBridge?, push: Bool) {
        guard let catalog else { return }
        if cloudSyncMode == .icloud {
            #if os(macOS) || os(iOS) || os(tvOS)
            let kvs = NSUbiquitousKeyValueStore.default
            if push {
                if let json = try? catalog.exportBackupJSONString(), json.utf8.count < 900_000 {
                    kvs.set(json, forKey: "ferrite_sync_bundle_v3")
                    kvs.synchronize()
                    statusToast = "Synced library & settings to iCloud"
                } else {
                    statusToast = "Library exceeds iCloud KV limit; use WebDAV Sync or Local Backup"
                }
            } else {
                kvs.synchronize()
                if let raw = kvs.string(forKey: "ferrite_sync_bundle_v3"),
                   let sum = try? catalog.importBackupJSONString(raw, merge: true) {
                    statusToast = "Restored \(sum.mediaItemsRestored) items & settings from iCloud"
                    reloadAll(catalog: catalog)
                } else {
                    statusToast = "No iCloud sync snapshot found yet"
                }
            }
            #endif
        } else if cloudSyncMode == .webdav {
            Task.detached { [weak self] in
                do {
                    if push {
                        let msg = try catalog.pushCloudSync()
                        await MainActor.run { [weak self] in self?.statusToast = msg }
                    } else {
                        let sum = try catalog.pullCloudSync()
                        await MainActor.run { [weak self] in
                            self?.statusToast = "Pulled \(sum.mediaItemsRestored) items from WebDAV Sync"
                            self?.reloadAll(catalog: catalog)
                        }
                    }
                } catch {
                    await MainActor.run { [weak self] in self?.statusToast = error.localizedDescription }
                }
            }
        } else {
            statusToast = "Select iCloud Sync or WebDAV Sync above first"
        }
    }
}
