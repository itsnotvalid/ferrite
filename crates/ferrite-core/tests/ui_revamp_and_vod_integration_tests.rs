// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Cross-subsystem integration tests verifying uniformity across CatalogStore, Media Library deletion,
// FTS5 cleanup, VFS .m3u8 discovery, stream protocol filters, persisted UI layout & M3U8 resolution settings,
// MCP control surface, and strict zero-telemetry policy.

use std::sync::{Arc, Mutex};

use ferrite_core::{
    classify_stream_protocol, matches_stream_protocol_filter, scan_local_directory, AppSettings,
    CatalogStore, McpPlayerSnapshot, McpServer,
};

#[test]
fn settings_hls_resolution_and_resizable_sidebar_width_persist_and_clamp() {
    let store = CatalogStore::open_in_memory().expect("open in-memory store");
    let defaults = store.get_settings().expect("default settings");
    assert_eq!(defaults.hls_max_height, 0, "M3U8 resolution must default to Auto (0)");
    assert_eq!(defaults.sidebar_width, 240, "Resizable sidebar must default to 240px");

    let updated_json = store
        .update_settings_json(r#"{"hlsMaxHeight":1080,"sidebarWidth":310}"#)
        .expect("update settings json");
    assert_eq!(updated_json.hls_max_height, 1080);
    assert_eq!(updated_json.sidebar_width, 310);

    // Out-of-bounds sidebar widths clamp cleanly to [160, 520]
    let clamped_low = store
        .update_settings_json(r#"{"sidebarWidth":40}"#)
        .expect("clamp low");
    assert_eq!(clamped_low.sidebar_width, 160);

    let clamped_high = store
        .update_settings_json(r#"{"sidebarWidth":9999}"#)
        .expect("clamp high");
    assert_eq!(clamped_high.sidebar_width, 520);

    // Backup export & restore preserves hls_max_height and sidebar_width
    let backup = store.export_backup_json().expect("export backup");
    assert!(backup.contains("\"hlsMaxHeight\":1080"));
    assert!(backup.contains("\"sidebarWidth\":520"));

    let mut store2 = CatalogStore::open_in_memory().expect("open second store");
    let sum = store2.import_backup_json(&backup, false).expect("restore backup");
    assert!(sum.settings_restored);
    let restored: AppSettings = store2.get_settings().expect("restored settings");
    assert_eq!(restored.hls_max_height, 1080);
    assert_eq!(restored.sidebar_width, 520);
}

#[test]
fn m3u8_protocol_classification_kodi_headers_and_filtered_channel_queries_are_uniform() {
    assert_eq!(classify_stream_protocol("https://cdn.example.com/master.m3u8?token=abc"), "m3u8");
    assert_eq!(classify_stream_protocol("http://iptv.local/playlist.m3u"), "m3u8");
    assert_eq!(classify_stream_protocol("http://iptv.local/live/101.ts"), "ts");
    assert_eq!(classify_stream_protocol("udp://@239.1.1.1:5000"), "udp_rtp");
    assert_eq!(classify_stream_protocol("rtp://[ff15::1]:5004"), "udp_rtp");
    assert_eq!(classify_stream_protocol("https://live.example.com/room.flv"), "flv");

    assert!(matches_stream_protocol_filter("https://cdn.example.com/live.m3u8", &[], false, 1, "m3u8"));
    assert!(matches_stream_protocol_filter("https://cdn.example.com/live.m3u8", &[], false, 1, "hls"));
    assert!(!matches_stream_protocol_filter("http://cdn.example.com/live.ts", &[], false, 1, "m3u8"));
    assert!(matches_stream_protocol_filter("udp://@239.0.0.1:1234", &[], false, 1, "udp"));

    let mut store = CatalogStore::open_in_memory().expect("open store");
    let m3u_payload = "\
#EXTM3U
#EXTINF:-1 group-title=\"HK Free\" catchup=\"default\" catchup-days=\"7\",RTHK 31 HLS
#KODIPROP:inputstream.adaptive.manifest_type=hls
https://rthk.example.hk/live/31.m3u8|User-Agent=FerriteTest/1.0&Referer=https://rthk.hk/
#EXTINF:-1 group-title=\"HK Free\",TVB Jade TS
http://ts.example.hk:8080/live/jade.ts
#EXTINF:-1 group-title=\"Multicast\",Now Sports Multicast
udp://@239.255.1.10:5000
";
    let sum = store
        .import_playlist_text(None, "Mixed Protocols", None, m3u_payload)
        .expect("import mixed playlist");
    assert_eq!(sum.channel_count, 3);

    let m3u8_only = store
        .list_channels_filtered(None, None, false, Some("m3u8"), None, false)
        .expect("filter m3u8");
    assert_eq!(m3u8_only.len(), 1);
    assert_eq!(m3u8_only[0].name, "RTHK 31 HLS");
    assert_eq!(m3u8_only[0].active_user_agent.as_deref(), Some("FerriteTest/1.0"));
    assert_eq!(m3u8_only[0].active_referer.as_deref(), Some("https://rthk.hk/"));

    let ts_only = store
        .list_channels_filtered(None, None, false, Some("ts"), None, false)
        .expect("filter ts");
    assert_eq!(ts_only.len(), 1);
    assert_eq!(ts_only[0].name, "TVB Jade TS");

    let udp_only = store
        .list_channels_filtered(None, None, false, Some("udp"), None, false)
        .expect("filter udp");
    assert_eq!(udp_only.len(), 1);
    assert_eq!(udp_only[0].name, "Now Sports Multicast");

    let catchup_only = store
        .list_channels_filtered(None, None, false, Some("catchup"), None, false)
        .expect("filter catchup");
    assert_eq!(catchup_only.len(), 1);
    assert_eq!(catchup_only[0].name, "RTHK 31 HLS");

    // Combined FTS5 search + protocol filter
    let search_mismatch = store
        .list_channels_filtered(None, None, false, Some("m3u8"), Some("Jade"), false)
        .expect("search + filter mismatch");
    assert!(search_mismatch.is_empty());

    let search_match = store
        .list_channels_filtered(None, Some("HK Free"), false, Some("m3u8"), Some("RTHK"), false)
        .expect("search + group + filter match");
    assert_eq!(search_match.len(), 1);
}

#[test]
fn library_delete_clear_collection_cleanup_and_vfs_m3u8_discovery_leave_no_fts_orphans() {
    let store = CatalogStore::open_in_memory().expect("open store");

    let tmp_dir = std::env::temp_dir().join(format!(
        "ferrite_vfs_m3u8_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).expect("create temp media dir");

    std::fs::write(tmp_dir.join("Concert.2026.2160p.HDR10.m3u8"), b"#EXTM3U\n").unwrap();
    std::fs::write(tmp_dir.join("Interstellar.2014.1080p.mkv"), b"fake").unwrap();

    let indexed = scan_local_directory(&store, None, &tmp_dir, 0).expect("scan local dir");
    assert_eq!(indexed, 2, "VFS scanner must index both .m3u8 and .mkv files");

    let all_items = store
        .list_media_items(None, None, false, false, 50)
        .expect("list media items");
    assert_eq!(all_items.len(), 2);

    let concert = all_items
        .iter()
        .find(|i| i.stream_url.ends_with(".m3u8"))
        .expect("m3u8 item indexed");

    let col = store
        .upsert_collection(None, "4K Streams", "playlist", None, true, "all")
        .expect("create collection");
    store
        .add_collection_item(col.id, "media", concert.id)
        .expect("add media to collection");

    // Delete single item -> must return true once, false on repeat, and purge FTS5 + collection_items
    assert!(store.delete_media_item(concert.id).expect("delete item"));
    assert!(!store.delete_media_item(concert.id).expect("delete missing item"));

    let fts_after = store
        .search_media_items("Concert", 20)
        .expect("search FTS after delete");
    assert!(fts_after.is_empty(), "Deleted item must be purged from media_items_fts");

    let cols_after = store.list_collections().expect("list collections");
    assert_eq!(
        cols_after[0].item_count, 0,
        "Deleted media item must be removed from collections"
    );

    // Clear remaining items
    let cleared = store.clear_media_items(None).expect("clear all items");
    assert_eq!(cleared, 1);
    assert!(store
        .list_media_items(None, None, false, false, 50)
        .unwrap()
        .is_empty());
    assert!(store
        .search_media_items("Interstellar", 20)
        .unwrap()
        .is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn mcp_vod_controls_hls_resolution_library_delete_and_zero_telemetry_snapshot() {
    let store = CatalogStore::open_in_memory().expect("open store");
    let item = store
        .import_local_media_path("https://vod.example.com/film.m3u8", Some("Test HLS Film"))
        .expect("import vod m3u8");

    let shared = Arc::new(Mutex::new(store));
    let mut srv =
        McpServer::start_with_shared_store(shared, 0, false).expect("start loopback mcp server");
    let snap = McpPlayerSnapshot {
        is_playing: true,
        active_tab: "video".to_string(),
        is_fullscreen: false,
        playback_speed: 1.25,
        position_ms: 42_000,
        duration_ms: 180_000,
        hls_max_height: 1080,
        incoming_video_codec: Some("H.265 (HEVC)".to_string()),
        incoming_audio_codec: Some("E-AC-3".to_string()),
        incoming_codec: Some("H.265 (HEVC) + E-AC-3".to_string()),
        playback_format: Some("VideoToolbox P010 10-bit HDR10 · CoreAudio Float32 PCM".to_string()),
        current_media_item_id: Some(item.id),
        ..Default::default()
    };
    let mut json = String::new();
    snap.to_json(&mut json);
    assert!(json.contains("\"activeTab\":\"video\""));
    assert!(json.contains("\"hlsMaxHeight\":1080"));
    assert!(json.contains("\"incomingCodec\":\"H.265 (HEVC) + E-AC-3\""));
    assert!(json.contains("\"playbackFormat\":\"VideoToolbox P010 10-bit HDR10 · CoreAudio Float32 PCM\""));
    assert!(
        !json.to_ascii_lowercase().contains("telemetry"),
        "Snapshot JSON must never expose or collect telemetry fields: {}",
        json
    );
    srv.update_player_status_json(&json);
    srv.stop();
}
