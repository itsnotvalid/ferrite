// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::audio::{AudioCodec, AudioFormat, BroadcastAudioFramer};
use crate::pipeline::PipelineEvent;
use crate::probe::FallbackReason;
use crate::video::{
    parse_av1_sequence_header_obu, parse_h264_sps, parse_hevc_sps, HdrFormat, HdrStaticMetadata,
    NormalizedVideoFrame, ParsedSpsMeta, VideoCodec, VideoColorimetry, VideoFormat,
};

/// Streaming HTTP-FLV and Enhanced RTMP/FLV v1/v2 demuxer supporting:
/// - Standard CodecID 7 (`H.264 / AVC`) and legacy CDN CodecID 12 (`HEVC`)
/// - Enhanced FLV `ExVideoTagHeader` FourCCs `hvc1`/`hev1`, `avc1`, `av01` (`AV1`),
///   and Dolby Vision `dvh1`/`dvhe`/`dav1`
/// - Legacy SoundFormat 10 (`AAC`), 2/14 (`MP3`), 0/3 (`LPCM`), and Enhanced FLV `ExAudioTagHeader`
///   (`mp4a`, `ac-3`, `ec-3` / Atmos, `ac-4`, `Opus`, `fLaC`, `.mp3`).
pub struct FlvDemuxer {
    buf: Vec<u8>,
    header_parsed: bool,
    video_format: Option<VideoFormat>,
    video_format_pending: Option<VideoFormat>,
    nal_length_size: usize,
    has_seen_keyframe: bool,
    audio_framer: BroadcastAudioFramer,
    audio_format_pending: Option<AudioFormat>,
    last_ts_ms: Option<u32>,
    ts_wrap_offset_ms: i64,
    pub tags_processed: u64,
}

impl FlvDemuxer {
    const MAX_TAG_SIZE: usize = 16 * 1024 * 1024;

    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(65_536),
            header_parsed: false,
            video_format: None,
            video_format_pending: None,
            nal_length_size: 4,
            has_seen_keyframe: false,
            audio_framer: BroadcastAudioFramer::new(),
            audio_format_pending: None,
            last_ts_ms: None,
            ts_wrap_offset_ms: 0,
            tags_processed: 0,
        }
    }

    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<PipelineEvent> {
        let mut events = Vec::new();
        if chunk.is_empty() {
            return events;
        }
        self.buf.extend_from_slice(chunk);
        let buf = std::mem::take(&mut self.buf);
        let mut cursor = 0usize;

        if !self.header_parsed {
            if buf.len() < 13 {
                self.buf = buf;
                return events;
            }
            if &buf[0..3] != b"FLV" {
                events.push(PipelineEvent::FallbackToNativePlayer(
                    FallbackReason::UnknownFormat,
                ));
                return events;
            }
            let data_offset = u32::from_be_bytes([buf[5], buf[6], buf[7], buf[8]]) as usize;
            if data_offset < 9 || data_offset > 1024 * 1024 {
                events.push(PipelineEvent::FallbackToNativePlayer(
                    FallbackReason::UnknownFormat,
                ));
                return events;
            }
            let total_hdr = data_offset.saturating_add(4);
            if buf.len() < total_hdr {
                self.buf = buf;
                return events;
            }
            cursor = total_hdr;
            self.header_parsed = true;
        }

        while cursor + 11 <= buf.len() {
            let hdr = &buf[cursor..cursor + 11];
            let tag_type = hdr[0] & 0x1F;
            let data_size =
                ((hdr[1] as usize) << 16) | ((hdr[2] as usize) << 8) | (hdr[3] as usize);

            if data_size > Self::MAX_TAG_SIZE {
                events.push(PipelineEvent::FallbackToNativePlayer(
                    FallbackReason::UnknownFormat,
                ));
                return events;
            }

            let full_tag_bytes = 11 + data_size + 4;
            if cursor + full_tag_bytes > buf.len() {
                break;
            }

            let raw_ts_ms = ((hdr[7] as u32) << 24)
                | ((hdr[4] as u32) << 16)
                | ((hdr[5] as u32) << 8)
                | (hdr[6] as u32);
            let dts_90k = self.unwrap_ms_to_90k(raw_ts_ms);
            let payload = &buf[cursor + 11..cursor + 11 + data_size];
            cursor += full_tag_bytes;
            self.tags_processed += 1;

            match tag_type {
                8 => self.parse_audio_tag(payload, dts_90k, &mut events),
                9 => self.parse_video_tag(payload, dts_90k, &mut events),
                _ => {}
            }
        }

        if cursor == 0 {
            self.buf = buf;
        } else if cursor < buf.len() {
            self.buf.extend_from_slice(&buf[cursor..]);
        }
        events
    }

    fn unwrap_ms_to_90k(&mut self, raw_ms: u32) -> i64 {
        if let Some(prev) = self.last_ts_ms {
            if raw_ms < prev && (prev - raw_ms) > 0x8000_0000 {
                self.ts_wrap_offset_ms += 1i64 << 32;
            }
        }
        self.last_ts_ms = Some(raw_ms);
        (self.ts_wrap_offset_ms + i64::from(raw_ms)) * 90
    }

    fn parse_audio_tag(
        &mut self,
        payload: &[u8],
        pts_90k: i64,
        events: &mut Vec<PipelineEvent>,
    ) {
        if payload.len() < 2 {
            return;
        }
        let sound_format = (payload[0] >> 4) & 0x0F;
        match sound_format {
            9 => {
                // Enhanced RTMP/FLV `ExAudioTagHeader`: [0x90 | AudioPacketType(4b)][FourCC(4B)][Body...]
                if payload.len() < 5 {
                    return;
                }
                let pkt_type = payload[0] & 0x0F;
                let fourcc = &payload[1..5];
                let body = &payload[5..];
                match fourcc {
                    b"mp4a" => {
                        if pkt_type == 0 {
                            if let Some(fmt) = self.audio_framer.configure_aac_from_asc(body) {
                                self.audio_format_pending = Some(fmt);
                            }
                        } else if pkt_type == 1 && !body.is_empty() {
                            let pending = self.audio_format_pending.take();
                            if let Some(aframe) =
                                self.audio_framer.push_raw_aac_frame(body, pts_90k, pending)
                            {
                                events.push(PipelineEvent::AudioFrame(aframe));
                            }
                        }
                    }
                    b"Opus" => {
                        if pkt_type == 0 {
                            if let Some(fmt) = self
                                .audio_framer
                                .configure_out_of_band_cookie(AudioCodec::Opus, body)
                            {
                                self.audio_format_pending = Some(fmt);
                            }
                        } else if pkt_type == 1 && !body.is_empty() {
                            let pending = self.audio_format_pending.take();
                            if let Some(aframe) = self
                                .audio_framer
                                .push_raw_opus_packet(body, pts_90k, pending)
                            {
                                events.push(PipelineEvent::AudioFrame(aframe));
                            }
                        }
                    }
                    b"fLaC" => {
                        if pkt_type == 0 {
                            if let Some(fmt) = self
                                .audio_framer
                                .configure_out_of_band_cookie(AudioCodec::Flac, body)
                            {
                                self.audio_format_pending = Some(fmt);
                            }
                        } else if pkt_type == 1 && !body.is_empty() {
                            let pending = self.audio_format_pending.take();
                            for mut aframe in
                                self.audio_framer.push_pes(AudioCodec::Flac, body, pts_90k)
                            {
                                if aframe.new_format.is_none() && pending.is_some() {
                                    aframe.new_format = pending.clone();
                                }
                                events.push(PipelineEvent::AudioFrame(aframe));
                            }
                        }
                    }
                    b"ac-3" if pkt_type == 1 => {
                        for aframe in self.audio_framer.push_pes(AudioCodec::Ac3, body, pts_90k) {
                            events.push(PipelineEvent::AudioFrame(aframe));
                        }
                    }
                    b"ec-3" if pkt_type == 1 => {
                        for aframe in self.audio_framer.push_pes(AudioCodec::Eac3, body, pts_90k) {
                            events.push(PipelineEvent::AudioFrame(aframe));
                        }
                    }
                    b"ac-4" if pkt_type == 1 => {
                        for aframe in self.audio_framer.push_pes(AudioCodec::Ac4, body, pts_90k) {
                            events.push(PipelineEvent::AudioFrame(aframe));
                        }
                    }
                    b".mp3" | b"mp3 " if pkt_type == 1 => {
                        for aframe in self.audio_framer.push_mpeg_audio_pes(body, pts_90k) {
                            events.push(PipelineEvent::AudioFrame(aframe));
                        }
                    }
                    _ => {}
                }
            }
            10 => {
                // AAC / HE-AAC
                let aac_pkt_type = payload[1];
                if aac_pkt_type == 0 {
                    if let Some(fmt) = self.audio_framer.configure_aac_from_asc(&payload[2..]) {
                        self.audio_format_pending = Some(fmt);
                    }
                } else if aac_pkt_type == 1 && payload.len() > 2 {
                    let pending = self.audio_format_pending.take();
                    if let Some(aframe) =
                        self.audio_framer
                            .push_raw_aac_frame(&payload[2..], pts_90k, pending)
                    {
                        events.push(PipelineEvent::AudioFrame(aframe));
                    }
                }
            }
            2 | 14 => {
                // MP3
                for aframe in self.audio_framer.push_mpeg_audio_pes(&payload[1..], pts_90k) {
                    events.push(PipelineEvent::AudioFrame(aframe));
                }
            }
            0 | 3 => {
                // Legacy FLV Linear PCM (signed 16-bit LE when bit 1 == 1)
                let is_16bit = (payload[0] & 0x02) != 0;
                if !is_16bit {
                    return;
                }
                let channels = if (payload[0] & 0x01) != 0 { 2u8 } else { 1u8 };
                let sr = match (payload[0] >> 2) & 0x03 {
                    0 => 5_512,
                    1 => 11_025,
                    2 => 22_050,
                    _ => 44_100,
                };
                if let Some(aframe) =
                    self.audio_framer
                        .push_raw_lpcm_16le(&payload[1..], sr, channels, pts_90k)
                {
                    events.push(PipelineEvent::AudioFrame(aframe));
                }
            }
            _ => {}
        }
    }

    fn parse_video_tag(
        &mut self,
        payload: &[u8],
        dts_90k: i64,
        events: &mut Vec<PipelineEvent>,
    ) {
        if payload.len() < 5 {
            return;
        }
        let b0 = payload[0];
        let is_ex_header = (b0 & 0x80) != 0;
        let frame_type = (b0 >> 4) & 0x07;
        if frame_type == 5 {
            return;
        }
        let is_keyframe = frame_type == 1;

        if is_ex_header {
            // Enhanced RTMP / FLV v1/v2: [ExHeader(1B)][FourCC(4B)]...
            let pkt_type = b0 & 0x0F;
            let fourcc = &payload[1..5];
            let (codec, is_dv) = match fourcc {
                b"hvc1" | b"hev1" => (VideoCodec::Hevc, false),
                b"dvh1" | b"dvhe" => (VideoCodec::Hevc, true),
                b"avc1" => (VideoCodec::H264, false),
                b"dvav" | b"dva1" => (VideoCodec::H264, true),
                b"av01" => (VideoCodec::Av1, false),
                b"dav1" => (VideoCodec::Av1, true),
                _ => {
                    events.push(PipelineEvent::FallbackToNativePlayer(
                        FallbackReason::UnsupportedCodec(
                            String::from_utf8_lossy(fourcc).into_owned(),
                        ),
                    ));
                    return;
                }
            };

            match pkt_type {
                0 => {
                    // PacketTypeSequenceStart
                    self.install_decoder_config(codec, is_dv, &payload[5..]);
                }
                1 => {
                    // PacketTypeCodedFrames: 24-bit signed CTS in ms at payload[5..8] (for AVC/HEVC; AV1 has no CTS field inCodedFrames!)
                    if codec == VideoCodec::Av1 {
                        self.emit_video_frame(
                            codec,
                            &payload[5..],
                            dts_90k,
                            dts_90k,
                            is_keyframe,
                            events,
                        );
                    } else {
                        if payload.len() <= 8 {
                            return;
                        }
                        let cts_ms = read_signed_24be(&payload[5..8]);
                        let pts_90k = dts_90k + i64::from(cts_ms) * 90;
                        self.emit_video_frame(
                            codec,
                            &payload[8..],
                            pts_90k,
                            dts_90k,
                            is_keyframe,
                            events,
                        );
                    }
                }
                3 => {
                    // PacketTypeCodedFramesX: CTS == 0
                    self.emit_video_frame(
                        codec,
                        &payload[5..],
                        dts_90k,
                        dts_90k,
                        is_keyframe,
                        events,
                    );
                }
                2 | 4 => {
                    // SequenceEnd / Metadata (colorInfo)
                }
                _ => {}
            }
        } else {
            let codec_id = b0 & 0x0F;
            let codec = match codec_id {
                7 => VideoCodec::H264,
                12 => VideoCodec::Hevc,
                _ => {
                    events.push(PipelineEvent::FallbackToNativePlayer(
                        FallbackReason::UnsupportedCodec(format!("FLV codec {}", codec_id)),
                    ));
                    return;
                }
            };

            let avc_pkt_type = payload[1];
            let cts_ms = read_signed_24be(&payload[2..5]);
            let pts_90k = dts_90k + i64::from(cts_ms) * 90;

            match avc_pkt_type {
                0 => self.install_decoder_config(codec, false, &payload[5..]),
                1 if payload.len() > 5 => {
                    self.emit_video_frame(
                        codec,
                        &payload[5..],
                        pts_90k,
                        dts_90k,
                        is_keyframe,
                        events,
                    );
                }
                _ => {}
            }
        }
    }

    fn install_decoder_config(&mut self, codec: VideoCodec, is_dv: bool, cfg: &[u8]) {
        let parsed = match codec {
            VideoCodec::H264 => parse_avcc_decoder_config(cfg, is_dv),
            VideoCodec::Hevc => parse_hvcc_decoder_config(cfg, is_dv),
            VideoCodec::Av1 => parse_av1c_decoder_config(cfg, is_dv),
        };
        if let Some((len_size, fmt)) = parsed {
            self.nal_length_size = len_size;
            if self.video_format.as_ref() != Some(&fmt) {
                self.video_format = Some(fmt.clone());
                self.video_format_pending = Some(fmt);
            }
        }
    }

    fn emit_video_frame(
        &mut self,
        codec: VideoCodec,
        raw_payload: &[u8],
        pts_90k: i64,
        dts_90k: i64,
        is_keyframe: bool,
        events: &mut Vec<PipelineEvent>,
    ) {
        if self.video_format.is_none() || raw_payload.is_empty() {
            return;
        }
        if !self.has_seen_keyframe {
            if !is_keyframe {
                return;
            }
            self.has_seen_keyframe = true;
        }

        let normalized = if codec == VideoCodec::Av1 {
            raw_payload.to_vec()
        } else {
            let Some(n) = normalize_length_prefixed_to_4b(raw_payload, self.nal_length_size) else {
                return;
            };
            n
        };

        let new_format = self.video_format_pending.take();
        events.push(PipelineEvent::VideoFrame(NormalizedVideoFrame {
            codec,
            avcc_hvcc_data: normalized,
            pts_90k,
            dts_90k,
            is_keyframe,
            new_format,
        }));
    }
}

impl Default for FlvDemuxer {
    fn default() -> Self {
        Self::new()
    }
}

fn derive_hdr_from_colorimetry(
    colorimetry: VideoColorimetry,
    is_dv: bool,
    dv_profile: Option<u8>,
) -> (HdrFormat, Option<u8>) {
    if is_dv {
        if crate::video::is_supported_single_layer_dovi_profile(dv_profile) {
            return (HdrFormat::DolbyVision, dv_profile);
        }
        // Cut dual-layer Dolby Vision Profile 7 FEL -> fall back cleanly to 10-bit HDR10 base layer
        return (HdrFormat::Hdr10, None);
    }
    match colorimetry.transfer_characteristics {
        16 => (HdrFormat::Hdr10, None),
        18 => (HdrFormat::Hlg, None),
        _ => (HdrFormat::Sdr, None),
    }
}

fn read_signed_24be(b: &[u8]) -> i32 {
    let u = ((b[0] as i32) << 16) | ((b[1] as i32) << 8) | (b[2] as i32);
    if (u & 0x0080_0000) != 0 {
        u | !0x00FF_FFFF
    } else {
        u
    }
}

fn normalize_length_prefixed_to_4b(src: &[u8], len_size: usize) -> Option<Vec<u8>> {
    if len_size == 4 {
        if src.len() < 5 {
            return None;
        }
        return Some(src.to_vec());
    }
    if !matches!(len_size, 1 | 2 | 3) {
        return None;
    }

    let mut out = Vec::with_capacity(src.len() + 16);
    let mut pos = 0usize;
    while pos + len_size <= src.len() {
        let mut nal_len = 0usize;
        for i in 0..len_size {
            nal_len = (nal_len << 8) | (src[pos + i] as usize);
        }
        pos += len_size;
        if nal_len == 0 || pos + nal_len > src.len() {
            break;
        }
        out.extend_from_slice(&(nal_len as u32).to_be_bytes());
        out.extend_from_slice(&src[pos..pos + nal_len]);
        pos += nal_len;
    }

    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Parses ISO/IEC 14496-15 `AVCDecoderConfigurationRecord`.
fn parse_avcc_decoder_config(cfg: &[u8], is_dv: bool) -> Option<(usize, VideoFormat)> {
    if cfg.len() < 7 || cfg[0] != 1 {
        return None;
    }
    let profile_idc = cfg[1];
    let level_idc = cfg[3];
    let nal_len_size = ((cfg[4] & 0x03) as usize) + 1;
    let num_sps = (cfg[5] & 0x1F) as usize;
    let mut pos = 6usize;

    let mut sps_list = Vec::new();
    for _ in 0..num_sps {
        if pos + 2 > cfg.len() {
            return None;
        }
        let slen = u16::from_be_bytes([cfg[pos], cfg[pos + 1]]) as usize;
        pos += 2;
        if slen == 0 || pos + slen > cfg.len() {
            return None;
        }
        sps_list.push(cfg[pos..pos + slen].to_vec());
        pos += slen;
    }

    if pos >= cfg.len() {
        return None;
    }
    let num_pps = cfg[pos] as usize;
    pos += 1;

    let mut pps_list = Vec::new();
    for _ in 0..num_pps {
        if pos + 2 > cfg.len() {
            return None;
        }
        let plen = u16::from_be_bytes([cfg[pos], cfg[pos + 1]]) as usize;
        pos += 2;
        if plen == 0 || pos + plen > cfg.len() {
            return None;
        }
        pps_list.push(cfg[pos..pos + plen].to_vec());
        pos += plen;
    }

    let first_sps = sps_list.first()?;
    let first_pps = pps_list.first()?;
    let meta = parse_h264_sps(first_sps).unwrap_or(ParsedSpsMeta {
        width: 1920,
        height: 1080,
        bit_depth: 8,
        is_interlaced: false,
        profile_idc,
        level_idc,
        colorimetry: VideoColorimetry::default(),
    });
    let (hdr_format, dolby_vision_profile) =
        derive_hdr_from_colorimetry(meta.colorimetry, is_dv, None);

    Some((
        nal_len_size,
        VideoFormat {
            codec: VideoCodec::H264,
            width: meta.width,
            height: meta.height,
            bit_depth: meta.bit_depth,
            is_interlaced: meta.is_interlaced,
            profile_idc: meta.profile_idc,
            level_idc: meta.level_idc,
            hdr_format,
            dolby_vision_profile,
            colorimetry: meta.colorimetry,
            hdr_static: HdrStaticMetadata::default(),
            parameter_sets: vec![first_sps.clone(), first_pps.clone()],
        },
    ))
}

/// Parses ISO/IEC 14496-15 `HEVCDecoderConfigurationRecord` (+ optional trailing `dvcC`/`dvvC` record).
fn parse_hvcc_decoder_config(cfg: &[u8], is_dv: bool) -> Option<(usize, VideoFormat)> {
    if cfg.len() < 23 || cfg[0] != 1 {
        return None;
    }
    let profile_idc = cfg[1] & 0x1F;
    let level_idc = cfg[12];
    let nal_len_size = ((cfg[21] & 0x03) as usize) + 1;
    let num_arrays = cfg[22] as usize;
    let mut pos = 23usize;

    let mut vps: Option<Vec<u8>> = None;
    let mut sps: Option<Vec<u8>> = None;
    let mut pps: Option<Vec<u8>> = None;

    for _ in 0..num_arrays {
        if pos + 3 > cfg.len() {
            return None;
        }
        let nal_type = cfg[pos] & 0x3F;
        let num_nalus = u16::from_be_bytes([cfg[pos + 1], cfg[pos + 2]]) as usize;
        pos += 3;

        for _ in 0..num_nalus {
            if pos + 2 > cfg.len() {
                return None;
            }
            let nlen = u16::from_be_bytes([cfg[pos], cfg[pos + 1]]) as usize;
            pos += 2;
            if nlen == 0 || pos + nlen > cfg.len() {
                return None;
            }
            let nal = cfg[pos..pos + nlen].to_vec();
            pos += nlen;
            match nal_type {
                32 if vps.is_none() => vps = Some(nal),
                33 if sps.is_none() => sps = Some(nal),
                34 if pps.is_none() => pps = Some(nal),
                _ => {}
            }
        }
    }

    // Check if an optional DolbyVisionConfigurationRecord (`dvcC`/`dvvC`, 24 bytes starting with version 1,0) trails hvcC
    let mut dv_profile = if is_dv { Some(8u8) } else { None };
    if pos + 4 <= cfg.len() && cfg[pos] == 1 && cfg[pos + 1] == 0 {
        dv_profile = Some((cfg[pos + 2] >> 1) & 0x7F);
    }

    let (vps, sps, pps) = (vps?, sps?, pps?);
    let meta = parse_hevc_sps(&sps).unwrap_or(ParsedSpsMeta {
        width: 3840,
        height: 2160,
        bit_depth: 10,
        is_interlaced: false,
        profile_idc,
        level_idc,
        colorimetry: VideoColorimetry::default(),
    });
    let (hdr_format, dolby_vision_profile) =
        derive_hdr_from_colorimetry(meta.colorimetry, is_dv, dv_profile);

    Some((
        nal_len_size,
        VideoFormat {
            codec: VideoCodec::Hevc,
            width: meta.width,
            height: meta.height,
            bit_depth: meta.bit_depth,
            is_interlaced: meta.is_interlaced,
            profile_idc: meta.profile_idc,
            level_idc: meta.level_idc,
            hdr_format,
            dolby_vision_profile,
            colorimetry: meta.colorimetry,
            hdr_static: HdrStaticMetadata::default(),
            parameter_sets: vec![vps, sps, pps],
        },
    ))
}

/// Parses AOM `AV1CodecConfigurationRecord` (`av1C`, 4-byte header + `configOBUs`) or raw `OBU_SEQUENCE_HEADER`.
fn parse_av1c_decoder_config(cfg: &[u8], is_dv: bool) -> Option<(usize, VideoFormat)> {
    if cfg.len() < 4 {
        return None;
    }
    let obus = if (cfg[0] & 0x80) != 0 && (cfg[0] & 0x7F) == 1 && cfg.len() > 4 {
        &cfg[4..]
    } else {
        cfg
    };
    let meta = parse_av1_sequence_header_obu(obus).unwrap_or(ParsedSpsMeta {
        width: 3840,
        height: 2160,
        bit_depth: if (cfg[2] & 0x40) != 0 { 10 } else { 8 },
        is_interlaced: false,
        profile_idc: (cfg[1] >> 5) & 0x07,
        level_idc: cfg[1] & 0x1F,
        colorimetry: VideoColorimetry::default(),
    });
    let dv_profile = if is_dv { Some(10u8) } else { None };
    let (hdr_format, dolby_vision_profile) =
        derive_hdr_from_colorimetry(meta.colorimetry, is_dv, dv_profile);

    Some((
        0,
        VideoFormat {
            codec: VideoCodec::Av1,
            width: meta.width,
            height: meta.height,
            bit_depth: meta.bit_depth,
            is_interlaced: false,
            profile_idc: meta.profile_idc,
            level_idc: meta.level_idc,
            hdr_format,
            dolby_vision_profile,
            colorimetry: meta.colorimetry,
            hdr_static: HdrStaticMetadata::default(),
            parameter_sets: vec![obus.to_vec()],
        },
    ))
}
