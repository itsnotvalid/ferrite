// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    AacLc,
    Mp2,
    Mp3,
    Ac3,
    Eac3,
}

impl AudioCodec {
    pub fn ffi_id(self) -> u32 {
        match self {
            Self::AacLc => 1,
            Self::Mp2 => 2,
            Self::Mp3 => 3,
            Self::Ac3 => 4,
            Self::Eac3 => 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFormat {
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u8,
    pub samples_per_frame: u32,
    /// Codec-specific configuration cookie:
    /// - `AacLc`: 2-byte ISO 14496-3 `AudioSpecificConfig`
    /// - `Ac3`: 3-byte `dac3` payload
    /// - `Eac3`: 5-byte `dec3` payload
    /// - `Mp2` / `Mp3`: empty
    pub magic_cookie: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedAudioFrame {
    pub codec: AudioCodec,
    /// Clean single syncframe (headerless ES for AAC, full syncframe for AC-3/E-AC-3/MP2/MP3).
    pub data: Vec<u8>,
    pub pts_90k: i64,
    pub sample_count: u32,
    pub new_format: Option<AudioFormat>,
}

const ADTS_SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// ATSC A/52 Table 5.18: AC-3 16-bit word frame sizes indexed by `[frmsizecod >> 1][fscod]`,
/// where `fscod`: `0 = 48kHz`, `1 = 44.1kHz`, `2 = 32kHz`.
/// Note: For `44.1kHz` (`fscod == 1`), odd `frmsizecod` adds 1 padding word (`+2` bytes).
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

/// Unified multi-codec broadcast audio framer supporting ADTS/Raw AAC-LC,
/// Dolby Digital (`AC-3`), Dolby Digital Plus (`E-AC-3`), and MPEG-1/2 Audio (`MP2` / `MP3`).
pub struct BroadcastAudioFramer {
    active_format: Option<AudioFormat>,
}

impl BroadcastAudioFramer {
    pub fn new() -> Self {
        Self {
            active_format: None,
        }
    }

    pub fn current_format(&self) -> Option<&AudioFormat> {
        self.active_format.as_ref()
    }

    /// Configures AAC directly from an out-of-band 2-byte `AudioSpecificConfig` (used by HTTP-FLV sequence headers).
    pub fn configure_aac_from_asc(&mut self, asc: &[u8]) -> Option<AudioFormat> {
        if asc.len() < 2 {
            return None;
        }
        let freq_idx = (((asc[0] & 0x07) << 1) | ((asc[1] >> 7) & 0x01)) as usize;
        let sample_rate = *ADTS_SAMPLE_RATES.get(freq_idx)?;
        let chan_cfg = (asc[1] >> 3) & 0x0F;
        let channels = if chan_cfg == 7 { 8 } else { chan_cfg.max(1) };

        let fmt = AudioFormat {
            codec: AudioCodec::AacLc,
            sample_rate,
            channels,
            samples_per_frame: 1024,
            magic_cookie: asc[..2].to_vec(),
        };
        if self.active_format.as_ref() != Some(&fmt) {
            self.active_format = Some(fmt.clone());
            Some(fmt)
        } else {
            None
        }
    }

    /// Wraps a raw headerless AAC frame (e.g. from FLV `AACPacketType == 1`) using the configured ASC.
    pub fn push_raw_aac_frame(
        &mut self,
        raw_aac: &[u8],
        pts_90k: i64,
        pending_fmt: Option<AudioFormat>,
    ) -> Option<NormalizedAudioFrame> {
        if raw_aac.is_empty() {
            return None;
        }
        self.active_format.as_ref()?;
        Some(NormalizedAudioFrame {
            codec: AudioCodec::AacLc,
            data: raw_aac.to_vec(),
            pts_90k,
            sample_count: 1024,
            new_format: pending_fmt,
        })
    }

    /// Dispatches a PES audio payload according to its PMT `AudioCodec`.
    pub fn push_pes(&mut self, codec: AudioCodec, buf: &[u8], base_pts_90k: i64) -> Vec<NormalizedAudioFrame> {
        match codec {
            AudioCodec::AacLc => self.push_adts_pes(buf, base_pts_90k),
            AudioCodec::Ac3 | AudioCodec::Eac3 => self.push_dolby_pes(buf, base_pts_90k),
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
            let Some(&sample_rate) = ADTS_SAMPLE_RATES.get(freq_idx) else {
                pos += 1;
                continue;
            };
            let chan_cfg = ((buf[pos + 2] & 0x01) << 2) | ((buf[pos + 3] >> 6) & 0x03);
            let channels = if chan_cfg == 7 { 8 } else { chan_cfg.max(1) };

            let frame_len = (((buf[pos + 3] & 0x03) as usize) << 11)
                | ((buf[pos + 4] as usize) << 3)
                | (((buf[pos + 5] >> 5) & 0x07) as usize);

            if frame_len <= header_len || pos + frame_len > buf.len() {
                break;
            }

            let asc0 = ((audio_object_type & 0x1F) << 3) | (((freq_idx as u8) >> 1) & 0x07);
            let asc1 = (((freq_idx as u8) & 0x01) << 7) | ((chan_cfg & 0x0F) << 3);

            let candidate_fmt = AudioFormat {
                codec: AudioCodec::AacLc,
                sample_rate,
                channels,
                samples_per_frame: 1024,
                magic_cookie: vec![asc0, asc1],
            };
            let new_format = self.update_format_if_changed(candidate_fmt);

            let raw_aac = buf[pos + header_len..pos + frame_len].to_vec();
            let pts_offset_90k = (samples_accum * 90_000) / i64::from(sample_rate);

            frames.push(NormalizedAudioFrame {
                codec: AudioCodec::AacLc,
                data: raw_aac,
                pts_90k: base_pts_90k + pts_offset_90k,
                sample_count: 1024,
                new_format,
            });

            pos += frame_len;
            samples_accum += 1024;
        }

        frames
    }

    /// Parses ATSC A/52 `AC-3` and `E-AC-3` (`0x0B77` syncword) frames, distinguishing
    /// standard AC-3 (`bsid <= 10`) from E-AC-3 (`11 <= bsid <= 16`) automatically.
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
                // Standard AC-3 syncframe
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
                // Compute exact LFE bit offset after acmod depending on cmixlev / surmixlev / dsurmod
                let mut bit_off = 3usize; // 3 bits of acmod in buf[pos + 6]
                if (acmod & 0x01) != 0 && acmod != 0x01 {
                    bit_off += 2; // cmixlev
                }
                if (acmod & 0x04) != 0 {
                    bit_off += 2; // surmixlev
                }
                if acmod == 0x02 {
                    bit_off += 2; // dsurmod
                }
                let lfe_byte = pos + 6 + (bit_off >> 3);
                let lfe_bit = 7 - (bit_off & 7);
                let lfeon = buf.get(lfe_byte).map_or(0u8, |b| (b >> lfe_bit) & 1);
                let channels = AC3_ACMOD_CHANNELS[acmod as usize] + lfeon;

                let bsmod = buf[pos + 5] & 0x07;
                let bit_rate_code = (frmsizecod >> 1) as u8;
                // ISO/IEC 14496-12 / ETSI TS 102 366 3-byte `dac3` payload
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
                // Enhanced AC-3 (Dolby Digital Plus) syncframe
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

                let data_rate_kbps =
                    ((frame_len as u64 * 8 * u64::from(sample_rate)) / (u64::from(sample_count) * 1000))
                        .min(0x1FFF) as u16;
                // ETSI TS 102 366 5-byte `dec3` payload (1 independent substream)
                let hdr = (data_rate_kbps << 3) | 0; // num_ind_sub - 1 = 0
                let sub0 = ((fscod_cookie & 0x03) << 6) | ((bsid & 0x1F) << 1);
                let sub1 = ((acmod & 0x07) << 1) | (lfeon & 0x01);
                let dec3 = vec![
                    (hdr >> 8) as u8,
                    (hdr & 0xFF) as u8,
                    sub0,
                    sub1 << 4,
                    0x00,
                ];

                let fmt = AudioFormat {
                    codec: AudioCodec::Eac3,
                    sample_rate,
                    channels,
                    samples_per_frame: sample_count,
                    magic_cookie: dec3,
                };
                let new_format = self.update_format_if_changed(fmt);
                let pts_offset_90k = (samples_accum * 90_000) / i64::from(sample_rate);

                frames.push(NormalizedAudioFrame {
                    codec: AudioCodec::Eac3,
                    data: buf[pos..pos + frame_len].to_vec(),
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
                0x03 => base_sr,          // MPEG-1
                0x02 => base_sr / 2,      // MPEG-2
                _ => base_sr / 4,         // MPEG-2.5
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
