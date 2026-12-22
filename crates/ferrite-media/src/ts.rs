// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use bytes::{Buf, BytesMut};

use crate::audio::AudioCodec;
use crate::probe::detect_mpeg_ts_sync;
use crate::subtitles::{SubtitleFormat, SubtitleTrackInfo};
use crate::video::VideoCodec;

/// Hardware-accelerated IEEE 802.3 CRC-32 helper for MPEG-TS PSI/PAT/PMT section verification.
pub fn crc32_ieee(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

/// Discovered MPEG-TS PMT elementary audio stream entry for multi-language / multi-format selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrackInfo {
    pub index: usize,
    pub pid: u16,
    pub codec: AudioCodec,
    /// Optional 3-letter ISO 639-2 language code from descriptor `0x0A` (e.g. `"eng"`, `"yue"`, `"jpn"`).
    pub language: Option<String>,
    /// True when PMT descriptors explicitly signal Dolby Atmos / JOC object audio.
    pub is_atmos: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemuxPacket {
    VideoPes {
        codec: VideoCodec,
        pts_90k: i64,
        dts_90k: Option<i64>,
        is_dolby_vision: bool,
        dv_profile: Option<u8>,
        payload: Vec<u8>,
    },
    AudioPes {
        codec: AudioCodec,
        pts_90k: i64,
        payload: Vec<u8>,
    },
    SubtitlePes {
        format: SubtitleFormat,
        pts_90k: i64,
        teletext_page: Option<u16>,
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

#[derive(Debug, Clone, Copy)]
struct SelectedVideoStream {
    pid: u16,
    codec: VideoCodec,
    is_dolby_vision: bool,
    dv_profile: Option<u8>,
}

pub struct MpegTsDemuxer {
    residual: BytesMut,
    locked_stride: Option<usize>,
    header_stripped: bool,
    pmt_pid: Option<u16>,
    video_pid: Option<SelectedVideoStream>,
    audio_pid: Option<(u16, AudioCodec)>,
    audio_tracks: Vec<AudioTrackInfo>,
    selected_audio_track_idx: usize,
    subtitle_pid: Option<(u16, SubtitleFormat, Option<u16>)>,
    subtitle_tracks: Vec<SubtitleTrackInfo>,
    selected_subtitle_track_idx: Option<usize>,
    reported_unsupported_video: bool,

    pat_sec_buf: Vec<u8>,
    pmt_sec_buf: Vec<u8>,
    video_pes: PesAssembler,
    audio_pes: PesAssembler,
    subtitle_pes: PesAssembler,
    pts_unwrapper: PtsUnwrapper,
    pub stats: TsDemuxStats,
}

impl MpegTsDemuxer {
    /// Maximum buffered PES size (16 MB) to guard against malformed streams without start indicators.
    const MAX_PES_BYTES: usize = 16 * 1024 * 1024;

    pub fn new() -> Self {
        Self {
            residual: BytesMut::with_capacity(65_536),
            locked_stride: None,
            header_stripped: false,
            pmt_pid: None,
            video_pid: None,
            audio_pid: None,
            audio_tracks: Vec::new(),
            selected_audio_track_idx: 0,
            subtitle_pid: None,
            subtitle_tracks: Vec::new(),
            selected_subtitle_track_idx: Some(0),
            reported_unsupported_video: false,
            pat_sec_buf: Vec::with_capacity(512),
            pmt_sec_buf: Vec::with_capacity(1024),
            video_pes: PesAssembler::default(),
            audio_pes: PesAssembler::default(),
            subtitle_pes: PesAssembler::default(),
            pts_unwrapper: PtsUnwrapper::default(),
            stats: TsDemuxStats::default(),
        }
    }

    pub fn audio_tracks(&self) -> &[AudioTrackInfo] {
        &self.audio_tracks
    }

    pub fn selected_audio_track(&self) -> usize {
        self.selected_audio_track_idx
    }

    pub fn subtitle_tracks(&self) -> &[SubtitleTrackInfo] {
        &self.subtitle_tracks
    }

    pub fn selected_subtitle_track(&self) -> Option<usize> {
        self.selected_subtitle_track_idx
    }

    pub fn select_subtitle_track(&mut self, index: Option<usize>) -> bool {
        match index {
            None => {
                self.selected_subtitle_track_idx = None;
                self.subtitle_pid = None;
                self.subtitle_pes.reset();
                true
            }
            Some(idx) => {
                let Some(tr) = self.subtitle_tracks.get(idx) else {
                    return false;
                };
                self.selected_subtitle_track_idx = Some(idx);
                if self.subtitle_pid.map(|(p, _, _)| p) != Some(tr.pid) {
                    self.subtitle_pes.reset();
                }
                self.subtitle_pid = Some((tr.pid, tr.format, tr.teletext_page));
                true
            }
        }
    }

    /// Switches active MPEG-TS audio demuxing to `index` in `audio_tracks()`.
    pub fn select_audio_track(&mut self, index: usize) -> bool {
        let Some(track) = self.audio_tracks.get(index) else {
            return false;
        };
        let target_codec = if track.is_atmos && track.codec == AudioCodec::Eac3 {
            AudioCodec::Eac3Atmos
        } else {
            track.codec
        };
        self.selected_audio_track_idx = index;
        if self.audio_pid.map(|(p, _)| p) != Some(track.pid) {
            self.audio_pes.reset();
        }
        self.audio_pid = Some((track.pid, target_codec));
        self.stats.audio_pid = Some(track.pid);
        true
    }

    /// Resets continuity and timestamp state across HLS `#EXT-X-DISCONTINUITY` or disguised segment headers.
    pub fn notify_segment_boundary(&mut self, discontinuity: bool) {
        self.header_stripped = false;
        self.residual.clear();
        if discontinuity {
            self.video_pes.reset();
            self.audio_pes.reset();
            self.subtitle_pes.reset();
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
                if self.residual.len() >= 188
                    && self.residual[0] == 0x47
                    && (self.residual.len() == 188 || self.residual.get(188) == Some(&0x47))
                {
                    self.locked_stride = Some(188);
                    self.header_stripped = true;
                } else {
                    return out;
                }
            } else if let Some((stride, sync_offset)) = detect_mpeg_ts_sync(&self.residual) {
                self.locked_stride = Some(stride);
                self.header_stripped = true;
                if sync_offset > 0 {
                    self.residual.advance(sync_offset);
                }
            } else {
                if self.residual.len() > 4096 {
                    let drop_len = self.residual.len() - 2048;
                    self.residual.advance(drop_len);
                }
                return out;
            }
        }

        let mut stride = self.locked_stride.unwrap_or(188);
        let mut cursor = 0usize;

        while cursor + stride <= self.residual.len() {
            if self.residual[cursor] != 0x47 {
                if let Some((new_stride, rel_off)) = detect_mpeg_ts_sync(&self.residual[cursor..]) {
                    self.locked_stride = Some(new_stride);
                    stride = new_stride;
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
            self.residual.advance(cursor);
        }

        out
    }

    /// Flushes any in-flight PES buffers at end-of-stream or segment boundary.
    pub fn flush(&mut self) -> Vec<DemuxPacket> {
        let mut out = Vec::new();
        if let Some(vs) = self.video_pid {
            if self.video_pes.active && !self.video_pes.buf.is_empty() {
                let raw = std::mem::take(&mut self.video_pes.buf);
                self.video_pes.active = false;
                self.video_pes.expected_total_len = None;
                if let Some(pkt) = Self::decode_video_pes(&raw, vs, &mut self.pts_unwrapper) {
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
        if let Some((_, fmt, page)) = self.subtitle_pid {
            if self.subtitle_pes.active && !self.subtitle_pes.buf.is_empty() {
                let raw = std::mem::take(&mut self.subtitle_pes.buf);
                self.subtitle_pes.active = false;
                self.subtitle_pes.expected_total_len = None;
                if let Some(pkt) =
                    Self::decode_subtitle_pes(&raw, fmt, page, &mut self.pts_unwrapper)
                {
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
            return;
        }

        let afc = (pkt[3] >> 4) & 0x03;
        let cc = pkt[3] & 0x0F;

        let mut discontinuity_flag = false;
        let payload_offset = match afc {
            0x01 => 4usize,
            0x02 => return,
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
            if Self::try_parse_pmt(
                &self.pmt_sec_buf,
                &mut self.video_pid,
                &mut self.audio_pid,
                &mut self.audio_tracks,
                &mut self.selected_audio_track_idx,
                &mut self.subtitle_pid,
                &mut self.subtitle_tracks,
                &mut self.selected_subtitle_track_idx,
                &mut self.reported_unsupported_video,
                out,
            ) {
                self.stats.video_pid = self.video_pid.map(|v| v.pid);
                self.stats.audio_pid = self.audio_pid.map(|(p, _)| p);
                self.pmt_sec_buf.clear();
            }
            return;
        }

        if let Some(vs) = self.video_pid {
            if pid == vs.pid {
                Self::check_cc(
                    &mut self.video_pes.last_cc,
                    cc,
                    discontinuity_flag,
                    &mut self.stats.cc_discontinuities,
                );
                Self::push_pes_payload(
                    &mut self.video_pes,
                    pusi,
                    payload,
                    |completed| Self::decode_video_pes(completed, vs, &mut self.pts_unwrapper),
                    out,
                );
                return;
            }
        }

        if let Some((a_pid, a_codec)) = self.audio_pid {
            if pid == a_pid {
                Self::check_cc(
                    &mut self.audio_pes.last_cc,
                    cc,
                    discontinuity_flag,
                    &mut self.stats.cc_discontinuities,
                );
                Self::push_pes_payload(
                    &mut self.audio_pes,
                    pusi,
                    payload,
                    |completed| Self::decode_audio_pes(completed, a_codec, &mut self.pts_unwrapper),
                    out,
                );
                return;
            }
        }

        if let Some((s_pid, s_fmt, s_page)) = self.subtitle_pid {
            if pid == s_pid {
                Self::check_cc(
                    &mut self.subtitle_pes.last_cc,
                    cc,
                    discontinuity_flag,
                    &mut self.stats.cc_discontinuities,
                );
                Self::push_pes_payload(
                    &mut self.subtitle_pes,
                    pusi,
                    payload,
                    |completed| {
                        Self::decode_subtitle_pes(completed, s_fmt, s_page, &mut self.pts_unwrapper)
                    },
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
        let entries_end = total - 4;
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

    #[allow(clippy::too_many_arguments)]
    fn try_parse_pmt(
        sec: &[u8],
        video_pid: &mut Option<SelectedVideoStream>,
        audio_pid: &mut Option<(u16, AudioCodec)>,
        audio_tracks: &mut Vec<AudioTrackInfo>,
        selected_audio_idx: &mut usize,
        subtitle_pid: &mut Option<(u16, SubtitleFormat, Option<u16>)>,
        subtitle_tracks: &mut Vec<SubtitleTrackInfo>,
        selected_subtitle_idx: &mut Option<usize>,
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
        let prog_desc_end = (12 + prog_info_len).min(entries_end);
        let prog_descriptors = &sec[12..prog_desc_end];
        let prog_is_hdmv = has_registration_descriptor(prog_descriptors, b"HDMV");
        let prog_is_dovi = has_registration_descriptor(prog_descriptors, b"DOVI");

        let mut pos = prog_desc_end;
        let mut chosen_video: Option<SelectedVideoStream> = None;
        let mut discovered_audio: Vec<AudioTrackInfo> = Vec::new();
        let mut discovered_subtitles: Vec<SubtitleTrackInfo> = Vec::new();
        let mut unsupported_video: Option<(u8, &'static str)> = None;

        while pos + 5 <= entries_end {
            let stream_type = sec[pos];
            let es_pid = (((sec[pos + 1] & 0x1F) as u16) << 8) | (sec[pos + 2] as u16);
            let es_info_len = (((sec[pos + 3] & 0x0F) as usize) << 8) | (sec[pos + 4] as usize);
            let desc_end = (pos + 5 + es_info_len).min(entries_end);
            let descriptors = &sec[pos + 5..desc_end];

            let (es_dovi, dv_profile) = detect_dolby_vision_descriptor(descriptors);
            let is_dv = prog_is_dovi || es_dovi;

            match stream_type {
                0x1B if chosen_video.is_none() => {
                    chosen_video = Some(SelectedVideoStream {
                        pid: es_pid,
                        codec: VideoCodec::H264,
                        is_dolby_vision: is_dv,
                        dv_profile,
                    });
                }
                0x24 if chosen_video.is_none() => {
                    chosen_video = Some(SelectedVideoStream {
                        pid: es_pid,
                        codec: VideoCodec::Hevc,
                        is_dolby_vision: is_dv,
                        dv_profile,
                    });
                }
                0x32 if chosen_video.is_none() => {
                    chosen_video = Some(SelectedVideoStream {
                        pid: es_pid,
                        codec: VideoCodec::Av1,
                        is_dolby_vision: is_dv,
                        dv_profile,
                    });
                }
                0x80 => {
                    if prog_is_hdmv || has_registration_descriptor(descriptors, b"HDMV") {
                        push_audio_track(
                            &mut discovered_audio,
                            es_pid,
                            AudioCodec::Lpcm,
                            descriptors,
                            false,
                        );
                    } else if chosen_video.is_none() {
                        unsupported_video = Some((stream_type, "MPEG-2 Video"));
                    }
                }
                0x02 if chosen_video.is_none() => {
                    unsupported_video = Some((stream_type, "MPEG-2 Video"));
                }
                0x42 | 0xD2 | 0xD4 if chosen_video.is_none() => {
                    unsupported_video = Some((stream_type, "AVS/AVS2/AVS3 Video"));
                }
                0xEA if chosen_video.is_none() => {
                    unsupported_video = Some((stream_type, "VC-1 Video"));
                }
                0x0F => {
                    push_audio_track(
                        &mut discovered_audio,
                        es_pid,
                        AudioCodec::AacLc,
                        descriptors,
                        false,
                    );
                }
                0x11 => {
                    // ISO/IEC 14496-3 LOAS / LATM (standard DVB-T2/S2 HE-AAC v1 / v2 broadcast transport)
                    push_audio_track(
                        &mut discovered_audio,
                        es_pid,
                        AudioCodec::AacLatm,
                        descriptors,
                        false,
                    );
                }
                0x03 => {
                    push_audio_track(
                        &mut discovered_audio,
                        es_pid,
                        AudioCodec::Mp2,
                        descriptors,
                        false,
                    );
                }
                0x04 => {
                    push_audio_track(
                        &mut discovered_audio,
                        es_pid,
                        AudioCodec::Mp3,
                        descriptors,
                        false,
                    );
                }
                0x81 => {
                    push_audio_track(
                        &mut discovered_audio,
                        es_pid,
                        AudioCodec::Ac3,
                        descriptors,
                        false,
                    );
                }
                0x82 => {
                    push_audio_track(
                        &mut discovered_audio,
                        es_pid,
                        AudioCodec::Dts,
                        descriptors,
                        false,
                    );
                }
                0x83 => {
                    push_audio_track(
                        &mut discovered_audio,
                        es_pid,
                        AudioCodec::TrueHd,
                        descriptors,
                        false,
                    );
                }
                0x84 | 0x87 => {
                    let (_, atmos) = detect_dvb_private_audio_descriptor(descriptors)
                        .unwrap_or((AudioCodec::Eac3, false));
                    let codec = if atmos {
                        AudioCodec::Eac3Atmos
                    } else {
                        AudioCodec::Eac3
                    };
                    push_audio_track(&mut discovered_audio, es_pid, codec, descriptors, atmos);
                }
                0x85 | 0x86 => {
                    push_audio_track(
                        &mut discovered_audio,
                        es_pid,
                        AudioCodec::DtsHd,
                        descriptors,
                        false,
                    );
                }
                0x95 => {
                    // ATSC 3.0 / SCTE Dolby AC-4
                    push_audio_track(
                        &mut discovered_audio,
                        es_pid,
                        AudioCodec::Ac4,
                        descriptors,
                        false,
                    );
                }
                0x06 => {
                    if chosen_video.is_none()
                        && has_registration_descriptor(descriptors, b"AV01")
                    {
                        chosen_video = Some(SelectedVideoStream {
                            pid: es_pid,
                            codec: VideoCodec::Av1,
                            is_dolby_vision: is_dv,
                            dv_profile,
                        });
                    } else if chosen_video.is_none()
                        && (es_dovi || has_registration_descriptor(descriptors, b"HEVC"))
                    {
                        chosen_video = Some(SelectedVideoStream {
                            pid: es_pid,
                            codec: VideoCodec::Hevc,
                            is_dolby_vision: is_dv,
                            dv_profile,
                        });
                    } else if let Some((ac, atmos)) =
                        detect_dvb_private_audio_descriptor(descriptors)
                    {
                        push_audio_track(&mut discovered_audio, es_pid, ac, descriptors, atmos);
                    } else {
                        detect_dvb_subtitle_descriptors(
                            es_pid,
                            descriptors,
                            &mut discovered_subtitles,
                        );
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

        if !discovered_audio.is_empty() {
            if *selected_audio_idx >= discovered_audio.len() {
                *selected_audio_idx = 0;
            }
            let active = &discovered_audio[*selected_audio_idx];
            let codec = if active.is_atmos && active.codec == AudioCodec::Eac3 {
                AudioCodec::Eac3Atmos
            } else {
                active.codec
            };
            *audio_pid = Some((active.pid, codec));
            *audio_tracks = discovered_audio;
        }

        if !discovered_subtitles.is_empty() {
            if let Some(sel) = *selected_subtitle_idx {
                let clamped = if sel >= discovered_subtitles.len() {
                    0
                } else {
                    sel
                };
                *selected_subtitle_idx = Some(clamped);
                let active_sub = &discovered_subtitles[clamped];
                *subtitle_pid = Some((
                    active_sub.pid,
                    active_sub.format,
                    active_sub.teletext_page,
                ));
            }
            *subtitle_tracks = discovered_subtitles;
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
                if asm.expected_total_len.is_none()
                    && asm.buf.len() >= 6
                    && asm.buf[0..3] == [0, 0, 1]
                {
                    let pes_len = u16::from_be_bytes([asm.buf[4], asm.buf[5]]) as usize;
                    if pes_len > 0 {
                        asm.expected_total_len = Some(6 + pes_len);
                    }
                }
            } else {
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
        vs: SelectedVideoStream,
        unwrapper: &mut PtsUnwrapper,
    ) -> Option<DemuxPacket> {
        let (pts_raw, dts_raw, es) = parse_pes_header(pes)?;
        if es.is_empty() {
            return None;
        }
        let pts_90k = unwrapper.unwrap(pts_raw?);
        let dts_90k = dts_raw.map(|d| unwrapper.unwrap(d));
        Some(DemuxPacket::VideoPes {
            codec: vs.codec,
            pts_90k,
            dts_90k,
            is_dolby_vision: vs.is_dolby_vision,
            dv_profile: vs.dv_profile,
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

    fn decode_subtitle_pes(
        pes: &[u8],
        format: SubtitleFormat,
        teletext_page: Option<u16>,
        unwrapper: &mut PtsUnwrapper,
    ) -> Option<DemuxPacket> {
        let (pts_raw, _dts_raw, es) = parse_pes_header(pes)?;
        if es.is_empty() {
            return None;
        }
        let pts_90k = pts_raw.map(|p| unwrapper.unwrap(p)).unwrap_or(0);
        Some(DemuxPacket::SubtitlePes {
            format,
            pts_90k,
            teletext_page,
            payload: es.to_vec(),
        })
    }
}

impl Default for MpegTsDemuxer {
    fn default() -> Self {
        Self::new()
    }
}

fn detect_dvb_subtitle_descriptors(
    es_pid: u16,
    descriptors: &[u8],
    out_tracks: &mut Vec<SubtitleTrackInfo>,
) {
    let mut i = 0usize;
    while i + 2 <= descriptors.len() {
        let tag = descriptors[i];
        let len = descriptors[i + 1] as usize;
        if i + 2 + len > descriptors.len() {
            break;
        }
        let body = &descriptors[i + 2..i + 2 + len];
        match tag {
            0x56 => {
                // DVB Teletext descriptor (EN 300 468): 5-byte entries
                let mut pos = 0usize;
                while pos + 5 <= body.len() {
                    let entry = &body[pos..pos + 5];
                    pos += 5;
                    let lang = if entry[0..3].iter().all(|b| b.is_ascii_alphabetic()) {
                        Some(
                            entry[0..3]
                                .iter()
                                .map(|b| (*b as char).to_ascii_lowercase())
                                .collect::<String>(),
                        )
                    } else {
                        None
                    };
                    let ttype = (entry[3] >> 3) & 0x1F;
                    let mag_raw = entry[3] & 0x07;
                    let mag = if mag_raw == 0 { 8u16 } else { u16::from(mag_raw) };
                    let tens = (entry[4] >> 4) & 0x0F;
                    let units = entry[4] & 0x0F;
                    let page = if tens <= 9 && units <= 9 {
                        mag * 100 + u16::from(tens) * 10 + u16::from(units)
                    } else {
                        888
                    };
                    // `0x02` = Teletext subtitle page, `0x05` = Teletext subtitle for hearing impaired
                    if ttype == 0x02 || ttype == 0x05 || page == 888 {
                        let idx = out_tracks.len();
                        let hi = ttype == 0x05;
                        let lang_up = lang
                            .as_deref()
                            .unwrap_or("und")
                            .to_ascii_uppercase();
                        let label = format!(
                            "{} · Teletext p.{}{}",
                            lang_up,
                            page,
                            if hi { " [SDH]" } else { "" }
                        );
                        out_tracks.push(SubtitleTrackInfo {
                            index: idx,
                            pid: es_pid,
                            format: SubtitleFormat::Teletext,
                            language: lang,
                            label,
                            hearing_impaired: hi,
                            teletext_page: Some(page),
                        });
                    }
                }
            }
            0x59 => {
                // DVB Subtitling descriptor (EN 300 468): 8-byte entries
                let mut pos = 0usize;
                while pos + 8 <= body.len() {
                    let entry = &body[pos..pos + 8];
                    pos += 8;
                    let lang = if entry[0..3].iter().all(|b| b.is_ascii_alphabetic()) {
                        Some(
                            entry[0..3]
                                .iter()
                                .map(|b| (*b as char).to_ascii_lowercase())
                                .collect::<String>(),
                        )
                    } else {
                        None
                    };
                    let stype = entry[3];
                    let hi = (0x20..=0x25).contains(&stype);
                    let idx = out_tracks.len();
                    let lang_up = lang
                        .as_deref()
                        .unwrap_or("und")
                        .to_ascii_uppercase();
                    let label = format!(
                        "{} · DVB Subtitles{}",
                        lang_up,
                        if hi { " [SDH]" } else { "" }
                    );
                    out_tracks.push(SubtitleTrackInfo {
                        index: idx,
                        pid: es_pid,
                        format: SubtitleFormat::DvbSubtitles,
                        language: lang,
                        label,
                        hearing_impaired: hi,
                        teletext_page: None,
                    });
                }
            }
            _ => {}
        }
        i = i.saturating_add(2 + len);
    }
}

fn push_audio_track(
    tracks: &mut Vec<AudioTrackInfo>,
    pid: u16,
    codec: AudioCodec,
    descriptors: &[u8],
    is_atmos: bool,
) {
    let index = tracks.len();
    let language = extract_iso639_language(descriptors);
    tracks.push(AudioTrackInfo {
        index,
        pid,
        codec,
        language,
        is_atmos,
    });
}

fn has_registration_descriptor(descriptors: &[u8], fourcc: &[u8; 4]) -> bool {
    let mut i = 0usize;
    while i + 2 <= descriptors.len() {
        let tag = descriptors[i];
        let len = descriptors[i + 1] as usize;
        if tag == 0x05 && len >= 4 && i + 6 <= descriptors.len() && &descriptors[i + 2..i + 6] == fourcc {
            return true;
        }
        i = i.saturating_add(2 + len);
    }
    false
}

/// Detects Dolby Vision `DOVI_video_stream_descriptor` (`tag == 0xB0`) or `"DOVI"` registration (`0x05`).
fn detect_dolby_vision_descriptor(descriptors: &[u8]) -> (bool, Option<u8>) {
    let mut is_dv = false;
    let mut profile = None;
    let mut i = 0usize;
    while i + 2 <= descriptors.len() {
        let tag = descriptors[i];
        let len = descriptors[i + 1] as usize;
        if i + 2 + len > descriptors.len() {
            break;
        }
        let body = &descriptors[i + 2..i + 2 + len];
        if tag == 0x05 && body.len() >= 4 && &body[..4] == b"DOVI" {
            is_dv = true;
        } else if tag == 0xB0 && body.len() >= 4 {
            // Dolby Vision video stream descriptor:
            // dv_version_major (8b), dv_version_minor (8b), dv_profile (7b) | dv_level (6b) | ...
            is_dv = true;
            profile = Some((body[2] >> 1) & 0x7F);
        }
        i = i.saturating_add(2 + len);
    }
    (is_dv, profile)
}

fn extract_iso639_language(descriptors: &[u8]) -> Option<String> {
    let mut i = 0usize;
    while i + 2 <= descriptors.len() {
        let tag = descriptors[i];
        let len = descriptors[i + 1] as usize;
        if tag == 0x0A && len >= 3 && i + 5 <= descriptors.len() {
            let raw = &descriptors[i + 2..i + 5];
            if raw.iter().all(|b| b.is_ascii_alphabetic()) {
                return Some(
                    raw.iter()
                        .map(|b| (*b as char).to_ascii_lowercase())
                        .collect(),
                );
            }
        }
        i = i.saturating_add(2 + len);
    }
    None
}

fn detect_dvb_private_audio_descriptor(descriptors: &[u8]) -> Option<(AudioCodec, bool)> {
    let mut found: Option<(AudioCodec, bool)> = None;
    let mut has_opus_reg = false;
    let mut i = 0usize;
    while i + 2 <= descriptors.len() {
        let tag = descriptors[i];
        let len = descriptors[i + 1] as usize;
        if i + 2 + len > descriptors.len() {
            break;
        }
        let body = &descriptors[i + 2..i + 2 + len];
        match tag {
            0x6A => return Some((AudioCodec::Ac3, false)),
            0x7A => {
                // DVB Enhanced AC-3 descriptor; check if additional_info carries JOC / Atmos flag
                let atmos = body.len() >= 3 && (body[0] & 0x01) != 0;
                found = Some((
                    if atmos {
                        AudioCodec::Eac3Atmos
                    } else {
                        AudioCodec::Eac3
                    },
                    atmos,
                ));
            }
            0x7B => return Some((AudioCodec::Dts, false)),
            0x7C => {
                // DVB AAC descriptor
                let codec = if let Some(&pl) = body.first() {
                    if (0x50..=0x5B).contains(&pl) {
                        AudioCodec::HeAacV1
                    } else if (0x60..=0x6B).contains(&pl) {
                        AudioCodec::HeAacV2
                    } else {
                        AudioCodec::AacLatm
                    }
                } else {
                    AudioCodec::AacLatm
                };
                return Some((codec, false));
            }
            0x7F if !body.is_empty() => {
                // DVB Extension descriptor
                match body[0] {
                    0x15 => return Some((AudioCodec::Ac4, false)),
                    0x0E | 0x0F => return Some((AudioCodec::DtsHd, false)),
                    0x80 if has_opus_reg => return Some((AudioCodec::Opus, false)),
                    _ => {}
                }
            }
            0x05 if body.len() >= 4 => match &body[..4] {
                b"AC-3" => found = Some((AudioCodec::Ac3, false)),
                b"EAC3" | b"ec-3" => {
                    if found.is_none() {
                        found = Some((AudioCodec::Eac3, false));
                    }
                }
                b"AC-4" | b"ac-4" => return Some((AudioCodec::Ac4, false)),
                b"DTS1" | b"DTS2" | b"DTS3" => return Some((AudioCodec::Dts, false)),
                b"DTSH" | b"DTSX" => return Some((AudioCodec::DtsHd, false)),
                b"Opus" => {
                    has_opus_reg = true;
                    found = Some((AudioCodec::Opus, false));
                }
                b"FLAC" | b"fLaC" => return Some((AudioCodec::Flac, false)),
                b"BSSD" => return Some((AudioCodec::Lpcm, false)),
                _ => {}
            },
            _ => {}
        }
        i = i.saturating_add(2 + len);
    }
    found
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
