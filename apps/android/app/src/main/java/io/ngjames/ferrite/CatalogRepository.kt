// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.Closeable
import java.io.File
import java.net.HttpURLConnection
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

data class AppSettingsRecord(
    val mcpEnabled: Boolean,
    val mcpPort: Int,
    val mcpAllowLan: Boolean,
    val enginePreference: String,
    val hdrPreference: String,
    val defaultVolume: Float,
    val showDiagnosticsHud: Boolean
)

class CatalogRepository(context: Context) : Closeable {
    private val handle: Long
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
        val raw = String(httpGetBytes(url, 25_000), Charsets.UTF_8)
        importPlaylistText(existingId, name, url, raw)
    }

    suspend fun importXtreamAccount(
        existingId: Long = 0L,
        name: String,
        serverUrl: String,
        username: String,
        password: String
    ): PlaylistSummary = coroutineScope {
        val urlsObj = ensureNoError(NativeBridge.nativeXtreamApiUrlsJson(serverUrl, username, password))
        val authJob = async(Dispatchers.IO) {
            String(httpGetBytes(urlsObj.getString("authUrl"), 20_000), Charsets.UTF_8)
        }
        val catsJob = async(Dispatchers.IO) {
            String(httpGetBytes(urlsObj.getString("categoriesUrl"), 25_000), Charsets.UTF_8)
        }
        val streamsJob = async(Dispatchers.IO) {
            String(httpGetBytes(urlsObj.getString("liveStreamsUrl"), 35_000), Charsets.UTF_8)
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
            val payload = httpGetBytes(epgUrl, 45_000)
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

    private fun parseSettings(o: JSONObject) = AppSettingsRecord(
        mcpEnabled = o.optBoolean("mcpEnabled", false),
        mcpPort = o.optInt("mcpPort", 9876),
        mcpAllowLan = o.optBoolean("mcpAllowLan", false),
        enginePreference = o.optString("enginePreference", "auto"),
        hdrPreference = o.optString("hdrPreference", "auto"),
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
        const val DEFAULT_USER_AGENT = "Ferrite/0.2 (Android)"

        fun httpGetBytes(urlStr: String, timeoutMs: Int): ByteArray {
            val conn = (URL(urlStr).openConnection() as HttpURLConnection).apply {
                connectTimeout = timeoutMs
                readTimeout = timeoutMs
                instanceFollowRedirects = true
                setRequestProperty("User-Agent", DEFAULT_USER_AGENT)
            }
            try {
                val code = conn.responseCode
                if (code !in 200..299) {
                    throw IllegalStateException("HTTP $code from $urlStr")
                }
                return conn.inputStream.use { it.readBytes() }
            } finally {
                conn.disconnect()
            }
        }
    }
}

private fun JSONObject.optNullableString(key: String): String? {
    if (isNull(key) || !has(key)) return null
    val s = optString(key, "")
    return s.ifEmpty { null }
}
