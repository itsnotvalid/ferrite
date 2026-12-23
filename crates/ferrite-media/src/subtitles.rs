// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Zero-dependency broadcast & streaming subtitle parsers and decoders:
//! - **WebVTT (`WEBVTT`)**: RFC/W3C & HLS segmented WebVTT including `X-TIMESTAMP-MAP=MPEGTS:...,LOCAL:...`
//! - **SubRip (`.srt`)**: Multi-line SRT cues with HTML / ASS override tag stripping
//! - **CEA-608 (`ATSC A/53 GA94`)**: Embedded H.264/HEVC/AV1 ITU-T T.35 closed captions (Pop-On & Roll-Up CC1)
//! - **EBU Teletext (`ETS 300 706`)**: DVB PES `0x06` Teletext subtitle pages (e.g. Page 888, Hamming 8/4)
//! - **DVB Subtitles (`ETSI EN 300 743`)**: PMT track discovery (`0x59`) & packet inspection

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleFormat {
    Cea608,
    Teletext,
    DvbSubtitles,
    WebVtt,
    SubRip,
    SsaAss,
    MicroDvd,
    Mpl2,
    Sami,
    Tmp,
    Ttml,
    VobSub,
    PgsSup,
    DvdSub,
    Xsub,
}

impl SubtitleFormat {
    pub fn ffi_id(self) -> u32 {
        match self {
            Self::Cea608 => 1,
            Self::Teletext => 2,
            Self::DvbSubtitles => 3,
            Self::WebVtt => 4,
            Self::SubRip => 5,
            Self::SsaAss => 6,
            Self::MicroDvd => 7,
            Self::Mpl2 => 8,
            Self::Sami => 9,
            Self::Tmp => 10,
            Self::Ttml => 11,
            Self::VobSub => 12,
            Self::PgsSup => 13,
            Self::DvdSub => 14,
            Self::Xsub => 15,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Cea608 => "CEA-608 CC",
            Self::Teletext => "Teletext",
            Self::DvbSubtitles => "DVB Subtitles",
            Self::WebVtt => "WebVTT",
            Self::SubRip => "SubRip (SRT)",
            Self::SsaAss => "SSA / ASS",
            Self::MicroDvd => "MicroDVD",
            Self::Mpl2 => "MPL2",
            Self::Sami => "SAMI (SMI)",
            Self::Tmp => "TMP",
            Self::Ttml => "TTML / Timed Text",
            Self::VobSub => "VobSub",
            Self::PgsSup => "PGS (SUP)",
            Self::DvdSub => "DVDSub",
            Self::Xsub => "XSUB",
        }
    }

    pub fn is_bitmap(self) -> bool {
        matches!(self, Self::DvbSubtitles | Self::VobSub | Self::PgsSup | Self::DvdSub | Self::Xsub)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleTrackInfo {
    pub index: usize,
    /// Elementary stream PID (`0` for video-embedded CEA-608 or external HLS WebVTT/SRT).
    pub pid: u16,
    pub format: SubtitleFormat,
    /// Optional ISO 639-2 / BCP-47 language code (e.g. `"eng"`, `"chi"`, `"spa"`).
    pub language: Option<String>,
    pub label: String,
    pub hearing_impaired: bool,
    /// 3-digit BCD page number for Teletext subtitles (e.g. `888` for Page 888).
    pub teletext_page: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleCue {
    /// Cue start timestamp on the `90 kHz` stream timeline.
    pub start_pts_90k: i64,
    /// Cue end timestamp on the `90 kHz` stream timeline (`end <= start` or empty `text` clears active cue).
    pub end_pts_90k: i64,
    /// Clean plain-text UTF-8 caption payload (may contain `\n` line breaks).
    pub text: String,
    pub format: SubtitleFormat,
}

/// Auto-detects WebVTT, SRT, SSA/ASS, SAMI/SMI, TTML/DFXP, MicroDVD, MPL2, or TMP
/// text subtitles and returns normalized `90 kHz` [`SubtitleCue`]s.
pub fn parse_subtitles_auto(raw: &str, base_pts_90k: i64) -> Vec<SubtitleCue> {
    let trimmed = raw.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("WEBVTT") {
        return parse_webvtt(trimmed, base_pts_90k);
    }
    let head_upper = trimmed
        .chars()
        .take(512)
        .collect::<String>()
        .to_ascii_uppercase();
    if head_upper.contains("[SCRIPT INFO]")
        || head_upper.contains("[EVENTS]")
        || head_upper.contains("\nDIALOGUE:")
        || head_upper.starts_with("DIALOGUE:")
    {
        return parse_ssa_ass(trimmed, base_pts_90k);
    }
    if head_upper.contains("<SAMI") || head_upper.contains("<SYNC ") {
        return parse_sami(trimmed, base_pts_90k);
    }
    if head_upper.contains("<TT ") || head_upper.contains("<TT>") || head_upper.contains("TTML") {
        return parse_ttml(trimmed, base_pts_90k);
    }
    if let Some(first_line) = trimmed.lines().find(|l| !l.trim().is_empty()) {
        let fl = first_line.trim();
        if fl.starts_with('{') && fl.contains("}{") {
            return parse_microdvd(trimmed, base_pts_90k, 23.976);
        }
        if fl.starts_with('[') && fl.contains("][") {
            return parse_mpl2(trimmed, base_pts_90k);
        }
        if fl.len() >= 9
            && fl.as_bytes()[2] == b':'
            && fl.as_bytes()[5] == b':'
            && fl.as_bytes()[8] == b':'
            && fl.as_bytes()[..2].iter().all(|b| b.is_ascii_digit())
        {
            return parse_tmp(trimmed, base_pts_90k);
        }
    }
    parse_srt(trimmed, base_pts_90k)
}

/// Parses SubStation Alpha / Advanced SubStation Alpha (`.ssa` / `.ass`) into `90 kHz` cues.
pub fn parse_ssa_ass(raw: &str, base_pts_90k: i64) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let mut in_events = false;
    let mut start_col = 1usize;
    let mut end_col = 2usize;
    let mut text_col = 9usize;
    let mut max_cols = 10usize;

    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with(';') {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            in_events = t.eq_ignore_ascii_case("[events]");
            continue;
        }
        if let Some(rest) = t.strip_prefix("Format:") {
            if in_events {
                let cols: Vec<String> = rest
                    .split(',')
                    .map(|c| c.trim().to_ascii_lowercase())
                    .collect();
                for (i, c) in cols.iter().enumerate() {
                    match c.as_str() {
                        "start" => start_col = i,
                        "end" => end_col = i,
                        "text" => text_col = i,
                        _ => {}
                    }
                }
                max_cols = cols.len().max(1);
            }
            continue;
        }
        let dialogue_rest = t
            .strip_prefix("Dialogue:")
            .or_else(|| t.strip_prefix("dialogue:"));
        let Some(rest) = dialogue_rest else {
            continue;
        };
        let fields: Vec<&str> = rest.splitn(max_cols, ',').collect();
        if fields.len() <= text_col || fields.len() <= end_col || fields.len() <= start_col {
            continue;
        }
        let Some(start_ms) = parse_timestamp_ms(fields[start_col].trim()) else {
            continue;
        };
        let Some(end_ms) = parse_timestamp_ms(fields[end_col].trim()) else {
            continue;
        };
        let text_raw = fields[text_col]
            .replace("\\N", "\n")
            .replace("\\n", "\n")
            .replace("\\h", " ");
        let cleaned = strip_ass_overrides_and_trim(&text_raw);
        if !cleaned.is_empty() && end_ms > start_ms {
            cues.push(SubtitleCue {
                start_pts_90k: base_pts_90k.saturating_add(start_ms.saturating_mul(90)),
                end_pts_90k: base_pts_90k.saturating_add(end_ms.saturating_mul(90)),
                text: cleaned,
                format: SubtitleFormat::SsaAss,
            });
        }
    }
    cues
}

fn strip_ass_overrides_and_trim(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_brace = false;
    for ch in input.chars() {
        match ch {
            '{' => in_brace = true,
            '}' => in_brace = false,
            _ if !in_brace => out.push(ch),
            _ => {}
        }
    }
    out.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parses MicroDVD (`.sub` / `.txt`: `{start_frame}{end_frame}Line1|Line2`) into `90 kHz` cues.
pub fn parse_microdvd(raw: &str, base_pts_90k: i64, default_fps: f64) -> Vec<SubtitleCue> {
    let mut fps = if default_fps > 1.0 { default_fps } else { 23.976 };
    let mut cues = Vec::new();
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        let Some(after_first) = t.strip_prefix('{') else {
            continue;
        };
        let Some((s_str, rest)) = after_first.split_once("}{") else {
            continue;
        };
        let Some((e_str, text_part)) = rest.split_once('}') else {
            continue;
        };
        let (Ok(start_f), Ok(end_f)) = (s_str.trim().parse::<u64>(), e_str.trim().parse::<u64>()) else {
            continue;
        };
        if start_f == 1 && end_f == 1 {
            if let Ok(parsed_fps) = text_part.trim().parse::<f64>() {
                if parsed_fps > 5.0 && parsed_fps < 240.0 {
                    fps = parsed_fps;
                    continue;
                }
            }
        }
        let cleaned = strip_ass_overrides_and_trim(&text_part.replace('|', "\n"));
        let start_ms = ((start_f as f64 / fps) * 1000.0) as i64;
        let end_ms = ((end_f as f64 / fps) * 1000.0) as i64;
        if !cleaned.is_empty() && end_ms > start_ms {
            cues.push(SubtitleCue {
                start_pts_90k: base_pts_90k.saturating_add(start_ms.saturating_mul(90)),
                end_pts_90k: base_pts_90k.saturating_add(end_ms.saturating_mul(90)),
                text: cleaned,
                format: SubtitleFormat::MicroDvd,
            });
        }
    }
    cues
}

/// Parses MPL2 (`.mpl` / `.txt`: `[start_ds][end_ds]Line1|Line2`) where timestamps are deciseconds (`0.1s`).
pub fn parse_mpl2(raw: &str, base_pts_90k: i64) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        let Some(after_first) = t.strip_prefix('[') else {
            continue;
        };
        let Some((s_str, rest)) = after_first.split_once("][") else {
            continue;
        };
        let Some((e_str, text_part)) = rest.split_once(']') else {
            continue;
        };
        let (Ok(s_ds), Ok(e_ds)) = (s_str.trim().parse::<i64>(), e_str.trim().parse::<i64>()) else {
            continue;
        };
        let text = text_part
            .split('|')
            .map(|l| l.trim().trim_start_matches('/'))
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() && e_ds > s_ds {
            cues.push(SubtitleCue {
                start_pts_90k: base_pts_90k.saturating_add(s_ds.saturating_mul(9_000)),
                end_pts_90k: base_pts_90k.saturating_add(e_ds.saturating_mul(9_000)),
                text,
                format: SubtitleFormat::Mpl2,
            });
        }
    }
    cues
}

/// Parses SAMI (`.smi`: `<SYNC Start=ms><P ...>text`) into `90 kHz` cues.
pub fn parse_sami(raw: &str, base_pts_90k: i64) -> Vec<SubtitleCue> {
    let mut entries: Vec<(i64, String)> = Vec::new();
    let lower = raw.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find("<sync") {
        let tag_start = search_from + rel;
        let Some(tag_end_rel) = raw[tag_start..].find('>') else {
            break;
        };
        let tag = &raw[tag_start..tag_start + tag_end_rel + 1];
        let body_start = tag_start + tag_end_rel + 1;
        let next_sync = lower[body_start..]
            .find("<sync")
            .map(|r| body_start + r)
            .unwrap_or(raw.len());
        search_from = next_sync;

        let tag_lower = tag.to_ascii_lowercase();
        let Some(st_pos) = tag_lower.find("start=") else {
            continue;
        };
        let num_str: String = tag[st_pos + 6..]
            .trim_start_matches(['"', '\'', ' '])
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        let Ok(ms) = num_str.parse::<i64>() else {
            continue;
        };
        let snippet = raw[body_start..next_sync]
            .replace("<br>", "\n")
            .replace("<BR>", "\n")
            .replace("<br/>", "\n")
            .replace("<BR/>", "\n")
            .replace("<br />", "\n");
        let text = strip_subtitle_markup(&snippet)
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        entries.push((ms, text));
    }

    let mut cues = Vec::new();
    for i in 0..entries.len() {
        let (start_ms, ref txt) = entries[i];
        if txt.is_empty() {
            continue;
        }
        let end_ms = entries
            .get(i + 1)
            .map(|(n, _)| *n)
            .unwrap_or(start_ms + 4_000);
        if end_ms > start_ms {
            cues.push(SubtitleCue {
                start_pts_90k: base_pts_90k.saturating_add(start_ms.saturating_mul(90)),
                end_pts_90k: base_pts_90k.saturating_add(end_ms.saturating_mul(90)),
                text: txt.clone(),
                format: SubtitleFormat::Sami,
            });
        }
    }
    cues
}

/// Parses TMP (`.tmp` / `.txt`: `HH:MM:SS:Line1|Line2`) into `90 kHz` cues.
pub fn parse_tmp(raw: &str, base_pts_90k: i64) -> Vec<SubtitleCue> {
    let mut rows: Vec<(i64, String)> = Vec::new();
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let t = line.trim();
        if t.len() >= 10 && t.as_bytes()[2] == b':' && t.as_bytes()[5] == b':' && t.as_bytes()[8] == b':' {
            if let Some(ms) = parse_timestamp_ms(&t[..8]) {
                let text = t[9..]
                    .split('|')
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.is_empty() {
                    rows.push((ms, text));
                }
            }
        }
    }
    let mut cues = Vec::new();
    for i in 0..rows.len() {
        let (start_ms, ref txt) = rows[i];
        let max_dur = ((txt.len() as i64) * 75).clamp(2_500, 6_000);
        let next_start = rows.get(i + 1).map(|(n, _)| *n).unwrap_or(start_ms + max_dur);
        let end_ms = (start_ms + max_dur).min(next_start).max(start_ms + 500);
        cues.push(SubtitleCue {
            start_pts_90k: base_pts_90k.saturating_add(start_ms.saturating_mul(90)),
            end_pts_90k: base_pts_90k.saturating_add(end_ms.saturating_mul(90)),
            text: txt.clone(),
            format: SubtitleFormat::Tmp,
        });
    }
    cues
}

/// Parses TTML / DFXP Timed Text (`<p begin="..." end="...">...</p>`) into `90 kHz` cues.
pub fn parse_ttml(raw: &str, base_pts_90k: i64) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let lower = raw.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("<p ") {
        let p_start = from + rel;
        let Some(gt_rel) = raw[p_start..].find('>') else {
            break;
        };
        let attrs = &raw[p_start..p_start + gt_rel];
        let content_start = p_start + gt_rel + 1;
        let Some(end_rel) = lower[content_start..].find("</p>") else {
            break;
        };
        let content = &raw[content_start..content_start + end_rel];
        from = content_start + end_rel + 4;

        let Some(begin_str) = extract_xml_attr_ci(attrs, "begin") else {
            continue;
        };
        let Some(start_ms) = parse_ttml_time_ms(&begin_str) else {
            continue;
        };
        let end_ms = extract_xml_attr_ci(attrs, "end")
            .and_then(|s| parse_ttml_time_ms(&s))
            .or_else(|| extract_xml_attr_ci(attrs, "dur").and_then(|s| parse_ttml_time_ms(&s)).map(|d| start_ms + d))
            .unwrap_or(start_ms + 3_000);
        let text = strip_subtitle_markup(
            &content
                .replace("<br/>", "\n")
                .replace("<br />", "\n")
                .replace("<br>", "\n"),
        )
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
        if !text.is_empty() && end_ms > start_ms {
            cues.push(SubtitleCue {
                start_pts_90k: base_pts_90k.saturating_add(start_ms.saturating_mul(90)),
                end_pts_90k: base_pts_90k.saturating_add(end_ms.saturating_mul(90)),
                text,
                format: SubtitleFormat::Ttml,
            });
        }
    }
    cues
}

fn parse_ttml_time_ms(tok: &str) -> Option<i64> {
    let t = tok.trim();
    if let Some(ms) = t.strip_suffix("ms") {
        return ms.trim().parse::<f64>().ok().map(|v| v as i64);
    }
    if let Some(secs) = t.strip_suffix('s') {
        return secs.trim().parse::<f64>().ok().map(|v| (v * 1000.0) as i64);
    }
    parse_timestamp_ms(t)
}

fn extract_xml_attr_ci(attrs: &str, key: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let needle = format!("{}=", key.to_ascii_lowercase());
    let pos = lower.find(&needle)?;
    let rest = &attrs[pos + needle.len()..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let val_start = &rest[1..];
    let end = val_start.find(quote)?;
    Some(val_start[..end].to_string())
}

/// Computes the standard **OpenSubtitles 64-bit movie hash** (16-char lowercase hex)
/// from any seekable reader and total file size (`file_len >= 65536`).
pub fn compute_opensubtitles_hash_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
    file_len: u64,
) -> std::io::Result<String> {
    use std::io::SeekFrom;
    const CHUNK: usize = 65_536;
    let mut hash = file_len;
    let mut buf = vec![0u8; CHUNK];

    reader.seek(SeekFrom::Start(0))?;
    let head_read = read_up_to(reader, &mut buf)?;
    for chunk in buf[..head_read].chunks_exact(8) {
        hash = hash.wrapping_add(u64::from_le_bytes(chunk.try_into().unwrap()));
    }

    let tail_pos = file_len.saturating_sub(CHUNK as u64);
    reader.seek(SeekFrom::Start(tail_pos))?;
    let tail_read = read_up_to(reader, &mut buf)?;
    for chunk in buf[..tail_read].chunks_exact(8) {
        hash = hash.wrapping_add(u64::from_le_bytes(chunk.try_into().unwrap()));
    }

    Ok(format!("{:016x}", hash))
}

fn read_up_to<R: std::io::Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0usize;
    while total < buf.len() {
        let n = reader.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

/// Detects Blu-ray PGS (`.sup`) header magic (`"PG"`).
pub fn is_pgs_sup_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 10 && bytes[0] == 0x50 && bytes[1] == 0x47
}

/// Detects VobSub `.idx` metadata header.
pub fn is_vobsub_idx_text(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .to_ascii_lowercase()
        .contains("vobsub index file")
}

/// Parses a `WEBVTT` document (including HLS `X-TIMESTAMP-MAP=MPEGTS:<ticks>,LOCAL:<ts>`)
/// into `90 kHz` [`SubtitleCue`] entries.
pub fn parse_webvtt(raw: &str, base_pts_90k: i64) -> Vec<SubtitleCue> {
    let body = raw.trim_start_matches('\u{feff}');
    let mut ts_offset_90k = base_pts_90k;
    let lines: Vec<&str> = body.lines().collect();
    let mut idx = 0usize;

    // Parse WEBVTT header lines until first blank line or cue timing line
    while idx < lines.len() {
        let line = lines[idx].trim();
        if line.is_empty() {
            idx += 1;
            break;
        }
        if line.contains("-->") {
            break;
        }
        if let Some(rest) = line.strip_prefix("X-TIMESTAMP-MAP=") {
            let mut mpegts_ticks: Option<i64> = None;
            let mut local_ms: Option<i64> = None;
            for part in rest.split(',') {
                let p = part.trim();
                if let Some(v) = p.strip_prefix("MPEGTS:") {
                    mpegts_ticks = v.trim().parse::<i64>().ok();
                } else if let Some(v) = p.strip_prefix("LOCAL:") {
                    local_ms = parse_timestamp_ms(v.trim());
                }
            }
            if let (Some(mts), Some(lms)) = (mpegts_ticks, local_ms) {
                ts_offset_90k = mts.saturating_sub(lms.saturating_mul(90));
            }
        }
        idx += 1;
    }

    parse_timed_cue_blocks(&lines[idx..], ts_offset_90k, SubtitleFormat::WebVtt)
}

/// Parses a SubRip (`.srt`) document into `90 kHz` [`SubtitleCue`] entries.
pub fn parse_srt(raw: &str, base_pts_90k: i64) -> Vec<SubtitleCue> {
    let body = raw.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = body.lines().collect();
    parse_timed_cue_blocks(&lines, base_pts_90k, SubtitleFormat::SubRip)
}

fn parse_timed_cue_blocks(
    lines: &[&str],
    offset_90k: i64,
    format: SubtitleFormat,
) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i].trim();
        if line.is_empty() {
            i += 1;
            continue;
        }
        if line.starts_with("NOTE") || line.starts_with("STYLE") || line.starts_with("REGION") {
            i += 1;
            while i < lines.len() && !lines[i].trim().is_empty() {
                i += 1;
            }
            continue;
        }

        // Optional cue identifier line before `start --> end`
        let timing_line = if line.contains("-->") {
            line
        } else if i + 1 < lines.len() && lines[i + 1].contains("-->") {
            i += 1;
            lines[i].trim()
        } else {
            i += 1;
            continue;
        };

        i += 1;
        let Some((start_ms, end_ms)) = parse_cue_range_ms(timing_line) else {
            continue;
        };

        let mut payload_lines = Vec::new();
        while i < lines.len() {
            let text_line = lines[i].trim_end_matches('\r');
            if text_line.trim().is_empty() {
                i += 1;
                break;
            }
            let cleaned = strip_subtitle_markup(text_line.trim());
            if !cleaned.is_empty() {
                payload_lines.push(cleaned);
            }
            i += 1;
        }

        if !payload_lines.is_empty() && end_ms > start_ms {
            cues.push(SubtitleCue {
                start_pts_90k: offset_90k.saturating_add(start_ms.saturating_mul(90)),
                end_pts_90k: offset_90k.saturating_add(end_ms.saturating_mul(90)),
                text: payload_lines.join("\n"),
                format,
            });
        }
    }

    cues
}

fn parse_cue_range_ms(line: &str) -> Option<(i64, i64)> {
    let (lhs, rhs) = line.split_once("-->")?;
    let start_tok = lhs.split_whitespace().next()?;
    let end_tok = rhs.split_whitespace().next()?;
    let start_ms = parse_timestamp_ms(start_tok)?;
    let end_ms = parse_timestamp_ms(end_tok)?;
    Some((start_ms, end_ms))
}

/// Parses `HH:MM:SS.mmm`, `HH:MM:SS,mmm`, or `MM:SS.mmm` into milliseconds.
pub fn parse_timestamp_ms(tok: &str) -> Option<i64> {
    let normalized = tok.trim().replace(',', ".");
    let (hms_part, frac_part) = match normalized.split_once('.') {
        Some((a, b)) => (a, b),
        None => (normalized.as_str(), "0"),
    };

    let mut millis = 0i64;
    let mut scale = 100i64;
    for ch in frac_part.chars().take(3) {
        if !ch.is_ascii_digit() {
            break;
        }
        millis += ((ch as u8 - b'0') as i64) * scale;
        scale /= 10;
    }

    let parts: Vec<&str> = hms_part.split(':').collect();
    let total_secs: i64 = match parts.as_slice() {
        [mm, ss] => mm
            .parse::<i64>()
            .ok()?
            .checked_mul(60)?
            .checked_add(ss.parse::<i64>().ok()?)?,
        [hh, mm, ss] => hh
            .parse::<i64>()
            .ok()?
            .checked_mul(3600)?
            .checked_add(mm.parse::<i64>().ok()?.checked_mul(60)?)?
            .checked_add(ss.parse::<i64>().ok()?)?,
        _ => return None,
    };

    total_secs.checked_mul(1000)?.checked_add(millis)
}

/// Strips `<c.color>`, `<i>`, `<b>`, `<font>`, `<v Speaker>`, and `{\an8}` markup tags
/// and unescapes standard HTML entities.
pub fn strip_subtitle_markup(input: &str) -> String {
    let mut raw = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            // Check `<v Speaker Name>` voice span -> preserve speaker prefix if desired or strip tag
            let mut end = i + 1;
            while end < bytes.len() && bytes[end] != b'>' {
                end += 1;
            }
            if end < bytes.len() {
                i = end + 1;
                continue;
            }
        } else if bytes[i] == b'{' && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
            let mut end = i + 2;
            while end < bytes.len() && bytes[end] != b'}' {
                end += 1;
            }
            if end < bytes.len() {
                i = end + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        raw.push(ch);
        i += ch.len_utf8();
    }

    raw.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .trim()
        .to_string()
}

// ============================================================================
// CEA-608 (ATSC A/53 "GA94" ITU-T T.35) Closed Caption Decoder
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cea608Mode {
    PopOn,
    RollUp(usize),
    PaintOn,
}

/// Stateful EIA/CEA-608 Field 1 (CC1) Closed Caption decoder extracting live UTF-8 [`SubtitleCue`]s
/// from H.264, HEVC, and AV1 `ITU-T T.35` (`0xB5 / 0x0031 / "GA94"`) user-data messages.
pub struct Cea608Decoder {
    mode: Cea608Mode,
    non_displayed: Vec<String>,
    displayed: Vec<String>,
    last_ctrl: Option<(u8, u8)>,
    ever_seen_cc: bool,
}

impl Default for Cea608Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Cea608Decoder {
    /// Default display hold duration (`4.5 s` at `90 kHz`) until superseded or cleared by `EDM`.
    const DEFAULT_CUE_HOLD_90K: i64 = 405_000;

    pub fn new() -> Self {
        Self {
            mode: Cea608Mode::RollUp(2),
            non_displayed: vec![String::new()],
            displayed: vec![String::new()],
            last_ctrl: None,
            ever_seen_cc: false,
        }
    }

    pub fn reset(&mut self) {
        self.non_displayed.clear();
        self.non_displayed.push(String::new());
        self.displayed.clear();
        self.displayed.push(String::new());
        self.last_ctrl = None;
    }

    pub fn has_detected_captions(&self) -> bool {
        self.ever_seen_cc
    }

    /// Inspects an `ITU-T T.35` payload (`[0xB5, 0x00, 0x31, b'G', b'A', b'9', b'4', 0x03, ...]`)
    /// and returns any newly completed or updated [`SubtitleCue`]s.
    pub fn push_itu_t_t35(&mut self, msg: &[u8], pts_90k: i64) -> Vec<SubtitleCue> {
        let mut out = Vec::new();
        // ATSC A/53 Part 4: country=0xB5, provider=0x0031, id="GA94", user_data_type=0x03
        let cc_section = if msg.len() >= 10
            && msg[0] == 0xB5
            && msg[1] == 0x00
            && msg[2] == 0x31
            && &msg[3..7] == b"GA94"
            && msg[7] == 0x03
        {
            &msg[8..]
        } else if msg.len() >= 6
            && msg[0] == 0xB5
            && msg[1] == 0x00
            && msg[2] == 0x2F
            && msg[3] == 0x03
        {
            // SCTE 128 / DirecTV variant
            &msg[4..]
        } else {
            return out;
        };

        if cc_section.len() < 2 {
            return out;
        }
        let process_cc_data = (cc_section[0] & 0x40) != 0;
        if !process_cc_data {
            return out;
        }
        let cc_count = (cc_section[0] & 0x1F) as usize;
        // Skip byte 0 (`cc_count`) and byte 1 (`em_data`)
        let triples = &cc_section[2..];
        for idx in 0..cc_count {
            let base = idx * 3;
            if base + 3 > triples.len() {
                break;
            }
            let cc_flags = triples[base];
            let cc_valid = (cc_flags & 0x04) != 0;
            let cc_type = cc_flags & 0x03;
            if !cc_valid || cc_type != 0 {
                // Only decode NTSC Line 21 Field 1 (`cc_type == 0`, CC1/CC2)
                continue;
            }
            let b1 = triples[base + 1] & 0x7F;
            let b2 = triples[base + 2] & 0x7F;
            if b1 == 0 && b2 == 0 {
                continue;
            }
            self.ever_seen_cc = true;
            if let Some(cue) = self.feed_pair(b1, b2, pts_90k) {
                out.push(cue);
            }
        }
        out
    }

    fn feed_pair(&mut self, b1: u8, b2: u8, pts_90k: i64) -> Option<SubtitleCue> {
        // Control code range: `0x10..=0x1F` in `b1`
        if (0x10..=0x1F).contains(&b1) {
            // EIA-608 transmits control pairs twice for transmission robustness; deduplicate repeats
            if self.last_ctrl == Some((b1, b2)) {
                self.last_ctrl = None;
                return None;
            }
            self.last_ctrl = Some((b1, b2));

            // North American Special Characters: `0x11` (CC1) / `0x19` and `0x30..=0x3F`
            if (b1 == 0x11 || b1 == 0x19) && (0x30..=0x3F).contains(&b2) {
                let ch = match b2 {
                    0x30 => '®',
                    0x31 => '°',
                    0x32 => '½',
                    0x33 => '¿',
                    0x34 => '™',
                    0x35 => '¢',
                    0x36 => '£',
                    0x37 => '♪',
                    0x38 => 'à',
                    0x39 => ' ',
                    0x3A => 'è',
                    0x3B => 'â',
                    0x3C => 'ê',
                    0x3D => 'î',
                    0x3E => 'ô',
                    _ => 'û',
                };
                self.push_char(ch);
                return self.emit_if_live(pts_90k);
            }

            // Miscellaneous Control Codes (`0x14` / `0x1C`, `0x20..=0x2F`)
            if (b1 == 0x14 || b1 == 0x1C) && (0x20..=0x2F).contains(&b2) {
                match b2 {
                    0x20 => {
                        // RCL: Resume Caption Loading (Pop-On)
                        self.mode = Cea608Mode::PopOn;
                    }
                    0x21 => {
                        // BS: Backspace
                        self.pop_char();
                    }
                    0x25..=0x27 => {
                        // RU2 / RU3 / RU4: Roll-Up 2/3/4 rows
                        let rows = (b2 - 0x25 + 2) as usize;
                        self.mode = Cea608Mode::RollUp(rows);
                        if self.displayed.is_empty() {
                            self.displayed.push(String::new());
                        }
                    }
                    0x29 => {
                        // RDC: Resume Direct Captioning (Paint-On)
                        self.mode = Cea608Mode::PaintOn;
                    }
                    0x2C => {
                        // EDM: Erase Displayed Memory -> clear on-screen subtitle
                        self.displayed.clear();
                        self.displayed.push(String::new());
                        return Some(SubtitleCue {
                            start_pts_90k: pts_90k,
                            end_pts_90k: pts_90k,
                            text: String::new(),
                            format: SubtitleFormat::Cea608,
                        });
                    }
                    0x2D => {
                        // CR: Carriage Return in Roll-Up mode
                        if let Cea608Mode::RollUp(max_rows) = self.mode {
                            if !self.displayed.last().map_or(true, |l| l.trim().is_empty()) {
                                self.displayed.push(String::new());
                                while self.displayed.len() > max_rows {
                                    self.displayed.remove(0);
                                }
                            }
                            return self.emit_displayed(pts_90k);
                        }
                    }
                    0x2E => {
                        // ENM: Erase Non-Displayed Memory
                        self.non_displayed.clear();
                        self.non_displayed.push(String::new());
                    }
                    0x2F => {
                        // EOC: End of Caption (Flip Pop-On buffer onto screen!)
                        std::mem::swap(&mut self.displayed, &mut self.non_displayed);
                        self.non_displayed.clear();
                        self.non_displayed.push(String::new());
                        return self.emit_displayed(pts_90k);
                    }
                    _ => {}
                }
                return None;
            }

            // Preamble Address Code (PAC: row positioning `0x40..=0x7F` in `b2`)
            if (0x40..=0x7F).contains(&b2) && matches!(self.mode, Cea608Mode::PopOn) {
                if !self
                    .non_displayed
                    .last()
                    .map_or(true, |s| s.trim().is_empty())
                {
                    self.non_displayed.push(String::new());
                }
            }
            return None;
        }

        self.last_ctrl = None;
        let mut appended = false;
        if let Some(c1) = map_cea608_basic_char(b1) {
            self.push_char(c1);
            appended = true;
        }
        if let Some(c2) = map_cea608_basic_char(b2) {
            self.push_char(c2);
            appended = true;
        }

        if appended {
            self.emit_if_live(pts_90k)
        } else {
            None
        }
    }

    fn target_lines_mut(&mut self) -> &mut Vec<String> {
        match self.mode {
            Cea608Mode::PopOn => &mut self.non_displayed,
            Cea608Mode::RollUp(_) | Cea608Mode::PaintOn => &mut self.displayed,
        }
    }

    fn push_char(&mut self, ch: char) {
        const MAX_CEA608_LINE_CHARS: usize = 128;
        let lines = self.target_lines_mut();
        if lines.is_empty() {
            lines.push(String::new());
        }
        if let Some(last) = lines.last_mut() {
            if last.chars().count() < MAX_CEA608_LINE_CHARS {
                last.push(ch);
            }
        }
    }

    fn pop_char(&mut self) {
        let lines = self.target_lines_mut();
        if let Some(last) = lines.last_mut() {
            last.pop();
        }
    }

    fn emit_if_live(&self, pts_90k: i64) -> Option<SubtitleCue> {
        match self.mode {
            Cea608Mode::PopOn => None,
            Cea608Mode::RollUp(_) | Cea608Mode::PaintOn => self.emit_displayed(pts_90k),
        }
    }

    fn emit_displayed(&self, pts_90k: i64) -> Option<SubtitleCue> {
        let joined: Vec<&str> = self
            .displayed
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if joined.is_empty() {
            return None;
        }
        Some(SubtitleCue {
            start_pts_90k: pts_90k,
            end_pts_90k: pts_90k + Self::DEFAULT_CUE_HOLD_90K,
            text: joined.join("\n"),
            format: SubtitleFormat::Cea608,
        })
    }
}

fn map_cea608_basic_char(b: u8) -> Option<char> {
    if !(0x20..=0x7F).contains(&b) {
        return None;
    }
    Some(match b {
        0x2A => 'á',
        0x5C => 'é',
        0x5E => 'í',
        0x5F => 'ó',
        0x60 => 'ú',
        0x7B => 'ç',
        0x7C => '÷',
        0x7D => 'Ñ',
        0x7E => 'ñ',
        0x7F => '█',
        other => other as char,
    })
}

// ============================================================================
// DVB / EBU Teletext Subtitle Decoder (ETS 300 706 / EN 300 472)
// ============================================================================

/// Stateful EBU Teletext subtitle page extractor (e.g. Page `888`).
pub struct TeletextSubtitleDecoder {
    target_page_decimal: u16,
    in_target_page: bool,
    active_rows: Vec<(u8, String)>,
}

impl TeletextSubtitleDecoder {
    const DEFAULT_CUE_HOLD_90K: i64 = 360_000;

    pub fn new(target_page_decimal: u16) -> Self {
        Self {
            target_page_decimal: if target_page_decimal == 0 {
                888
            } else {
                target_page_decimal
            },
            in_target_page: false,
            active_rows: Vec::new(),
        }
    }

    pub fn set_target_page(&mut self, page_decimal: u16) {
        let next = if page_decimal == 0 { 888 } else { page_decimal };
        if self.target_page_decimal != next {
            self.target_page_decimal = next;
            self.in_target_page = false;
            self.active_rows.clear();
        }
    }

    /// Decodes a DVB Teletext PES payload (`data_identifier` `0x10..=0x1F`, 46-byte `data_unit` blocks).
    pub fn push_pes_payload(&mut self, payload: &[u8], pts_90k: i64) -> Vec<SubtitleCue> {
        let mut out = Vec::new();
        if payload.is_empty() || !(0x10..=0x1F).contains(&payload[0]) {
            return out;
        }
        let mut pos = 1usize;
        let mut page_updated = false;
        let mut page_erased = false;

        while pos + 2 <= payload.len() {
            let data_unit_id = payload[pos];
            let data_unit_len = payload[pos + 1] as usize;
            pos += 2;
            if pos + data_unit_len > payload.len() {
                break;
            }
            let unit = &payload[pos..pos + data_unit_len];
            pos += data_unit_len;

            // `0x03` = EBU Teletext subtitle data; `0x02` = EBU Teletext non-subtitle (sometimes used for p.888)
            if (data_unit_id == 0x03 || data_unit_id == 0x02) && unit.len() >= 44 {
                // Byte 0: field/line_offset; Bytes 1..44: framing_code (0xE4) + 42 teletext bytes
                // Note: EN 300 472 transmits Teletext bits MSB-reversed relative to ETS 300 706 wire order (`0xE4` framing code)
                let framing = unit[1];
                let rev = framing == 0xE4;
                let b = |idx: usize| -> u8 {
                    let raw = unit[idx];
                    if rev {
                        raw.reverse_bits()
                    } else {
                        raw
                    }
                };

                let Some(m1) = unham_8_4(b(2)) else { continue };
                let Some(m2) = unham_8_4(b(3)) else { continue };
                let mag_raw = m1 & 0x07;
                let magazine = if mag_raw == 0 { 8u16 } else { u16::from(mag_raw) };
                let packet_nr = ((m1 >> 3) & 0x01) | ((m2 & 0x0F) << 1);

                if packet_nr == 0 && unit.len() >= 12 {
                    let units_digit = unham_8_4(b(4)).unwrap_or(0x0F);
                    let tens_digit = unham_8_4(b(5)).unwrap_or(0x0F);
                    if units_digit <= 9 && tens_digit <= 9 {
                        let page_num = magazine * 100 + u16::from(tens_digit) * 10 + u16::from(units_digit);
                        if page_num == self.target_page_decimal {
                            self.in_target_page = true;
                            let c4_erase = unham_8_4(b(7)).map_or(false, |v| (v & 0x08) != 0);
                            if c4_erase {
                                self.active_rows.clear();
                                page_erased = true;
                            }
                        } else if page_num / 100 == self.target_page_decimal / 100 {
                            // Another page in the same magazine terminated our current page transmission
                            self.in_target_page = false;
                        }
                    }
                } else if self.in_target_page && (1..=23).contains(&packet_nr) {
                    let mut line = String::with_capacity(40);
                    for col in 4..44.min(unit.len()) {
                        let ch7 = b(col) & 0x7F;
                        if ch7 >= 0x20 && ch7 != 0x7F {
                            line.push(ch7 as char);
                        } else if !line.ends_with(' ') && !line.is_empty() {
                            line.push(' ');
                        }
                    }
                    let trimmed = line.trim().to_string();
                    self.active_rows.retain(|(r, _)| *r != packet_nr);
                    if !trimmed.is_empty() {
                        self.active_rows.push((packet_nr, trimmed));
                        self.active_rows.sort_by_key(|(r, _)| *r);
                        page_updated = true;
                    }
                }
            }
        }

        if page_updated {
            let text = self
                .active_rows
                .iter()
                .map(|(_, s)| s.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            out.push(SubtitleCue {
                start_pts_90k: pts_90k,
                end_pts_90k: pts_90k + Self::DEFAULT_CUE_HOLD_90K,
                text,
                format: SubtitleFormat::Teletext,
            });
        } else if page_erased && self.active_rows.is_empty() {
            out.push(SubtitleCue {
                start_pts_90k: pts_90k,
                end_pts_90k: pts_90k,
                text: String::new(),
                format: SubtitleFormat::Teletext,
            });
        }

        out
    }
}

/// Decodes an EBU ETS 300 706 Hamming 8/4 protected byte (where data bits D1..D4 are at bits 1, 3, 5, 7).
fn unham_8_4(byte: u8) -> Option<u8> {
    // Standard ETS 300 706 Hamming 8/4 syndrome table (corrects single-bit errors, rejects double-bit errors)
    const HAM84_ENCODE: [u8; 16] = [
        0x15, 0x02, 0x49, 0x5E, 0x64, 0x73, 0x38, 0x2F,
        0xD0, 0xC7, 0x8C, 0x9B, 0xA1, 0xB6, 0xFD, 0xEA,
    ];
    for (nibble, &code) in HAM84_ENCODE.iter().enumerate() {
        if (byte ^ code).count_ones() <= 1 {
            return Some(nibble as u8);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_webvtt_with_hls_mpegts_timestamp_map_and_srt() {
        let vtt = "WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\n\n1\n00:00:01.000 --> 00:00:03.500 align:center\n<c.yellow>Breaking</c> <b>News &amp; Weather</b>\n\n";
        let cues = parse_subtitles_auto(vtt, 0);
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].format, SubtitleFormat::WebVtt);
        assert_eq!(cues[0].start_pts_90k, 990_000);
        assert_eq!(cues[0].end_pts_90k, 1_215_000);
        assert_eq!(cues[0].text, "Breaking News & Weather");

        let srt = "1\n00:00:02,000 --> 00:00:04,000\n{\\an8}<i>Live from Hong Kong</i>\nSecond Line\n";
        let scues = parse_subtitles_auto(srt, 0);
        assert_eq!(scues.len(), 1);
        assert_eq!(scues[0].format, SubtitleFormat::SubRip);
        assert_eq!(scues[0].start_pts_90k, 180_000);
        assert_eq!(scues[0].end_pts_90k, 360_000);
        assert_eq!(scues[0].text, "Live from Hong Kong\nSecond Line");
    }

    #[test]
    fn decodes_cea608_ga94_pop_on_closed_captions() {
        let mut dec = Cea608Decoder::new();
        // Build ATSC A/53 GA94 user_data_type 0x03 with RCL (0x14 0x20), "HI", EOC (0x14 0x2F)
        let msg = [
            0xB5, 0x00, 0x31, b'G', b'A', b'9', b'4', 0x03,
            0x40 | 0x03, // process_cc_data=1, cc_count=3
            0xFF,        // em_data
            0xFC, 0x14, 0x20, // RCL (Pop-on)
            0xFC, b'H', b'I', // "HI"
            0xFC, 0x14, 0x2F, // EOC (Flip to screen)
        ];
        let cues = dec.push_itu_t_t35(&msg, 450_000);
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "HI");
        assert_eq!(cues[0].start_pts_90k, 450_000);
    }

    #[test]
    fn decodes_dvb_teletext_page_888_subtitles() {
        const HAM84_ENCODE: [u8; 16] = [
            0x15, 0x02, 0x49, 0x5E, 0x64, 0x73, 0x38, 0x2F,
            0xD0, 0xC7, 0x8C, 0x9B, 0xA1, 0xB6, 0xFD, 0xEA,
        ];
        let rev = |b: u8| b.reverse_bits();

        // Packet 8/0 (Magazine 8 => mag_raw=0, packet=0 => m1=0, m2=0), page 88 (units=8, tens=8), C4 erase=0
        let mut hdr_unit = [rev(0x20); 44];
        hdr_unit[0] = 0x08;
        hdr_unit[1] = 0xE4;
        hdr_unit[2] = rev(HAM84_ENCODE[0]);
        hdr_unit[3] = rev(HAM84_ENCODE[0]);
        hdr_unit[4] = rev(HAM84_ENCODE[8]); // units = 8
        hdr_unit[5] = rev(HAM84_ENCODE[8]); // tens = 8
        hdr_unit[7] = rev(HAM84_ENCODE[0]); // C4 = 0

        // Packet 8/20 (Magazine 8 => mag_raw=0, packet=20 = 0b10100 => bit0=0 -> m1=0, bits1..4=0b1010=10 -> m2=10)
        let mut row_unit = [rev(0x20); 44];
        row_unit[0] = 0x09;
        row_unit[1] = 0xE4;
        row_unit[2] = rev(HAM84_ENCODE[0]);
        row_unit[3] = rev(HAM84_ENCODE[10]);
        for (i, &ch) in b"LIVE SUBTITLE".iter().enumerate() {
            row_unit[4 + i] = rev(ch);
        }

        let mut pes = Vec::new();
        pes.push(0x10); // DVB Teletext data_identifier
        pes.push(0x03); // EBU Teletext subtitle unit
        pes.push(44);
        pes.extend_from_slice(&hdr_unit);
        pes.push(0x03);
        pes.push(44);
        pes.extend_from_slice(&row_unit);

        let mut ttx = TeletextSubtitleDecoder::new(888);
        let cues = ttx.push_pes_payload(&pes, 900_000);
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "LIVE SUBTITLE");
    }

    #[test]
    fn ttml_millisecond_suffix_parses_before_seconds() {
        let ttml = r#"<tt><body><div><p begin="500ms" end="2500ms">Half second cue</p></div></body></tt>"#;
        let cues = parse_ttml(ttml, 0);
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].start_pts_90k, 45_000); // 500 ms * 90
        assert_eq!(cues[0].end_pts_90k, 225_000); // 2500 ms * 90
        assert_eq!(cues[0].text, "Half second cue");
    }
}
