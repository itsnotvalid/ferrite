// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import CFerrite
import Foundation

extension RustCatalogBridge {
    private func decodeJSON<T: Decodable>(_ ptr: UnsafeMutablePointer<CChar>?) throws -> T {
        guard let ptr else {
            throw CatalogBridgeError.ffiError("Null JSON response")
        }
        defer { ferrite_string_free(ptr) }
        let raw = String(cString: ptr)
        return try JSONDecoder().decode(T.self, from: Data(raw.utf8))
    }

    private func rawString(_ ptr: UnsafeMutablePointer<CChar>?) -> String? {
        guard let ptr else { return nil }
        defer { ferrite_string_free(ptr) }
        return String(cString: ptr)
    }

    public func fetchRawSettingsJSON() -> [String: Any] {
        guard let ptr = (try? withHandleInternal { h in ferrite_store_get_settings_json(h) }) else {
            return [:]
        }
        defer { ferrite_string_free(ptr) }
        let data = Data(String(cString: ptr).utf8)
        return (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    @discardableResult
    public func patchSettingsDictionary(_ patch: [String: Any]) -> [String: Any] {
        guard let data = try? JSONSerialization.data(withJSONObject: patch),
              let str = String(data: data, encoding: .utf8),
              let ptr = (try? withHandleInternal { h in
                  str.withCString { ferrite_store_update_settings_json(h, $0) }
              })
        else { return [:] }
        defer { ferrite_string_free(ptr) }
        return (try? JSONSerialization.jsonObject(with: Data(String(cString: ptr).utf8)) as? [String: Any]) ?? [:]
    }

    public func listTvGuideGrid(
        playlistId: Int64? = nil,
        groupName: String? = nil,
        fromTs: Int64,
        toTs: Int64,
        nowTs: Int64,
        maxChannels: Int = 60
    ) throws -> [TvGuideChannelRow] {
        try withHandleInternal { h in
            let ptr: UnsafeMutablePointer<CChar>?
            if let groupName, !groupName.isEmpty {
                ptr = groupName.withCString { g in
                    ferrite_store_tv_guide_grid_json(h, playlistId ?? 0, g, fromTs, toTs, nowTs, maxChannels)
                }
            } else {
                ptr = ferrite_store_tv_guide_grid_json(h, playlistId ?? 0, nil, fromTs, toTs, nowTs, maxChannels)
            }
            return try decodeJSON(ptr)
        }
    }

    public func exportBackupJSONString() throws -> String {
        try withHandleInternal { h in
            guard let s = rawString(ferrite_store_export_backup_json(h)) else {
                throw CatalogBridgeError.ffiError("Backup export returned null")
            }
            return s
        }
    }

    public func importBackupJSONString(_ raw: String, merge: Bool = true) throws -> BackupRestoreSummaryRecord {
        try withHandleInternal { h in
            let ptr = raw.withCString { ferrite_store_import_backup_json(h, $0, merge) }
            return try decodeJSON(ptr)
        }
    }

    public func pushCloudSync() throws -> String {
        try withHandleInternal { h in
            guard let s = rawString(ferrite_cloud_sync_push_json(h)) else {
                throw CatalogBridgeError.ffiError("Cloud sync push failed")
            }
            return s
        }
    }

    public func pullCloudSync() throws -> BackupRestoreSummaryRecord {
        try withHandleInternal { h in
            try decodeJSON(ferrite_cloud_sync_pull_json(h))
        }
    }

    public func listMediaShares() throws -> [MediaShareRecord] {
        try withHandleInternal { h in
            try decodeJSON(ferrite_library_list_shares_json(h))
        }
    }

    public func upsertMediaShare(
        name: String,
        protocolCode: String,
        endpointUrl: String,
        username: String = "",
        secretToken: String = "",
        rootPath: String = "/",
        isLocked: Bool = false
    ) throws -> MediaShareRecord {
        let dict: [String: Any] = [
            "name": name,
            "protocol": protocolCode,
            "endpointUrl": endpointUrl,
            "username": username,
            "secretToken": secretToken,
            "rootPath": rootPath,
            "isLocked": isLocked
        ]
        let data = try JSONSerialization.data(withJSONObject: dict)
        let json = String(data: data, encoding: .utf8) ?? "{}"
        return try withHandleInternal { h in
            let ptr = json.withCString { ferrite_library_upsert_share_json(h, $0) }
            return try decodeJSON(ptr)
        }
    }

    public func deleteMediaShare(id: Int64) {
        _ = try? withHandleInternal { h in ferrite_library_delete_share(h, id) }
    }

    public func scanMediaShare(id: Int64) throws -> ShareScanSummaryRecord {
        try withHandleInternal { h in
            try decodeJSON(ferrite_library_scan_share_json(h, id))
        }
    }

    @discardableResult
    public func importLocalMediaPath(_ pathOrUrl: String, titleHint: String? = nil) throws -> MediaItemRecord {
        try withHandleInternal { h in
            let ptr = pathOrUrl.withCString { p in
                if let titleHint, !titleHint.isEmpty {
                    return titleHint.withCString { t in
                        ferrite_library_import_local_path_json(h, p, t)
                    }
                } else {
                    return ferrite_library_import_local_path_json(h, p, nil)
                }
            }
            return try decodeJSON(ptr)
        }
    }

    public func listMediaItems(
        mediaKind: String? = nil,
        shareId: Int64? = nil,
        continueWatching: Bool = false,
        favoritesOnly: Bool = false,
        limit: Int = 200
    ) throws -> [MediaItemRecord] {
        try withHandleInternal { h in
            let ptr: UnsafeMutablePointer<CChar>?
            if let mediaKind, !mediaKind.isEmpty {
                ptr = mediaKind.withCString { k in
                    ferrite_library_list_items_json(h, k, shareId ?? 0, continueWatching, favoritesOnly, limit)
                }
            } else {
                ptr = ferrite_library_list_items_json(h, nil, shareId ?? 0, continueWatching, favoritesOnly, limit)
            }
            return try decodeJSON(ptr)
        }
    }

    public func searchMediaItems(query: String, limit: Int = 100) throws -> [MediaItemRecord] {
        try withHandleInternal { h in
            let ptr = query.withCString { ferrite_library_search_items_json(h, $0, limit) }
            return try decodeJSON(ptr)
        }
    }

    public func updateMediaProgress(itemId: Int64, positionMs: Int64, durationMs: Int64, markWatched: Bool? = nil) {
        let mw: Int32 = markWatched == nil ? -1 : (markWatched! ? 1 : 0)
        _ = try? withHandleInternal { h in
            ferrite_library_update_progress(h, itemId, positionMs, durationMs, mw)
        }
    }

    public func setMediaFavorite(itemId: Int64, isFavorite: Bool) {
        _ = try? withHandleInternal { h in
            ferrite_library_set_favorite(h, itemId, isFavorite)
        }
    }

    public func setMediaRating(itemId: Int64, rating: Int) {
        _ = try? withHandleInternal { h in
            ferrite_library_set_rating(h, itemId, Int32(rating))
        }
    }

    @discardableResult
    public func deleteMediaItem(itemId: Int64) -> Bool {
        ((try? withHandleInternal { h in ferrite_library_delete_item(h, itemId) }) ?? -1) == 0
    }

    @discardableResult
    public func clearMediaItems(shareId: Int64? = nil) -> Int {
        let rc = (try? withHandleInternal { h in ferrite_library_clear_items(h, shareId ?? 0) }) ?? -1
        return max(0, Int(rc))
    }

    public func listCollections() throws -> [CollectionRecord] {
        try withHandleInternal { h in
            try decodeJSON(ferrite_collections_list_json(h))
        }
    }

    public func upsertCollection(
        id: Int64? = nil,
        name: String,
        kind: String = "playlist",
        shuffleEnabled: Bool = false,
        loopMode: String = "off"
    ) throws -> CollectionRecord {
        var dict: [String: Any] = [
            "name": name,
            "kind": kind,
            "shuffleEnabled": shuffleEnabled,
            "loopMode": loopMode
        ]
        if let id { dict["id"] = id }
        let json = String(data: try JSONSerialization.data(withJSONObject: dict), encoding: .utf8) ?? "{}"
        return try withHandleInternal { h in
            let ptr = json.withCString { ferrite_collections_upsert_json(h, $0) }
            return try decodeJSON(ptr)
        }
    }

    public func deleteCollection(id: Int64) {
        _ = try? withHandleInternal { h in ferrite_collections_delete(h, id) }
    }

    public func addCollectionItem(collectionId: Int64, itemKind: String, targetId: Int64) {
        _ = try? withHandleInternal { h in
            itemKind.withCString { ferrite_collections_add_item(h, collectionId, $0, targetId) }
        }
    }

    @discardableResult
    public func removeCollectionItem(collectionId: Int64, itemKind: String = "media", targetId: Int64) -> Bool {
        ((try? withHandleInternal { h in
            itemKind.withCString { ferrite_collections_remove_item(h, collectionId, $0, targetId) }
        }) ?? -1) == 0
    }

    public func listCollectionItemsJSON(collectionId: Int64) -> String {
        (try? withHandleInternal { h in
            rawString(ferrite_collections_list_items_json(h, collectionId))
        }) ?? "[]"
    }

    public func enrichMediaItem(id: Int64) throws -> MediaItemRecord {
        try withHandleInternal { h in
            try decodeJSON(ferrite_library_enrich_item_json(h, id))
        }
    }

    public func searchOpenSubtitles(query: String, imdbId: String? = nil, language: String = "en") throws -> [SubtitleCandidateRecord] {
        try withHandleInternal { h in
            let ptr = query.withCString { q in
                language.withCString { l in
                    if let imdbId, !imdbId.isEmpty {
                        return imdbId.withCString { i in
                            ferrite_subtitles_search_opensubtitles_json(h, q, i, l)
                        }
                    } else {
                        return ferrite_subtitles_search_opensubtitles_json(h, q, nil, l)
                    }
                }
            }
            return try decodeJSON(ptr)
        }
    }

    public func downloadOpenSubtitlesText(idOrUrl: String) -> String? {
        try? withHandleInternal { h in
            idOrUrl.withCString { rawString(ferrite_subtitles_download_opensubtitles_text(h, $0)) }
        }
    }

    public func resolveSkipSegments(itemId: Int64) throws -> SkipSegmentsRecord {
        try withHandleInternal { h in
            try decodeJSON(ferrite_library_resolve_skip_segments_json(h, itemId))
        }
    }

    @discardableResult
    public func traktScrobble(itemId: Int64, action: String, progressPct: Float) -> String? {
        try? withHandleInternal { h in
            action.withCString { rawString(ferrite_trakt_scrobble_json(h, itemId, $0, progressPct)) }
        }
    }

    public func setParentalPin(_ pin: String) {
        _ = try? withHandleInternal { h in
            pin.withCString { ferrite_parental_set_pin(h, $0) }
        }
    }

    public func verifyParentalPin(_ pin: String) -> Bool {
        (try? withHandleInternal { h in
            pin.withCString { ferrite_parental_verify_pin(h, $0) }
        }) ?? false
    }

    public func listPlugins() throws -> [PluginRecord] {
        try withHandleInternal { h in
            try decodeJSON(ferrite_plugins_list_json(h))
        }
    }

    public func installPlugin(manifestJSON: String) throws -> PluginRecord {
        try withHandleInternal { h in
            let ptr = manifestJSON.withCString { ferrite_plugins_install_json(h, $0) }
            return try decodeJSON(ptr)
        }
    }

    public func setPluginEnabled(identifier: String, enabled: Bool) {
        _ = try? withHandleInternal { h in
            identifier.withCString { ferrite_plugins_set_enabled(h, $0, enabled) }
        }
    }

    public func triggerPlugin(identifier: String, actionId: String, payloadJSON: String = "{}") throws -> PluginEffectRecord {
        try withHandleInternal { h in
            let ptr = identifier.withCString { id in
                actionId.withCString { act in
                    payloadJSON.withCString { pl in
                        ferrite_plugins_trigger_json(h, id, act, pl)
                    }
                }
            }
            return try decodeJSON(ptr)
        }
    }

    public func discoverSendToTvPeers(timeoutMs: UInt32 = 900) -> [SendToTvPeerRecord] {
        guard let ptr = ferrite_send_to_tv_discover_peers_json(timeoutMs) else { return [] }
        defer { ferrite_string_free(ptr) }
        return (try? JSONDecoder().decode([SendToTvPeerRecord].self, from: Data(String(cString: ptr).utf8))) ?? []
    }

    public func pushToTvPeer(endpoint: String, url: String, title: String) throws -> String {
        let payload: [String: Any] = ["url": url, "title": title]
        let pjson = String(data: try JSONSerialization.data(withJSONObject: payload), encoding: .utf8) ?? "{}"
        return try withHandleInternal { h in
            let ptr = endpoint.withCString { ep in
                pjson.withCString { body in
                    ferrite_send_to_tv_push_json(h, ep, body)
                }
            }
            guard let s = rawString(ptr) else {
                throw CatalogBridgeError.ffiError("Send to TV failed")
            }
            return s
        }
    }

    public static var isMpvRuntimeAvailable: Bool {
        ferrite_mpv_is_available()
    }

    public static func fetchEngineCapabilities() -> EngineCapabilitiesRecord? {
        guard let ptr = ferrite_engine_capabilities_json() else { return nil }
        defer { ferrite_string_free(ptr) }
        let json = String(cString: ptr)
        guard let data = json.data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(EngineCapabilitiesRecord.self, from: data)
    }

    public func startSendToTvServer(port: UInt16, deviceName: String) -> RustSendToTvBridge? {
        let docs = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
        let inbox = docs?.appendingPathComponent("Ferrite/Inbox").path ?? NSTemporaryDirectory()
        return try? withHandleInternal { h in
            guard let serverPtr = inbox.withCString({ dir in
                deviceName.withCString { name in
                    ferrite_send_to_tv_start(h, port, dir, name)
                }
            }) else {
                return nil
            }
            return RustSendToTvBridge(handle: serverPtr)
        }
    }
}

public final class RustSendToTvBridge: @unchecked Sendable {
    private let lock = NSLock()
    private var handle: OpaquePointer?

    fileprivate init(handle: OpaquePointer) {
        self.handle = handle
    }

    deinit { stop() }

    public var port: UInt16 {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return 0 }
        return ferrite_send_to_tv_port(h)
    }

    public func pollCommands() -> [SendToTvCommandRecord] {
        lock.lock()
        let ptr = handle.flatMap { ferrite_send_to_tv_poll_commands_json($0) }
        lock.unlock()
        guard let ptr else { return [] }
        defer { ferrite_string_free(ptr) }
        let s = String(cString: ptr)
        guard s != "[]" && !s.isEmpty else { return [] }
        return (try? JSONDecoder().decode([SendToTvCommandRecord].self, from: Data(s.utf8))) ?? []
    }

    public func stop() {
        lock.lock()
        if let h = handle {
            ferrite_send_to_tv_stop(h)
            handle = nil
        }
        lock.unlock()
    }
}
