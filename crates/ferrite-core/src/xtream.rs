// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::json::parse_json;
use crate::playlist::{ParsedChannel, ParsedPlaylist, StreamRoute};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XtreamAccountInfo {
    pub base_url: String,
    pub username: String,
    pub status: String,
    pub max_connections: u32,
    pub active_connections: u32,
    pub exp_date: Option<i64>,
    pub xmltv_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XtreamImportBundle {
    pub account: XtreamAccountInfo,
    pub playlist: ParsedPlaylist,
}

/// Normalizes an Xtream server address (e.g., `"panel.example.com:8080/"` -> `"http://panel.example.com:8080"`).
pub fn normalize_xtream_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Xtream server URL cannot be empty".to_string());
    }
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{}", trimmed)
    };
    Ok(with_scheme)
}

/// Builds `(auth_url, live_categories_url, live_streams_url, xmltv_url)` for an Xtream Codes account.
pub fn build_xtream_api_urls(
    server_url: &str,
    username: &str,
    password: &str,
) -> Result<(String, String, String, String), String> {
    let base = normalize_xtream_base_url(server_url)?;
    let u = percent_encode_query_component(username.trim());
    let p = percent_encode_query_component(password.trim());

    let auth = format!("{}/player_api.php?username={}&password={}", base, u, p);
    let cats = format!("{}&action=get_live_categories", auth);
    let streams = format!("{}&action=get_live_streams", auth);
    let xmltv = format!("{}/xmltv.php?username={}&password={}", base, u, p);
    Ok((auth, cats, streams, xmltv))
}

/// Parses Xtream Codes JSON payloads (`auth_json`, `categories_json`, `live_streams_json`)
/// into a `ParsedPlaylist` with dual TS + HLS routes, `max_connections` metadata, and `xc` catch-up flags.
pub fn parse_xtream_live_bundle(
    server_url: &str,
    username: &str,
    password: &str,
    auth_json: Option<&str>,
    categories_json: &str,
    live_streams_json: &str,
) -> Result<XtreamImportBundle, String> {
    let base = normalize_xtream_base_url(server_url)?;
    let clean_user = username.trim();
    let clean_pass = password.trim();
    let (_, _, _, xmltv_url) = build_xtream_api_urls(&base, clean_user, clean_pass)?;

    let mut status = String::from("Active");
    let mut max_connections = 1u32;
    let mut active_connections = 0u32;
    let mut exp_date = None;

    if let Some(auth_raw) = auth_json.filter(|s| !s.trim().is_empty()) {
        let auth_val = parse_json(auth_raw)?;
        if let Some(user_info) = auth_val
            .as_object()
            .and_then(|o| o.get("user_info"))
            .and_then(|u| u.as_object())
        {
            if let Some(auth_flag) = user_info.get("auth").and_then(|v| v.as_flexible_i64()) {
                if auth_flag == 0 {
                    return Err("Xtream authentication rejected (invalid username or password)".to_string());
                }
            }
            if let Some(st) = user_info.get("status").and_then(|v| v.as_str()) {
                status = st.to_string();
            }
            if let Some(mc) = user_info
                .get("max_connections")
                .and_then(|v| v.as_flexible_i64())
            {
                if mc > 0 {
                    max_connections = mc as u32;
                }
            }
            if let Some(ac) = user_info
                .get("active_cons")
                .and_then(|v| v.as_flexible_i64())
            {
                if ac >= 0 {
                    active_connections = ac as u32;
                }
            }
            exp_date = user_info.get("exp_date").and_then(|v| v.as_flexible_i64());
        }
    }

    // Parse category_id -> category_name map
    let mut cat_map: HashMap<String, String> = HashMap::new();
    if !categories_json.trim().is_empty() {
        if let Ok(cats_val) = parse_json(categories_json) {
            if let Some(arr) = cats_val.as_array() {
                for item in arr {
                    if let Some(obj) = item.as_object() {
                        let cid = obj
                            .get("category_id")
                            .and_then(|v| v.as_flexible_string())
                            .unwrap_or_default();
                        let cname = obj
                            .get("category_name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Live TV")
                            .trim();
                        if !cid.is_empty() && !cname.is_empty() {
                            cat_map.insert(cid, cname.to_string());
                        }
                    }
                }
            }
        }
    }

    let streams_val = parse_json(live_streams_json)?;
    let streams_arr = streams_val
        .as_array()
        .ok_or_else(|| "Xtream get_live_streams response is not a JSON array".to_string())?;

    let enc_user = percent_encode_query_component(clean_user);
    let enc_pass = percent_encode_query_component(clean_pass);

    let mut channels = Vec::with_capacity(streams_arr.len());
    for item in streams_arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(stream_id) = obj
            .get("stream_id")
            .and_then(|v| v.as_flexible_string())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&stream_id)
            .to_string();

        let group_name = obj
            .get("category_id")
            .and_then(|v| v.as_flexible_string())
            .and_then(|cid| cat_map.get(&cid).cloned())
            .unwrap_or_else(|| "Live TV".to_string());

        let tvg_id = obj
            .get("epg_channel_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let logo_url = obj
            .get("stream_icon")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let tv_archive = obj
            .get("tv_archive")
            .and_then(|v| v.as_flexible_i64())
            .unwrap_or(0)
            > 0;
        let archive_days = obj
            .get("tv_archive_duration")
            .and_then(|v| v.as_flexible_i64())
            .filter(|&d| d > 0)
            .map(|d| d as u32);

        let enc_sid = percent_encode_query_component(&stream_id);
        let ts_url = format!("{}/live/{}/{}/{}.ts", base, enc_user, enc_pass, enc_sid);
        let hls_url = format!("{}/live/{}/{}/{}.m3u8", base, enc_user, enc_pass, enc_sid);

        channels.push(ParsedChannel {
            name: name.clone(),
            group_name,
            tvg_id,
            tvg_name: Some(name),
            logo_url,
            catchup_mode: if tv_archive {
                Some("xc".to_string())
            } else {
                None
            },
            catchup_source: None,
            catchup_days: if tv_archive {
                Some(archive_days.unwrap_or(7))
            } else {
                None
            },
            streams: vec![
                StreamRoute {
                    url: ts_url,
                    label: Some("MPEG-TS (Fast Zap)".to_string()),
                    user_agent: None,
                    referer: None,
                },
                StreamRoute {
                    url: hls_url,
                    label: Some("HLS".to_string()),
                    user_agent: None,
                    referer: None,
                },
            ],
        });
    }

    let account = XtreamAccountInfo {
        base_url: base,
        username: clean_user.to_string(),
        status,
        max_connections,
        active_connections,
        exp_date,
        xmltv_url: xmltv_url.clone(),
    };

    let playlist = ParsedPlaylist {
        epg_urls: vec![xmltv_url],
        default_catchup_mode: None,
        default_catchup_source: None,
        default_catchup_days: None,
        channels,
    };

    Ok(XtreamImportBundle { account, playlist })
}

fn percent_encode_query_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}
