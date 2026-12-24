// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite

import android.content.Context
import android.util.Base64
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.Closeable
import java.io.File
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.URI
import java.net.URL

data class PlaylistSummary(
    val id: Long,
    val name: String,
    val sourceKind: String,
    val sourceUrl: String?,
    val epgUrl: String?,
    val maxConnections: Int,
    val channelCount: Int
)

data class GroupSummary(
    val name: String,
    val channelCount: Int
)

data class ChannelRecord(
    val id: Long,
    val playlistId: Long,
    val name: String,
    val groupName: String,
    val logoUrl: String?,
    val hasCatchup: Boolean,
    val catchupDays: Int,
    var isFavorite: Boolean,
    var preferredStreamIdx: Int,
    var activeUrl: String,
    val activeUserAgent: String?,
    val activeReferer: String?,
    val streamCount: Int
)

data class StreamRoute(
    val index: Int,
    val url: String,
    val label: String?,
    val userAgent: String?,
    val referer: String?
) {
    val displayTitle: String
        get() = if (!label.isNullOrBlank()) label else "Line ${index + 1}"
}

data class NowPlayingItem(
    val channelId: Long,
    val title: String,
    val startTs: Long,
    val stopTs: Long,
    val nextTitle: String?
) {
    fun progress(nowTs: Long): Float {
        val span = (stopTs - startTs).toFloat()
        if (span <= 0f) return 0f
        return ((nowTs - startTs).toFloat() / span).coerceIn(0f, 1f)
    }
}

data class ChannelProgrammeRecord(
    val id: Long,
    val startTs: Long,
    val stopTs: Long,
    val title: String,
    val subtitle: String?,
    val description: String?,
    val isLive: Boolean,
    val catchupUrl: String?
)

data class EpgImportSummary(
    val channelsParsed: Int,
    val programmesImported: Int,
    val matchedChannels: Int
)

data class SmartRouteSelectionInfo(
    val selectedIndex: Int,
    val url: String,
    val viaProxy: Boolean,
    val proxyUrl: String?,
    val ipFamily: String,
    val latencyMs: Long
)

data class CastDeviceRecord(
    val id: String,
    val name: String,
    val protocol: String,
    val protocolName: String,
    val host: String,
    val port: Int
)

data class CastSessionInfo(
    val active: Boolean,
    val deviceId: String?,
    val deviceName: String?,
    val protocol: String?,
    val title: String?,
    val isPlaying: Boolean
)

data class AppSettingsRecord(
    val mcpEnabled: Boolean,
    val mcpPort: Int,
    val mcpAllowLan: Boolean,
    val enginePreference: String,
    val hdrPreference: String,
    val decodeMode: String,
    val hlsMaxHeight: Int,
    val sidebarWidth: Int,
    val backgroundPlayOffscreen: Boolean,
    val subtitlesEnabled: Boolean,
    val preferredSubtitleLanguage: String,
    val subtitleDelayMs: Int,
    val subtitleScale: Float,
    val subtitleBgOpacity: Float,
    val ipStackMode: String,
    val smartRoutingEnabled: Boolean,
    val proxyMode: String,
    val proxyUrl: String,
    val noProxy: String,
    val defaultVolume: Float,
    val showDiagnosticsHud: Boolean
)

class CatalogRepository(context: Context) : Closeable {
    private val handle: Long
    @Volatile
    private var mcpHandle: Long = 0L

    init {
        val dbFile = File(context.filesDir, "ferrite_catalog.db")
        val opened = NativeBridge.nativeStoreOpen(dbFile.absolutePath)
        handle = if (opened != 0L) opened else NativeBridge.nativeStoreOpenInMemory()
    }

    override fun close() {
        stopMcpServer()
        NativeBridge.nativeStoreClose(handle)
    }

    fun importPlaylistText(
        existingId: Long = 0L,
        name: String,
        sourceUrl: String? = null,
        rawText: String
    ): PlaylistSummary {
        val json = NativeBridge.nativeStoreImportPlaylistJson(handle, existingId, name, sourceUrl, rawText)
        return parsePlaylistSummary(ensureNoError(json))
    }

    suspend fun importPlaylistUrl(
        existingId: Long = 0L,
        name: String,
        url: String
    ): PlaylistSummary = withContext(Dispatchers.IO) {
        val st = runCatching { getSettings() }.getOrNull()
        val raw = String(
            httpGetBytes(
                url,
                25_000,
                st?.ipStackMode ?: "auto",
                st?.proxyMode ?: "off",
                st?.proxyUrl ?: "",
                st?.noProxy ?: ""
            ),
            Charsets.UTF_8
        )
        importPlaylistText(existingId, name, url, raw)
    }

    suspend fun importXtreamAccount(
        existingId: Long = 0L,
        name: String,
        serverUrl: String,
        username: String,
        password: String
    ): PlaylistSummary = coroutineScope {
        val st = runCatching { getSettings() }.getOrNull()
        val ipMode = st?.ipStackMode ?: "auto"
        val pMode = st?.proxyMode ?: "off"
        val pUrl = st?.proxyUrl ?: ""
        val noProxy = st?.noProxy ?: ""
        val urlsObj = ensureNoError(NativeBridge.nativeXtreamApiUrlsJson(serverUrl, username, password))
        val authJob = async(Dispatchers.IO) {
            String(httpGetBytes(urlsObj.getString("authUrl"), 20_000, ipMode, pMode, pUrl, noProxy), Charsets.UTF_8)
        }
        val catsJob = async(Dispatchers.IO) {
            String(httpGetBytes(urlsObj.getString("categoriesUrl"), 25_000, ipMode, pMode, pUrl, noProxy), Charsets.UTF_8)
        }
        val streamsJob = async(Dispatchers.IO) {
            String(httpGetBytes(urlsObj.getString("liveStreamsUrl"), 35_000, ipMode, pMode, pUrl, noProxy), Charsets.UTF_8)
        }

        val json = withContext(Dispatchers.IO) {
            NativeBridge.nativeStoreImportXtreamJson(
                handle,
                existingId,
                name,
                serverUrl,
                username,
                password,
                authJob.await(),
                catsJob.await(),
                streamsJob.await()
            )
        }
        parsePlaylistSummary(ensureNoError(json))
    }

    suspend fun syncEpgUrl(epgUrl: String, retainHours: Int = 168): EpgImportSummary =
        withContext(Dispatchers.IO) {
            val st = runCatching { getSettings() }.getOrNull()
            val payload = httpGetBytes(
                epgUrl,
                45_000,
                st?.ipStackMode ?: "auto",
                st?.proxyMode ?: "off",
                st?.proxyUrl ?: "",
                st?.noProxy ?: ""
            )
            val retainFromTs = (System.currentTimeMillis() / 1000L) - retainHours.coerceAtLeast(1) * 3600L
            val obj = ensureNoError(NativeBridge.nativeStoreImportEpgBytesJson(handle, payload, retainFromTs))
            EpgImportSummary(
                channelsParsed = obj.optInt("channelsParsed"),
                programmesImported = obj.optInt("programmesImported"),
                matchedChannels = obj.optInt("matchedChannels")
            )
        }

    fun listPlaylists(): List<PlaylistSummary> {
        val arr = JSONArray(NativeBridge.nativeStoreListPlaylistsJson(handle))
        return (0 until arr.length()).map { parsePlaylistSummary(arr.getJSONObject(it)) }
    }

    fun listGroups(playlistId: Long = 0L): List<GroupSummary> {
        val arr = JSONArray(NativeBridge.nativeStoreListGroupsJson(handle, playlistId))
        return (0 until arr.length()).map { idx ->
            val o = arr.getJSONObject(idx)
            GroupSummary(name = o.getString("name"), channelCount = o.getInt("channelCount"))
        }
    }

    fun listChannels(
        playlistId: Long = 0L,
        groupName: String? = null,
        favoritesOnly: Boolean = false
    ): List<ChannelRecord> {
        val arr = JSONArray(
            NativeBridge.nativeStoreListChannelsJson(handle, playlistId, groupName, favoritesOnly)
        )
        return (0 until arr.length()).map { parseChannel(arr.getJSONObject(it)) }
    }

    fun listChannelsFiltered(
        playlistId: Long = 0L,
        groupName: String? = null,
        favoritesOnly: Boolean = false,
        streamFilter: String? = null,
        searchQuery: String? = null
    ): List<ChannelRecord> {
        val effFilter = streamFilter?.takeIf { it.isNotBlank() && !it.equals("all", ignoreCase = true) }
        val effSearch = searchQuery?.trim()?.takeIf { it.isNotEmpty() }
        val arr = JSONArray(
            NativeBridge.nativeStoreListChannelsFilteredJson(
                handle,
                playlistId,
                groupName,
                favoritesOnly,
                effFilter,
                effSearch
            )
        )
        return (0 until arr.length()).map { parseChannel(arr.getJSONObject(it)) }
    }

    fun searchChannels(query: String, limit: Int = 250): List<ChannelRecord> {
        val arr = JSONArray(NativeBridge.nativeStoreSearchChannelsJson(handle, query, limit))
        return (0 until arr.length()).map { parseChannel(arr.getJSONObject(it)) }
    }

    fun getStreams(channelId: Long): List<StreamRoute> {
        val arr = JSONArray(NativeBridge.nativeStoreGetStreamsJson(handle, channelId))
        return (0 until arr.length()).map { idx ->
            val o = arr.getJSONObject(idx)
            StreamRoute(
                index = o.getInt("index"),
                url = o.getString("url"),
                label = o.optNullableString("label"),
                userAgent = o.optNullableString("userAgent"),
                referer = o.optNullableString("referer")
            )
        }
    }

    fun listNowPlaying(playlistId: Long = 0L, nowTs: Long = System.currentTimeMillis() / 1000L): Map<Long, NowPlayingItem> {
        val arr = JSONArray(NativeBridge.nativeStoreListNowPlayingJson(handle, playlistId, nowTs))
        val out = HashMap<Long, NowPlayingItem>(arr.length())
        for (i in 0 until arr.length()) {
            val o = arr.getJSONObject(i)
            val chId = o.getLong("channelId")
            out[chId] = NowPlayingItem(
                channelId = chId,
                title = o.getString("title"),
                startTs = o.getLong("startTs"),
                stopTs = o.getLong("stopTs"),
                nextTitle = o.optNullableString("nextTitle")
            )
        }
        return out
    }

    fun listChannelProgrammes(channelId: Long, lookbackDays: Int = 3): List<ChannelProgrammeRecord> {
        val now = System.currentTimeMillis() / 1000L
        val fromTs = now - lookbackDays.coerceAtLeast(1) * 86_400L
        val toTs = now + 2 * 86_400L
        val arr = JSONArray(
            NativeBridge.nativeStoreListChannelProgrammesJson(handle, channelId, fromTs, toTs, now)
        )
        return (0 until arr.length()).map { idx ->
            val o = arr.getJSONObject(idx)
            ChannelProgrammeRecord(
                id = o.getLong("id"),
                startTs = o.getLong("startTs"),
                stopTs = o.getLong("stopTs"),
                title = o.getString("title"),
                subtitle = o.optNullableString("subtitle"),
                description = o.optNullableString("description"),
                isLive = o.optBoolean("isLive"),
                catchupUrl = o.optNullableString("catchupUrl")
            )
        }
    }

    fun setFavorite(channelId: Long, isFavorite: Boolean) {
        NativeBridge.nativeStoreSetFavorite(handle, channelId, isFavorite)
    }

    fun setPreferredStream(channelId: Long, streamIdx: Int) {
        NativeBridge.nativeStoreSetPreferredStream(handle, channelId, streamIdx)
    }

    fun deletePlaylist(playlistId: Long) {
        NativeBridge.nativeStoreDeletePlaylist(handle, playlistId)
    }

    // MARK: - Smart Route Probing, Failover & AirPlay / DLNA / Google Cast

    fun selectSmartRoute(channelId: Long, preferredIdx: Int, timeoutMs: Int = 850): SmartRouteSelectionInfo? =
        runCatching {
            val o = ensureNoError(NativeBridge.nativeSmartRouteSelectJson(handle, channelId, preferredIdx, timeoutMs))
            SmartRouteSelectionInfo(
                selectedIndex = o.optInt("selectedIndex", preferredIdx),
                url = o.getString("url"),
                viaProxy = o.optBoolean("viaProxy", false),
                proxyUrl = o.optNullableString("proxyUrl"),
                ipFamily = o.optString("ipFamily", "Auto"),
                latencyMs = o.optLong("latencyMs", 0L)
            )
        }.getOrNull()

    fun reportSmartRoute(url: String, success: Boolean, latencyMs: Long, usedProxy: Boolean) {
        NativeBridge.nativeSmartRouteReport(handle, url, success, latencyMs, usedProxy)
    }

    fun selectFailoverRouteIndex(channelId: Long, failedIdx: Int): Int =
        runCatching {
            val o = ensureNoError(NativeBridge.nativeSmartRouteFailoverJson(handle, channelId, failedIdx))
            o.optInt("selectedIndex", -1)
        }.getOrDefault(-1)

    fun discoverCastDevices(timeoutMs: Int = 1200): Pair<List<CastDeviceRecord>, CastSessionInfo> {
        val root = ensureNoError(NativeBridge.nativeCastDiscoverJson(handle, timeoutMs))
        val devsArr = root.optJSONArray("devices") ?: JSONArray()
        val list = (0 until devsArr.length()).map { i ->
            val d = devsArr.getJSONObject(i)
            CastDeviceRecord(
                id = d.getString("id"),
                name = d.getString("name"),
                protocol = d.optString("protocol", "dlna"),
                protocolName = d.optString("protocolName", "DLNA"),
                host = d.optString("host", ""),
                port = d.optInt("port", 0)
            )
        }
        val s = root.optJSONObject("session") ?: JSONObject()
        return list to parseCastSession(s)
    }

    fun addManualCastDevice(name: String, protocol: String, endpoint: String): CastDeviceRecord {
        val d = ensureNoError(NativeBridge.nativeCastAddManualJson(handle, name, protocol, endpoint))
        return CastDeviceRecord(
            id = d.getString("id"),
            name = d.getString("name"),
            protocol = d.optString("protocol", protocol),
            protocolName = d.optString("protocolName", protocol.uppercase()),
            host = d.optString("host", ""),
            port = d.optInt("port", 0)
        )
    }

    fun startCasting(deviceId: String, streamUrl: String, title: String, logoUrl: String?): CastSessionInfo {
        val s = ensureNoError(NativeBridge.nativeCastStartJson(handle, deviceId, streamUrl, title, logoUrl))
        return parseCastSession(s)
    }

    fun controlCasting(action: String, volume: Float = -1f): CastSessionInfo {
        val s = ensureNoError(NativeBridge.nativeCastControlJson(handle, action, volume))
        return parseCastSession(s)
    }

    private fun parseCastSession(s: JSONObject) = CastSessionInfo(
        active = s.optBoolean("active", false),
        deviceId = s.optNullableString("deviceId"),
        deviceName = s.optNullableString("deviceName"),
        protocol = s.optNullableString("protocol"),
        title = s.optNullableString("title"),
        isPlaying = s.optBoolean("isPlaying", false)
    )

    val isMcpRunning: Boolean
        get() = mcpHandle != 0L

    val mcpPort: Int
        get() = if (mcpHandle != 0L) NativeBridge.nativeMcpPort(mcpHandle) else 9876

    val mcpEndpointUrl: String
        get() = if (mcpHandle != 0L) NativeBridge.nativeMcpEndpointUrl(mcpHandle) else "http://127.0.0.1:9876/mcp"

    fun getSettings(): AppSettingsRecord =
        parseSettings(ensureNoError(NativeBridge.nativeStoreGetSettingsJson(handle)))

    fun updateSettings(patchJson: String): AppSettingsRecord =
        parseSettings(ensureNoError(NativeBridge.nativeStoreUpdateSettingsJson(handle, patchJson)))

    fun startMcpServer(port: Int = 9876, allowLan: Boolean = false): Boolean {
        stopMcpServer()
        val started = NativeBridge.nativeMcpStart(handle, port, allowLan)
        mcpHandle = started
        return started != 0L
    }

    fun stopMcpServer() {
        if (mcpHandle != 0L) {
            NativeBridge.nativeMcpStop(mcpHandle)
            mcpHandle = 0L
        }
    }

    fun pollMcpCommands(): JSONArray {
        if (mcpHandle == 0L) return JSONArray()
        val raw = NativeBridge.nativeMcpPollCommandsJson(mcpHandle)
        return if (raw == "[]" || raw.isBlank()) JSONArray() else JSONArray(raw)
    }

    fun updateMcpStatus(statusJson: String) {
        if (mcpHandle != 0L) {
            NativeBridge.nativeMcpUpdateStatusJson(mcpHandle, statusJson)
        }
    }

    // v0.3 Universal Media Player helpers
    fun getRawSettingsJson(): JSONObject = JSONObject(NativeBridge.nativeStoreGetSettingsJson(handle))
    fun exportBackupJson(): String = NativeBridge.nativeStoreExportBackupJson(handle)
    fun importBackupJson(rawJson: String, merge: Boolean = true): JSONObject =
        JSONObject(NativeBridge.nativeStoreImportBackupJson(handle, rawJson, merge))
    fun pushCloudSync(): String = NativeBridge.nativeCloudSyncPushJson(handle)
    fun pullCloudSync(): String = NativeBridge.nativeCloudSyncPullJson(handle)
    fun listTvGuideGrid(playlistId: Long = 0L, fromTs: Long, toTs: Long, nowTs: Long, maxChannels: Int = 40): JSONArray =
        JSONArray(NativeBridge.nativeStoreTvGuideGridJson(handle, playlistId, null, fromTs, toTs, nowTs, maxChannels))
    fun listMediaShares(): JSONArray = JSONArray(NativeBridge.nativeLibraryListSharesJson(handle))
    fun upsertMediaShare(shareJson: String): JSONObject =
        JSONObject(NativeBridge.nativeLibraryUpsertShareJson(handle, shareJson))
    fun deleteMediaShare(shareId: Long): Boolean =
        NativeBridge.nativeLibraryDeleteShare(handle, shareId) == 0
    fun scanMediaShare(shareId: Long): JSONObject =
        JSONObject(NativeBridge.nativeLibraryScanShareJson(handle, shareId))
    fun importLocalMediaPath(pathOrUrl: String, titleHint: String? = null): JSONObject =
        JSONObject(NativeBridge.nativeLibraryImportLocalPathJson(handle, pathOrUrl, titleHint))
    fun listMediaItems(
        mediaKind: String? = null,
        continueWatching: Boolean = false,
        favoritesOnly: Boolean = false,
        limit: Int = 150
    ): JSONArray =
        JSONArray(NativeBridge.nativeLibraryListItemsJson(handle, mediaKind, 0L, continueWatching, favoritesOnly, limit))
    fun searchMediaItems(query: String, limit: Int = 150): JSONArray =
        JSONArray(NativeBridge.nativeLibrarySearchItemsJson(handle, query, limit))
    fun setMediaItemFavorite(itemId: Long, isFavorite: Boolean): Boolean =
        NativeBridge.nativeLibrarySetFavorite(handle, itemId, isFavorite) == 0
    fun deleteMediaItem(itemId: Long): Boolean =
        NativeBridge.nativeLibraryDeleteItem(handle, itemId) == 0
    fun clearMediaItems(shareId: Long = 0L): Int =
        NativeBridge.nativeLibraryClearItems(handle, shareId).coerceAtLeast(0)
    fun updateMediaProgress(itemId: Long, positionMs: Long, durationMs: Long, markWatched: Int = -1): Boolean =
        NativeBridge.nativeLibraryUpdateProgress(handle, itemId, positionMs, durationMs, markWatched) == 0
    fun enrichMediaItem(itemId: Long): JSONObject =
        JSONObject(NativeBridge.nativeLibraryEnrichItemJson(handle, itemId))
    fun searchOpenSubtitles(query: String, language: String = "en"): JSONArray =
        JSONArray(NativeBridge.nativeSubtitlesSearchOpenSubtitlesJson(handle, query, null, language))
    fun downloadOpenSubtitlesText(idOrUrl: String): String? =
        NativeBridge.nativeSubtitlesDownloadOpenSubtitlesText(handle, idOrUrl)
    fun resolveSkipSegments(itemId: Long): JSONObject =
        JSONObject(NativeBridge.nativeLibraryResolveSkipSegmentsJson(handle, itemId))
    fun listCollections(): JSONArray = JSONArray(NativeBridge.nativeCollectionsListJson(handle))
    fun upsertCollection(json: String): JSONObject = JSONObject(NativeBridge.nativeCollectionsUpsertJson(handle, json))
    fun removeCollectionItem(collectionId: Long, itemKind: String, targetId: Long): Boolean =
        NativeBridge.nativeCollectionsRemoveItem(handle, collectionId, itemKind, targetId) == 0
    fun deleteCollection(collectionId: Long): Boolean =
        NativeBridge.nativeCollectionsDelete(handle, collectionId) == 0
    fun setParentalPin(pin: String): Int = NativeBridge.nativeParentalSetPin(handle, pin)
    fun verifyParentalPin(pin: String): Boolean = NativeBridge.nativeParentalVerifyPin(handle, pin)
    fun discoverSendToTvPeers(timeoutMs: Int = 900): JSONArray =
        JSONArray(NativeBridge.nativeSendToTvDiscoverPeersJson(timeoutMs))
    fun pushToTvPeer(endpoint: String, url: String, title: String): String {
        val body = JSONObject().put("url", url).put("title", title).toString()
        return NativeBridge.nativeSendToTvPushJson(handle, endpoint, body)
    }
    fun listPlugins(): JSONArray = JSONArray(NativeBridge.nativePluginsListJson(handle))
    fun setPluginEnabled(identifier: String, enabled: Boolean): Int =
        NativeBridge.nativePluginsSetEnabled(handle, identifier, enabled)
    fun triggerPlugin(identifier: String, actionId: String, payloadJson: String = "{}"): JSONObject =
        JSONObject(NativeBridge.nativePluginsTriggerJson(handle, identifier, actionId, payloadJson))

    private fun parseSettings(o: JSONObject) = AppSettingsRecord(
        mcpEnabled = o.optBoolean("mcpEnabled", false),
        mcpPort = o.optInt("mcpPort", 9876),
        mcpAllowLan = o.optBoolean("mcpAllowLan", false),
        enginePreference = o.optString("enginePreference", "auto"),
        hdrPreference = o.optString("hdrPreference", "auto"),
        decodeMode = o.optString("decodeMode", "auto"),
        hlsMaxHeight = o.optInt("hlsMaxHeight", 0).coerceAtLeast(0),
        sidebarWidth = o.optInt("sidebarWidth", 240).coerceIn(160, 520),
        backgroundPlayOffscreen = o.optBoolean("backgroundPlayOffscreen", false),
        subtitlesEnabled = o.optBoolean("subtitlesEnabled", false),
        preferredSubtitleLanguage = o.optString("preferredSubtitleLanguage", ""),
        subtitleDelayMs = o.optInt("subtitleDelayMs", 0),
        subtitleScale = o.optDouble("subtitleScale", 1.0).toFloat(),
        subtitleBgOpacity = o.optDouble("subtitleBgOpacity", 0.68).toFloat(),
        ipStackMode = o.optString("ipStackMode", "auto"),
        smartRoutingEnabled = o.optBoolean("smartRoutingEnabled", true),
        proxyMode = o.optString("proxyMode", "off"),
        proxyUrl = o.optString("proxyUrl", ""),
        noProxy = o.optString("noProxy", "localhost,127.0.0.1,::1,.local,.lan"),
        defaultVolume = o.optDouble("defaultVolume", 1.0).toFloat(),
        showDiagnosticsHud = o.optBoolean("showDiagnosticsHud", true)
    )

    private fun ensureNoError(json: String): JSONObject {
        val obj = JSONObject(json)
        if (obj.has("error")) {
            throw IllegalStateException(obj.getString("error"))
        }
        return obj
    }

    private fun parsePlaylistSummary(o: JSONObject) = PlaylistSummary(
        id = o.getLong("id"),
        name = o.getString("name"),
        sourceKind = o.optString("sourceKind", "m3u"),
        sourceUrl = o.optNullableString("sourceUrl"),
        epgUrl = o.optNullableString("epgUrl"),
        maxConnections = o.optInt("maxConnections", 1),
        channelCount = o.optInt("channelCount", 0)
    )

    private fun parseChannel(o: JSONObject) = ChannelRecord(
        id = o.getLong("id"),
        playlistId = o.getLong("playlistId"),
        name = o.getString("name"),
        groupName = o.optString("groupName", "General"),
        logoUrl = o.optNullableString("logoUrl"),
        hasCatchup = o.optBoolean("hasCatchup"),
        catchupDays = o.optInt("catchupDays"),
        isFavorite = o.optBoolean("isFavorite"),
        preferredStreamIdx = o.optInt("preferredStreamIdx"),
        activeUrl = o.getString("activeUrl"),
        activeUserAgent = o.optNullableString("activeUserAgent"),
        activeReferer = o.optNullableString("activeReferer"),
        streamCount = o.optInt("streamCount", 1)
    )

    companion object {
        const val DEFAULT_USER_AGENT = "Ferrite/0.3 (Android)"

        fun classifyStreamProtocol(url: String): String {
            val lower = url.trim().lowercase()
            val pathPart = lower.substringBefore('?')
            return when {
                lower.startsWith("udp://") || lower.startsWith("rtp://") -> "udp"
                pathPart.endsWith(".m3u8") || pathPart.endsWith(".m3u") || lower.contains(".m3u8?") -> "m3u8"
                pathPart.endsWith(".ts") || pathPart.endsWith(".mts") || pathPart.endsWith(".m2ts") -> "ts"
                pathPart.endsWith(".mpd") -> "dash"
                else -> "http"
            }
        }

        private fun isNoProxyHost(host: String, noProxy: String): Boolean {
            val h = host.trim().lowercase()
            if (h.isEmpty() || noProxy.isBlank()) return false
            for (raw in noProxy.split(',')) {
                val entry = raw.trim().lowercase()
                if (entry.isEmpty()) continue
                if (entry == "*" || h == entry) return true
                if (entry.startsWith(".") && h.endsWith(entry)) return true
                if (!entry.startsWith(".") && h.endsWith(".$entry")) return true
            }
            return false
        }

        fun openConnectionWithPolicy(
            urlStr: String,
            timeoutMs: Int,
            ipStackMode: String = "auto",
            proxyMode: String = "off",
            proxyUrl: String = "",
            userAgent: String? = null,
            referer: String? = null,
            noProxy: String = ""
        ): HttpURLConnection {
            val trimmedUrl = urlStr.trim()
            val parsedOrig = URI(trimmedUrl)
            val origScheme = parsedOrig.scheme?.lowercase() ?: ""
            if (origScheme != "http" && origScheme != "https") {
                throw IllegalArgumentException("Only http:// and https:// URLs are supported")
            }
            if (userAgent != null && (userAgent.contains('\r') || userAgent.contains('\n'))) {
                throw IllegalArgumentException("Invalid User-Agent header")
            }
            if (referer != null && (referer.contains('\r') || referer.contains('\n'))) {
                throw IllegalArgumentException("Invalid Referer header")
            }

            var targetUrlStr = trimmedUrl
            var originalHostHeader: String? = null

            val targetHost = parsedOrig.host ?: ""
            val wantProxy = !proxyMode.equals("off", ignoreCase = true) && !isNoProxyHost(targetHost, noProxy)
            var javaProxy = Proxy.NO_PROXY
            var proxyBasicAuth: String? = null

            if (wantProxy) {
                val trimmedProxy = proxyUrl.trim()
                if (trimmedProxy.isEmpty()) {
                    if (proxyMode.equals("all", ignoreCase = true)) {
                        throw IllegalStateException("Proxy mode is 'all' but no proxy URL is configured")
                    }
                } else {
                    val normalized = if (trimmedProxy.contains("://")) trimmedProxy else "http://$trimmedProxy"
                    val uri = try {
                        URI(normalized)
                    } catch (e: Exception) {
                        throw IllegalStateException("Invalid proxy URL: ${e.message}")
                    }
                    val scheme = (uri.scheme ?: "http").lowercase()
                    val pHost = uri.host
                    if (pHost.isNullOrBlank()) {
                        throw IllegalStateException("Invalid proxy URL: missing host")
                    }
                    val pPort = if (uri.port > 0) uri.port else if (scheme.startsWith("socks")) 1080 else 8080
                    val type = if (scheme.startsWith("socks")) Proxy.Type.SOCKS else Proxy.Type.HTTP
                    javaProxy = Proxy(type, InetSocketAddress(pHost, pPort))
                    if (type == Proxy.Type.HTTP && !uri.userInfo.isNullOrBlank()) {
                        val b64 = Base64.encodeToString(uri.userInfo.toByteArray(Charsets.UTF_8), Base64.NO_WRAP)
                        proxyBasicAuth = "Basic $b64"
                    }
                }
            } else if (trimmedUrl.startsWith("http://") && !ipStackMode.equals("auto", ignoreCase = true)) {
                runCatching {
                    val host = parsedOrig.host
                    if (!host.isNullOrBlank() && !host.startsWith("[")) {
                        val all = InetAddress.getAllByName(host)
                        val picked: InetAddress? = when (ipStackMode.lowercase()) {
                            "ipv4_only" -> all.firstOrNull { it is Inet4Address }
                                ?: throw IllegalStateException("No IPv4 record for $host under ipv4_only policy")
                            "ipv6_only" -> all.firstOrNull { it is Inet6Address }
                                ?: throw IllegalStateException("No IPv6 record for $host under ipv6_only policy")
                            "prefer_ipv6" -> all.firstOrNull { it is Inet6Address } ?: all.firstOrNull()
                            "prefer_ipv4" -> all.firstOrNull { it is Inet4Address } ?: all.firstOrNull()
                            else -> null
                        }
                        val ipLit = formatIpHostLiteral(picked)
                        if (ipLit != null) {
                            val portSuffix = if (parsedOrig.port > 0) ":${parsedOrig.port}" else ""
                            originalHostHeader = "$host$portSuffix"
                            val pathPart = (parsedOrig.rawPath?.ifEmpty { "/" } ?: "/") + (parsedOrig.rawQuery?.let { "?$it" } ?: "")
                            targetUrlStr = "http://$ipLit$portSuffix$pathPart"
                        }
                    }
                }.onFailure { err ->
                    if (err is IllegalStateException) throw err
                }
            }

            return (URL(targetUrlStr).openConnection(javaProxy) as HttpURLConnection).apply {
                connectTimeout = timeoutMs
                readTimeout = timeoutMs
                instanceFollowRedirects = true
                useCaches = false
                setRequestProperty("User-Agent", userAgent?.takeIf { it.isNotBlank() } ?: DEFAULT_USER_AGENT)
                if (!referer.isNullOrBlank()) setRequestProperty("Referer", referer)
                if (originalHostHeader != null) setRequestProperty("Host", originalHostHeader)
                if (proxyBasicAuth != null) setRequestProperty("Proxy-Authorization", proxyBasicAuth)
            }
        }

        fun httpGetBytes(
            urlStr: String,
            timeoutMs: Int,
            ipStackMode: String = "auto",
            proxyMode: String = "off",
            proxyUrl: String = "",
            noProxy: String = ""
        ): ByteArray {
            val conn = openConnectionWithPolicy(urlStr, timeoutMs, ipStackMode, proxyMode, proxyUrl, noProxy = noProxy)
            try {
                val code = conn.responseCode
                if (code !in 200..299) {
                    throw IllegalStateException("HTTP $code from $urlStr")
                }
                return conn.inputStream.use { readBoundedResponse(it) }
            } finally {
                conn.disconnect()
            }
        }

        internal fun formatIpHostLiteral(address: InetAddress?): String? {
            val hostAddr = address?.hostAddress?.takeIf { it.isNotBlank() } ?: return null
            return if (address is Inet6Address) {
                val bare = hostAddr.substringBefore('%')
                if (bare.isBlank()) null else "[$bare]"
            } else {
                hostAddr
            }
        }

        internal fun readLocalPlaylist(input: java.io.InputStream?): String? {
            val stream = input ?: throw java.io.IOException("Cannot open document")
            return stream.buffered().use {
                val prefix = ByteArray(64)
                it.mark(prefix.size)
                var count = 0
                while (count < prefix.size) {
                    val n = it.read(prefix, count, prefix.size - count)
                    if (n <= 0) break
                    count += n
                }
                if (count == 0) throw java.io.IOException("Empty document")
                val header = String(prefix, 0, count, Charsets.UTF_8).trimStart('\uFEFF').trimStart()
                if (!header.startsWith("#EXTM3U", ignoreCase = true)) return@use null
                it.reset()
                String(readBoundedResponse(it), Charsets.UTF_8)
            }
        }

        internal fun readBoundedResponse(inp: java.io.InputStream): ByteArray {
            val maxBytes = 32 * 1024 * 1024
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(16_384)
            var total = 0
            while (true) {
                val n = inp.read(buf)
                if (n <= 0) break
                total += n
                if (total > maxBytes) throw java.io.IOException("HTTP response exceeded 32 MiB limit")
                out.write(buf, 0, n)
            }
            return out.toByteArray()
        }

        fun getEngineCapabilitiesJson(): JSONObject {
            return runCatching { JSONObject(NativeBridge.nativeEngineCapabilitiesJson()) }
                .getOrElse { JSONObject() }
        }
    }
}

private fun JSONObject.optNullableString(key: String): String? {
    if (isNull(key) || !has(key)) return null
    val s = optString(key, "")
    return s.ifEmpty { null }
}
