// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! IINA-style cross-platform plugin architecture for Ferrite.
//! Modeled after IINA's `Info.json` manifest (identifier, version, permissions, events, menu items,
//! preferences), running identically on macOS, iOS, tvOS, Android, Windows, and Linux with zero
//! external dependencies.

use std::path::Path;

use crate::http_client::{execute_http_request_with_options, HttpExecutionOptions, HttpRequestSpec};
use crate::json::{parse_json, push_json_opt_str, push_json_str};
use crate::store::CatalogStore;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginMenuItem {
    pub id: String,
    pub title: String,
    pub shortcut: Option<String>,
    /// `"builtin"` | `"webhook"` | `"open-stream"` | `"osd"`
    pub action_type: String,
    pub action_target: String,
}

impl PluginMenuItem {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"id\":");
        push_json_str(out, &self.id);
        out.push_str(",\"title\":");
        push_json_str(out, &self.title);
        out.push_str(",\"shortcut\":");
        push_json_opt_str(out, self.shortcut.as_deref());
        out.push_str(",\"actionType\":");
        push_json_str(out, &self.action_type);
        out.push_str(",\"actionTarget\":");
        push_json_str(out, &self.action_target);
        out.push('}');
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRecord {
    pub identifier: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub permissions: Vec<String>,
    pub events: Vec<String>,
    pub menu_items: Vec<PluginMenuItem>,
    pub config_json: String,
    pub enabled: bool,
    pub is_builtin: bool,
}

impl PluginRecord {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"identifier\":");
        push_json_str(out, &self.identifier);
        out.push_str(",\"name\":");
        push_json_str(out, &self.name);
        out.push_str(",\"version\":");
        push_json_str(out, &self.version);
        out.push_str(",\"author\":");
        push_json_str(out, &self.author);
        out.push_str(",\"description\":");
        push_json_str(out, &self.description);
        out.push_str(",\"permissions\":[");
        for (i, p) in self.permissions.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_str(out, p);
        }
        out.push_str("],\"events\":[");
        for (i, e) in self.events.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_str(out, e);
        }
        out.push_str("],\"menuItems\":[");
        for (i, m) in self.menu_items.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            m.to_json(out);
        }
        out.push_str("],\"config\":");
        let trimmed_cfg = self.config_json.trim();
        if trimmed_cfg.is_empty() {
            out.push_str("{}");
        } else if let Ok(parsed_cfg) = serde_json::from_str::<serde_json::Value>(trimmed_cfg) {
            out.push_str(&parsed_cfg.to_string());
        } else {
            out.push_str("{}");
        }
        out.push_str(",\"enabled\":");
        out.push_str(if self.enabled { "true" } else { "false" });
        out.push_str(",\"isBuiltin\":");
        out.push_str(if self.is_builtin { "true" } else { "false" });
        out.push('}');
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginEffect {
    pub plugin_id: String,
    /// `"osd"` | `"open-stream"` | `"builtin"` | `"webhook-result"` | `"error"`
    pub kind: String,
    pub message: String,
}

impl PluginEffect {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"pluginId\":");
        push_json_str(out, &self.plugin_id);
        out.push_str(",\"kind\":");
        push_json_str(out, &self.kind);
        out.push_str(",\"message\":");
        push_json_str(out, &self.message);
        out.push('}');
    }
}

pub fn builtin_plugin_manifests() -> Vec<&'static str> {
    vec![
        r#"{
  "identifier": "io.ferrite.plugin.opensubtitles",
  "name": "OpenSubtitles One-Tap",
  "version": "1.0.0",
  "author": "Ferrite Contributors",
  "description": "Search and download subtitles in one tap using OpenSubtitles hash & title matching.",
  "permissions": ["network", "subtitle-provider", "osd", "menu"],
  "events": ["file-loaded", "subtitle-search"],
  "menuItems": [{"id": "search_subs", "title": "Search OpenSubtitles", "shortcut": "Cmd+Shift+S", "actionType": "builtin", "actionTarget": "opensubtitles.search"}]
}"#,
        r#"{
  "identifier": "io.ferrite.plugin.introdb",
  "name": "IntroDB Auto-Skip",
  "version": "1.0.0",
  "author": "Ferrite Contributors",
  "description": "Skip TV intros and credits automatically using IntroDB.app, TheIntroDB.org, and embedded chapters.",
  "permissions": ["network", "osd", "menu"],
  "events": ["file-loaded", "playback-started"],
  "menuItems": [{"id": "resolve_skip", "title": "Fetch Intro/Credits Markers", "shortcut": "Cmd+I", "actionType": "builtin", "actionTarget": "introdb.resolve"}]
}"#,
        r#"{
  "identifier": "io.ferrite.plugin.trakt",
  "name": "Trakt.tv Scrobbler",
  "version": "1.0.0",
  "author": "Ferrite Contributors",
  "description": "Scrobble playback progress, watched history, and ratings with Trakt.tv.",
  "permissions": ["network", "menu"],
  "events": ["playback-started", "playback-ended"],
  "menuItems": [{"id": "scrobble_now", "title": "Sync Watch State to Trakt", "actionType": "builtin", "actionTarget": "trakt.sync"}]
}"#,
        r#"{
  "identifier": "io.ferrite.plugin.metadata-trailers",
  "name": "Apple & TMDB Metadata + Trailers",
  "version": "1.0.0",
  "author": "Ferrite Contributors",
  "description": "Automatically fetch posters, backdrops, cast info, ratings, and playable HD video trailers.",
  "permissions": ["network", "metadata-provider", "sidebar"],
  "events": ["file-loaded", "metadata-lookup"],
  "menuItems": [{"id": "enrich_all", "title": "Refresh Library Artwork & Trailers", "actionType": "builtin", "actionTarget": "metadata.enrich_all"}]
}"#,
    ]
}

/// Parses an IINA-compatible `Info.json` / `.ferriteplugin` manifest JSON string.
pub fn parse_plugin_manifest(manifest_json: &str, is_builtin: bool) -> Result<PluginRecord, String> {
    let val = parse_json(manifest_json)?;
    let obj = val
        .as_object()
        .ok_or_else(|| "Plugin manifest must be a JSON object".to_string())?;
    let identifier = obj
        .get("identifier")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Plugin manifest missing required 'identifier'".to_string())?
        .to_string();
    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&identifier)
        .to_string();
    let version = obj
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("1.0.0")
        .to_string();
    let author = obj
        .get("author")
        .and_then(|v| v.as_str())
        .unwrap_or("Community")
        .to_string();
    let description = obj
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let permissions = obj
        .get("permissions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let events = obj
        .get("events")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let mut menu_items = Vec::new();
    if let Some(arr) = obj
        .get("menuItems")
        .or_else(|| obj.get("menu_items"))
        .and_then(|v| v.as_array())
    {
        for item in arr {
            if let Some(mo) = item.as_object() {
                let id = mo
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("action")
                    .to_string();
                let title = mo
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&id)
                    .to_string();
                let shortcut = mo
                    .get("shortcut")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let action_type = mo
                    .get("actionType")
                    .or_else(|| mo.get("action_type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("osd")
                    .to_string();
                let action_target = mo
                    .get("actionTarget")
                    .or_else(|| mo.get("action_target"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                menu_items.push(PluginMenuItem {
                    id,
                    title,
                    shortcut,
                    action_type,
                    action_target,
                });
            }
        }
    }

    Ok(PluginRecord {
        identifier,
        name,
        version,
        author,
        description,
        permissions,
        events,
        menu_items,
        config_json: "{}".to_string(),
        enabled: true,
        is_builtin,
    })
}

pub fn install_plugin_from_dir(store: &CatalogStore, dir: &Path) -> Result<PluginRecord, String> {
    let info_path = if dir.is_file() {
        dir.to_path_buf()
    } else {
        dir.join("Info.json")
    };
    const MAX_PLUGIN_MANIFEST_BYTES: u64 = 1024 * 1024;
    let meta = std::fs::metadata(&info_path)
        .map_err(|e| format!("Could not stat {}: {}", info_path.display(), e))?;
    if meta.len() > MAX_PLUGIN_MANIFEST_BYTES {
        return Err(format!("Plugin manifest {} exceeds 1 MiB limit", info_path.display()));
    }
    let raw = std::fs::read_to_string(&info_path)
        .map_err(|e| format!("Could not read {}: {}", info_path.display(), e))?;
    let rec = parse_plugin_manifest(&raw, false)?;
    store
        .upsert_plugin(&rec, &raw)
        .map_err(|e| e.to_string())?;
    Ok(rec)
}

pub fn trigger_plugin_action(
    store: &CatalogStore,
    identifier: &str,
    action_id: &str,
    payload_json: &str,
) -> Result<PluginEffect, String> {
    let plugins = store.list_plugins().map_err(|e| e.to_string())?;
    let plugin = plugins
        .into_iter()
        .find(|p| p.identifier == identifier)
        .ok_or_else(|| format!("Plugin not found: {}", identifier))?;
    if !plugin.enabled {
        return Err(format!("Plugin '{}' is disabled", plugin.name));
    }

    let item = plugin
        .menu_items
        .iter()
        .find(|m| m.id == action_id)
        .or_else(|| plugin.menu_items.first());

    let Some(action) = item else {
        return Ok(PluginEffect {
            plugin_id: plugin.identifier,
            kind: "osd".to_string(),
            message: format!("Triggered {}", plugin.name),
        });
    };

    match action.action_type.as_str() {
        "builtin" => Ok(PluginEffect {
            plugin_id: plugin.identifier,
            kind: "builtin".to_string(),
            message: action.action_target.clone(),
        }),
        "open-stream" => Ok(PluginEffect {
            plugin_id: plugin.identifier,
            kind: "open-stream".to_string(),
            message: action.action_target.clone(),
        }),
        "webhook" => {
            if !plugin.permissions.iter().any(|p| p == "network") {
                return Err(format!(
                    "Plugin '{}' lacks 'network' permission for webhook actions",
                    plugin.name
                ));
            }
            let pinned_addrs = resolve_and_validate_plugin_webhook_target(&action.action_target)?;
            let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
            let req = HttpRequestSpec {
                method: "POST".to_string(),
                url: action.action_target.clone(),
                headers: vec![("Content-Type".to_string(), "application/json".to_string())],
                body: payload_json.as_bytes().to_vec(),
                timeout_ms: 8_000,
            };
            let opts = HttpExecutionOptions {
                follow_redirects: false,
                pinned_addrs,
            };
            let resp = execute_http_request_with_options(&req, &policy, &opts)?;
            Ok(PluginEffect {
                plugin_id: plugin.identifier,
                kind: "webhook-result".to_string(),
                message: format!("HTTP {}: {}", resp.status, resp.text_utf8()),
            })
        }
        _ => Ok(PluginEffect {
            plugin_id: plugin.identifier,
            kind: "osd".to_string(),
            message: if action.action_target.is_empty() {
                format!("{}: {}", plugin.name, action.title)
            } else {
                action.action_target.clone()
            },
        }),
    }
}


/// Returns `true` if `ip` is loopback, link-local, RFC 1918 private, CGNAT, ULA, multicast,
/// unspecified, or an IPv4-mapped IPv6 address pointing to any of those ranges.
pub fn is_blocked_webhook_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let oct = v4.octets();
            let is_this_network = oct[0] == 0; // 0.0.0.0/8 ("this host on this network")
            let is_cgnat = oct[0] == 100 && (oct[1] & 0b1100_0000) == 64; // 100.64.0.0/10
            let is_benchmark = oct[0] == 198 && (oct[1] == 18 || oct[1] == 19); // 198.18.0.0/15
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || is_this_network
                || is_cgnat
                || is_benchmark
        }
        std::net::IpAddr::V6(v6) => {
            // `to_ipv4()` handles both IPv4-mapped (::ffff:a.b.c.d) and deprecated IPv4-compatible (::a.b.c.d).
            if let Some(embedded_v4) = v6.to_ipv4() {
                return is_blocked_webhook_ip(std::net::IpAddr::V4(embedded_v4));
            }
            let seg = v6.segments();
            // NAT64 well-known prefix 64:ff9b::/96 embeds an IPv4 address in the low 32 bits.
            if seg[0] == 0x0064
                && seg[1] == 0xff9b
                && seg[2] == 0
                && seg[3] == 0
                && seg[4] == 0
                && seg[5] == 0
            {
                let v4 = std::net::Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    (seg[6] & 0xff) as u8,
                    (seg[7] >> 8) as u8,
                    (seg[7] & 0xff) as u8,
                );
                return is_blocked_webhook_ip(std::net::IpAddr::V4(v4));
            }
            let seg0 = seg[0];
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            let is_ula = (seg0 & 0xfe00) == 0xfc00;
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_link_local
                || is_ula
        }
    }
}

/// Resolves and validates a plugin webhook URL against SSRF targets, returning the
/// pre-validated socket addresses so the HTTP transport can pin connections and prevent DNS rebinding.
pub fn resolve_and_validate_plugin_webhook_target(
    url: &str,
) -> Result<Vec<std::net::SocketAddr>, String> {
    use std::net::{SocketAddr, ToSocketAddrs};
    if url.contains('#') {
        return Err("Plugin webhook URL must not contain URL fragments".to_string());
    }
    let parsed = crate::network::ParsedHttpUrl::parse(url)?;
    if parsed.has_userinfo() {
        return Err("Plugin webhook URL must not contain embedded userinfo credentials".to_string());
    }
    let bare_host = parsed.host.trim_matches(['[', ']']).to_ascii_lowercase();
    if bare_host.is_empty()
        || bare_host == "localhost"
        || bare_host.ends_with(".localhost")
        || bare_host.ends_with(".local")
        || bare_host.ends_with(".internal")
    {
        return Err("Plugin webhook blocked for local/internal hostname".to_string());
    }
    if let Ok(ip) = bare_host.parse::<std::net::IpAddr>() {
        if is_blocked_webhook_ip(ip) {
            return Err("Plugin webhook blocked for private/loopback/link-local IP".to_string());
        }
        return Ok(vec![SocketAddr::new(ip, parsed.port)]);
    }
    let addrs = (bare_host.as_str(), parsed.port)
        .to_socket_addrs()
        .map_err(|e| format!("Plugin webhook DNS resolution failed: {}", e))?;
    let mut validated = Vec::new();
    for addr in addrs {
        if is_blocked_webhook_ip(addr.ip()) {
            return Err(
                "Plugin webhook blocked: resolved to private/loopback/link-local IP".to_string(),
            );
        }
        validated.push(addr);
    }
    if validated.is_empty() {
        return Err("Plugin webhook DNS resolution returned no addresses".to_string());
    }
    Ok(validated)
}

/// Validates a plugin webhook URL against SSRF targets, resolving DNS hostnames before dispatch.
pub fn validate_plugin_webhook_target(url: &str) -> Result<(), String> {
    resolve_and_validate_plugin_webhook_target(url).map(|_| ())
}
