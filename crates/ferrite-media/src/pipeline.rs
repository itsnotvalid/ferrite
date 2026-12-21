// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::audio::{BroadcastAudioFramer, NormalizedAudioFrame};
use crate::flv::FlvDemuxer;
use crate::probe::{probe_stream, ContainerFormat, EngineRoute, FallbackReason};
use crate::rtp_udp::{RtpReorderBuffer, RtpReorderStats};
use crate::ts::{AudioTrackInfo, DemuxPacket, MpegTsDemuxer, TsDemuxStats};
use crate::video::{NormalizedVideoFrame, VideoBitstreamNormalizer};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineEvent {
    VideoFrame(NormalizedVideoFrame),
    AudioFrame(NormalizedAudioFrame),
    FallbackToNativePlayer(FallbackReason),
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
}

/// Unified push/datagram media session supporting:
/// - Raw HTTP-TS, HLS-TS, and disguised-image TS segments
/// - HTTP-FLV & Enhanced RTMP/FLV (`AVC`, `HEVC`, `AV1`, `Dolby Vision`, + `AAC`/`HE-AAC`/`E-AC-3`/`AC-4`/`Opus`/`FLAC`/`MP3`/`LPCM`)
/// - UDP / RTP multicast & unicast datagrams with 16-bit sequence reordering
/// - 7 HDR electro-optical & dynamic formats (`SDR`, `HLG`, `HDR10`, `HDR10+`, `Dolby Vision`, `HDR Vivid`, `SL-HDR`)
/// - 15 audio formats + multi-track MPEG-TS PMT audio discovery and live track switching
pub struct TsMediaSession {
    url: String,
    mode: ActiveDemuxMode,
    demuxer: MpegTsDemuxer,
    rtp_reorder: RtpReorderBuffer,
    video_norm: Option<VideoBitstreamNormalizer>,
    audio_framer: BroadcastAudioFramer,
    rate_ctrl: LiveRateController,
    bytes_received: u64,
    video_frames_emitted: u64,
    audio_frames_emitted: u64,
}

impl TsMediaSession {
    pub fn new(url: &str, target_buffer_ms: f64) -> Self {
        Self {
            url: url.to_string(),
            mode: ActiveDemuxMode::Undecided,
            demuxer: MpegTsDemuxer::new(),
            rtp_reorder: RtpReorderBuffer::new(16),
            video_norm: None,
            audio_framer: BroadcastAudioFramer::new(),
            rate_ctrl: LiveRateController::new(target_buffer_ms),
            bytes_received: 0,
            video_frames_emitted: 0,
            audio_frames_emitted: 0,
        }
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
            if let Some(track) = self.demuxer.audio_tracks().get(index) {
                self.audio_framer.set_atmos_hint(track.is_atmos);
            }
            true
        } else {
            false
        }
    }

    pub fn notify_segment_boundary(&mut self, discontinuity: bool) {
        self.demuxer.notify_segment_boundary(discontinuity);
        if discontinuity {
            if let Some(ref mut vn) = self.video_norm {
                vn.reset_on_discontinuity();
            }
            self.rate_ctrl.reset();
        }
    }

    /// Feeds an ordered TCP/HTTP chunk (MPEG-TS or HTTP-FLV).
    pub fn push_chunk(&mut self, chunk: &[u8]) -> Vec<PipelineEvent> {
        let mut events = Vec::new();
        if chunk.is_empty() {
            return events;
        }
        self.bytes_received += chunk.len() as u64;

        if matches!(self.mode, ActiveDemuxMode::Undecided) {
            if chunk.len() >= 4 && &chunk[..4] == b"FLV\x01" {
                self.mode = ActiveDemuxMode::Flv(FlvDemuxer::new());
            } else if chunk.len() >= 16 {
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
                        PipelineEvent::VideoFrame(_) => self.video_frames_emitted += 1,
                        PipelineEvent::AudioFrame(_) => self.audio_frames_emitted += 1,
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
        if let ActiveDemuxMode::Flv(ref flv) = self.mode {
            s.packets_processed = flv.tags_processed;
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
                        self.video_frames_emitted += 1;
                        events.push(PipelineEvent::VideoFrame(frame));
                    }
                }
                DemuxPacket::AudioPes {
                    codec,
                    pts_90k,
                    payload,
                } => {
                    for aframe in self.audio_framer.push_pes(codec, &payload, pts_90k) {
                        self.audio_frames_emitted += 1;
                        events.push(PipelineEvent::AudioFrame(aframe));
                    }
                }
                DemuxPacket::UnsupportedCodec { description, .. } => {
                    events.push(PipelineEvent::FallbackToNativePlayer(
                        FallbackReason::UnsupportedCodec(description.to_string()),
                    ));
                }
            }
        }
    }
}
