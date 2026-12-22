// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::bitreader::BitReader;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    AacLc,
    Mp2,
    Mp3,
    Ac3,
    Eac3,
    Eac3Atmos,
    HeAacV1,
    HeAacV2,
    Ac4,
    Dts,
    DtsHd,
    Flac,
    Opus,
    Lpcm,
    TrueHd,
    /// MPEG-TS `stream_type == 0x11` LOAS/LATM transport (unwraps to `AacLc`, `HeAacV1`, or `HeAacV2`).
    AacLatm,
}

impl AudioCodec {
    pub fn ffi_id(self) -> u32 {
        match self {
            Self::AacLc | Self::AacLatm => 1,
            Self::Mp2 => 2,
            Self::Mp3 => 3,
            Self::Ac3 => 4,
            Self::Eac3 => 5,
            Self::Eac3Atmos => 6,
            Self::HeAacV1 => 7,
            Self::HeAacV2 => 8,
            Self::Ac4 => 9,
            Self::Dts => 10,
            Self::DtsHd => 11,
            Self::Flac => 12,
            Self::Opus => 13,
            Self::Lpcm => 14,
            Self::TrueHd => 15,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::AacLc | Self::AacLatm => "AAC-LC",
            Self::Mp2 => "MP2",
            Self::Mp3 => "MP3",
            Self::Ac3 => "AC-3",
            Self::Eac3 => "E-AC-3",
            Self::Eac3Atmos => "E-AC-3 (Atmos 5.1/7.1 Bed / Passthrough)",
            Self::HeAacV1 => "HE-AAC v1",
            Self::HeAacV2 => "HE-AAC v2",
            Self::Ac4 => "AC-4 (Bitstream Passthrough Only)",
            Self::Dts => "DTS",
            Self::DtsHd => "DTS-HD MA (Core 7.1 / Passthrough)",
            Self::Flac => "FLAC",
            Self::Opus => "Opus",
            Self::Lpcm => "LPCM",
            Self::TrueHd => "Dolby TrueHD (Core 7.1 / Passthrough)",
        }
    }

    /// Returns `false` for formats with no complete open-source software decoder (`Dolby AC-4`).
    /// `Eac3Atmos`, `DtsHd`, and `TrueHd` return `true` because their 5.1/7.1 bed channels decode
    /// cleanly in software (spatial Atmos / DTS:X height objects require HDMI bitstream passthrough).
    pub fn supports_software_decode(self) -> bool {
        !matches!(self, Self::Ac4)
    }

    /// Returns `true` if raw syncframes can be framed into `IEC 61937` bursts for S/PDIF or HDMI eARC passthrough.
    pub fn supports_iec61937_passthrough(self) -> bool {
        matches!(
            self,
            Self::Ac3 | Self::Eac3 | Self::Eac3Atmos | Self::Ac4 | Self::Dts | Self::DtsHd | Self::TrueHd
        )
    }

    /// Returns `true` when native OS decoders commonly lack built-in decoding and require either
    /// HDMI bitstream passthrough or runtime `FFmpeg` (`libmpv` / `gst-libav`) fallback.
    pub fn requires_ffmpeg_or_passthrough_on_native_os(self) -> bool {
        matches!(self, Self::Ac4 | Self::Dts | Self::DtsHd | Self::TrueHd)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFormat {
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u8,
    pub bit_depth: u8,
    pub samples_per_frame: u32,
    /// Codec-specific configuration cookie:
    /// - `AacLc` / `HeAacV1` / `HeAacV2`: 2..7-byte ISO 14496-3 `AudioSpecificConfig`
    /// - `Ac3`: 3-byte `dac3` payload
    /// - `Eac3` / `Eac3Atmos`: 5..7-byte `dec3` payload (including JOC Atmos extension when Atmos)
    /// - `Ac4`: 3-byte `dac4` short config
    /// - `Flac`: 42-byte `fLaC` + `STREAMINFO` metadata block
    /// - `Opus`: 19-byte `OpusHead` identification header
    /// - `Lpcm`: 4-byte `[bits_per_sample, channels, endian(1=LE,0=BE), flags]`
    /// - `Mp2` / `Mp3` / `Dts` / `DtsHd` / `TrueHd`: empty or out-of-band config
    pub magic_cookie: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedAudioFrame {
    pub codec: AudioCodec,
    /// Clean single syncframe (headerless ES for AAC/HE-AAC, raw Opus packet, signed 16/24-bit LE PCM for LPCM,
    /// or full syncframe for AC-3/E-AC-3/Atmos/AC-4/DTS/DTS-HD/FLAC/MP2/MP3/TrueHD).
    pub data: Vec<u8>,
    pub pts_90k: i64,
    pub sample_count: u32,
    pub new_format: Option<AudioFormat>,
}

const ADTS_SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

const AC3_WORDS_48K: [u16; 19] = [
    64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 640, 768, 896, 1024, 1152, 1280,
];
const AC3_WORDS_44K: [u16; 19] = [
    69, 87, 104, 121, 139, 174, 208, 243, 278, 348, 417, 487, 557, 696, 835, 975, 1114, 1253, 1393,
];
const AC3_WORDS_32K: [u16; 19] = [
    96, 120, 144, 168, 192, 240, 288, 336, 384, 480, 576, 672, 768, 960, 1152, 1344, 1536, 1728,
    1920,
];

const AC3_ACMOD_CHANNELS: [u8; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

const DTS_SAMPLE_RATES: [u32; 16] = [
    0, 8_000, 16_000, 32_000, 0, 0, 11_025, 22_050, 44_100, 0, 0, 12_000, 24_000, 48_000, 96_000,
    192_000,
];

const DTS_AMODE_CHANNELS: [u8; 16] = [1, 2, 2, 2, 2, 3, 3, 4, 4, 5, 6, 6, 6, 7, 8, 8];

#[derive(Debug, Clone)]
struct LatmMuxState {
    codec: AudioCodec,
    sample_rate: u32,
    channels: u8,
    samples_per_frame: u32,
    asc_bytes: Vec<u8>,
    frame_length_type: u8,
}

/// Unified multi-codec broadcast & hi-res audio framer supporting:
/// - `AAC-LC`, `HE-AAC v1 (SBR)`, `HE-AAC v2 (SBR+PS)` over ADTS, Raw ASC, and DVB `LOAS/LATM (0x2B7)`
/// - `Dolby Digital (AC-3)`, `Dolby Digital Plus (E-AC-3)`, `Dolby Atmos (E-AC-3 JOC)`, `Dolby AC-4`, `Dolby TrueHD`
/// - `DTS` & `DTS-HD (HR / Master Audio / DTS:X)`
/// - `FLAC` lossless, `Opus`, `LPCM` (HDMV / broadcast PCM), `MP2`, and `MP3`.
pub struct BroadcastAudioFramer {
    active_format: Option<AudioFormat>,
    latm_state: Option<LatmMuxState>,
    atmos_hint: bool,
}

impl BroadcastAudioFramer {
    pub fn new() -> Self {
        Self {
            active_format: None,
            latm_state: None,
            atmos_hint: false,
        }
    }

    pub fn reset(&mut self) {
        self.active_format = None;
        self.latm_state = None;
        self.atmos_hint = false;
    }

    pub fn set_atmos_hint(&mut self, is_atmos: bool) {
        self.atmos_hint = is_atmos;
    }

    pub fn current_format(&self) -> Option<&AudioFormat> {
        self.active_format.as_ref()
    }

    /// Configures AAC / HE-AAC v1 / HE-AAC v2 directly from an out-of-band ISO 14496-3 `AudioSpecificConfig`.
    pub fn configure_aac_from_asc(&mut self, asc: &[u8]) -> Option<AudioFormat> {
        let parsed = parse_audio_specific_config(asc)?;
        let fmt = AudioFormat {
            codec: parsed.codec,
            sample_rate: parsed.sample_rate,
            channels: parsed.channels,
            bit_depth: 16,
            samples_per_frame: parsed.samples_per_frame,
            magic_cookie: asc.to_vec(),
        };
        self.update_format_if_changed(fmt)
    }

    /// Configures FLAC / Opus / AC-4 / E-AC-3 directly from an Enhanced FLV sequence header.
    pub fn configure_out_of_band_cookie(
        &mut self,
        codec: AudioCodec,
        cookie: &[u8],
    ) -> Option<AudioFormat> {
        match codec {
            AudioCodec::AacLc | AudioCodec::HeAacV1 | AudioCodec::HeAacV2 => {
                self.configure_aac_from_asc(cookie)
            }
            AudioCodec::Opus => {
                let channels = cookie.get(9).copied().filter(|&c| c > 0).unwrap_or(2);
                let magic = if cookie.len() >= 19 && &cookie[..8] == b"OpusHead" {
                    cookie.to_vec()
                } else {
                    build_opus_head_cookie(channels, 48_000)
                };
                self.update_format_if_changed(AudioFormat {
                    codec: AudioCodec::Opus,
                    sample_rate: 48_000,
                    channels,
                    bit_depth: 16,
                    samples_per_frame: 960,
                    magic_cookie: magic,
                })
            }
            AudioCodec::Flac => {
                // Parse fLaC + STREAMINFO if present
                let (sr, ch, bd, spf) = parse_flac_streaminfo_meta(cookie).unwrap_or((48_000, 2, 16, 4096));
                let magic = if cookie.starts_with(b"fLaC") {
                    cookie.to_vec()
                } else if cookie.len() >= 34 {
                    let mut m = Vec::with_capacity(8 + cookie.len());
                    m.extend_from_slice(b"fLaC\x80\x00\x00\x22");
                    m.extend_from_slice(&cookie[..34]);
                    m
                } else {
                    build_flac_streaminfo_cookie(sr, ch, bd, spf as u16)
                };
                self.update_format_if_changed(AudioFormat {
                    codec: AudioCodec::Flac,
                    sample_rate: sr,
                    channels: ch,
                    bit_depth: bd,
                    samples_per_frame: spf,
                    magic_cookie: magic,
                })
            }
            _ => None,
        }
    }

    /// Wraps a raw headerless AAC / HE-AAC frame using the active ASC format.
    pub fn push_raw_aac_frame(
        &mut self,
        raw_aac: &[u8],
        pts_90k: i64,
        pending_fmt: Option<AudioFormat>,
    ) -> Option<NormalizedAudioFrame> {
        if raw_aac.is_empty() {
            return None;
        }
        let active = self.active_format.as_ref()?;
        Some(NormalizedAudioFrame {
            codec: active.codec,
            data: raw_aac.to_vec(),
            pts_90k,
            sample_count: active.samples_per_frame,
            new_format: pending_fmt,
        })
    }

    /// Wraps a single raw RFC 6716 Opus packet (e.g. from Enhanced FLV `Opus` coded frame).
    pub fn push_raw_opus_packet(
        &mut self,
        pkt: &[u8],
        pts_90k: i64,
        pending_fmt: Option<AudioFormat>,
    ) -> Option<NormalizedAudioFrame> {
        if pkt.is_empty() {
            return None;
        }
        let (samples, stereo) = parse_opus_toc_samples(pkt);
        let new_fmt = if pending_fmt.is_some() {
            pending_fmt
        } else if self.active_format.as_ref().map(|f| f.codec) != Some(AudioCodec::Opus) {
            let ch = if stereo { 2 } else { 1 };
            self.update_format_if_changed(AudioFormat {
                codec: AudioCodec::Opus,
                sample_rate: 48_000,
                channels: ch,
                bit_depth: 16,
                samples_per_frame: samples,
                magic_cookie: build_opus_head_cookie(ch, 48_000),
            })
        } else {
            None
        };

        Some(NormalizedAudioFrame {
            codec: AudioCodec::Opus,
            data: pkt.to_vec(),
            pts_90k,
            sample_count: samples,
            new_format: new_fmt,
        })
    }

    /// Dispatches a PES audio payload according to its PMT `AudioCodec`.
    pub fn push_pes(
        &mut self,
        codec: AudioCodec,
        buf: &[u8],
        base_pts_90k: i64,
    ) -> Vec<NormalizedAudioFrame> {
        match codec {
            AudioCodec::AacLc | AudioCodec::HeAacV1 | AudioCodec::HeAacV2 => {
                // Auto-detect if broadcaster signaled 0x0F but actually sent 0x2B7 LOAS/LATM
                if buf.len() >= 3 && buf[0] == 0x56 && (buf[1] & 0xE0) == 0xE0 {
                    self.push_latm_loas_pes(buf, base_pts_90k)
                } else {
                    self.push_adts_pes(buf, base_pts_90k)
                }
            }
            AudioCodec::AacLatm => self.push_latm_loas_pes(buf, base_pts_90k),
            AudioCodec::Ac3 | AudioCodec::Eac3 | AudioCodec::Eac3Atmos => {
                if codec == AudioCodec::Eac3Atmos {
                    self.atmos_hint = true;
                }
                self.push_dolby_pes(buf, base_pts_90k)
            }
            AudioCodec::Ac4 => self.push_ac4_pes(buf, base_pts_90k),
            AudioCodec::Dts | AudioCodec::DtsHd => self.push_dts_pes(buf, base_pts_90k),
            AudioCodec::Flac => self.push_flac_pes(buf, base_pts_90k),
            AudioCodec::Opus => self.push_mpegts_opus_pes(buf, base_pts_90k),
            AudioCodec::Lpcm => self.push_hdmv_lpcm_pes(buf, base_pts_90k),
            AudioCodec::TrueHd => self.push_truehd_pes(buf, base_pts_90k),
            AudioCodec::Mp2 | AudioCodec::Mp3 => self.push_mpeg_audio_pes(buf, base_pts_90k),
        }
    }

    pub fn push_adts_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        let mut frames = Vec::new();
        let mut pos = 0usize;
        let mut samples_accum = 0i64;

        while pos + 7 <= buf.len() {
            if buf[pos] != 0xFF || (buf[pos + 1] & 0xF0) != 0xF0 || (buf[pos + 1] & 0x06) != 0x00 {
                pos += 1;
                continue;
            }

            let protection_absent = (buf[pos + 1] & 0x01) != 0;
            let header_len = if protection_absent { 7usize } else { 9usize };

            let profile_minus_1 = (buf[pos + 2] >> 6) & 0x03;
            let audio_object_type = profile_minus_1 + 1;
            let freq_idx = ((buf[pos + 2] >> 2) & 0x0F) as usize;
            let Some(&core_sr) = ADTS_SAMPLE_RATES.get(freq_idx) else {
                pos += 1;
                continue;
            };
            let chan_cfg = ((buf[pos + 2] & 0x01) << 2) | ((buf[pos + 3] >> 6) & 0x03);
            let core_channels = if chan_cfg == 7 { 8 } else { chan_cfg.max(1) };

            let frame_len = (((buf[pos + 3] & 0x03) as usize) << 11)
                | ((buf[pos + 4] as usize) << 3)
                | (((buf[pos + 5] >> 5) & 0x07) as usize);

            if frame_len <= header_len || pos + frame_len > buf.len() {
                break;
            }

            let raw_aac = buf[pos + header_len..pos + frame_len].to_vec();

            // Detect implicit HE-AAC SBR / PS inside ADTS raw_data_block (FIL element id_syn_ele == 6 with EXT_SBR_DATA 13 or EXT_SBR_DATA_CRC 14)
            let (codec, out_sr, out_ch, spf, cookie) =
                if core_sr <= 24_000 && adts_payload_has_sbr_extension(&raw_aac) {
                    let sbr_sr = core_sr * 2;
                    let out_c = if core_channels == 1 { 2 } else { core_channels };
                    let he_codec = if core_channels == 1 {
                        AudioCodec::HeAacV2
                    } else {
                        AudioCodec::HeAacV1
                    };
                    let asc = build_explicit_he_aac_asc(he_codec, core_sr, sbr_sr, chan_cfg);
                    (he_codec, sbr_sr, out_c, 2048u32, asc)
                } else {
                    let asc0 = ((audio_object_type & 0x1F) << 3) | (((freq_idx as u8) >> 1) & 0x07);
                    let asc1 = (((freq_idx as u8) & 0x01) << 7) | ((chan_cfg & 0x0F) << 3);
                    (AudioCodec::AacLc, core_sr, core_channels, 1024u32, vec![asc0, asc1])
                };

            let candidate_fmt = AudioFormat {
                codec,
                sample_rate: out_sr,
                channels: out_ch,
                bit_depth: 16,
                samples_per_frame: spf,
                magic_cookie: cookie,
            };
            let new_format = self.update_format_if_changed(candidate_fmt);
            let pts_offset_90k = (samples_accum * 90_000) / i64::from(out_sr);

            frames.push(NormalizedAudioFrame {
                codec,
                data: raw_aac,
                pts_90k: base_pts_90k + pts_offset_90k,
                sample_count: spf,
                new_format,
            });

            pos += frame_len;
            samples_accum += i64::from(spf);
        }

        frames
    }

    /// Parses ISO/IEC 14496-3 `LOAS / LATM` (`0x2B7` syncword, MPEG-TS `stream_type == 0x11`),
    /// extracting `StreamMuxConfig` (`AAC-LC`, `HE-AAC v1`, `HE-AAC v2`) and unwrapping raw AAC access units.
    pub fn push_latm_loas_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        let mut frames = Vec::new();
        let mut pos = 0usize;
        let mut samples_accum = 0i64;

        while pos + 3 <= buf.len() {
            // 11-bit LOAS syncword 0x2B7: top byte 0x56, top 3 bits of next byte 0xE0
            if buf[pos] != 0x56 || (buf[pos + 1] & 0xE0) != 0xE0 {
                pos += 1;
                continue;
            }
            let mux_len = (((buf[pos + 1] & 0x1F) as usize) << 8) | (buf[pos + 2] as usize);
            let total_len = 3 + mux_len;
            if mux_len == 0 || pos + total_len > buf.len() {
                break;
            }

            let mux_elem = &buf[pos + 3..pos + total_len];
            pos += total_len;

            let mut br = BitReader::new(mux_elem);
            let Some(use_same_mux) = br.read_bool() else {
                continue;
            };
            if !use_same_mux {
                if let Some(state) = parse_latm_stream_mux_config(&mut br) {
                    self.latm_state = Some(state);
                } else {
                    continue;
                }
            }

            let Some(state) = self.latm_state.clone() else {
                continue;
            };
            if state.frame_length_type != 0 {
                continue;
            }

            // PayloadLengthInfo (variable-size 0xFF-escaped slot length)
            let mut slot_len = 0usize;
            let mut valid_len = true;
            loop {
                let Some(b) = br.read_bits(8) else {
                    valid_len = false;
                    break;
                };
                slot_len += b as usize;
                if b != 255 {
                    break;
                }
            }
            if !valid_len || slot_len == 0 || br.bits_remaining() < slot_len * 8 {
                continue;
            }

            let mut raw_au = Vec::with_capacity(slot_len);
            for _ in 0..slot_len {
                if let Some(b) = br.read_bits(8) {
                    raw_au.push(b as u8);
                }
            }
            if raw_au.len() != slot_len {
                continue;
            }

            if state.sample_rate == 0 {
                continue;
            }
            let new_format = self.update_format_if_changed(AudioFormat {
                codec: state.codec,
                sample_rate: state.sample_rate,
                channels: state.channels,
                bit_depth: 16,
                samples_per_frame: state.samples_per_frame,
                magic_cookie: state.asc_bytes,
            });
            let pts_offset_90k =
                samples_accum.saturating_mul(90_000) / i64::from(state.sample_rate);
            frames.push(NormalizedAudioFrame {
                codec: state.codec,
                data: raw_au,
                pts_90k: base_pts_90k.saturating_add(pts_offset_90k),
                sample_count: state.samples_per_frame,
                new_format,
            });
            samples_accum = samples_accum.saturating_add(i64::from(state.samples_per_frame));
        }

        frames
    }

    /// Parses ATSC A/52 `AC-3`, `E-AC-3`, and `Dolby Atmos (E-AC-3 JOC)` (`0x0B77` syncword) frames.
    pub fn push_dolby_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        let mut frames = Vec::new();
        let mut pos = 0usize;
        let mut samples_accum = 0i64;

        while pos + 7 <= buf.len() {
            if buf[pos] != 0x0B || buf[pos + 1] != 0x77 {
                pos += 1;
                continue;
            }

            let bsid = (buf[pos + 5] >> 3) & 0x1F;
            if bsid <= 10 {
                let fscod = (buf[pos + 4] >> 6) & 0x03;
                let frmsizecod = (buf[pos + 4] & 0x3F) as usize;
                if fscod >= 3 || frmsizecod >= 38 {
                    pos += 1;
                    continue;
                }
                let sample_rate = match fscod {
                    0 => 48_000u32,
                    1 => 44_100u32,
                    _ => 32_000u32,
                };
                let words = match fscod {
                    0 => AC3_WORDS_48K[frmsizecod >> 1],
                    1 => AC3_WORDS_44K[frmsizecod >> 1] + (frmsizecod as u16 & 1),
                    _ => AC3_WORDS_32K[frmsizecod >> 1],
                };
                let frame_len = (words as usize) * 2;
                if frame_len < 16 || pos + frame_len > buf.len() {
                    break;
                }

                let acmod = (buf[pos + 6] >> 5) & 0x07;
                let mut bit_off = 3usize;
                if (acmod & 0x01) != 0 && acmod != 0x01 {
                    bit_off += 2;
                }
                if (acmod & 0x04) != 0 {
                    bit_off += 2;
                }
                if acmod == 0x02 {
                    bit_off += 2;
                }
                let lfe_byte = pos + 6 + (bit_off >> 3);
                let lfe_bit = 7 - (bit_off & 7);
                let lfeon = buf.get(lfe_byte).map_or(0u8, |b| (b >> lfe_bit) & 1);
                let channels = AC3_ACMOD_CHANNELS[acmod as usize] + lfeon;

                let bsmod = buf[pos + 5] & 0x07;
                let bit_rate_code = (frmsizecod >> 1) as u8;
                let dac3_val: u32 = ((u32::from(fscod) & 0x03) << 22)
                    | ((u32::from(bsid) & 0x1F) << 17)
                    | ((u32::from(bsmod) & 0x07) << 14)
                    | ((u32::from(acmod) & 0x07) << 11)
                    | ((u32::from(lfeon) & 0x01) << 10)
                    | ((u32::from(bit_rate_code) & 0x1F) << 5);
                let dac3 = vec![
                    ((dac3_val >> 16) & 0xFF) as u8,
                    ((dac3_val >> 8) & 0xFF) as u8,
                    (dac3_val & 0xFF) as u8,
                ];

                let fmt = AudioFormat {
                    codec: AudioCodec::Ac3,
                    sample_rate,
                    channels,
                    bit_depth: 16,
                    samples_per_frame: 1536,
                    magic_cookie: dac3,
                };
                let new_format = self.update_format_if_changed(fmt);
                let pts_offset_90k = (samples_accum * 90_000) / i64::from(sample_rate);

                frames.push(NormalizedAudioFrame {
                    codec: AudioCodec::Ac3,
                    data: buf[pos..pos + frame_len].to_vec(),
                    pts_90k: base_pts_90k + pts_offset_90k,
                    sample_count: 1536,
                    new_format,
                });

                pos += frame_len;
                samples_accum += 1536;
            } else if bsid <= 16 {
                let frmsiz = (((buf[pos + 2] & 0x07) as usize) << 8) | (buf[pos + 3] as usize);
                let frame_len = (frmsiz + 1) * 2;
                if frame_len < 8 || pos + frame_len > buf.len() {
                    break;
                }

                let fscod = (buf[pos + 4] >> 6) & 0x03;
                let (sample_rate, num_blocks, fscod_cookie) = if fscod == 0x03 {
                    let fscod2 = (buf[pos + 4] >> 4) & 0x03;
                    let sr = match fscod2 {
                        0 => 24_000u32,
                        1 => 22_050u32,
                        2 => 16_000u32,
                        _ => {
                            pos += 1;
                            continue;
                        }
                    };
                    (sr, 6u32, 3u8)
                } else {
                    let sr = match fscod {
                        0 => 48_000u32,
                        1 => 44_100u32,
                        _ => 32_000u32,
                    };
                    let numblkscod = (buf[pos + 4] >> 4) & 0x03;
                    let blks = match numblkscod {
                        0 => 1u32,
                        1 => 2u32,
                        2 => 3u32,
                        _ => 6u32,
                    };
                    (sr, blks, fscod)
                };

                let sample_count = num_blocks * 256;
                let acmod = (buf[pos + 4] >> 1) & 0x07;
                let lfeon = buf[pos + 4] & 0x01;
                let channels = AC3_ACMOD_CHANNELS[acmod as usize] + lfeon;

                let syncframe = &buf[pos..pos + frame_len];
                let joc_complexity = detect_eac3_joc_atmos(syncframe).or(if self.atmos_hint {
                    Some(16)
                } else {
                    None
                });
                let codec = if joc_complexity.is_some() {
                    AudioCodec::Eac3Atmos
                } else {
                    AudioCodec::Eac3
                };

                let data_rate_kbps = ((frame_len as u64 * 8 * u64::from(sample_rate))
                    / (u64::from(sample_count) * 1000))
                    .min(0x1FFF) as u16;
                let hdr = data_rate_kbps << 3;
                let sub0 = ((fscod_cookie & 0x03) << 6) | ((bsid & 0x1F) << 1);
                let sub1 = ((acmod & 0x07) << 1) | (lfeon & 0x01);
                // Always emit a 5-byte 5.1/7.1 bed-channel `dec3` cookie for local/software decoders
                // (3D Atmos JOC spatial object rendering is cut from software decode). Raw `syncframe`
                // bytes in `NormalizedAudioFrame::data` stay untouched for IEC 61937 HDMI passthrough.
                let _ = joc_complexity;
                let dec3 = vec![(hdr >> 8) as u8, (hdr & 0xFF) as u8, sub0, sub1 << 4, 0x00];

                let fmt = AudioFormat {
                    codec,
                    sample_rate,
                    channels,
                    bit_depth: 16,
                    samples_per_frame: sample_count,
                    magic_cookie: dec3,
                };
                let new_format = self.update_format_if_changed(fmt);
                let pts_offset_90k = (samples_accum * 90_000) / i64::from(sample_rate);

                frames.push(NormalizedAudioFrame {
                    codec,
                    data: syncframe.to_vec(),
                    pts_90k: base_pts_90k + pts_offset_90k,
                    sample_count,
                    new_format,
                });

                pos += frame_len;
                samples_accum += i64::from(sample_count);
            } else {
                pos += 1;
            }
        }

        frames
    }

    /// Parses ETSI TS 103 190 `Dolby AC-4` (`0xAC40` without CRC / `0xAC41` with 16-bit CRC) syncframes.
    pub fn push_ac4_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        let mut frames = Vec::new();
        let mut pos = 0usize;
        let mut samples_accum = 0i64;

        while pos + 7 <= buf.len() {
            if buf[pos] != 0xAC || !matches!(buf[pos + 1], 0x40 | 0x41) {
                pos += 1;
                continue;
            }
            let has_crc = buf[pos + 1] == 0x41;
            let sz16 = u16::from_be_bytes([buf[pos + 2], buf[pos + 3]]) as usize;
            let (hdr_len, raw_frame_len) = if sz16 == 0xFFFF {
                if pos + 7 > buf.len() {
                    break;
                }
                let sz24 = ((buf[pos + 4] as usize) << 16)
                    | ((buf[pos + 5] as usize) << 8)
                    | (buf[pos + 6] as usize);
                (7usize, sz24)
            } else {
                (4usize, sz16)
            };
            let crc_len = if has_crc { 2usize } else { 0usize };
            let total_len = hdr_len + raw_frame_len + crc_len;
            if raw_frame_len < 4 || pos + total_len > buf.len() {
                break;
            }

            let raw_payload = &buf[pos + hdr_len..pos + hdr_len + raw_frame_len];
            // AC-4 toc: bitstream_version (2b; if 3, +var), sequence_counter (10b), b_wait_frames (1b; if 1, +3b+2b), fs_index (1b: 0=44.1k, 1=48k)
            let sample_rate = parse_ac4_toc_sample_rate(raw_payload).unwrap_or(48_000);
            let sample_count = if sample_rate == 44_100 { 2048 } else { 1920 }; // 25fps/50fps/60fps nominal AC-4 frame
            let dac4 = vec![0x20, if sample_rate == 48_000 { 0xA0 } else { 0x80 }, 0x00];

            let new_format = self.update_format_if_changed(AudioFormat {
                codec: AudioCodec::Ac4,
                sample_rate,
                channels: 6,
                bit_depth: 16,
                samples_per_frame: sample_count,
                magic_cookie: dac4,
            });
            let pts_offset_90k = (samples_accum * 90_000) / i64::from(sample_rate);
            frames.push(NormalizedAudioFrame {
                codec: AudioCodec::Ac4,
                data: buf[pos..pos + total_len].to_vec(),
                pts_90k: base_pts_90k + pts_offset_90k,
                sample_count,
                new_format,
            });

            pos += total_len;
            samples_accum += i64::from(sample_count);
        }
        frames
    }

    /// Parses ETSI TS 102 114 `DTS Coherent Acoustics` (`0x7FFE8001`) and `DTS-HD` (`+ 0x64582025` substream) frames.
    pub fn push_dts_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        let mut frames = Vec::new();
        let mut pos = 0usize;
        let mut samples_accum = 0i64;

        while pos + 15 <= buf.len() {
            if buf[pos..pos + 4] != [0x7F, 0xFE, 0x80, 0x01] {
                pos += 1;
                continue;
            }
            let mut br = BitReader::new(&buf[pos + 4..]);
            let Some(_ftype) = br.read_bit() else { break };
            let Some(_short) = br.read_bits(5) else { break };
            let Some(cpf) = br.read_bool() else { break };
            let Some(nblks) = br.read_bits(7) else { break };
            let Some(fsize_minus1) = br.read_bits(14) else { break };
            let Some(amode) = br.read_bits(6) else { break };
            let Some(sfreq_idx) = br.read_bits(4) else { break };
            let Some(_rate) = br.read_bits(5) else { break };
            let _ = br.skip_bits(10); // mix, dynf, timef, auxf, hdcd, ext_audio_id(3), ext_audio, aspf
            let Some(lff) = br.read_bits(2) else { break };
            let _ = cpf;

            let core_len = (fsize_minus1 as usize) + 1;
            let sample_rate = DTS_SAMPLE_RATES.get(sfreq_idx as usize).copied().unwrap_or(0);
            if core_len < 96 || sample_rate == 0 || pos + core_len > buf.len() {
                if pos + core_len > buf.len() && core_len >= 96 && sample_rate > 0 {
                    break;
                }
                pos += 1;
                continue;
            }

            // Check if an immediate DTS-HD extension substream (`0x64 0x58 0x20 0x25`) follows the core frame!
            let mut total_len = core_len;
            let mut codec = AudioCodec::Dts;
            let hd_pos = pos + core_len;
            if hd_pos + 10 <= buf.len() && buf[hd_pos..hd_pos + 4] == [0x64, 0x58, 0x20, 0x25] {
                let mut hd_br = BitReader::new(&buf[hd_pos + 4..]);
                let _ = hd_br.skip_bits(8 + 2);
                if let Some(blown_up) = hd_br.read_bool() {
                    let len_bits = if blown_up { 20 } else { 16 };
                    let hdr_bits = if blown_up { 12 } else { 8 };
                    let _ = hd_br.skip_bits(hdr_bits);
                    if let Some(ext_minus1) = hd_br.read_bits(len_bits) {
                        let ext_len = ((ext_minus1 as usize) + 1) * if blown_up { 1 } else { 4 };
                        if hd_pos + ext_len <= buf.len() {
                            total_len += ext_len;
                            codec = AudioCodec::DtsHd;
                        }
                    }
                }
            }

            let sample_count = (nblks + 1) * 32;
            let base_ch = DTS_AMODE_CHANNELS.get((amode as usize).min(15)).copied().unwrap_or(6);
            let lfe = u8::from(matches!(lff, 1 | 2));
            let channels = (base_ch + lfe).min(8);

            let new_format = self.update_format_if_changed(AudioFormat {
                codec,
                sample_rate,
                channels,
                bit_depth: if codec == AudioCodec::DtsHd { 24 } else { 16 },
                samples_per_frame: sample_count,
                magic_cookie: Vec::new(),
            });
            let pts_offset_90k = (samples_accum * 90_000) / i64::from(sample_rate);
            frames.push(NormalizedAudioFrame {
                codec,
                data: buf[pos..pos + total_len].to_vec(),
                pts_90k: base_pts_90k + pts_offset_90k,
                sample_count,
                new_format,
            });

            pos += total_len;
            samples_accum += i64::from(sample_count);
        }
        frames
    }

    /// Parses Free Lossless Audio Codec (`FLAC`, `0xFFF8` / `0xFFF9` syncword) frames.
    pub fn push_flac_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        let mut frames = Vec::new();
        let mut pos = 0usize;
        let mut samples_accum = 0i64;

        // Optional leading `fLaC` stream header + metadata blocks
        if buf.starts_with(b"fLaC") {
            let _ = self.configure_out_of_band_cookie(AudioCodec::Flac, buf);
        }

        // Find all valid FLAC frame header offsets (`0xFF`, `0xF8` or `0xF9`, valid header CRC-8!)
        let mut sync_positions: Vec<(usize, u32, u8, u8, u32)> = Vec::new();
        while pos + 6 <= buf.len() {
            if buf[pos] == 0xFF && matches!(buf[pos + 1], 0xF8 | 0xF9) {
                if let Some((sr, ch, bd, block_samples)) = parse_and_verify_flac_frame_header(&buf[pos..])
                {
                    sync_positions.push((pos, sr, ch, bd, block_samples));
                    pos += 6;
                    continue;
                }
            }
            pos += 1;
        }

        for (idx, &(start, sr, ch, bd, block_samples)) in sync_positions.iter().enumerate() {
            let end = sync_positions
                .get(idx + 1)
                .map(|&(next_p, ..)| next_p)
                .unwrap_or(buf.len());
            if end <= start {
                continue;
            }
            let cookie = self
                .active_format
                .as_ref()
                .filter(|f| f.codec == AudioCodec::Flac && !f.magic_cookie.is_empty())
                .map(|f| f.magic_cookie.clone())
                .unwrap_or_else(|| build_flac_streaminfo_cookie(sr, ch, bd, block_samples as u16));

            let new_format = self.update_format_if_changed(AudioFormat {
                codec: AudioCodec::Flac,
                sample_rate: sr,
                channels: ch,
                bit_depth: bd,
                samples_per_frame: block_samples,
                magic_cookie: cookie,
            });
            let pts_offset_90k = (samples_accum * 90_000) / i64::from(sr);
            frames.push(NormalizedAudioFrame {
                codec: AudioCodec::Flac,
                data: buf[start..end].to_vec(),
                pts_90k: base_pts_90k + pts_offset_90k,
                sample_count: block_samples,
                new_format,
            });
            samples_accum += i64::from(block_samples);
        }

        frames
    }

    /// Parses ETSI TS 103 491 `Opus in MPEG-TS` (`0x3FF` `opus_control_header` + raw RFC 6716 Opus payload).
    pub fn push_mpegts_opus_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        let mut frames = Vec::new();
        let mut pos = 0usize;
        let mut samples_accum = 0i64;

        while pos + 3 <= buf.len() {
            // 11-bit control_header_prefix == 0x3FF (`0x7F` + top 3 bits `0xE0`)
            if buf[pos] != 0x7F || (buf[pos + 1] & 0xE0) != 0xE0 {
                pos += 1;
                continue;
            }
            let start_trim_flag = (buf[pos + 1] & 0x10) != 0;
            let end_trim_flag = (buf[pos + 1] & 0x08) != 0;
            let control_ext_flag = (buf[pos + 1] & 0x04) != 0;

            let mut idx = pos + 2;
            let mut payload_size = 0usize;
            while idx < buf.len() {
                let b = buf[idx];
                idx += 1;
                payload_size += b as usize;
                if b != 0xFF {
                    break;
                }
            }
            if start_trim_flag {
                idx += 2;
            }
            if end_trim_flag {
                idx += 2;
            }
            if control_ext_flag && idx < buf.len() {
                let ext_len = buf[idx] as usize;
                idx += 1 + ext_len;
            }
            if payload_size == 0 || idx + payload_size > buf.len() {
                break;
            }

            let opus_pkt = &buf[idx..idx + payload_size];
            let (sample_count, stereo) = parse_opus_toc_samples(opus_pkt);
            let ch = self
                .active_format
                .as_ref()
                .filter(|f| f.codec == AudioCodec::Opus)
                .map(|f| f.channels)
                .unwrap_or(if stereo { 2 } else { 1 });

            let new_format = self.update_format_if_changed(AudioFormat {
                codec: AudioCodec::Opus,
                sample_rate: 48_000,
                channels: ch,
                bit_depth: 16,
                samples_per_frame: sample_count,
                magic_cookie: build_opus_head_cookie(ch, 48_000),
            });
            let pts_offset_90k = (samples_accum * 90_000) / 48_000;
            frames.push(NormalizedAudioFrame {
                codec: AudioCodec::Opus,
                data: opus_pkt.to_vec(),
                pts_90k: base_pts_90k + pts_offset_90k,
                sample_count,
                new_format,
            });

            pos = idx + payload_size;
            samples_accum += i64::from(sample_count);
        }

        frames
    }

    /// Wraps raw signed 16-bit little-endian LPCM samples (e.g. from FLV SoundFormat 0/3).
    pub fn push_raw_lpcm_16le(
        &mut self,
        pcm_16le: &[u8],
        sample_rate: u32,
        channels: u8,
        pts_90k: i64,
    ) -> Option<NormalizedAudioFrame> {
        let ch = channels.max(1);
        let frame_bytes = 2 * usize::from(ch);
        let sample_count = (pcm_16le.len() / frame_bytes) as u32;
        if sample_count == 0 {
            return None;
        }
        let aligned_len = (sample_count as usize) * frame_bytes;
        let new_format = self.update_format_if_changed(AudioFormat {
            codec: AudioCodec::Lpcm,
            sample_rate,
            channels: ch,
            bit_depth: 16,
            samples_per_frame: sample_count,
            magic_cookie: vec![16, ch, 1, 0],
        });
        Some(NormalizedAudioFrame {
            codec: AudioCodec::Lpcm,
            data: pcm_16le[..aligned_len].to_vec(),
            pts_90k,
            sample_count,
            new_format,
        })
    }

    /// Parses HDMV / Blu-ray / M2TS `LPCM` (`stream_type 0x80` / `0x83`, 4-byte LPCM header)
    /// into standard little-endian signed 16-bit PCM frames for zero-decode OS playback.
    pub fn push_hdmv_lpcm_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        if buf.len() <= 4 {
            return Vec::new();
        }
        if buf
            .windows(4)
            .take(24)
            .any(|w| w == [0xF8, 0x72, 0x6F, 0xBA])
        {
            return self.push_truehd_pes(buf, base_pts_90k);
        }
        // 4-byte HDMV LPCM AudioDataHeader: [size_hi, size_lo, ch_idx(4b)|sr_idx(4b), bps_idx(2b)|...]
        let ch_idx = (buf[2] >> 4) & 0x0F;
        let sr_idx = buf[2] & 0x0F;
        let bps_idx = (buf[3] >> 6) & 0x03;

        let channels: u8 = match ch_idx {
            1 => 1,
            3 => 2,
            4 | 5 => 3,
            6 | 7 => 4,
            8 => 5,
            9 => 6,
            10 => 7,
            11 => 8,
            _ => 2,
        };
        let sample_rate: u32 = match sr_idx {
            1 => 48_000,
            4 => 96_000,
            5 => 192_000,
            _ => 48_000,
        };
        let src_bps: u8 = match bps_idx {
            1 => 16,
            2 => 20,
            3 => 24,
            _ => 16,
        };

        let pcm_be = &buf[4..];
        let mut pcm_16le = Vec::new();
        if src_bps == 16 {
            let pairs = pcm_be.len() / 2;
            pcm_16le.reserve(pairs * 2);
            for chunk in pcm_be.chunks_exact(2) {
                pcm_16le.push(chunk[1]);
                pcm_16le.push(chunk[0]);
            }
        } else {
            // 20/24-bit HDMV LPCM stores 3 bytes per sample big-endian -> keep top 16 bits in LE
            let triplets = pcm_be.len() / 3;
            pcm_16le.reserve(triplets * 2);
            for chunk in pcm_be.chunks_exact(3) {
                pcm_16le.push(chunk[1]);
                pcm_16le.push(chunk[0]);
            }
        }
        if pcm_16le.is_empty() {
            return Vec::new();
        }
        let sample_count = (pcm_16le.len() / (2 * usize::from(channels.max(1)))) as u32;
        if sample_count == 0 {
            return Vec::new();
        }

        let new_format = self.update_format_if_changed(AudioFormat {
            codec: AudioCodec::Lpcm,
            sample_rate,
            channels,
            bit_depth: 16,
            samples_per_frame: sample_count,
            magic_cookie: vec![16, channels, 1, 0], // 16-bit, N channels, Little-Endian
        });

        vec![NormalizedAudioFrame {
            codec: AudioCodec::Lpcm,
            data: pcm_16le,
            pts_90k: base_pts_90k,
            sample_count,
            new_format,
        }]
    }

    /// Parses Dolby TrueHD / MLP (`0xF8726FBA` Major Sync) lossless audio access units.
    pub fn push_truehd_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        if buf.len() < 16 {
            return Vec::new();
        }
        let mut sr = self
            .active_format
            .as_ref()
            .filter(|f| f.codec == AudioCodec::TrueHd)
            .map(|f| f.sample_rate)
            .unwrap_or(48_000);
        let mut ch = self
            .active_format
            .as_ref()
            .filter(|f| f.codec == AudioCodec::TrueHd)
            .map(|f| f.channels)
            .unwrap_or(8);

        // Scan for 0xF8 0x72 0x6F 0xBA TrueHD Major Sync word
        for i in 4..buf.len().saturating_sub(8) {
            if buf[i..i + 4] == [0xF8, 0x72, 0x6F, 0xBA] {
                let rate_bits = (buf[i + 4] >> 4) & 0x0F;
                sr = match rate_bits {
                    0 => 48_000,
                    1 => 96_000,
                    2 => 192_000,
                    8 => 44_100,
                    9 => 88_200,
                    10 => 176_400,
                    _ => 48_000,
                };
                ch = 8;
                break;
            }
        }

        let spf = (sr / 1200).max(40);
        let new_format = self.update_format_if_changed(AudioFormat {
            codec: AudioCodec::TrueHd,
            sample_rate: sr,
            channels: ch,
            bit_depth: 24,
            samples_per_frame: spf,
            magic_cookie: Vec::new(),
        });

        vec![NormalizedAudioFrame {
            codec: AudioCodec::TrueHd,
            data: buf.to_vec(),
            pts_90k: base_pts_90k,
            sample_count: spf,
            new_format,
        }]
    }

    /// Parses MPEG-1 / MPEG-2 / MPEG-2.5 Layer II (`MP2`) and Layer III (`MP3`) audio frames.
    pub fn push_mpeg_audio_pes(&mut self, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        const MPEG1_L2_KBPS: [u32; 15] = [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
        ];
        const MPEG1_L3_KBPS: [u32; 15] = [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ];
        const MPEG2_L23_KBPS: [u32; 15] = [
            0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160,
        ];

        let mut frames = Vec::new();
        let mut pos = 0usize;
        let mut samples_accum = 0i64;

        while pos + 4 <= buf.len() {
            if buf[pos] != 0xFF || (buf[pos + 1] & 0xE0) != 0xE0 {
                pos += 1;
                continue;
            }
            let ver_id = (buf[pos + 1] >> 3) & 0x03;
            let layer_id = (buf[pos + 1] >> 1) & 0x03;
            if ver_id == 0x01 || !matches!(layer_id, 0x01 | 0x02) {
                pos += 1;
                continue;
            }

            let codec = if layer_id == 0x02 {
                AudioCodec::Mp2
            } else {
                AudioCodec::Mp3
            };

            let br_idx = ((buf[pos + 2] >> 4) & 0x0F) as usize;
            let sr_idx = ((buf[pos + 2] >> 2) & 0x03) as usize;
            if br_idx == 0 || br_idx >= 15 || sr_idx >= 3 {
                pos += 1;
                continue;
            }

            let base_sr = match sr_idx {
                0 => 44_100u32,
                1 => 48_000u32,
                _ => 32_000u32,
            };
            let sample_rate = match ver_id {
                0x03 => base_sr,
                0x02 => base_sr / 2,
                _ => base_sr / 4,
            };

            let bitrate_kbps = match (ver_id, codec) {
                (0x03, AudioCodec::Mp2) => MPEG1_L2_KBPS[br_idx],
                (0x03, AudioCodec::Mp3) => MPEG1_L3_KBPS[br_idx],
                _ => MPEG2_L23_KBPS[br_idx],
            };
            if bitrate_kbps == 0 {
                pos += 1;
                continue;
            }

            let padding = usize::from((buf[pos + 2] >> 1) & 0x01);
            let (sample_count, coeff) = if ver_id != 0x03 && codec == AudioCodec::Mp3 {
                (576u32, 72_000usize)
            } else {
                (1152u32, 144_000usize)
            };

            let frame_len = (coeff * (bitrate_kbps as usize)) / (sample_rate as usize) + padding;
            if frame_len < 24 || pos + frame_len > buf.len() {
                break;
            }

            let chan_mode = (buf[pos + 3] >> 6) & 0x03;
            let channels = if chan_mode == 0x03 { 1u8 } else { 2u8 };

            let fmt = AudioFormat {
                codec,
                sample_rate,
                channels,
                bit_depth: 16,
                samples_per_frame: sample_count,
                magic_cookie: Vec::new(),
            };
            let new_format = self.update_format_if_changed(fmt);
            let pts_offset_90k = (samples_accum * 90_000) / i64::from(sample_rate);

            frames.push(NormalizedAudioFrame {
                codec,
                data: buf[pos..pos + frame_len].to_vec(),
                pts_90k: base_pts_90k + pts_offset_90k,
                sample_count,
                new_format,
            });

            pos += frame_len;
            samples_accum += i64::from(sample_count);
        }

        frames
    }

    fn update_format_if_changed(&mut self, candidate: AudioFormat) -> Option<AudioFormat> {
        if self.active_format.as_ref() != Some(&candidate) {
            self.active_format = Some(candidate.clone());
            Some(candidate)
        } else {
            None
        }
    }
}

impl Default for BroadcastAudioFramer {
    fn default() -> Self {
        Self::new()
    }
}

pub type AdtsAudioFramer = BroadcastAudioFramer;

// MARK: - Codec Bitstream Parsing Helpers

struct ParsedAsc {
    codec: AudioCodec,
    sample_rate: u32,
    channels: u8,
    samples_per_frame: u32,
}

fn read_asc_aot(br: &mut BitReader<'_>) -> Option<u8> {
    let aot = br.read_bits(5)? as u8;
    if aot == 31 {
        Some(32 + (br.read_bits(6)? as u8))
    } else {
        Some(aot)
    }
}

fn read_asc_freq(br: &mut BitReader<'_>) -> Option<u32> {
    let idx = br.read_bits(4)? as usize;
    if idx == 15 {
        br.read_bits(24).filter(|&hz| hz > 0)
    } else {
        ADTS_SAMPLE_RATES.get(idx).copied()
    }
}

fn parse_audio_specific_config(asc: &[u8]) -> Option<ParsedAsc> {
    if asc.len() < 2 {
        return None;
    }
    let mut br = BitReader::new(asc);
    parse_audio_specific_config_bits(&mut br).map(|(p, _)| p)
}

fn parse_audio_specific_config_bits(br: &mut BitReader<'_>) -> Option<(ParsedAsc, Vec<u8>)> {
    let start_rem = br.bits_remaining();
    let aot = read_asc_aot(br)?;
    let core_sr = read_asc_freq(br)?;
    let chan_cfg = br.read_bits(4)? as u8;
    let base_ch = if chan_cfg == 7 { 8 } else { chan_cfg.max(1) };

    if aot == 5 || aot == 29 {
        let ext_sr = read_asc_freq(br)?;
        let _core_aot = read_asc_aot(br)?;
        let codec = if aot == 29 {
            AudioCodec::HeAacV2
        } else {
            AudioCodec::HeAacV1
        };
        let out_ch = if aot == 29 && base_ch == 1 { 2 } else { base_ch };
        let asc_bytes = build_explicit_he_aac_asc(codec, core_sr, ext_sr, chan_cfg);
        let _ = start_rem;
        return Some((
            ParsedAsc {
                codec,
                sample_rate: ext_sr,
                channels: out_ch,
                samples_per_frame: 2048,
            },
            asc_bytes,
        ));
    }

    // Check for backward-compatible syncExtensionType == 0x2B7 after GASpecificConfig (3 bits: frameLengthFlag, dependsOnCoreCoder=0, extensionFlag=0)
    let mut final_codec = AudioCodec::AacLc;
    let mut final_sr = core_sr;
    let mut final_ch = base_ch;
    let mut final_spf = 1024u32;

    if br.bits_remaining() >= 3 + 16 {
        let _fl = br.read_bit();
        let dep = br.read_bool().unwrap_or(false);
        if dep {
            let _ = br.skip_bits(14);
        }
        let ext_fl = br.read_bool().unwrap_or(false);
        let _ = ext_fl;
        if br.bits_remaining() >= 16 {
            if let Some(sync_ext) = br.read_bits(11) {
                if sync_ext == 0x2B7 {
                    if let Some(ext_aot) = read_asc_aot(br) {
                        if ext_aot == 5 && br.read_bool().unwrap_or(false) {
                            if let Some(sbr_sr) = read_asc_freq(br) {
                                final_codec = AudioCodec::HeAacV1;
                                final_sr = sbr_sr;
                                final_spf = 2048;
                                if br.bits_remaining() >= 12 && br.read_bits(11) == Some(0x548) {
                                    if br.read_bool().unwrap_or(false) {
                                        final_codec = AudioCodec::HeAacV2;
                                        if final_ch == 1 {
                                            final_ch = 2;
                                        }
                                    }
                                }
                            }
                        } else if ext_aot == 29 && br.read_bool().unwrap_or(false) {
                            if let Some(sbr_sr) = read_asc_freq(br) {
                                final_codec = AudioCodec::HeAacV2;
                                final_sr = sbr_sr;
                                final_spf = 2048;
                                if final_ch == 1 {
                                    final_ch = 2;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let asc_bytes = if matches!(final_codec, AudioCodec::HeAacV1 | AudioCodec::HeAacV2) {
        build_explicit_he_aac_asc(final_codec, core_sr, final_sr, chan_cfg)
    } else {
        let f_idx = ADTS_SAMPLE_RATES
            .iter()
            .position(|&r| r == core_sr)
            .unwrap_or(3) as u8;
        let asc0 = ((2u8 & 0x1F) << 3) | ((f_idx >> 1) & 0x07);
        let asc1 = ((f_idx & 0x01) << 7) | ((chan_cfg & 0x0F) << 3);
        vec![asc0, asc1]
    };

    Some((
        ParsedAsc {
            codec: final_codec,
            sample_rate: final_sr,
            channels: final_ch,
            samples_per_frame: final_spf,
        },
        asc_bytes,
    ))
}

fn build_explicit_he_aac_asc(
    codec: AudioCodec,
    core_sr: u32,
    ext_sr: u32,
    chan_cfg: u8,
) -> Vec<u8> {
    let aot: u8 = if codec == AudioCodec::HeAacV2 { 29 } else { 5 };
    let core_idx = ADTS_SAMPLE_RATES
        .iter()
        .position(|&r| r == core_sr)
        .unwrap_or(6) as u8;
    let ext_idx = ADTS_SAMPLE_RATES
        .iter()
        .position(|&r| r == ext_sr)
        .unwrap_or(3) as u8;

    // Bit pack: aot(5) | core_idx(4) | chan_cfg(4) | ext_idx(4) | core_aot=2(5) | GASpecificConfig(3=0) -> 25 bits (4 bytes)
    let bits: u32 = ((u32::from(aot) & 0x1F) << 27)
        | ((u32::from(core_idx) & 0x0F) << 23)
        | ((u32::from(chan_cfg) & 0x0F) << 19)
        | ((u32::from(ext_idx) & 0x0F) << 15)
        | (2u32 << 10);
    bits.to_be_bytes().to_vec()
}

fn adts_payload_has_sbr_extension(raw_aac: &[u8]) -> bool {
    // Check if first or second syntactic element is or leads cleanly to a FIL (id_syn_ele == 6) carrying EXT_SBR_DATA (13 or 14)
    if raw_aac.len() < 4 {
        return false;
    }
    let first_id = (raw_aac[0] >> 5) & 0x07;
    if first_id == 6 {
        let mut br = BitReader::new(raw_aac);
        let _ = br.read_bits(3);
        let mut cnt = br.read_bits(4).unwrap_or(0);
        if cnt == 15 {
            cnt += br.read_bits(8).unwrap_or(0).saturating_sub(1);
        }
        if cnt > 0 {
            if let Some(ext_type) = br.read_bits(4) {
                return matches!(ext_type, 13 | 14);
            }
        }
    }
    false
}

fn latm_get_value(br: &mut BitReader<'_>) -> Option<u32> {
    let bytes_for_val = (br.read_bits(2)? as usize) + 1;
    br.read_bits(bytes_for_val * 8)
}

fn parse_latm_stream_mux_config(br: &mut BitReader<'_>) -> Option<LatmMuxState> {
    let mux_ver = br.read_bit()?;
    let mux_ver_a = if mux_ver == 1 { br.read_bit()? } else { 0 };
    if mux_ver_a != 0 {
        return None;
    }
    if mux_ver == 1 {
        let _tara_fullness = latm_get_value(br)?;
    }
    let _all_same_time = br.read_bit()?;
    let _num_sub_frames = br.read_bits(6)?;
    let num_program = br.read_bits(4)?;
    let num_layer = br.read_bits(3)?;
    if num_program != 0 || num_layer != 0 {
        return None;
    }

    let (parsed_asc, asc_bytes) = if mux_ver == 0 {
        // Inline AudioSpecificConfig (read 5+4+4 bits; if AOT 5/29, +4+5 bits, plus 3-bit GASpecificConfig)
        let aot = read_asc_aot(br)?;
        let core_sr = read_asc_freq(br)?;
        let chan_cfg = br.read_bits(4)? as u8;
        let base_ch = if chan_cfg == 7 { 8 } else { chan_cfg.max(1) };
        let (codec, sr, ch, spf, bytes) = if aot == 5 || aot == 29 {
            let ext_sr = read_asc_freq(br)?;
            let _core_aot = read_asc_aot(br)?;
            let c = if aot == 29 {
                AudioCodec::HeAacV2
            } else {
                AudioCodec::HeAacV1
            };
            let out_ch = if aot == 29 && base_ch == 1 { 2 } else { base_ch };
            (
                c,
                ext_sr,
                out_ch,
                2048u32,
                build_explicit_he_aac_asc(c, core_sr, ext_sr, chan_cfg),
            )
        } else {
            let f_idx = ADTS_SAMPLE_RATES
                .iter()
                .position(|&r| r == core_sr)
                .unwrap_or(3) as u8;
            let asc0 = ((2u8 & 0x1F) << 3) | ((f_idx >> 1) & 0x07);
            let asc1 = ((f_idx & 0x01) << 7) | ((chan_cfg & 0x0F) << 3);
            (AudioCodec::AacLc, core_sr, base_ch, 1024u32, vec![asc0, asc1])
        };
        // GASpecificConfig (frameLengthFlag, dependsOnCoreCoder, extensionFlag)
        let _fl = br.read_bit()?;
        if br.read_bool()? {
            br.skip_bits(14)?;
        }
        let _ext = br.read_bit()?;
        (
            ParsedAsc {
                codec,
                sample_rate: sr,
                channels: ch,
                samples_per_frame: spf,
            },
            bytes,
        )
    } else {
        let asc_bit_len = latm_get_value(br)? as usize;
        if asc_bit_len < 16 || br.bits_remaining() < asc_bit_len {
            return None;
        }
        let rem_before = br.bits_remaining();
        let (parsed, bytes) = parse_audio_specific_config_bits(br)?;
        let consumed = rem_before.saturating_sub(br.bits_remaining());
        if asc_bit_len > consumed {
            br.skip_bits(asc_bit_len - consumed)?;
        }
        (parsed, bytes)
    };

    let frame_length_type = br.read_bits(3)? as u8;
    if frame_length_type == 0 {
        let _latm_fullness = br.read_bits(8)?;
    } else if frame_length_type == 1 {
        let _fixed_len = br.read_bits(9)?;
    }
    if br.read_bool()? {
        // otherDataPresent
        if mux_ver == 1 {
            let _ = latm_get_value(br)?;
        } else {
            loop {
                let esc = br.read_bool()?;
                br.skip_bits(8)?;
                if !esc {
                    break;
                }
            }
        }
    }
    if br.read_bool()? {
        // crcCheckPresent
        br.skip_bits(8)?;
    }

    Some(LatmMuxState {
        codec: parsed_asc.codec,
        sample_rate: parsed_asc.sample_rate,
        channels: parsed_asc.channels,
        samples_per_frame: parsed_asc.samples_per_frame,
        asc_bytes,
        frame_length_type,
    })
}

/// Inspects an E-AC-3 syncframe's BSI (`addbsie` -> `addbsil` -> `addbsi`) for Dolby Atmos JOC signaling
/// (`ec3_extension_type_a == 0x01` followed by `complexity_index_type_a` 1..=16).
fn detect_eac3_joc_atmos(syncframe: &[u8]) -> Option<u8> {
    if syncframe.len() < 12 {
        return None;
    }
    // Check explicit ETSI TS 103 420 / Dolby E-AC-3 JOC `addbsi` two-byte marker `(flag=0x01, complexity 1..=16)`
    // or EMDF JOC payload signature inside the BSI header region (first 48 bytes).
    let mut br = BitReader::new(&syncframe[2..syncframe.len().min(64)]);
    let strmtyp = br.read_bits(2)?;
    let _substreamid = br.read_bits(3)?;
    let _frmsiz = br.read_bits(11)?;
    let fscod = br.read_bits(2)?;
    let numblkscod = if fscod == 3 {
        let _fscod2 = br.read_bits(2)?;
        3
    } else {
        br.read_bits(2)?
    };
    let acmod = br.read_bits(3)?;
    let lfeon = br.read_bool()?;
    let _bsid = br.read_bits(5)?;
    let _dialnorm = br.read_bits(5)?;
    if br.read_bool()? {
        br.skip_bits(8)?; // compre
    }
    if acmod == 0 {
        br.skip_bits(5)?;
        if br.read_bool()? {
            br.skip_bits(8)?;
        }
    }
    if strmtyp == 1 && br.read_bool()? {
        br.skip_bits(16)?; // chanmap
    }
    if br.read_bool()? {
        // mixmdate
        if acmod > 2 {
            br.skip_bits(2)?;
        }
        if (acmod & 1) != 0 && acmod > 2 {
            br.skip_bits(6)?;
        }
        if (acmod & 4) != 0 {
            br.skip_bits(6)?;
        }
        if lfeon && br.read_bool()? {
            br.skip_bits(5)?;
        }
        if strmtyp == 0 {
            if br.read_bool()? {
                br.skip_bits(6)?;
            }
            if acmod == 0 && br.read_bool()? {
                br.skip_bits(6)?;
            }
            if br.read_bool()? {
                br.skip_bits(6)?;
            }
            let mixdef = br.read_bits(2)?;
            match mixdef {
                1 => br.skip_bits(5)?,
                2 => br.skip_bits(12)?,
                3 => {
                    let mixdeflen = br.read_bits(5)? as usize;
                    br.skip_bits(8 * (mixdeflen + 2))?;
                }
                _ => {}
            }
            if acmod < 2 {
                if br.read_bool()? {
                    br.skip_bits(14)?;
                }
                if acmod == 0 && br.read_bool()? {
                    br.skip_bits(14)?;
                }
            }
            if br.read_bool()? {
                if numblkscod == 0 {
                    br.skip_bits(5)?;
                } else {
                    let blks = match numblkscod {
                        1 => 2,
                        2 => 3,
                        _ => 6,
                    };
                    br.skip_bits(5 * blks)?;
                }
            }
        }
    }
    if br.read_bool()? {
        // infomdate
        br.skip_bits(3 + 1 + 1)?;
        if acmod == 2 {
            br.skip_bits(4)?;
        }
        if acmod >= 6 {
            br.skip_bits(2)?;
        }
        if br.read_bool()? {
            br.skip_bits(8)?;
        }
        if br.read_bool()? {
            br.skip_bits(8)?;
        }
    }
    if strmtyp == 0 && numblkscod != 3 {
        let _convsync = br.read_bit()?;
    }
    if strmtyp == 2 && br.read_bool()? {
        br.skip_bits(6)?;
    }
    if br.read_bool()? {
        // addbsie == 1!
        let addbsil = (br.read_bits(6)? as usize) + 1;
        if addbsil >= 2 && br.bits_remaining() >= addbsil * 8 {
            let b0 = br.read_bits(8)? as u8;
            let b1 = br.read_bits(8)? as u8;
            if (b0 & 0x01) == 0x01 && (1..=16).contains(&b1) {
                return Some(b1);
            }
        }
    }
    None
}

fn parse_ac4_toc_sample_rate(raw_payload: &[u8]) -> Option<u32> {
    let mut br = BitReader::new(raw_payload);
    let ver = br.read_bits(2)?;
    if ver == 3 {
        loop {
            let add = br.read_bits(2)?;
            if add != 3 {
                break;
            }
        }
    }
    let _seq_counter = br.read_bits(10)?;
    if br.read_bool()? {
        // b_wait_frames
        let wait_frames = br.read_bits(3)?;
        if wait_frames > 0 {
            br.skip_bits(2)?;
        }
    }
    let fs_index = br.read_bit()?;
    Some(if fs_index == 0 { 44_100 } else { 48_000 })
}

fn parse_opus_toc_samples(pkt: &[u8]) -> (u32, bool) {
    if pkt.is_empty() {
        return (960, true);
    }
    let toc = pkt[0];
    let config = (toc >> 3) & 0x1F;
    let stereo = (toc & 0x04) != 0;
    let code = toc & 0x03;

    // RFC 6716 Table 2 frame size at 48 kHz
    let frame_samples: u32 = match config {
        16 | 20 | 24 | 28 => 120,             // 2.5 ms CELT
        17 | 21 | 25 | 29 => 240,             // 5 ms CELT
        0 | 4 | 8 | 12 | 14 | 18 | 22 | 26 | 30 => 480, // 10 ms
        1 | 5 | 9 | 13 | 15 | 19 | 23 | 27 | 31 => 960, // 20 ms
        2 | 6 | 10 => 1920,                   // 40 ms SILK
        3 | 7 | 11 => 2880,                   // 60 ms SILK
        _ => 960,
    };

    let frame_count: u32 = match code {
        0 => 1,
        1 | 2 => 2,
        _ => pkt.get(1).map(|b| u32::from(b & 0x3F).max(1)).unwrap_or(1),
    };

    (frame_samples * frame_count, stereo)
}

fn build_opus_head_cookie(channels: u8, input_sample_rate: u32) -> Vec<u8> {
    let mut head = Vec::with_capacity(19);
    head.extend_from_slice(b"OpusHead");
    head.push(1); // Version 1
    head.push(channels.max(1));
    head.extend_from_slice(&312u16.to_le_bytes()); // Default pre-skip (6.5 ms @ 48 kHz)
    head.extend_from_slice(&input_sample_rate.to_le_bytes());
    head.extend_from_slice(&0i16.to_le_bytes()); // Output gain 0 dB
    head.push(0); // Channel mapping family 0
    head
}

fn parse_flac_streaminfo_meta(buf: &[u8]) -> Option<(u32, u8, u8, u32)> {
    let si = if buf.len() >= 42 && &buf[..4] == b"fLaC" {
        &buf[8..42]
    } else if buf.len() >= 34 {
        &buf[..34]
    } else {
        return None;
    };
    let max_blk = u16::from_be_bytes([si[2], si[3]]) as u32;
    // Bytes 10..14: sample_rate (20b) | channels-1 (3b) | bps-1 (5b) | total_samples_hi (4b)
    let packed = u32::from_be_bytes([si[10], si[11], si[12], si[13]]);
    let sr = (packed >> 12) & 0xF_FFFF;
    let ch = (((packed >> 9) & 0x07) as u8) + 1;
    let bd = (((packed >> 4) & 0x1F) as u8) + 1;
    if sr == 0 {
        return None;
    }
    Some((sr, ch, bd, max_blk.max(256)))
}

fn build_flac_streaminfo_cookie(sr: u32, ch: u8, bd: u8, blk: u16) -> Vec<u8> {
    let mut out = vec![0u8; 42];
    out[..4].copy_from_slice(b"fLaC");
    out[4] = 0x80; // Last-metadata-block flag (1) | STREAMINFO (0)
    out[5..8].copy_from_slice(&[0x00, 0x00, 0x22]); // Length = 34 bytes
    let b = blk.max(256).to_be_bytes();
    out[8..10].copy_from_slice(&b);
    out[10..12].copy_from_slice(&b);
    let packed: u32 = ((sr & 0xF_FFFF) << 12)
        | ((u32::from(ch.saturating_sub(1)) & 0x07) << 9)
        | ((u32::from(bd.saturating_sub(1)) & 0x1F) << 4);
    out[18..22].copy_from_slice(&packed.to_be_bytes());
    out
}

fn parse_and_verify_flac_frame_header(buf: &[u8]) -> Option<(u32, u8, u8, u32)> {
    if buf.len() < 6 || buf[0] != 0xFF || !matches!(buf[1], 0xF8 | 0xF9) {
        return None;
    }
    let bs_code = (buf[2] >> 4) & 0x0F;
    let sr_code = buf[2] & 0x0F;
    let ch_code = (buf[3] >> 4) & 0x0F;
    let bd_code = (buf[3] >> 1) & 0x07;
    if bs_code == 0 || sr_code == 0x0F || ch_code > 10 || bd_code == 3 || (buf[3] & 1) != 0 {
        return None;
    }

    // Read UTF-8 coded frame/sample number (1..7 bytes)
    let mut idx = 4usize;
    let first_u8 = buf[idx];
    let utf8_len = if (first_u8 & 0x80) == 0 {
        1
    } else if (first_u8 & 0xE0) == 0xC0 {
        2
    } else if (first_u8 & 0xF0) == 0xE0 {
        3
    } else if (first_u8 & 0xF8) == 0xF0 {
        4
    } else if (first_u8 & 0xFC) == 0xF8 {
        5
    } else if (first_u8 & 0xFE) == 0xFC {
        6
    } else if first_u8 == 0xFE {
        7
    } else {
        return None;
    };
    if idx + utf8_len > buf.len() {
        return None;
    }
    for k in 1..utf8_len {
        if (buf[idx + k] & 0xC0) != 0x80 {
            return None;
        }
    }
    idx += utf8_len;

    let block_samples: u32 = match bs_code {
        1 => 192,
        2..=5 => 576 << (bs_code - 2),
        6 => {
            let v = *buf.get(idx)? as u32 + 1;
            idx += 1;
            v
        }
        7 => {
            if idx + 2 > buf.len() {
                return None;
            }
            let v = u16::from_be_bytes([buf[idx], buf[idx + 1]]) as u32 + 1;
            idx += 2;
            v
        }
        8..=15 => 256 << (bs_code - 8),
        _ => return None,
    };

    let sample_rate: u32 = match sr_code {
        1 => 88_200,
        2 => 176_400,
        3 => 192_000,
        4 => 8_000,
        5 => 16_000,
        6 => 22_050,
        7 => 24_000,
        8 => 32_000,
        9 => 44_100,
        10 => 48_000,
        11 => 96_000,
        12 => {
            let v = (*buf.get(idx)? as u32) * 1000;
            idx += 1;
            v
        }
        13 => {
            if idx + 2 > buf.len() {
                return None;
            }
            let v = u16::from_be_bytes([buf[idx], buf[idx + 1]]) as u32;
            idx += 2;
            v
        }
        14 => {
            if idx + 2 > buf.len() {
                return None;
            }
            let v = (u16::from_be_bytes([buf[idx], buf[idx + 1]]) as u32) * 10;
            idx += 2;
            v
        }
        _ => 48_000,
    };
    if sample_rate == 0 || idx >= buf.len() {
        return None;
    }

    let expected_crc = buf[idx];
    if flac_crc8(&buf[..idx]) != expected_crc {
        return None;
    }

    let channels = if ch_code >= 8 { 2u8 } else { ch_code + 1 };
    let bit_depth = match bd_code {
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        7 => 32,
        _ => 16,
    };
    Some((sample_rate, channels, bit_depth, block_samples))
}

fn flac_crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in bytes {
        crc ^= b;
        for _ in 0..8 {
            if (crc & 0x80) != 0 {
                crc = (crc << 1) ^ 0x07;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// Frames a compressed audio syncframe into a standard **IEC 61937** (`IEC 60958`) burst
/// suitable for S/PDIF or HDMI eARC bitstream passthrough to an AV receiver/soundbar.
///
/// Supports `AC-3` (`0x01`, `6144` B), `E-AC-3 / Atmos` (`0x15`, `24576` B),
/// `AC-4` (`0x17`, `24576` B), `DTS` (`0x0B`/`0x0C`/`0x0D`, `6144` B),
/// `DTS-HD / DTS:X` (`0x11`, `32768` B), and `TrueHD / Atmos` (`0x16`, `61440` B).
pub fn pack_iec61937_burst(frame: &NormalizedAudioFrame) -> Option<Vec<u8>> {
    if !frame.codec.supports_iec61937_passthrough() || frame.data.is_empty() {
        return None;
    }

    let (pc, burst_bytes, length_in_bytes): (u16, usize, bool) = match frame.codec {
        AudioCodec::Ac3 => (0x0001, 6_144, false),
        AudioCodec::Eac3 | AudioCodec::Eac3Atmos => (0x0015, 24_576, true),
        AudioCodec::Ac4 => (0x0017, 24_576, true),
        AudioCodec::Dts => {
            let dt = match frame.sample_count {
                512 => 0x000B,
                1024 => 0x000C,
                _ => 0x000D,
            };
            (dt, 6_144, false)
        }
        AudioCodec::DtsHd => (0x0011, 32_768, true),
        AudioCodec::TrueHd => (0x0016, 61_440, true),
        _ => return None,
    };

    let aligned_payload_len = (frame.data.len() + 1) & !1;
    if 8 + aligned_payload_len > burst_bytes {
        return None;
    }

    let pd: u16 = if length_in_bytes {
        u16::try_from(frame.data.len()).unwrap_or(u16::MAX)
    } else {
        u16::try_from(frame.data.len().saturating_mul(8)).unwrap_or(u16::MAX)
    };

    // IEC 61937-1 burst preamble (Pa, Pb, Pc, Pd) in big-endian word order (wire-swapped per 16-bit pair)
    let mut out = vec![0u8; burst_bytes];
    out[0..2].copy_from_slice(&0xF872u16.to_le_bytes()); // Pa
    out[2..4].copy_from_slice(&0x4E1Fu16.to_le_bytes()); // Pb
    out[4..6].copy_from_slice(&pc.to_le_bytes());        // Pc (data_type)
    out[6..8].copy_from_slice(&pd.to_le_bytes());        // Pd (length_code)

    // Byte-swap payload into 16-bit IEC 61937 words (zero-pad trailing odd byte if any)
    let mut i = 0usize;
    while i < frame.data.len() {
        let hi = frame.data[i];
        let lo = frame.data.get(i + 1).copied().unwrap_or(0);
        out[8 + i] = lo;
        out[8 + i + 1] = hi;
        i += 2;
    }

    Some(out)
}
