// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Pure-Rust streaming ISO-BMFF / CMAF Fragmented MP4 (`fMP4`) demuxer for HLS `#EXT-X-MAP`
// (`ftyp` + `moov` init segments followed by `styp`/`moof` + `mdat` media fragments).
// Produces the exact same `PipelineEvent::{VideoFrame, AudioFrame}` stream as `MpegTsDemuxer`
// and `FlvDemuxer`, enabling native VideoToolbox / MediaCodec / D3D11 / GStreamer playback
// of modern CMAF / fMP4 HLS broadcasts without falling back to AVPlayer / ExoPlayer.

use std::collections::HashMap;

use crate::audio::{AudioCodec, AudioFormat, NormalizedAudioFrame};
use crate::pipeline::PipelineEvent;
use crate::probe::FallbackReason;
use crate::video::{
    HdrFormat, HdrStaticMetadata, NormalizedVideoFrame, VideoCodec, VideoColorimetry, VideoFormat,
};

const MAX_FMP4_BUFFER_BYTES: usize = 32 * 1024 * 1024;
// A trun using track defaults can declare samples without any per-sample bytes.
const MAX_FRAGMENT_SAMPLES: usize = 65_536;

#[derive(Debug, Clone)]
struct TrackDefaults {
    default_sample_duration: u32,
    default_sample_size: u32,
    default_sample_flags: u32,
}

impl Default for TrackDefaults {
    fn default() -> Self {
        Self {
            default_sample_duration: 0,
            default_sample_size: 0,
            default_sample_flags: 0,
        }
    }
}

#[derive(Debug, Clone)]
enum TrackKind {
    Video {
        format: VideoFormat,
        nal_length_size: usize,
        emitted_format: bool,
    },
    Audio {
        format: AudioFormat,
        emitted_format: bool,
    },
}

#[derive(Debug, Clone)]
struct TrackInfo {
    timescale: u32,
    defaults: TrackDefaults,
    last_end_dts: u64,
    kind: TrackKind,
}

#[derive(Debug, Clone)]
struct PendingSample {
    track_id: u32,
    offset_in_moof_base: i64,
    size: usize,
    pts_90k: i64,
    dts_90k: i64,
    is_keyframe: bool,
}

#[derive(Debug, Clone)]
struct PendingFragment {
    moof_to_mdat_offset: i64,
    samples: Vec<PendingSample>,
}

#[derive(Debug, Clone)]
struct ActiveMdat {
    total_len: usize,
    consumed_in_mdat: usize,
    moof_to_mdat_offset: i64,
    samples: Vec<PendingSample>,
    next_sample_idx: usize,
    had_samples: bool,
}

/// Returns `true` if `buf` begins with a valid ISO-BMFF / CMAF top-level box header
/// (`ftyp`, `styp`, `moov`, `moof`, `sidx`, `prft`, `free`, `skip`, `mdat`).
pub fn looks_like_fmp4(buf: &[u8]) -> bool {
    if buf.len() < 8 {
        return false;
    }
    let size = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]);
    if size != 1 && size < 8 {
        return false;
    }
    matches!(
        &buf[4..8],
        b"ftyp" | b"styp" | b"moov" | b"moof" | b"sidx" | b"prft" | b"emsg"
    )
}

/// Streaming ISO-BMFF / CMAF fMP4 demuxer.
pub struct Fmp4Demuxer {
    buf: Vec<u8>,
    tracks: HashMap<u32, TrackInfo>,
    pending_moof: Option<PendingFragment>,
    active_mdat: Option<ActiveMdat>,
    pub fragments_processed: u64,
}

impl Default for Fmp4Demuxer {
    fn default() -> Self {
        Self::new()
    }
}

impl Fmp4Demuxer {
    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(64 * 1024),
            tracks: HashMap::new(),
            pending_moof: None,
            active_mdat: None,
            fragments_processed: 0,
        }
    }

    /// Validate the entire map before replacing any active track configuration.
    pub(crate) fn from_init(mut bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_FMP4_BUFFER_BYTES {
            return None;
        }
        let mut demux = Self::new();
        while !bytes.is_empty() {
            let (kind, header, size) = parse_box_header(bytes)?;
            let body = bytes.get(header..size)?;
            match &kind {
                b"moov" if demux.tracks.is_empty() => demux.tracks = Self::parse_moov(body)?,
                b"moov" => return None,
                b"moof" | b"mdat" => return None,
                _ => {}
            }
            bytes = &bytes[size..];
        }
        (!demux.tracks.is_empty()).then_some(demux)
    }

    pub(crate) fn has_audio(&self) -> bool {
        self.tracks.values().any(|track| matches!(track.kind, TrackKind::Audio { .. }))
    }

    // A size-zero mdat ends at the segment EOF, even when the next segment shares its timeline.
    pub(crate) fn finish_segment(&mut self) {
        if self.active_mdat.as_ref().is_some_and(|m| m.total_len == usize::MAX && m.had_samples && m.next_sample_idx == m.samples.len()) {
            self.fragments_processed = self.fragments_processed.saturating_add(1);
        }
        self.pending_moof = None;
        self.active_mdat = None;
        self.buf.clear();
    }

    pub(crate) fn notify_segment_boundary(&mut self, discontinuity: bool) {
        if discontinuity {
            self.notify_discontinuity();
        } else {
            // An interrupted download may have skipped the previous segment's flush.
            self.finish_segment();
        }
    }

    /// Resets fragment state on HLS discontinuity while preserving `moov` track configs
    /// (unless a new `moov` init segment arrives and replaces them).
    pub fn notify_discontinuity(&mut self) {
        self.finish_segment();
        for tr in self.tracks.values_mut() {
            tr.last_end_dts = 0;
        }
    }

    /// Streams samples progressively from an in-flight `mdat` box as network chunks arrive.
    /// Returns `true` when the `mdat` box finishes so the caller can continue parsing subsequent boxes.
    fn drain_active_mdat(&mut self, events: &mut Vec<PipelineEvent>) -> bool {
        let Some(mut mdat) = self.active_mdat.take() else {
            return true;
        };

        let available_mdat_end = mdat
            .consumed_in_mdat
            .saturating_add(self.buf.len())
            .min(mdat.total_len);

        while mdat.next_sample_idx < mdat.samples.len() {
            let s = &mdat.samples[mdat.next_sample_idx];
            if s.size == 0 || s.size > MAX_FMP4_BUFFER_BYTES {
                mdat.next_sample_idx += 1;
                continue;
            }
            let rel_in_mdat = s.offset_in_moof_base - mdat.moof_to_mdat_offset;
            if rel_in_mdat < (mdat.consumed_in_mdat as i64) {
                mdat.next_sample_idx += 1;
                continue;
            }
            let start = rel_in_mdat as usize;
            let Some(end) = start.checked_add(s.size) else {
                mdat.next_sample_idx += 1;
                continue;
            };
            if end > mdat.total_len {
                mdat.next_sample_idx += 1;
                continue;
            }
            if end > available_mdat_end {
                break;
            }

            let buf_start = start - mdat.consumed_in_mdat;
            let buf_end = end - mdat.consumed_in_mdat;
            let sample_bytes = &self.buf[buf_start..buf_end];
            Self::emit_single_sample_into(&mut self.tracks, s, sample_bytes, events);
            mdat.next_sample_idx += 1;
        }

        if mdat.next_sample_idx < mdat.samples.len() {
            let next_s = &mdat.samples[mdat.next_sample_idx];
            let next_start = (next_s.offset_in_moof_base - mdat.moof_to_mdat_offset)
                .max(mdat.consumed_in_mdat as i64) as usize;
            let discard_to = next_start.min(available_mdat_end);
            let drop_n = discard_to.saturating_sub(mdat.consumed_in_mdat);
            if drop_n > 0 {
                self.buf.drain(..drop_n);
                mdat.consumed_in_mdat += drop_n;
            }
        } else {
            let remaining = mdat.total_len.saturating_sub(mdat.consumed_in_mdat);
            let drop_n = remaining.min(self.buf.len());
            if drop_n > 0 {
                self.buf.drain(..drop_n);
                mdat.consumed_in_mdat += drop_n;
            }
        }

        if mdat.consumed_in_mdat >= mdat.total_len {
            if mdat.had_samples {
                self.fragments_processed = self.fragments_processed.saturating_add(1);
            }
            true
        } else if self.buf.len() > MAX_FMP4_BUFFER_BYTES {
            // Protect against OOM if a malformed moof/mdat stalls drainage.
            self.buf.clear();
            self.pending_moof = None;
            true
        } else {
            self.active_mdat = Some(mdat);
            false
        }
    }

    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<PipelineEvent> {
        let mut events = Vec::new();
        if chunk.is_empty() {
            return events;
        }
        if self.buf.len().saturating_add(chunk.len()) > MAX_FMP4_BUFFER_BYTES {
            self.buf.clear();
            self.pending_moof = None;
            self.active_mdat = None;
            if chunk.len() > MAX_FMP4_BUFFER_BYTES {
                return events;
            }
        }
        self.buf.extend_from_slice(chunk);

        if self.active_mdat.is_some() && !self.drain_active_mdat(&mut events) {
            return events;
        }

        loop {
            let mut cursor = 0usize;
            let mut entered_streaming_mdat = false;

            while self.buf.len().saturating_sub(cursor) >= 8 {
                let slice = &self.buf[cursor..];
                let raw_size32 = be_u32(slice);
                if slice.len() < 16 && raw_size32 == 1 {
                    break; // Extended box length spans chunks.
                }
                let Some((box_type, header_len, parsed_total_len)) = parse_box_header(slice) else {
                    // Corrupt header: advance 1 byte to resync or drop buffer if unrecoverable
                    cursor += 1;
                    continue;
                };
                // Top-level streaming `mdat` with size32 == 0 extends to EOF across future chunks.
                let total_len = if &box_type == b"mdat" && raw_size32 == 0 {
                    usize::MAX
                } else {
                    parsed_total_len
                };

                if &box_type == b"mdat" {
                    if self.tracks.is_empty() {
                        events.push(PipelineEvent::FallbackToNativePlayer(
                            FallbackReason::FragmentedMp4Hls,
                        ));
                        self.buf.clear();
                        self.pending_moof = None;
                        self.active_mdat = None;
                        return events;
                    }
                    if total_len != usize::MAX && slice.len() >= total_len {
                        let box_bytes = &self.buf[cursor..cursor + total_len];
                        if let Some(frag) = self.pending_moof.take() {
                            Self::emit_fragment_samples_into(
                                &mut self.tracks,
                                &frag,
                                box_bytes,
                                header_len,
                                &mut events,
                            );
                            self.fragments_processed = self.fragments_processed.saturating_add(1);
                        }
                        cursor += total_len;
                        continue;
                    } else {
                        // Progressive streaming `mdat`: emit frames as soon as each sample's bytes arrive
                        // instead of stalling until the entire multi-megabyte `mdat` box downloads.
                        let (moof_to_mdat_offset, mut samples) =
                            if let Some(frag) = self.pending_moof.take() {
                                (frag.moof_to_mdat_offset, frag.samples)
                            } else {
                                (0i64, Vec::new())
                            };
                        let had_samples = !samples.is_empty();
                        samples.sort_by_key(|s| (s.offset_in_moof_base, s.dts_90k));
                        cursor += header_len;
                        self.active_mdat = Some(ActiveMdat {
                            total_len,
                            consumed_in_mdat: header_len,
                            moof_to_mdat_offset,
                            samples,
                            next_sample_idx: 0,
                            had_samples,
                        });
                        entered_streaming_mdat = true;
                        break;
                    }
                }

                if total_len > MAX_FMP4_BUFFER_BYTES {
                    self.buf.clear();
                    self.pending_moof = None;
                    return events;
                }
                if slice.len() < total_len {
                    break;
                }

                let box_bytes = &self.buf[cursor..cursor + total_len];
                let payload = &box_bytes[header_len..];

                let valid = match &box_type {
                    b"moof" if self.tracks.is_empty() => false,
                    b"moov" => {
                        self.tracks = Self::parse_moov(payload).unwrap_or_default();
                        self.pending_moof = None;
                        !self.tracks.is_empty()
                    }
                    b"moof" => {
                        if let Some((frag, end_dts_updates)) =
                            Self::parse_moof_from(&self.tracks, payload, total_len)
                        {
                            for (tid, end_dts) in end_dts_updates {
                                if let Some(tr) = self.tracks.get_mut(&tid) {
                                    tr.last_end_dts = end_dts;
                                }
                            }
                            self.pending_moof = Some(frag);
                            true
                        } else {
                            self.pending_moof = None;
                            false
                        }
                    }
                    _ => {
                        // Account for any box (e.g. `free`, `skip`, `emsg`) sitting between `moof` and `mdat`.
                        if let Some(ref mut frag) = self.pending_moof {
                            frag.moof_to_mdat_offset =
                                frag.moof_to_mdat_offset.saturating_add(total_len as i64);
                        }
                        true
                    }
                };
                if !valid {
                    events.push(PipelineEvent::FallbackToNativePlayer(
                        FallbackReason::FragmentedMp4Hls,
                    ));
                    self.buf.clear();
                    self.pending_moof = None;
                    self.active_mdat = None;
                    return events;
                }
                cursor += total_len;
            }

            if cursor > 0 {
                self.buf.drain(..cursor);
            }

            if entered_streaming_mdat {
                if self.drain_active_mdat(&mut events) {
                    continue;
                }
            }
            break;
        }

        events
    }

    fn parse_moov(payload: &[u8]) -> Option<HashMap<u32, TrackInfo>> {
        let mut trex_defaults: HashMap<u32, TrackDefaults> = HashMap::new();
        let mut new_tracks: HashMap<u32, TrackInfo> = HashMap::new();

        for (btype, body) in child_boxes(payload)? {
            if &btype == b"mvex" {
                for (mtype, mbody) in child_boxes(body)? {
                    if &mtype == b"trex" && mbody.len() >= 24 {
                        let track_id = be_u32(&mbody[4..8]);
                        let def_dur = be_u32(&mbody[12..16]);
                        let def_size = be_u32(&mbody[16..20]);
                        let def_flags = be_u32(&mbody[20..24]);
                        trex_defaults.insert(
                            track_id,
                            TrackDefaults {
                                default_sample_duration: def_dur,
                                default_sample_size: def_size,
                                default_sample_flags: def_flags,
                            },
                        );
                    }
                }
            } else if &btype == b"trak" {
                parse_trak_into(&mut new_tracks, body)?;
            }
        }

        for (tid, defs) in trex_defaults {
            if let Some(tr) = new_tracks.get_mut(&tid) {
                tr.defaults = defs;
            }
        }

        (!new_tracks.is_empty()).then_some(new_tracks)
    }

    fn parse_moof_from(
        tracks: &HashMap<u32, TrackInfo>,
        payload: &[u8],
        moof_size: usize,
    ) -> Option<(PendingFragment, Vec<(u32, u64)>)> {
        let mut samples = Vec::new();
        let mut end_dts_updates = Vec::new();

        for (btype, body) in child_boxes(payload)? {
            if &btype != b"traf" {
                continue;
            }

            let mut track_id: u32 = 0;
            let mut tf_def_dur: Option<u32> = None;
            let mut tf_def_size: Option<u32> = None;
            let mut tf_def_flags: Option<u32> = None;
            let mut base_decode_time: Option<u64> = None;
            let mut trun_boxes: Vec<&[u8]> = Vec::new();

            for (ttype, tbody) in child_boxes(body)? {
                match &ttype {
                    b"tfhd" if tbody.len() >= 8 => {
                        let flags = be_u24(&tbody[1..4]);
                        track_id = be_u32(&tbody[4..8]);
                        let mut off = 8usize;
                        if (flags & 0x000001) != 0 {
                            off += 8; // base-data-offset
                        }
                        if (flags & 0x000002) != 0 {
                            off += 4; // sample-description-index
                        }
                        if (flags & 0x000008) != 0 && off + 4 <= tbody.len() {
                            tf_def_dur = Some(be_u32(&tbody[off..off + 4]));
                            off += 4;
                        }
                        if (flags & 0x000010) != 0 && off + 4 <= tbody.len() {
                            tf_def_size = Some(be_u32(&tbody[off..off + 4]));
                            off += 4;
                        }
                        if (flags & 0x000020) != 0 && off + 4 <= tbody.len() {
                            tf_def_flags = Some(be_u32(&tbody[off..off + 4]));
                        }
                    }
                    b"tfdt" if tbody.len() >= 8 => {
                        let version = tbody[0];
                        if version == 1 && tbody.len() >= 12 {
                            base_decode_time = Some(be_u64(&tbody[4..12]));
                        } else {
                            base_decode_time = Some(be_u32(&tbody[4..8]) as u64);
                        }
                    }
                    b"trun" => {
                        trun_boxes.push(tbody);
                    }
                    _ => {}
                }
            }

            let Some(track) = tracks.get(&track_id) else {
                continue;
            };
            let timescale = track.timescale.max(1) as u64;
            let def_dur = tf_def_dur.unwrap_or(track.defaults.default_sample_duration);
            let def_size = tf_def_size.unwrap_or(track.defaults.default_sample_size);
            let def_flags = tf_def_flags.unwrap_or(track.defaults.default_sample_flags);
            let is_video = matches!(track.kind, TrackKind::Video { .. });

            // Fall back to the track's cumulative DTS when an encoder omits `tfdt`.
            let mut cur_dts = base_decode_time.unwrap_or(track.last_end_dts);
            let mut running_offset: i64 = (moof_size as i64) + 8;

            for tbody in trun_boxes {
                if tbody.len() < 8 {
                    continue;
                }
                let version = tbody[0];
                let flags = be_u24(&tbody[1..4]);
                let sample_count = be_u32(&tbody[4..8]) as usize;
                if sample_count > MAX_FRAGMENT_SAMPLES - samples.len() {
                    return None;
                }
                let mut off = 8usize;

                if (flags & 0x000001) != 0 {
                    if off + 4 > tbody.len() {
                        continue;
                    }
                    let data_offset = i32::from_be_bytes([
                        tbody[off],
                        tbody[off + 1],
                        tbody[off + 2],
                        tbody[off + 3],
                    ]) as i64;
                    running_offset = data_offset;
                    off += 4;
                }

                let first_sample_flags = if (flags & 0x000004) != 0 {
                    if off + 4 > tbody.len() {
                        continue;
                    }
                    let f = be_u32(&tbody[off..off + 4]);
                    off += 4;
                    Some(f)
                } else {
                    None
                };

                let has_dur = (flags & 0x000100) != 0;
                let has_size = (flags & 0x000200) != 0;
                let has_flags = (flags & 0x000400) != 0;
                let has_cto = (flags & 0x000800) != 0;

                for idx in 0..sample_count {
                    let dur = if has_dur {
                        if off + 4 > tbody.len() {
                            break;
                        }
                        let v = be_u32(&tbody[off..off + 4]);
                        off += 4;
                        v
                    } else {
                        def_dur
                    };

                    let size = if has_size {
                        if off + 4 > tbody.len() {
                            break;
                        }
                        let v = be_u32(&tbody[off..off + 4]) as usize;
                        off += 4;
                        v
                    } else {
                        def_size as usize
                    };

                    let sflags = if has_flags {
                        if off + 4 > tbody.len() {
                            break;
                        }
                        let v = be_u32(&tbody[off..off + 4]);
                        off += 4;
                        v
                    } else if idx == 0 {
                        first_sample_flags.unwrap_or(def_flags)
                    } else {
                        def_flags
                    };

                    let cto: i64 = if has_cto {
                        if off + 4 > tbody.len() {
                            break;
                        }
                        let v = if version == 0 {
                            be_u32(&tbody[off..off + 4]) as i64
                        } else {
                            i32::from_be_bytes([
                                tbody[off],
                                tbody[off + 1],
                                tbody[off + 2],
                                tbody[off + 3],
                            ]) as i64
                        };
                        off += 4;
                        v
                    } else {
                        0
                    };

                    let dts_90k = ((cur_dts as i128 * 90_000) / timescale as i128) as i64;
                    let pts_ticks = (cur_dts as i128) + (cto as i128);
                    let pts_90k = ((pts_ticks * 90_000) / timescale as i128) as i64;

                    // ISO-BMFF sample_flags: bit 16 (`0x0001_0000`) is `sample_is_non_sync_sample`,
                    // bits 24..26 (`sample_depends_on == 2`) indicates independent sync frame.
                    let is_keyframe = if !is_video {
                        true
                    } else if has_flags || first_sample_flags.is_some() || def_flags != 0 {
                        let non_sync = (sflags & 0x0001_0000) != 0;
                        let depends_on = (sflags >> 24) & 0x03;
                        !non_sync && (depends_on == 2 || depends_on == 0)
                    } else {
                        idx == 0
                    };

                    samples.push(PendingSample {
                        track_id,
                        offset_in_moof_base: running_offset,
                        size,
                        pts_90k,
                        dts_90k,
                        is_keyframe,
                    });

                    running_offset += size as i64;
                    cur_dts = cur_dts.saturating_add(dur as u64);
                }
            }
            end_dts_updates.push((track_id, cur_dts));
        }

        // Interleave multi-track samples in decode timestamp order
        samples.sort_by_key(|s| (s.dts_90k, s.offset_in_moof_base));

        Some((
            PendingFragment {
                moof_to_mdat_offset: moof_size as i64,
                samples,
            },
            end_dts_updates,
        ))
    }

    fn emit_single_sample_into(
        tracks: &mut HashMap<u32, TrackInfo>,
        s: &PendingSample,
        sample_bytes: &[u8],
        events: &mut Vec<PipelineEvent>,
    ) {
        let Some(track) = tracks.get_mut(&s.track_id) else {
            return;
        };

        match &mut track.kind {
            TrackKind::Video {
                format,
                nal_length_size,
                emitted_format,
            } => {
                let avcc_hvcc_data = if format.codec == VideoCodec::Av1 {
                    sample_bytes.to_vec()
                } else {
                    normalize_nal_lengths_to_4byte(sample_bytes, *nal_length_size)
                };
                if avcc_hvcc_data.is_empty() {
                    return;
                }
                let is_kf = s.is_keyframe
                    || (format.codec != VideoCodec::Av1
                        && avcc_contains_idr(&avcc_hvcc_data, format.codec));

                let new_format = if !*emitted_format {
                    *emitted_format = true;
                    Some(format.clone())
                } else {
                    None
                };

                events.push(PipelineEvent::VideoFrame(NormalizedVideoFrame {
                    codec: format.codec,
                    avcc_hvcc_data,
                    pts_90k: s.pts_90k,
                    dts_90k: s.dts_90k,
                    is_keyframe: is_kf,
                    new_format,
                }));
            }
            TrackKind::Audio {
                format,
                emitted_format,
            } => {
                let new_format = if !*emitted_format {
                    *emitted_format = true;
                    Some(format.clone())
                } else {
                    None
                };
                events.push(PipelineEvent::AudioFrame(NormalizedAudioFrame {
                    codec: format.codec,
                    data: sample_bytes.to_vec(),
                    pts_90k: s.pts_90k,
                    sample_count: format.samples_per_frame,
                    new_format,
                }));
            }
        }
    }

    fn emit_fragment_samples_into(
        tracks: &mut HashMap<u32, TrackInfo>,
        frag: &PendingFragment,
        mdat_box: &[u8],
        mdat_header_len: usize,
        events: &mut Vec<PipelineEvent>,
    ) {
        for s in &frag.samples {
            if s.size == 0 {
                continue;
            }
            // `offset_in_moof_base` is relative to the start of the `moof` box.
            // The `mdat` box begins at `frag.moof_to_mdat_offset` bytes after `moof`.
            let rel_in_mdat_box = s.offset_in_moof_base - frag.moof_to_mdat_offset;
            if rel_in_mdat_box < (mdat_header_len as i64) {
                continue;
            }
            let start = rel_in_mdat_box as usize;
            let Some(end) = start.checked_add(s.size) else {
                continue;
            };
            if end > mdat_box.len() {
                continue;
            }
            let sample_bytes = &mdat_box[start..end];
            Self::emit_single_sample_into(tracks, s, sample_bytes, events);
        }
    }
}

// ============================================================================
// ISO-BMFF Box Parsers (`trak` / `mdia` / `stsd` / `avcC` / `hvcC` / `esds`)
// ============================================================================

fn parse_box_header(buf: &[u8]) -> Option<([u8; 4], usize, usize)> {
    if buf.len() < 8 {
        return None;
    }
    let size32 = be_u32(&buf[0..4]);
    let btype = [buf[4], buf[5], buf[6], buf[7]];
    if size32 == 1 {
        if buf.len() < 16 {
            return None;
        }
        let size64 = be_u64(&buf[8..16]);
        let total = usize::try_from(size64).ok()?;
        if total < 16 {
            return None;
        }
        Some((btype, 16, total))
    } else if size32 == 0 {
        Some((btype, 8, buf.len()))
    } else {
        let total = size32 as usize;
        if total < 8 {
            return None;
        }
        Some((btype, 8, total))
    }
}

fn child_boxes(mut buf: &[u8]) -> Option<Vec<([u8; 4], &[u8])>> {
    let mut out = Vec::new();
    while !buf.is_empty() {
        let (btype, hdr, total) = parse_box_header(buf)?;
        out.push((btype, buf.get(hdr..total)?));
        buf = &buf[total..];
    }
    Some(out)
}

fn parse_trak_into(tracks: &mut HashMap<u32, TrackInfo>, trak_body: &[u8]) -> Option<()> {
    let mut track_id: u32 = 0;
    let mut timescale: u32 = 0;
    let mut handler_type: [u8; 4] = [0; 4];
    let mut stsd_body: Option<&[u8]> = None;

    for (btype, body) in child_boxes(trak_body)? {
        if &btype == b"tkhd" && body.len() >= 20 {
            let version = body[0];
            track_id = if version == 1 && body.len() >= 28 {
                be_u32(&body[20..24])
            } else {
                be_u32(&body[12..16])
            };
        } else if &btype == b"mdia" {
            for (mtype, mbody) in child_boxes(body)? {
                match &mtype {
                    b"mdhd" if mbody.len() >= 20 => {
                        let version = mbody[0];
                        timescale = if version == 1 && mbody.len() >= 24 {
                            be_u32(&mbody[20..24])
                        } else {
                            be_u32(&mbody[12..16])
                        };
                    }
                    b"hdlr" if mbody.len() >= 12 => {
                        handler_type.copy_from_slice(&mbody[8..12]);
                    }
                    b"minf" => {
                        for (minf_t, minf_b) in child_boxes(mbody)? {
                            if &minf_t == b"stbl" {
                                for (st_t, st_b) in child_boxes(minf_b)? {
                                    if &st_t == b"stsd" {
                                        stsd_body = Some(st_b);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    if handler_type == [0; 4] || track_id == 0 || tracks.contains_key(&track_id) {
        return None;
    }
    if !matches!(&handler_type, b"vide" | b"soun") {
        return Some(());
    }
    let stsd = stsd_body?;
    if timescale == 0 || stsd.len() < 16 || be_u32(&stsd[4..8]) != 1 {
        return None;
    }
    let entries = child_boxes(&stsd[8..])?;
    let [(entry_type, entry_body)] = entries.as_slice() else {
        return None;
    };
    let kind = if &handler_type == b"vide" {
        let (format, nal_length_size) = parse_video_sample_entry(entry_type, entry_body)?;
        TrackKind::Video {
            format,
            nal_length_size,
            emitted_format: false,
        }
    } else {
        TrackKind::Audio {
            format: parse_audio_sample_entry(entry_type, entry_body)?,
            emitted_format: false,
        }
    };
    tracks.insert(
        track_id,
        TrackInfo {
            timescale,
            defaults: TrackDefaults::default(),
            last_end_dts: 0,
            kind,
        },
    );
    Some(())
}

fn read_nal<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = u16::from_be_bytes(data.get(..2)?.try_into().ok()?) as usize;
    let nal = data.get(2..2 + len)?;
    *data = &data[2 + len..];
    (!nal.is_empty()).then_some(nal)
}

fn parse_video_sample_entry(entry_type: &[u8; 4], body: &[u8]) -> Option<(VideoFormat, usize)> {
    // VisualSampleEntry fixed fields are 78 bytes before child boxes:
    // 6 reserved + 2 data_ref_idx + 16 pre_defined/reserved + 2 width + 2 height + 50 misc = 78
    if body.len() < 78 {
        return None;
    }
    let width = u16::from_be_bytes([body[24], body[25]]) as u32;
    let height = u16::from_be_bytes([body[26], body[27]]) as u32;
    let children = &body[78..];

    let codec = match entry_type {
        b"avc1" | b"avc3" => VideoCodec::H264,
        b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" => VideoCodec::Hevc,
        b"av01" | b"dav1" => VideoCodec::Av1,
        _ => return None,
    };

    let mut nal_length_size = 4usize;
    let mut profile_idc = 0u8;
    let mut level_idc = 0u8;
    let mut bit_depth = 8u8;
    let mut parameter_sets: Vec<Vec<u8>> = Vec::new();
    let mut colorimetry = VideoColorimetry {
        color_primaries: 1,
        transfer_characteristics: 1,
        matrix_coefficients: 1,
        full_range: false,
    };
    let mut hdr_static = HdrStaticMetadata::default();
    let mut dovi_profile: Option<u8> = None;

    let mut configured = false;
    for (ctype, cbody) in child_boxes(children)? {
        match &ctype {
            b"avcC" if codec == VideoCodec::H264 && cbody.len() >= 7 => {
                configured = true;
                profile_idc = cbody[1];
                level_idc = cbody[3];
                nal_length_size = ((cbody[4] & 0x03) as usize) + 1;
                let num_sps = cbody[5] & 0x1F;
                let mut data = &cbody[6..];
                for _ in 0..num_sps {
                    parameter_sets.push(read_nal(&mut data)?.to_vec());
                }
                let (&num_pps, rest) = data.split_first()?;
                data = rest;
                if entry_type == b"avc1" && (num_sps == 0 || num_pps == 0) {
                    return None;
                }
                for _ in 0..num_pps {
                    parameter_sets.push(read_nal(&mut data)?.to_vec());
                }
            }
            b"hvcC" if codec == VideoCodec::Hevc && cbody.len() >= 23 => {
                configured = true;
                profile_idc = cbody[1] & 0x1F;
                level_idc = cbody[12];
                bit_depth = (cbody[17] & 0x07).saturating_add(8);
                nal_length_size = ((cbody[21] & 0x03) as usize) + 1;
                let mut data = &cbody[23..];
                let mut required = [false; 3];
                for _ in 0..cbody[22] {
                    let header = data.get(..3)?;
                    let nal_type = header[0] & 0x3F;
                    let count = u16::from_be_bytes([header[1], header[2]]);
                    data = &data[3..];
                    for _ in 0..count {
                        let nal = read_nal(&mut data)?;
                        if (32..=34).contains(&nal_type) {
                            required[(nal_type - 32) as usize] = true;
                            parameter_sets.push(nal.to_vec());
                        }
                    }
                }
                if matches!(entry_type, b"hvc1" | b"dvh1") && !required.iter().all(|v| *v) {
                    return None;
                }
            }
            b"av1C" if codec == VideoCodec::Av1 && cbody.len() >= 4 => {
                configured = true;
                profile_idc = (cbody[1] >> 5) & 0x07;
                level_idc = cbody[1] & 0x1F;
                let high_bitdepth = (cbody[2] & 0x40) != 0;
                let twelve_bit = (cbody[2] & 0x20) != 0;
                bit_depth = if twelve_bit {
                    12
                } else if high_bitdepth {
                    10
                } else {
                    8
                };
                if cbody.len() > 4 {
                    parameter_sets.push(cbody[4..].to_vec());
                }
            }
            b"colr" if cbody.len() >= 11 && &cbody[0..4] == b"nclx" => {
                colorimetry.color_primaries = u16::from_be_bytes([cbody[4], cbody[5]]) as u8;
                colorimetry.transfer_characteristics =
                    u16::from_be_bytes([cbody[6], cbody[7]]) as u8;
                colorimetry.matrix_coefficients = u16::from_be_bytes([cbody[8], cbody[9]]) as u8;
                colorimetry.full_range = (cbody[10] & 0x80) != 0;
            }
            b"mdcv" if cbody.len() >= 24 => {
                let mut mdcv_24b = [0u8; 24];
                mdcv_24b.copy_from_slice(&cbody[0..24]);
                hdr_static.mdcv_24b = Some(mdcv_24b);
                hdr_static.max_mastering_luminance_nits = be_u32(&cbody[16..20]) / 10_000;
                hdr_static.min_mastering_luminance_0_0001_nits = be_u32(&cbody[20..24]);
            }
            b"clli" if cbody.len() >= 4 => {
                hdr_static.max_cll = u16::from_be_bytes([cbody[0], cbody[1]]);
                hdr_static.max_fall = u16::from_be_bytes([cbody[2], cbody[3]]);
            }
            b"dvcC" | b"dvvC" | b"dvwC" if cbody.len() >= 4 => {
                let prof = (cbody[2] >> 1) & 0x7F;
                dovi_profile = Some(prof);
            }
            _ => {}
        }
    }
    if !configured {
        return None;
    }

    let hdr_format = if let Some(p) = dovi_profile {
        if crate::video::is_supported_single_layer_dovi_profile(Some(p)) {
            HdrFormat::DolbyVision
        } else if colorimetry.transfer_characteristics == 16 {
            HdrFormat::Hdr10
        } else {
            HdrFormat::Sdr
        }
    } else if colorimetry.transfer_characteristics == 16 {
        HdrFormat::Hdr10
    } else if colorimetry.transfer_characteristics == 18 {
        HdrFormat::Hlg
    } else {
        HdrFormat::Sdr
    };

    if hdr_format.is_hdr() && bit_depth < 10 {
        bit_depth = 10;
    }

    Some((
        VideoFormat {
            codec,
            width,
            height,
            bit_depth,
            is_interlaced: false,
            profile_idc,
            level_idc,
            hdr_format,
            dolby_vision_profile: dovi_profile,
            colorimetry,
            hdr_static,
            parameter_sets,
        },
        nal_length_size,
    ))
}

fn parse_audio_sample_entry(entry_type: &[u8; 4], body: &[u8]) -> Option<AudioFormat> {
    // AudioSampleEntry fixed header is 28 bytes before child boxes:
    // 6 reserved + 2 data_ref_idx + 8 reserved + 2 channelcount + 2 samplesize + 4 pre_defined + 4 samplerate(16.16)
    if body.len() < 28 {
        return None;
    }
    let mut channels = u16::from_be_bytes([body[16], body[17]]) as u8;
    let bit_depth = u16::from_be_bytes([body[18], body[19]]) as u8;
    let mut sample_rate = (be_u32(&body[24..28]) >> 16) as u32;
    let children = &body[28..];

    match entry_type {
        b"mp4a" => {
            let mut magic_cookie = Vec::new();
            for (ctype, cbody) in child_boxes(children)? {
                if &ctype == b"esds" && cbody.len() > 4 {
                    if let Some(asc) = extract_asc_from_esds(&cbody[4..]) {
                        magic_cookie = asc;
                    }
                }
            }
            let mut codec = AudioCodec::AacLc;
            if magic_cookie.len() < 2 {
                return None;
            }
            let aot = (magic_cookie[0] >> 3) & 0x1F;
            if aot == 5 {
                codec = AudioCodec::HeAacV1;
            } else if aot == 29 {
                codec = AudioCodec::HeAacV2;
            }
            let sr_idx =
                (((magic_cookie[0] & 0x07) << 1) | ((magic_cookie[1] >> 7) & 0x01)) as usize;
            const SR_TABLE: [u32; 13] = [
                96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000,
                7350,
            ];
            if sr_idx < SR_TABLE.len() {
                sample_rate = SR_TABLE[sr_idx];
            }
            let ch_cfg = (magic_cookie[1] >> 3) & 0x0F;
            if ch_cfg > 0 {
                channels = if ch_cfg == 7 { 8 } else { ch_cfg };
            }
            Some(AudioFormat {
                codec,
                sample_rate: if sample_rate == 0 { 48_000 } else { sample_rate },
                channels: channels.max(1),
                bit_depth: if bit_depth == 0 { 16 } else { bit_depth },
                samples_per_frame: 1024,
                magic_cookie,
            })
        }
        b"ac-3" => {
            let mut cookie = Vec::new();
            for (ctype, cbody) in child_boxes(children)? {
                if &ctype == b"dac3" {
                    cookie = cbody.to_vec();
                }
            }
            if cookie.len() < 3 {
                return None;
            }
            Some(AudioFormat {
                codec: AudioCodec::Ac3,
                sample_rate: if sample_rate == 0 { 48_000 } else { sample_rate },
                channels: channels.max(2),
                bit_depth: 16,
                samples_per_frame: 1536,
                magic_cookie: cookie,
            })
        }
        b"ec-3" => {
            let mut cookie = Vec::new();
            for (ctype, cbody) in child_boxes(children)? {
                if &ctype == b"dec3" {
                    cookie = cbody.to_vec();
                }
            }
            if cookie.len() < 5 {
                return None;
            }
            Some(AudioFormat {
                codec: AudioCodec::Eac3,
                sample_rate: if sample_rate == 0 { 48_000 } else { sample_rate },
                channels: channels.max(2),
                bit_depth: 16,
                samples_per_frame: 1536,
                magic_cookie: cookie,
            })
        }
        b"Opus" => {
            let mut cookie = Vec::new();
            for (ctype, cbody) in child_boxes(children)? {
                if &ctype == b"dOps" && cbody.len() >= 11 {
                    // Convert MP4 `dOps` (big-endian fields) to RFC 7845 `OpusHead` (little-endian fields).
                    let pre_skip = u16::from_be_bytes([cbody[2], cbody[3]]);
                    let input_sr = u32::from_be_bytes([cbody[4], cbody[5], cbody[6], cbody[7]]);
                    let output_gain = i16::from_be_bytes([cbody[8], cbody[9]]);
                    let mapping_family = cbody[10];
                    let extra_mapping = if mapping_family != 0 && cbody.len() > 11 {
                        &cbody[11..]
                    } else {
                        &[]
                    };
                    let mut head = Vec::with_capacity(19 + extra_mapping.len());
                    head.extend_from_slice(b"OpusHead");
                    head.push(1);
                    head.push(cbody[1]);
                    head.extend_from_slice(&pre_skip.to_le_bytes());
                    head.extend_from_slice(&input_sr.to_le_bytes());
                    head.extend_from_slice(&output_gain.to_le_bytes());
                    head.push(mapping_family);
                    head.extend_from_slice(extra_mapping);
                    cookie = head;
                }
            }
            if cookie.len() < 19 {
                return None;
            }
            Some(AudioFormat {
                codec: AudioCodec::Opus,
                sample_rate: 48_000,
                channels: channels.max(2),
                bit_depth: 16,
                samples_per_frame: 960,
                magic_cookie: cookie,
            })
        }
        _ => None,
    }
}

/// Extracts ISO 14496-3 `AudioSpecificConfig` (tag `0x05`) from an `esds` descriptor payload.
fn extract_asc_from_esds(data: &[u8]) -> Option<Vec<u8>> {
    extract_asc_from_esds_depth(data, 0)
}

fn extract_asc_from_esds_depth(mut data: &[u8], depth: usize) -> Option<Vec<u8>> {
    // ISO 14496-1 hierarchy is ES_Descriptor (0x03) -> DecoderConfigDescriptor (0x04) -> DecoderSpecificInfo (0x05).
    // Bound recursion strictly so crafted nested descriptors cannot overflow the call stack.
    if depth > 8 {
        return None;
    }
    while !data.is_empty() {
        let tag = data[0];
        data = &data[1..];
        let mut len: usize = 0;
        for _ in 0..4 {
            if data.is_empty() {
                return None;
            }
            let b = data[0];
            data = &data[1..];
            len = (len << 7) | ((b & 0x7F) as usize);
            if (b & 0x80) == 0 {
                break;
            }
        }
        if len > data.len() {
            return None;
        }
        let body = &data[..len];
        match tag {
            0x03 => {
                // ES_Descriptor: 2-byte ES_ID + 1-byte flags + optional fields
                if body.len() < 3 {
                    return None;
                }
                let flags = body[2];
                let mut off = 3usize;
                if (flags & 0x80) != 0 {
                    off += 2;
                }
                if (flags & 0x40) != 0 && off < body.len() {
                    let url_len = body[off] as usize;
                    off += 1 + url_len;
                }
                if (flags & 0x20) != 0 {
                    off += 2;
                }
                if off <= body.len() {
                    if let Some(asc) = extract_asc_from_esds_depth(&body[off..], depth + 1) {
                        return Some(asc);
                    }
                }
            }
            0x04 => {
                // DecoderConfigDescriptor: 13-byte fixed header before child descriptors
                if body.len() > 13 {
                    if let Some(asc) = extract_asc_from_esds_depth(&body[13..], depth + 1) {
                        return Some(asc);
                    }
                }
            }
            0x05 => {
                return Some(body.to_vec());
            }
            _ => {}
        }
        data = &data[len..];
    }
    None
}

fn normalize_nal_lengths_to_4byte(sample: &[u8], nal_length_size: usize) -> Vec<u8> {
    if nal_length_size == 4 {
        return sample.to_vec();
    }
    if nal_length_size == 0 || nal_length_size > 4 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(sample.len() + 16);
    let mut pos = 0usize;
    while pos + nal_length_size <= sample.len() {
        let mut nal_len: usize = 0;
        for i in 0..nal_length_size {
            nal_len = (nal_len << 8) | (sample[pos + i] as usize);
        }
        pos += nal_length_size;
        if nal_len == 0 || nal_len > sample.len() - pos {
            break;
        }
        out.extend_from_slice(&(nal_len as u32).to_be_bytes());
        out.extend_from_slice(&sample[pos..pos + nal_len]);
        pos += nal_len;
    }
    out
}

fn avcc_contains_idr(avcc: &[u8], codec: VideoCodec) -> bool {
    let mut pos = 0usize;
    while pos + 4 <= avcc.len() {
        let len = be_u32(&avcc[pos..pos + 4]) as usize;
        pos += 4;
        if len == 0 || len > avcc.len() - pos {
            break;
        }
        let b0 = avcc[pos];
        match codec {
            VideoCodec::H264 => {
                if (b0 & 0x1F) == 5 {
                    return true;
                }
            }
            VideoCodec::Hevc => {
                let nal_type = (b0 >> 1) & 0x3F;
                if (16..=21).contains(&nal_type) {
                    return true;
                }
            }
            VideoCodec::Av1 => return true,
        }
        pos += len;
    }
    false
}

#[inline]
fn be_u24(b: &[u8]) -> u32 {
    ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32)
}

#[inline]
fn be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

#[inline]
fn be_u64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}
