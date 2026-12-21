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
}

impl SubtitleFormat {
    pub fn ffi_id(self) -> u32 {
        match self {
            Self::Cea608 => 1,
            Self::Teletext => 2,
            Self::DvbSubtitles => 3,
            Self::WebVtt => 4,
            Self::SubRip => 5,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Cea608 => "CEA-608 CC",
            Self::Teletext => "Teletext",
            Self::DvbSubtitles => "DVB Subtitles",
            Self::WebVtt => "WebVTT",
            Self::SubRip => "SubRip (SRT)",
        }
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

/// Auto-detects WebVTT vs SubRip (`.srt`) text and returns normalized `90 kHz` [`SubtitleCue`]s.
pub fn parse_subtitles_auto(raw: &str, base_pts_90k: i64) -> Vec<SubtitleCue> {
    let trimmed = raw.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("WEBVTT") {
        parse_webvtt(trimmed, base_pts_90k)
    } else {
        parse_srt(trimmed, base_pts_90k)
    }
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
                ts_offset_90k = mts - lms * 90;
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
                start_pts_90k: offset_90k + start_ms * 90,
                end_pts_90k: offset_90k + end_ms * 90,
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
        [mm, ss] => mm.parse::<i64>().ok()? * 60 + ss.parse::<i64>().ok()?,
        [hh, mm, ss] => {
            hh.parse::<i64>().ok()? * 3600
                + mm.parse::<i64>().ok()? * 60
                + ss.parse::<i64>().ok()?
        }
        _ => return None,
    };

    Some(total_secs * 1000 + millis)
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
        let lines = self.target_lines_mut();
        if lines.is_empty() {
            lines.push(String::new());
        }
        if let Some(last) = lines.last_mut() {
            last.push(ch);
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
}
