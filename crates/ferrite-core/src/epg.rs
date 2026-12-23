// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::borrow::Cow;
use std::io::{BufRead, Cursor, Read};

use flate2::read::MultiGzDecoder;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::catchup::UtcDateTime;
use crate::gzip::is_gzip_bytes;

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

// quick-xml requires UTF-8 before it emits events. U+FFFF is forbidden in XML,
// so it can mark malformed bytes without confusing a literal U+FFFD with a repair.
// Reject markers in tag names and replace them only in guide values.
const INVALID_UTF8: char = '\u{ffff}';

fn xmltv_value(text: &str) -> Cow<'_, str> {
    if text.contains(INVALID_UTF8) {
        Cow::Owned(text.replace(INVALID_UTF8, "\u{fffd}"))
    } else {
        Cow::Borrowed(text)
    }
}

struct XmltvReader<R> {
    inner: R,
    remaining: usize,
    bytes: Vec<u8>,
    carry: usize,
    text: Cursor<String>,
}

impl<R: Read> Read for XmltvReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = self.fill_buf()?.read(buf)?;
        self.consume(n);
        Ok(n)
    }
}

impl<R: Read> BufRead for XmltvReader<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        while self.text.fill_buf()?.is_empty() {
            let n = self.inner.read(&mut self.bytes[self.carry..])?;
            self.remaining = self.remaining.checked_sub(n).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Decompressed XMLTV exceeds safety limit",
                )
            })?;
            let end = self.carry + n;
            if end == 0 {
                return Ok(&[]);
            }
            self.text.set_position(0);
            let text = self.text.get_mut();
            text.clear();
            self.carry = 0;
            let mut chunks = self.bytes[..end].utf8_chunks().peekable();
            while let Some(chunk) = chunks.next() {
                text.push_str(chunk.valid());
                let bad = chunk.invalid();
                if bad.is_empty() {
                    continue;
                }
                // A final partial code point needs up to three more bytes.
                if n != 0
                    && chunks.peek().is_none()
                    && std::str::from_utf8(bad).is_err_and(|e| e.error_len().is_none())
                {
                    self.carry = bad.len();
                } else {
                    text.push(INVALID_UTF8);
                }
            }
            self.bytes.copy_within(end - self.carry..end, 0);
        }
        self.text.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.text.consume(amount);
    }
}

/// Streams an XMLTV document (either raw `.xml` or `.xml.gz` gzip-compressed) using
/// **`quick-xml`** + **`flate2::read::MultiGzDecoder`** without building an in-memory DOM,
/// invoking `on_channel` and `on_programme` as elements close.
pub fn parse_xmltv_streaming<FC, FP>(
    raw_or_gzipped: &[u8],
    mut on_channel: FC,
    mut on_programme: FP,
) -> Result<(), String>
where
    FC: FnMut(EpgChannelDef) -> Result<(), String>,
    FP: FnMut(EpgProgramme) -> Result<(), String>,
{
    if is_gzip_bytes(raw_or_gzipped) {
        parse_xmltv_reader(
            MultiGzDecoder::new(raw_or_gzipped),
            &mut on_channel,
            &mut on_programme,
        )
    } else {
        parse_xmltv_reader(raw_or_gzipped, &mut on_channel, &mut on_programme)
    }
}

fn parse_xmltv_reader<R, FC, FP>(
    reader_in: R,
    on_channel: &mut FC,
    on_programme: &mut FP,
) -> Result<(), String>
where
    R: Read,
    FC: FnMut(EpgChannelDef) -> Result<(), String>,
    FP: FnMut(EpgProgramme) -> Result<(), String>,
{
    let input = XmltvReader {
        inner: reader_in,
        remaining: 128 * 1024 * 1024,
        bytes: vec![0; 64 * 1024],
        carry: 0,
        text: Cursor::new(String::new()),
    };
    let mut reader = Reader::from_reader(input);
    reader.config_mut().trim_text(false);
    // Keep accepting guide titles with a literal '&' as older readers did.
    reader.config_mut().allow_dangling_amp = true;
    let mut buf = Vec::with_capacity(4096);
    let mut state = XmltvState::default();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) if e.name().as_ref().contains(INVALID_UTF8) => {
                return Err("XMLTV parse error: invalid UTF-8 in tag name".into());
            }
            Ok(Event::Start(e)) => {
                state.handle_start(&e, false);
            }
            Ok(Event::Empty(e)) => {
                state.handle_start(&e, true);
            }
            Ok(Event::Text(e)) if state.capturing_tag.is_some() => {
                state.text_acc.push_str(&xmltv_value(&e))
            }
            Ok(Event::CData(e)) if state.capturing_tag.is_some() => {
                state.text_acc.push_str(&xmltv_value(&e))
            }
            Ok(Event::GeneralRef(e)) if state.capturing_tag.is_some() => {
                if let Some(entity) = quick_xml::escape::resolve_predefined_entity(&e) {
                    state.text_acc.push_str(entity);
                } else if let Ok(Some(ch)) = e.resolve_char_ref() {
                    state.text_acc.push(ch);
                } else {
                    state.text_acc.push('&');
                    state.text_acc.push_str(&xmltv_value(&e));
                    state.text_acc.push(';');
                }
            }
            Ok(Event::End(e)) => {
                let tag = e.name().as_ref().to_ascii_lowercase();
                state.handle_end(&tag, on_channel, on_programme)?;
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("XMLTV parse error: {}", e)),
            _ => {}
        }
        buf.clear();
    }

    Ok(())
}

/// Produces a normalized exact key and an optional stripped broadcast short-name key
/// (removing `[...]`, `(...)`, and quality tags like `HD`, `UHD`, `4K`, `50FPS`, `HEVC`)
/// for fuzzy EPG channel matching when `tvg-id` is missing.
pub fn canonicalize_channel_keys(raw_name: &str) -> (String, Option<String>) {
    let exact = raw_name.trim().to_lowercase();
    if exact.is_empty() {
        return (exact, None);
    }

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

    let (digits_part, tz_part) =
        match trimmed.find(|c: char| c.is_ascii_whitespace() || c == '+' || c == '-' || c == 'Z') {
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

    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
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
    if tz.is_empty()
        || tz.eq_ignore_ascii_case("Z")
        || tz.eq_ignore_ascii_case("UTC")
        || tz.eq_ignore_ascii_case("GMT")
    {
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
struct XmltvState {
    in_channel: Option<EpgChannelDef>,
    in_prog: Option<PendingProg>,
    capturing_tag: Option<&'static str>,
    text_acc: String,
}

fn extract_attr_ci(e: &BytesStart<'_>, target: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref().eq_ignore_ascii_case(target) {
            return Some(decode_xml_entities(&xmltv_value(&attr.value)));
        }
    }
    None
}

impl XmltvState {
    fn handle_start(&mut self, e: &BytesStart<'_>, is_self_closing: bool) {
        let tag = e.name().as_ref().to_ascii_lowercase();

        match tag.as_str() {
            "channel" if !is_self_closing => {
                let id = extract_attr_ci(e, "id")
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                self.in_channel = Some(EpgChannelDef {
                    id,
                    display_names: Vec::new(),
                    icon_url: None,
                });
                self.capturing_tag = None;
                self.text_acc.clear();
            }
            "display-name" if self.in_channel.is_some() && !is_self_closing => {
                self.capturing_tag = Some("display-name");
                self.text_acc.clear();
            }
            "icon" => {
                if let Some(ch) = self.in_channel.as_mut() {
                    if ch.icon_url.is_none() {
                        if let Some(src) = extract_attr_ci(e, "src") {
                            let s = src.trim().to_string();
                            if !s.is_empty() {
                                ch.icon_url = Some(s);
                            }
                        }
                    }
                }
            }
            "programme" if !is_self_closing => {
                let channel_id = extract_attr_ci(e, "channel")
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let start_ts = extract_attr_ci(e, "start")
                    .and_then(|s| parse_xmltv_timestamp(&s))
                    .unwrap_or(0);
                let stop_ts = extract_attr_ci(e, "stop")
                    .and_then(|s| parse_xmltv_timestamp(&s))
                    .unwrap_or(start_ts);
                if !channel_id.is_empty() && start_ts > 0 {
                    self.in_prog = Some(PendingProg {
                        channel_id,
                        start_ts,
                        stop_ts: stop_ts.max(start_ts),
                        ..PendingProg::default()
                    });
                } else {
                    self.in_prog = None;
                }
                self.capturing_tag = None;
                self.text_acc.clear();
            }
            "title" if self.in_prog.is_some() && !is_self_closing => {
                self.capturing_tag = Some("title");
                self.text_acc.clear();
            }
            "sub-title" if self.in_prog.is_some() && !is_self_closing => {
                self.capturing_tag = Some("sub-title");
                self.text_acc.clear();
            }
            "desc" if self.in_prog.is_some() && !is_self_closing => {
                self.capturing_tag = Some("desc");
                self.text_acc.clear();
            }
            "category" if self.in_prog.is_some() && !is_self_closing => {
                self.capturing_tag = Some("category");
                self.text_acc.clear();
            }
            _ => {}
        }
    }

    fn handle_end<FC, FP>(
        &mut self,
        tag: &str,
        on_channel: &mut FC,
        on_programme: &mut FP,
    ) -> Result<(), String>
    where
        FC: FnMut(EpgChannelDef) -> Result<(), String>,
        FP: FnMut(EpgProgramme) -> Result<(), String>,
    {
        match tag {
            "channel" => {
                self.capturing_tag = None;
                self.text_acc.clear();
                if let Some(ch) = self.in_channel.take() {
                    if !ch.id.is_empty() {
                        on_channel(ch)?;
                    }
                }
            }
            "display-name" => {
                if self.capturing_tag == Some("display-name") {
                    let val = self.text_acc.trim().to_string();
                    self.text_acc.clear();
                    self.capturing_tag = None;
                    if !val.is_empty() {
                        if let Some(ch) = self.in_channel.as_mut() {
                            ch.display_names.push(val);
                        }
                    }
                }
            }
            "programme" => {
                self.capturing_tag = None;
                self.text_acc.clear();
                if let Some(p) = self.in_prog.take() {
                    if !p.title.is_empty() {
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
            }
            "title" => {
                if self.capturing_tag == Some("title") {
                    let val = self.text_acc.trim().to_string();
                    self.text_acc.clear();
                    self.capturing_tag = None;
                    if !val.is_empty() {
                        if let Some(p) = self.in_prog.as_mut() {
                            if p.title.is_empty() {
                                p.title = val;
                            }
                        }
                    }
                }
            }
            "sub-title" => {
                if self.capturing_tag == Some("sub-title") {
                    let val = self.text_acc.trim().to_string();
                    self.text_acc.clear();
                    self.capturing_tag = None;
                    if !val.is_empty() {
                        if let Some(p) = self.in_prog.as_mut() {
                            if p.subtitle.is_none() {
                                p.subtitle = Some(val);
                            }
                        }
                    }
                }
            }
            "desc" => {
                if self.capturing_tag == Some("desc") {
                    let val = self.text_acc.trim().to_string();
                    self.text_acc.clear();
                    self.capturing_tag = None;
                    if !val.is_empty() {
                        if let Some(p) = self.in_prog.as_mut() {
                            if p.description.is_none() {
                                p.description = Some(val);
                            }
                        }
                    }
                }
            }
            "category" => {
                if self.capturing_tag == Some("category") {
                    let val = self.text_acc.trim().to_string();
                    self.text_acc.clear();
                    self.capturing_tag = None;
                    if !val.is_empty() {
                        if let Some(p) = self.in_prog.as_mut() {
                            if p.category.is_none() {
                                p.category = Some(val);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Decodes XML character entities using `quick-xml`.
pub fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    quick_xml::escape::unescape(input)
        .map(|s| s.into_owned())
        .unwrap_or_else(|_| input.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmltv_counts_input_bytes_once_and_flushes_truncated_utf8_at_eof() {
        let bytes = b"abc\xf0\x9f\x93\xba\xff\xe2\x82";
        let mut reader = XmltvReader {
            inner: bytes.as_slice(),
            remaining: bytes.len(),
            bytes: vec![0; 4],
            carry: 0,
            text: Cursor::new(String::new()),
        };
        let mut output = String::new();
        reader.read_to_string(&mut output).unwrap();
        assert_eq!(xmltv_value(&output), String::from_utf8_lossy(bytes));
        assert_eq!(reader.remaining, 0);
        reader.inner = b"x";
        assert_eq!(
            reader.fill_buf().unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
}
