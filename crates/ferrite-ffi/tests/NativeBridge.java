// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// End-to-end JVM JNI verification harness testing `io.ngjames.ferrite.NativeBridge`
// against `libferrite_ffi.so` in a live JVM (`javac` + `java -ea`).

package io.ngjames.ferrite;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;

public final class NativeBridge {
    static {
        System.loadLibrary("ferrite_ffi");
    }

    public static native int nativeProbeStream(String url, String contentType, byte[] initialBytes);

    public static native long nativeStoreOpen(String dbPath);
    public static native long nativeStoreOpenInMemory();
    public static native void nativeStoreClose(long storeHandle);

    public static native String nativeXtreamApiUrlsJson(String serverUrl, String username, String password);
    public static native String nativeStoreImportPlaylistJson(
        long storeHandle, long existingId, String name, String sourceUrl, String rawText
    );
    public static native String nativeStoreImportXtreamJson(
        long storeHandle, long existingId, String name, String serverUrl,
        String username, String password, String authJson, String categoriesJson, String liveStreamsJson
    );
    public static native String nativeStoreImportEpgBytesJson(
        long storeHandle, byte[] epgBytes, long retainFromTs
    );
    public static native String nativeStoreListPlaylistsJson(long storeHandle);
    public static native String nativeStoreListGroupsJson(long storeHandle, long playlistId);
    public static native String nativeStoreListChannelsJson(
        long storeHandle, long playlistId, String groupName, boolean favoritesOnly
    );
    public static native String nativeStoreListChannelsFilteredJson(
        long storeHandle, long playlistId, String groupName, boolean favoritesOnly,
        String streamFilter, String searchQuery
    );
    public static native String nativeStoreSearchChannelsJson(long storeHandle, String query, int limit);
    public static native String nativeStoreGetStreamsJson(long storeHandle, long channelId);
    public static native String nativeStoreListNowPlayingJson(long storeHandle, long playlistId, long nowTs);
    public static native String nativeStoreListChannelProgrammesJson(
        long storeHandle, long channelId, long fromTs, long toTs, long nowTs
    );
    public static native String nativeStoreSearchProgrammesJson(
        long storeHandle, String query, long nowTs, int limit
    );
    public static native String nativeStoreResolveCatchupUrl(
        long storeHandle, long channelId, long startTs, long stopTs, long nowTs
    );
    public static native int nativeStoreSetFavorite(long storeHandle, long channelId, boolean isFavorite);
    public static native int nativeStoreSetPreferredStream(long storeHandle, long channelId, int streamIdx);
    public static native int nativeStoreDeletePlaylist(long storeHandle, long playlistId);

    public static native long nativeHlsCreate(int liveEdgeSegments);
    public static native String nativeHlsIngestJson(
        long hlsHandle, String manifestUrl, String manifestText, long maxBandwidthBps
    );
    public static native String nativeHlsIngestWithHdrJson(
        long hlsHandle, String manifestUrl, String manifestText, long maxBandwidthBps, String hdrPreference
    );
    public static native String nativeHlsIngestWithOptionsJson(
        long hlsHandle, String manifestUrl, String manifestText, long maxBandwidthBps,
        int maxHeight, String hdrPreference
    );
    public static native String nativeHlsParseVariantsJson(String manifestUrl, String manifestText);
    public static native String nativeHlsParseSubtitlesJson(String manifestUrl, String manifestText);
    public static native void nativeHlsDestroy(long hlsHandle);

    public static native long nativeSessionCreate(String url, double targetBufferMs);
    public static native int nativeSessionSetFmp4Init(long sessionHandle, byte[] data);
    public static native long nativeSessionStartUdp(String udpOrRtpUrl, double targetBufferMs);
    public static native long nativeSessionStartUdpWithIpStack(
        String udpOrRtpUrl, double targetBufferMs, String ipStackMode
    );
    public static native void nativeSessionNotifySegment(long sessionHandle, boolean discontinuity);
    public static native int nativeSessionPush(long sessionHandle, byte[] chunk, int offset, int length);
    public static native int nativeSessionFlush(long sessionHandle);
    public static native int nativeSessionDrainDirect(long sessionHandle, ByteBuffer directBuf);
    public static native float nativeSessionRecommendedRate(
        long sessionHandle, double bufferedMs, double dtSecs
    );
    public static native String nativeSessionStatsJson(long sessionHandle);
    public static native String nativeSessionFormatStatsJson(long sessionHandle, String audioOutputMode);
    public static native String nativeSessionGetAudioTracksJson(long sessionHandle);
    public static native int nativeSessionSelectAudioTrack(long sessionHandle, int trackIndex);
    public static native String nativeSessionGetSubtitleTracksJson(long sessionHandle);
    public static native int nativeSessionSelectSubtitleTrack(long sessionHandle, int trackIndex);
    public static native int nativeSessionRegisterExternalSubtitle(
        long sessionHandle, String label, String language, String formatCode
    );
    public static native int nativeSessionPushSubtitleText(
        long sessionHandle, String rawUtf8, long basePts90k
    );
    public static native void nativeSessionDestroy(long sessionHandle);

    public static native String nativeStoreGetSettingsJson(long storeHandle);
    public static native String nativeStoreUpdateSettingsJson(long storeHandle, String patchJson);
    public static native long nativeMcpStart(long storeHandle, int port, boolean allowLan);
    public static native void nativeMcpStop(long mcpHandle);
    public static native int nativeMcpPort(long mcpHandle);
    public static native String nativeMcpEndpointUrl(long mcpHandle);
    public static native String nativeMcpPollCommandsJson(long mcpHandle);
    public static native void nativeMcpUpdateStatusJson(long mcpHandle, String statusJson);

    public static native String nativeSmartRouteSelectJson(
        long storeHandle, long channelId, int preferredIdx, int timeoutMs
    );
    public static native void nativeSmartRouteReport(
        long storeHandle, String url, boolean success, long latencyMs, boolean usedProxy
    );
    public static native String nativeSmartRouteFailoverJson(
        long storeHandle, long channelId, int failedIdx
    );
    public static native String nativeCastDiscoverJson(long storeHandle, int timeoutMs);
    public static native String nativeCastAddManualJson(
        long storeHandle, String name, String protocol, String endpoint
    );
    public static native String nativeCastStartJson(
        long storeHandle, String deviceId, String streamUrl, String title, String logoUrl
    );
    public static native String nativeCastControlJson(
        long storeHandle, String action, float volume
    );

    // v0.3 Universal Media Player JNI
    public static native String nativeStoreTvGuideGridJson(
        long storeHandle, long playlistId, String groupName, long fromTs, long toTs, long nowTs, int maxChannels
    );
    public static native String nativeStoreExportBackupJson(long storeHandle);
    public static native String nativeStoreImportBackupJson(long storeHandle, String rawJson, boolean merge);
    public static native String nativeCloudSyncPushJson(long storeHandle);
    public static native String nativeCloudSyncPullJson(long storeHandle);
    public static native String nativeLibraryUpsertShareJson(long storeHandle, String shareJson);
    public static native String nativeLibraryListSharesJson(long storeHandle);
    public static native int nativeLibraryDeleteShare(long storeHandle, long shareId);
    public static native String nativeLibraryScanShareJson(long storeHandle, long shareId);
    public static native String nativeLibraryImportLocalPathJson(long storeHandle, String pathOrUrl, String titleHint);
    public static native String nativeLibraryListItemsJson(
        long storeHandle, String mediaKind, long shareId, boolean continueWatching, boolean favoritesOnly, int limit
    );
    public static native String nativeLibrarySearchItemsJson(
        long storeHandle, String query, int limit
    );
    public static native int nativeLibrarySetFavorite(
        long storeHandle, long itemId, boolean isFavorite
    );
    public static native int nativeLibraryDeleteItem(
        long storeHandle, long itemId
    );
    public static native int nativeLibraryClearItems(
        long storeHandle, long shareId
    );
    public static native int nativeLibraryUpdateProgress(
        long storeHandle, long itemId, long positionMs, long durationMs, int markWatched
    );
    public static native String nativeLibraryEnrichItemJson(long storeHandle, long itemId);
    public static native String nativeSubtitlesSearchOpenSubtitlesJson(
        long storeHandle, String query, String imdbId, String language
    );
    public static native String nativeSubtitlesDownloadOpenSubtitlesText(long storeHandle, String idOrUrl);
    public static native String nativeLibraryResolveSkipSegmentsJson(long storeHandle, long itemId);
    public static native String nativeTraktScrobbleJson(
        long storeHandle, long itemId, String action, float progressPct
    );
    public static native String nativeCollectionsListJson(long storeHandle);
    public static native String nativeCollectionsUpsertJson(long storeHandle, String collectionJson);
    public static native int nativeCollectionsAddItem(
        long storeHandle, long collectionId, String itemKind, long targetId
    );
    public static native int nativeCollectionsRemoveItem(
        long storeHandle, long collectionId, String itemKind, long targetId
    );
    public static native String nativeCollectionsListItemsJson(
        long storeHandle, long collectionId
    );
    public static native int nativeCollectionsDelete(
        long storeHandle, long collectionId
    );
    public static native int nativeParentalSetPin(long storeHandle, String pin);
    public static native boolean nativeParentalVerifyPin(long storeHandle, String pin);
    public static native String nativeSendToTvDiscoverPeersJson(int timeoutMs);
    public static native String nativeSendToTvPushJson(long storeHandle, String targetEndpoint, String payloadJson);
    public static native String nativePluginsListJson(long storeHandle);
    public static native String nativePluginsInstallJson(long storeHandle, String manifestJson);
    public static native int nativePluginsSetEnabled(long storeHandle, String identifier, boolean enabled);
    public static native String nativePluginsTriggerJson(
        long storeHandle, String identifier, String actionId, String payloadJson
    );
    public static native String nativeEngineCapabilitiesJson();

    public static void main(String[] args) throws Exception {
        // 1. Probe routing + HLS Variant Discovery, Resolution Cap (Auto=0 vs 1080p vs 720p), HDR & Subtitles
        assert nativeProbeStream("http://x.test/live.ts", null, null) == 1;
        assert nativeProbeStream("https://x.test/index.m3u8", null, null) == 2;
        assert nativeProbeStream("https://x.test/live.flv", null, null) == 3;
        assert nativeProbeStream("rtp://@239.255.0.1:5000", null, null) == 4;

        long hls = nativeHlsCreate(2);
        assert hls != 0L;
        String masterHls = "#EXTM3U\n"
            + "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"Traditional Chinese\",LANGUAGE=\"zh\",DEFAULT=YES,URI=\"zh.m3u8\"\n"
            + "#EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1280x720,VIDEO-RANGE=SDR,CODECS=\"avc1.64001f,mp4a.40.2\",SUBTITLES=\"subs\"\n"
            + "720p.m3u8\n"
            + "#EXT-X-STREAM-INF:BANDWIDTH=5200000,RESOLUTION=1920x1080,VIDEO-RANGE=SDR,CODECS=\"avc1.640028,mp4a.40.2\",SUBTITLES=\"subs\"\n"
            + "1080p.m3u8\n"
            + "#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=3840x2160,VIDEO-RANGE=SDR,CODECS=\"hvc1.1.6.L150.B0,mp4a.40.2\",SUBTITLES=\"subs\"\n"
            + "sdr.m3u8\n"
            + "#EXT-X-STREAM-INF:BANDWIDTH=12000000,RESOLUTION=3840x2160,VIDEO-RANGE=PQ,CODECS=\"hvc1.2.4.L153.B0,ec-3\",SUBTITLES=\"subs\"\n"
            + "hdr10.m3u8\n";

        String variants = nativeHlsParseVariantsJson("https://x.test/master.m3u8", masterHls);
        assert variants.contains("\"height\":2160") && variants.contains("\"height\":1080") && variants.contains("\"height\":720")
            : "Unexpected HLS variants: " + variants;

        String autoHdr = nativeHlsIngestWithOptionsJson(hls, "https://x.test/master.m3u8", masterHls, 0L, 0, "hdr10");
        assert autoHdr.contains("hdr10.m3u8") && autoHdr.contains("\"videoRange\":\"PQ\"") : "Unexpected Auto HLS variant: " + autoHdr;

        String cap1080 = nativeHlsIngestWithOptionsJson(hls, "https://x.test/master.m3u8", masterHls, 0L, 1080, "auto");
        assert cap1080.contains("1080p.m3u8") && cap1080.contains("\"height\":1080") : "Unexpected 1080p capped variant: " + cap1080;

        String cap720 = nativeHlsIngestWithOptionsJson(hls, "https://x.test/master.m3u8", masterHls, 0L, 720, "auto");
        assert cap720.contains("720p.m3u8") && cap720.contains("\"height\":720") : "Unexpected 720p capped variant: " + cap720;

        String sdrVar = nativeHlsIngestWithHdrJson(hls, "https://x.test/master.m3u8", masterHls, 0L, "sdr");
        assert sdrVar.contains("sdr.m3u8") : "Unexpected HLS SDR variant: " + sdrVar;
        String subRends = nativeHlsParseSubtitlesJson("https://x.test/master.m3u8", masterHls);
        assert subRends.contains("https://x.test/zh.m3u8") : "Unexpected HLS subtitle renditions: " + subRends;
        String mediaUrl = "https://x.test/live/index.m3u8";
        String splitAudio = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=900000,AUDIO=\"a\"\nvideo.m3u8\n"
            + "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"English\",URI=\"audio.m3u8\"\n";
        String split = nativeHlsIngestWithOptionsJson(hls, mediaUrl, splitAudio, 0L, 0, "auto");
        assert split.contains("\"reason\":\"hls_external_audio\"") && !split.contains("video.m3u8") : split;
        String empty = nativeHlsIngestWithOptionsJson(hls, mediaUrl, "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n", 0L, 0, "auto");
        assert empty.contains("\"initMapUri\":null") && empty.contains("\"segments\":[]") : empty;
        String media = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2,\npart.m4s\n";
        String ranged = media.replace("part.m4s", "#EXT-X-BYTERANGE:500@800\npart.m4s");
        String fallback = nativeHlsIngestWithOptionsJson(hls, mediaUrl, ranged, 0L, 0, "auto");
        assert fallback.contains("\"reason\":\"hls_byte_range\"") && !fallback.contains("segments") : fallback;
        String segments = nativeHlsIngestWithOptionsJson(hls, mediaUrl, media, 0L, 0, "auto");
        assert segments.contains("\"initMapUri\":\"https://x.test/live/init.mp4\"")
            && segments.contains("https://x.test/live/part.m4s") : segments;
        nativeHlsDestroy(hls);

        // 2. SQLite + FTS5 + M3U8 Protocol Filter + Xtream + XMLTV EPG + Catch-up + Library Delete + MCP JNI roundtrip
        long store = nativeStoreOpenInMemory();
        assert store != 0L;

        String defSt = nativeStoreGetSettingsJson(store);
        assert defSt.contains("\"hlsMaxHeight\":0") && defSt.contains("\"sidebarWidth\":240") : "Unexpected defaults: " + defSt;

        String xtUrls = nativeXtreamApiUrlsJson("panel.hk:8080", "alice", "pw123");
        assert xtUrls.contains("player_api.php");

        String auth = "{\"user_info\":{\"auth\":1,\"status\":\"Active\",\"max_connections\":\"3\"}}";
        String cats = "[{\"category_id\":\"10\",\"category_name\":\"HK News\"}]";
        String streams = "[{\"stream_id\":77,\"name\":\"TVB News HD\",\"category_id\":\"10\","
            + "\"epg_channel_id\":\"tvb.news\",\"tv_archive\":1,\"tv_archive_duration\":7}]";

        String imp = nativeStoreImportXtreamJson(
            store, 0L, "HK Panel", "http://panel.hk:8080", "alice", "pw123", auth, cats, streams
        );
        assert imp.contains("\"maxConnections\":3") : "Unexpected import JSON: " + imp;

        String m3u8Playlist = "#EXTM3U\n"
            + "#EXTINF:-1 group-title=\"HK Free\",RTHK 32 HLS\n"
            + "https://rthk.example.hk/live/32.m3u8\n";
        nativeStoreImportPlaylistJson(store, 0L, "HK Free HLS", null, m3u8Playlist);

        String filteredM3u8 = nativeStoreListChannelsFilteredJson(store, 0L, null, false, "m3u8", "RTHK");
        assert filteredM3u8.contains("RTHK 32 HLS") && !filteredM3u8.contains("TVB News HD")
            : "Unexpected filtered M3U8 channels: " + filteredM3u8;

        String ftsHits = nativeStoreSearchChannelsJson(store, "TVB", 20);
        assert ftsHits.contains("TVB News HD") : "Unexpected FTS5 hits: " + ftsHits;

        String xmltv = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
            + "<tv><channel id=\"tvb.news\"><display-name>TVB News</display-name></channel>"
            + "<programme start=\"20261220160000 +0800\" stop=\"20261220170000 +0800\" channel=\"tvb.news\">"
            + "<title>Evening News @ 4</title></programme></tv>";
        long nowTs = 1797755400L; // 2026-12-20 16:30:00 +0800
        String epgSum = nativeStoreImportEpgBytesJson(store, xmltv.getBytes(StandardCharsets.UTF_8), 0L);
        assert epgSum.contains("\"matchedChannels\":1") : "Unexpected EPG summary: " + epgSum;

        String nowPlaying = nativeStoreListNowPlayingJson(store, 0L, nowTs);
        assert nowPlaying.contains("Evening News @ 4");

        String cu = nativeStoreResolveCatchupUrl(store, 1L, nowTs - 7200, nowTs - 3600, nowTs);
        assert cu != null && cu.contains("/timeshift/alice/pw123/60/") : "Unexpected catchup: " + cu;

        String settings = nativeStoreUpdateSettingsJson(
            store,
            "{\"mcpEnabled\":true,\"defaultVolume\":0.65,\"hdrPreference\":\"hdr10\","
            + "\"decodeMode\":\"software\",\"hlsMaxHeight\":720,\"sidebarWidth\":280,"
            + "\"backgroundPlayOffscreen\":true,"
            + "\"subtitlesEnabled\":true,\"ipStackMode\":\"auto\",\"proxyMode\":\"smart\",\"proxyUrl\":\"http://127.0.0.1:8888\"}"
        );
        assert settings.contains("\"mcpEnabled\":true")
            && settings.contains("\"decodeMode\":\"software\"")
            && settings.contains("\"hlsMaxHeight\":720")
            && settings.contains("\"sidebarWidth\":280")
            && settings.contains("\"backgroundPlayOffscreen\":true") : "Bad settings: " + settings;

        String srSel = nativeSmartRouteSelectJson(store, 1L, 0, 0);
        assert srSel.contains("\"selectedIndex\":0") : "Bad smart route select: " + srSel;
        String srFail = nativeSmartRouteFailoverJson(store, 1L, 0);
        assert srFail.contains("\"selectedIndex\":1") : "Bad smart route failover: " + srFail;

        String addedCast = nativeCastAddManualJson(store, "Studio Apple TV", "airplay", "192.168.1.40:7000");
        assert addedCast.contains("\"protocol\":\"airplay\"") : "Bad cast device: " + addedCast;
        String castDisc = nativeCastDiscoverJson(store, 0);
        assert castDisc.contains("Studio Apple TV") : "Bad cast discover: " + castDisc;

        long mcp = nativeMcpStart(store, 0, false);
        assert mcp != 0L;
        int mcpPort = nativeMcpPort(mcp);
        assert mcpPort > 0;
        String endpoint = nativeMcpEndpointUrl(mcp);
        assert endpoint.equals("http://127.0.0.1:" + mcpPort + "/mcp") : "Bad endpoint: " + endpoint;
        nativeMcpUpdateStatusJson(
            mcp,
            "{\"isPlaying\":true,\"activeTab\":\"video\",\"currentChannelName\":\"TVB News HD\","
            + "\"incomingCodec\":\"HEVC + AAC\",\"playbackFormat\":\"MediaCodec Surface 10-bit HDR10\"}"
        );

        String stAfterMcp = nativeStoreGetSettingsJson(store);
        String mcpToken = "";
        int tokKey = stAfterMcp.indexOf("\"mcpAuthToken\":\"");
        if (tokKey >= 0) {
            int valStart = tokKey + "\"mcpAuthToken\":\"".length();
            int valEnd = stAfterMcp.indexOf('"', valStart);
            if (valEnd > valStart) {
                mcpToken = stAfterMcp.substring(valStart, valEnd);
            }
        }
        assert !mcpToken.isEmpty() : "Expected auto-generated mcpAuthToken in settings: " + stAfterMcp;

        java.net.HttpURLConnection conn = (java.net.HttpURLConnection) java.net.URI.create(endpoint).toURL().openConnection();
        conn.setRequestMethod("POST");
        conn.setDoOutput(true);
        conn.setRequestProperty("Content-Type", "application/json");
        conn.setRequestProperty("Authorization", "Bearer " + mcpToken);
        byte[] reqBody = ("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\","
            + "\"params\":{\"name\":\"playback_play_channel\",\"arguments\":{\"channel_name\":\"TVB News\"}}}")
            .getBytes(StandardCharsets.UTF_8);
        conn.getOutputStream().write(reqBody);
        assert conn.getResponseCode() == 200 : "Expected HTTP 200, got " + conn.getResponseCode();
        String mcpResp = new String(conn.getInputStream().readAllBytes(), StandardCharsets.UTF_8);
        assert mcpResp.contains("TVB News HD") : "Unexpected MCP HTTP response: " + mcpResp;

        String queuedCmds = nativeMcpPollCommandsJson(mcp);
        assert queuedCmds.contains("\"play_channel\"") : "Expected queued play_channel command, got " + queuedCmds;
        nativeMcpStop(mcp);

        String grid = nativeStoreTvGuideGridJson(store, 0L, null, 0L, 2_000_000_000L, nowTs, 20);
        assert grid.contains("\"programmes\":") : "Bad TV guide grid: " + grid;
        String share = nativeLibraryUpsertShareJson(
            store, "{\"name\":\"NAS\",\"protocol\":\"webdav\",\"endpointUrl\":\"http://nas.local/dav\"}"
        );
        assert share.contains("\"protocol\":\"webdav\"") : "Bad share: " + share;

        String mitem1 = nativeLibraryImportLocalPathJson(
            store, "/nas/Blade.Runner.2049.2017.2160p.HDR10.TrueHD.mkv", null
        );
        assert mitem1.contains("Blade Runner 2049") : "Bad media item: " + mitem1;
        String mitem2 = nativeLibraryImportLocalPathJson(
            store, "https://vod.example.com/Concert.2026.1080p.m3u8", "Concert HLS"
        );
        assert mitem2.contains("Concert HLS") : "Bad m3u8 media item: " + mitem2;

        String searchItems = nativeLibrarySearchItemsJson(store, "Blade", 20);
        assert searchItems.contains("Blade Runner 2049") : "Bad library search: " + searchItems;
        assert nativeLibrarySetFavorite(store, 1L, true) == 0;

        String col = nativeCollectionsUpsertJson(
            store, "{\"name\":\"HDR Demos\",\"kind\":\"playlist\",\"shuffleEnabled\":true,\"loopMode\":\"all\"}"
        );
        assert col.contains("\"shuffleEnabled\":true") : "Bad collection: " + col;
        assert nativeCollectionsAddItem(store, 1L, "media", 1L) == 0;
        String colItems = nativeCollectionsListItemsJson(store, 1L);
        assert colItems.contains("\"targetId\":1") : "Bad collection items: " + colItems;
        assert nativeCollectionsRemoveItem(store, 1L, "media", 1L) == 0;

        assert nativeLibraryDeleteItem(store, 1L) == 0;
        String searchAfterDelete = nativeLibrarySearchItemsJson(store, "Blade", 20);
        assert searchAfterDelete.equals("[]") : "Deleted item leaked in FTS5: " + searchAfterDelete;

        assert nativeLibraryClearItems(store, 0L) == 1;
        String listAfterClear = nativeLibraryListItemsJson(store, null, 0L, false, false, 50);
        assert listAfterClear.equals("[]") : "Expected empty library after clear: " + listAfterClear;
        assert nativeCollectionsDelete(store, 1L) == 0;

        assert nativeParentalSetPin(store, "2580") == 0;
        assert nativeParentalVerifyPin(store, "2580");
        assert !nativeParentalVerifyPin(store, "0000");
        String plugins = nativePluginsListJson(store);
        assert plugins.contains("io.ferrite.plugin.opensubtitles") : "Bad plugins: " + plugins;
        String backup = nativeStoreExportBackupJson(store);
        assert backup.contains("\"formatVersion\":3") : "Bad backup: " + backup;
        String restored = nativeStoreImportBackupJson(store, backup, true);
        assert restored.contains("\"settingsRestored\":true") : "Bad restore: " + restored;

        nativeStoreClose(store);

        // 3. HTTP-FLV Push Session + Format Stats + Subtitle DirectByteBuffer Drain Verification
        long session = nativeSessionCreate("https://x.test/live.flv", 500.0);
        assert nativeSessionSetFmp4Init(session, new byte[] {1, 2, 3}) != 0;
        assert session != 0L;

        byte[] flvBytes = new byte[] {
            'F', 'L', 'V', 0x01, 0x04, 0, 0, 0, 9,
            0, 0, 0, 0,
            8, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0,
            (byte) 0xAF, 0x00, 0x11, (byte) 0x90,
            0, 0, 0, 15,
            8, 0, 0, 6, 0x00, 0x03, (byte) 0xE8, 00, 0, 0, 0,
            (byte) 0xAF, 0x01, 0x01, 0x02, 0x03, 0x04,
            0, 0, 0, 17
        };
        assert nativeSessionPush(session, flvBytes, 0, flvBytes.length) == 0;

        String fmtStats = nativeSessionFormatStatsJson(session, "auto");
        assert fmtStats.contains("\"incomingAudioCodec\":\"AAC-LC\"") && fmtStats.contains("\"playbackFormat\":")
            : "Unexpected format stats JSON: " + fmtStats;

        assert nativeSessionRegisterExternalSubtitle(session, "Chinese SRT", "zh", "srt") == 0;
        String srt = "1\n00:00:02,000 --> 00:00:05,000\nBreaking News Live\n";
        assert nativeSessionPushSubtitleText(session, srt, 0L) == 1;

        ByteBuffer direct = ByteBuffer.allocateDirect(65536).order(ByteOrder.LITTLE_ENDIAN);

        int len1 = nativeSessionDrainDirect(session, direct);
        assert len1 == 26 : "Expected 26-byte AUDIO_FORMAT packet, got " + len1;
        assert direct.getInt(0) == 3;     // JNI_EVENT_AUDIO_FORMAT

        int len2 = nativeSessionDrainDirect(session, direct);
        assert len2 == 28 : "Expected 28-byte AUDIO_SAMPLE packet, got " + len2;
        assert direct.getInt(0) == 4;     // JNI_EVENT_AUDIO_SAMPLE

        int len3 = nativeSessionDrainDirect(session, direct);
        assert len3 > 28 : "Expected SUBTITLE packet, got " + len3;
        assert direct.getInt(0) == 6;     // JNI_EVENT_SUBTITLE
        assert direct.getLong(8) == 2_000_000L; // 2000 ms -> 2_000_000 us
        int txtLen = direct.getInt(24);
        byte[] txtBytes = new byte[txtLen];
        direct.position(28);
        direct.get(txtBytes);
        direct.position(0);
        assert new String(txtBytes, StandardCharsets.UTF_8).equals("Breaking News Live");

        assert nativeSessionDrainDirect(session, direct) == 0;

        String subTracksJson = nativeSessionGetSubtitleTracksJson(session);
        assert subTracksJson.contains("Chinese SRT") : "Unexpected subtitle tracks: " + subTracksJson;

        nativeSessionDestroy(session);

        String capsJson = nativeEngineCapabilitiesJson();
        assert capsJson.contains("\"engineBackend\"") : "Missing engineBackend: " + capsJson;
        assert capsJson.contains("\"ac4Policy\"") : "Missing ac4Policy: " + capsJson;
        assert capsJson.contains("Symphonia") : "Missing Symphonia: " + capsJson;

        System.out.println("All Ferrite Android JNI & DirectByteBuffer (M3U8 Filters, Resolution Cap, Library Delete, Format Stats, Subtitles, Smart Routing, Cast, Capabilities) verifications passed!");
    }
}
