// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::probe::FallbackReason;
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HdrPreference {
    #[default]
    Auto,
    PreferDolbyVision,
    PreferHdr10,
    PreferHlg,
    ForceSdr,
}

impl HdrPreference {
    pub fn from_code(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dolby_vision" | "dv" | "dovi" => Self::PreferDolbyVision,
            "hdr10" | "hdr10+" | "pq" => Self::PreferHdr10,
            "hlg" => Self::PreferHlg,
            "sdr" | "force_sdr" => Self::ForceSdr,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HlsVariant {
    pub uri: String,
    pub bandwidth: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f32>,
    pub codecs: Option<String>,
    /// RFC 8216bis `VIDEO-RANGE`: `"SDR"`, `"PQ"`, or `"HLG"`.
    pub video_range: Option<String>,
    /// Apple HLS `SUPPLEMENTAL-CODECS` (e.g. `"dvh1.08.07/db4h"` for Dolby Vision).
    pub supplemental_codecs: Option<String>,
    pub audio_channels: Option<u8>,
    /// Optional `#EXT-X-STREAM-INF` `AUDIO="..."` rendition group identifier.
    pub audio_group: Option<String>,
    /// Separate audio playlist when the video has no embedded audio.
    pub audio_uri: Option<String>,
    /// The preferred audio rendition is external, including mixed groups.
    pub has_external_audio: bool,
}

impl HlsVariant {
    /// A native player must select the external track instead of mixing it with embedded audio.
    pub fn requires_audio_fallback(&self) -> bool {
        self.has_external_audio && self.audio_uri.is_none()
    }

    pub fn is_dolby_vision(&self) -> bool {
        let check = |s: &str| {
            let l = s.to_ascii_lowercase();
            l.contains("dvh1") || l.contains("dvhe") || l.contains("dav1")
        };
        self.codecs.as_deref().map_or(false, check)
            || self.supplemental_codecs.as_deref().map_or(false, check)
    }

    pub fn effective_video_range(&self) -> &'static str {
        if self.is_dolby_vision() {
            return "DV";
        }
        match self.video_range.as_deref() {
            Some(vr) if vr.eq_ignore_ascii_case("PQ") => "PQ",
            Some(vr) if vr.eq_ignore_ascii_case("HLG") => "HLG",
            _ => "SDR",
        }
    }

    /// Returns true if this `#EXT-X-STREAM-INF` advertises only audio codecs and no video dimensions.
    pub fn is_audio_only(&self) -> bool {
        if self.width.is_some() || self.height.is_some() {
            return false;
        }
        let Some(ref codecs) = self.codecs else {
            return false;
        };
        let lower = codecs.to_ascii_lowercase();
        let has_video_codec = lower.contains("avc1")
            || lower.contains("avc3")
            || lower.contains("hvc1")
            || lower.contains("hev1")
            || lower.contains("dvh1")
            || lower.contains("dvhe")
            || lower.contains("dav1")
            || lower.contains("av01")
            || lower.contains("vp09")
            || lower.contains("vp9")
            || lower.contains("mp4v")
            || lower.contains("vvc1")
            || lower.contains("vvi1");
        let has_audio_codec = lower.contains("mp4a")
            || lower.contains("ac-3")
            || lower.contains("ec-3")
            || lower.contains("ac-4")
            || lower.contains("opus")
            || lower.contains("flac")
            || lower.contains("alac")
            || lower.contains("mp3");
        !has_video_codec && has_audio_codec
    }

    pub fn resolution_label(&self) -> String {
        match self.height {
            Some(h) if h >= 2160 => format!("{}p (4K)", h),
            Some(h) if h >= 1440 => format!("{}p (QHD)", h),
            Some(h) if h >= 1080 => format!("{}p (FHD)", h),
            Some(h) if h >= 720 => format!("{}p (HD)", h),
            Some(h) if h > 0 => format!("{}p", h),
            None if self.bandwidth > 0 => {
                format!("{:.1} Mbps", self.bandwidth as f64 / 1_000_000.0)
            }
            _ => "Auto".to_string(),
        }
    }
}

/// Deduplicated resolution tier discovered from a multivariant HLS (`.m3u8`) master playlist.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HlsResolutionOption {
    pub height: u32,
    pub width: Option<u32>,
    pub max_bandwidth: u64,
    pub frame_rate: Option<f32>,
    pub video_range: String,
    pub codecs: Option<String>,
    pub label: String,
}

/// Extracts sorted (highest-to-lowest) resolution options available in a parsed HLS variant list.
pub fn list_hls_resolutions(variants: &[HlsVariant]) -> Vec<HlsResolutionOption> {
    let mut map: Vec<HlsResolutionOption> = Vec::new();
    for v in variants {
        if v.is_audio_only() {
            continue;
        }
        let Some(h) = v.height.filter(|&h| h > 0) else {
            continue;
        };
        if let Some(existing) = map.iter_mut().find(|opt| opt.height == h) {
            if v.bandwidth > existing.max_bandwidth {
                existing.max_bandwidth = v.bandwidth;
                existing.width = v.width.or(existing.width);
                existing.frame_rate = v.frame_rate.or(existing.frame_rate);
                existing.codecs = v.codecs.clone().or_else(|| existing.codecs.clone());
            }
            let vr = v.effective_video_range();
            if vr != "SDR" && existing.video_range == "SDR" {
                existing.video_range = vr.to_string();
            }
        } else {
            map.push(HlsResolutionOption {
                height: h,
                width: v.width,
                max_bandwidth: v.bandwidth,
                frame_rate: v.frame_rate,
                video_range: v.effective_video_range().to_string(),
                codecs: v.codecs.clone(),
                label: v.resolution_label(),
            });
        }
    }
    map.sort_by(|a, b| b.height.cmp(&a.height));
    map
}

/// Convenience helper returning deduplicated M3U8 resolution tiers directly from a manifest string.
pub fn list_hls_resolutions_from_manifest(base_url: &str, text: &str) -> Vec<HlsResolutionOption> {
    match parse_hls_manifest(base_url, text) {
        HlsManifest::Master(variants) => list_hls_resolutions(&variants),
        HlsManifest::Media(_) => Vec::new(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HlsSegment {
    pub sequence: u64,
    pub uri: String,
    pub duration_secs: f64,
    pub discontinuity: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HlsMediaPlaylist {
    pub target_duration_secs: f64,
    pub media_sequence: u64,
    pub is_endlist: bool,
    pub is_encrypted: bool,
    pub has_fmp4_init_map: bool,
    pub init_map_uri: Option<String>,
    pub has_byte_ranges: bool,
    pub segments: Vec<HlsSegment>,
}

impl HlsMediaPlaylist {
    pub fn fallback_reason(&self) -> Option<FallbackReason> {
        if self.is_encrypted {
            Some(FallbackReason::EncryptedHls)
        } else if self.has_byte_ranges {
            Some(FallbackReason::HlsByteRange)
        } else if self.has_fmp4_init_map && self.init_map_uri.is_none() {
            Some(FallbackReason::FragmentedMp4Hls)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum HlsManifest {
    Master(Vec<HlsVariant>),
    Media(HlsMediaPlaylist),
}

/// Parses an RFC 8216 HLS manifest (either Multivariant Master or Media Segment playlist)
/// and resolves relative segment/variant URIs against `base_url`.
pub fn parse_hls_manifest(base_url: &str, text: &str) -> HlsManifest {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let is_master = body
        .lines()
        .any(|l| l.trim_start().starts_with("#EXT-X-STREAM-INF:"));

    if is_master {
        let audio_renditions = audio_renditions(base_url, body);
        let mut variants = Vec::new();
        let mut pending_inf: Option<&str> = None;

        for raw in body.lines() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
                pending_inf = Some(attrs);
                continue;
            }
            if line.starts_with('#') {
                continue;
            }
            if let Some(attrs) = pending_inf.take() {
                let mut bandwidth = 0u64;
                let mut width = None;
                let mut height = None;
                let mut frame_rate = None;
                let mut codecs = None;
                let mut video_range = None;
                let mut supplemental_codecs = None;
                let mut audio_channels = None;
                let mut audio_group: Option<String> = None;

                for (k, v) in split_hls_attributes(attrs) {
                    match k {
                        "BANDWIDTH" => bandwidth = v.parse::<u64>().unwrap_or(bandwidth),
                        "AVERAGE-BANDWIDTH" if bandwidth == 0 => {
                            bandwidth = v.parse::<u64>().unwrap_or(0);
                        }
                        "RESOLUTION" => {
                            if let Some((w, h)) = v.split_once('x').or_else(|| v.split_once('X')) {
                                width = w.parse::<u32>().ok();
                                height = h.parse::<u32>().ok();
                            }
                        }
                        "FRAME-RATE" => {
                            frame_rate = v.parse::<f32>().ok().filter(|f| f.is_finite() && *f > 0.0)
                        }
                        "CODECS" => codecs = Some(v.trim_matches('"').to_string()),
                        "AUDIO" => {
                            let g = v.trim_matches('"').trim();
                            if !g.is_empty() {
                                audio_group = Some(g.to_string());
                            }
                        }
                        "VIDEO-RANGE" => video_range = Some(v.trim_matches('"').to_uppercase()),
                        "SUPPLEMENTAL-CODECS" => {
                            supplemental_codecs = Some(v.trim_matches('"').to_string())
                        }
                        "CHANNELS" => {
                            let ch_str = v.trim_matches('"').split('/').next().unwrap_or("");
                            audio_channels = ch_str.parse::<u8>().ok();
                        }
                        _ => {}
                    }
                }

                let chosen_audio = audio_group.as_deref().and_then(|group_id| {
                    audio_renditions
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.group_id == group_id)
                        .max_by_key(|(idx, r)| (r.is_default, r.autoselect, std::cmp::Reverse(*idx)))
                        .map(|(_, r)| r)
                });
                let has_external_audio = chosen_audio.is_some_and(|r| !r.uri.is_empty());
                let audio_uri = chosen_audio
                    .filter(|r| has_external_audio && !audio_renditions.iter().any(|other| {
                        other.group_id == r.group_id && other.uri.is_empty()
                    }))
                    .map(|r| r.uri.clone());
                if audio_channels.is_none() {
                    audio_channels = chosen_audio.and_then(|r| r.channels);
                }

                variants.push(HlsVariant {
                    uri: resolve_relative_url(base_url, line),
                    bandwidth,
                    width,
                    height,
                    frame_rate,
                    codecs,
                    video_range,
                    supplemental_codecs,
                    audio_channels,
                    audio_group,
                    audio_uri,
                    has_external_audio,
                });
            }
        }
        HlsManifest::Master(variants)
    } else {
        let mut target_duration_secs = 6.0f64;
        let mut media_sequence = 0u64;
        let mut is_endlist = false;
        let mut is_encrypted = false;
        let mut has_fmp4_init_map = false;
        let mut init_map_uri: Option<String> = None;
        let mut has_byte_ranges = false;
        let mut segments = Vec::new();

        let mut next_seq = 0u64;
        let mut seq_initialized = false;
        let mut pending_duration: Option<f64> = None;
        let mut pending_discontinuity = false;

        for raw in body.lines() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(v) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
                if let Ok(td) = v.trim().parse::<f64>() {
                    if td.is_finite() && td > 0.0 {
                        target_duration_secs = td.clamp(0.5, 3600.0);
                    }
                }
                continue;
            }
            if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
                if let Ok(seq) = v.trim().parse::<u64>() {
                    media_sequence = seq;
                    if !seq_initialized {
                        next_seq = seq;
                        seq_initialized = true;
                    }
                }
                continue;
            }
            if line == "#EXT-X-DISCONTINUITY" {
                pending_discontinuity = true;
                continue;
            }
            if line == "#EXT-X-ENDLIST" {
                is_endlist = true;
                continue;
            }
            if let Some(v) = line.strip_prefix("#EXT-X-KEY:") {
                let mut method = "NONE";
                for (k, val) in split_hls_attributes(v) {
                    if k == "METHOD" {
                        method = val.trim_matches('"');
                    }
                }
                if !method.eq_ignore_ascii_case("NONE") {
                    is_encrypted = true;
                }
                continue;
            }
            if line.starts_with("#EXT-X-BYTERANGE:") {
                has_byte_ranges = true;
                continue;
            }
            if let Some(v) = line.strip_prefix("#EXT-X-MAP:") {
                let mut uri = None;
                for (k, val) in split_hls_attributes(v) {
                    if k == "BYTERANGE" {
                        has_byte_ranges = true;
                    } else if k == "URI" {
                        let raw_uri = val.trim_matches('"').trim();
                        if !raw_uri.is_empty() {
                            let resolved = resolve_relative_url(base_url, raw_uri);
                            uri = (!resolved.is_empty()).then_some(resolved);
                        }
                    }
                }
                // The clients can load one map before the batch. Never apply a later
                // map retroactively to segments that precede it.
                if !has_fmp4_init_map && segments.is_empty() {
                    init_map_uri = uri;
                } else if uri != init_map_uri {
                    init_map_uri = None;
                }
                has_fmp4_init_map = true;
                continue;
            }
            if let Some(v) = line.strip_prefix("#EXTINF:") {
                let dur_str = v.split(',').next().unwrap_or(v).trim();
                let parsed_dur = dur_str
                    .parse::<f64>()
                    .ok()
                    .filter(|d| d.is_finite() && *d >= 0.0)
                    .unwrap_or(target_duration_secs);
                pending_duration = Some(parsed_dur);
                if !seq_initialized {
                    next_seq = media_sequence;
                    seq_initialized = true;
                }
                continue;
            }
            if line.starts_with('#') {
                continue;
            }

            let dur = pending_duration.take().unwrap_or(target_duration_secs);
            let disc = std::mem::replace(&mut pending_discontinuity, false);
            segments.push(HlsSegment {
                sequence: next_seq,
                uri: resolve_relative_url(base_url, line),
                duration_secs: dur,
                discontinuity: disc,
            });
            next_seq = next_seq.saturating_add(1);
        }

        // An empty live window cannot establish the session's segment format.
        if segments.is_empty() {
            has_fmp4_init_map = false;
            init_map_uri = None;
        }
        HlsManifest::Media(HlsMediaPlaylist {
            target_duration_secs,
            media_sequence,
            is_endlist,
            is_encrypted,
            has_fmp4_init_map,
            init_map_uri,
            has_byte_ranges,
            segments,
        })
    }
}

fn estimated_bandwidth_cap_for_height(max_height: u32) -> u64 {
    match max_height {
        0 => 0,
        1..=280 => 700_000,
        281..=400 => 1_300_000,
        401..=540 => 2_600_000,
        541..=800 => 5_800_000,
        801..=1150 => 12_500_000,
        1151..=1500 => 22_000_000,
        _ => 48_000_000,
    }
}

/// Picks the best hardware-decodable variant (H.264 / HEVC / Dolby Vision / AV1) up to `max_bandwidth_bps` (0 = unlimited).
pub fn select_best_variant(variants: &[HlsVariant], max_bandwidth_bps: u64) -> Option<&HlsVariant> {
    select_best_variant_with_options(variants, max_bandwidth_bps, 0, HdrPreference::Auto)
}

pub fn select_best_variant_with_hdr(
    variants: &[HlsVariant],
    max_bandwidth_bps: u64,
    hdr_pref: HdrPreference,
) -> Option<&HlsVariant> {
    select_best_variant_with_options(variants, max_bandwidth_bps, 0, hdr_pref)
}

/// Picks the optimal HLS variant honoring `max_bandwidth_bps` (`0` = unlimited),
/// `max_height` (`0` = Auto/Unlimited, or e.g. `2160`/`1080`/`720`/`480`/`360`), and `hdr_pref`.
pub fn select_best_variant_with_options(
    variants: &[HlsVariant],
    max_bandwidth_bps: u64,
    max_height: u32,
    hdr_pref: HdrPreference,
) -> Option<&HlsVariant> {
    if variants.is_empty() {
        return None;
    }

    let has_video_variants = variants.iter().any(|v| !v.is_audio_only());
    let video_pool: Vec<&HlsVariant> = if has_video_variants {
        variants.iter().filter(|v| !v.is_audio_only()).collect()
    } else {
        variants.iter().collect()
    };

    let compatible: Vec<&HlsVariant> = video_pool
        .iter()
        .copied()
        .filter(|v| {
            if hdr_pref == HdrPreference::ForceSdr && v.effective_video_range() != "SDR" {
                return false;
            }
            v.codecs.as_deref().map_or(true, |c| {
                let lower = c.to_ascii_lowercase();
                lower.contains("avc1")
                    || lower.contains("avc3")
                    || lower.contains("hvc1")
                    || lower.contains("hev1")
                    || lower.contains("dvh1")
                    || lower.contains("dvhe")
                    || lower.contains("dav1")
                    || lower.contains("av01")
                    || lower.contains("vp09")
                    || lower.contains("vp9")
                    || lower.contains("mp4v")
                    || (crate::containers::VVC_ENABLED
                        && (lower.contains("vvc1") || lower.contains("vvi1")))
            })
        })
        .collect();

    let mut pool: Vec<&HlsVariant> = if compatible.is_empty() {
        video_pool
    } else {
        compatible
    };

    let hdr_rank = |v: &HlsVariant| -> u8 {
        let range = v.effective_video_range();
        match hdr_pref {
            HdrPreference::Auto | HdrPreference::PreferDolbyVision => match range {
                "DV" => 4,
                "PQ" => 3,
                "HLG" => 2,
                _ => 1,
            },
            HdrPreference::PreferHdr10 => match range {
                "PQ" => 4,
                "DV" => 3,
                "HLG" => 2,
                _ => 1,
            },
            HdrPreference::PreferHlg => match range {
                "HLG" => 4,
                "DV" => 3,
                "PQ" => 2,
                _ => 1,
            },
            HdrPreference::ForceSdr => {
                if range == "SDR" {
                    4
                } else {
                    0
                }
            }
        }
    };

    if max_height > 0 {
        let any_has_height = pool.iter().any(|v| v.height.unwrap_or(0) > 0);
        if any_has_height {
            let within_height: Vec<&HlsVariant> = pool
                .iter()
                .copied()
                .filter(|v| {
                    if let Some(h) = v.height.filter(|&h| h > 0) {
                        h <= max_height
                    } else {
                        v.bandwidth <= estimated_bandwidth_cap_for_height(max_height)
                    }
                })
                .collect();
            if !within_height.is_empty() {
                pool = within_height;
            } else {
                // Every variant exceeds `max_height` (e.g. user requested 360p on a 480p+ stream):
                // pick the lowest-resolution variant available rather than jumping up to 4K.
                return pool
                    .into_iter()
                    .min_by_key(|v| (v.height.unwrap_or(u32::MAX), v.bandwidth));
            }
        } else {
            let est_bw = estimated_bandwidth_cap_for_height(max_height);
            let within_bw: Vec<&HlsVariant> = pool
                .iter()
                .copied()
                .filter(|v| v.bandwidth <= est_bw)
                .collect();
            if !within_bw.is_empty() {
                pool = within_bw;
            } else {
                return pool.into_iter().min_by_key(|v| v.bandwidth);
            }
        }
    }

    if max_bandwidth_bps > 0 {
        if let Some(capped) = pool
            .iter()
            .copied()
            .filter(|v| v.bandwidth <= max_bandwidth_bps)
            .max_by_key(|v| (v.height.unwrap_or(0), hdr_rank(v), v.bandwidth))
        {
            return Some(capped);
        }
    }

    pool.into_iter()
        .max_by_key(|v| (v.height.unwrap_or(0), hdr_rank(v), v.bandwidth))
}

/// Maintains sliding-window state across live HLS playlist reloads,
/// starting near the live edge (`live_edge_segments`, default 2) to cut live latency.
pub struct HlsLiveTracker {
    highest_queued_seq: Option<u64>,
    init_map_uri: Option<String>,
    live_edge_segments: usize,
    pending: VecDeque<HlsSegment>,
}

impl HlsLiveTracker {
    pub fn new(live_edge_segments: usize) -> Self {
        Self {
            highest_queued_seq: None,
            init_map_uri: None,
            live_edge_segments: live_edge_segments.max(1),
            pending: VecDeque::new(),
        }
    }

    pub fn ingest_playlist(&mut self, media: &HlsMediaPlaylist) -> Result<(), FallbackReason> {
        if let Some(reason) = media.fallback_reason() {
            return Err(reason);
        }
        if media.segments.is_empty() {
            if media.is_endlist && self.highest_queued_seq.is_none() {
                return Err(FallbackReason::UnknownFormat);
            }
            return Ok(());
        }
        if self.highest_queued_seq.is_none() {
            self.init_map_uri.clone_from(&media.init_map_uri);
        } else if self.init_map_uri != media.init_map_uri {
            return Err(FallbackReason::FragmentedMp4Hls);
        }

        let slice: &[HlsSegment] = match self.highest_queued_seq {
            None if !media.is_endlist && media.segments.len() > self.live_edge_segments => {
                &media.segments[media.segments.len() - self.live_edge_segments..]
            }
            None => &media.segments[..],
            Some(last_seq) => {
                // Handle normal progression; if sequence jumped backwards cleanly (server restart), reset window.
                let last_avail = media.segments.last().map(|s| s.sequence).unwrap_or(0);
                if last_avail.saturating_add(5) < last_seq {
                    let start = media.segments.len().saturating_sub(self.live_edge_segments);
                    &media.segments[start..]
                } else {
                    let pos = media
                        .segments
                        .iter()
                        .position(|s| s.sequence > last_seq)
                        .unwrap_or(media.segments.len());
                    &media.segments[pos..]
                }
            }
        };

        for seg in slice {
            self.highest_queued_seq = Some(seg.sequence);
            self.pending.push_back(seg.clone());
        }
        Ok(())
    }

    /// The desktop players must accept the audio map before queueing any of its segments.
    pub fn ingest_external_audio(
        &mut self,
        url: &str,
        session: &mut crate::TsMediaSession,
        mut fetch: impl FnMut(&str) -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        let bytes = fetch(url)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "invalid_audio_playlist")?;
        if !text.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U") {
            return Err("invalid_audio_playlist".into());
        }
        let HlsManifest::Media(media) = parse_hls_manifest(url, text) else {
            return Err("invalid_audio_playlist".into());
        };
        if let Some(reason) = media.fallback_reason() {
            return Err(reason.as_code_str().into());
        }
        if self.highest_queued_seq.is_none() {
            if let Some(map) = &media.init_map_uri {
                if !session.set_external_audio_fmp4_init(&fetch(map)?) {
                    return Err("fmp4_hls".into());
                }
            }
        }
        self.ingest_playlist(&media).map_err(|r| r.as_code_str().into())
    }

    pub fn pop_next_segment(&mut self) -> Option<HlsSegment> {
        self.pending.pop_front()
    }

    /// Keep the shortest suffix covering the requested time at the live edge.
    /// A zero duration selects just the final segment. Return the retained duration.
    pub fn retain_tail(&mut self, seconds: f64) -> f64 {
        let mut duration = 0.0;
        let mut count = 0;
        for segment in self.pending.iter().rev() {
            duration += segment.duration_secs;
            count += 1;
            if duration + 0.001 >= seconds {
                break;
            }
        }
        self.pending.drain(..self.pending.len() - count);
        duration
    }

    pub fn queued_count(&self) -> usize {
        self.pending.len()
    }
}

pub fn resolve_relative_url(base_url: &str, reference: &str) -> String {
    let trimmed = reference.trim();
    let lower_ref = trimmed.to_ascii_lowercase();
    let lower_base = base_url.trim().to_ascii_lowercase();
    let base_is_remote = lower_base.starts_with("http://") || lower_base.starts_with("https://");
    if lower_ref.starts_with("http://") || lower_ref.starts_with("https://") {
        return trimmed.to_string();
    }
    if lower_ref.starts_with("file://") {
        // Never allow remote HTTP(S) manifests to redirect or resolve to local file:// URIs.
        if base_is_remote {
            return String::new();
        }
        return trimmed.to_string();
    }

    // Split scheme://authority from base_url
    if let Some(scheme_end) = base_url.find("://") {
        let scheme = &base_url[..scheme_end];
        if trimmed.starts_with("//") {
            return format!("{}:{}", scheme, trimmed);
        }
        let after_scheme = &base_url[scheme_end + 3..];
        let auth_len = after_scheme
            .find(['/', '?', '#'])
            .unwrap_or(after_scheme.len());
        let origin = &base_url[..scheme_end + 3 + auth_len];

        if trimmed.starts_with('/') {
            return format!("{}{}", origin, trimmed);
        }

        let base_no_query = base_url.split(['?', '#']).next().unwrap_or(base_url);
        let dir_end = base_no_query
            .rfind('/')
            .filter(|&idx| idx >= origin.len())
            .unwrap_or(origin.len());
        let base_dir = &base_no_query[..dir_end];
        return format!("{}/{}", base_dir.trim_end_matches('/'), trimmed);
    }

    trimmed.to_string()
}

fn split_hls_attributes(attrs: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut in_quotes = false;
    let mut start = 0usize;

    for (idx, ch) in attrs.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == ',' && !in_quotes {
            if let Some((k, v)) = attrs[start..idx].split_once('=') {
                out.push((k.trim(), v.trim()));
            }
            start = idx + 1;
        }
    }
    if start < attrs.len() {
        if let Some((k, v)) = attrs[start..].split_once('=') {
            out.push((k.trim(), v.trim()));
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsSubtitleRendition {
    pub group_id: String,
    pub name: String,
    pub language: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub uri: String,
}

/// Extracts `#EXT-X-MEDIA:TYPE=SUBTITLES` renditions from an HLS Master Multivariant manifest.
pub fn parse_hls_subtitle_renditions(base_url: &str, text: &str) -> Vec<HlsSubtitleRendition> {
    let mut out = Vec::new();
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);

    for raw in body.lines() {
        let line = raw.trim();
        let Some(attrs) = line.strip_prefix("#EXT-X-MEDIA:") else {
            continue;
        };
        let mut is_subtitles = false;
        let mut group_id = String::new();
        let mut name = String::new();
        let mut language = None;
        let mut is_default = false;
        let mut is_forced = false;
        let mut uri = None;

        for (k, v) in split_hls_attributes(attrs) {
            let unquoted = v.trim_matches('"');
            match k {
                "TYPE" => is_subtitles = unquoted.eq_ignore_ascii_case("SUBTITLES"),
                "GROUP-ID" => group_id = unquoted.to_string(),
                "NAME" => name = unquoted.to_string(),
                "LANGUAGE" => language = Some(unquoted.to_ascii_lowercase()),
                "DEFAULT" => is_default = unquoted.eq_ignore_ascii_case("YES"),
                "FORCED" => is_forced = unquoted.eq_ignore_ascii_case("YES"),
                "URI" => uri = Some(resolve_relative_url(base_url, unquoted)),
                _ => {}
            }
        }

        if is_subtitles {
            if let Some(u) = uri {
                if name.is_empty() {
                    name = language
                        .as_deref()
                        .unwrap_or("Subtitles")
                        .to_ascii_uppercase();
                }
                out.push(HlsSubtitleRendition {
                    group_id,
                    name,
                    language,
                    is_default,
                    is_forced,
                    uri: u,
                });
            }
        }
    }

    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsAudioRendition {
    pub group_id: String,
    pub name: String,
    pub language: Option<String>,
    pub channels: Option<u8>,
    pub is_default: bool,
    pub autoselect: bool,
    pub uri: String,
}

/// Extracts `#EXT-X-MEDIA:TYPE=AUDIO` renditions with external `URI`s from an HLS Master Multivariant manifest.
pub fn parse_hls_audio_renditions(base_url: &str, text: &str) -> Vec<HlsAudioRendition> {
    let mut renditions = audio_renditions(base_url, text);
    renditions.retain(|r| !r.uri.is_empty());
    renditions
}

fn audio_renditions(base_url: &str, text: &str) -> Vec<HlsAudioRendition> {
    let mut out = Vec::new();
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);

    'rendition: for raw in body.lines() {
        let line = raw.trim();
        let Some(attrs) = line.strip_prefix("#EXT-X-MEDIA:") else {
            continue;
        };
        let mut is_audio = false;
        let mut group_id = String::new();
        let mut name = String::new();
        let mut language = None;
        let mut channels = None;
        let mut is_default = false;
        let mut autoselect = false;
        let mut uri = None;

        for (k, v) in split_hls_attributes(attrs) {
            let unquoted = v.trim_matches('"').trim();
            match k {
                "TYPE" => is_audio = unquoted.eq_ignore_ascii_case("AUDIO"),
                "GROUP-ID" => group_id = unquoted.to_string(),
                "NAME" => name = unquoted.to_string(),
                "LANGUAGE" => {
                    if !unquoted.is_empty() {
                        language = Some(unquoted.to_ascii_lowercase());
                    }
                }
                "CHANNELS" => {
                    let ch_str = unquoted.split('/').next().unwrap_or("");
                    channels = ch_str.parse::<u8>().ok();
                }
                "DEFAULT" => is_default = unquoted.eq_ignore_ascii_case("YES"),
                "AUTOSELECT" => autoselect = unquoted.eq_ignore_ascii_case("YES"),
                "URI" => {
                    if unquoted.is_empty() {
                        continue 'rendition;
                    }
                    let resolved = resolve_relative_url(base_url, unquoted);
                    if resolved.is_empty() {
                        continue 'rendition;
                    }
                    uri = Some(resolved);
                }
                _ => {}
            }
        }

        if is_audio && !group_id.is_empty() {
            if name.is_empty() {
                name = language.as_deref().unwrap_or("Audio").to_ascii_uppercase();
            }
            out.push(HlsAudioRendition {
                group_id,
                name,
                language,
                channels,
                is_default,
                autoselect,
                uri: uri.unwrap_or_default(),
            });
        }
    }

    out
}
