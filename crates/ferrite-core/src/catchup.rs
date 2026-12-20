// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

/// Calendar components in UTC `(year, month 1..=12, day 1..=31, hour, minute, second)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtcDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl UtcDateTime {
    /// Converts Unix epoch seconds to UTC calendar date/time using Howard Hinnant's civil-from-days algorithm.
    pub fn from_unix_timestamp(ts: i64) -> Self {
        let days = ts.div_euclid(86_400);
        let secs_of_day = ts.rem_euclid(86_400) as u32;

        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u32; // [0, 146096]
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
        let mut y = (yoe as i64) + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
        let mp = (5 * doy + 2) / 153; // [0, 11]
        let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
        let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
        if m <= 2 {
            y += 1;
        }

        Self {
            year: y as i32,
            month: m,
            day: d,
            hour: secs_of_day / 3600,
            minute: (secs_of_day % 3600) / 60,
            second: secs_of_day % 60,
        }
    }

    /// Converts UTC calendar date/time to Unix epoch seconds.
    pub fn to_unix_timestamp(&self) -> i64 {
        let y = i64::from(self.year) - if self.month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = (y - era * 400) as u32;
        let m = self.month;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + self.day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + (doe as i64) - 719_468;
        days * 86_400
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }

    pub fn format_compact_14(&self) -> String {
        format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    pub fn format_xtream_start(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}:{:02}-{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }
}

/// Resolves a playable catch-up / timeshift archive URL for a past programme `[start_ts, stop_ts]`.
/// Supports `default`, `append`, `shift`/`timeshift`, `flussonic`/`fs`, and `xc` (Xtream Codes archive).
pub fn build_catchup_url(
    live_url: &str,
    catchup_mode: Option<&str>,
    catchup_source: Option<&str>,
    start_ts: i64,
    stop_ts: i64,
    now_ts: i64,
) -> Option<String> {
    if stop_ts <= start_ts || live_url.is_empty() {
        return None;
    }
    let mode = catchup_mode
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if catchup_source.map_or(false, |s| !s.trim().is_empty()) {
                Some("default")
            } else {
                None
            }
        })?
        .to_ascii_lowercase();

    match mode.as_str() {
        "none" | "disabled" | "off" => None,
        "default" => {
            let tpl = catchup_source?.trim();
            if tpl.is_empty() {
                return None;
            }
            Some(expand_catchup_template(tpl, start_ts, stop_ts, now_ts))
        }
        "append" => {
            let suffix_tpl = catchup_source?.trim();
            if suffix_tpl.is_empty() {
                return None;
            }
            let expanded = expand_catchup_template(suffix_tpl, start_ts, stop_ts, now_ts);
            Some(append_to_url(live_url, &expanded))
        }
        "shift" | "timeshift" => {
            if let Some(src) = catchup_source.map(str::trim).filter(|s| !s.is_empty()) {
                let expanded = expand_catchup_template(src, start_ts, stop_ts, now_ts);
                Some(append_to_url(live_url, &expanded))
            } else {
                let suffix = format!("?utc={}&lutc={}", start_ts, now_ts);
                Some(append_to_url(live_url, &suffix))
            }
        }
        "flussonic" | "flussonic-hls" | "flussonic-ts" | "fs" => {
            if let Some(src) = catchup_source.map(str::trim).filter(|s| !s.is_empty()) {
                return Some(expand_catchup_template(src, start_ts, stop_ts, now_ts));
            }
            build_flussonic_archive_url(live_url, &mode, start_ts, stop_ts)
        }
        "xc" | "xtream" => {
            if let Some(src) = catchup_source.map(str::trim).filter(|s| !s.is_empty()) {
                return Some(expand_catchup_template(src, start_ts, stop_ts, now_ts));
            }
            build_xtream_timeshift_url(live_url, start_ts, stop_ts)
        }
        _ => {
            // Fallback if custom mode was paired with an explicit catchup-source template
            let tpl = catchup_source?.trim();
            if tpl.is_empty() {
                None
            } else {
                Some(expand_catchup_template(tpl, start_ts, stop_ts, now_ts))
            }
        }
    }
}

fn append_to_url(base_url: &str, suffix: &str) -> String {
    if let Some(stripped) = suffix.strip_prefix('?') {
        if base_url.contains('?') {
            format!("{}&{}", base_url, stripped)
        } else {
            format!("{}?{}", base_url, stripped)
        }
    } else if let Some(stripped) = suffix.strip_prefix('&') {
        if base_url.contains('?') {
            format!("{}&{}", base_url, stripped)
        } else {
            format!("{}?{}", base_url, stripped)
        }
    } else {
        format!("{}{}", base_url, suffix)
    }
}

fn build_flussonic_archive_url(
    live_url: &str,
    mode: &str,
    start_ts: i64,
    stop_ts: i64,
) -> Option<String> {
    let duration = (stop_ts - start_ts).max(1);
    let (path_part, query_opt) = match live_url.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (live_url, None),
    };
    let slash_idx = path_part.rfind('/')?;
    let dir = &path_part[..slash_idx];
    let leaf = &path_part[slash_idx + 1..];

    let archive_leaf = if mode == "flussonic-ts" || leaf == "mpegts" || leaf.ends_with(".ts") {
        format!("archive-{}-{}.ts", start_ts, duration)
    } else if leaf == "video.m3u8" {
        format!("video-{}-{}.m3u8", start_ts, duration)
    } else {
        format!("index-{}-{}.m3u8", start_ts, duration)
    };

    let mut out = format!("{}/{}", dir, archive_leaf);
    if let Some(q) = query_opt {
        out.push('?');
        out.push_str(q);
    }
    Some(out)
}

/// Converts Xtream live URL:
/// `http://host:port/live/user/pass/12345.ts` (or `http://host:port/user/pass/12345`)
/// into Xtream archive URL:
/// `http://host:port/timeshift/user/pass/{duration_min}/{YYYY-MM-DD:HH-mm}/12345.ts`
fn build_xtream_timeshift_url(live_url: &str, start_ts: i64, stop_ts: i64) -> Option<String> {
    let (path_part, query_opt) = match live_url.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (live_url, None),
    };
    let scheme_idx = path_part.find("://")?;
    let after_scheme = &path_part[scheme_idx + 3..];
    let host_end = after_scheme.find('/')?;
    let origin = &path_part[..scheme_idx + 3 + host_end];
    let rel_path = after_scheme[host_end + 1..].trim_matches('/');

    let segs: Vec<&str> = rel_path.split('/').collect();
    let (user, pass, stream_file) = match segs.as_slice() {
        ["live", u, p, id] => (*u, *p, *id),
        [u, p, id] => (*u, *p, *id),
        _ => return None,
    };

    let duration_mins = ((stop_ts - start_ts + 59) / 60).max(1);
    let dt = UtcDateTime::from_unix_timestamp(start_ts);
    let start_str = dt.format_xtream_start();

    let leaf = if stream_file.contains('.') {
        stream_file.to_string()
    } else {
        format!("{}.ts", stream_file)
    };

    let mut out = format!(
        "{}/timeshift/{}/{}/{}/{}/{}",
        origin, user, pass, duration_mins, start_str, leaf
    );
    if let Some(q) = query_opt {
        out.push('?');
        out.push_str(q);
    }
    Some(out)
}

pub fn expand_catchup_template(tpl: &str, start_ts: i64, stop_ts: i64, now_ts: i64) -> String {
    let duration = (stop_ts - start_ts).max(0);
    let duration_mins = ((duration + 59) / 60).max(1);
    let offset = (now_ts - start_ts).max(0);
    let start_dt = UtcDateTime::from_unix_timestamp(start_ts);
    let stop_dt = UtcDateTime::from_unix_timestamp(stop_ts);
    let now_dt = UtcDateTime::from_unix_timestamp(now_ts);

    let mut out = tpl.to_string();

    // Operator PLTV / TVOD compact 14-digit broadcast timestamps
    for pat in [
        "${(b)yyyyMMddHHmmss}",
        "${start:yyyyMMddHHmmss}",
        "{utc:YmdHMS}",
    ] {
        if out.contains(pat) {
            out = out.replace(pat, &start_dt.format_compact_14());
        }
    }
    for pat in [
        "${(e)yyyyMMddHHmmss}",
        "${end:yyyyMMddHHmmss}",
        "{utcend:YmdHMS}",
    ] {
        if out.contains(pat) {
            out = out.replace(pat, &stop_dt.format_compact_14());
        }
    }
    if out.contains("${timestamp:yyyyMMddHHmmss}") {
        out = out.replace("${timestamp:yyyyMMddHHmmss}", &now_dt.format_compact_14());
    }

    // Standard IPTV / TiviMate / Kodi / PerfectPlayer tokens
    let replacements: [(&str, String); 21] = [
        ("${start}", start_ts.to_string()),
        ("{start}", start_ts.to_string()),
        ("${utc}", start_ts.to_string()),
        ("{utc}", start_ts.to_string()),
        ("${end}", stop_ts.to_string()),
        ("{end}", stop_ts.to_string()),
        ("${utcend}", stop_ts.to_string()),
        ("{utcend}", stop_ts.to_string()),
        ("${timestamp}", now_ts.to_string()),
        ("${now}", now_ts.to_string()),
        ("{lutc}", now_ts.to_string()),
        ("${lutc}", now_ts.to_string()),
        ("${duration}", duration.to_string()),
        ("{duration}", duration.to_string()),
        ("{duration:60}", duration_mins.to_string()),
        ("${offset}", offset.to_string()),
        ("{offset}", offset.to_string()),
        ("{Y}", format!("{:04}", start_dt.year)),
        ("{m}", format!("{:02}", start_dt.month)),
        ("{d}", format!("{:02}", start_dt.day)),
        ("{H}", format!("{:02}", start_dt.hour)),
    ];

    for (token, val) in replacements {
        if out.contains(token) {
            out = out.replace(token, &val);
        }
    }
    if out.contains("{M}") {
        out = out.replace("{M}", &format!("{:02}", start_dt.minute));
    }
    if out.contains("{S}") {
        out = out.replace("{S}", &format!("{:02}", start_dt.second));
    }

    out
}
