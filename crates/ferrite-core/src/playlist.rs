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

/// Classifies a stream URL into a transport/container bucket (`"m3u8"`, `"ts"`, `"udp_rtp"`, `"flv"`, `"rtsp_rtmp"`, `"other"`).
pub fn classify_stream_protocol(url: &str) -> &'static str {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return "other";
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("udp://") || lower.starts_with("rtp://") {
        return "udp_rtp";
    }
    if lower.starts_with("rtsp://")
        || lower.starts_with("rtsps://")
        || lower.starts_with("rtmp://")
        || lower.starts_with("rtmps://")
    {
        return "rtsp_rtmp";
    }
    let path_only = lower
        .split('#')
        .next()
        .unwrap_or(&lower)
        .split('?')
        .next()
        .unwrap_or(&lower);
    if path_only.ends_with(".m3u8")
        || path_only.ends_with(".m3u")
        || lower.contains(".m3u8?")
        || lower.contains("format=m3u8")
        || lower.contains("output=m3u8")
        || lower.contains("output=hls")
        || lower.contains("type=m3u8")
    {
        return "m3u8";
    }
    if path_only.ends_with(".ts")
        || path_only.ends_with(".m2ts")
        || path_only.ends_with(".mts")
        || lower.contains("output=ts")
        || lower.contains("output=mpegts")
    {
        return "ts";
    }
    if path_only.ends_with(".flv") || lower.contains(".flv?") {
        return "flv";
    }
    "other"
}

/// Evaluates whether a channel (given its primary URL, optional route list, catch-up flag, and route count)
/// matches an M3U8 / transport filter chip (`"all"`, `"m3u8"`, `"ts"`, `"udp_rtp"`, `"flv"`, `"catchup"`, `"multi_route"`).
pub fn matches_stream_protocol_filter(
    primary_url: &str,
    extra_urls: &[&str],
    has_catchup: bool,
    stream_count: usize,
    filter_code: &str,
) -> bool {
    let norm = filter_code.trim().to_ascii_lowercase();
    match norm.as_str() {
        "" | "all" => true,
        "m3u8" | "hls" => {
            classify_stream_protocol(primary_url) == "m3u8"
                || extra_urls
                    .iter()
                    .any(|u| classify_stream_protocol(u) == "m3u8")
        }
        "ts" | "mpegts" => {
            classify_stream_protocol(primary_url) == "ts"
                || extra_urls
                    .iter()
                    .any(|u| classify_stream_protocol(u) == "ts")
        }
        "udp" | "rtp" | "udp_rtp" => {
            classify_stream_protocol(primary_url) == "udp_rtp"
                || extra_urls
                    .iter()
                    .any(|u| classify_stream_protocol(u) == "udp_rtp")
        }
        "flv" => {
            classify_stream_protocol(primary_url) == "flv"
                || extra_urls
                    .iter()
                    .any(|u| classify_stream_protocol(u) == "flv")
        }
        "catchup" | "archive" => has_catchup,
        "multi_route" | "multiroute" | "backup" => stream_count > 1,
        _ => true,
    }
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
/// extracting `#EXTVLCOPT`, `#KODIPROP`, and Kodi `|User-Agent=...&Referer=...` pipe options,
/// and automatically merging duplicate `(group_name, name)` entries into multi-route channels.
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

        if let Some(rest) = strip_tag_ci(line, "#KODIPROP:") {
            if let Some((prop_key, prop_val)) = rest.split_once('=') {
                let val = prop_val.trim();
                if !val.is_empty() {
                    match prop_key.trim().to_ascii_lowercase().as_str() {
                        "http-user-agent" | "user-agent" => {
                            pending.user_agent = Some(val.to_string());
                        }
                        "http-referrer" | "http-referer" | "referer" | "referrer" => {
                            pending.referer = Some(val.to_string());
                        }
                        "inputstream.adaptive.stream_headers"
                        | "inputstream.adaptive.manifest_headers" => {
                            apply_pipe_header_kv_pairs(val, &mut pending.user_agent, &mut pending.referer);
                        }
                        _ => {}
                    }
                }
            }
            continue;
        }

        if line.starts_with('#') {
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
            let (clean_url, route_label, pipe_ua, pipe_ref) = split_url_label_and_pipe_headers(line);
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
                    user_agent: pipe_ua.or_else(|| pending.user_agent.clone()),
                    referer: pipe_ref.or_else(|| pending.referer.clone()),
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
            let (clean_url, route_label, pipe_ua, pipe_ref) =
                split_url_label_and_pipe_headers(candidate);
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
                        user_agent: pipe_ua,
                        referer: pipe_ref,
                    }],
                };
                upsert_merged_channel(&mut playlist, &mut merge_index, channel);
                continue;
            }
        }

        let (clean_url, route_label, pipe_ua, pipe_ref) = split_url_label_and_pipe_headers(line);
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
                    user_agent: pipe_ua,
                    referer: pipe_ref,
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

fn percent_decode_header_val(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex_str, 16) {
                    if b != b'\r' && b != b'\n' && b != 0 {
                        out.push(b);
                    }
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        if bytes[i] != b'\r' && bytes[i] != b'\n' && bytes[i] != 0 {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.replace(['\r', '\n', '\0'], ""))
}

fn apply_pipe_header_kv_pairs(
    kv_str: &str,
    user_agent: &mut Option<String>,
    referer: &mut Option<String>,
) {
    for pair in kv_str.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let clean_v = percent_decode_header_val(v.trim().trim_matches('"'));
        if clean_v.is_empty() {
            continue;
        }
        match k.trim().to_ascii_lowercase().as_str() {
            "user-agent" | "http-user-agent" => *user_agent = Some(clean_v),
            "referer" | "referrer" | "http-referer" | "http-referrer" => *referer = Some(clean_v),
            _ => {}
        }
    }
}

fn split_url_label_and_pipe_headers(
    raw: &str,
) -> (&str, Option<String>, Option<String>, Option<String>) {
    let trimmed = raw.trim();
    // First split Kodi pipe options (`http://.../index.m3u8|User-Agent=...&Referer=...`),
    // allowing optional trailing `$RouteLabel` either before or after the pipe.
    if let Some((before_pipe, after_pipe)) = trimmed.split_once('|') {
        let (clean_url, label_before) = split_url_and_route_label(before_pipe);
        let (pipe_headers_str, label_after) = match after_pipe.rfind('$') {
            Some(d_idx) if !after_pipe[d_idx + 1..].trim().contains('=') => (
                after_pipe[..d_idx].trim(),
                Some(after_pipe[d_idx + 1..].trim().to_string()).filter(|s| !s.is_empty()),
            ),
            _ => (after_pipe.trim(), None),
        };
        let mut ua = None;
        let mut rf = None;
        apply_pipe_header_kv_pairs(pipe_headers_str, &mut ua, &mut rf);
        return (clean_url, label_after.or(label_before), ua, rf);
    }
    let (u, lbl) = split_url_and_route_label(trimmed);
    (u, lbl, None, None)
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
