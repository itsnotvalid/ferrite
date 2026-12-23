// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Security & bug regression tests for ferrite-core audit findings.

use std::net::IpAddr;

use ferrite_core::enrichment::download_opensubtitles_content;
use ferrite_core::json::{parse_json, JsonValue};
use ferrite_core::http_client::{execute_http_request_with_options, HttpExecutionOptions, HttpRequestSpec};
use ferrite_core::network::NetworkPolicy;
use ferrite_core::plugins::{
    is_blocked_webhook_ip, resolve_and_validate_plugin_webhook_target,
    validate_plugin_webhook_target, PluginRecord,
};
use ferrite_core::sha256::{constant_time_eq, hash_parental_pin, verify_parental_pin_hash};
use ferrite_core::store::{AppSettings, CatalogStore};
use ferrite_core::vfs::validate_cloud_sync_url;
use ferrite_core::xtream::{normalize_xtream_base_url, parse_xtream_live_bundle};

#[test]
fn h01_export_backup_json_redacted_strips_secrets() {
    let store = CatalogStore::open_in_memory().expect("in-memory store");
    store
        .update_settings_json(
            r#"{
                "mcpAuthToken": "super-secret-mcp-token",
                "tmdbApiKey": "secret-tmdb-key",
                "opensubtitlesApiKey": "secret-os-key",
                "cloudSyncPassword": "secret-dav-pass",
                "proxyUrl": "http://user:proxypass@proxy.example.com:8080"
            }"#,
        )
        .unwrap();

    let redacted = store.export_backup_json_redacted().unwrap();
    assert!(!redacted.contains("super-secret-mcp-token"));
    assert!(!redacted.contains("secret-tmdb-key"));
    assert!(!redacted.contains("secret-os-key"));
    assert!(!redacted.contains("secret-dav-pass"));
    assert!(!redacted.contains("proxypass"));
}

#[test]
fn h01_cloud_sync_url_requires_https_except_loopback() {
    assert!(validate_cloud_sync_url("https://dav.example.com/ferrite").is_ok());
    assert!(validate_cloud_sync_url("http://127.0.0.1:8080/dav").is_ok());
    assert!(validate_cloud_sync_url("http://localhost:8080/dav").is_ok());
    assert!(validate_cloud_sync_url("http://dav.example.com/ferrite").is_err());
    assert!(validate_cloud_sync_url("   ").is_err());
}

#[test]
fn m01_default_settings_enable_mcp_auth() {
    let defaults = AppSettings::default();
    assert!(defaults.mcp_auth_enabled, "MCP auth must default to enabled");
}

#[test]
fn m01_mcp_auth_one_time_migration_upgrades_legacy_false_installs() {
    let tmp = std::env::temp_dir().join(format!(
        "ferrite-mcp-mig-{}-{}.sqlite",
        std::process::id(),
        ferrite_core::store::generate_secure_token()
    ));

    // Seed a legacy SQLite DB directly with mcp_auth_enabled = 'false' and no migration marker.
    {
        let conn = ferrite_core::sqlite::Connection::open(&tmp).unwrap();
        conn.execute_batch(
            "CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO app_settings (key, value) VALUES ('mcp_auth_enabled', 'false');",
        )
        .unwrap();
    }

    // First open runs the one-time migration: enables auth and provisions a token.
    let migrated = CatalogStore::open(&tmp).unwrap();
    let st = migrated.get_settings().unwrap();
    assert!(st.mcp_auth_enabled, "legacy install must be migrated to mcp_auth_enabled = true");
    assert!(
        st.mcp_auth_token.as_deref().is_some_and(|t| t.len() >= 16),
        "migration must generate an MCP auth token"
    );

    // Explicit opt-out after migration must persist across restarts.
    migrated.update_settings_json(r#"{"mcpAuthEnabled":false}"#).unwrap();
    drop(migrated);

    let reopened = CatalogStore::open(&tmp).unwrap();
    assert!(
        !reopened.get_settings().unwrap().mcp_auth_enabled,
        "explicit user opt-out after migration must be preserved"
    );
    drop(reopened);
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn h06_plugin_webhook_ssrf_blocks_private_loopback_metadata_and_mapped_v6() {
    let blocked = [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.10",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "::1",
        "fe80::1",
        "fc00::1",
        "::ffff:127.0.0.1",
        "::ffff:192.168.1.1",
        "::ffff:169.254.169.254",
    ];
    for ip_s in blocked {
        let ip: IpAddr = ip_s.parse().unwrap();
        assert!(is_blocked_webhook_ip(ip), "expected {} to be blocked", ip_s);
    }
    let public_v4: IpAddr = "93.184.216.34".parse().unwrap();
    assert!(!is_blocked_webhook_ip(public_v4));

    assert!(validate_plugin_webhook_target("http://localhost:9876/mcp").is_err());
    assert!(validate_plugin_webhook_target("http://169.254.169.254/latest/meta-data/").is_err());
    assert!(validate_plugin_webhook_target("http://[::ffff:127.0.0.1]:8080/").is_err());
    assert!(validate_plugin_webhook_target("http://service.internal/hook").is_err());
    let pinned = resolve_and_validate_plugin_webhook_target("https://93.184.216.34:443/hook").unwrap();
    assert_eq!(pinned.len(), 1);
    assert_eq!(pinned[0].ip(), public_v4);
    assert_eq!(pinned[0].port(), 443);
}

#[test]
fn h06_webhook_options_do_not_follow_redirects_to_internal_targets() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    // Internal target server that must NEVER be contacted via redirect.
    let internal_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let internal_addr = internal_listener.local_addr().unwrap();
    let internal_hit = Arc::new(AtomicBool::new(false));
    let internal_hit_clone = Arc::clone(&internal_hit);
    let _ = internal_listener.set_nonblocking(true);

    // Public-simulating webhook server replying with 302 -> internal_addr.
    let redirect_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let redirect_addr = redirect_listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = redirect_listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{}/mcp\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                internal_addr
            );
            let _ = stream.write_all(resp.as_bytes());
        }
        if internal_listener.accept().is_ok() {
            internal_hit_clone.store(true, Ordering::SeqCst);
        }
    });

    let req = HttpRequestSpec::get(format!("http://{}/hook", redirect_addr));
    let opts = HttpExecutionOptions {
        follow_redirects: false,
        pinned_addrs: vec![redirect_addr],
    };
    let resp = execute_http_request_with_options(&req, &NetworkPolicy::default(), &opts).unwrap();
    assert_eq!(resp.status, 302);
    let _ = handle.join();
    assert!(
        !internal_hit.load(Ordering::SeqCst),
        "redirect target must not be contacted when follow_redirects is false"
    );
}

#[test]
fn m06_plugin_record_invalid_config_json_sanitized() {
    let rec = PluginRecord {
        identifier: "io.test.plugin".to_string(),
        name: "Test".to_string(),
        version: "1.0".to_string(),
        author: "Tester".to_string(),
        description: "Desc".to_string(),
        permissions: vec![],
        events: vec![],
        menu_items: vec![],
        config_json: r#"{invalid json, "injected": true"#.to_string(),
        enabled: true,
        is_builtin: false,
    };
    let mut out = String::new();
    rec.to_json(&mut out);
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("serialized plugin must be valid JSON");
    assert_eq!(parsed["config"], serde_json::json!({}));
}

#[test]
fn m06_m08_opensubtitles_rejects_http_and_non_numeric_file_id() {
    let store = CatalogStore::open_in_memory().unwrap();
    store
        .update_settings_json(r#"{"opensubtitlesApiKey":"dummy-key"}"#)
        .unwrap();

    let err_http = download_opensubtitles_content(&store, "http://subs.example.com/a.srt")
        .expect_err("plain http direct subtitle URL must be rejected");
    assert!(err_http.contains("https://"));

    let err_inj = download_opensubtitles_content(&store, r#"123,"extra":true"#)
        .expect_err("JSON injection in file_id must be rejected");
    assert!(err_inj.contains("file_id"));
}

#[test]
fn m07_parental_pin_pbkdf2_and_store_verification() {
    let store = CatalogStore::open_in_memory().unwrap();
    let h = hash_parental_pin("9042");
    assert!(h.starts_with("pbkdf2-sha256$100000$"));
    assert!(verify_parental_pin_hash("9042", &h));
    assert!(!verify_parental_pin_hash("9041", &h));
    assert!(constant_time_eq(b"abc", b"abc"));
    assert!(!constant_time_eq(b"abc", b"abd"));
    // Verify store roundtrip when no PIN is set returns Ok(true)
    assert!(store.verify_parental_pin("anything").unwrap());

    // Setting a PIN must not expose its hash in either redacted or non-redacted backups.
    store.set_parental_pin("4821").unwrap();
    let full_backup = store.export_backup_json().unwrap();
    let redacted_backup = store.export_backup_json_redacted().unwrap();
    assert!(!full_backup.contains("pbkdf2-sha256$"));
    assert!(!redacted_backup.contains("pbkdf2-sha256$"));

    // 5 consecutive failed attempts must trigger lockout, blocking even the valid PIN.
    for _ in 0..5 {
        assert!(!store.verify_parental_pin("0000").unwrap());
    }
    assert!(store.parental_pin_lockout_remaining_secs() > 0);
    assert!(
        !store.verify_parental_pin("4821").unwrap(),
        "valid PIN must be rejected during active lockout"
    );
}

#[test]
fn m07_parental_pin_legacy_sha256_rehashes_to_pbkdf2_on_verify() {
    let tmp = std::env::temp_dir().join(format!(
        "ferrite-pin-rehash-{}-{}.sqlite",
        std::process::id(),
        ferrite_core::store::generate_secure_token()
    ));
    let legacy_hash = ferrite_core::sha256::sha256_hex(b"ferrite-parental-v3:2468");
    {
        let store = CatalogStore::open(&tmp).unwrap();
        drop(store);
        let conn = ferrite_core::sqlite::Connection::open(&tmp).unwrap();
        let mut st = conn
            .prepare(
                "INSERT INTO app_settings (key, value) VALUES ('parental_pin_sha256', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
            )
            .unwrap();
        st.bind_text(1, &legacy_hash).unwrap();
        st.step().unwrap();
    }

    let store = CatalogStore::open(&tmp).unwrap();
    assert!(store.verify_parental_pin("2468").unwrap());
    drop(store);

    let conn = ferrite_core::sqlite::Connection::open(&tmp).unwrap();
    let mut q = conn
        .prepare("SELECT value FROM app_settings WHERE key = 'parental_pin_sha256';")
        .unwrap();
    assert!(q.step().unwrap());
    let upgraded = q.column_text(0);
    assert!(
        upgraded.starts_with("pbkdf2-sha256$100000$"),
        "legacy SHA-256 PIN hash must be upgraded to PBKDF2 on successful verification"
    );
    drop(q);
    drop(conn);
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn m08_xtream_defaults_https_and_encodes_stream_id() {
    assert_eq!(
        normalize_xtream_base_url("panel.example.com:8443/").unwrap(),
        "https://panel.example.com:8443"
    );
    assert_eq!(
        normalize_xtream_base_url("http://legacy.example.com/").unwrap(),
        "http://legacy.example.com"
    );
    let parsed = parse_xtream_live_bundle(
        "panel.example.com",
        "alice",
        "secret",
        Some("{}"),
        "[]",
        r#"[{"stream_id":"100/../../admin","name":"TestCh"}]"#,
    )
    .unwrap();
    assert_eq!(parsed.playlist.channels.len(), 1);
    let url = &parsed.playlist.channels[0].streams[0].url;
    assert!(url.starts_with("https://panel.example.com/live/"));
    assert!(!url.contains("/../"), "stream_id path traversal chars must be percent-encoded");
}

#[test]
fn l10_json_value_preserves_64bit_integer_precision() {
    let large_id: i64 = 9_007_199_254_740_993; // 2^53 + 1 (loses precision in f64)
    let raw = format!(r#"{{"id": {}}}"#, large_id);
    let parsed = parse_json(&raw).unwrap();
    let obj = parsed.as_object().unwrap();
    assert_eq!(obj["id"], JsonValue::Int(large_id));
    assert_eq!(obj["id"].as_flexible_i64(), Some(large_id));
    assert_eq!(obj["id"].as_flexible_string(), Some(large_id.to_string()));
}

#[test]
fn c01_url_authority_parser_blocks_query_fragment_ssrf_and_cloud_sync_bypasses() {
    let p = ferrite_core::network::ParsedHttpUrl::parse("https://127.0.0.1:8443?@93.184.216.34/")
        .expect("parses with authority ending at '?'");
    assert_eq!(p.host, "127.0.0.1");
    assert_eq!(p.port, 8443);

    // Webhook SSRF must block ?@ and #@ spoofing, 0.0.0.0/8, 198.18.0.0/15, ::127.0.0.1, and NAT64
    assert!(ferrite_core::plugins::validate_plugin_webhook_target(
        "https://127.0.0.1:8443?@93.184.216.34/"
    )
    .is_err());
    assert!(ferrite_core::plugins::validate_plugin_webhook_target(
        "https://169.254.169.254#@93.184.216.34/"
    )
    .is_err());
    assert!(ferrite_core::plugins::validate_plugin_webhook_target(
        "https://user:pass@93.184.216.34/hook"
    )
    .is_err());
    assert!(ferrite_core::plugins::is_blocked_webhook_ip(
        "0.1.2.3".parse().unwrap()
    ));
    assert!(ferrite_core::plugins::is_blocked_webhook_ip(
        "198.18.0.1".parse().unwrap()
    ));
    assert!(ferrite_core::plugins::is_blocked_webhook_ip(
        "::127.0.0.1".parse().unwrap()
    ));
    assert!(ferrite_core::plugins::is_blocked_webhook_ip(
        "64:ff9b::127.0.0.1".parse().unwrap()
    ));

    // Cloud-sync HTTPS enforcement must reject http://attacker.com?@127.0.0.1/
    assert!(ferrite_core::vfs::validate_cloud_sync_url("http://attacker.com?@127.0.0.1/").is_err());
    assert!(ferrite_core::vfs::validate_cloud_sync_url("http://attacker.com#@127.0.0.1/").is_err());
}

#[test]
fn h05_mcp_batch_cap_and_non_finite_json_float_rejection() {
    // JsonValue::as_f64 must reject NaN and Infinity strings
    let parsed = parse_json(r#"{"a":"NaN","b":"inf","c":"-Infinity","d":"1.5"}"#).unwrap();
    let obj = parsed.as_object().unwrap();
    assert_eq!(obj["a"].as_f64(), None);
    assert_eq!(obj["b"].as_f64(), None);
    assert_eq!(obj["c"].as_f64(), None);
    assert_eq!(obj["d"].as_f64(), Some(1.5));

    // Oversized JSON-RPC batch (>64 items) must be rejected cleanly
    let store = CatalogStore::open_in_memory().unwrap();
    let ctx = ferrite_core::mcp::McpSharedContext::new(
        ferrite_core::mcp::McpCatalogBackend::InMemory(std::sync::Mutex::new(store)),
        0,
        false,
    );
    let mut batch = String::from("[");
    for i in 0..70 {
        if i > 0 {
            batch.push(',');
        }
        batch.push_str(&format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"tools/list"}}"#,
            i
        ));
    }
    batch.push(']');
    let resp = ferrite_core::mcp::handle_jsonrpc_payload(&ctx, &batch).unwrap();
    assert!(
        resp.contains("exceeds maximum of 64 items"),
        "expected batch cap error, got: {}",
        resp
    );
}

#[test]
fn h08_media_item_url_redaction_and_backup_blocklist() {
    let redacted = ferrite_core::library::redact_url_query_secrets(
        "https://user:pw@plex.local:32400/library/parts/1?X-Plex-Token=SUPERSECRET&api_key=JELLYKEY&foo=bar",
    );
    assert!(!redacted.contains("SUPERSECRET"));
    assert!(!redacted.contains("JELLYKEY"));
    assert!(!redacted.contains("user:pw"));
    assert!(redacted.contains("foo=bar"));

    let mut store = CatalogStore::open_in_memory().unwrap();
    let orig_token = store.ensure_mcp_auth_token().unwrap();
    let _ = store
        .import_backup_json(
            r#"{"settings":{"noProxy":"*","regenerateMcpAuthToken":true,"mcpPort":1234,"sendToTvPort":4321}}"#,
            true,
        )
        .unwrap();
    let s = store.get_settings().unwrap();
    assert_ne!(s.no_proxy, "*");
    assert_eq!(s.mcp_auth_token.as_deref(), Some(orig_token.as_str()));
    assert_ne!(s.mcp_port, 1234);
    assert_ne!(s.send_to_tv_port, 4321);
}

