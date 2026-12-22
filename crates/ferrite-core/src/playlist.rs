// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedPlaylist {
    pub epg_urls: Vec<String>,
    pub default_catchup_mode: Option<String>,
    pub default_catchup_source: Option<String>,
    pub default_catchup_days: Option<u32>,
    pub channels: Vec<ParsedChannel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedChannel {
    pub name: String,
    pub group_name: String,
    pub tvg_id: Option<String>,
    pub tvg_name: Option<String>,
    pub logo_url: Option<String>,
    pub catchup_mode: Option<String>,
    pub catchup_source: Option<String>,
    pub catchup_days: Option<u32>,
    pub streams: Vec<StreamRoute>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamRoute {
    pub url: String,
    pub label: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
}

#[derive(Default)]
struct PendingMeta {
    has_extinf: bool,
    title: String,
    group_name: Option<String>,
    tvg_id: Option<String>,
    tvg_name: Option<String>,
    logo_url: Option<String>,
    catchup_mode: Option<String>,
    catchup_source: Option<String>,
    catchup_days: Option<u32>,
    user_agent: Option<String>,
    referer: Option<String>,
}

/// Parses both Extended M3U/M3U8 playlists and `#genre#` / `Name,URL` TXT playlists,
/// automatically merging duplicate `(group_name, name)` entries into multi-route channels.
pub fn parse_playlist(input: &str) -> ParsedPlaylist {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut playlist = ParsedPlaylist::default();
    let mut merge_index: HashMap<(String, String), usize> = HashMap::new();

    let mut current_txt_group = String::from("General");
    let mut pending = PendingMeta::default();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(rest) = strip_tag_ci(line, "#EXTM3U") {
            for (k, v) in parse_kv_attributes(rest) {
                match k.as_str() {
                    "url-tvg" | "x-tvg-url" | "tvg-url" => {
                        for part in v.split(',') {
                            let u = part.trim();
                            if !u.is_empty() && !playlist.epg_urls.iter().any(|x| x == u) {
                                playlist.epg_urls.push(u.to_string());
                            }
                        }
                    }
                    "catchup" | "catchup-type" => {
                        if !v.is_empty() {
                            playlist.default_catchup_mode = Some(v);
                        }
                    }
                    "catchup-source" => {
                        if !v.is_empty() {
                            playlist.default_catchup_source = Some(v);
                        }
                    }
                    "catchup-days" | "tvg-rec" => {
                        playlist.default_catchup_days = v.parse::<u32>().ok();
                    }
                    _ => {}
                }
            }
            continue;
        }

        if let Some(rest) = strip_tag_ci(line, "#EXTINF:") {
            let (attr_section, title) = split_extinf_header_and_title(rest);
            pending.has_extinf = true;
            pending.title = title.trim().to_string();

            for (k, v) in parse_kv_attributes(attr_section) {
                if v.is_empty() {
                    continue;
                }
                match k.as_str() {
                    "tvg-id" | "channel-id" => pending.tvg_id = Some(v),
                    "tvg-name" => pending.tvg_name = Some(v),
                    "tvg-logo" | "logo" => pending.logo_url = Some(v),
                    "group-title" | "tvg-group" => pending.group_name = Some(v),
                    "catchup" | "catchup-type" => pending.catchup_mode = Some(v),
                    "catchup-source" => pending.catchup_source = Some(v),
                    "catchup-days" | "tvg-rec" => pending.catchup_days = v.parse::<u32>().ok(),
                    "user-agent" | "http-user-agent" => pending.user_agent = Some(v),
                    "referrer" | "referer" | "http-referrer" | "http-referer" => {
                        pending.referer = Some(v)
                    }
                    _ => {}
                }
            }
            continue;
        }

        if let Some(rest) = strip_tag_ci(line, "#EXTGRP:") {
            let grp = rest.trim();
            if !grp.is_empty() {
                pending.group_name = Some(grp.to_string());
            }
            continue;
        }

        if let Some(rest) = strip_tag_ci(line, "#EXTVLCOPT:") {
            if let Some((opt_key, opt_val)) = rest.split_once('=') {
                let val = opt_val.trim();
                if !val.is_empty() {
                    match opt_key.trim().to_ascii_lowercase().as_str() {
                        "http-user-agent" => pending.user_agent = Some(val.to_string()),
                        "http-referrer" | "http-referer" => pending.referer = Some(val.to_string()),
                        _ => {}
                    }
                }
            }
            continue;
        }

        if line.starts_with('#') {
            // Commented-out stream URL or unhandled directive: keep pending only if it was another metadata tag,
            // otherwise ignore commented lines cleanly.
            continue;
        }

        // Check TXT `#genre#` group header: `Sports,#genre#`
        if let Some((left, right)) = line.split_once(',') {
            if right.trim().eq_ignore_ascii_case("#genre#") {
                let g = left.trim();
                if !g.is_empty() {
                    current_txt_group = g.to_string();
                }
                pending = PendingMeta::default();
                continue;
            }
        }

        if pending.has_extinf {
            let (clean_url, route_label) = split_url_and_route_label(line);
            if is_supported_stream_url(clean_url) {
                let name = if !pending.title.is_empty() {
                    pending.title.clone()
                } else if let Some(ref tn) = pending.tvg_name {
                    tn.clone()
                } else {
                    fallback_name_from_url(clean_url)
                };
                let group = pending
                    .group_name
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "General".to_string());

                let route = StreamRoute {
                    url: clean_url.to_string(),
                    label: route_label,
                    user_agent: pending.user_agent.clone(),
                    referer: pending.referer.clone(),
                };

                let channel = ParsedChannel {
                    name,
                    group_name: group,
                    tvg_id: pending.tvg_id.take(),
                    tvg_name: pending.tvg_name.take(),
                    logo_url: pending.logo_url.take(),
                    catchup_mode: pending
                        .catchup_mode
                        .take()
                        .or_else(|| playlist.default_catchup_mode.clone()),
                    catchup_source: pending
                        .catchup_source
                        .take()
                        .or_else(|| playlist.default_catchup_source.clone()),
                    catchup_days: pending.catchup_days.or(playlist.default_catchup_days),
                    streams: vec![route],
                };
                upsert_merged_channel(&mut playlist, &mut merge_index, channel);
            }
            pending = PendingMeta::default();
            continue;
        }

        // Plain TXT `Channel Name,http://...` or bare URL line
        if let Some((title_part, url_part)) = line.split_once(',') {
            let candidate = url_part.trim();
            let (clean_url, route_label) = split_url_and_route_label(candidate);
            if is_supported_stream_url(clean_url) {
                let name = {
                    let t = title_part.trim();
                    if t.is_empty() {
                        fallback_name_from_url(clean_url)
                    } else {
                        t.to_string()
                    }
                };
                let channel = ParsedChannel {
                    name,
                    group_name: current_txt_group.clone(),
                    tvg_id: None,
                    tvg_name: None,
                    logo_url: None,
                    catchup_mode: playlist.default_catchup_mode.clone(),
                    catchup_source: playlist.default_catchup_source.clone(),
                    catchup_days: playlist.default_catchup_days,
                    streams: vec![StreamRoute {
                        url: clean_url.to_string(),
                        label: route_label,
                        user_agent: None,
                        referer: None,
                    }],
                };
                upsert_merged_channel(&mut playlist, &mut merge_index, channel);
                continue;
            }
        }

        let (clean_url, route_label) = split_url_and_route_label(line);
        if is_supported_stream_url(clean_url) {
            let channel = ParsedChannel {
                name: fallback_name_from_url(clean_url),
                group_name: current_txt_group.clone(),
                tvg_id: None,
                tvg_name: None,
                logo_url: None,
                catchup_mode: playlist.default_catchup_mode.clone(),
                catchup_source: playlist.default_catchup_source.clone(),
                catchup_days: playlist.default_catchup_days,
                streams: vec![StreamRoute {
                    url: clean_url.to_string(),
                    label: route_label,
                    user_agent: None,
                    referer: None,
                }],
            };
            upsert_merged_channel(&mut playlist, &mut merge_index, channel);
        }
    }

    playlist
}

fn upsert_merged_channel(
    playlist: &mut ParsedPlaylist,
    merge_index: &mut HashMap<(String, String), usize>,
    mut incoming: ParsedChannel,
) {
    let key = (
        incoming.group_name.trim().to_lowercase(),
        incoming.name.trim().to_lowercase(),
    );
    if let Some(&existing_idx) = merge_index.get(&key) {
        let existing = &mut playlist.channels[existing_idx];
        if existing.tvg_id.is_none() {
            existing.tvg_id = incoming.tvg_id.take();
        }
        if existing.tvg_name.is_none() {
            existing.tvg_name = incoming.tvg_name.take();
        }
        if existing.logo_url.is_none() {
            existing.logo_url = incoming.logo_url.take();
        }
        if existing.catchup_mode.is_none() {
            existing.catchup_mode = incoming.catchup_mode.take();
        }
        if existing.catchup_source.is_none() {
            existing.catchup_source = incoming.catchup_source.take();
        }
        if existing.catchup_days.is_none() {
            existing.catchup_days = incoming.catchup_days;
        }
        for route in incoming.streams {
            if !existing.streams.iter().any(|r| r.url == route.url) {
                existing.streams.push(route);
            }
        }
    } else {
        let idx = playlist.channels.len();
        playlist.channels.push(incoming);
        merge_index.insert(key, idx);
    }
}

fn strip_tag_ci<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    let tb = tag.as_bytes();
    if line
        .as_bytes()
        .get(..tb.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(tb))
    {
        Some(&line[tb.len()..])
    } else {
        None
    }
}

/// Splits `#EXTINF:-1 tvg-id="a" group-title="News, World",BBC World News`
/// at the first comma OUTSIDE quotes.
fn split_extinf_header_and_title(rest: &str) -> (&str, &str) {
    let mut in_quote: Option<char> = None;
    for (idx, ch) in rest.char_indices() {
        match in_quote {
            Some(q) if ch == q => in_quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => in_quote = Some(ch),
            None if ch == ',' => {
                return (&rest[..idx], &rest[idx + 1..]);
            }
            None => {}
        }
    }
    (rest, "")
}

fn parse_kv_attributes(section: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = section.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= len {
            break;
        }
        let key_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let key = &section[key_start..i];
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            continue;
        }
        i += 1; // skip '='
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }

        let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let val_start = i;
            while i < len && bytes[i] != quote {
                i += 1;
            }
            let v = &section[val_start..i];
            if i < len && bytes[i] == quote {
                i += 1;
            }
            v.to_string()
        } else {
            let val_start = i;
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            section[val_start..i].to_string()
        };

        if !key.is_empty() {
            out.push((key.to_ascii_lowercase(), val));
        }
    }
    out
}

fn split_url_and_route_label(raw: &str) -> (&str, Option<String>) {
    if let Some(dollar_idx) = raw.rfind('$') {
        let url_candidate = raw[..dollar_idx].trim();
        let label_candidate = raw[dollar_idx + 1..].trim();
        if is_supported_stream_url(url_candidate) && !label_candidate.is_empty() {
            return (url_candidate, Some(label_candidate.to_string()));
        }
    }
    (raw.trim(), None)
}

fn is_supported_stream_url(s: &str) -> bool {
    let lower_prefix: String = s.chars().take(12).collect::<String>().to_ascii_lowercase();
    lower_prefix.starts_with("http://")
        || lower_prefix.starts_with("https://")
        || lower_prefix.starts_with("rtsp://")
        || lower_prefix.starts_with("rtsps://")
        || lower_prefix.starts_with("rtmp://")
        || lower_prefix.starts_with("rtmps://")
        || lower_prefix.starts_with("udp://")
        || lower_prefix.starts_with("rtp://")
        || lower_prefix.starts_with("file://")
}

fn fallback_name_from_url(url: &str) -> String {
    let without_query = url.split('?').next().unwrap_or(url);
    without_query
        .rsplit('/')
        .find(|seg| !seg.is_empty())
        .filter(|seg| !seg.contains(':'))
        .unwrap_or("Live Stream")
        .to_string()
}
