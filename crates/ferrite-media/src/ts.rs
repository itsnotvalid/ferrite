// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::audio::AudioCodec;
use crate::probe::detect_mpeg_ts_sync;
use crate::video::VideoCodec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemuxPacket {
    VideoPes {
        codec: VideoCodec,
        pts_90k: i64,
        dts_90k: Option<i64>,
        payload: Vec<u8>,
    },
    AudioPes {
        codec: AudioCodec,
        pts_90k: i64,
        payload: Vec<u8>,
    },
    UnsupportedCodec {
        stream_type: u8,
        description: &'static str,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TsDemuxStats {
    pub packets_processed: u64,
    pub transport_errors: u64,
    pub cc_discontinuities: u64,
    pub pmt_pid: Option<u16>,
    pub video_pid: Option<u16>,
    pub audio_pid: Option<u16>,
}

/// Unwraps 33-bit `90 kHz` MPEG-TS timestamps (`0 .. 2^33 - 1`, wrapping every ~26.5 hours)
/// into a continuous monotonic signed `i64` timeline.
#[derive(Debug, Default, Clone)]
pub struct PtsUnwrapper {
    last_unwrapped: Option<i64>,
}

impl PtsUnwrapper {
    const MODULO: i64 = 1i64 << 33;
    const HALF: i64 = 1i64 << 32;

    pub fn reset(&mut self) {
        self.last_unwrapped = None;
    }

    pub fn unwrap(&mut self, raw_33bit: u64) -> i64 {
        let masked = (raw_33bit as i64) & (Self::MODULO - 1);
        let unwrapped = match self.last_unwrapped {
            None => masked,
            Some(prev) => {
                let prev_mod = prev.rem_euclid(Self::MODULO);
                let mut delta = masked - prev_mod;
                if delta > Self::HALF {
                    delta -= Self::MODULO;
                } else if delta < -Self::HALF {
                    delta += Self::MODULO;
                }
                prev + delta
            }
        };
        self.last_unwrapped = Some(unwrapped);
        unwrapped
    }
}

#[derive(Default)]
struct PesAssembler {
    buf: Vec<u8>,
    active: bool,
    expected_total_len: Option<usize>,
    last_cc: Option<u8>,
}

impl PesAssembler {
    fn reset(&mut self) {
        self.buf.clear();
        self.active = false;
        self.expected_total_len = None;
        self.last_cc = None;
    }
}

pub struct MpegTsDemuxer {
    residual: Vec<u8>,
    locked_stride: Option<usize>,
    header_stripped: bool,
    pmt_pid: Option<u16>,
    video_pid: Option<(u16, VideoCodec)>,
    audio_pid: Option<(u16, AudioCodec)>,
    reported_unsupported_video: bool,

    pat_sec_buf: Vec<u8>,
    pmt_sec_buf: Vec<u8>,
    video_pes: PesAssembler,
    audio_pes: PesAssembler,
    pts_unwrapper: PtsUnwrapper,
    pub stats: TsDemuxStats,
}

impl MpegTsDemuxer {
    /// Maximum buffered PES size (16 MB) to guard against malformed streams without start indicators.
    const MAX_PES_BYTES: usize = 16 * 1024 * 1024;

    pub fn new() -> Self {
        Self {
            residual: Vec::with_capacity(65_536),
            locked_stride: None,
            header_stripped: false,
            pmt_pid: None,
            video_pid: None,
            audio_pid: None,
            reported_unsupported_video: false,
            pat_sec_buf: Vec::with_capacity(512),
            pmt_sec_buf: Vec::with_capacity(1024),
            video_pes: PesAssembler::default(),
            audio_pes: PesAssembler::default(),
            pts_unwrapper: PtsUnwrapper::default(),
            stats: TsDemuxStats::default(),
        }
    }

    /// Resets continuity and timestamp state across HLS `#EXT-X-DISCONTINUITY` or disguised segment headers.
    pub fn notify_segment_boundary(&mut self, discontinuity: bool) {
        self.header_stripped = false;
        self.residual.clear();
        if discontinuity {
            self.video_pes.reset();
            self.audio_pes.reset();
            self.pts_unwrapper.reset();
        }
    }

    /// Feeds arbitrary network byte chunks and emits completed video/audio PES packets.
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<DemuxPacket> {
        let mut out = Vec::new();
        if chunk.is_empty() {
            return out;
        }
        self.residual.extend_from_slice(chunk);

        if self.locked_stride.is_none() || !self.header_stripped {
            if self.residual.len() < 188 * 3 + 1 {
                // If only 1-2 packets exist (e.g. tiny unit test or tail chunk), accept immediate 0x47 at 0 + 188
                if self.residual.len() >= 188 && self.residual[0] == 0x47 && (self.residual.len() == 188 || self.residual.get(188) == Some(&0x47)) {
                    self.locked_stride = Some(188);
                    self.header_stripped = true;
                } else {
                    return out;
                }
            } else if let Some((stride, sync_offset)) = detect_mpeg_ts_sync(&self.residual) {
                self.locked_stride = Some(stride);
                self.header_stripped = true;
                if sync_offset > 0 {
                    self.residual.drain(..sync_offset);
                }
            } else {
                // Discard unaligned leading garbage while retaining last 2 KB window
                if self.residual.len() > 4096 {
                    let drop_len = self.residual.len() - 2048;
                    self.residual.drain(..drop_len);
                }
                return out;
            }
        }

        let stride = self.locked_stride.unwrap_or(188);
        let mut cursor = 0usize;

        while cursor + stride <= self.residual.len() {
            // In 192-byte M2TS, detect_mpeg_ts_sync locks directly onto the 0x47 byte itself,
            // so `cursor` always points to `0x47` and the next `0x47` is `cursor + stride`.
            if self.residual[cursor] != 0x47 {
                // Lost sync: scan forward to re-lock
                if let Some((new_stride, rel_off)) = detect_mpeg_ts_sync(&self.residual[cursor..]) {
                    self.locked_stride = Some(new_stride);
                    cursor += rel_off;
                    continue;
                } else {
                    cursor += 1;
                    continue;
                }
            }

            let mut pkt = [0u8; 188];
            pkt.copy_from_slice(&self.residual[cursor..cursor + 188]);
            cursor += stride;
            self.process_ts_packet(&pkt, &mut out);
        }

        if cursor > 0 {
            self.residual.drain(..cursor);
        }

        out
    }

    /// Flushes any in-flight PES buffers at end-of-stream or segment boundary.
    pub fn flush(&mut self) -> Vec<DemuxPacket> {
        let mut out = Vec::new();
        if let Some((_, codec)) = self.video_pid {
            if self.video_pes.active && !self.video_pes.buf.is_empty() {
                let raw = std::mem::take(&mut self.video_pes.buf);
                self.video_pes.active = false;
                self.video_pes.expected_total_len = None;
                if let Some(pkt) = Self::decode_video_pes(&raw, codec, &mut self.pts_unwrapper) {
                    out.push(pkt);
                }
            }
        }
        if let Some((_, codec)) = self.audio_pid {
            if self.audio_pes.active && !self.audio_pes.buf.is_empty() {
                let raw = std::mem::take(&mut self.audio_pes.buf);
                self.audio_pes.active = false;
                self.audio_pes.expected_total_len = None;
                if let Some(pkt) = Self::decode_audio_pes(&raw, codec, &mut self.pts_unwrapper) {
                    out.push(pkt);
                }
            }
        }
        out
    }

    fn process_ts_packet(&mut self, pkt: &[u8], out: &mut Vec<DemuxPacket>) {
        self.stats.packets_processed += 1;

        let tei = (pkt[1] & 0x80) != 0;
        if tei {
            self.stats.transport_errors += 1;
            return;
        }

        let pusi = (pkt[1] & 0x40) != 0;
        let pid = (((pkt[1] & 0x1F) as u16) << 8) | (pkt[2] as u16);
        if pid == 0x1FFF {
            // Null padding packet
            return;
        }

        let afc = (pkt[3] >> 4) & 0x03;
        let cc = pkt[3] & 0x0F;

        let mut discontinuity_flag = false;
        let payload_offset = match afc {
            0x01 => 4usize,
            0x02 => return, // Adaptation field only, no payload
            0x03 => {
                let adapt_len = pkt[4] as usize;
                if adapt_len > 0 && 5 <= pkt.len() {
                    discontinuity_flag = (pkt[5] & 0x80) != 0;
                }
                5usize.saturating_add(adapt_len)
            }
            _ => return,
        };

        if payload_offset >= 188 {
            return;
        }
        let payload = &pkt[payload_offset..188];

        if pid == 0x0000 {
            Self::accumulate_psi_section(&mut self.pat_sec_buf, pusi, payload);
            if let Some(pmt) = Self::try_parse_pat(&self.pat_sec_buf) {
                self.pmt_pid = Some(pmt);
                self.stats.pmt_pid = Some(pmt);
                self.pat_sec_buf.clear();
            }
            return;
        }

        if Some(pid) == self.pmt_pid {
            Self::accumulate_psi_section(&mut self.pmt_sec_buf, pusi, payload);
            if Self::try_parse_pmt(&self.pmt_sec_buf, &mut self.video_pid, &mut self.audio_pid, &mut self.reported_unsupported_video, out) {
                self.stats.video_pid = self.video_pid.map(|(p, _)| p);
                self.stats.audio_pid = self.audio_pid.map(|(p, _)| p);
                self.pmt_sec_buf.clear();
            }
            return;
        }

        if let Some((v_pid, v_codec)) = self.video_pid {
            if pid == v_pid {
                Self::check_cc(&mut self.video_pes.last_cc, cc, discontinuity_flag, &mut self.stats.cc_discontinuities);
                Self::push_pes_payload(
                    &mut self.video_pes,
                    pusi,
                    payload,
                    |completed| Self::decode_video_pes(completed, v_codec, &mut self.pts_unwrapper),
                    out,
                );
                return;
            }
        }

        if let Some((a_pid, a_codec)) = self.audio_pid {
            if pid == a_pid {
                Self::check_cc(&mut self.audio_pes.last_cc, cc, discontinuity_flag, &mut self.stats.cc_discontinuities);
                Self::push_pes_payload(
                    &mut self.audio_pes,
                    pusi,
                    payload,
                    |completed| Self::decode_audio_pes(completed, a_codec, &mut self.pts_unwrapper),
                    out,
                );
            }
        }
    }

    fn check_cc(last_cc: &mut Option<u8>, cc: u8, disc_flag: bool, counter: &mut u64) {
        if let Some(prev) = *last_cc {
            if !disc_flag && cc != ((prev + 1) & 0x0F) && cc != prev {
                *counter += 1;
            }
        }
        *last_cc = Some(cc);
    }

    fn accumulate_psi_section(sec_buf: &mut Vec<u8>, pusi: bool, payload: &[u8]) {
        if pusi {
            if payload.is_empty() {
                return;
            }
            let ptr = payload[0] as usize;
            if 1 + ptr >= payload.len() {
                return;
            }
            sec_buf.clear();
            sec_buf.extend_from_slice(&payload[1 + ptr..]);
        } else if !sec_buf.is_empty() && sec_buf.len() < 4096 {
            sec_buf.extend_from_slice(payload);
        }
    }

    fn try_parse_pat(sec: &[u8]) -> Option<u16> {
        if sec.len() < 12 || sec[0] != 0x00 {
            return None;
        }
        let section_len = (((sec[1] & 0x0F) as usize) << 8) | (sec[2] as usize);
        let total = 3 + section_len;
        if section_len < 9 || sec.len() < total {
            return None;
        }
        let entries_end = total - 4; // exclude CRC32
        let mut pos = 8usize;
        while pos + 4 <= entries_end {
            let prog_num = u16::from_be_bytes([sec[pos], sec[pos + 1]]);
            let pid = (((sec[pos + 2] & 0x1F) as u16) << 8) | (sec[pos + 3] as u16);
            if prog_num != 0 {
                return Some(pid);
            }
            pos += 4;
        }
        None
    }

    fn try_parse_pmt(
        sec: &[u8],
        video_pid: &mut Option<(u16, VideoCodec)>,
        audio_pid: &mut Option<(u16, AudioCodec)>,
        reported_unsupported: &mut bool,
        out: &mut Vec<DemuxPacket>,
    ) -> bool {
        if sec.len() < 16 || sec[0] != 0x02 {
            return false;
        }
        let section_len = (((sec[1] & 0x0F) as usize) << 8) | (sec[2] as usize);
        let total = 3 + section_len;
        if section_len < 13 || sec.len() < total {
            return false;
        }
        let prog_info_len = (((sec[10] & 0x0F) as usize) << 8) | (sec[11] as usize);
        let entries_end = total - 4;
        let mut pos = 12 + prog_info_len;

        let mut chosen_video: Option<(u16, VideoCodec)> = None;
        let mut chosen_audio: Option<(u16, AudioCodec)> = None;
        let mut unsupported_video: Option<(u8, &'static str)> = None;

        while pos + 5 <= entries_end {
            let stream_type = sec[pos];
            let es_pid = (((sec[pos + 1] & 0x1F) as u16) << 8) | (sec[pos + 2] as u16);
            let es_info_len = (((sec[pos + 3] & 0x0F) as usize) << 8) | (sec[pos + 4] as usize);
            let desc_end = (pos + 5 + es_info_len).min(entries_end);
            let descriptors = &sec[pos + 5..desc_end];

            match stream_type {
                0x1B if chosen_video.is_none() => {
                    chosen_video = Some((es_pid, VideoCodec::H264));
                }
                0x24 if chosen_video.is_none() => {
                    chosen_video = Some((es_pid, VideoCodec::Hevc));
                }
                0x02 | 0x80 if chosen_video.is_none() => {
                    unsupported_video = Some((stream_type, "MPEG-2 Video"));
                }
                0x42 | 0xD2 | 0xD4 if chosen_video.is_none() => {
                    unsupported_video = Some((stream_type, "AVS/AVS2/AVS3 Video"));
                }
                0xEA if chosen_video.is_none() => {
                    unsupported_video = Some((stream_type, "VC-1 Video"));
                }
                0x0F if chosen_audio.is_none() => {
                    chosen_audio = Some((es_pid, AudioCodec::AacLc));
                }
                0x03 if chosen_audio.is_none() => {
                    chosen_audio = Some((es_pid, AudioCodec::Mp2));
                }
                0x04 if chosen_audio.is_none() => {
                    chosen_audio = Some((es_pid, AudioCodec::Mp3));
                }
                0x81 if chosen_audio.is_none() => {
                    chosen_audio = Some((es_pid, AudioCodec::Ac3));
                }
                0x87 if chosen_audio.is_none() => {
                    chosen_audio = Some((es_pid, AudioCodec::Eac3));
                }
                0x06 if chosen_audio.is_none() => {
                    if let Some(ac) = detect_dvb_private_audio_descriptor(descriptors) {
                        chosen_audio = Some((es_pid, ac));
                    }
                }
                _ => {}
            }

            pos = desc_end;
        }

        if let Some(v) = chosen_video {
            *video_pid = Some(v);
        } else if let Some((st, desc)) = unsupported_video {
            if !*reported_unsupported {
                *reported_unsupported = true;
                out.push(DemuxPacket::UnsupportedCodec {
                    stream_type: st,
                    description: desc,
                });
            }
        }

        if let Some(a) = chosen_audio {
            *audio_pid = Some(a);
        }

        true
    }

    fn push_pes_payload<F>(
        asm: &mut PesAssembler,
        pusi: bool,
        payload: &[u8],
        mut on_complete: F,
        out: &mut Vec<DemuxPacket>,
    ) where
        F: FnMut(&[u8]) -> Option<DemuxPacket>,
    {
        if pusi {
            if asm.active && !asm.buf.is_empty() {
                if let Some(pkt) = on_complete(&asm.buf) {
                    out.push(pkt);
                }
            }
            asm.buf.clear();
            asm.buf.extend_from_slice(payload);
            asm.active = true;
            asm.expected_total_len = if asm.buf.len() >= 6 && asm.buf[0..3] == [0, 0, 1] {
                let pes_len = u16::from_be_bytes([asm.buf[4], asm.buf[5]]) as usize;
                if pes_len > 0 {
                    Some(6 + pes_len)
                } else {
                    None
                }
            } else {
                None
            };
        } else if asm.active {
            if asm.buf.len() + payload.len() <= Self::MAX_PES_BYTES {
                asm.buf.extend_from_slice(payload);
                if asm.expected_total_len.is_none() && asm.buf.len() >= 6 && asm.buf[0..3] == [0, 0, 1] {
                    let pes_len = u16::from_be_bytes([asm.buf[4], asm.buf[5]]) as usize;
                    if pes_len > 0 {
                        asm.expected_total_len = Some(6 + pes_len);
                    }
                }
            } else {
                // Malformed unbounded PES overflow guard
                asm.reset();
                return;
            }
        }

        if let Some(expected) = asm.expected_total_len {
            if asm.buf.len() >= expected {
                if let Some(pkt) = on_complete(&asm.buf[..expected]) {
                    out.push(pkt);
                }
                asm.buf.clear();
                asm.active = false;
                asm.expected_total_len = None;
            }
        }
    }

    fn decode_video_pes(
        pes: &[u8],
        codec: VideoCodec,
        unwrapper: &mut PtsUnwrapper,
    ) -> Option<DemuxPacket> {
        let (pts_raw, dts_raw, es) = parse_pes_header(pes)?;
        if es.is_empty() {
            return None;
        }
        let pts_90k = unwrapper.unwrap(pts_raw?);
        let dts_90k = dts_raw.map(|d| unwrapper.unwrap(d));
        Some(DemuxPacket::VideoPes {
            codec,
            pts_90k,
            dts_90k,
            payload: es.to_vec(),
        })
    }

    fn decode_audio_pes(
        pes: &[u8],
        codec: AudioCodec,
        unwrapper: &mut PtsUnwrapper,
    ) -> Option<DemuxPacket> {
        let (pts_raw, _dts_raw, es) = parse_pes_header(pes)?;
        if es.is_empty() {
            return None;
        }
        let pts_90k = unwrapper.unwrap(pts_raw?);
        Some(DemuxPacket::AudioPes {
            codec,
            pts_90k,
            payload: es.to_vec(),
        })
    }
}

impl Default for MpegTsDemuxer {
    fn default() -> Self {
        Self::new()
    }
}

fn detect_dvb_private_audio_descriptor(descriptors: &[u8]) -> Option<AudioCodec> {
    let mut i = 0usize;
    while i + 2 <= descriptors.len() {
        let tag = descriptors[i];
        let len = descriptors[i + 1] as usize;
        if tag == 0x6A {
            return Some(AudioCodec::Ac3);
        }
        if tag == 0x7A {
            return Some(AudioCodec::Eac3);
        }
        i = i.saturating_add(2 + len);
    }
    None
}

fn parse_pes_header(pes: &[u8]) -> Option<(Option<u64>, Option<u64>, &[u8])> {
    if pes.len() < 9 || pes[0..3] != [0x00, 0x00, 0x01] {
        return None;
    }
    let flags_2 = pes[7];
    let hdr_data_len = pes[8] as usize;
    let payload_start = 9usize.checked_add(hdr_data_len)?;
    if payload_start > pes.len() {
        return None;
    }

    let pts_dts_flags = (flags_2 >> 6) & 0x03;
    let mut pts = None;
    let mut dts = None;

    if pts_dts_flags >= 2 && pes.len() >= 14 {
        pts = Some(read_33bit_pes_ts(&pes[9..14]));
    }
    if pts_dts_flags == 3 && pes.len() >= 19 {
        dts = Some(read_33bit_pes_ts(&pes[14..19]));
    }

    Some((pts, dts, &pes[payload_start..]))
}

fn read_33bit_pes_ts(b: &[u8]) -> u64 {
    (((u64::from(b[0]) >> 1) & 0x07) << 30)
        | (u64::from(b[1]) << 22)
        | ((u64::from(b[2]) >> 1) << 15)
        | (u64::from(b[3]) << 7)
        | (u64::from(b[4]) >> 1)
}
