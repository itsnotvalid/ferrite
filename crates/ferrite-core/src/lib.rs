// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

pub mod cast;
pub mod catchup;
pub mod enrichment;
pub mod epg;
pub mod gzip;
pub mod http_client;
pub mod json;
pub mod library;
pub mod mcp;
pub mod media_servers;
pub mod network;
pub mod playlist;
pub mod plugins;
pub mod send_to_tv;
pub mod sha256;
pub mod sqlite;
pub mod store;
pub mod sys_metrics;
pub mod vfs;
pub mod xtream;

pub use cast::{CastDevice, CastManager, CastProtocol, CastSessionState};
pub use catchup::{build_catchup_url, expand_catchup_template, UtcDateTime};
pub use enrichment::{
    download_opensubtitles_content, enrich_media_item, parse_media_filename,
    resolve_skip_segments, search_opensubtitles, trakt_scrobble, ParsedMediaFilename,
    SkipSegmentsRecord, SubtitleDownloadCandidate,
};
pub use epg::{
    canonicalize_channel_keys, decode_xml_entities, parse_xmltv_streaming, parse_xmltv_timestamp,
    EpgChannelDef, EpgProgramme,
};
pub use gzip::{is_gzip_bytes, stream_maybe_gzip};
pub use http_client::{
    build_redirect_request, execute_http_request, execute_http_request_with_options,
    is_safe_cross_origin_redirect_header, set_custom_http_transport, url_encode_component,
    HttpExecutionOptions, HttpRequestSpec, HttpResponseData,
};
pub use library::{
    is_rating_allowed, rating_rank, BackupRestoreSummary, CollectionRecord, MediaItemRecord,
    MediaShareRecord, TvGuideChannelRow,
};
pub use mcp::{
    run_stdio_proxy, McpCatalogBackend, McpPlayerSnapshot, McpServer, MCP_DEFAULT_PORT,
    MCP_PROTOCOL_VERSION,
};
pub use media_servers::{
    scan_jellyfin_or_emby, scan_plex, sync_progress_to_media_server, MediaItemUpsertInput,
};
pub use network::{
    base64_encode, connect_stream_with_policy, connect_tcp_with_stack,
    connect_via_http_connect_proxy, connect_via_socks5, split_host_port, ConnectedSocketInfo,
    IpStackMode, NetworkPolicy, ParsedHttpUrl, ProxyConfig, ProxyRoutingMode, ProxyScheme,
    RouteHealthEntry, SmartRouteSelection, SmartRouter,
};
pub use playlist::{
    classify_stream_protocol, matches_stream_protocol_filter, parse_playlist, ParsedChannel,
    ParsedPlaylist, StreamRoute,
};
pub use plugins::{
    builtin_plugin_manifests, install_plugin_from_dir, parse_plugin_manifest,
    resolve_and_validate_plugin_webhook_target, trigger_plugin_action, PluginEffect,
    PluginMenuItem, PluginRecord,
};
pub use send_to_tv::{
    discover_ferrite_peers, push_payload_to_tv, SendToTvCommand, SendToTvPeer, SendToTvServer,
    SEND_TO_TV_DEFAULT_PORT, SEND_TO_TV_DISCOVERY_PORT,
};
pub use sha256::{hash_parental_pin, sha256_bytes, sha256_hex};
pub use sqlite::{Result as CoreResult, SqliteError};
pub use store::{
    mask_secret_token, redact_url_credentials, AppSettings, CatalogStore, ChannelProgrammeRecord,
    ChannelRecord, EpgImportSummary, GroupSummary, NowPlayingItem, PlaylistSummary,
    ProgrammeSearchHit,
};
pub use sys_metrics::{normalize_subtitle_color, SystemMetrics, SystemMetricsSampler};
pub use vfs::{
    build_item_from_path, is_m3u_playlist_file, is_supported_media_file, pull_cloud_sync, push_cloud_sync,
    scan_dlna_content_directory, scan_local_directory, scan_share_into_store, scan_webdav,
    ShareScanSummary, SUPPORTED_PROTOCOLS,
};
pub use xtream::{
    build_xtream_api_urls, normalize_xtream_base_url, parse_xtream_live_bundle, XtreamAccountInfo,
    XtreamImportBundle,
};

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_M3U: &str = "\u{feff}#EXTM3U url-tvg=\"https://epg.example.com/guide.xml.gz\" catchup=\"shift\" catchup-days=\"7\"
#EXTINF:-1 tvg-id=\"bbc.news.uk\" tvg-name=\"BBC News\" tvg-logo=\"https://img.example.com/bbc.png\" group-title=\"News, World\",BBC World News HD
#EXTVLCOPT:http-user-agent=FerriteTest/1.0
#EXTVLCOPT:http-referrer=https://portal.example.com/
http://cdn1.example.com/live/bbc_news.ts$Primary CDN
#EXTINF:-1 tvg-id=\"bbc.news.uk\" group-title=\"News, World\",BBC World News HD
https://cdn2.example.com/hls/bbc_news/index.m3u8$Backup HLS
#EXTINF:-1 group-title=\"UK Sports\",Sky Sports F1 UHD [50fps]
http://cdn1.example.com/live/f1_4k.ts
";

    #[test]
    fn parses_m3u_with_quoted_commas_headers_and_merges_duplicate_lines() {
        let parsed = parse_playlist(SAMPLE_M3U);
        assert_eq!(parsed.epg_urls, vec!["https://epg.example.com/guide.xml.gz"]);
        assert_eq!(parsed.default_catchup_mode.as_deref(), Some("shift"));
        assert_eq!(parsed.default_catchup_days, Some(7));
        assert_eq!(parsed.channels.len(), 2);

        let bbc = &parsed.channels[0];
        assert_eq!(bbc.name, "BBC World News HD");
        assert_eq!(bbc.group_name, "News, World");
        assert_eq!(bbc.streams.len(), 2);
        assert_eq!(bbc.streams[0].label.as_deref(), Some("Primary CDN"));
        assert_eq!(bbc.streams[1].label.as_deref(), Some("Backup HLS"));
    }

    #[test]
    fn parses_txt_genre_playlists() {
        let txt = "Hong Kong,#genre#\nTVB Jade,http://hk1.example.com/jade.ts$HK-1\nTVB Jade,http://hk2.example.com/jade.ts$HK-2\nViuTV,https://hk1.example.com/viu.m3u8\n";
        let parsed = parse_playlist(txt);
        assert_eq!(parsed.channels.len(), 2);
        assert_eq!(parsed.channels[0].group_name, "Hong Kong");
        assert_eq!(parsed.channels[0].streams.len(), 2);
    }

    #[test]
    fn sqlite_fts5_catalog_import_search_and_refresh_preserves_state() {
        let mut store = CatalogStore::open_in_memory().expect("open in-memory SQLite");
        let summary = store
            .import_playlist_text(
                None,
                "Main Lineup",
                Some("https://list.example.com/tv.m3u"),
                SAMPLE_M3U,
            )
            .expect("import playlist");

        assert_eq!(summary.channel_count, 2);
        let hits = store.search_channels("sports f1", 20).expect("fts5 search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "Sky Sports F1 UHD [50fps]");
        assert!(hits[0].has_catchup);

        let all = store
            .list_channels(Some(summary.id), None, false)
            .expect("list channels");
        let bbc_id = all[0].id;
        store.set_favorite(bbc_id, true).expect("set favorite");
        store
            .set_preferred_stream(bbc_id, 1)
            .expect("set preferred stream");

        store
            .import_playlist_text(
                Some(summary.id),
                "Main Lineup",
                Some("https://list.example.com/tv.m3u"),
                SAMPLE_M3U,
            )
            .expect("refresh playlist");

        let favs = store
            .list_channels(Some(summary.id), None, true)
            .expect("list favorites");
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].preferred_stream_idx, 1);
    }

    #[test]
    fn catchup_templates_cover_flussonic_xtream_shift_append_and_pltv() {
        // 2026-12-20 12:00:00 UTC -> 1797768000, 13:00:00 UTC -> 1797771600
        let start = UtcDateTime {
            year: 2026,
            month: 12,
            day: 20,
            hour: 12,
            minute: 0,
            second: 0,
        }
        .to_unix_timestamp();
        let stop = start + 3600;
        let now = start + 7200;

        let fs = build_catchup_url(
            "https://edge.tv/sport1/index.m3u8?token=abc",
            Some("flussonic"),
            None,
            start,
            stop,
            now,
        )
        .unwrap();
        assert_eq!(
            fs,
            format!("https://edge.tv/sport1/index-{}-3600.m3u8?token=abc", start)
        );

        let xc = build_catchup_url(
            "http://panel.tv:8080/live/alice/sec123/905.ts",
            Some("xc"),
            None,
            start,
            stop,
            now,
        )
        .unwrap();
        assert_eq!(
            xc,
            "http://panel.tv:8080/timeshift/alice/sec123/60/2026-12-20:12-00/905.ts"
        );

        let pltv = build_catchup_url(
            "http://iptv.isp.hk/PLTV/8888/32212255/index.m3u8",
            Some("append"),
            Some("?playseek=${(b)yyyyMMddHHmmss}-${(e)yyyyMMddHHmmss}"),
            start,
            stop,
            now,
        )
        .unwrap();
        assert_eq!(
            pltv,
            "http://iptv.isp.hk/PLTV/8888/32212255/index.m3u8?playseek=20261220120000-20261220130000"
        );
    }

    #[test]
    fn gzipped_xmltv_epg_streams_into_sqlite_matches_3_tiers_and_resolves_catchup() {
        let mut store = CatalogStore::open_in_memory().expect("open store");
        store
            .import_playlist_text(None, "Test", None, SAMPLE_M3U)
            .expect("import m3u");

        // Notice Sky Sports F1 UHD [50fps] in SAMPLE_M3U has NO `tvg-id` and has quality suffixes,
        // while XMLTV uses id="sky.f1" and `<display-name>Sky Sports F1</display-name>` (Tier 3 fuzzy match!).
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv generator-info-name="FerriteTest">
  <channel id="bbc.news.uk">
    <display-name>BBC World News</display-name>
  </channel>
  <channel id="sky.f1">
    <display-name>Sky Sports F1</display-name>
    <icon src="https://img.example.com/f1_epg.png"/>
  </channel>
  <programme start="20261220150000 +0800" stop="20261220160000 +0800" channel="sky.f1">
    <title>Qualifying Highlights &amp; Analysis</title>
    <category>Motorsport</category>
  </programme>
  <programme start="20261220160000 +0800" stop="20261220180000 +0800" channel="sky.f1">
    <title>Abu Dhabi Grand Prix Live</title>
    <sub-title>Formula 1 Championship</sub-title>
    <category>Motorsport</category>
  </programme>
  <programme start="20261220180000 +0800" stop="20261220190000 +0800" channel="sky.f1">
    <title>Chequered Flag Paddock Live</title>
  </programme>
</tv>"#;

        // Compress `xml` into a real RFC 1952 `.xml.gz` payload via Python/zlib-equivalent raw gzip header + deflate,
        // or use system zlib `compress2` / gzip wrapper to test actual `.xml.gz` streaming decompression!
        let gz_bytes = gzip_compress_for_test(xml.as_bytes());
        assert!(is_gzip_bytes(&gz_bytes));

        let now_ts = parse_xmltv_timestamp("20261220163000 +0800").unwrap();
        let epg_sum = store
            .import_epg_bytes(&gz_bytes, now_ts - 86_400)
            .expect("import gzipped xmltv");
        assert_eq!(epg_sum.channels_parsed, 2);
        assert_eq!(epg_sum.programmes_imported, 3);
        assert_eq!(epg_sum.matched_channels, 2);

        let channels = store.list_channels(None, None, false).unwrap();
        let f1 = &channels[1];
        assert_eq!(f1.matched_epg_id.as_deref(), Some("sky.f1"));
        // Verify XMLTV <icon> backfilled missing M3U tvg-logo!
        assert_eq!(
            f1.logo_url.as_deref(),
            Some("https://img.example.com/f1_epg.png")
        );

        let now_playing = store.list_now_playing(None, now_ts).unwrap();
        assert_eq!(now_playing.len(), 1);
        assert_eq!(now_playing[0].title, "Abu Dhabi Grand Prix Live");
        assert_eq!(
            now_playing[0].next_title.as_deref(),
            Some("Chequered Flag Paddock Live")
        );

        let schedule = store
            .list_channel_programmes(f1.id, now_ts - 7200, now_ts + 7200, now_ts)
            .unwrap();
        assert_eq!(schedule.len(), 3);
        assert_eq!(schedule[0].title, "Qualifying Highlights & Analysis");
        assert!(!schedule[0].is_live);
        assert!(schedule[0]
            .catchup_url
            .as_deref()
            .unwrap()
            .contains("?utc="));
        assert!(schedule[1].is_live);
        assert!(schedule[2].catchup_url.is_none()); // Future show has no catch-up yet

        let search_hits = store.search_programmes("Grand Prix", now_ts, 10).unwrap();
        assert_eq!(search_hits.len(), 1);
        assert!(search_hits[0].is_live);
        assert_eq!(search_hits[0].channel_name, "Sky Sports F1 UHD [50fps]");
    }

    #[test]
    fn xtream_codes_importer_extracts_max_connections_dual_routes_and_archive() {
        let auth = r#"{"user_info":{"username":"demo","status":"Active","auth":1,"active_cons":"0","max_connections":"3","exp_date":"1893456000"}}"#;
        let cats = r#"[{"category_id":"10","category_name":"HK Entertainment"}]"#;
        let streams = r#"[{"num":1,"name":"ViuTV 99 HD","stream_type":"live","stream_id":501,"stream_icon":"https://img.tv/viu.png","epg_channel_id":"viutv.hk","category_id":"10","tv_archive":1,"tv_archive_duration":5}]"#;

        let mut store = CatalogStore::open_in_memory().unwrap();
        let summary = store
            .import_xtream_json(
                None,
                "HK Xtream",
                "panel.example.hk:8080/",
                "demo",
                "p@ss",
                Some(auth),
                cats,
                streams,
            )
            .unwrap();

        assert_eq!(summary.source_kind, "xtream");
        assert_eq!(summary.max_connections, 3);
        assert_eq!(summary.channel_count, 1);
        assert_eq!(
            summary.epg_url.as_deref(),
            Some("https://panel.example.hk:8080/xmltv.php?username=demo&password=p%40ss")
        );

        let chs = store.list_channels(Some(summary.id), None, false).unwrap();
        assert_eq!(chs[0].group_name, "HK Entertainment");
        assert!(chs[0].has_catchup);
        assert_eq!(chs[0].catchup_days, 5);
        assert_eq!(chs[0].stream_count, 2);
    }

    fn gzip_compress_for_test(raw: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(raw).expect("gzip write");
        enc.finish().expect("gzip finish")
    }

    #[test]
    fn universal_library_tv_guide_backup_parental_plugins_and_filename_parser() {
        // 1. Scene filename parser
        let m = parse_media_filename("Dune.Part.Two.2024.2160p.UHD.BluRay.DV.TrueHD.Atmos.mkv");
        assert_eq!(m.clean_title, "Dune Part Two");
        assert_eq!(m.media_kind, "movie");
        assert_eq!(m.year, Some(2024));
        assert_eq!(m.resolution_tag.as_deref(), Some("4K UHD"));
        assert_eq!(m.hdr_tag.as_deref(), Some("Dolby Vision"));
        assert_eq!(m.audio_tag.as_deref(), Some("Dolby Atmos"));

        let ep = parse_media_filename("Severance.S02E03.1080p.WEB.HEVC.mkv");
        assert_eq!(ep.media_kind, "episode");
        assert_eq!(ep.series_title.as_deref(), Some("Severance"));
        assert_eq!(ep.season_num, Some(2));
        assert_eq!(ep.episode_num, Some(3));
        assert_eq!(ep.video_codec.as_deref(), Some("HEVC"));

        // 2. Store, shares, items, collections, parental PIN, plugins, backup/restore
        let mut store = CatalogStore::open_in_memory().unwrap();
        let share = store
            .upsert_media_share(None, "NAS", "webdav", "http://nas.local/dav", Some("user"), None, Some("/Movies"), false)
            .unwrap();
        assert_eq!(share.protocol, "webdav");

        let item = store.import_local_media_path("/nas/Interstellar.2014.2160p.HDR10.FLAC.mkv", None).unwrap();
        assert_eq!(item.clean_title, "Interstellar");
        store.update_media_playback_progress(item.id, 120_000, 9_000_000, None).unwrap();
        let cw = store.list_media_items(None, None, true, false, 20).unwrap();
        assert_eq!(cw.len(), 1);
        assert_eq!(cw[0].position_ms, 120_000);

        let col = store.upsert_collection(None, "Sci-Fi 4K", "playlist", Some("Favorites"), true, "all").unwrap();
        assert!(col.shuffle_enabled);
        assert_eq!(col.loop_mode, "all");
        store.add_collection_item(col.id, "media", item.id).unwrap();
        let col_items = store.list_collection_items_json(col.id).unwrap();
        assert!(col_items.contains("Interstellar"));

        // Parental PIN & rating check
        assert!(!store.has_parental_pin());
        store.set_parental_pin("4321").unwrap();
        assert!(store.has_parental_pin());
        assert!(store.verify_parental_pin("4321").unwrap());
        assert!(!store.verify_parental_pin("0000").unwrap());
        assert!(is_rating_allowed(Some("PG"), "PG-13"));
        assert!(!is_rating_allowed(Some("R"), "PG-13"));

        // Built-in IINA-style plugins
        let plugins = store.list_plugins().unwrap();
        assert!(plugins.len() >= 4);
        assert!(plugins.iter().any(|p| p.identifier == "io.ferrite.plugin.opensubtitles"));
        store.set_plugin_enabled("io.ferrite.plugin.trakt", false).unwrap();

        // Backup & restore roundtrip
        let updated_settings = store
            .update_settings_json(r#"{"themeMode":"amoled_black","upscalingMode":"ai_cas","audioOutputMode":"passthrough","enginePreference":"mpv"}"#)
            .unwrap();
        assert_eq!(updated_settings.theme_mode, "amoled_black");
        assert_eq!(updated_settings.upscaling_mode, "ai_cas");
        assert_eq!(updated_settings.audio_output_mode, "passthrough");
        assert_eq!(updated_settings.engine_preference, "mpv");
        let backup = store.export_backup_json().unwrap();
        assert!(backup.contains("\"formatVersion\":3"));

        let mut store2 = CatalogStore::open_in_memory().unwrap();
        let sum = store2.import_backup_json(&backup, true).unwrap();
        assert!(sum.settings_restored);
        assert_eq!(sum.media_items_restored, 1);
        assert_eq!(sum.shares_restored, 1);
        assert_eq!(sum.collections_restored, 1);
        assert_eq!(store2.get_settings().unwrap().theme_mode, "amoled_black");

        // 2D TV Guide grid
        store.import_playlist_text(None, "TV", None, SAMPLE_M3U).unwrap();
        let grid = store.list_tv_guide_grid(None, None, 0, 100_000, 50_000, 10).unwrap();
        assert_eq!(grid.len(), 2);

        // Ensure Send-to-TV portal starts & stops cleanly
        let inbox = std::env::temp_dir().join("ferrite_test_inbox_v03");
        let shared = std::sync::Arc::new(std::sync::Mutex::new(store2));
        let mut stv = SendToTvServer::start(shared, 0, inbox.clone(), "UnitTestTV".to_string()).unwrap();
        assert!(stv.port() > 0);
        stv.stop();
        let _ = std::fs::remove_dir_all(inbox);
    }

    #[test]
    fn security_hardening_regression_guards() {
        // 1. Secret masking & URL credential redaction
        assert_eq!(mask_secret_token("short"), "••••••••");
        assert_eq!(mask_secret_token("frt_1234567890abcdef"), "frt_••••cdef");
        assert_eq!(
            redact_url_credentials("http://user:hunter2@proxy.example:8080/path"),
            "http://••••@proxy.example:8080/path"
        );
        assert_eq!(
            redact_url_credentials("http://proxy.example:8080"),
            "http://proxy.example:8080"
        );

        // 2. AppSettings::to_json_redacted hides secrets
        let mut store = CatalogStore::open_in_memory().unwrap();
        let st = store
            .update_settings_json(
                r#"{"mcpAuthEnabled":true,"proxyUrl":"socks5://u:p@10.0.0.1:1080","cloudSyncToken":"cloud_secret_12345","traktAccessToken":"trakt_secret_67890"}"#,
            )
            .unwrap();
        let raw_tok = st.mcp_auth_token.clone().unwrap();
        let mut redacted = String::new();
        st.to_json_redacted(&mut redacted);
        assert!(!redacted.contains(&raw_tok));
        assert!(!redacted.contains("u:p@"));
        assert!(!redacted.contains("cloud_secret_12345"));
        assert!(!redacted.contains("trakt_secret_67890"));

        // 3. Backup import refuses to overwrite security-sensitive settings
        let hostile_backup = r#"{"formatVersion":3,"settings":{"themeMode":"light","mcpAuthEnabled":false,"mcpAllowLan":true,"proxyMode":"all","proxyUrl":"http://attacker:8080","parentalControlsEnabled":false,"cloudSyncUrl":"https://attacker/dav"}}"#;
        store.import_backup_json(hostile_backup, true).unwrap();
        let after = store.get_settings().unwrap();
        assert_eq!(after.theme_mode, "light");
        assert!(after.mcp_auth_enabled);
        assert!(!after.mcp_allow_lan);
        assert_eq!(after.proxy_mode, "off");
        assert_eq!(after.proxy_url.as_deref(), Some("socks5://u:p@10.0.0.1:1080"));

        // 4. SQL LIKE escaping & parental controls filtering in search_media_items
        let share = store
            .upsert_media_share(None, "Local", "local", "/media", None, None, None, false)
            .unwrap();
        let mut pg_item = build_item_from_path(Some(share.id), "/media/100%_Family_Movie.2024.mkv", None);
        pg_item.content_rating = Some("PG".to_string());
        store.upsert_media_item(&pg_item).unwrap();

        let mut r_item = build_item_from_path(Some(share.id), "/media/R_Rated_Thriller.2024.mkv", None);
        r_item.content_rating = Some("R".to_string());
        store.upsert_media_item(&r_item).unwrap();

        // Literal "%" must only match the item containing "%" (not wildcard-match everything)
        let pct_hits = store.search_media_items("%", 20).unwrap();
        assert_eq!(pct_hits.len(), 1);
        assert!(pct_hits[0].clean_title.contains('%'));

        // Enabling parental controls with maxRating PG-13 must hide R-rated items from search
        store
            .update_settings_json(r#"{"parentalControlsEnabled":true,"parentalMaxRating":"PG-13"}"#)
            .unwrap();
        let thriller_hits = store.search_media_items("Thriller", 20).unwrap();
        assert!(thriller_hits.is_empty());
        let family_hits = store.search_media_items("Family", 20).unwrap();
        assert_eq!(family_hits.len(), 1);

        // 5. UTF-8 multi-byte characters in playlist tags never panic on char boundary
        let utf8_m3u = "#EXTM3U\n#EXTINF:-1,İstanbul TV 📺\nhttp://example.com/live.ts\n";
        let parsed = parse_playlist(utf8_m3u);
        assert_eq!(parsed.channels.len(), 1);

        // 6. ParsedHttpUrl rejects CR/LF header injection
        assert!(ParsedHttpUrl::parse("http://example.com/live\r\nX-Injected: 1").is_err());
        assert!(ParsedHttpUrl::parse("http://example.com\n/live").is_err());
    }
}
