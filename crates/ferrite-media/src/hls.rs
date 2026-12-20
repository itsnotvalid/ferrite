// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq)]
pub struct HlsVariant {
    pub uri: String,
    pub bandwidth: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f32>,
    pub codecs: Option<String>,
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
    pub segments: Vec<HlsSegment>,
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
                        "FRAME-RATE" => frame_rate = v.parse::<f32>().ok(),
                        "CODECS" => codecs = Some(v.trim_matches('"').to_string()),
                        _ => {}
                    }
                }

                variants.push(HlsVariant {
                    uri: resolve_relative_url(base_url, line),
                    bandwidth,
                    width,
                    height,
                    frame_rate,
                    codecs,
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
                    target_duration_secs = td.max(0.5);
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
            if line.starts_with("#EXT-X-MAP:") {
                has_fmp4_init_map = true;
                continue;
            }
            if let Some(v) = line.strip_prefix("#EXTINF:") {
                let dur_str = v.split(',').next().unwrap_or(v).trim();
                pending_duration = Some(dur_str.parse::<f64>().unwrap_or(target_duration_secs));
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
            next_seq += 1;
        }

        HlsManifest::Media(HlsMediaPlaylist {
            target_duration_secs,
            media_sequence,
            is_endlist,
            is_encrypted,
            has_fmp4_init_map,
            segments,
        })
    }
}

/// Picks the best hardware-decodable variant (H.264 / HEVC) up to `max_bandwidth_bps` (0 = unlimited).
pub fn select_best_variant(variants: &[HlsVariant], max_bandwidth_bps: u64) -> Option<&HlsVariant> {
    if variants.is_empty() {
        return None;
    }
    let compatible = variants.iter().filter(|v| {
        v.codecs.as_deref().map_or(true, |c| {
            let lower = c.to_ascii_lowercase();
            // Prefer AVC/HEVC or unspecified codecs for our Phase 1 TS hardware pipeline
            lower.contains("avc1")
                || lower.contains("hvc1")
                || lower.contains("hev1")
                || (!lower.contains("vp09") && !lower.contains("av01"))
        })
    });

    let candidates: Vec<&HlsVariant> = compatible.collect();
    let pool: &[&HlsVariant] = if candidates.is_empty() {
        return variants.iter().max_by_key(|v| v.bandwidth);
    } else {
        &candidates
    };

    if max_bandwidth_bps > 0 {
        if let Some(capped) = pool
            .iter()
            .copied()
            .filter(|v| v.bandwidth <= max_bandwidth_bps)
            .max_by_key(|v| (v.height.unwrap_or(0), v.bandwidth))
        {
            return Some(capped);
        }
    }

    pool.iter()
        .copied()
        .max_by_key(|v| (v.height.unwrap_or(0), v.bandwidth))
}

/// Maintains sliding-window state across live HLS playlist reloads,
/// starting near the live edge (`live_edge_segments`, default 2) to cut live latency.
pub struct HlsLiveTracker {
    highest_queued_seq: Option<u64>,
    live_edge_segments: usize,
    pending: VecDeque<HlsSegment>,
}

impl HlsLiveTracker {
    pub fn new(live_edge_segments: usize) -> Self {
        Self {
            highest_queued_seq: None,
            live_edge_segments: live_edge_segments.max(1),
            pending: VecDeque::new(),
        }
    }

    pub fn ingest_playlist(&mut self, media: &HlsMediaPlaylist) {
        if media.segments.is_empty() {
            return;
        }

        let slice: &[HlsSegment] = match self.highest_queued_seq {
            None if !media.is_endlist && media.segments.len() > self.live_edge_segments => {
                &media.segments[media.segments.len() - self.live_edge_segments..]
            }
            None => &media.segments[..],
            Some(last_seq) => {
                // Handle normal progression; if sequence jumped backwards cleanly (server restart), reset window.
                let last_avail = media.segments.last().map(|s| s.sequence).unwrap_or(0);
                if last_avail + 5 < last_seq {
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
    }

    pub fn pop_next_segment(&mut self) -> Option<HlsSegment> {
        self.pending.pop_front()
    }

    pub fn queued_count(&self) -> usize {
        self.pending.len()
    }
}

pub fn resolve_relative_url(base_url: &str, reference: &str) -> String {
    let trimmed = reference.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("file://")
    {
        return trimmed.to_string();
    }

    // Split scheme://authority from base_url
    if let Some(scheme_end) = base_url.find("://") {
        let after_scheme = &base_url[scheme_end + 3..];
        let auth_len = after_scheme
            .find('/')
            .unwrap_or(after_scheme.len());
        let origin = &base_url[..scheme_end + 3 + auth_len];

        if trimmed.starts_with('/') {
            return format!("{}{}", origin, trimmed);
        }

        let base_no_query = base_url.split('?').next().unwrap_or(base_url);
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
