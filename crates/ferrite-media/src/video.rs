// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::bitreader::{unescape_rbsp, BitReader};
use crate::subtitles::{Cea608Decoder, SubtitleCue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

impl VideoCodec {
    pub fn ffi_id(self) -> u32 {
        match self {
            Self::H264 => 1,
            Self::Hevc => 2,
            Self::Av1 => 3,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Hevc => "HEVC",
            Self::Av1 => "AV1",
        }
    }
}

/// High Dynamic Range (HDR) electro-optical transfer & dynamic metadata format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HdrFormat {
    #[default]
    Sdr,
    /// ITU-R BT.2100 / ARIB STD-B67 Hybrid Log-Gamma (live UHD broadcast IPTV standard)
    Hlg,
    /// SMPTE ST 2084 Perceptual Quantizer (PQ) + BT.2020 (+ optional ST 2086 / CTA-861.3 static metadata)
    Hdr10,
    /// SMPTE ST 2094-40 Dynamic Metadata over PQ (ITU-T T.35 `0xB5 / 0x003C / 0x0001`)
    Hdr10Plus,
    /// Dolby Vision (`dvh1` / `dvhe` / `dav1` / RPU NAL 62 / PMT descriptor `0xB0`)
    DolbyVision,
    /// CUVA 005 / UWA HDR Vivid Dynamic Metadata (ITU-T T.35 `0x26 / 0x0004 / 0x0005`)
    HdrVivid,
    /// ETSI TS 103 433 SL-HDR1 / SL-HDR2 (Technicolor Prime)
    SlHdr,
}

impl HdrFormat {
    pub fn ffi_id(self) -> u32 {
        match self {
            Self::Sdr => 0,
            Self::Hlg => 1,
            Self::Hdr10 => 2,
            Self::Hdr10Plus => 3,
            Self::DolbyVision => 4,
            Self::HdrVivid => 5,
            Self::SlHdr => 6,
        }
    }

    pub fn from_ffi_id(id: u32) -> Self {
        match id {
            1 => Self::Hlg,
            2 => Self::Hdr10,
            3 => Self::Hdr10Plus,
            4 => Self::DolbyVision,
            5 => Self::HdrVivid,
            6 => Self::SlHdr,
            _ => Self::Sdr,
        }
    }

    pub fn is_hdr(self) -> bool {
        !matches!(self, Self::Sdr)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Sdr => "SDR",
            Self::Hlg => "HLG",
            Self::Hdr10 => "HDR10",
            Self::Hdr10Plus => "HDR10+",
            Self::DolbyVision => "Dolby Vision",
            Self::HdrVivid => "HDR Vivid",
            Self::SlHdr => "SL-HDR",
        }
    }
}

/// Compile-time flag controlling active-patent dynamic HDR metadata (`SL-HDR` & `HDR Vivid`).
pub const PATENT_HDR_ENABLED: bool = cfg!(feature = "patent-hdr");

/// Returns `true` only for single-layer Dolby Vision profiles supported by open-source
/// `libdovi` + `libplacebo` tone-mapping pipelines (Profiles `5`, `8`, and AV1 `10`, or unspecified).
/// Dual-layer UHD Blu-ray **Profile 7 FEL/MEL** (and legacy dual-layer `4`/`6`) are explicitly cut
/// and gracefully fall back to the 10-bit `HDR10` base layer.
pub fn is_supported_single_layer_dovi_profile(profile: Option<u8>) -> bool {
    match profile {
        None | Some(5) | Some(8) | Some(10) => true,
        Some(_) => false,
    }
}

/// ISO/IEC 23091-2 (CICP) Video Colorimetry extracted from H.264/HEVC VUI or AV1 `color_config`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoColorimetry {
    /// CICP `colour_primaries` (`1 = BT.709`, `9 = BT.2020`, `12 = Display P3`, `2 = Unspecified`)
    pub color_primaries: u8,
    /// CICP `transfer_characteristics` (`1 = BT.709`, `16 = SMPTE ST 2084 PQ`, `18 = ARIB STD-B67 HLG`)
    pub transfer_characteristics: u8,
    /// CICP `matrix_coefficients` (`1 = BT.709`, `9 = BT.2020 NCL`, `10 = BT.2020 CL`)
    pub matrix_coefficients: u8,
    pub full_range: bool,
}

impl Default for VideoColorimetry {
    fn default() -> Self {
        Self {
            color_primaries: 2,
            transfer_characteristics: 2,
            matrix_coefficients: 2,
            full_range: false,
        }
    }
}

impl VideoColorimetry {
    pub fn is_bt2020(&self) -> bool {
        self.color_primaries == 9 || self.matrix_coefficients == 9 || self.matrix_coefficients == 10
    }
}

/// SMPTE ST 2086 Mastering Display Color Volume & CTA-861.3 Content Light Level static HDR metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HdrStaticMetadata {
    /// Raw 24-byte big-endian SMPTE ST 2086 payload (`kCMFormatDescriptionExtension_MasteringDisplayColorVolume`).
    pub mdcv_24b: Option<[u8; 24]>,
    /// Peak mastering display luminance in `cd/m²` (nits), e.g., `1000` or `4000`.
    pub max_mastering_luminance_nits: u32,
    /// Minimum mastering display luminance in `0.0001 cd/m²` units, e.g., `50` (`0.0050 nits`).
    pub min_mastering_luminance_0_0001_nits: u32,
    /// CTA-861.3 Maximum Content Light Level (`MaxCLL`) in nits.
    pub max_cll: u16,
    /// CTA-861.3 Maximum Frame-Average Light Level (`MaxFALL`) in nits.
    pub max_fall: u16,
}

impl HdrStaticMetadata {
    pub fn is_present(&self) -> bool {
        self.mdcv_24b.is_some() || self.max_cll > 0 || self.max_fall > 0
    }

    /// 4-byte big-endian CTA-861.3 Content Light Level payload (`kCMFormatDescriptionExtension_ContentLightLevelInfo`).
    pub fn cll_4b_be(&self) -> Option<[u8; 4]> {
        if self.max_cll == 0 && self.max_fall == 0 {
            return None;
        }
        Some([
            (self.max_cll >> 8) as u8,
            (self.max_cll & 0xFF) as u8,
            (self.max_fall >> 8) as u8,
            (self.max_fall & 0xFF) as u8,
        ])
    }

    /// Packs a 25-byte little-endian CTA-861.3 Static Metadata Type 0 descriptor
    /// directly consumable by Android `MediaFormat.KEY_HDR_STATIC_INFO`.
    pub fn to_cta861_static_info_25b(&self) -> Option<[u8; 25]> {
        if !self.is_present() {
            return None;
        }
        let mut out = [0u8; 25];
        out[0] = 0x00; // Static Metadata Type 1 (0)

        if let Some(mdcv) = &self.mdcv_24b {
            // SMPTE ST 2086 SEI stores G, B, R primaries & white point in 0.00002 big-endian u16s,
            // which matches CTA-861.3 0.00002 units; swap each u16 to little-endian for Android CTA-861.3!
            for idx in 0..8 {
                let hi = mdcv[idx * 2];
                let lo = mdcv[idx * 2 + 1];
                out[1 + idx * 2] = lo;
                out[1 + idx * 2 + 1] = hi;
            }
            let max_nits = self.max_mastering_luminance_nits.min(65535) as u16;
            out[17..19].copy_from_slice(&max_nits.to_le_bytes());
            let min_0001 = self.min_mastering_luminance_0_0001_nits.min(65535) as u16;
            out[19..21].copy_from_slice(&min_0001.to_le_bytes());
        }

        out[21..23].copy_from_slice(&self.max_cll.to_le_bytes());
        out[23..25].copy_from_slice(&self.max_fall.to_le_bytes());
        Some(out)
    }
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
    pub hdr_format: HdrFormat,
    pub dolby_vision_profile: Option<u8>,
    pub colorimetry: VideoColorimetry,
    pub hdr_static: HdrStaticMetadata,
    /// Parameter sets stripped of Annex-B start codes:
    /// - H.264: `[SPS, PPS]`
    /// - HEVC: `[VPS, SPS, PPS]`
    /// - AV1: `[SequenceHeaderOBU]`
    pub parameter_sets: Vec<Vec<u8>>,
}

impl VideoFormat {
    /// Human-readable HDR & colorimetry badge for Diagnostics HUD and MCP telemetry.
    pub fn hdr_badge(&self) -> String {
        match self.hdr_format {
            HdrFormat::Sdr => {
                if self.bit_depth > 8 {
                    format!("{}-bit SDR", self.bit_depth)
                } else {
                    String::new()
                }
            }
            HdrFormat::DolbyVision => match self.dolby_vision_profile {
                Some(p) => format!("Dolby Vision P{}", p),
                None => "Dolby Vision".to_string(),
            },
            HdrFormat::Hdr10Plus => {
                if self.hdr_static.max_cll > 0 {
                    format!("HDR10+ · {} nits", self.hdr_static.max_cll)
                } else {
                    "HDR10+".to_string()
                }
            }
            HdrFormat::Hdr10 => {
                let nits = if self.hdr_static.max_cll > 0 {
                    self.hdr_static.max_cll as u32
                } else {
                    self.hdr_static.max_mastering_luminance_nits
                };
                if nits > 0 {
                    format!("HDR10 · {} nits", nits)
                } else {
                    "HDR10".to_string()
                }
            }
            HdrFormat::Hlg => "HLG · BT.2100".to_string(),
            HdrFormat::HdrVivid => "HDR Vivid".to_string(),
            HdrFormat::SlHdr => "SL-HDR".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedVideoFrame {
    pub codec: VideoCodec,
    /// 4-byte big-endian length-prefixed AVCC / HVCC payload (or raw OBU payload for AV1).
    pub avcc_hvcc_data: Vec<u8>,
    pub pts_90k: i64,
    pub dts_90k: i64,
    pub is_keyframe: bool,
    /// Set whenever parameter sets or HDR format/metadata initialize or change mid-stream.
    pub new_format: Option<VideoFormat>,
}

pub struct VideoBitstreamNormalizer {
    codec: VideoCodec,
    vps: Option<Vec<u8>>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    av1_seq_obu: Option<Vec<u8>>,
    active_format: Option<VideoFormat>,
    format_dirty: bool,
    has_seen_keyframe: bool,
    /// True after joining an open-GOP HEVC `CRA`/`BLA` keyframe until the first non-RASL picture arrives.
    drop_hevc_rasl: bool,

    // Accumulated container / SEI / OBU HDR signaling & CEA-608 closed captions
    container_dv_profile: Option<u8>,
    unsupported_dv_fel: bool,
    sei_alt_transfer: Option<u8>,
    dynamic_hdr_override: Option<HdrFormat>,
    hdr_static: HdrStaticMetadata,
    last_pts_90k: i64,
    cea608: Cea608Decoder,
    pending_captions: Vec<SubtitleCue>,
}

impl VideoBitstreamNormalizer {
    pub fn new(codec: VideoCodec) -> Self {
        Self {
            codec,
            vps: None,
            sps: None,
            pps: None,
            av1_seq_obu: None,
            active_format: None,
            format_dirty: false,
            has_seen_keyframe: false,
            drop_hevc_rasl: false,
            container_dv_profile: None,
            unsupported_dv_fel: false,
            sei_alt_transfer: None,
            dynamic_hdr_override: None,
            hdr_static: HdrStaticMetadata::default(),
            last_pts_90k: 0,
            cea608: Cea608Decoder::new(),
            pending_captions: Vec::new(),
        }
    }

    pub fn set_dolby_vision_hint(&mut self, profile: Option<u8>) {
        if !is_supported_single_layer_dovi_profile(profile) {
            // Cut dual-layer UHD Blu-ray Profile 7 FEL (and legacy 4/6): keep 10-bit HDR10 base layer only.
            self.unsupported_dv_fel = true;
            self.container_dv_profile = None;
            if self.dynamic_hdr_override == Some(HdrFormat::DolbyVision) {
                self.dynamic_hdr_override = None;
                self.format_dirty = true;
            }
            return;
        }
        self.unsupported_dv_fel = false;
        if self.dynamic_hdr_override != Some(HdrFormat::DolbyVision)
            || (profile.is_some() && self.container_dv_profile != profile)
        {
            if profile.is_some() {
                self.container_dv_profile = profile;
            }
            self.dynamic_hdr_override = Some(HdrFormat::DolbyVision);
            self.format_dirty = true;
        }
    }

    pub fn reset_on_discontinuity(&mut self) {
        self.has_seen_keyframe = false;
        self.drop_hevc_rasl = false;
        self.cea608.reset();
    }

    pub fn current_format(&self) -> Option<&VideoFormat> {
        self.active_format.as_ref()
    }

    pub fn has_cea608_captions(&self) -> bool {
        self.cea608.has_detected_captions()
    }

    pub fn take_captions(&mut self) -> Vec<SubtitleCue> {
        std::mem::take(&mut self.pending_captions)
    }

    /// Normalizes a raw Annex-B (H.264/HEVC) or OBU (AV1) video access unit into a decoder-ready frame.
    pub fn push_annex_b_access_unit(
        &mut self,
        payload: &[u8],
        pts_90k: i64,
        dts_90k: Option<i64>,
    ) -> Option<NormalizedVideoFrame> {
        self.last_pts_90k = pts_90k;
        match self.codec {
            VideoCodec::H264 => {
                let nals = split_annex_b_nals(payload);
                if nals.is_empty() {
                    return None;
                }
                self.normalize_h264(&nals, pts_90k, dts_90k.unwrap_or(pts_90k))
            }
            VideoCodec::Hevc => {
                let nals = split_annex_b_nals(payload);
                if nals.is_empty() {
                    return None;
                }
                self.normalize_hevc(&nals, pts_90k, dts_90k.unwrap_or(pts_90k))
            }
            VideoCodec::Av1 => self.normalize_av1_obus(payload, pts_90k, dts_90k.unwrap_or(pts_90k)),
        }
    }

    fn ingest_sei_rbsp(&mut self, rbsp: &[u8]) -> bool {
        let mut has_recovery_point = false;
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

            if i + payload_size > rbsp.len() {
                break;
            }
            let msg = &rbsp[i..i + payload_size];
            i += payload_size;

            match payload_type {
                4 => {
                    if let Some(dyn_hdr) = classify_itu_t_t35_hdr(msg) {
                        // Dolby Vision takes highest precedence, followed by dynamic HDR10+/Vivid/SL-HDR
                        if self.dynamic_hdr_override != Some(HdrFormat::DolbyVision)
                            && self.dynamic_hdr_override != Some(dyn_hdr)
                        {
                            self.dynamic_hdr_override = Some(dyn_hdr);
                            self.format_dirty = true;
                        }
                    }
                    let cues = self.cea608.push_itu_t_t35(msg, self.last_pts_90k);
                    if !cues.is_empty() {
                        self.pending_captions.extend(cues);
                    }
                }
                6 => {
                    has_recovery_point = true;
                }
                137 if msg.len() >= 24 => {
                    let mut raw = [0u8; 24];
                    raw.copy_from_slice(&msg[..24]);
                    if self.hdr_static.mdcv_24b != Some(raw) {
                        let max_raw = u32::from_be_bytes([raw[16], raw[17], raw[18], raw[19]]);
                        let min_raw = u32::from_be_bytes([raw[20], raw[21], raw[22], raw[23]]);
                        self.hdr_static.mdcv_24b = Some(raw);
                        self.hdr_static.max_mastering_luminance_nits = max_raw / 10_000;
                        self.hdr_static.min_mastering_luminance_0_0001_nits = min_raw;
                        self.format_dirty = true;
                    }
                }
                144 if msg.len() >= 4 => {
                    let cll = u16::from_be_bytes([msg[0], msg[1]]);
                    let fall = u16::from_be_bytes([msg[2], msg[3]]);
                    if (cll > 0 || fall > 0)
                        && (self.hdr_static.max_cll != cll || self.hdr_static.max_fall != fall)
                    {
                        self.hdr_static.max_cll = cll;
                        self.hdr_static.max_fall = fall;
                        self.format_dirty = true;
                    }
                }
                147 if !msg.is_empty() => {
                    let alt_tc = msg[0];
                    if self.sei_alt_transfer != Some(alt_tc) {
                        self.sei_alt_transfer = Some(alt_tc);
                        self.format_dirty = true;
                    }
                }
                _ => {}
            }
        }
        has_recovery_point
    }

    fn resolve_hdr_format(&self, colorimetry: &VideoColorimetry, bit_depth: u8) -> (HdrFormat, VideoColorimetry) {
        let mut effective_color = *colorimetry;
        if let Some(alt_tc) = self.sei_alt_transfer {
            if matches!(alt_tc, 16 | 18) {
                effective_color.transfer_characteristics = alt_tc;
                if effective_color.color_primaries == 2 {
                    effective_color.color_primaries = 9; // BT.2020
                }
            }
        }

        if let Some(dyn_hdr) = self.dynamic_hdr_override {
            if effective_color.color_primaries == 2 {
                effective_color.color_primaries = 9;
            }
            if effective_color.transfer_characteristics == 2 {
                effective_color.transfer_characteristics = 16;
            }
            return (dyn_hdr, effective_color);
        }

        let hdr = match effective_color.transfer_characteristics {
            18 => HdrFormat::Hlg,
            16 => HdrFormat::Hdr10,
            _ if self.hdr_static.is_present() => {
                effective_color.transfer_characteristics = 16;
                if effective_color.color_primaries == 2 {
                    effective_color.color_primaries = 9;
                }
                HdrFormat::Hdr10
            }
            _ if bit_depth >= 10 && effective_color.is_bt2020() => {
                // DVB 10-bit BT.2020 streams without explicit PQ transfer default to HLG (BT.2100)
                HdrFormat::Hlg
            }
            _ => HdrFormat::Sdr,
        };

        (hdr, effective_color)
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
                9 | 12 => {}
                6 => {
                    if nal.len() >= 3 {
                        let rbsp = unescape_rbsp(&nal[1..], 512);
                        if self.ingest_sei_rbsp(&rbsp) {
                            has_recovery_point_sei = true;
                        }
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

        let (Some(sps), Some(pps)) = (self.sps.clone(), self.pps.clone()) else {
            return None;
        };

        let is_keyframe = is_idr || has_recovery_point_sei || has_i_slice;
        if !self.has_seen_keyframe {
            if !is_keyframe {
                return None;
            }
            self.has_seen_keyframe = true;
        }

        let new_format = if self.format_dirty || self.active_format.is_none() {
            self.format_dirty = false;
            let parsed = parse_h264_sps(&sps).unwrap_or(ParsedSpsMeta {
                width: 1920,
                height: 1080,
                bit_depth: 8,
                is_interlaced: false,
                profile_idc: sps.get(1).copied().unwrap_or(100),
                level_idc: sps.get(3).copied().unwrap_or(40),
                colorimetry: VideoColorimetry::default(),
            });
            let (hdr_format, colorimetry) =
                self.resolve_hdr_format(&parsed.colorimetry, parsed.bit_depth);
            let fmt = VideoFormat {
                codec: VideoCodec::H264,
                width: parsed.width,
                height: parsed.height,
                bit_depth: parsed.bit_depth,
                is_interlaced: parsed.is_interlaced,
                profile_idc: parsed.profile_idc,
                level_idc: parsed.level_idc,
                hdr_format,
                dolby_vision_profile: self.container_dv_profile,
                colorimetry,
                hdr_static: self.hdr_static,
                parameter_sets: vec![sps, pps],
            };
            if self.active_format.as_ref() != Some(&fmt) {
                self.active_format = Some(fmt.clone());
                Some(fmt)
            } else {
                None
            }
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
                35 | 38 => {}
                16..=23 => {
                    is_irap = true;
                    if matches!(nal_type, 16..=18 | 21) {
                        is_cra_or_bla = true;
                    }
                    has_vcl = true;
                    sample_nals.push(nal);
                }
                8 | 9 => {
                    is_rasl = true;
                    has_vcl = true;
                    sample_nals.push(nal);
                }
                0..=7 | 10..=15 | 24..=31 => {
                    has_vcl = true;
                    sample_nals.push(nal);
                }
                39 | 40 => {
                    // Prefix / Suffix SEI: extract HDR10 MDCV/CLL, HLG ATC (147), HDR10+/Vivid/SL-HDR (T.35)
                    let rbsp = unescape_rbsp(&nal[2..], 1024);
                    let _ = self.ingest_sei_rbsp(&rbsp);
                    sample_nals.push(nal);
                }
                62 => {
                    // Single-layer Dolby Vision RPU (`UNSPEC62`): preserve only for P5/P8/P10.
                    // Dual-layer Profile 7 FEL falls back cleanly to its 10-bit HDR10 base layer.
                    if !self.unsupported_dv_fel
                        && is_supported_single_layer_dovi_profile(self.container_dv_profile)
                    {
                        if self.dynamic_hdr_override != Some(HdrFormat::DolbyVision) {
                            self.dynamic_hdr_override = Some(HdrFormat::DolbyVision);
                            self.format_dirty = true;
                        }
                        sample_nals.push(nal);
                    }
                }
                63 => {
                    // Cut Dolby Vision Profile 7 FEL / Enhancement Layer (`UNSPEC63`):
                    // dual-layer 12-bit reconstruction requires proprietary Dolby logic.
                }
                _ => {}
            }
        }

        if !has_vcl || sample_nals.is_empty() {
            return None;
        }

        let (Some(vps), Some(sps), Some(pps)) =
            (self.vps.clone(), self.sps.clone(), self.pps.clone())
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
            let parsed = parse_hevc_sps(&sps).unwrap_or(ParsedSpsMeta {
                width: 3840,
                height: 2160,
                bit_depth: 10,
                is_interlaced: false,
                profile_idc: 2,
                level_idc: 150,
                colorimetry: VideoColorimetry::default(),
            });
            let (hdr_format, colorimetry) =
                self.resolve_hdr_format(&parsed.colorimetry, parsed.bit_depth);
            let fmt = VideoFormat {
                codec: VideoCodec::Hevc,
                width: parsed.width,
                height: parsed.height,
                bit_depth: parsed.bit_depth,
                is_interlaced: parsed.is_interlaced,
                profile_idc: parsed.profile_idc,
                level_idc: parsed.level_idc,
                hdr_format,
                dolby_vision_profile: self.container_dv_profile,
                colorimetry,
                hdr_static: self.hdr_static,
                parameter_sets: vec![vps, sps, pps],
            };
            if self.active_format.as_ref() != Some(&fmt) {
                self.active_format = Some(fmt.clone());
                Some(fmt)
            } else {
                None
            }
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

    fn normalize_av1_obus(
        &mut self,
        data: &[u8],
        pts_90k: i64,
        dts_90k: i64,
    ) -> Option<NormalizedVideoFrame> {
        if data.is_empty() {
            return None;
        }
        let mut cursor = 0usize;
        let mut is_keyframe = false;
        let mut has_frame = false;

        while cursor < data.len() {
            let hdr_byte = data[cursor];
            let obu_type = (hdr_byte >> 3) & 0x0F;
            let ext_flag = (hdr_byte & 0x04) != 0;
            let has_size = (hdr_byte & 0x02) != 0;
            let hdr_len = 1 + usize::from(ext_flag);
            if cursor + hdr_len > data.len() {
                break;
            }

            let (payload_len, size_bytes) = if has_size {
                let Some((val, used)) = read_leb128(&data[cursor + hdr_len..]) else {
                    break;
                };
                let Ok(len) = usize::try_from(val) else {
                    break;
                };
                (len, used)
            } else {
                (data.len() - (cursor + hdr_len), 0)
            };

            let payload_start = cursor + hdr_len + size_bytes;
            let obu_end = payload_start.saturating_add(payload_len);
            if obu_end > data.len() {
                break;
            }
            let obu_full = &data[cursor..obu_end];
            let obu_payload = &data[payload_start..obu_end];

            match obu_type {
                1 => {
                    // OBU_SEQUENCE_HEADER
                    if self.av1_seq_obu.as_deref() != Some(obu_full) {
                        self.av1_seq_obu = Some(obu_full.to_vec());
                        self.format_dirty = true;
                    }
                    is_keyframe = true;
                }
                5 => {
                    // OBU_METADATA (HDR CLL = 1, HDR MDCV = 2, ITU-T T.35 = 4)
                    self.ingest_av1_metadata_obu(obu_payload);
                }
                3 | 6 => {
                    // OBU_FRAME_HEADER (3) or OBU_FRAME (6)
                    has_frame = true;
                    if let Some(&first_b) = obu_payload.first() {
                        let show_existing = (first_b & 0x80) != 0;
                        let frame_type = (first_b >> 5) & 0x03; // 0 == KEY_FRAME
                        if !show_existing && frame_type == 0 {
                            is_keyframe = true;
                        }
                    }
                }
                _ => {}
            }

            cursor = obu_end;
        }

        if !has_frame {
            return None;
        }
        let seq_obu = self.av1_seq_obu.clone()?;

        if !self.has_seen_keyframe {
            if !is_keyframe {
                return None;
            }
            self.has_seen_keyframe = true;
        }

        let new_format = if self.format_dirty || self.active_format.is_none() {
            self.format_dirty = false;
            let parsed = parse_av1_sequence_header_obu(&seq_obu).unwrap_or(ParsedSpsMeta {
                width: 3840,
                height: 2160,
                bit_depth: 10,
                is_interlaced: false,
                profile_idc: 0,
                level_idc: 13,
                colorimetry: VideoColorimetry::default(),
            });
            let (hdr_format, colorimetry) =
                self.resolve_hdr_format(&parsed.colorimetry, parsed.bit_depth);
            let fmt = VideoFormat {
                codec: VideoCodec::Av1,
                width: parsed.width,
                height: parsed.height,
                bit_depth: parsed.bit_depth,
                is_interlaced: false,
                profile_idc: parsed.profile_idc,
                level_idc: parsed.level_idc,
                hdr_format,
                dolby_vision_profile: self.container_dv_profile,
                colorimetry,
                hdr_static: self.hdr_static,
                parameter_sets: vec![seq_obu],
            };
            if self.active_format.as_ref() != Some(&fmt) {
                self.active_format = Some(fmt.clone());
                Some(fmt)
            } else {
                None
            }
        } else {
            None
        };

        Some(NormalizedVideoFrame {
            codec: VideoCodec::Av1,
            avcc_hvcc_data: data.to_vec(),
            pts_90k,
            dts_90k,
            is_keyframe,
            new_format,
        })
    }

    fn ingest_av1_metadata_obu(&mut self, payload: &[u8]) {
        let Some((meta_type, used)) = read_leb128(payload) else {
            return;
        };
        let body = &payload[used..];
        match meta_type {
            1 if body.len() >= 4 => {
                // METADATA_TYPE_HDR_CLL
                let cll = u16::from_be_bytes([body[0], body[1]]);
                let fall = u16::from_be_bytes([body[2], body[3]]);
                if self.hdr_static.max_cll != cll || self.hdr_static.max_fall != fall {
                    self.hdr_static.max_cll = cll;
                    self.hdr_static.max_fall = fall;
                    self.format_dirty = true;
                }
            }
            2 if body.len() >= 24 => {
                // METADATA_TYPE_HDR_MDCV (AOM AV1 uses 0.16 chromaticity -> normalize to ST 2086 0.00002 units)
                let mut raw = [0u8; 24];
                for i in 0..8 {
                    let q16 = u16::from_be_bytes([body[i * 2], body[i * 2 + 1]]) as u32;
                    let st2086 = ((q16 * 50_000 + 32_768) >> 16).min(50_000) as u16;
                    raw[i * 2..i * 2 + 2].copy_from_slice(&st2086.to_be_bytes());
                }
                // AV1 luminance_max is 24.8 fixed point nits, luminance_min is 18.14 fixed point nits
                let max_24_8 = u32::from_be_bytes([body[16], body[17], body[18], body[19]]);
                let min_18_14 = u32::from_be_bytes([body[20], body[21], body[22], body[23]]);
                let max_nits = max_24_8 >> 8;
                let max_0001 = max_nits.saturating_mul(10_000);
                let min_0001 = ((u64::from(min_18_14) * 10_000) >> 14) as u32;
                raw[16..20].copy_from_slice(&max_0001.to_be_bytes());
                raw[20..24].copy_from_slice(&min_0001.to_be_bytes());

                self.hdr_static.mdcv_24b = Some(raw);
                self.hdr_static.max_mastering_luminance_nits = max_nits;
                self.hdr_static.min_mastering_luminance_0_0001_nits = min_0001;
                self.format_dirty = true;
            }
            4 => {
                // METADATA_TYPE_ITUT_T35
                if let Some(dyn_hdr) = classify_itu_t_t35_hdr(body) {
                    if self.dynamic_hdr_override != Some(HdrFormat::DolbyVision)
                        && self.dynamic_hdr_override != Some(dyn_hdr)
                    {
                        self.dynamic_hdr_override = Some(dyn_hdr);
                        self.format_dirty = true;
                    }
                }
                let cues = self.cea608.push_itu_t_t35(body, self.last_pts_90k);
                if !cues.is_empty() {
                    self.pending_captions.extend(cues);
                }
            }
            _ => {}
        }
    }
}

/// Classifies ITU-T T.35 dynamic HDR metadata payloads (SEI payloadType 4 / AV1 Metadata OBU 4):
/// - `HDR10+` (SMPTE ST 2094-40): country `0xB5` (USA), provider `0x003C`, oriented `0x0001`, app_id `4`
/// - `Dolby Vision` (`dav1` / T.35 RPU): country `0xB5`, provider `0x003B` (Dolby Laboratories)
/// - `HDR Vivid` (CUVA 005): country `0x26` (China), provider `0x0004`, oriented `0x0005` / `0x0006`
/// - `SL-HDR` (ETSI TS 103 433): country `0xB5` or `0x26`, provider `0x003A` (Philips/Technicolor)
pub fn classify_itu_t_t35_hdr(msg: &[u8]) -> Option<HdrFormat> {
    if msg.len() < 4 {
        return None;
    }
    let (country, rest) = if msg[0] == 0xFF {
        if msg.len() < 5 {
            return None;
        }
        (msg[1], &msg[2..])
    } else {
        (msg[0], &msg[1..])
    };
    if rest.len() < 2 {
        return None;
    }
    let provider = u16::from_be_bytes([rest[0], rest[1]]);
    match (country, provider) {
        (0xB5, 0x003C) => {
            if rest.len() >= 4 && u16::from_be_bytes([rest[2], rest[3]]) == 0x0001 {
                if rest.len() == 4 || rest[4] == 0x04 {
                    return Some(HdrFormat::Hdr10Plus);
                }
            }
            None
        }
        (0xB5, 0x003B) => Some(HdrFormat::DolbyVision),
        #[cfg(feature = "patent-hdr")]
        (0x26, 0x0004) => {
            if rest.len() >= 4 && matches!(u16::from_be_bytes([rest[2], rest[3]]), 0x0005 | 0x0006)
            {
                return Some(HdrFormat::HdrVivid);
            }
            None
        }
        #[cfg(feature = "patent-hdr")]
        (0xB5 | 0x26, 0x003A) => Some(HdrFormat::SlHdr),
        _ => None,
    }
}

fn read_leb128(buf: &[u8]) -> Option<(u64, usize)> {
    let mut val = 0u64;
    for i in 0..8.min(buf.len()) {
        let b = buf[i];
        val |= u64::from(b & 0x7F) << (i * 7);
        if (b & 0x80) == 0 {
            return Some((val, i + 1));
        }
    }
    None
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

/// Splits an Annex-B byte buffer into raw NAL unit slices (start codes and trailing zero padding stripped)
/// using SIMD `memchr::memmem` scanning.
pub fn split_annex_b_nals(buf: &[u8]) -> Vec<&[u8]> {
    let mut nals = Vec::new();
    let finder = memchr::memmem::Finder::new(b"\x00\x00\x01");
    let mut cur_nal_start: Option<usize> = None;

    for pos in finder.find_iter(buf) {
        if let Some(start) = cur_nal_start {
            // Trimming trailing zeros handles both 3-byte (`00 00 01`) and 4-byte (`00 00 00 01`)
            // start codes as well as trailing zero padding between NAL units.
            let mut end = pos;
            while end > start && buf[end - 1] == 0 {
                end -= 1;
            }
            if end > start {
                nals.push(&buf[start..end]);
            }
        }
        cur_nal_start = Some(pos + 3);
    }

    if let Some(start) = cur_nal_start {
        let mut end = buf.len();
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
    pub(crate) colorimetry: VideoColorimetry,
}

fn parse_common_vui_colorimetry(br: &mut BitReader<'_>) -> Option<VideoColorimetry> {
    let mut col = VideoColorimetry::default();
    if br.read_bool()? {
        // aspect_ratio_info_present_flag
        let ar_idc = br.read_bits(8)?;
        if ar_idc == 255 {
            br.skip_bits(32)?;
        }
    }
    if br.read_bool()? {
        // overscan_info_present_flag
        br.skip_bits(1)?;
    }
    if br.read_bool()? {
        // video_signal_type_present_flag
        let _video_format = br.read_bits(3)?;
        col.full_range = br.read_bool()?;
        if br.read_bool()? {
            // colour_description_present_flag
            col.color_primaries = br.read_bits(8)? as u8;
            col.transfer_characteristics = br.read_bits(8)? as u8;
            col.matrix_coefficients = br.read_bits(8)? as u8;
        }
    }
    Some(col)
}

pub(crate) fn parse_h264_sps(nal: &[u8]) -> Option<ParsedSpsMeta> {
    if nal.len() < 4 || (nal[0] & 0x1F) != 7 {
        return None;
    }
    let rbsp = unescape_rbsp(&nal[1..], 512);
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

    let colorimetry = if br.read_bool().unwrap_or(false) {
        parse_common_vui_colorimetry(&mut br).unwrap_or_default()
    } else {
        VideoColorimetry::default()
    };

    let frame_mbs_mult = if frame_mbs_only_flag { 1u32 } else { 2u32 };
    let raw_w = pic_width_in_mbs_minus1.checked_add(1)?.checked_mul(16)?;
    let raw_h = pic_height_in_map_units_minus1
        .checked_add(1)?
        .checked_mul(16)?
        .checked_mul(frame_mbs_mult)?;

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

    let crop_w = crop_left.saturating_add(crop_right).saturating_mul(crop_unit_x);
    let crop_h = crop_top.saturating_add(crop_bottom).saturating_mul(crop_unit_y);
    let width = raw_w.saturating_sub(crop_w);
    let height = raw_h.saturating_sub(crop_h);

    Some(ParsedSpsMeta {
        width: width.max(16),
        height: height.max(16),
        bit_depth,
        is_interlaced: !frame_mbs_only_flag,
        profile_idc,
        level_idc,
        colorimetry,
    })
}

fn skip_h264_scaling_list(br: &mut BitReader<'_>, size: usize) -> Option<()> {
    let mut last_scale = 8i32;
    let mut next_scale = 8i32;
    for _ in 0..size {
        if next_scale != 0 {
            let delta = br.read_se()?;
            next_scale = last_scale.wrapping_add(delta).rem_euclid(256);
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
    first_mb == 0 && (slice_type == 2 || slice_type == 7)
}

pub(crate) fn parse_hevc_sps(nal: &[u8]) -> Option<ParsedSpsMeta> {
    if nal.len() < 12 || ((nal[0] >> 1) & 0x3F) != 33 {
        return None;
    }
    let rbsp = unescape_rbsp(&nal[2..], 1024);
    let mut br = BitReader::new(&rbsp);

    let _vps_id = br.read_bits(4)?;
    let max_sub_layers_minus1 = br.read_bits(3)? as usize;
    let _temporal_id_nesting = br.read_bit()?;

    let _profile_space = br.read_bits(2)?;
    let _tier_flag = br.read_bit()?;
    let profile_idc = br.read_bits(5)? as u8;
    let _compat_flags = br.read_bits(32)?;
    br.skip_bits(48)?;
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
    let width = pic_w.saturating_sub(crop_l.saturating_add(crop_r).saturating_mul(sub_w_c));
    let height = pic_h.saturating_sub(crop_t.saturating_add(crop_b).saturating_mul(sub_h_c));

    let (colorimetry, is_interlaced) =
        parse_hevc_sps_tail_vui(&mut br, max_sub_layers_minus1).unwrap_or_default();

    Some(ParsedSpsMeta {
        width: width.max(16),
        height: height.max(16),
        bit_depth: 8u8.saturating_add(bit_depth_luma_minus8 as u8),
        is_interlaced,
        profile_idc,
        level_idc,
        colorimetry,
    })
}

fn parse_hevc_sps_tail_vui(
    br: &mut BitReader<'_>,
    max_sub_layers_minus1: usize,
) -> Option<(VideoColorimetry, bool)> {
    let log2_max_poc_lsb_minus4 = br.read_ue()?;
    let log2_max_poc_lsb = log2_max_poc_lsb_minus4.saturating_add(4).min(16) as usize;

    let sub_layer_ordering_present = br.read_bool()?;
    let start_i = if sub_layer_ordering_present {
        0
    } else {
        max_sub_layers_minus1
    };
    for _ in start_i..=max_sub_layers_minus1 {
        let _ = br.read_ue()?;
        let _ = br.read_ue()?;
        let _ = br.read_ue()?;
    }

    // CB / TB / transform hierarchy sizes (6 ue(v) fields)
    for _ in 0..6 {
        let _ = br.read_ue()?;
    }

    if br.read_bool()? {
        // scaling_list_enabled_flag
        if br.read_bool()? {
            // sps_scaling_list_data_present_flag
            skip_hevc_scaling_list_data(br)?;
        }
    }

    let _amp = br.read_bit()?;
    let _sao = br.read_bit()?;
    if br.read_bool()? {
        // pcm_enabled_flag
        br.skip_bits(8)?;
        let _ = br.read_ue()?;
        let _ = br.read_ue()?;
        let _ = br.read_bit()?;
    }

    let num_st_rps = br.read_ue()? as usize;
    if num_st_rps > 64 {
        return None;
    }
    let mut num_delta_pocs = [0u32; 65];
    for rps_idx in 0..num_st_rps {
        let inter_pred = if rps_idx != 0 {
            br.read_bool()?
        } else {
            false
        };
        if inter_pred {
            let _delta_rps_sign = br.read_bit()?;
            let _abs_delta_rps_minus1 = br.read_ue()?;
            let prev_pocs = num_delta_pocs[rps_idx - 1];
            let mut next_count = 0u32;
            for _ in 0..=prev_pocs {
                let used = br.read_bool()?;
                let use_delta = if !used { br.read_bool()? } else { true };
                if use_delta {
                    next_count += 1;
                }
            }
            num_delta_pocs[rps_idx] = next_count;
        } else {
            let num_neg = br.read_ue()?;
            let num_pos = br.read_ue()?;
            let total = num_neg.saturating_add(num_pos);
            if total > 32 {
                return None;
            }
            for _ in 0..num_neg {
                let _ = br.read_ue()?;
                let _ = br.read_bit()?;
            }
            for _ in 0..num_pos {
                let _ = br.read_ue()?;
                let _ = br.read_bit()?;
            }
            num_delta_pocs[rps_idx] = total;
        }
    }

    if br.read_bool()? {
        // long_term_ref_pics_present_flag
        let num_lt = br.read_ue()?.min(64);
        for _ in 0..num_lt {
            br.skip_bits(log2_max_poc_lsb)?;
            br.skip_bits(1)?;
        }
    }

    let _temporal_mvp = br.read_bit()?;
    let _strong_intra = br.read_bit()?;

    if !br.read_bool()? {
        return Some((VideoColorimetry::default(), false));
    }

    let col = parse_common_vui_colorimetry(br)?;
    if br.read_bool().unwrap_or(false) {
        // chroma_loc_info_present_flag
        let _ = br.read_ue();
        let _ = br.read_ue();
    }
    let _neutral_chroma = br.read_bit();
    let field_seq_flag = br.read_bool().unwrap_or(false);
    Some((col, field_seq_flag))
}

fn skip_hevc_scaling_list_data(br: &mut BitReader<'_>) -> Option<()> {
    for size_id in 0..4usize {
        let matrices = if size_id == 3 { 2usize } else { 6usize };
        for _ in 0..matrices {
            if !br.read_bool()? {
                let _ = br.read_ue()?;
            } else {
                let coef_num = 64usize.min(1usize << (4 + (size_id << 1)));
                if size_id > 1 {
                    let _ = br.read_se()?;
                }
                for _ in 0..coef_num {
                    let _ = br.read_se()?;
                }
            }
        }
    }
    Some(())
}

/// Parses an AOM AV1 `OBU_SEQUENCE_HEADER` to extract resolution, 8/10/12-bit depth, and CICP colorimetry.
pub(crate) fn parse_av1_sequence_header_obu(obu: &[u8]) -> Option<ParsedSpsMeta> {
    if obu.len() < 4 {
        return None;
    }
    let hdr = obu[0];
    let ext_flag = (hdr & 0x04) != 0;
    let has_size = (hdr & 0x02) != 0;
    let mut start = 1 + usize::from(ext_flag);
    if has_size {
        let (_, used) = read_leb128(&obu[start..])?;
        start += used;
    }
    if start >= obu.len() {
        return None;
    }

    let mut br = BitReader::new(&obu[start..]);
    let seq_profile = br.read_bits(3)? as u8;
    let _still_picture = br.read_bit()?;
    let reduced_still_picture_header = br.read_bool()?;

    let mut level_idc = 13u8;
    if reduced_still_picture_header {
        level_idc = br.read_bits(5)? as u8;
    } else {
        if br.read_bool()? {
            // timing_info_present_flag
            br.skip_bits(64)?;
            if br.read_bool()? {
                let _ = br.read_ue(); // uvlc-like, bail out safely to defaults if timing_info present
                return None;
            }
            if br.read_bool()? {
                // decoder_model_info_present_flag
                br.skip_bits(5 + 32 + 10)?;
            }
        }
        let initial_display_delay_present = br.read_bool()?;
        let op_cnt_minus_1 = br.read_bits(5)? as usize;
        for i in 0..=op_cnt_minus_1 {
            let _idc = br.read_bits(12)?;
            let lvl = br.read_bits(5)? as u8;
            if i == 0 {
                level_idc = lvl;
            }
            if lvl > 7 {
                let _tier = br.read_bit()?;
            }
            if initial_display_delay_present && br.read_bool()? {
                br.skip_bits(4)?;
            }
        }
    }

    let fw_bits = (br.read_bits(4)? as usize) + 1;
    let fh_bits = (br.read_bits(4)? as usize) + 1;
    let width = br.read_bits(fw_bits)? + 1;
    let height = br.read_bits(fh_bits)? + 1;

    if !reduced_still_picture_header && br.read_bool()? {
        // frame_id_numbers_present_flag
        br.skip_bits(7)?;
    }
    let _use_128x128_sb = br.read_bit()?;
    let _enable_filter_intra = br.read_bit()?;
    let _enable_intra_edge_filter = br.read_bit()?;

    if !reduced_still_picture_header {
        br.skip_bits(4)?; // interintra, masked, warped, dual_filter
        let enable_order_hint = br.read_bool()?;
        if enable_order_hint {
            br.skip_bits(2)?;
        }
        let seq_force_screen_content = if br.read_bool()? {
            2
        } else {
            br.read_bit()?
        };
        if seq_force_screen_content > 0 {
            if !br.read_bool()? {
                let _ = br.read_bit()?;
            }
        }
        if enable_order_hint {
            br.skip_bits(3)?;
        }
    }
    br.skip_bits(3)?; // superres, cdef, restoration

    // color_config()
    let high_bitdepth = br.read_bool()?;
    let mut bit_depth = if high_bitdepth { 10u8 } else { 8u8 };
    if seq_profile == 2 && high_bitdepth && br.read_bool()? {
        bit_depth = 12;
    }
    let mono_chrome = if seq_profile != 1 {
        br.read_bool()?
    } else {
        false
    };
    let mut colorimetry = VideoColorimetry::default();
    if br.read_bool()? {
        // color_description_present_flag
        colorimetry.color_primaries = br.read_bits(8)? as u8;
        colorimetry.transfer_characteristics = br.read_bits(8)? as u8;
        colorimetry.matrix_coefficients = br.read_bits(8)? as u8;
    }
    if !mono_chrome {
        if colorimetry.color_primaries == 1
            && colorimetry.transfer_characteristics == 13
            && colorimetry.matrix_coefficients == 0
        {
            colorimetry.full_range = true;
        } else {
            colorimetry.full_range = br.read_bool().unwrap_or(false);
        }
    }

    Some(ParsedSpsMeta {
        width: width.max(16),
        height: height.max(16),
        bit_depth,
        is_interlaced: false,
        profile_idc: seq_profile,
        level_idc,
        colorimetry,
    })
}
