// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::collections::VecDeque;

use crate::audio::{AudioFormat, BroadcastAudioFramer, NormalizedAudioFrame};
use crate::flv::FlvDemuxer;
use crate::fmp4::{looks_like_fmp4, Fmp4Demuxer};
use crate::probe::{probe_stream, ContainerFormat, EngineRoute, FallbackReason};
use crate::rtp_udp::{RtpReorderBuffer, RtpReorderStats};
use crate::subtitles::{
    parse_subtitles_auto, SubtitleCue, SubtitleFormat, SubtitleTrackInfo, TeletextSubtitleDecoder,
};
use crate::ts::{AudioTrackInfo, DemuxPacket, MpegTsDemuxer, TsDemuxStats};
use crate::video::{HdrFormat, NormalizedVideoFrame, VideoBitstreamNormalizer, VideoCodec, VideoFormat};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineEvent {
    VideoFrame(NormalizedVideoFrame),
    AudioFrame(NormalizedAudioFrame),
    FallbackToNativePlayer(FallbackReason),
}

/// Structured incoming codec & decoded playback format summary for Statistics / Diagnostics HUDs.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamFormatStats {
    pub incoming_video_codec: String,
    pub incoming_audio_codec: String,
    pub incoming_codec: String,
    pub playback_video_format: String,
    pub playback_audio_format: String,
    pub playback_format: String,
}

/// Builds a uniform, cross-platform Incoming Codec + Decoded Playback Format summary.
pub fn describe_stream_and_playback_formats(
    vfmt: Option<&VideoFormat>,
    afmt: Option<&AudioFormat>,
    audio_output_mode: &str,
) -> StreamFormatStats {
    let incoming_video_codec = match vfmt {
        Some(vf) => {
            let profile = match (vf.codec, vf.profile_idc, vf.bit_depth) {
                (VideoCodec::H264, 100, _) => " High",
                (VideoCodec::H264, 77, _) => " Main",
                (VideoCodec::H264, 66, _) => " Baseline",
                (VideoCodec::Hevc, _, d) if d >= 10 => " Main 10",
                (VideoCodec::Hevc, _, _) => " Main",
                (VideoCodec::Av1, _, d) if d >= 10 => " Main 10",
                (VideoCodec::Av1, _, _) => " Main",
                _ => "",
            };
            format!("{}{}", vf.codec.display_name(), profile)
        }
        None => String::new(),
    };

    let incoming_audio_codec = match afmt {
        Some(af) => af.codec.display_name().to_string(),
        None => String::new(),
    };

    let incoming_codec = match (incoming_video_codec.is_empty(), incoming_audio_codec.is_empty()) {
        (false, false) => format!("{} + {}", incoming_video_codec, incoming_audio_codec),
        (false, true) => incoming_video_codec.clone(),
        (true, false) => incoming_audio_codec.clone(),
        (true, true) => "—".to_string(),
    };

    let playback_video_format = match vfmt {
        Some(vf) => {
            let pix = if vf.bit_depth >= 10 { "P010 10-bit" } else { "NV12 8-bit" };
            let gamut = if vf.colorimetry.is_bt2020() || vf.hdr_format.is_hdr() {
                "BT.2020"
            } else if vf.colorimetry.color_primaries == 12 {
                "Display P3"
            } else {
                "BT.709"
            };
            let transfer = match vf.hdr_format {
                HdrFormat::DolbyVision => "Dolby Vision",
                HdrFormat::Hdr10Plus => "PQ (HDR10+)",
                HdrFormat::Hdr10 => "PQ (HDR10)",
                HdrFormat::Hlg => "HLG",
                HdrFormat::HdrVivid => "HDR Vivid",
                HdrFormat::SlHdr => "SL-HDR",
                HdrFormat::Sdr => "SDR",
            };
            let range = if vf.colorimetry.full_range { "Full" } else { "Limited" };
            format!("{} {} {} ({})", pix, gamut, transfer, range)
        }
        None => String::new(),
    };

    let playback_audio_format = match afmt {
        Some(af) => {
            let ch_label = match af.channels {
                1 => "1.0".to_string(),
                2 => "2.0".to_string(),
                6 => "5.1".to_string(),
                8 => "7.1".to_string(),
                c if c > 0 => format!("{}ch", c),
                _ => "2.0".to_string(),
            };
            let khz = if af.sample_rate > 0 {
                format!(" {:.1}kHz", af.sample_rate as f64 / 1000.0)
            } else {
                String::new()
            };
            let passthrough = audio_output_mode.eq_ignore_ascii_case("passthrough")
                && af.codec.supports_iec61937_passthrough();
            if passthrough || !af.codec.supports_software_decode() {
                format!("IEC 61937 Bitstream {}{}", ch_label, khz)
            } else if audio_output_mode.eq_ignore_ascii_case("stereo") {
                format!("PCM 2.0 Downmix{}", khz)
            } else {
                format!("PCM {}{}", ch_label, khz)
            }
        }
        None => String::new(),
    };

    let playback_format = match (playback_video_format.is_empty(), playback_audio_format.is_empty()) {
        (false, false) => format!("{} · {}", playback_video_format, playback_audio_format),
        (false, true) => playback_video_format.clone(),
        (true, false) => playback_audio_format.clone(),
        (true, true) => "—".to_string(),
    };

    StreamFormatStats {
        incoming_video_codec,
        incoming_audio_codec,
        incoming_codec,
        playback_video_format,
        playback_audio_format,
        playback_format,
    }
}

/// Proportional-Integral (PI) Live-Edge Rate Controller (`0.94x -> 1.00x -> 1.03x`).
#[derive(Debug, Clone)]
pub struct LiveRateController {
    pub target_buffer_ms: f64,
    pub deadband_ms: f64,
    pub min_rate: f32,
    pub max_rate: f32,
    integral_err_ms: f64,
}

impl LiveRateController {
    pub fn new(target_buffer_ms: f64) -> Self {
        Self {
            target_buffer_ms: target_buffer_ms.max(200.0),
            deadband_ms: 90.0,
            min_rate: 0.94,
            max_rate: 1.03,
            integral_err_ms: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.integral_err_ms = 0.0;
    }

    pub fn compute_rate(&mut self, buffered_ms: f64, dt_secs: f64) -> f32 {
        let error_ms = buffered_ms - self.target_buffer_ms;
        if error_ms.abs() <= self.deadband_ms {
            self.integral_err_ms *= 0.85;
            return 1.00;
        }

        let dt = dt_secs.clamp(0.01, 1.0);
        self.integral_err_ms = (self.integral_err_ms + error_ms * dt).clamp(-2000.0, 2000.0);

        let kp = if error_ms < 0.0 { 0.00008 } else { 0.000025 };
        let ki = 0.000004;
        let adjustment = kp * error_ms + ki * self.integral_err_ms;
        let raw_rate = (1.0 + adjustment) as f32;
        raw_rate.clamp(self.min_rate, self.max_rate)
    }
}

enum ActiveDemuxMode {
    Undecided,
    MpegTs,
    Flv(FlvDemuxer),
    Fmp4(Fmp4Demuxer),
}

enum ExternalAudioMode {
    Undecided,
    Fmp4(Fmp4Demuxer),
    MpegTs,
    PackedAudio,
}

/// Companion demuxer for HLS `#EXT-X-MEDIA:TYPE=AUDIO` separate audio renditions.
/// Supports all three RFC 8216 segment container types:
/// - CMAF / fMP4 audio (`#EXT-X-MAP` init + `moof`/`mdat`)
/// - MPEG-TS audio-only transport segments
/// - RFC 8216 §3.4 Packed Audio (optional leading ID3v2 `PRIV` `com.apple.streaming.transportStreamTimestamp`
///   followed by raw ADTS AAC, AC-3, E-AC-3, MP2/MP3, or LOAS/LATM)
struct ExternalAudioState {
    mode: ExternalAudioMode,
    awaiting_audio: bool,
    probe_prefix: Vec<u8>,
    ts_demuxer: MpegTsDemuxer,
    audio_framer: BroadcastAudioFramer,
    packed_buf: Vec<u8>,
    packed_pts_90k: i64,
    packed_pts_initialized: bool,
}

impl ExternalAudioState {
    const MAX_PACKED_SEGMENT_BYTES: usize = 16 * 1024 * 1024;

    fn new() -> Self {
        Self {
            mode: ExternalAudioMode::Undecided,
            awaiting_audio: false,
            probe_prefix: Vec::new(),
            ts_demuxer: MpegTsDemuxer::new(),
            audio_framer: BroadcastAudioFramer::new(),
            packed_buf: Vec::new(),
            packed_pts_90k: 0,
            packed_pts_initialized: false,
        }
    }

    fn set_fmp4_init(&mut self, bytes: &[u8]) -> bool {
        let Some(demux) = Fmp4Demuxer::from_init(bytes) else {
            return false;
        };
        if !demux.has_audio() {
            return false;
        }
        self.mode = ExternalAudioMode::Fmp4(demux);
        self.probe_prefix.clear();
        self.packed_buf.clear();
        true
    }

    fn notify_segment_boundary(&mut self, discontinuity: bool) {
        self.awaiting_audio = true;
        self.ts_demuxer.notify_segment_boundary(discontinuity);
        self.packed_buf.clear();
        self.probe_prefix.clear();
        if let ExternalAudioMode::Fmp4(ref mut fmp4) = self.mode {
            fmp4.notify_segment_boundary(discontinuity);
        }
        if discontinuity {
            self.audio_framer.reset();
            self.packed_pts_initialized = false;
        }
    }

    fn push_chunk(&mut self, chunk: &[u8], eof: bool) -> Vec<PipelineEvent> {
        // Allow the full TS sync scan, including a prefix and four sync bytes at the widest stride.
        const PROBE_BYTES: usize = 2048 + 3 * 204;
        let buffered;
        let data = if matches!(self.mode, ExternalAudioMode::Undecided)
            && (!self.probe_prefix.is_empty() || chunk.len() < PROBE_BYTES)
        {
            self.probe_prefix.extend_from_slice(chunk);
            if !eof && self.probe_prefix.len() < PROBE_BYTES
                && !looks_like_fmp4(&self.probe_prefix)
                && !(self.probe_prefix.len() >= 188 && self.probe_prefix[0] == 0x47)
            {
                return Vec::new();
            }
            buffered = std::mem::take(&mut self.probe_prefix);
            buffered.as_slice()
        } else {
            chunk
        };

        if matches!(self.mode, ExternalAudioMode::Undecided) && !data.is_empty() {
            self.mode = if looks_like_fmp4(data) {
                ExternalAudioMode::Fmp4(Fmp4Demuxer::new())
            } else if crate::probe::detect_mpeg_ts_sync(data).is_some()
                || (data.len() >= 188 && data[0] == 0x47)
            {
                ExternalAudioMode::MpegTs
            } else {
                ExternalAudioMode::PackedAudio
            };
        }

        let mut frames = Vec::new();
        match self.mode {
            ExternalAudioMode::Fmp4(ref mut fmp4) => {
                let mut events = fmp4.push_bytes(data);
                events.retain(|event| !matches!(event, PipelineEvent::VideoFrame(_)));
                if eof {
                    fmp4.finish_segment();
                }
                return events;
            }
            ExternalAudioMode::MpegTs => {
                let mut packets = self.ts_demuxer.push_bytes(data);
                if eof {
                    packets.extend(self.ts_demuxer.flush());
                }
                self.consume_ts_audio(packets, &mut frames);
            }
            ExternalAudioMode::PackedAudio => {
                let remaining = Self::MAX_PACKED_SEGMENT_BYTES.saturating_sub(self.packed_buf.len());
                self.packed_buf.extend_from_slice(&data[..remaining.min(data.len())]);
                if eof && !self.packed_buf.is_empty() {
                    let raw = std::mem::take(&mut self.packed_buf);
                    self.decode_packed_audio_segment(&raw, &mut frames);
                }
            }
            ExternalAudioMode::Undecided => {}
        }
        frames.into_iter().map(PipelineEvent::AudioFrame).collect()
    }

    fn consume_ts_audio(
        &mut self,
        packets: Vec<DemuxPacket>,
        out: &mut Vec<NormalizedAudioFrame>,
    ) {
        for pkt in packets {
            if let DemuxPacket::AudioPes {
                codec,
                pts_90k,
                payload,
            } = pkt
            {
                out.extend(self.audio_framer.push_pes(codec, &payload, pts_90k));
            }
        }
    }

    fn decode_packed_audio_segment(&mut self, raw: &[u8], out: &mut Vec<NormalizedAudioFrame>) {
        let (payload, id3_pts) = strip_id3v2_and_extract_hls_timestamp(raw);
        if let Some(ts_90k) = id3_pts {
            self.packed_pts_90k = ts_90k;
            self.packed_pts_initialized = true;
        }
        if payload.is_empty() {
            return;
        }
        let Some(codec) = detect_packed_audio_codec(payload) else {
            return;
        };
        let base_pts = self.packed_pts_90k;
        let emitted = self.audio_framer.push_pes(codec, payload, base_pts);
        let mut last_end_pts = base_pts;
        let sr = self
            .audio_framer
            .current_format()
            .map(|f| f.sample_rate)
            .filter(|&sr| sr > 0)
            .unwrap_or(48_000) as i128;
        for f in &emitted {
            let dur_90k = ((f.sample_count as i128 * 90_000) / sr) as i64;
            last_end_pts = f.pts_90k.saturating_add(dur_90k);
        }
        if !emitted.is_empty() {
            self.packed_pts_90k = last_end_pts;
            self.packed_pts_initialized = true;
            out.extend(emitted);
        }
    }
}

/// Strips one or more leading ID3v2 tags from an RFC 8216 §3.4 packed audio segment and
/// extracts the `90 kHz` MPEG-2 TS timestamp from `PRIV` owner
/// `"com.apple.streaming.transportStreamTimestamp"`, if present.
fn strip_id3v2_and_extract_hls_timestamp(mut data: &[u8]) -> (&[u8], Option<i64>) {
    const HLS_TS_OWNER: &[u8] = b"com.apple.streaming.transportStreamTimestamp\0";
    let mut extracted_pts: Option<i64> = None;

    while data.len() >= 10 && &data[..3] == b"ID3" {
        let ver_major = data[3];
        let flags = data[5];
        if (data[6] | data[7] | data[8] | data[9]) & 0x80 != 0 {
            break;
        }
        let body_len = (((data[6] & 0x7F) as usize) << 21)
            | (((data[7] & 0x7F) as usize) << 14)
            | (((data[8] & 0x7F) as usize) << 7)
            | ((data[9] & 0x7F) as usize);
        let footer_len = if (flags & 0x10) != 0 { 10usize } else { 0usize };
        let total_len = match 10usize.checked_add(body_len).and_then(|v| v.checked_add(footer_len)) {
            Some(n) if n <= data.len() => n,
            _ => break,
        };
        let tag_body = &data[10..10 + body_len];
        let mut pos = 0usize;
        // Skip optional extended header
        if (flags & 0x40) != 0 && tag_body.len() >= 4 {
            let ext_len = if ver_major >= 4 {
                (((tag_body[0] & 0x7F) as usize) << 21)
                    | (((tag_body[1] & 0x7F) as usize) << 14)
                    | (((tag_body[2] & 0x7F) as usize) << 7)
                    | ((tag_body[3] & 0x7F) as usize)
            } else {
                u32::from_be_bytes([tag_body[0], tag_body[1], tag_body[2], tag_body[3]]) as usize + 4
            };
            pos = pos.saturating_add(ext_len).min(tag_body.len());
        }
        while pos + 10 <= tag_body.len() {
            let frame_id = &tag_body[pos..pos + 4];
            if frame_id == [0, 0, 0, 0] {
                break;
            }
            let frame_size = if ver_major >= 4 {
                (((tag_body[pos + 4] & 0x7F) as usize) << 21)
                    | (((tag_body[pos + 5] & 0x7F) as usize) << 14)
                    | (((tag_body[pos + 6] & 0x7F) as usize) << 7)
                    | ((tag_body[pos + 7] & 0x7F) as usize)
            } else {
                u32::from_be_bytes([
                    tag_body[pos + 4],
                    tag_body[pos + 5],
                    tag_body[pos + 6],
                    tag_body[pos + 7],
                ]) as usize
            };
            pos += 10;
            if frame_size == 0 || pos + frame_size > tag_body.len() {
                break;
            }
            if frame_id == b"PRIV" {
                let payload = &tag_body[pos..pos + frame_size];
                if payload.starts_with(HLS_TS_OWNER) && payload.len() >= HLS_TS_OWNER.len() + 8 {
                    let ts_bytes = &payload[HLS_TS_OWNER.len()..HLS_TS_OWNER.len() + 8];
                    let raw_u64 = u64::from_be_bytes([
                        ts_bytes[0],
                        ts_bytes[1],
                        ts_bytes[2],
                        ts_bytes[3],
                        ts_bytes[4],
                        ts_bytes[5],
                        ts_bytes[6],
                        ts_bytes[7],
                    ]);
                    // RFC 8216 §3.4: 33-bit MPEG-2 TS 90 kHz timestamp stored in big-endian u64
                    extracted_pts = Some((raw_u64 & 0x1_FFFF_FFFF) as i64);
                }
            }
            pos += frame_size;
        }
        data = &data[total_len..];
    }
    (data, extracted_pts)
}

fn detect_packed_audio_codec(payload: &[u8]) -> Option<crate::audio::AudioCodec> {
    use crate::audio::AudioCodec;
    let scan_limit = payload.len().min(2048);
    let mut i = 0usize;
    while i + 2 <= scan_limit {
        let b0 = payload[i];
        let b1 = payload[i + 1];
        if b0 == 0x0B && b1 == 0x77 && i + 6 <= payload.len() {
            let bsid = payload[i + 5] >> 3;
            return Some(if bsid > 10 { AudioCodec::Eac3 } else { AudioCodec::Ac3 });
        }
        if b0 == 0xFF && (b1 & 0xF6) == 0xF0 {
            return Some(AudioCodec::AacLc);
        }
        if b0 == 0xFF && (b1 & 0xE0) == 0xE0 {
            let layer = (b1 >> 1) & 0x03;
            if layer == 1 {
                return Some(AudioCodec::Mp3);
            } else if layer == 2 {
                return Some(AudioCodec::Mp2);
            }
        }
        if b0 == 0x56 && (b1 & 0xE0) == 0xE0 {
            return Some(AudioCodec::AacLatm);
        }
        i += 1;
    }
    None
}

/// Unified push/datagram media session supporting:
/// - Raw HTTP-TS, HLS-TS, and disguised-image TS segments
/// - CMAF / fMP4 HLS segments (`#EXT-X-MAP`) and separate `#EXT-X-MEDIA:TYPE=AUDIO` renditions
/// - HTTP-FLV & Enhanced RTMP/FLV (`AVC`, `HEVC`, `AV1`, `Dolby Vision`, + `AAC`/`HE-AAC`/`E-AC-3`/`AC-4`/`Opus`/`FLAC`/`MP3`/`LPCM`)
/// - UDP / RTP multicast & unicast datagrams with 16-bit sequence reordering
/// - 7 HDR electro-optical & dynamic formats (`SDR`, `HLG`, `HDR10`, `HDR10+`, `Dolby Vision`, `HDR Vivid`, `SL-HDR`)
/// - 15 audio formats + multi-track MPEG-TS PMT audio discovery and live track switching
/// - Subtitles & Closed Captions (`CEA-608 GA94`, `DVB Teletext`, `DVB Subtitles`, `WebVTT`, `SubRip SRT`)
pub struct TsMediaSession {
    url: String,
    mode: ActiveDemuxMode,
    probe_prefix: Vec<u8>,
    demuxer: MpegTsDemuxer,
    external_audio: ExternalAudioState,
    rtp_reorder: RtpReorderBuffer,
    video_norm: Option<VideoBitstreamNormalizer>,
    audio_framer: BroadcastAudioFramer,
    last_video_format: Option<VideoFormat>,
    last_audio_format: Option<AudioFormat>,
    teletext_dec: TeletextSubtitleDecoder,
    pending_subtitles: VecDeque<SubtitleCue>,
    external_subtitle_tracks: Vec<SubtitleTrackInfo>,
    subtitles_enabled: bool,
    selected_unified_sub_idx: Option<usize>,
    rate_ctrl: LiveRateController,
    bytes_received: u64,
    video_frames_emitted: u64,
    audio_frames_emitted: u64,
}

impl TsMediaSession {
    const MAX_QUEUED_SUBTITLE_CUES: usize = 256;

    pub fn new(url: &str, target_buffer_ms: f64) -> Self {
        Self {
            url: url.to_string(),
            mode: ActiveDemuxMode::Undecided,
            probe_prefix: Vec::new(),
            demuxer: MpegTsDemuxer::new(),
            external_audio: ExternalAudioState::new(),
            rtp_reorder: RtpReorderBuffer::new(16),
            video_norm: None,
            audio_framer: BroadcastAudioFramer::new(),
            last_video_format: None,
            last_audio_format: None,
            teletext_dec: TeletextSubtitleDecoder::new(888),
            pending_subtitles: VecDeque::new(),
            external_subtitle_tracks: Vec::new(),
            subtitles_enabled: true,
            selected_unified_sub_idx: Some(0),
            rate_ctrl: LiveRateController::new(target_buffer_ms),
            bytes_received: 0,
            video_frames_emitted: 0,
            audio_frames_emitted: 0,
        }
    }

    pub fn format_stats(&self, audio_output_mode: &str) -> StreamFormatStats {
        describe_stream_and_playback_formats(
            self.last_video_format.as_ref(),
            self.last_audio_format.as_ref(),
            audio_output_mode,
        )
    }

    pub fn audio_tracks(&self) -> &[AudioTrackInfo] {
        self.demuxer.audio_tracks()
    }

    pub fn selected_audio_track(&self) -> usize {
        self.demuxer.selected_audio_track()
    }

    /// Switches active MPEG-TS audio demuxing & framing to `index` in `audio_tracks()`.
    pub fn select_audio_track(&mut self, index: usize) -> bool {
        if self.demuxer.select_audio_track(index) {
            self.audio_framer.reset();
            self.last_audio_format = None;
            if let Some(track) = self.demuxer.audio_tracks().get(index) {
                self.audio_framer.set_atmos_hint(track.is_atmos);
            }
            true
        } else {
            false
        }
    }

    /// Returns all discovered subtitle tracks: PMT Teletext/DVB tracks, video-embedded CEA-608 CC1,
    /// and any registered external/HLS WebVTT or SRT tracks.
    pub fn subtitle_tracks(&self) -> Vec<SubtitleTrackInfo> {
        let mut list = self.demuxer.subtitle_tracks().to_vec();
        if self
            .video_norm
            .as_ref()
            .map_or(false, |vn| vn.has_cea608_captions())
        {
            let idx = list.len();
            list.push(SubtitleTrackInfo {
                index: idx,
                pid: 0,
                format: SubtitleFormat::Cea608,
                language: None,
                label: "CC1 · CEA-608 Closed Captions".to_string(),
                hearing_impaired: true,
                teletext_page: None,
            });
        }
        for ext in &self.external_subtitle_tracks {
            let mut tr = ext.clone();
            tr.index = list.len();
            list.push(tr);
        }
        list
    }

    pub fn selected_subtitle_track(&self) -> Option<usize> {
        if !self.subtitles_enabled {
            None
        } else {
            self.selected_unified_sub_idx
        }
    }

    /// Selects a subtitle track (`None` disables subtitles; `Some(idx)` enables and switches to `idx`).
    pub fn select_subtitle_track(&mut self, index: Option<usize>) -> bool {
        match index {
            None => {
                self.subtitles_enabled = false;
                self.selected_unified_sub_idx = None;
                let _ = self.demuxer.select_subtitle_track(None);
                self.pending_subtitles.clear();
                true
            }
            Some(idx) => {
                self.subtitles_enabled = true;
                self.selected_unified_sub_idx = Some(idx);
                let pmt_count = self.demuxer.subtitle_tracks().len();
                if idx < pmt_count {
                    if let Some(page) = self.demuxer.subtitle_tracks()[idx].teletext_page {
                        self.teletext_dec.set_target_page(page);
                    }
                    let _ = self.demuxer.select_subtitle_track(Some(idx));
                }
                true
            }
        }
    }

    /// Registers an external or HLS `#EXT-X-MEDIA:TYPE=SUBTITLES` track so it appears in `subtitle_tracks()`.
    pub fn register_external_subtitle_track(
        &mut self,
        label: &str,
        language: Option<&str>,
        format: SubtitleFormat,
    ) -> usize {
        let idx = self.external_subtitle_tracks.len();
        self.external_subtitle_tracks.push(SubtitleTrackInfo {
            index: idx,
            pid: 0,
            format,
            language: language.map(|s| s.to_string()),
            label: label.to_string(),
            hearing_impaired: false,
            teletext_page: None,
        });
        self.subtitle_tracks().len().saturating_sub(1)
    }

    /// Parses a WebVTT or SubRip (`.srt`) text segment and queues its synchronized `90 kHz` cues.
    pub fn push_subtitle_text(&mut self, raw_text: &str, base_pts_90k: i64) -> usize {
        let cues = parse_subtitles_auto(raw_text, base_pts_90k);
        let count = cues.len();
        if self.subtitles_enabled {
            for cue in cues {
                self.enqueue_subtitle_cue(cue);
            }
        }
        count
    }

    /// Drains all newly decoded `SubtitleCue`s since the previous poll.
    pub fn drain_subtitles(&mut self) -> Vec<SubtitleCue> {
        self.pending_subtitles.drain(..).collect()
    }

    fn enqueue_subtitle_cue(&mut self, cue: SubtitleCue) {
        if !self.subtitles_enabled {
            return;
        }
        if self.pending_subtitles.len() >= Self::MAX_QUEUED_SUBTITLE_CUES {
            self.pending_subtitles.pop_front();
        }
        self.pending_subtitles.push_back(cue);
    }

    pub fn notify_segment_boundary(&mut self, discontinuity: bool) {
        self.demuxer.notify_segment_boundary(discontinuity);
        self.probe_prefix.clear();
        if let ActiveDemuxMode::Fmp4(ref mut fmp4) = self.mode {
            fmp4.notify_segment_boundary(discontinuity);
        }
        if discontinuity {
            // The first packet after a pause can be more than half a sequence space ahead.
            drop(self.rtp_reorder.flush());
            if let Some(ref mut vn) = self.video_norm {
                vn.reset_on_discontinuity();
            }
            self.rate_ctrl.reset();
        }
    }

    /// Install a complete EXT-X-MAP before feeding any of its media segments.
    pub fn set_fmp4_init(&mut self, bytes: &[u8]) -> bool {
        let Some(demux) = Fmp4Demuxer::from_init(bytes) else {
            return false;
        };
        self.mode = ActiveDemuxMode::Fmp4(demux);
        self.probe_prefix.clear();
        self.bytes_received += bytes.len() as u64;
        self.last_video_format = None;
        self.last_audio_format = None;
        true
    }

    /// Install an `#EXT-X-MAP` initialization segment for an external HLS `#EXT-X-MEDIA:TYPE=AUDIO` rendition.
    pub fn set_external_audio_fmp4_init(&mut self, bytes: &[u8]) -> bool {
        if !self.external_audio.set_fmp4_init(bytes) {
            return false;
        }
        self.bytes_received += bytes.len() as u64;
        self.last_audio_format = None;
        true
    }

    /// Notifies the external audio rendition demuxer of a new HLS audio segment boundary.
    pub fn notify_external_audio_segment(&mut self, discontinuity: bool) {
        self.external_audio.notify_segment_boundary(discontinuity);
    }

    /// A newly selected rendition can have a different container, format and clock.
    pub fn reset_external_audio(&mut self) {
        self.external_audio = ExternalAudioState::new();
        self.last_audio_format = None;
    }

    /// Feeds bytes from an external HLS `#EXT-X-MEDIA:TYPE=AUDIO` segment (fMP4, MPEG-TS, or RFC 8216 packed audio).
    pub fn push_external_audio_chunk(&mut self, chunk: &[u8]) -> Vec<PipelineEvent> {
        if chunk.is_empty() {
            return Vec::new();
        }
        self.bytes_received += chunk.len() as u64;
        self.process_external_audio(chunk, false)
    }

    /// Flushes any buffered audio frames at the end of an external HLS audio segment.
    pub fn flush_external_audio(&mut self) -> Vec<PipelineEvent> {
        self.process_external_audio(&[], true)
    }

    fn process_external_audio(&mut self, chunk: &[u8], eof: bool) -> Vec<PipelineEvent> {
        let mut events = self.external_audio.push_chunk(chunk, eof);
        if eof && self.external_audio.awaiting_audio && events.is_empty() {
            events.push(PipelineEvent::FallbackToNativePlayer(FallbackReason::UnknownFormat));
        }
        if !events.is_empty() {
            self.external_audio.awaiting_audio = false;
        }
        for event in &events {
            if let PipelineEvent::AudioFrame(af) = event {
                if let Some(ref fmt) = af.new_format {
                    self.last_audio_format = Some(fmt.clone());
                }
                self.audio_frames_emitted += 1;
            }
        }
        events
    }

    /// Feeds an ordered TCP/HTTP chunk (MPEG-TS, HTTP-FLV, or CMAF fMP4).
    pub fn push_chunk(&mut self, chunk: &[u8]) -> Vec<PipelineEvent> {
        let mut events = Vec::new();
        if chunk.is_empty() {
            return events;
        }
        self.bytes_received += chunk.len() as u64;

        // A short first read can split the box type or the extended size.
        let buffered;
        let chunk = if matches!(self.mode, ActiveDemuxMode::Undecided)
            && (!self.probe_prefix.is_empty() || chunk.len() < 16)
        {
            self.probe_prefix.extend_from_slice(chunk);
            if self.probe_prefix.len() < 16 {
                return events;
            }
            buffered = std::mem::take(&mut self.probe_prefix);
            buffered.as_slice()
        } else {
            chunk
        };

        if matches!(self.mode, ActiveDemuxMode::Undecided) {
            if chunk.starts_with(b"FLV\x01") {
                self.mode = ActiveDemuxMode::Flv(FlvDemuxer::new());
            } else if looks_like_fmp4(chunk) {
                self.mode = ActiveDemuxMode::Fmp4(Fmp4Demuxer::new());
            } else {
                match probe_stream(&self.url, None, chunk) {
                    EngineRoute::RustPipeline(ContainerFormat::Flv) => {
                        self.mode = ActiveDemuxMode::Flv(FlvDemuxer::new());
                    }
                    EngineRoute::NativePlayerFallback(reason)
                        if !matches!(reason, FallbackReason::UnknownFormat) =>
                    {
                        self.mode = ActiveDemuxMode::MpegTs;
                        events.push(PipelineEvent::FallbackToNativePlayer(reason));
                        return events;
                    }
                    _ => {
                        self.mode = ActiveDemuxMode::MpegTs;
                    }
                }
            }
        }

        match self.mode {
            ActiveDemuxMode::Flv(ref mut flv) => {
                let flv_events = flv.push_bytes(chunk);
                for ev in flv_events {
                    match ev {
                        PipelineEvent::VideoFrame(ref vf) => {
                            if let Some(ref fmt) = vf.new_format {
                                self.last_video_format = Some(fmt.clone());
                            }
                            self.video_frames_emitted += 1;
                        }
                        PipelineEvent::AudioFrame(ref af) => {
                            if let Some(ref fmt) = af.new_format {
                                self.last_audio_format = Some(fmt.clone());
                            }
                            self.audio_frames_emitted += 1;
                        }
                        PipelineEvent::FallbackToNativePlayer(_) => {}
                    }
                    events.push(ev);
                }
            }
            ActiveDemuxMode::Fmp4(ref mut fmp4) => {
                let fmp4_events = fmp4.push_bytes(chunk);
                for ev in fmp4_events {
                    match ev {
                        PipelineEvent::VideoFrame(ref vf) => {
                            if let Some(ref fmt) = vf.new_format {
                                self.last_video_format = Some(fmt.clone());
                            }
                            self.video_frames_emitted += 1;
                        }
                        PipelineEvent::AudioFrame(ref af) => {
                            if let Some(ref fmt) = af.new_format {
                                self.last_audio_format = Some(fmt.clone());
                            }
                            self.audio_frames_emitted += 1;
                        }
                        PipelineEvent::FallbackToNativePlayer(_) => {}
                    }
                    events.push(ev);
                }
            }
            ActiveDemuxMode::Undecided | ActiveDemuxMode::MpegTs => {
                let demuxed = self.demuxer.push_bytes(chunk);
                self.process_ts_packets(demuxed, &mut events);
            }
        }

        events
    }

    /// Feeds a single UDP or RTP datagram through the 16-bit RTP sequence reorder buffer
    /// into the MPEG-TS demuxer.
    pub fn push_udp_datagram(&mut self, datagram: &[u8]) -> Vec<PipelineEvent> {
        let mut events = Vec::new();
        if datagram.is_empty() {
            return events;
        }
        self.mode = ActiveDemuxMode::MpegTs;
        self.bytes_received += datagram.len() as u64;

        for ordered_ts in self.rtp_reorder.push_datagram(datagram) {
            let demuxed = self.demuxer.push_bytes(&ordered_ts);
            self.process_ts_packets(demuxed, &mut events);
        }
        events
    }

    pub fn flush(&mut self) -> Vec<PipelineEvent> {
        if let ActiveDemuxMode::Fmp4(ref mut fmp4) = self.mode {
            fmp4.finish_segment();
        }
        let mut events = Vec::new();
        for ordered_ts in self.rtp_reorder.flush() {
            let demuxed = self.demuxer.push_bytes(&ordered_ts);
            self.process_ts_packets(demuxed, &mut events);
        }
        let demuxed = self.demuxer.flush();
        self.process_ts_packets(demuxed, &mut events);
        events
    }

    pub fn compute_recommended_rate(&mut self, buffered_ms: f64, dt_secs: f64) -> f32 {
        self.rate_ctrl.compute_rate(buffered_ms, dt_secs)
    }

    pub fn demux_stats(&self) -> TsDemuxStats {
        let mut s = self.demuxer.stats;
        match self.mode {
            ActiveDemuxMode::Flv(ref flv) => s.packets_processed = flv.tags_processed,
            ActiveDemuxMode::Fmp4(ref fmp4) => s.packets_processed = fmp4.fragments_processed,
            _ => {}
        }
        s.cc_discontinuities += self.rtp_reorder.stats.sequence_gaps;
        s
    }

    pub fn rtp_stats(&self) -> RtpReorderStats {
        self.rtp_reorder.stats
    }

    pub fn bytes_received(&self) -> u64 {
        self.bytes_received
    }

    pub fn video_frames_emitted(&self) -> u64 {
        self.video_frames_emitted
    }

    pub fn audio_frames_emitted(&self) -> u64 {
        self.audio_frames_emitted
    }

    fn process_ts_packets(&mut self, packets: Vec<DemuxPacket>, events: &mut Vec<PipelineEvent>) {
        let mut drained_captions = Vec::new();
        let mut teletext_cues = Vec::new();

        for pkt in packets {
            match pkt {
                DemuxPacket::VideoPes {
                    codec,
                    pts_90k,
                    dts_90k,
                    is_dolby_vision,
                    dv_profile,
                    payload,
                } => {
                    let norm = match self.video_norm {
                        Some(ref mut vn) => vn,
                        None => self
                            .video_norm
                            .insert(VideoBitstreamNormalizer::new(codec)),
                    };
                    if is_dolby_vision || dv_profile.is_some() {
                        norm.set_dolby_vision_hint(dv_profile);
                    }
                    if let Some(frame) = norm.push_annex_b_access_unit(&payload, pts_90k, dts_90k) {
                        if let Some(ref fmt) = frame.new_format {
                            self.last_video_format = Some(fmt.clone());
                        }
                        self.video_frames_emitted += 1;
                        events.push(PipelineEvent::VideoFrame(frame));
                    }
                    drained_captions.extend(norm.take_captions());
                }
                DemuxPacket::AudioPes {
                    codec,
                    pts_90k,
                    payload,
                } => {
                    for aframe in self.audio_framer.push_pes(codec, &payload, pts_90k) {
                        if let Some(ref fmt) = aframe.new_format {
                            self.last_audio_format = Some(fmt.clone());
                        }
                        self.audio_frames_emitted += 1;
                        events.push(PipelineEvent::AudioFrame(aframe));
                    }
                }
                DemuxPacket::SubtitlePes {
                    format,
                    pts_90k,
                    teletext_page,
                    payload,
                } => {
                    if format == SubtitleFormat::Teletext {
                        if let Some(page) = teletext_page {
                            self.teletext_dec.set_target_page(page);
                        }
                        teletext_cues.extend(self.teletext_dec.push_pes_payload(&payload, pts_90k));
                    }
                }
                DemuxPacket::UnsupportedCodec { description, .. } => {
                    events.push(PipelineEvent::FallbackToNativePlayer(
                        FallbackReason::UnsupportedCodec(description.to_string()),
                    ));
                }
            }
        }

        for cue in drained_captions {
            self.enqueue_subtitle_cue(cue);
        }
        for cue in teletext_cues {
            self.enqueue_subtitle_cue(cue);
        }
    }
}
