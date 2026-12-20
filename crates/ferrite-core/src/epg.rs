// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::catchup::UtcDateTime;
use crate::gzip::stream_maybe_gzip;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EpgChannelDef {
    pub id: String,
    pub display_names: Vec<String>,
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpgProgramme {
    pub channel_id: String,
    pub start_ts: i64,
    pub stop_ts: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
}

/// Streams an XMLTV document (either raw `.xml` or `.xml.gz` gzip-compressed) in 64 KB chunks
/// without building an in-memory DOM, invoking `on_channel` and `on_programme` as elements close.
pub fn parse_xmltv_streaming<FC, FP>(
    raw_or_gzipped: &[u8],
    mut on_channel: FC,
    mut on_programme: FP,
) -> Result<(), String>
where
    FC: FnMut(EpgChannelDef) -> Result<(), String>,
    FP: FnMut(EpgProgramme) -> Result<(), String>,
{
    const MAX_DECOMPRESSED_EPG_BYTES: usize = 512 * 1024 * 1024; // 512 MB cap
    let mut state = XmltvIncrementalState::default();

    stream_maybe_gzip(raw_or_gzipped, MAX_DECOMPRESSED_EPG_BYTES, |chunk| {
        state.feed(chunk, &mut on_channel, &mut on_programme)
    })
}

/// Produces a normalized exact key and an optional stripped broadcast short-name key
/// (removing `[...]`, `(...)`, and quality tags like `HD`, `UHD`, `4K`, `50FPS`, `HEVC`)
/// for fuzzy EPG channel matching when `tvg-id` is missing.
pub fn canonicalize_channel_keys(raw_name: &str) -> (String, Option<String>) {
    let exact = raw_name.trim().to_lowercase();
    if exact.is_empty() {
        return (exact, None);
    }

    // Strip parenthesized / bracketed annotations: e.g. "BBC One HD (UK) [Backup]" -> "BBC One HD"
    let mut stripped = String::with_capacity(exact.len());
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    for ch in exact.chars() {
        match ch {
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ if paren_depth == 0 && bracket_depth == 0 => stripped.push(ch),
            _ => {}
        }
    }

    let mut compact = String::with_capacity(stripped.len());
    for token in stripped
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
    {
        if matches!(
            token,
            "hd" | "fhd"
                | "uhd"
                | "sd"
                | "4k"
                | "8k"
                | "hevc"
                | "h265"
                | "h264"
                | "50fps"
                | "60fps"
                | "hdr"
                | "raw"
                | "vip"
                | "backup"
        ) {
            continue;
        }
        compact.push_str(token);
    }

    let short = if !compact.is_empty() && compact != exact {
        Some(compact)
    } else {
        None
    };
    (exact, short)
}

/// Parses an XMLTV timestamp such as `"20261220163000 +0800"`, `"20261220083000 +0000"`,
/// or `"202612201630"` into UTC Unix epoch seconds.
pub fn parse_xmltv_timestamp(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.len() < 12 {
        return None;
    }

    let (digits_part, tz_part) = match trimmed.find(|c: char| c.is_ascii_whitespace() || c == '+' || c == '-' || c == 'Z') {
        Some(idx) => (&trimmed[..idx], trimmed[idx..].trim()),
        None => (trimmed, ""),
    };

    if digits_part.len() < 12 || !digits_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let year = digits_part[0..4].parse::<i32>().ok()?;
    let month = digits_part[4..6].parse::<u32>().ok()?;
    let day = digits_part[6..8].parse::<u32>().ok()?;
    let hour = digits_part[8..10].parse::<u32>().ok()?;
    let minute = digits_part[10..12].parse::<u32>().ok()?;
    let second = if digits_part.len() >= 14 {
        digits_part[12..14].parse::<u32>().unwrap_or(0)
    } else {
        0
    };

    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let dt = UtcDateTime {
        year,
        month,
        day,
        hour,
        minute,
        second: second.min(59),
    };
    let local_epoch = dt.to_unix_timestamp();

    let offset_secs = parse_tz_offset_seconds(tz_part);
    Some(local_epoch - offset_secs)
}

fn parse_tz_offset_seconds(tz: &str) -> i64 {
    if tz.is_empty() || tz.eq_ignore_ascii_case("Z") || tz.eq_ignore_ascii_case("UTC") || tz.eq_ignore_ascii_case("GMT") {
        return 0;
    }
    let bytes = tz.as_bytes();
    let sign: i64 = match bytes[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return 0,
    };
    let rest: String = tz[1..].chars().filter(|c| c.is_ascii_digit()).collect();
    if rest.len() < 2 {
        return 0;
    }
    let hh = rest[0..2].parse::<i64>().unwrap_or(0);
    let mm = if rest.len() >= 4 {
        rest[2..4].parse::<i64>().unwrap_or(0)
    } else {
        0
    };
    sign * (hh * 3600 + mm * 60)
}

#[derive(Default)]
struct PendingProg {
    channel_id: String,
    start_ts: i64,
    stop_ts: i64,
    title: String,
    subtitle: Option<String>,
    description: Option<String>,
    category: Option<String>,
}

#[derive(Default)]
struct XmltvIncrementalState {
    buf: Vec<u8>,
    in_channel: Option<EpgChannelDef>,
    in_prog: Option<PendingProg>,
    capturing_tag: Option<&'static str>,
    text_acc: String,
}

impl XmltvIncrementalState {
    fn feed<FC, FP>(
        &mut self,
        chunk: &[u8],
        on_channel: &mut FC,
        on_programme: &mut FP,
    ) -> Result<(), String>
    where
        FC: FnMut(EpgChannelDef) -> Result<(), String>,
        FP: FnMut(EpgProgramme) -> Result<(), String>,
    {
        self.buf.extend_from_slice(chunk);
        let mut cursor = 0usize;

        while cursor < self.buf.len() {
            if let Some(rel_lt) = self.buf[cursor..].iter().position(|&b| b == b'<') {
                // Capture text preceding '<' if inside a text leaf tag
                if rel_lt > 0 && self.capturing_tag.is_some() {
                    let text_slice = &self.buf[cursor..cursor + rel_lt];
                    // Guard against splitting a multi-byte UTF-8 sequence right before '<' (always valid since '<' is ASCII 0x3C)
                    self.text_acc
                        .push_str(&String::from_utf8_lossy(text_slice));
                }
                cursor += rel_lt;

                // Check comments `<!-- ... -->` and `<![CDATA[ ... ]]>`
                let rem = &self.buf[cursor..];
                if rem.starts_with(b"<!--") {
                    if let Some(end_c) = find_subslice(&rem[4..], b"-->") {
                        cursor += 4 + end_c + 3;
                        continue;
                    } else {
                        break; // Wait for more bytes
                    }
                }
                if rem.starts_with(b"<![CDATA[") {
                    if let Some(end_cd) = find_subslice(&rem[9..], b"]]>") {
                        if self.capturing_tag.is_some() {
                            self.text_acc
                                .push_str(&String::from_utf8_lossy(&rem[9..9 + end_cd]));
                        }
                        cursor += 9 + end_cd + 3;
                        continue;
                    } else {
                        break; // Wait for more bytes
                    }
                }

                // Normal XML tag `<...>`
                let Some(tag_end) = find_tag_close_outside_quotes(rem) else {
                    break; // Incomplete tag across chunk boundary; retain in `self.buf`
                };
                let tag_raw = String::from_utf8_lossy(&rem[1..tag_end]).into_owned();
                cursor += tag_end + 1;
                self.handle_tag(&tag_raw, on_channel, on_programme)?;
            } else {
                // No '<' in remaining bytes. If capturing text, keep up to last UTF-8 char boundary.
                if self.capturing_tag.is_some() {
                    let valid_len = utf8_complete_prefix_len(&self.buf[cursor..]);
                    if valid_len > 0 {
                        let s = std::str::from_utf8(&self.buf[cursor..cursor + valid_len])
                            .unwrap_or("");
                        self.text_acc.push_str(s);
                        cursor += valid_len;
                    }
                    break;
                } else {
                    cursor = self.buf.len();
                }
            }
        }

        if cursor > 0 {
            self.buf.drain(..cursor);
        }
        // Cap runaway malformed tags at 1 MB
        if self.buf.len() > 1024 * 1024 {
            self.buf.clear();
        }
        Ok(())
    }

    fn handle_tag<FC, FP>(
        &mut self,
        tag_content: &str,
        on_channel: &mut FC,
        on_programme: &mut FP,
    ) -> Result<(), String>
    where
        FC: FnMut(EpgChannelDef) -> Result<(), String>,
        FP: FnMut(EpgProgramme) -> Result<(), String>,
    {
        let trimmed = tag_content.trim();
        if trimmed.is_empty() || trimmed.starts_with('?') || trimmed.starts_with('!') {
            return Ok(());
        }

        if let Some(close_name) = trimmed.strip_prefix('/') {
            let name = close_name.trim();
            if name.eq_ignore_ascii_case("channel") {
                if let Some(ch) = self.in_channel.take() {
                    if !ch.id.is_empty() {
                        on_channel(ch)?;
                    }
                }
                self.capturing_tag = None;
                self.text_acc.clear();
            } else if name.eq_ignore_ascii_case("programme") {
                if let Some(p) = self.in_prog.take() {
                    if !p.channel_id.is_empty() && !p.title.is_empty() && p.stop_ts > p.start_ts {
                        on_programme(EpgProgramme {
                            channel_id: p.channel_id,
                            start_ts: p.start_ts,
                            stop_ts: p.stop_ts,
                            title: p.title,
                            subtitle: p.subtitle,
                            description: p.description,
                            category: p.category,
                        })?;
                    }
                }
                self.capturing_tag = None;
                self.text_acc.clear();
            } else if let Some(active) = self.capturing_tag {
                if name.eq_ignore_ascii_case(active) {
                    let decoded = decode_xml_entities(self.text_acc.trim());
                    self.text_acc.clear();
                    self.capturing_tag = None;

                    if !decoded.is_empty() {
                        match active {
                            "display-name" => {
                                if let Some(ref mut ch) = self.in_channel {
                                    if !ch.display_names.contains(&decoded) {
                                        ch.display_names.push(decoded);
                                    }
                                }
                            }
                            "title" => {
                                if let Some(ref mut p) = self.in_prog {
                                    if p.title.is_empty() {
                                        p.title = decoded;
                                    }
                                }
                            }
                            "sub-title" => {
                                if let Some(ref mut p) = self.in_prog {
                                    if p.subtitle.is_none() {
                                        p.subtitle = Some(decoded);
                                    }
                                }
                            }
                            "desc" => {
                                if let Some(ref mut p) = self.in_prog {
                                    if p.description.is_none() {
                                        p.description = Some(decoded);
                                    }
                                }
                            }
                            "category" => {
                                if let Some(ref mut p) = self.in_prog {
                                    if p.category.is_none() {
                                        p.category = Some(decoded);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            return Ok(());
        }

        let self_closing = trimmed.ends_with('/');
        let body = if self_closing {
            trimmed[..trimmed.len() - 1].trim()
        } else {
            trimmed
        };

        let (elem_name, attr_str) = match body.find(|c: char| c.is_ascii_whitespace()) {
            Some(idx) => (&body[..idx], &body[idx + 1..]),
            None => (body, ""),
        };

        if elem_name.eq_ignore_ascii_case("channel") {
            let id = extract_xml_attr(attr_str, "id")
                .map(|s| decode_xml_entities(&s))
                .unwrap_or_default();
            if !self_closing {
                self.in_channel = Some(EpgChannelDef {
                    id,
                    display_names: Vec::new(),
                    icon_url: None,
                });
            }
        } else if elem_name.eq_ignore_ascii_case("icon") {
            if let Some(ref mut ch) = self.in_channel {
                if ch.icon_url.is_none() {
                    ch.icon_url = extract_xml_attr(attr_str, "src").map(|s| decode_xml_entities(&s));
                }
            }
        } else if elem_name.eq_ignore_ascii_case("programme") {
            if !self_closing {
                let channel_id = extract_xml_attr(attr_str, "channel")
                    .map(|s| decode_xml_entities(&s))
                    .unwrap_or_default();
                let start_ts = extract_xml_attr(attr_str, "start")
                    .and_then(|s| parse_xmltv_timestamp(&s))
                    .unwrap_or(0);
                let stop_ts = extract_xml_attr(attr_str, "stop")
                    .and_then(|s| parse_xmltv_timestamp(&s))
                    .unwrap_or_else(|| if start_ts > 0 { start_ts + 3600 } else { 0 });

                self.in_prog = Some(PendingProg {
                    channel_id,
                    start_ts,
                    stop_ts,
                    ..PendingProg::default()
                });
            }
        } else if !self_closing {
            let capture = if self.in_channel.is_some() && elem_name.eq_ignore_ascii_case("display-name") {
                Some("display-name")
            } else if self.in_prog.is_some() {
                if elem_name.eq_ignore_ascii_case("title") {
                    Some("title")
                } else if elem_name.eq_ignore_ascii_case("sub-title") {
                    Some("sub-title")
                } else if elem_name.eq_ignore_ascii_case("desc") {
                    Some("desc")
                } else if elem_name.eq_ignore_ascii_case("category") {
                    Some("category")
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(tag) = capture {
                self.capturing_tag = Some(tag);
                self.text_acc.clear();
            }
        }

        Ok(())
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_tag_close_outside_quotes(rem: &[u8]) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, &b) in rem.iter().enumerate().skip(1) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
    }
    None
}

fn utf8_complete_prefix_len(bytes: &[u8]) -> usize {
    match std::str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(e) => e.valid_up_to(),
    }
}

fn extract_xml_attr(attrs: &str, target_key: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let k_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let key = &attrs[k_start..i];
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            let v_start = i;
            while i < len && bytes[i] != q {
                i += 1;
            }
            let v = &attrs[v_start..i];
            if i < len && bytes[i] == q {
                i += 1;
            }
            v
        } else {
            let v_start = i;
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            &attrs[v_start..i]
        };

        if key.eq_ignore_ascii_case(target_key) {
            return Some(val.to_string());
        }
    }
    None
}

pub fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        if let Some(semi) = after_amp.find(';') {
            let entity = &after_amp[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32),
                _ => None,
            };

            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}
