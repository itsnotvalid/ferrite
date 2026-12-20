// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::bitreader::{unescape_rbsp, BitReader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFormat {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub is_interlaced: bool,
    pub profile_idc: u8,
    pub level_idc: u8,
    /// Parameter sets stripped of Annex-B start codes:
    /// - H.264: `[SPS, PPS]`
    /// - HEVC: `[VPS, SPS, PPS]`
    pub parameter_sets: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedVideoFrame {
    pub codec: VideoCodec,
    /// 4-byte big-endian length-prefixed AVCC / HVCC payload ready for `CMSampleBuffer`.
    pub avcc_hvcc_data: Vec<u8>,
    pub pts_90k: i64,
    pub dts_90k: i64,
    pub is_keyframe: bool,
    /// Set whenever parameter sets initialize or change mid-stream (e.g., ad insertion or resolution switch).
    pub new_format: Option<VideoFormat>,
}

pub struct VideoBitstreamNormalizer {
    codec: VideoCodec,
    vps: Option<Vec<u8>>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    active_format: Option<VideoFormat>,
    format_dirty: bool,
    has_seen_keyframe: bool,
    /// True after joining an open-GOP HEVC `CRA`/`BLA` keyframe until the first non-RASL picture arrives.
    drop_hevc_rasl: bool,
}

impl VideoBitstreamNormalizer {
    pub fn new(codec: VideoCodec) -> Self {
        Self {
            codec,
            vps: None,
            sps: None,
            pps: None,
            active_format: None,
            format_dirty: false,
            has_seen_keyframe: false,
            drop_hevc_rasl: false,
        }
    }

    pub fn reset_on_discontinuity(&mut self) {
        self.has_seen_keyframe = false;
        self.drop_hevc_rasl = false;
    }

    pub fn current_format(&self) -> Option<&VideoFormat> {
        self.active_format.as_ref()
    }

    /// Normalizes a raw Annex-B video access unit (from PES) into an AVCC/HVCC frame.
    /// Automatically extracts in-band SPS/PPS/VPS, handles non-IDR open-GOP broadcast entry points,
    /// and drops undecodable leading B/RASL frames after channel join.
    pub fn push_annex_b_access_unit(
        &mut self,
        annex_b: &[u8],
        pts_90k: i64,
        dts_90k: Option<i64>,
    ) -> Option<NormalizedVideoFrame> {
        let nals = split_annex_b_nals(annex_b);
        if nals.is_empty() {
            return None;
        }

        match self.codec {
            VideoCodec::H264 => self.normalize_h264(&nals, pts_90k, dts_90k.unwrap_or(pts_90k)),
            VideoCodec::Hevc => self.normalize_hevc(&nals, pts_90k, dts_90k.unwrap_or(pts_90k)),
        }
    }

    fn normalize_h264(
        &mut self,
        nals: &[&[u8]],
        pts_90k: i64,
        dts_90k: i64,
    ) -> Option<NormalizedVideoFrame> {
        let mut is_idr = false;
        let mut has_recovery_point_sei = false;
        let mut has_i_slice = false;
        let mut vcl_and_sei_nals: Vec<&[u8]> = Vec::new();

        for &nal in nals {
            if nal.is_empty() {
                continue;
            }
            let nal_type = nal[0] & 0x1F;
            match nal_type {
                7 => {
                    if self.sps.as_deref() != Some(nal) {
                        self.sps = Some(nal.to_vec());
                        self.format_dirty = true;
                    }
                }
                8 => {
                    if self.pps.as_deref() != Some(nal) {
                        self.pps = Some(nal.to_vec());
                        self.format_dirty = true;
                    }
                }
                9 | 12 => {
                    // Strip Access Unit Delimiter (9) and Filler Data (12) for clean AVCC samples
                }
                6 => {
                    if h264_sei_has_recovery_point(nal) {
                        has_recovery_point_sei = true;
                    }
                    vcl_and_sei_nals.push(nal);
                }
                5 => {
                    is_idr = true;
                    vcl_and_sei_nals.push(nal);
                }
                1 => {
                    if h264_non_idr_is_i_slice(nal) {
                        has_i_slice = true;
                    }
                    vcl_and_sei_nals.push(nal);
                }
                2..=4 => {
                    vcl_and_sei_nals.push(nal);
                }
                _ => {}
            }
        }

        if vcl_and_sei_nals.is_empty() {
            return None;
        }

        let (Some(sps), Some(pps)) = (self.sps.as_ref(), self.pps.as_ref()) else {
            return None;
        };

        // Allow instant lock on either standard IDR (NAL 5) or broadcast open-GOP recovery I-frames.
        let is_keyframe = is_idr || has_recovery_point_sei || has_i_slice;
        if !self.has_seen_keyframe {
            if !is_keyframe {
                return None;
            }
            self.has_seen_keyframe = true;
        }

        let new_format = if self.format_dirty || self.active_format.is_none() {
            self.format_dirty = false;
            let parsed = parse_h264_sps(sps).unwrap_or(ParsedSpsMeta {
                width: 1920,
                height: 1080,
                bit_depth: 8,
                is_interlaced: false,
                profile_idc: sps.get(1).copied().unwrap_or(100),
                level_idc: sps.get(3).copied().unwrap_or(40),
            });
            let fmt = VideoFormat {
                codec: VideoCodec::H264,
                width: parsed.width,
                height: parsed.height,
                bit_depth: parsed.bit_depth,
                is_interlaced: parsed.is_interlaced,
                profile_idc: parsed.profile_idc,
                level_idc: parsed.level_idc,
                parameter_sets: vec![sps.clone(), pps.clone()],
            };
            self.active_format = Some(fmt.clone());
            Some(fmt)
        } else {
            None
        };

        let avcc = pack_length_prefixed(&vcl_and_sei_nals);
        Some(NormalizedVideoFrame {
            codec: VideoCodec::H264,
            avcc_hvcc_data: avcc,
            pts_90k,
            dts_90k,
            is_keyframe,
            new_format,
        })
    }

    fn normalize_hevc(
        &mut self,
        nals: &[&[u8]],
        pts_90k: i64,
        dts_90k: i64,
    ) -> Option<NormalizedVideoFrame> {
        let mut is_irap = false;
        let mut is_cra_or_bla = false;
        let mut is_rasl = false;
        let mut has_vcl = false;
        let mut sample_nals: Vec<&[u8]> = Vec::new();

        for &nal in nals {
            if nal.len() < 2 {
                continue;
            }
            let nal_type = (nal[0] >> 1) & 0x3F;
            match nal_type {
                32 => {
                    if self.vps.as_deref() != Some(nal) {
                        self.vps = Some(nal.to_vec());
                        self.format_dirty = true;
                    }
                }
                33 => {
                    if self.sps.as_deref() != Some(nal) {
                        self.sps = Some(nal.to_vec());
                        self.format_dirty = true;
                    }
                }
                34 => {
                    if self.pps.as_deref() != Some(nal) {
                        self.pps = Some(nal.to_vec());
                        self.format_dirty = true;
                    }
                }
                35 | 38 => {
                    // Strip AUD (35) and Filler Data (38)
                }
                16..=23 => {
                    is_irap = true;
                    if matches!(nal_type, 16..=18 | 21) {
                        is_cra_or_bla = true;
                    }
                    has_vcl = true;
                    sample_nals.push(nal);
                }
                8 | 9 => {
                    // RASL_N (8) / RASL_R (9): undecodable leading pictures after an open-GOP CRA join
                    is_rasl = true;
                    has_vcl = true;
                    sample_nals.push(nal);
                }
                0..=7 | 10..=15 | 24..=31 => {
                    has_vcl = true;
                    sample_nals.push(nal);
                }
                39 | 40 => {
                    // Prefix / Suffix SEI (HDR10 static metadata / HLG / Dolby Vision RPU hints)
                    sample_nals.push(nal);
                }
                _ => {}
            }
        }

        if !has_vcl || sample_nals.is_empty() {
            return None;
        }

        let (Some(vps), Some(sps), Some(pps)) =
            (self.vps.as_ref(), self.sps.as_ref(), self.pps.as_ref())
        else {
            return None;
        };

        if !self.has_seen_keyframe {
            if !is_irap {
                return None;
            }
            self.has_seen_keyframe = true;
            self.drop_hevc_rasl = is_cra_or_bla;
        } else if self.drop_hevc_rasl {
            if is_rasl {
                return None;
            }
            self.drop_hevc_rasl = false;
        }

        let new_format = if self.format_dirty || self.active_format.is_none() {
            self.format_dirty = false;
            let parsed = parse_hevc_sps(sps).unwrap_or(ParsedSpsMeta {
                width: 3840,
                height: 2160,
                bit_depth: 10,
                is_interlaced: false,
                profile_idc: 2,
                level_idc: 150,
            });
            let fmt = VideoFormat {
                codec: VideoCodec::Hevc,
                width: parsed.width,
                height: parsed.height,
                bit_depth: parsed.bit_depth,
                is_interlaced: parsed.is_interlaced,
                profile_idc: parsed.profile_idc,
                level_idc: parsed.level_idc,
                parameter_sets: vec![vps.clone(), sps.clone(), pps.clone()],
            };
            self.active_format = Some(fmt.clone());
            Some(fmt)
        } else {
            None
        };

        let hvcc = pack_length_prefixed(&sample_nals);
        Some(NormalizedVideoFrame {
            codec: VideoCodec::Hevc,
            avcc_hvcc_data: hvcc,
            pts_90k,
            dts_90k,
            is_keyframe: is_irap,
            new_format,
        })
    }
}

fn pack_length_prefixed(nals: &[&[u8]]) -> Vec<u8> {
    let total: usize = nals.iter().map(|n| 4 + n.len()).sum();
    let mut out = Vec::with_capacity(total);
    for &nal in nals {
        let len = u32::try_from(nal.len()).unwrap_or(0);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(nal);
    }
    out
}

/// Splits an Annex-B byte buffer into raw NAL unit slices (start codes and trailing zero padding stripped).
pub fn split_annex_b_nals(buf: &[u8]) -> Vec<&[u8]> {
    let mut nals = Vec::new();
    let len = buf.len();
    let mut cur_nal_start: Option<usize> = None;
    let mut i = 0usize;

    while i + 3 <= len {
        let start_code_len = if buf[i] == 0 && buf[i + 1] == 0 && buf[i + 2] == 1 {
            3
        } else if i + 4 <= len && buf[i] == 0 && buf[i + 1] == 0 && buf[i + 2] == 0 && buf[i + 3] == 1
        {
            4
        } else {
            i += 1;
            continue;
        };

        if let Some(start) = cur_nal_start {
            let mut end = i;
            while end > start && buf[end - 1] == 0 {
                end -= 1;
            }
            if end > start {
                nals.push(&buf[start..end]);
            }
        }

        cur_nal_start = Some(i + start_code_len);
        i += start_code_len;
    }

    if let Some(start) = cur_nal_start {
        let mut end = len;
        while end > start && buf[end - 1] == 0 {
            end -= 1;
        }
        if end > start {
            nals.push(&buf[start..end]);
        }
    }

    nals
}

pub(crate) struct ParsedSpsMeta {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) bit_depth: u8,
    pub(crate) is_interlaced: bool,
    pub(crate) profile_idc: u8,
    pub(crate) level_idc: u8,
}

pub(crate) fn parse_h264_sps(nal: &[u8]) -> Option<ParsedSpsMeta> {
    if nal.len() < 4 || (nal[0] & 0x1F) != 7 {
        return None;
    }
    let rbsp = unescape_rbsp(&nal[1..], 256);
    let mut br = BitReader::new(&rbsp);

    let profile_idc = br.read_bits(8)? as u8;
    let _constraint_flags = br.read_bits(8)?;
    let level_idc = br.read_bits(8)? as u8;
    let _sps_id = br.read_ue()?;

    let mut chroma_format_idc = 1u32;
    let mut separate_colour_plane = false;
    let mut bit_depth = 8u8;

    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = br.read_ue()?;
        if chroma_format_idc == 3 {
            separate_colour_plane = br.read_bool()?;
        }
        let bit_depth_luma_minus8 = br.read_ue()?;
        let _bit_depth_chroma_minus8 = br.read_ue()?;
        bit_depth = 8u8.saturating_add(bit_depth_luma_minus8 as u8);
        let _qpprime_bypass = br.read_bit()?;
        if br.read_bool()? {
            let count = if chroma_format_idc != 3 { 8 } else { 12 };
            for idx in 0..count {
                if br.read_bool()? {
                    let size = if idx < 6 { 16 } else { 64 };
                    skip_h264_scaling_list(&mut br, size)?;
                }
            }
        }
    }

    let _log2_max_frame_num = br.read_ue()?;
    let poc_type = br.read_ue()?;
    if poc_type == 0 {
        let _log2_max_poc_lsb = br.read_ue()?;
    } else if poc_type == 1 {
        let _delta_always_zero = br.read_bit()?;
        let _off_non_ref = br.read_se()?;
        let _off_top_bot = br.read_se()?;
        let cycle = br.read_ue()?;
        for _ in 0..cycle.min(256) {
            let _ = br.read_se()?;
        }
    }

    let _max_num_ref_frames = br.read_ue()?;
    let _gaps_allowed = br.read_bit()?;
    let pic_width_in_mbs_minus1 = br.read_ue()?;
    let pic_height_in_map_units_minus1 = br.read_ue()?;
    let frame_mbs_only_flag = br.read_bool()?;
    if !frame_mbs_only_flag {
        let _mbaff = br.read_bit()?;
    }
    let _direct_8x8 = br.read_bit()?;

    let mut crop_left = 0u32;
    let mut crop_right = 0u32;
    let mut crop_top = 0u32;
    let mut crop_bottom = 0u32;
    if br.read_bool()? {
        crop_left = br.read_ue()?;
        crop_right = br.read_ue()?;
        crop_top = br.read_ue()?;
        crop_bottom = br.read_ue()?;
    }

    let frame_mbs_mult = if frame_mbs_only_flag { 1u32 } else { 2u32 };
    let raw_w = (pic_width_in_mbs_minus1 + 1) * 16;
    let raw_h = (pic_height_in_map_units_minus1 + 1) * 16 * frame_mbs_mult;

    let chroma_array_type = if separate_colour_plane {
        0
    } else {
        chroma_format_idc
    };
    let (crop_unit_x, crop_unit_y) = match chroma_array_type {
        0 => (1u32, frame_mbs_mult),
        1 => (2u32, 2 * frame_mbs_mult),
        2 => (2u32, frame_mbs_mult),
        _ => (1u32, frame_mbs_mult),
    };

    let width = raw_w.saturating_sub((crop_left + crop_right) * crop_unit_x);
    let height = raw_h.saturating_sub((crop_top + crop_bottom) * crop_unit_y);

    Some(ParsedSpsMeta {
        width: width.max(16),
        height: height.max(16),
        bit_depth,
        is_interlaced: !frame_mbs_only_flag,
        profile_idc,
        level_idc,
    })
}

fn skip_h264_scaling_list(br: &mut BitReader<'_>, size: usize) -> Option<()> {
    let mut last_scale = 8i32;
    let mut next_scale = 8i32;
    for _ in 0..size {
        if next_scale != 0 {
            let delta = br.read_se()?;
            next_scale = (last_scale + delta + 256) % 256;
        }
        last_scale = if next_scale == 0 {
            last_scale
        } else {
            next_scale
        };
    }
    Some(())
}

fn h264_non_idr_is_i_slice(nal: &[u8]) -> bool {
    if nal.len() < 2 {
        return false;
    }
    let rbsp = unescape_rbsp(&nal[1..], 16);
    let mut br = BitReader::new(&rbsp);
    let Some(first_mb) = br.read_ue() else {
        return false;
    };
    let Some(slice_type) = br.read_ue() else {
        return false;
    };
    // slice_type 2 or 7 indicates an I-slice
    first_mb == 0 && (slice_type == 2 || slice_type == 7)
}

fn h264_sei_has_recovery_point(nal: &[u8]) -> bool {
    if nal.len() < 3 {
        return false;
    }
    let rbsp = unescape_rbsp(&nal[1..], 128);
    let mut i = 0usize;
    while i + 2 <= rbsp.len() {
        let mut payload_type = 0u32;
        while i < rbsp.len() && rbsp[i] == 0xFF {
            payload_type += 255;
            i += 1;
        }
        if i >= rbsp.len() {
            break;
        }
        payload_type += u32::from(rbsp[i]);
        i += 1;

        let mut payload_size = 0usize;
        while i < rbsp.len() && rbsp[i] == 0xFF {
            payload_size += 255;
            i += 1;
        }
        if i >= rbsp.len() {
            break;
        }
        payload_size += usize::from(rbsp[i]);
        i += 1;

        if payload_type == 6 {
            return true;
        }
        i = i.saturating_add(payload_size);
    }
    false
}

pub(crate) fn parse_hevc_sps(nal: &[u8]) -> Option<ParsedSpsMeta> {
    if nal.len() < 12 || ((nal[0] >> 1) & 0x3F) != 33 {
        return None;
    }
    let rbsp = unescape_rbsp(&nal[2..], 256);
    let mut br = BitReader::new(&rbsp);

    let _vps_id = br.read_bits(4)?;
    let max_sub_layers_minus1 = br.read_bits(3)? as usize;
    let _temporal_id_nesting = br.read_bit()?;

    // profile_tier_level(1, max_sub_layers_minus1)
    let _profile_space = br.read_bits(2)?;
    let _tier_flag = br.read_bit()?;
    let profile_idc = br.read_bits(5)? as u8;
    let _compat_flags = br.read_bits(32)?;
    br.skip_bits(48)?; // constraint_indicator_flags
    let level_idc = br.read_bits(8)? as u8;

    let mut sub_profile_present = [false; 8];
    let mut sub_level_present = [false; 8];
    for i in 0..max_sub_layers_minus1 {
        sub_profile_present[i] = br.read_bool()?;
        sub_level_present[i] = br.read_bool()?;
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            br.skip_bits(2)?;
        }
    }
    for i in 0..max_sub_layers_minus1 {
        if sub_profile_present[i] {
            br.skip_bits(88)?;
        }
        if sub_level_present[i] {
            br.skip_bits(8)?;
        }
    }

    let _sps_id = br.read_ue()?;
    let chroma_format_idc = br.read_ue()?;
    if chroma_format_idc == 3 {
        let _separate_colour_plane = br.read_bit()?;
    }

    let pic_w = br.read_ue()?;
    let pic_h = br.read_ue()?;

    let (mut crop_l, mut crop_r, mut crop_t, mut crop_b) = (0u32, 0u32, 0u32, 0u32);
    if br.read_bool()? {
        crop_l = br.read_ue()?;
        crop_r = br.read_ue()?;
        crop_t = br.read_ue()?;
        crop_b = br.read_ue()?;
    }

    let bit_depth_luma_minus8 = br.read_ue()?;
    let _bit_depth_chroma_minus8 = br.read_ue()?;

    let sub_w_c = if matches!(chroma_format_idc, 1 | 2) { 2 } else { 1 };
    let sub_h_c = if chroma_format_idc == 1 { 2 } else { 1 };
    let width = pic_w.saturating_sub((crop_l + crop_r) * sub_w_c);
    let height = pic_h.saturating_sub((crop_t + crop_b) * sub_h_c);

    Some(ParsedSpsMeta {
        width: width.max(16),
        height: height.max(16),
        bit_depth: 8u8.saturating_add(bit_depth_luma_minus8 as u8),
        is_interlaced: false,
        profile_idc,
        level_idc,
    })
}
