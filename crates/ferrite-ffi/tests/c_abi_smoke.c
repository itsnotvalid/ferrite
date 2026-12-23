// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// End-to-end Phase 1–3 + v0.3 UI Revamp C-ABI verification test compiling against
// apps/apple/Sources/CFerrite/include/CFerrite.h to validate C/Swift umbrella header ABI,
// SQLite FTS5 catalog, M3U8 protocol filters, M3U8 resolution cap & variant discovery,
// Library single/bulk delete & collection removal, Incoming Codec & Playback Format stats,
// Xtream Codes, XMLTV EPG, Catch-up URLs, HTTP-FLV, and RTP/UDP callbacks.

#include "CFerrite.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

static int g_audio_formats = 0;
static int g_audio_samples = 0;

static void on_afmt(
    void *ctx,
    uint32_t codec_id,
    uint32_t sample_rate,
    uint8_t channels,
    uint32_t samples_per_frame,
    const uint8_t *cookie_ptr,
    size_t cookie_len
) {
    (void)ctx;
    assert(codec_id == FERRITE_AUDIO_CODEC_AAC_LC);
    assert(sample_rate == 48000 && channels == 2 && samples_per_frame == 1024);
    assert(cookie_ptr != NULL && cookie_len == 2);
    g_audio_formats++;
}

static void on_asample(
    void *ctx,
    uint32_t codec_id,
    const uint8_t *data_ptr,
    size_t data_len,
    int64_t pts_90k,
    uint32_t sample_count
) {
    (void)ctx;
    assert(codec_id == FERRITE_AUDIO_CODEC_AAC_LC);
    assert(data_ptr != NULL && data_len == 4);
    assert(pts_90k == 90000 && sample_count == 1024);
    g_audio_samples++;
}

int main(void) {
    // 1. Phase 1 & 2: CatalogStore M3U + Xtream + XMLTV EPG + Catch-up C-ABI
    FerriteStoreHandle *store = ferrite_store_open_in_memory();
    assert(store != NULL);

    // Verify default hlsMaxHeight=0 (Auto) and sidebarWidth=240
    char *def_settings = ferrite_store_get_settings_json(store);
    assert(def_settings != NULL);
    assert(strstr(def_settings, "\"hlsMaxHeight\":0") != NULL);
    assert(strstr(def_settings, "\"sidebarWidth\":240") != NULL);
    ferrite_string_free(def_settings);

    char *xt_urls = ferrite_xtream_api_urls_json("panel.hk:8080/", "bob", "s3cr3t");
    assert(xt_urls != NULL && strstr(xt_urls, "get_live_streams") != NULL);
    ferrite_string_free(xt_urls);

    const char *auth_json = "{\"user_info\":{\"auth\":1,\"status\":\"Active\",\"max_connections\":\"2\"}}";
    const char *cats_json = "[{\"category_id\":\"1\",\"category_name\":\"Sports\"}]";
    const char *streams_json =
        "[{\"stream_id\":101,\"name\":\"Now Sports 1 UHD\",\"category_id\":\"1\","
        "\"epg_channel_id\":\"now.sports1\",\"tv_archive\":1,\"tv_archive_duration\":7}]";

    char *xt_imp = ferrite_store_import_xtream_json(
        store, 0, "HK Sports", "http://panel.hk:8080", "bob", "s3cr3t",
        auth_json, cats_json, streams_json
    );
    assert(xt_imp != NULL && strstr(xt_imp, "\"maxConnections\":2") != NULL);
    ferrite_string_free(xt_imp);

    const char *xmltv =
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
        "<tv>"
        "<channel id=\"now.sports1\"><display-name>Now Sports 1</display-name></channel>"
        "<programme start=\"20261220140000 +0800\" stop=\"20261220160000 +0800\" channel=\"now.sports1\">"
        "<title>Premier League Pre-Match</title>"
        "</programme>"
        "<programme start=\"20261220160000 +0800\" stop=\"20261220180000 +0800\" channel=\"now.sports1\">"
        "<title>Premier League Live</title>"
        "</programme>"
        "</tv>";

    int64_t now_ts = 1797755400; // 2026-12-20 16:30:00 +0800
    char *epg_imp = ferrite_store_import_epg_bytes_json(
        store, (const uint8_t *)xmltv, strlen(xmltv), 0
    );
    assert(epg_imp != NULL && strstr(epg_imp, "\"matchedChannels\":1") != NULL);
    ferrite_string_free(epg_imp);

    char *now_json = ferrite_store_list_now_playing_json(store, 0, now_ts);
    assert(now_json != NULL && strstr(now_json, "Premier League Live") != NULL);
    ferrite_string_free(now_json);

    char *cu_url = ferrite_store_resolve_catchup_url(
        store, 1, now_ts - 7200, now_ts - 3600, now_ts
    );
    assert(cu_url != NULL && strstr(cu_url, "/timeshift/bob/s3cr3t/60/") != NULL);
    ferrite_string_free(cu_url);

    // 1b. Settings CRUD (including hlsMaxHeight & sidebarWidth) + Cast + Smart Route + Live MCP Server
    char *upd_settings = ferrite_store_update_settings_json(
        store,
        "{\"mcpEnabled\":true,\"mcpPort\":9876,\"defaultVolume\":0.8,"
        "\"hdrPreference\":\"dolby_vision\",\"preferredAudioLanguage\":\"yue\","
        "\"decodeMode\":\"hardware\",\"hlsMaxHeight\":1080,\"sidebarWidth\":300,"
        "\"backgroundPlayOffscreen\":true,"
        "\"subtitlesEnabled\":true,\"preferredSubtitleLanguage\":\"eng\",\"subtitleDelayMs\":-150,"
        "\"ipStackMode\":\"prefer_ipv6\",\"smartRoutingEnabled\":true,"
        "\"proxyMode\":\"smart\",\"proxyUrl\":\"socks5h://127.0.0.1:1080\"}"
    );
    assert(upd_settings != NULL && strstr(upd_settings, "\"mcpEnabled\":true") != NULL);
    assert(strstr(upd_settings, "\"hdrPreference\":\"dolby_vision\"") != NULL);
    assert(strstr(upd_settings, "\"decodeMode\":\"hardware\"") != NULL);
    assert(strstr(upd_settings, "\"hlsMaxHeight\":1080") != NULL);
    assert(strstr(upd_settings, "\"sidebarWidth\":300") != NULL);
    assert(strstr(upd_settings, "\"backgroundPlayOffscreen\":true") != NULL);
    assert(strstr(upd_settings, "\"ipStackMode\":\"prefer_ipv6\"") != NULL);
    assert(strstr(upd_settings, "\"proxyMode\":\"smart\"") != NULL);
    ferrite_string_free(upd_settings);

    // Smart Route selection & failover across dual Xtream TS/HLS routes on channel 1
    char *sr_sel = ferrite_smart_route_select_json(store, 1, 0, 0);
    assert(sr_sel != NULL && strstr(sr_sel, "\"selectedIndex\":0") != NULL);
    ferrite_string_free(sr_sel);
    char *sr_fail = ferrite_smart_route_failover_json(store, 1, 0);
    assert(sr_fail != NULL && strstr(sr_fail, "\"selectedIndex\":1") != NULL);
    ferrite_string_free(sr_fail);

    // Manual DLNA / AirPlay / Google Cast device registration & cached discovery
    char *cast_dev = ferrite_cast_add_manual_json(store, "Living Room Chromecast", "google_cast", "192.168.1.88:8009");
    assert(cast_dev != NULL && strstr(cast_dev, "\"protocol\":\"google_cast\"") != NULL);
    ferrite_string_free(cast_dev);
    char *cast_list = ferrite_cast_discover_json(store, 0);
    assert(cast_list != NULL && strstr(cast_list, "Living Room Chromecast") != NULL);
    ferrite_string_free(cast_list);

    char *added_ch = ferrite_store_add_channel_json(
        store, 1, "RTHK 32 Live", "HK Public", "https://rthk.test/32.m3u8", NULL, "rthk.32"
    );
    assert(added_ch != NULL && strstr(added_ch, "RTHK 32 Live") != NULL);
    ferrite_string_free(added_ch);

    char *patched_ch = ferrite_store_update_channel_json(
        store, 2, "{\"name\":\"RTHK 32 UHD\",\"isFavorite\":true}"
    );
    assert(patched_ch != NULL && strstr(patched_ch, "RTHK 32 UHD") != NULL);
    ferrite_string_free(patched_ch);

    // Verify M3U8 filtered channel query via C-ABI
    char *m3u8_filtered = ferrite_store_list_channels_filtered_json(
        store, 0, NULL, false, "m3u8", "RTHK"
    );
    assert(m3u8_filtered != NULL && strstr(m3u8_filtered, "RTHK 32 UHD") != NULL);
    assert(strstr(m3u8_filtered, "Now Sports 1 UHD") == NULL);
    ferrite_string_free(m3u8_filtered);

    FerriteMcpServerHandle *mcp = ferrite_mcp_server_start(store, 0, false);
    assert(mcp != NULL);
    uint16_t mcp_port = ferrite_mcp_server_port(mcp);
    assert(mcp_port > 0);
    char *mcp_url = ferrite_mcp_server_endpoint_url(mcp);
    assert(mcp_url != NULL && strstr(mcp_url, "/mcp") != NULL);
    ferrite_string_free(mcp_url);
    ferrite_mcp_server_update_status_json(
        mcp,
        "{\"isPlaying\":true,\"activeTab\":\"video\",\"volume\":0.8,"
        "\"incomingCodec\":\"HEVC + E-AC-3\",\"playbackFormat\":\"VideoToolbox P010 · CoreAudio PCM\"}"
    );
    char *mcp_cmds = ferrite_mcp_server_poll_commands_json(mcp);
    assert(mcp_cmds != NULL && strcmp(mcp_cmds, "[]") == 0);
    ferrite_string_free(mcp_cmds);
    ferrite_mcp_server_stop(mcp);

    assert(ferrite_store_delete_channel(store, 2) == 0);

    // v0.3 Universal Media Player & Library Delete C-ABI checks
    char *grid = ferrite_store_tv_guide_grid_json(store, 0, NULL, 0, 2000000000, 1797755400, 20);
    assert(grid != NULL && strstr(grid, "\"programmes\":") != NULL);
    ferrite_string_free(grid);

    char *share = ferrite_library_upsert_share_json(
        store,
        "{\"name\":\"Home NAS\",\"protocol\":\"webdav\",\"endpointUrl\":\"http://nas.local/dav\"}"
    );
    assert(share != NULL && strstr(share, "\"protocol\":\"webdav\"") != NULL);
    ferrite_string_free(share);

    char *mitem1 = ferrite_library_import_local_path_json(
        store,
        "/nas/Dune.Part.Two.2024.2160p.DV.Atmos.mkv",
        NULL
    );
    assert(mitem1 != NULL && strstr(mitem1, "Dune Part Two") != NULL);
    ferrite_string_free(mitem1);

    char *mitem2 = ferrite_library_import_local_path_json(
        store,
        "https://cdn.example.com/Concert.2026.1080p.m3u8",
        "Live Concert HLS"
    );
    assert(mitem2 != NULL && strstr(mitem2, "Live Concert HLS") != NULL);
    ferrite_string_free(mitem2);

    char *msearch = ferrite_library_search_items_json(store, "Dune", 20);
    assert(msearch != NULL && strstr(msearch, "Dune Part Two") != NULL);
    ferrite_string_free(msearch);

    assert(ferrite_library_set_favorite(store, 1, true) == 0);

    char *col = ferrite_collections_upsert_json(
        store,
        "{\"name\":\"4K Demo\",\"kind\":\"playlist\",\"shuffleEnabled\":true,\"loopMode\":\"all\"}"
    );
    assert(col != NULL && strstr(col, "\"shuffleEnabled\":true") != NULL);
    ferrite_string_free(col);
    assert(ferrite_collections_add_item(store, 1, "media", 1) == 0);
    assert(ferrite_collections_remove_item(store, 1, "media", 1) == 0);

    // Delete item 1, verify FTS5 cleanup, then clear remaining items
    assert(ferrite_library_delete_item(store, 1) == 0);
    char *msearch_after = ferrite_library_search_items_json(store, "Dune", 20);
    assert(msearch_after != NULL && strcmp(msearch_after, "[]") == 0);
    ferrite_string_free(msearch_after);

    assert(ferrite_library_clear_items(store, 0) == 1);
    char *mlist_empty = ferrite_library_list_items_json(store, NULL, 0, false, false, 50);
    assert(mlist_empty != NULL && strcmp(mlist_empty, "[]") == 0);
    ferrite_string_free(mlist_empty);

    assert(ferrite_collections_delete(store, 1) == 0);

    assert(ferrite_parental_set_pin(store, "1234") == 0);
    assert(ferrite_parental_verify_pin(store, "1234") == true);
    assert(ferrite_parental_verify_pin(store, "9999") == false);

    char *plugins = ferrite_plugins_list_json(store);
    assert(plugins != NULL && strstr(plugins, "io.ferrite.plugin.opensubtitles") != NULL);
    ferrite_string_free(plugins);

    char *backup = ferrite_store_export_backup_json(store);
    assert(backup != NULL && strstr(backup, "\"formatVersion\":3") != NULL);
    char *restored = ferrite_store_import_backup_json(store, backup, true);
    assert(restored != NULL && strstr(restored, "\"settingsRestored\":true") != NULL);
    ferrite_string_free(restored);
    ferrite_string_free(backup);

    (void)ferrite_mpv_is_available();

    ferrite_store_free(store);

    // 2. Phase 3: Probe Routing + HLS Variant Discovery & Resolution Cap (Auto=0 vs 1080p vs 720p)
    assert(ferrite_probe_stream("http://x.test/live.ts", NULL, NULL, 0) == FERRITE_ROUTE_RUST_MPEG_TS);
    assert(ferrite_probe_stream("https://x.test/live.m3u8", NULL, NULL, 0) == FERRITE_ROUTE_RUST_HLS);
    assert(ferrite_probe_stream("https://x.test/live.flv", NULL, NULL, 0) == FERRITE_ROUTE_RUST_FLV);
    assert(ferrite_probe_stream("rtp://@239.255.0.1:5000", NULL, NULL, 0) == FERRITE_ROUTE_RUST_UDP_RTP);

    FerriteHlsSessionHandle *hls = ferrite_hls_session_new(2);
    assert(hls != NULL);
    const char *master_hls =
        "#EXTM3U\n"
        "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,URI=\"subs_en.m3u8\"\n"
        "#EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1280x720,VIDEO-RANGE=SDR,CODECS=\"avc1.64001f,mp4a.40.2\",SUBTITLES=\"subs\"\n"
        "720p.m3u8\n"
        "#EXT-X-STREAM-INF:BANDWIDTH=5500000,RESOLUTION=1920x1080,VIDEO-RANGE=SDR,CODECS=\"avc1.640028,mp4a.40.2\",SUBTITLES=\"subs\"\n"
        "1080p.m3u8\n"
        "#EXT-X-STREAM-INF:BANDWIDTH=8000000,RESOLUTION=3840x2160,VIDEO-RANGE=HLG,CODECS=\"hvc1.2.4.L150.B0,ec-3\",SUBTITLES=\"subs\"\n"
        "hlg.m3u8\n"
        "#EXT-X-STREAM-INF:BANDWIDTH=12000000,RESOLUTION=3840x2160,VIDEO-RANGE=PQ,CODECS=\"hvc1.2.4.L153.B0,ec-3\",SUPPLEMENTAL-CODECS=\"dvh1.08.07/db4h\",SUBTITLES=\"subs\"\n"
        "dovi.m3u8\n";

    char *variants_json = ferrite_hls_parse_variants_json("https://x.test/master.m3u8", master_hls);
    assert(variants_json != NULL);
    assert(strstr(variants_json, "\"height\":2160") != NULL);
    assert(strstr(variants_json, "\"height\":1080") != NULL);
    assert(strstr(variants_json, "\"height\":720") != NULL);
    ferrite_string_free(variants_json);

    char *auto_sel = ferrite_hls_session_ingest_with_options_json(
        hls, "https://x.test/master.m3u8", master_hls, 0, 0, "hlg"
    );
    assert(auto_sel != NULL && strstr(auto_sel, "hlg.m3u8") != NULL && strstr(auto_sel, "\"height\":2160") != NULL);
    ferrite_string_free(auto_sel);

    char *cap_1080 = ferrite_hls_session_ingest_with_options_json(
        hls, "https://x.test/master.m3u8", master_hls, 0, 1080, "auto"
    );
    assert(cap_1080 != NULL && strstr(cap_1080, "1080p.m3u8") != NULL && strstr(cap_1080, "\"height\":1080") != NULL);
    ferrite_string_free(cap_1080);

    char *cap_720 = ferrite_hls_session_ingest_with_options_json(
        hls, "https://x.test/master.m3u8", master_hls, 0, 720, "auto"
    );
    assert(cap_720 != NULL && strstr(cap_720, "720p.m3u8") != NULL && strstr(cap_720, "\"height\":720") != NULL);
    ferrite_string_free(cap_720);

    char *hls_subs = ferrite_hls_parse_subtitles_json("https://x.test/master.m3u8", master_hls);
    assert(hls_subs != NULL && strstr(hls_subs, "https://x.test/subs_en.m3u8") != NULL);
    ferrite_string_free(hls_subs);
    const char *media_url = "https://x.test/live/index.m3u8";
    char *ranged = ferrite_hls_session_ingest_json(
        hls, media_url, "#EXTM3U\n#EXT-X-MAP:URI=\"one.mp4\",BYTERANGE=\"800@0\"\n#EXTINF:2,\none.mp4\n", 0
    );
    assert(ranged && strstr(ranged, "\"reason\":\"hls_byte_range\"") && !strstr(ranged, "segments"));
    ferrite_string_free(ranged);
    char *segments = ferrite_hls_session_ingest_json(
        hls, media_url, "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2,\npart.m4s\n", 0
    );
    assert(segments && strstr(segments, "\"initMapUri\":\"https://x.test/live/init.mp4\""));
    assert(strstr(segments, "https://x.test/live/part.m4s"));
    ferrite_string_free(segments);

    const char *split_audio_hls =
        "#EXTM3U\n"
        "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",DEFAULT=YES,URI=\"audio.m3u8\"\n"
        "#EXT-X-STREAM-INF:BANDWIDTH=4500000,RESOLUTION=1920x1080,AUDIO=\"aud\"\n"
        "video.m3u8\n";
    char *split_var = ferrite_hls_session_ingest_with_options_json(
        hls, media_url, split_audio_hls, 0, 0, "auto"
    );
    assert(split_var != NULL);
    assert(strstr(split_var, "\"kind\":\"variant\"") != NULL);
    assert(strstr(split_var, "\"uri\":\"https://x.test/live/video.m3u8\"") != NULL);
    assert(strstr(split_var, "\"audioUri\":\"https://x.test/live/audio.m3u8\"") != NULL);
    assert(strstr(split_var, "\"hasExternalAudio\":true") != NULL);
    assert(strstr(split_var, "hls_external_audio") == NULL);
    ferrite_string_free(split_var);
    const char *mixed_hls =
        "#EXTM3U\n"
        "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",DEFAULT=YES,URI=\"audio.m3u8\"\n"
        "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"French\"\n"
        "#EXT-X-STREAM-INF:BANDWIDTH=4500000,AUDIO=\"aud\"\nvideo.m3u8\n";
    char *mixed = ferrite_hls_session_ingest_json(hls, media_url, mixed_hls, 0);
    assert(mixed && strstr(mixed, "\"reason\":\"hls_external_audio\"") && !strstr(mixed, "video.m3u8"));
    ferrite_string_free(mixed);
    ferrite_hls_session_free(hls);

    // 3. Phase 3: HTTP-FLV Push Session -> Zero-Copy Audio Callbacks + External HLS Audio + Format Stats + Subtitles
    FerriteMediaCallbacks cbs;
    memset(&cbs, 0, sizeof(cbs));
    cbs.on_audio_format = on_afmt;
    cbs.on_audio_sample = on_asample;

    FerriteMediaSessionHandle *ms = ferrite_media_session_new("https://x.test/live.flv", 500.0, cbs);
    assert(ms != NULL);
    const uint8_t invalid_init[] = {1, 2, 3};
    assert(!ferrite_media_session_set_fmp4_init(ms, invalid_init, sizeof(invalid_init)));
    assert(!ferrite_media_session_set_external_audio_fmp4_init(ms, invalid_init, sizeof(invalid_init)));

    const uint8_t flv_bytes[] = {
        'F', 'L', 'V', 0x01, 0x04, 0, 0, 0, 9,
        0, 0, 0, 0,
        8, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0,
        0xAF, 0x00, 0x11, 0x90,
        0, 0, 0, 15,
        8, 0, 0, 6, 0x00, 0x03, 0xE8, 0x00, 0, 0, 0,
        0xAF, 0x01, 0x01, 0x02, 0x03, 0x04,
        0, 0, 0, 17
    };

    assert(ferrite_media_session_push(ms, flv_bytes, sizeof(flv_bytes)) == 0);
    assert(g_audio_formats == 1 && g_audio_samples == 1);

    // Push RFC 8216 §3.4 ID3v2-timestamped (90000 ticks = 1.0s) packed ADTS AAC external audio frame
    const uint8_t packed_adts[] = {
        // ID3v2.4 header: body_len = 63 (10B PRIV frame header + 45B owner\0 + 8B BE u64 90000)
        'I', 'D', '3', 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 63,
        'P', 'R', 'I', 'V', 0x00, 0x00, 0x00, 53, 0x00, 0x00,
        'c','o','m','.','a','p','p','l','e','.','s','t','r','e','a','m','i','n','g','.',
        't','r','a','n','s','p','o','r','t','S','t','r','e','a','m','T','i','m','e','s','t','a','m','p','\0',
        0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x5F, 0x90,
        // 11-byte ADTS AAC-LC frame (48 kHz stereo, 1024 samples)
        0xFF, 0xF1, 0x4C, 0x80, 0x01, 0x7F, 0xFC,
        0x21, 0x10, 0x04, 0x60
    };
    ferrite_media_session_notify_external_audio_segment(ms, false);
    assert(ferrite_media_session_push_external_audio(ms, packed_adts, sizeof(packed_adts)) == 0);
    assert(ferrite_media_session_flush_external_audio(ms) == 0);
    assert(g_audio_samples == 2);

    char *fmt_stats = ferrite_media_session_format_stats_json(ms, "auto");
    assert(fmt_stats != NULL);
    assert(strstr(fmt_stats, "\"incomingAudioCodec\":\"AAC-LC\"") != NULL);
    assert(strstr(fmt_stats, "\"playbackFormat\":") != NULL);
    ferrite_string_free(fmt_stats);

    char *tracks_json = ferrite_media_session_audio_tracks_json(ms);
    assert(tracks_json != NULL && strstr(tracks_json, "\"selectedIndex\":0") != NULL);
    ferrite_string_free(tracks_json);

    int32_t ext_sub_idx = ferrite_media_session_register_external_subtitle(ms, "English WebVTT", "en", "vtt");
    assert(ext_sub_idx == 0);
    const char *vtt = "WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:90000,LOCAL:00:00:00.000\n\n00:00:01.000 --> 00:00:03.500\nWelcome to Ferrite Live\n";
    assert(ferrite_media_session_push_subtitle_text(ms, vtt, 0) == 1);
    char *cues_json = ferrite_media_session_poll_subtitles_json(ms);
    assert(cues_json != NULL && strstr(cues_json, "Welcome to Ferrite Live") != NULL);
    ferrite_string_free(cues_json);

    FerriteDemuxStats st = ferrite_media_session_stats(ms);
    assert(st.audio_frames == 2 && st.ts_packets == 2);
    ferrite_media_session_free(ms);

    char *caps = ferrite_engine_capabilities_json();
    assert(caps != NULL && strstr(caps, "\"engineBackend\"") != NULL);
    assert(strstr(caps, "\"ac4Policy\"") != NULL);
    assert(strstr(caps, "\"dolbyVisionPolicy\"") != NULL);
    ferrite_string_free(caps);

    printf("All Ferrite C-ABI verifications (Catalog, M3U8 Filters, M3U8 Resolution Cap, External HLS Audio, Library Delete, Format Stats, MCP, HDR, Audio, Subtitles, Smart Routing, Cast, Capabilities) passed!\n");
    return 0;
}
