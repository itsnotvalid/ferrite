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
    public static native void nativeHlsDestroy(long hlsHandle);

    public static native long nativeSessionCreate(String url, double targetBufferMs);
    public static native long nativeSessionStartUdp(String udpOrRtpUrl, double targetBufferMs);
    public static native void nativeSessionNotifySegment(long sessionHandle, boolean discontinuity);
    public static native int nativeSessionPush(long sessionHandle, byte[] chunk, int offset, int length);
    public static native int nativeSessionFlush(long sessionHandle);
    public static native int nativeSessionDrainDirect(long sessionHandle, ByteBuffer directBuf);
    public static native float nativeSessionRecommendedRate(
        long sessionHandle, double bufferedMs, double dtSecs
    );
    public static native String nativeSessionStatsJson(long sessionHandle);
    public static native String nativeSessionGetAudioTracksJson(long sessionHandle);
    public static native int nativeSessionSelectAudioTrack(long sessionHandle, int trackIndex);
    public static native void nativeSessionDestroy(long sessionHandle);

    public static native String nativeStoreGetSettingsJson(long storeHandle);
    public static native String nativeStoreUpdateSettingsJson(long storeHandle, String patchJson);
    public static native long nativeMcpStart(long storeHandle, int port, boolean allowLan);
    public static native void nativeMcpStop(long mcpHandle);
    public static native int nativeMcpPort(long mcpHandle);
    public static native String nativeMcpEndpointUrl(long mcpHandle);
    public static native String nativeMcpPollCommandsJson(long mcpHandle);
    public static native void nativeMcpUpdateStatusJson(long mcpHandle, String statusJson);

    public static void main(String[] args) throws Exception {
        // 1. Probe routing verification + HLS HDR variant selection
        assert nativeProbeStream("http://x.test/live.ts", null, null) == 1;
        assert nativeProbeStream("https://x.test/index.m3u8", null, null) == 2;
        assert nativeProbeStream("https://x.test/live.flv", null, null) == 3;
        assert nativeProbeStream("rtp://@239.255.0.1:5000", null, null) == 4;

        long hls = nativeHlsCreate(2);
        assert hls != 0L;
        String masterHls = "#EXTM3U\n"
            + "#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=3840x2160,VIDEO-RANGE=SDR,CODECS=\"hvc1.1.6.L150.B0,mp4a.40.2\"\n"
            + "sdr.m3u8\n"
            + "#EXT-X-STREAM-INF:BANDWIDTH=12000000,RESOLUTION=3840x2160,VIDEO-RANGE=PQ,CODECS=\"hvc1.2.4.L153.B0,ec-3\"\n"
            + "hdr10.m3u8\n";
        String hdrVar = nativeHlsIngestWithHdrJson(hls, "https://x.test/master.m3u8", masterHls, 0L, "hdr10");
        assert hdrVar.contains("hdr10.m3u8") && hdrVar.contains("\"videoRange\":\"PQ\"") : "Unexpected HLS HDR variant: " + hdrVar;
        String sdrVar = nativeHlsIngestWithHdrJson(hls, "https://x.test/master.m3u8", masterHls, 0L, "sdr");
        assert sdrVar.contains("sdr.m3u8") : "Unexpected HLS SDR variant: " + sdrVar;
        nativeHlsDestroy(hls);

        // 2. SQLite + FTS5 + Xtream + XMLTV EPG + Catch-up + MCP Server JNI roundtrip
        long store = nativeStoreOpenInMemory();
        assert store != 0L;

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

        // Verify persistent settings & live MCP server over JNI!
        String settings = nativeStoreUpdateSettingsJson(store, "{\"mcpEnabled\":true,\"defaultVolume\":0.65,\"hdrPreference\":\"hdr10\"}");
        assert settings.contains("\"mcpEnabled\":true") && settings.contains("\"hdrPreference\":\"hdr10\"") : "Bad settings: " + settings;

        long mcp = nativeMcpStart(store, 0, false);
        assert mcp != 0L;
        int mcpPort = nativeMcpPort(mcp);
        assert mcpPort > 0;
        String endpoint = nativeMcpEndpointUrl(mcp);
        assert endpoint.equals("http://127.0.0.1:" + mcpPort + "/mcp") : "Bad endpoint: " + endpoint;
        nativeMcpUpdateStatusJson(mcp, "{\"isPlaying\":true,\"currentChannelName\":\"TVB News HD\",\"hdrFormat\":\"HDR10 · 1000 nits\"}");

        java.net.HttpURLConnection conn = (java.net.HttpURLConnection) java.net.URI.create(endpoint).toURL().openConnection();
        conn.setRequestMethod("POST");
        conn.setDoOutput(true);
        conn.setRequestProperty("Content-Type", "application/json");
        byte[] reqBody = ("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\","
            + "\"params\":{\"name\":\"playback_play_channel\",\"arguments\":{\"channel_name\":\"TVB News\"}}}")
            .getBytes(StandardCharsets.UTF_8);
        conn.getOutputStream().write(reqBody);
        assert conn.getResponseCode() == 200;
        String mcpResp = new String(conn.getInputStream().readAllBytes(), StandardCharsets.UTF_8);
        assert mcpResp.contains("TVB News HD") : "Unexpected MCP HTTP response: " + mcpResp;

        String queuedCmds = nativeMcpPollCommandsJson(mcp);
        assert queuedCmds.contains("\"play_channel\"") : "Expected queued play_channel command, got " + queuedCmds;
        nativeMcpStop(mcp);

        nativeStoreClose(store);

        // 3. HTTP-FLV Push Session -> Zero-GC DirectByteBuffer Drain Verification
        long session = nativeSessionCreate("https://x.test/live.flv", 500.0);
        assert session != 0L;

        byte[] flvBytes = new byte[] {
            'F', 'L', 'V', 0x01, 0x04, 0, 0, 0, 9,
            0, 0, 0, 0,
            8, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0,
            (byte) 0xAF, 0x00, 0x11, (byte) 0x90,
            0, 0, 0, 15,
            8, 0, 0, 6, 0x00, 0x03, (byte) 0xE8, 0x00, 0, 0, 0,
            (byte) 0xAF, 0x01, 0x01, 0x02, 0x03, 0x04,
            0, 0, 0, 17
        };
        assert nativeSessionPush(session, flvBytes, 0, flvBytes.length) == 0;

        ByteBuffer direct = ByteBuffer.allocateDirect(65536).order(ByteOrder.LITTLE_ENDIAN);

        int len1 = nativeSessionDrainDirect(session, direct);
        assert len1 == 26 : "Expected 26-byte AUDIO_FORMAT packet, got " + len1;
        assert direct.getInt(0) == 3;     // JNI_EVENT_AUDIO_FORMAT
        assert direct.getInt(4) == 1;     // AAC-LC
        assert direct.getInt(8) == 48000; // 48 kHz
        assert direct.getInt(12) == 2;    // 2 channels
        assert direct.getInt(16) == 1024; // 1024 samples/frame
        assert direct.getInt(20) == 2;    // 2-byte ASC csd-0

        int len2 = nativeSessionDrainDirect(session, direct);
        assert len2 == 28 : "Expected 28-byte AUDIO_SAMPLE packet, got " + len2;
        assert direct.getInt(0) == 4;            // JNI_EVENT_AUDIO_SAMPLE
        assert direct.getLong(8) == 1_000_000L;  // 1000 ms -> 1_000_000 us
        assert direct.getInt(20) == 4;           // 4-byte payload

        assert nativeSessionDrainDirect(session, direct) == 0;

        String tracksJson = nativeSessionGetAudioTracksJson(session);
        assert tracksJson.contains("\"selectedIndex\":0") : "Unexpected tracks JSON: " + tracksJson;

        float rate = nativeSessionRecommendedRate(session, 1200.0, 0.25);
        assert rate > 1.0f && rate <= 1.03f : "Expected catch-up PI rate > 1.0, got " + rate;

        String stats = nativeSessionStatsJson(session);
        assert stats.contains("\"audioFrames\":1");

        nativeSessionDestroy(session);
        System.out.println("All Ferrite Android JNI & DirectByteBuffer verifications passed in OpenJDK!");
    }
}
