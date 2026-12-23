// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import CFerrite
import Foundation

public enum CatalogBridgeError: LocalizedError {
    case openFailed
    case ffiError(String)
    case networkError(String)

    public var errorDescription: String? {
        switch self {
        case .openFailed:
            return "Failed to initialize local SQLite FTS5 catalog database."
        case .ffiError(let msg):
            return msg
        case .networkError(let msg):
            return msg
        }
    }
}

private struct FFIErrorEnvelope: Decodable {
    let error: String
}

/// Thread-safe Swift bridge over `FerriteStoreHandle` (Rust SQLite WAL + FTS5 catalog & EPG).
public final class RustCatalogBridge: @unchecked Sendable {
    private let lock = NSLock()
    private var handle: OpaquePointer?

    public init(databaseURL: URL? = nil) throws {
        if let databaseURL {
            let dir = databaseURL.deletingLastPathComponent()
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            self.handle = databaseURL.path.withCString { ptr in
                ferrite_store_open(ptr)
            }
        } else {
            self.handle = ferrite_store_open_in_memory()
        }
        guard self.handle != nil else {
            throw CatalogBridgeError.openFailed
        }
    }

    public static func openDefault() throws -> RustCatalogBridge {
        let appSupport = try FileManager.default.url(
            for: .applicationSupportDirectory,
            in: .userDomainMask,
            appropriateFor: nil,
            create: true
        )
        let dbURL = appSupport
            .appendingPathComponent("Ferrite", isDirectory: true)
            .appendingPathComponent("catalog.db", isDirectory: false)
        return try RustCatalogBridge(databaseURL: dbURL)
    }

    deinit {
        lock.lock()
        if let h = handle {
            ferrite_store_free(h)
            handle = nil
        }
        lock.unlock()
    }

    // MARK: - M3U & Xtream Playlist Imports

    public func importPlaylistText(
        existingId: Int64? = nil,
        name: String,
        sourceURL: String? = nil,
        rawText: String
    ) throws -> PlaylistSummary {
        try withHandle { h in
            let ptr = name.withCString { nameCStr in
                rawText.withCString { bodyCStr in
                    if let sourceURL {
                        return sourceURL.withCString { srcCStr in
                            ferrite_store_import_playlist_json(
                                h,
                                existingId ?? 0,
                                nameCStr,
                                srcCStr,
                                bodyCStr
                            )
                        }
                    } else {
                        return ferrite_store_import_playlist_json(
                            h,
                            existingId ?? 0,
                            nameCStr,
                            nil,
                            bodyCStr
                        )
                    }
                }
            }
            return try decodeFFIJSON(ptr)
        }
    }

    public func importPlaylistFromURL(
        existingId: Int64? = nil,
        name: String,
        url: URL
    ) async throws -> PlaylistSummary {
        let text = try await fetchUTF8Text(from: url, timeout: 25)
        return try importPlaylistText(
            existingId: existingId,
            name: name,
            sourceURL: url.absoluteString,
            rawText: text
        )
    }

    public func importXtreamAccount(
        existingId: Int64? = nil,
        name: String,
        serverURL: String,
        username: String,
        password: String
    ) async throws -> PlaylistSummary {
        let urlsPtr = serverURL.withCString { sCStr in
            username.withCString { uCStr in
                password.withCString { pCStr in
                    ferrite_xtream_api_urls_json(sCStr, uCStr, pCStr)
                }
            }
        }
        let apiUrls: XtreamApiUrls = try decodeFFIJSON(urlsPtr)

        guard let authURL = URL(string: apiUrls.authUrl),
              let catsURL = URL(string: apiUrls.categoriesUrl),
              let streamsURL = URL(string: apiUrls.liveStreamsUrl)
        else {
            throw CatalogBridgeError.networkError("Invalid Xtream Codes API URL")
        }

        async let authText = fetchUTF8Text(from: authURL, timeout: 20)
        async let catsText = fetchUTF8Text(from: catsURL, timeout: 25)
        async let streamsText = fetchUTF8Text(from: streamsURL, timeout: 35)

        let (authJSON, catsJSON, streamsJSON) = try await (authText, catsText, streamsText)

        return try withHandle { h in
            let ptr = name.withCString { nCStr in
                serverURL.withCString { sCStr in
                    username.withCString { uCStr in
                        password.withCString { pCStr in
                            authJSON.withCString { aCStr in
                                catsJSON.withCString { cCStr in
                                    streamsJSON.withCString { lCStr in
                                        ferrite_store_import_xtream_json(
                                            h,
                                            existingId ?? 0,
                                            nCStr,
                                            sCStr,
                                            uCStr,
                                            pCStr,
                                            aCStr,
                                            cCStr,
                                            lCStr
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
            return try decodeFFIJSON(ptr)
        }
    }

    // MARK: - Streaming XMLTV (.xml / .xml.gz) EPG Sync

    public func importEPGBytes(_ data: Data, retainHours: Int = 168) throws -> EpgImportSummary {
        let nowTs = Int64(Date().timeIntervalSince1970)
        let retainFromTs = nowTs - Int64(max(1, retainHours)) * 3600

        return try withHandle { h in
            let ptr: UnsafeMutablePointer<CChar>? = data.withUnsafeBytes { rawBuf in
                guard let base = rawBuf.bindMemory(to: UInt8.self).baseAddress else {
                    return nil
                }
                return ferrite_store_import_epg_bytes_json(h, base, rawBuf.count, retainFromTs)
            }
            return try decodeFFIJSON(ptr)
        }
    }

    public func syncEPGFromURL(_ url: URL, retainHours: Int = 168) async throws -> EpgImportSummary {
        var req = URLRequest(url: url)
        req.timeoutInterval = 45
        req.setValue(FerritePlatform.defaultUserAgent, forHTTPHeaderField: "User-Agent")
        let (session, isEphemeral) = try makeConfiguredSession()
        defer {
            if isEphemeral {
                session.finishTasksAndInvalidate()
            }
        }
        let (data, response) = try await session.data(for: req)
        if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            throw CatalogBridgeError.networkError("EPG server returned HTTP \(http.statusCode)")
        }
        return try importEPGBytes(data, retainHours: retainHours)
    }

    // MARK: - Catalog & EPG Queries

    public func listPlaylists() throws -> [PlaylistSummary] {
        try withHandle { h in
            try decodeFFIJSON(ferrite_store_list_playlists_json(h))
        }
    }

    public func listGroups(playlistId: Int64? = nil) throws -> [GroupSummary] {
        try withHandle { h in
            try decodeFFIJSON(ferrite_store_list_groups_json(h, playlistId ?? 0))
        }
    }

    public func listChannels(
        playlistId: Int64? = nil,
        groupName: String? = nil,
        favoritesOnly: Bool = false
    ) throws -> [ChannelRecord] {
        try withHandle { h in
            let ptr: UnsafeMutablePointer<CChar>?
            if let groupName, !groupName.isEmpty {
                ptr = groupName.withCString { gCStr in
                    ferrite_store_list_channels_json(h, playlistId ?? 0, gCStr, favoritesOnly)
                }
            } else {
                ptr = ferrite_store_list_channels_json(h, playlistId ?? 0, nil, favoritesOnly)
            }
            return try decodeFFIJSON(ptr)
        }
    }

    public func listChannelsFiltered(
        playlistId: Int64? = nil,
        groupName: String? = nil,
        favoritesOnly: Bool = false,
        streamFilter: String? = nil,
        searchQuery: String? = nil
    ) throws -> [ChannelRecord] {
        try withHandle { h in
            let grp = (groupName?.isEmpty == false) ? groupName : nil
            let sfilt = (streamFilter?.isEmpty == false) ? streamFilter : nil
            let sq = (searchQuery?.isEmpty == false) ? searchQuery : nil
            return try withOptionalCString(grp) { gPtr in
                try withOptionalCString(sfilt) { fPtr in
                    try withOptionalCString(sq) { qPtr in
                        let ptr = ferrite_store_list_channels_filtered_json(
                            h,
                            playlistId ?? 0,
                            gPtr,
                            favoritesOnly,
                            fPtr,
                            qPtr
                        )
                        return try decodeFFIJSON(ptr)
                    }
                }
            }
        }
    }

    private func withOptionalCString<R>(_ value: String?, _ body: (UnsafePointer<CChar>?) throws -> R) rethrows -> R {
        if let value {
            return try value.withCString { try body($0) }
        } else {
            return try body(nil)
        }
    }

    public func searchChannels(query: String, limit: Int = 200) throws -> [ChannelRecord] {
        try withHandle { h in
            let ptr = query.withCString { qCStr in
                ferrite_store_search_channels_json(h, qCStr, limit)
            }
            return try decodeFFIJSON(ptr)
        }
    }

    public func getStreams(channelId: Int64) throws -> [StreamRoute] {
        try withHandle { h in
            try decodeFFIJSON(ferrite_store_get_streams_json(h, channelId))
        }
    }

    public func listNowPlaying(playlistId: Int64? = nil, nowTs: Int64? = nil) throws -> [NowPlayingItem] {
        let ts = nowTs ?? Int64(Date().timeIntervalSince1970)
        return try withHandle { h in
            try decodeFFIJSON(ferrite_store_list_now_playing_json(h, playlistId ?? 0, ts))
        }
    }

    public func listChannelProgrammes(
        channelId: Int64,
        fromTs: Int64,
        toTs: Int64,
        nowTs: Int64? = nil
    ) throws -> [ChannelProgrammeRecord] {
        let ts = nowTs ?? Int64(Date().timeIntervalSince1970)
        return try withHandle { h in
            try decodeFFIJSON(
                ferrite_store_list_channel_programmes_json(h, channelId, fromTs, toTs, ts)
            )
        }
    }

    public func searchProgrammes(
        query: String,
        nowTs: Int64? = nil,
        limit: Int = 100
    ) throws -> [ProgrammeSearchHit] {
        let ts = nowTs ?? Int64(Date().timeIntervalSince1970)
        return try withHandle { h in
            let ptr = query.withCString { qCStr in
                ferrite_store_search_programmes_json(h, qCStr, ts, limit)
            }
            return try decodeFFIJSON(ptr)
        }
    }

    public func resolveCatchupURL(
        channelId: Int64,
        startTs: Int64,
        stopTs: Int64,
        nowTs: Int64? = nil
    ) -> String? {
        let ts = nowTs ?? Int64(Date().timeIntervalSince1970)
        return try? withHandle { h in
            guard let ptr = ferrite_store_resolve_catchup_url(h, channelId, startTs, stopTs, ts) else {
                return nil
            }
            defer { ferrite_string_free(ptr) }
            return String(cString: ptr)
        }
    }

    public func setFavorite(channelId: Int64, isFavorite: Bool) {
        _ = try? withHandle { h in
            ferrite_store_set_favorite(h, channelId, isFavorite)
        }
    }

    public func setPreferredStream(channelId: Int64, streamIndex: Int) {
        _ = try? withHandle { h in
            ferrite_store_set_preferred_stream(h, channelId, max(0, streamIndex))
        }
    }

    public func deletePlaylist(playlistId: Int64) {
        _ = try? withHandle { h in
            ferrite_store_delete_playlist(h, playlistId)
        }
    }

    // MARK: - Persistent App Settings & Embedded MCP Server

    public func getSettings() throws -> AppSettingsRecord {
        try withHandle { h in
            try decodeFFIJSON(ferrite_store_get_settings_json(h))
        }
    }

    @discardableResult
    public func updateSettings(patchJSON: String) throws -> AppSettingsRecord {
        try withHandle { h in
            let ptr = patchJSON.withCString { pCStr in
                ferrite_store_update_settings_json(h, pCStr)
            }
            return try decodeFFIJSON(ptr)
        }
    }

    public func startMcpServer(port: UInt16, allowLan: Bool) -> RustMcpServerBridge? {
        try? withHandle { h in
            guard let mcpPtr = ferrite_mcp_server_start(h, port, allowLan) else {
                return nil
            }
            return RustMcpServerBridge(handle: mcpPtr)
        }
    }

    public static func runMcpStdioProxy(host: String = "127.0.0.1", port: UInt16 = 9876) -> Int32 {
        host.withCString { hCStr in
            ferrite_mcp_run_stdio_proxy(hCStr, port)
        }
    }

    // MARK: - Smart Routing, Network Proxy Dictionary & Casting (DLNA / AirPlay / Google Cast)

    public func selectSmartRoute(
        channelId: Int64,
        preferredIndex: Int,
        timeoutMs: UInt32 = 900
    ) throws -> SmartRouteSelectionResponse {
        try withHandle { h in
            try decodeFFIJSON(
                ferrite_smart_route_select_json(h, channelId, Int32(preferredIndex), timeoutMs)
            )
        }
    }

    public func reportSmartRouteResult(
        url: String,
        success: Bool,
        latencyMs: UInt64,
        usedProxy: Bool
    ) {
        _ = try? withHandle { h in
            url.withCString { uCStr in
                ferrite_smart_route_report(h, uCStr, success, latencyMs, usedProxy)
            }
        }
    }

    public func selectFailoverRoute(
        channelId: Int64,
        failedIndex: Int
    ) -> SmartRouteFailoverResponse? {
        try? withHandle { h in
            try decodeFFIJSON(ferrite_smart_route_failover_json(h, channelId, Int32(failedIndex)))
        }
    }

    public func discoverCastDevices(timeoutMs: UInt32 = 1200) throws -> CastDiscoverResponse {
        try withHandle { h in
            try decodeFFIJSON(ferrite_cast_discover_json(h, timeoutMs))
        }
    }

    public func addManualCastDevice(
        name: String,
        protocolCode: String,
        endpoint: String
    ) throws -> CastDeviceItem {
        try withHandle { h in
            let ptr = name.withCString { nCStr in
                protocolCode.withCString { pCStr in
                    endpoint.withCString { eCStr in
                        ferrite_cast_add_manual_json(h, nCStr, pCStr, eCStr)
                    }
                }
            }
            return try decodeFFIJSON(ptr)
        }
    }

    public func startCasting(
        deviceId: String,
        streamURL: String,
        title: String,
        logoURL: String?
    ) throws -> CastSessionRecord {
        try withHandle { h in
            let ptr = deviceId.withCString { dCStr in
                streamURL.withCString { uCStr in
                    title.withCString { tCStr in
                        if let logoURL, !logoURL.isEmpty {
                            return logoURL.withCString { lCStr in
                                ferrite_cast_start_json(h, dCStr, uCStr, tCStr, lCStr)
                            }
                        } else {
                            return ferrite_cast_start_json(h, dCStr, uCStr, tCStr, nil)
                        }
                    }
                }
            }
            return try decodeFFIJSON(ptr)
        }
    }

    public func controlCasting(action: String, volume: Float? = nil) throws -> CastSessionRecord {
        try withHandle { h in
            let ptr = action.withCString { aCStr in
                ferrite_cast_control_json(h, aCStr, volume ?? -1.0)
            }
            return try decodeFFIJSON(ptr)
        }
    }

    /// Builds a cross-platform Apple `connectionProxyDictionary` (`macOS`, `iOS`, `tvOS`)
    /// from an `http://`, `https://`, `socks5://`, or `socks5h://` proxy URL.
    public static func makeConnectionProxyDictionary(
        proxyMode: ProxyModePreference,
        proxyURLString: String,
        noProxy: String = ""
    ) -> [AnyHashable: Any]? {
        guard proxyMode != .off else { return nil }
        let trimmed = proxyURLString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let normalized = trimmed.contains("://") ? trimmed : "http://\(trimmed)"
        guard let comps = URLComponents(string: normalized),
              let host = comps.host,
              !host.isEmpty
        else { return nil }

        let scheme = (comps.scheme ?? "http").lowercased()
        let isSocks = scheme.hasPrefix("socks")
        let port = comps.port ?? (isSocks ? 1080 : (scheme == "https" ? 443 : 8080))

        var dict: [AnyHashable: Any] = [:]
        if isSocks {
            dict["SOCKSEnable"] = 1
            dict["SOCKSProxy"] = host
            dict["SOCKSPort"] = port
            if let user = comps.user, !user.isEmpty {
                dict["SOCKSUser"] = user
            }
            if let pass = comps.password {
                dict["SOCKSPassword"] = pass
            }
        } else {
            dict["HTTPEnable"] = 1
            dict["HTTPProxy"] = host
            dict["HTTPPort"] = port
            dict["HTTPSEnable"] = 1
            dict["HTTPSProxy"] = host
            dict["HTTPSPort"] = port
        }
        let exceptions = noProxy
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        if !exceptions.isEmpty {
            dict["ExceptionsList"] = exceptions
        }
        return dict
    }

    // MARK: - Private Helpers

    private func makeConfiguredSession() throws -> (session: URLSession, ephemeral: Bool) {
        guard let st = try? getSettings() else {
            return (URLSession.shared, false)
        }
        let mode = ProxyModePreference.fromCode(st.proxyMode ?? "off")
        let rawUrl = (st.proxyUrl ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if mode == .off {
            return (URLSession.shared, false)
        }
        guard let proxyDict = Self.makeConnectionProxyDictionary(
            proxyMode: mode,
            proxyURLString: rawUrl,
            noProxy: st.noProxy ?? ""
        ) else {
            throw CatalogBridgeError.networkError("Invalid proxy URL configured while proxy mode is \(mode.code)")
        }
        let cfg = URLSessionConfiguration.ephemeral
        cfg.connectionProxyDictionary = proxyDict
        return (URLSession(configuration: cfg), true)
    }

    private func fetchUTF8Text(from url: URL, timeout: TimeInterval) async throws -> String {
        let scheme = url.scheme?.lowercased() ?? ""
        guard scheme == "http" || scheme == "https" else {
            throw CatalogBridgeError.networkError("Only http:// and https:// URLs are permitted")
        }
        var req = URLRequest(url: url)
        req.timeoutInterval = timeout
        req.setValue(FerritePlatform.defaultUserAgent, forHTTPHeaderField: "User-Agent")
        let (session, isEphemeral) = try makeConfiguredSession()
        defer {
            if isEphemeral {
                session.finishTasksAndInvalidate()
            }
        }
        let (data, response) = try await session.data(for: req)
        if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            throw CatalogBridgeError.networkError("Server returned HTTP \(http.statusCode)")
        }
        guard let text = String(data: data, encoding: .utf8) ?? String(data: data, encoding: .isoLatin1) else {
            throw CatalogBridgeError.networkError("Unable to decode response as text")
        }
        return text
    }

    func withHandleInternal<T>(_ body: (OpaquePointer) throws -> T) throws -> T {
        try withHandle(body)
    }

    private func withHandle<T>(_ body: (OpaquePointer) throws -> T) throws -> T {
        lock.lock()
        defer { lock.unlock() }
        guard let h = handle else {
            throw CatalogBridgeError.openFailed
        }
        return try body(h)
    }

    private func decodeFFIJSON<T: Decodable>(_ rawPtr: UnsafeMutablePointer<CChar>?) throws -> T {
        guard let rawPtr else {
            throw CatalogBridgeError.ffiError("Null JSON response from Rust core")
        }
        defer { ferrite_string_free(rawPtr) }
        let jsonStr = String(cString: rawPtr)
        let data = Data(jsonStr.utf8)
        if jsonStr.hasPrefix("{\"error\":") {
            if let env = try? JSONDecoder().decode(FFIErrorEnvelope.self, from: data) {
                throw CatalogBridgeError.ffiError(env.error)
            }
        }
        return try JSONDecoder().decode(T.self, from: data)
    }
}

/// Thread-safe Swift wrapper around `FerriteMcpServerHandle`.
public final class RustMcpServerBridge: @unchecked Sendable {
    private let lock = NSLock()
    private var handle: OpaquePointer?
    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()

    fileprivate init(handle: OpaquePointer) {
        self.handle = handle
    }

    deinit {
        stop()
    }

    public var port: UInt16 {
        lock.lock()
        defer { lock.unlock() }
        guard let h = handle else { return 0 }
        return ferrite_mcp_server_port(h)
    }

    public var endpointURL: String {
        lock.lock()
        defer { lock.unlock() }
        guard let h = handle, let ptr = ferrite_mcp_server_endpoint_url(h) else {
            return "http://127.0.0.1:9876/mcp"
        }
        defer { ferrite_string_free(ptr) }
        return String(cString: ptr)
    }

    public func pollCommands() -> [McpCommandRecord] {
        lock.lock()
        let rawPtr: UnsafeMutablePointer<CChar>? = handle.flatMap { ferrite_mcp_server_poll_commands_json($0) }
        lock.unlock()

        guard let rawPtr else { return [] }
        defer { ferrite_string_free(rawPtr) }
        let jsonStr = String(cString: rawPtr)
        if jsonStr == "[]" || jsonStr.isEmpty {
            return []
        }
        return (try? decoder.decode([McpCommandRecord].self, from: Data(jsonStr.utf8))) ?? []
    }

    public func updatePlayerStatus(_ status: McpPlayerStatusPayload) {
        guard let jsonData = try? encoder.encode(status),
              let jsonStr = String(data: jsonData, encoding: .utf8)
        else {
            return
        }
        lock.lock()
        defer { lock.unlock() }
        guard let h = handle else { return }
        jsonStr.withCString { cStr in
            ferrite_mcp_server_update_status_json(h, cStr)
        }
    }

    public func stop() {
        lock.lock()
        if let h = handle {
            ferrite_mcp_server_stop(h)
            handle = nil
        }
        lock.unlock()
    }
}
