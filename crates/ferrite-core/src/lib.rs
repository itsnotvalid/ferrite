// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

pub mod cast;
pub mod catchup;
pub mod epg;
pub mod gzip;
pub mod json;
pub mod mcp;
pub mod network;
pub mod playlist;
pub mod sqlite;
pub mod store;
pub mod xtream;

pub use cast::{CastDevice, CastManager, CastProtocol, CastSessionState};
pub use catchup::{build_catchup_url, expand_catchup_template, UtcDateTime};
pub use epg::{
    canonicalize_channel_keys, decode_xml_entities, parse_xmltv_streaming, parse_xmltv_timestamp,
    EpgChannelDef, EpgProgramme,
};
pub use gzip::{is_gzip_bytes, stream_maybe_gzip};
pub use mcp::{
    run_stdio_proxy, McpCatalogBackend, McpPlayerSnapshot, McpServer, MCP_DEFAULT_PORT,
    MCP_PROTOCOL_VERSION,
};
pub use network::{
    base64_encode, connect_stream_with_policy, connect_tcp_with_stack,
    connect_via_http_connect_proxy, connect_via_socks5, split_host_port, ConnectedSocketInfo,
    IpStackMode, NetworkPolicy, ParsedHttpUrl, ProxyConfig, ProxyRoutingMode, ProxyScheme,
    RouteHealthEntry, SmartRouteSelection, SmartRouter,
};
pub use playlist::{parse_playlist, ParsedChannel, ParsedPlaylist, StreamRoute};
pub use sqlite::{Result as CoreResult, SqliteError};
pub use store::{
    AppSettings, CatalogStore, ChannelProgrammeRecord, ChannelRecord, EpgImportSummary,
    GroupSummary, NowPlayingItem, PlaylistSummary, ProgrammeSearchHit,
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
            Some("http://panel.example.hk:8080/xmltv.php?username=demo&password=p%40ss")
        );

        let chs = store.list_channels(Some(summary.id), None, false).unwrap();
        assert_eq!(chs[0].group_name, "HK Entertainment");
        assert!(chs[0].has_catchup);
        assert_eq!(chs[0].catchup_days, 5);
        assert_eq!(chs[0].stream_count, 2);
    }

    fn gzip_compress_for_test(raw: &[u8]) -> Vec<u8> {
        use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
        #[repr(C)]
        struct ZStream {
            next_in: *const u8,
            avail_in: c_uint,
            total_in: c_ulong,
            next_out: *mut u8,
            avail_out: c_uint,
            total_out: c_ulong,
            msg: *const c_char,
            state: *mut c_void,
            zalloc: *const c_void,
            zfree: *const c_void,
            opaque: *mut c_void,
            data_type: c_int,
            adler: c_ulong,
            reserved: c_ulong,
        }
        extern "C" {
            fn zlibVersion() -> *const c_char;
            fn deflateInit2_(
                strm: *mut ZStream,
                level: c_int,
                method: c_int,
                window_bits: c_int,
                mem_level: c_int,
                strategy: c_int,
                version: *const c_char,
                stream_size: c_int,
            ) -> c_int;
            fn deflate(strm: *mut ZStream, flush: c_int) -> c_int;
            fn deflateEnd(strm: *mut ZStream) -> c_int;
        }

        let mut out = vec![0u8; raw.len() + 128];
        let mut strm = ZStream {
            next_in: raw.as_ptr(),
            avail_in: raw.len() as c_uint,
            total_in: 0,
            next_out: out.as_mut_ptr(),
            avail_out: out.len() as c_uint,
            total_out: 0,
            msg: std::ptr::null(),
            state: std::ptr::null_mut(),
            zalloc: std::ptr::null(),
            zfree: std::ptr::null(),
            opaque: std::ptr::null_mut(),
            data_type: 0,
            adler: 0,
            reserved: 0,
        };
        unsafe {
            assert_eq!(
                deflateInit2_(
                    &mut strm,
                    6,
                    8,
                    16 + 15, // GZIP wrapper
                    8,
                    0,
                    zlibVersion(),
                    std::mem::size_of::<ZStream>() as c_int
                ),
                0
            );
            assert_eq!(deflate(&mut strm, 4 /* Z_FINISH */), 1 /* Z_STREAM_END */);
            let total = strm.total_out as usize;
            deflateEnd(&mut strm);
            out.truncate(total);
        }
        out
    }
}
