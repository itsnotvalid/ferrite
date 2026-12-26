// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

pub mod audio;
pub mod bitreader;
pub mod containers;
pub mod flv;
pub mod fmp4;
pub mod hls;
pub mod mpv_backend;
pub mod pipeline;
pub mod probe;
pub mod rtp_udp;
pub mod subtitles;
pub mod ts;
pub mod video;

pub use audio::{
    pack_iec61937_burst, AdtsAudioFramer, AudioCodec, AudioFormat, BroadcastAudioFramer,
    NormalizedAudioFrame,
};
pub use containers::{
    classify_media_path_or_magic, detect_disc_encryption, extract_extension,
    inspect_container_bytes, inspect_container_with_symphonia, inspect_ebml_mkv,
    inspect_isobmff_mp4, is_audio_extension, is_iso_or_udf_magic, is_media_extension,
    is_mpeg_ps_vob_css_scrambled, is_playlist_extension, is_subtitle_extension,
    is_video_extension, parse_strm_pointer, resolve_disc_folder, resolve_unencrypted_disc_title,
    ChapterMarker, ContainerMetadata, ContainerTrack, DiscEncryptionStatus, MediaFileInspection,
    MediaStreamKind, StrmPointer, AUDIO_EXTENSIONS, PLAYLIST_EXTENSIONS, SUBTITLE_EXTENSIONS,
    VIDEO_EXTENSIONS, VVC_ENABLED,
};
pub use flv::FlvDemuxer;
pub use fmp4::{looks_like_fmp4, Fmp4Demuxer};
pub use hls::{
    list_hls_resolutions, list_hls_resolutions_from_manifest, parse_hls_audio_renditions,
    parse_hls_manifest, parse_hls_subtitle_renditions, resolve_relative_url, select_best_variant,
    select_best_variant_with_hdr, select_best_variant_with_options, HdrPreference,
    HlsAudioRendition, HlsLiveTracker, HlsManifest, HlsMediaPlaylist, HlsResolutionOption,
    HlsSegment, HlsSubtitleRendition, HlsVariant,
};
#[cfg(target_os = "linux")]
pub use mpv_backend::SoftwareRenderer;
pub use mpv_backend::{
    requires_ffmpeg_fallback_for_path, MpvConfig, MpvRuntimeEngine, MpvTelemetrySnapshot,
};
pub use pipeline::{
    describe_stream_and_playback_formats, LiveRateController, PipelineEvent,
    StreamFormatStats, TsMediaSession,
};
pub use probe::{detect_mpeg_ts_sync, probe_stream, ContainerFormat, EngineRoute, FallbackReason};
pub use rtp_udp::{
    unpack_rtp_payload, IpFamilyPreference, RtpReorderBuffer, RtpReorderStats, UdpEndpoint,
};
pub use subtitles::{
    compute_opensubtitles_hash_reader, is_pgs_sup_magic, is_vobsub_idx_text, parse_microdvd,
    parse_mpl2, parse_sami, parse_srt, parse_ssa_ass, parse_subtitles_auto, parse_tmp, parse_ttml,
    parse_webvtt, Cea608Decoder, SubtitleCue, SubtitleFormat, SubtitleTrackInfo,
    TeletextSubtitleDecoder,
};
pub use ts::{crc32_ieee, AudioTrackInfo, DemuxPacket, MpegTsDemuxer, PtsUnwrapper, TsDemuxStats};
pub use video::{
    classify_itu_t_t35_hdr, is_supported_single_layer_dovi_profile, split_annex_b_nals, HdrFormat,
    HdrStaticMetadata, NormalizedVideoFrame, VideoBitstreamNormalizer, VideoCodec,
    VideoColorimetry, VideoFormat, PATENT_HDR_ENABLED,
};

/// Live snapshot of Ferrite's SIMD/crate engine stack, patent-clean build flags, and codec policy,
/// surfaced directly in Settings & Diagnostics UIs across Apple, Android/TV, Linux, and Windows.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineCapabilities {
    pub version: &'static str,
    pub engine_backend: &'static str,
    pub vvc_enabled: bool,
    pub patent_hdr_enabled: bool,
    pub mpv_runtime_available: bool,
    pub video_format_count: usize,
    pub hdr_default_count: usize,
    pub audio_software_bed_count: usize,
    pub ac4_policy: &'static str,
    pub spatial_objects_policy: &'static str,
    pub dolby_vision_policy: &'static str,
    pub disc_policy: &'static str,
    pub ffmpeg_fallback_policy: &'static str,
}

pub fn engine_capabilities() -> EngineCapabilities {
    EngineCapabilities {
        version: env!("CARGO_PKG_VERSION"),
        engine_backend: "Rust SIMD (memchr · bytes · crc32fast · Symphonia · quick-xml · flate2 · serde_json)",
        vvc_enabled: VVC_ENABLED,
        patent_hdr_enabled: PATENT_HDR_ENABLED,
        mpv_runtime_available: MpvRuntimeEngine::is_library_available(),
        video_format_count: if VVC_ENABLED { 34 } else { 33 },
        hdr_default_count: 5,
        audio_software_bed_count: 17,
        ac4_policy: "HDMI IEC 61937 Passthrough Only (SW Decode Cut)",
        spatial_objects_policy: "5.1/7.1 Bed Decode Locally · 3D Atmos/DTS:X via IEC 61937 Passthrough",
        dolby_vision_policy: "Single-Layer P5 & P8 (P7 FEL UNSPEC63 -> HDR10 Base)",
        disc_policy: "Unencrypted BDMV/DVD/ISO Only (AACS/BD+/CSS Rejected)",
        ffmpeg_fallback_policy: "Auto Runtime libmpv / gst-libav Fallback",
    }
}

pub fn engine_capabilities_json() -> String {
    serde_json::to_string(&engine_capabilities()).unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_ts_packet(pid: u16, pusi: bool, cc: u8, payload: &[u8]) -> [u8; 188] {
        let mut pkt = [0xFFu8; 188];
        pkt[0] = 0x47;
        pkt[1] = (if pusi { 0x40 } else { 0x00 }) | ((pid >> 8) as u8 & 0x1F);
        pkt[2] = (pid & 0xFF) as u8;

        if payload.len() >= 184 {
            pkt[3] = 0x10 | (cc & 0x0F);
            pkt[4..188].copy_from_slice(&payload[..184]);
        } else {
            let adapt_total = 184 - payload.len();
            if adapt_total == 1 {
                pkt[3] = 0x30 | (cc & 0x0F);
                pkt[4] = 0;
                pkt[5..188].copy_from_slice(payload);
            } else {
                pkt[3] = 0x30 | (cc & 0x0F);
                pkt[4] = (adapt_total - 1) as u8;
                pkt[5] = 0x00;
                for b in &mut pkt[6..4 + adapt_total] {
                    *b = 0xFF;
                }
                pkt[4 + adapt_total..188].copy_from_slice(payload);
            }
        }
        pkt
    }

    fn encode_pes_pts(stream_id: u8, pts_33: u64, es: &[u8], bounded_len: bool) -> Vec<u8> {
        let pes_body_len = 3 + 5 + es.len();
        let len_field = if bounded_len {
            u16::try_from(pes_body_len).unwrap_or(0)
        } else {
            0u16
        };
        let mut pes = Vec::with_capacity(14 + es.len());
        pes.extend_from_slice(&[0x00, 0x00, 0x01, stream_id]);
        pes.extend_from_slice(&len_field.to_be_bytes());
        pes.push(0x80);
        pes.push(0x80);
        pes.push(0x05);

        let b0 = 0x21 | ((((pts_33 >> 30) & 0x07) as u8) << 1);
        let b1 = ((pts_33 >> 22) & 0xFF) as u8;
        let b2 = 0x01 | ((((pts_33 >> 15) & 0x7F) as u8) << 1);
        let b3 = ((pts_33 >> 7) & 0xFF) as u8;
        let b4 = 0x01 | (((pts_33 & 0x7F) as u8) << 1);
        pes.extend_from_slice(&[b0, b1, b2, b3, b4]);
        pes.extend_from_slice(es);
        pes
    }

    #[test]
    fn pts_unwrapper_handles_26_hour_33bit_rollover() {
        let mut u = PtsUnwrapper::default();
        let near_wrap = (1u64 << 33) - 3_600;
        let t0 = u.unwrap(near_wrap);
        let t1 = u.unwrap(near_wrap + 1_800);
        let t2 = u.unwrap(0);
        let t3 = u.unwrap(1_800);

        assert_eq!(t1 - t0, 1_800);
        assert_eq!(t2 - t1, 1_800);
        assert_eq!(t3 - t2, 1_800);
    }

    #[test]
    fn probes_disguised_png_ts_flv_udp_and_encrypted_hls() {
        let mut disguised = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        for i in 0..4u8 {
            disguised.extend_from_slice(&make_ts_packet(0x1FFF, false, i, &[0u8; 10]));
        }
        assert_eq!(
            probe_stream("https://cdn.example.com/seg_001.png", Some("image/png"), &disguised),
            EngineRoute::RustPipeline(ContainerFormat::MpegTs {
                packet_stride: 188,
                sync_offset: 8
            })
        );

        assert_eq!(
            probe_stream("https://live.example.com/stream", None, b"FLV\x01\x05\x00\x00\x00\x09"),
            EngineRoute::RustPipeline(ContainerFormat::Flv)
        );
        assert_eq!(
            probe_stream("rtp://@239.255.0.1:5000", None, &[]),
            EngineRoute::RustPipeline(ContainerFormat::UdpRtp)
        );

        let enc_hls = b"#EXTM3U\n#EXT-X-VERSION:5\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key\"\n#EXTINF:6.0,\nseg0.ts\n";
        assert_eq!(
            probe_stream("https://vod.example.com/index.m3u8", None, enc_hls),
            EngineRoute::NativePlayerFallback(FallbackReason::EncryptedHls)
        );
    }

    #[test]
    fn hls_master_selection_hdr_video_range_and_live_edge_sliding_window() {
        let master = "#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=3840x2160,VIDEO-RANGE=SDR,CODECS=\"hvc1.1.6.L150.B0,mp4a.40.2\"
4k_sdr/live.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=12000000,RESOLUTION=3840x2160,VIDEO-RANGE=HLG,CODECS=\"hvc1.2.4.L150.B0,ec-3\"
4k_hlg/live.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=15000000,RESOLUTION=3840x2160,VIDEO-RANGE=PQ,CODECS=\"hvc1.2.4.L153.B0,ec-3\"
4k_hdr10/live.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=16000000,RESOLUTION=3840x2160,VIDEO-RANGE=PQ,CODECS=\"hvc1.2.4.L153.B0,ec-3\",SUPPLEMENTAL-CODECS=\"dvh1.08.07/db4h\"
4k_dovi/live.m3u8
";
        let HlsManifest::Master(variants) =
            parse_hls_manifest("https://edge.example.com/ch1/master.m3u8", master)
        else {
            panic!("expected master manifest");
        };
        assert_eq!(
            select_best_variant_with_hdr(&variants, 0, HdrPreference::Auto)
                .unwrap()
                .uri,
            "https://edge.example.com/ch1/4k_dovi/live.m3u8"
        );
        assert_eq!(
            select_best_variant_with_hdr(&variants, 0, HdrPreference::PreferHdr10)
                .unwrap()
                .uri,
            "https://edge.example.com/ch1/4k_hdr10/live.m3u8"
        );
        assert_eq!(
            select_best_variant_with_hdr(&variants, 0, HdrPreference::PreferHlg)
                .unwrap()
                .uri,
            "https://edge.example.com/ch1/4k_hlg/live.m3u8"
        );
        assert_eq!(
            select_best_variant_with_hdr(&variants, 0, HdrPreference::ForceSdr)
                .unwrap()
                .uri,
            "https://edge.example.com/ch1/4k_sdr/live.m3u8"
        );

        let media_1 = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:100\n#EXTINF:2.0,\ns100.ts\n#EXTINF:2.0,\ns101.ts\n#EXTINF:2.0,\ns102.ts\n#EXTINF:2.0,\ns103.ts\n";
        let HlsManifest::Media(pl1) =
            parse_hls_manifest("https://edge.example.com/ch1/4k/live.m3u8", media_1)
        else {
            panic!("expected media playlist");
        };
        let mut tracker = HlsLiveTracker::new(2);
        tracker.ingest_playlist(&pl1).unwrap();
        assert_eq!(tracker.pop_next_segment().unwrap().sequence, 102);
        assert_eq!(tracker.pop_next_segment().unwrap().sequence, 103);
    }

    #[test]
    fn full_ts_session_demuxes_h264_1080p_and_adts_aac_into_avcc_and_asc() {
        let sps: &[u8] = &[
            0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00,
            0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58,
        ];
        let pps: &[u8] = &[0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];
        let idr_slice: &[u8] = &[0x65, 0x88, 0x84, 0x00, 0x33, 0xFF];

        let mut annex_b = Vec::new();
        annex_b.extend_from_slice(&[0, 0, 0, 1, 0x09, 0xF0]);
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(sps);
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(pps);
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(idr_slice);

        let raw_aac = [0x21u8, 0x10, 0x04, 0x60];
        let frame_len = 7 + raw_aac.len();
        let adts = [
            0xFF,
            0xF1,
            (1u8 << 6) | (3u8 << 2),
            (2u8 << 6) | (((frame_len >> 11) & 0x03) as u8),
            ((frame_len >> 3) & 0xFF) as u8,
            (((frame_len & 0x07) as u8) << 5) | 0x1F,
            0xFC,
            raw_aac[0],
            raw_aac[1],
            raw_aac[2],
            raw_aac[3],
        ];

        let pat_sec = [
            0x00, 0x00, 0xB0, 0x0D, 0x00, 0x01, 0xC1, 0x00, 0x00, 0x00, 0x01, 0xE1, 0x00, 0x00,
            0x00, 0x00, 0x00,
        ];
        let pmt_sec = [
            0x00, 0x02, 0xB0, 0x17, 0x00, 0x01, 0xC1, 0x00, 0x00, 0xE1, 0x01, 0xF0, 0x00, 0x1B,
            0xE1, 0x01, 0xF0, 0x00, 0x0F, 0xE1, 0x02, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        let video_pes = encode_pes_pts(0xE0, 90_000, &annex_b, false);
        let next_video_pes = encode_pes_pts(0xE0, 93_600, &[0, 0, 0, 1, 0x41, 0x9A, 0x22], false);
        let audio_pes = encode_pes_pts(0xC0, 90_000, &adts, true);

        let mut stream = Vec::new();
        stream.extend_from_slice(&make_ts_packet(0x0000, true, 0, &pat_sec));
        stream.extend_from_slice(&make_ts_packet(0x0100, true, 0, &pmt_sec));
        stream.extend_from_slice(&make_ts_packet(0x0101, true, 0, &video_pes));
        stream.extend_from_slice(&make_ts_packet(0x0102, true, 0, &audio_pes));
        stream.extend_from_slice(&make_ts_packet(0x0101, true, 1, &next_video_pes));

        let mut session = TsMediaSession::new("http://live.example.com/ch1.ts", 600.0);
        let mut events = Vec::new();
        for chunk in stream.chunks(37) {
            events.extend(session.push_chunk(chunk));
        }
        events.extend(session.flush());

        let af0 = events
            .iter()
            .find_map(|e| match e {
                PipelineEvent::AudioFrame(af) => Some(af),
                _ => None,
            })
            .unwrap();
        let afmt = af0.new_format.as_ref().unwrap();
        assert_eq!(afmt.sample_rate, 48_000);
        assert_eq!(afmt.channels, 2);
        assert_eq!(afmt.magic_cookie, vec![0x11, 0x90]);

        for prefix in [0, 4] {
            let mut data = vec![0; prefix];
            data.extend_from_slice(&stream);
            for split in [1, 16, 64, 187, 188, 376, data.len()] {
                let mut external = TsMediaSession::new("https://example.com/live.m3u8", 600.0);
                external.notify_external_audio_segment(false);
                let mut audio = external.push_external_audio_chunk(&data[..split]);
                audio.extend(external.push_external_audio_chunk(&data[split..]));
                audio.extend(external.flush_external_audio());
                assert_eq!(audio, [PipelineEvent::AudioFrame(af0.clone())], "split {split}");
            }
        }
    }

    #[test]
    fn phase3_dolby_ac3_eac3_and_mp2_broadcast_audio_framers() {
        let mut framer = BroadcastAudioFramer::new();

        let mut ac3 = vec![0u8; 1536];
        ac3[0] = 0x0B;
        ac3[1] = 0x77;
        ac3[4] = (0u8 << 6) | 28;
        ac3[5] = 8u8 << 3;
        ac3[6] = 0b111_00_00_1;

        let ac3_frames = framer.push_pes(AudioCodec::Ac3, &ac3, 180_000);
        assert_eq!(ac3_frames.len(), 1);
        let f_ac3 = &ac3_frames[0];
        assert_eq!(f_ac3.codec, AudioCodec::Ac3);
        assert_eq!(f_ac3.sample_count, 1536);
        let fmt_ac3 = f_ac3.new_format.as_ref().unwrap();
        assert_eq!(fmt_ac3.sample_rate, 48_000);
        assert_eq!(fmt_ac3.channels, 6);
        assert_eq!(fmt_ac3.magic_cookie.len(), 3);

        let mut eac3 = vec![0u8; 256];
        eac3[0] = 0x0B;
        eac3[1] = 0x77;
        eac3[2] = 0x00;
        eac3[3] = 127;
        eac3[4] = (0u8 << 6) | (3u8 << 4) | (7u8 << 1) | 1;
        eac3[5] = 16u8 << 3;

        let eac3_frames = framer.push_pes(AudioCodec::Eac3, &eac3, 270_000);
        assert_eq!(eac3_frames.len(), 1);
        let fmt_eac3 = eac3_frames[0].new_format.as_ref().unwrap();
        assert_eq!(fmt_eac3.codec, AudioCodec::Eac3);
        assert_eq!(fmt_eac3.sample_rate, 48_000);
        assert_eq!(fmt_eac3.channels, 6);
        assert_eq!(fmt_eac3.magic_cookie.len(), 5);

        let mut mp2 = vec![0u8; 576];
        mp2[0] = 0xFF;
        mp2[1] = 0xFD;
        mp2[2] = (10u8 << 4) | (1u8 << 2);
        mp2[3] = 0x00;

        let mp2_frames = framer.push_pes(AudioCodec::Mp2, &mp2, 360_000);
        assert_eq!(mp2_frames.len(), 1);
        let fmt_mp2 = mp2_frames[0].new_format.as_ref().unwrap();
        assert_eq!(fmt_mp2.codec, AudioCodec::Mp2);
        assert_eq!(fmt_mp2.sample_rate, 48_000);
        assert_eq!(fmt_mp2.channels, 2);
        assert_eq!(mp2_frames[0].sample_count, 1152);
    }

    #[test]
    fn phase3_http_flv_demuxes_avc_and_aac_sequence_headers_and_frames() {
        fn make_flv_tag(tag_type: u8, ts_ms: u32, payload: &[u8]) -> Vec<u8> {
            let dsz = payload.len();
            let mut tag = Vec::with_capacity(11 + dsz + 4);
            tag.push(tag_type);
            tag.push(((dsz >> 16) & 0xFF) as u8);
            tag.push(((dsz >> 8) & 0xFF) as u8);
            tag.push((dsz & 0xFF) as u8);
            tag.push(((ts_ms >> 16) & 0xFF) as u8);
            tag.push(((ts_ms >> 8) & 0xFF) as u8);
            tag.push((ts_ms & 0xFF) as u8);
            tag.push(((ts_ms >> 24) & 0xFF) as u8);
            tag.extend_from_slice(&[0, 0, 0]);
            tag.extend_from_slice(payload);
            tag.extend_from_slice(&((11 + dsz) as u32).to_be_bytes());
            tag
        }

        let sps: &[u8] = &[
            0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00,
            0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58,
        ];
        let pps: &[u8] = &[0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];

        let mut avcc_seq = vec![0x17, 0x00, 0x00, 0x00, 0x00];
        avcc_seq.extend_from_slice(&[0x01, sps[1], sps[2], sps[3], 0xFF, 0xE1]);
        avcc_seq.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        avcc_seq.extend_from_slice(sps);
        avcc_seq.push(0x01);
        avcc_seq.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        avcc_seq.extend_from_slice(pps);

        let idr_nal: &[u8] = &[0x65, 0x88, 0x84, 0x21, 0xA0];
        let mut avc_frame = vec![0x17, 0x01, 0x00, 0x00, 40];
        avc_frame.extend_from_slice(&(idr_nal.len() as u32).to_be_bytes());
        avc_frame.extend_from_slice(idr_nal);

        let aac_seq = [0xAF, 0x00, 0x11, 0x90];
        let aac_raw = [0xAF, 0x01, 0xDE, 0xAD, 0xBE, 0xEF];

        let mut flv_stream = vec![b'F', b'L', b'V', 0x01, 0x05, 0, 0, 0, 9, 0, 0, 0, 0];
        flv_stream.extend_from_slice(&make_flv_tag(9, 1000, &avcc_seq));
        flv_stream.extend_from_slice(&make_flv_tag(8, 1000, &aac_seq));
        flv_stream.extend_from_slice(&make_flv_tag(9, 1000, &avc_frame));
        flv_stream.extend_from_slice(&make_flv_tag(8, 1020, &aac_raw));

        let mut session = TsMediaSession::new("https://live.example.com/hk1.flv", 500.0);
        let mut events = Vec::new();
        for chunk in flv_stream.chunks(19) {
            events.extend(session.push_chunk(chunk));
        }

        assert_eq!(session.video_frames_emitted(), 1);
        assert_eq!(session.audio_frames_emitted(), 1);

        let vf = events
            .iter()
            .find_map(|e| match e {
                PipelineEvent::VideoFrame(f) => Some(f),
                _ => None,
            })
            .unwrap();
        assert_eq!(vf.dts_90k, 1000 * 90);
        assert_eq!(vf.pts_90k, 1040 * 90);
        assert_eq!(vf.new_format.as_ref().unwrap().width, 1920);
        assert_eq!(vf.new_format.as_ref().unwrap().height, 1080);
    }

    #[test]
    fn phase3_rtp_reorder_buffer_handles_16bit_wraparound_and_out_of_order_packets() {
        fn make_rtp(seq: u16, payload: &[u8]) -> Vec<u8> {
            let mut pkt = vec![
                0x80,
                33,
                (seq >> 8) as u8,
                (seq & 0xFF) as u8,
                0,
                0,
                0,
                1,
                0x12,
                0x34,
                0x56,
                0x78,
            ];
            pkt.extend_from_slice(payload);
            pkt
        }

        let mut reorder = RtpReorderBuffer::new(8);
        let out0 = reorder.push_datagram(&make_rtp(65534, b"P0"));
        assert_eq!(out0, vec![b"P0".to_vec()]);

        assert!(reorder.push_datagram(&make_rtp(0, b"P2")).is_empty());
        assert!(reorder.push_datagram(&make_rtp(1, b"P3")).is_empty());
        assert!(reorder.push_datagram(&make_rtp(65534, b"DUP")).is_empty());

        let burst = reorder.push_datagram(&make_rtp(65535, b"P1"));
        assert_eq!(
            burst,
            vec![b"P1".to_vec(), b"P2".to_vec(), b"P3".to_vec()]
        );
        assert_eq!(reorder.stats.reordered_packets, 2);
        assert_eq!(reorder.stats.duplicate_or_late, 1);

        let ep = UdpEndpoint::parse("udp://10.1.2.3@232.10.20.30:5004").unwrap();
        assert_eq!(ep.port, 5004);
        assert!(ep.ssm_source.is_some());
    }

    #[test]
    fn hdr_sei_and_av1_colorimetry_detects_hdr10_hdr10plus_hlg_vivid_dovi() {
        // 1. ITU-T T.35 dynamic HDR classifiers (SL-HDR & HDR Vivid gated behind `--features patent-hdr`)
        assert_eq!(
            classify_itu_t_t35_hdr(&[0xB5, 0x00, 0x3C, 0x00, 0x01, 0x04, 0x01]),
            Some(HdrFormat::Hdr10Plus)
        );
        assert_eq!(
            classify_itu_t_t35_hdr(&[0xB5, 0x00, 0x3B, 0x00, 0x00]),
            Some(HdrFormat::DolbyVision)
        );
        #[cfg(feature = "patent-hdr")]
        {
            assert_eq!(
                classify_itu_t_t35_hdr(&[0x26, 0x00, 0x04, 0x00, 0x05, 0x01]),
                Some(HdrFormat::HdrVivid)
            );
            assert_eq!(
                classify_itu_t_t35_hdr(&[0xB5, 0x00, 0x3A, 0x01]),
                Some(HdrFormat::SlHdr)
            );
        }
        #[cfg(not(feature = "patent-hdr"))]
        {
            assert_eq!(
                classify_itu_t_t35_hdr(&[0x26, 0x00, 0x04, 0x00, 0x05, 0x01]),
                None
            );
            assert_eq!(
                classify_itu_t_t35_hdr(&[0xB5, 0x00, 0x3A, 0x01]),
                None
            );
        }

        // 2. HEVC Prefix SEI (137 MDCV 1000 nits + 144 CLL MaxCLL=1000/MaxFALL=400) -> HDR10 + 25B Android CTA-861.3
        let vps = [0x40u8, 0x01, 0x0C, 0x01, 0xFF, 0xFF, 0x02, 0x20, 0x00, 0x00, 0x03, 0x00, 0xB0, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x96, 0xAC, 0x09];
        // Minimal Main10 HEVC SPS header (fallback 3840x2160 10-bit) + PPS + IDR_W_RADL (nal_type 19 -> 0x26, 0x01)
        let sps = [0x42u8, 0x01, 0x01, 0x02, 0x20, 0x00, 0x00, 0x03, 0x00, 0xB0, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x96, 0xA0, 0x01, 0xE0, 0x20, 0x02, 0x1C, 0x59, 0x67];
        let pps = [0x44u8, 0x01, 0xC1, 0x72, 0xB4, 0x62, 0x40];
        let idr = [0x26u8, 0x01, 0xAF, 0x08, 0x99];

        // Prefix SEI (nal_type 39 -> 0x4E, 0x01) containing:
        // - payloadType 137 (MDCV), size 24: primaries + max_lum = 10_000_000 (1000 nits), min_lum = 50 (0.005 nits)
        // - payloadType 144 (CLL), size 4: MaxCLL = 1000, MaxFALL = 400
        let mut sei_hdr10 = vec![0x4Eu8, 0x01, 137, 24];
        sei_hdr10.extend_from_slice(&[
            0x33, 0xC2, 0x86, 0xC4, // G
            0x1D, 0x4C, 0x0B, 0xB8, // B
            0x89, 0x58, 0x39, 0xD0, // R
            0x3D, 0x13, 0x40, 0x42, // WP D65
        ]);
        sei_hdr10.extend_from_slice(&10_000_000u32.to_be_bytes());
        sei_hdr10.extend_from_slice(&50u32.to_be_bytes());
        sei_hdr10.extend_from_slice(&[144, 4]);
        sei_hdr10.extend_from_slice(&1000u16.to_be_bytes());
        sei_hdr10.extend_from_slice(&400u16.to_be_bytes());
        sei_hdr10.push(0x80); // rbsp_trailing_bits

        let mut au = Vec::new();
        for nal in [&vps[..], &sps[..], &pps[..], &sei_hdr10[..], &idr[..]] {
            au.extend_from_slice(&[0, 0, 0, 1]);
            au.extend_from_slice(nal);
        }

        let mut norm = VideoBitstreamNormalizer::new(VideoCodec::Hevc);
        let frame = norm.push_annex_b_access_unit(&au, 90_000, None).unwrap();
        let vf = frame.new_format.unwrap();
        assert_eq!(vf.hdr_format, HdrFormat::Hdr10);
        assert_eq!(vf.hdr_static.max_mastering_luminance_nits, 1000);
        assert_eq!(vf.hdr_static.max_cll, 1000);
        assert_eq!(vf.hdr_static.max_fall, 400);
        assert_eq!(vf.hdr_badge(), "HDR10 · 1000 nits");
        let cta25 = vf.hdr_static.to_cta861_static_info_25b().unwrap();
        assert_eq!(cta25[0], 0);
        assert_eq!(u16::from_le_bytes([cta25[17], cta25[18]]), 1000);
        assert_eq!(u16::from_le_bytes([cta25[21], cta25[22]]), 1000);
        assert_eq!(u16::from_le_bytes([cta25[23], cta25[24]]), 400);

        // 3. Upgrade mid-stream to HDR10+ via Prefix SEI payloadType 4 (ITU-T T.35)
        let sei_plus = [0x4Eu8, 0x01, 4, 7, 0xB5, 0x00, 0x3C, 0x00, 0x01, 0x04, 0x01, 0x80];
        let mut au_plus = Vec::new();
        for nal in [&sei_plus[..], &idr[..]] {
            au_plus.extend_from_slice(&[0, 0, 0, 1]);
            au_plus.extend_from_slice(nal);
        }
        let frame_plus = norm.push_annex_b_access_unit(&au_plus, 93_600, None).unwrap();
        let vf_plus = frame_plus.new_format.unwrap();
        assert_eq!(vf_plus.hdr_format, HdrFormat::Hdr10Plus);
        assert_eq!(vf_plus.hdr_badge(), "HDR10+ · 1000 nits");

        // 4. DVB HLG via Prefix SEI payloadType 147 (`alternative_transfer_characteristics = 18`)
        let mut norm_hlg = VideoBitstreamNormalizer::new(VideoCodec::Hevc);
        let sei_hlg = [0x4Eu8, 0x01, 147, 1, 18, 0x80];
        let mut au_hlg = Vec::new();
        for nal in [&vps[..], &sps[..], &pps[..], &sei_hlg[..], &idr[..]] {
            au_hlg.extend_from_slice(&[0, 0, 0, 1]);
            au_hlg.extend_from_slice(nal);
        }
        let vf_hlg = norm_hlg
            .push_annex_b_access_unit(&au_hlg, 90_000, None)
            .unwrap()
            .new_format
            .unwrap();
        assert_eq!(vf_hlg.hdr_format, HdrFormat::Hlg);
        assert_eq!(vf_hlg.colorimetry.transfer_characteristics, 18);
        assert_eq!(vf_hlg.hdr_badge(), "HLG · BT.2100");

        // 5. Dolby Vision single-layer Profile 8 RPU (`nal_type == 62`) preserved;
        //    Profile 7 FEL (`UNSPEC63` -> `0x7E, 0x01`) is dropped and falls back to HDR10!
        let mut norm_dv = VideoBitstreamNormalizer::new(VideoCodec::Hevc);
        norm_dv.set_dolby_vision_hint(Some(8));
        let rpu_nal = [0x7Cu8, 0x01, 0x19, 0x08, 0x44];
        let mut au_dv = Vec::new();
        for nal in [&vps[..], &sps[..], &pps[..], &idr[..], &rpu_nal[..]] {
            au_dv.extend_from_slice(&[0, 0, 0, 1]);
            au_dv.extend_from_slice(nal);
        }
        let f_dv = norm_dv.push_annex_b_access_unit(&au_dv, 90_000, None).unwrap();
        let vf_dv = f_dv.new_format.unwrap();
        assert_eq!(vf_dv.hdr_format, HdrFormat::DolbyVision);
        assert_eq!(vf_dv.dolby_vision_profile, Some(8));
        assert_eq!(vf_dv.hdr_badge(), "Dolby Vision P8");
        assert!(f_dv.avcc_hvcc_data.ends_with(&rpu_nal));

        let mut norm_p7 = VideoBitstreamNormalizer::new(VideoCodec::Hevc);
        norm_p7.set_dolby_vision_hint(Some(7));
        let fel_nal = [0x7Eu8, 0x01, 0xDE, 0xAD, 0xBE];
        let mut au_p7 = Vec::new();
        for nal in [&vps[..], &sps[..], &pps[..], &sei_hdr10[..], &idr[..], &rpu_nal[..], &fel_nal[..]] {
            au_p7.extend_from_slice(&[0, 0, 0, 1]);
            au_p7.extend_from_slice(nal);
        }
        let f_p7 = norm_p7.push_annex_b_access_unit(&au_p7, 90_000, None).unwrap();
        let vf_p7 = f_p7.new_format.unwrap();
        assert_eq!(vf_p7.hdr_format, HdrFormat::Hdr10);
        assert_eq!(vf_p7.dolby_vision_profile, None);
        assert!(!f_p7.avcc_hvcc_data.windows(fel_nal.len()).any(|w| w == fel_nal));
        assert!(!f_p7.avcc_hvcc_data.windows(rpu_nal.len()).any(|w| w == rpu_nal));

        // 6. AV1 10-bit PQ OBU_SEQUENCE_HEADER + OBU_METADATA(HDR_CLL) + OBU_FRAME(KEY_FRAME)
        // Build reduced_still_picture=1 AV1 SeqHdr for compact bit-exact test:
        let seq_payload: [u8; 12] = [
            0b0000_1011,
            0b01_1011_10,
            0b11_1110_11,
            0b11_1111_10,
            0b00_0110_11,
            0b11_1110_11,
            0b1100_0100,
            0b0000_1001,
            0b0001_0000,
            0b0000_1001,
            0b0000_0000,
            0x00,
        ];
        let mut av1_au = Vec::new();
        av1_au.push(0x0A);
        av1_au.push(seq_payload.len() as u8);
        av1_au.extend_from_slice(&seq_payload);
        av1_au.extend_from_slice(&[0x2A, 5, 1]);
        av1_au.extend_from_slice(&1200u16.to_be_bytes());
        av1_au.extend_from_slice(&350u16.to_be_bytes());
        // OBU_METADATA (type=5 -> 0x2A), size=7: meta_type=4 (ITUT_T35), HDR Vivid
        av1_au.extend_from_slice(&[0x2A, 7, 4, 0x26, 0x00, 0x04, 0x00, 0x05, 0x01]);
        // OBU_FRAME (type=6 -> 0x32), size=3: show_existing=0, frame_type=0 (KEY_FRAME) -> 0x00
        av1_au.extend_from_slice(&[0x32, 3, 0x00, 0xAA, 0x55]);

        let mut norm_av1 = VideoBitstreamNormalizer::new(VideoCodec::Av1);
        let f_av1 = norm_av1.push_annex_b_access_unit(&av1_au, 90_000, None).unwrap();
        let vf_av1 = f_av1.new_format.unwrap();
        assert_eq!(vf_av1.codec, VideoCodec::Av1);
        #[cfg(feature = "patent-hdr")]
        assert_eq!(vf_av1.hdr_format, HdrFormat::HdrVivid);
        #[cfg(not(feature = "patent-hdr"))]
        assert_eq!(vf_av1.hdr_format, HdrFormat::Hdr10);
        assert_eq!(vf_av1.hdr_static.max_cll, 1200);
        assert_eq!(vf_av1.hdr_static.max_fall, 350);
    }

    #[test]
    fn extended_audio_formats_latm_heaac_ac4_flac_opus_lpcm_and_multitrack_pmt() {
        let mut framer = BroadcastAudioFramer::new();

        // 1. DVB LOAS/LATM (`0x2B7`) with HE-AAC v2 (`AOT 29`, 24kHz core -> 48kHz stereo, 2048 spf)
        // StreamMuxConfig bits:
        // useSameStreamMux=0 (1b), audioMuxVersion=0 (1b), allStreamsSameTimeFraming=1 (1b),
        // numSubFrames=000000 (6b), numProgram=0000 (4b), numLayer=000 (3b) => 16 bits = 0x20, 0x00!
        // ASC (AOT=29 [11101], core_sr_idx=6 24kHz [0110], chan_cfg=1 [0001], ext_sr_idx=3 48kHz [0011], core_aot=2 [00010]):
        // 11101_011 | 0_0001_001 | 1_00010_000 (frameLengthType=000!) | latmBufferFullness=11111111 (8b)
        // Wait: 16 bits prefix + 22 bits ASC + 3 bits frameLengthType(0) + 8 bits fullness + 2 bits (otherData=0, crc=0) = 51 bits!
        // After 51 bits, PayloadLengthInfo reads 8 bits (slot_len = 3), then 3 * 8 = 24 bits of raw AAC payload!
        // Let's pack exact bits using a tiny helper closure:
        struct BitPacker {
            bytes: Vec<u8>,
            cur: u8,
            used: u8,
        }
        impl BitPacker {
            fn new() -> Self {
                Self { bytes: Vec::new(), cur: 0, used: 0 }
            }
            fn push(&mut self, val: u32, bits: u8) {
                for i in (0..bits).rev() {
                    let b = ((val >> i) & 1) as u8;
                    self.cur = (self.cur << 1) | b;
                    self.used += 1;
                    if self.used == 8 {
                        self.bytes.push(self.cur);
                        self.cur = 0;
                        self.used = 0;
                    }
                }
            }
            fn finish(mut self) -> Vec<u8> {
                if self.used > 0 {
                    self.bytes.push(self.cur << (8 - self.used));
                }
                self.bytes
            }
        }

        let mut bp = BitPacker::new();
        bp.push(0, 1); // useSameStreamMux = 0
        bp.push(0, 1); // audioMuxVersion = 0
        bp.push(1, 1); // allStreamsSameTimeFraming = 1
        bp.push(0, 6); // numSubFrames = 0
        bp.push(0, 4); // numProgram = 0
        bp.push(0, 3); // numLayer = 0
        // ASC for HE-AAC v2:
        bp.push(29, 5); // AOT = 29 (PS)
        bp.push(6, 4);  // core freq = 24000 Hz
        bp.push(1, 4);  // chan_cfg = 1 (upsampled to 2ch stereo by PS!)
        bp.push(3, 4);  // ext freq = 48000 Hz
        bp.push(2, 5);  // core AOT = 2 (AAC-LC)
        bp.push(0, 3);  // GASpecificConfig: frameLengthFlag=0, depends=0, ext=0
        // Back in StreamMuxConfig:
        bp.push(0, 3);  // frameLengthType = 0
        bp.push(0xFF, 8); // latmBufferFullness
        bp.push(0, 1);  // otherDataPresent = 0
        bp.push(0, 1);  // crcCheckPresent = 0
        // PayloadLengthInfo: 4 bytes of raw HE-AAC payload
        bp.push(4, 8);
        for b in [0x21u32, 0x10, 0x04, 0x60] {
            bp.push(b, 8);
        }
        let mux_elem = bp.finish();
        let mut loas = vec![
            0x56,
            0xE0 | (((mux_elem.len() >> 8) & 0x1F) as u8),
            (mux_elem.len() & 0xFF) as u8,
        ];
        loas.extend_from_slice(&mux_elem);

        let latm_frames = framer.push_pes(AudioCodec::AacLatm, &loas, 90_000);
        assert_eq!(latm_frames.len(), 1);
        assert_eq!(latm_frames[0].codec, AudioCodec::HeAacV2);
        assert_eq!(latm_frames[0].sample_count, 2048);
        assert_eq!(latm_frames[0].data, vec![0x21, 0x10, 0x04, 0x60]);
        let latm_fmt = latm_frames[0].new_format.as_ref().unwrap();
        assert_eq!(latm_fmt.sample_rate, 48_000);
        assert_eq!(latm_fmt.channels, 2);
        assert_eq!(latm_fmt.magic_cookie.len(), 4);

        // 2. Dolby AC-4 (`0xAC40` syncword, 2-byte size = 16, bitstream_version=2, fs_index=1 [48kHz], frame_rate_index=13 [2048 spf])
        let mut ac4_bp = BitPacker::new();
        ac4_bp.push(2, 2);  // bitstream_version = 2
        ac4_bp.push(0, 10); // sequence_counter
        ac4_bp.push(0, 1);  // b_wait_frames = 0
        ac4_bp.push(1, 1);  // fs_index = 1 (48 kHz)
        ac4_bp.push(13, 4); // frame_rate_index = 13
        let mut ac4_body = ac4_bp.finish();
        ac4_body.resize(16, 0xAA);
        let mut ac4_pkt = vec![0xAC, 0x40, 0x00, 16];
        ac4_pkt.extend_from_slice(&ac4_body);

        let ac4_frames = framer.push_pes(AudioCodec::Ac4, &ac4_pkt, 180_000);
        assert_eq!(ac4_frames.len(), 1);
        assert_eq!(ac4_frames[0].codec, AudioCodec::Ac4);
        assert_eq!(ac4_frames[0].new_format.as_ref().unwrap().sample_rate, 48_000);

        // 3. ETSI TS 103 491 Opus in MPEG-TS (`0x7FE0` control header, len=6, stereo 20ms TOC `0xFC`)
        let opus_pes = [0x7Fu8, 0xE0, 6, 0xFC, 0x11, 0x22, 0x33, 0x44, 0x55];
        let opus_frames = framer.push_pes(AudioCodec::Opus, &opus_pes, 270_000);
        assert_eq!(opus_frames.len(), 1);
        assert_eq!(opus_frames[0].codec, AudioCodec::Opus);
        assert_eq!(opus_frames[0].sample_count, 960);
        let opus_fmt = opus_frames[0].new_format.as_ref().unwrap();
        assert_eq!(opus_fmt.sample_rate, 48_000);
        assert_eq!(opus_fmt.channels, 2);
        assert_eq!(&opus_fmt.magic_cookie[..8], b"OpusHead");

        // 4. FLAC lossless 48kHz 24-bit Stereo (block_size_code=12 -> 4096, sr_code=10 -> 48kHz, ch=1 -> 2ch, bps=6 -> 24-bit, utf8=0)
        // Compute exact FLAC CRC-8 (poly 0x07) over header bytes `[0xFF, 0xF8, 0xCA, 0x1C, 0x00]`
        let flac_hdr_no_crc = [0xFFu8, 0xF8, 0xCA, 0x1C, 0x00];
        let mut crc = 0u8;
        for &b in &flac_hdr_no_crc {
            crc ^= b;
            for _ in 0..8 {
                crc = if (crc & 0x80) != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
            }
        }
        let mut flac_frame = flac_hdr_no_crc.to_vec();
        flac_frame.push(crc);
        flac_frame.extend_from_slice(&[0x12, 0x34, 0x56, 0x78]);

        let flac_frames = framer.push_pes(AudioCodec::Flac, &flac_frame, 360_000);
        assert_eq!(flac_frames.len(), 1);
        let flac_fmt = flac_frames[0].new_format.as_ref().unwrap();
        assert_eq!(flac_fmt.codec, AudioCodec::Flac);
        assert_eq!(flac_fmt.sample_rate, 48_000);
        assert_eq!(flac_fmt.channels, 2);
        assert_eq!(flac_fmt.bit_depth, 24);
        assert_eq!(flac_fmt.samples_per_frame, 4096);
        assert_eq!(flac_fmt.magic_cookie.len(), 42);
        assert_eq!(&flac_fmt.magic_cookie[..4], b"fLaC");

        // 5. HDMV LPCM 48kHz 16-bit Stereo (ch_idx=3, sr_idx=1 -> 0x31, bps_idx=1 -> 0x40)
        let hdmv_lpcm = [0x00u8, 0x08, 0x31, 0x40, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE, 0xF0];
        let lpcm_frames = framer.push_pes(AudioCodec::Lpcm, &hdmv_lpcm, 450_000);
        assert_eq!(lpcm_frames.len(), 1);
        assert_eq!(lpcm_frames[0].codec, AudioCodec::Lpcm);
        assert_eq!(lpcm_frames[0].sample_count, 2);
        assert_eq!(lpcm_frames[0].data, vec![0x34, 0x12, 0x78, 0x56, 0xBC, 0x9A, 0xF0, 0xDE]);

        // 6. Multi-track PMT Audio Discovery (`eng` E-AC-3 on PID 0x0102 + `yue` LOAS/LATM HE-AAC v2 on PID 0x0103) & live track switch
        let pat_sec = [
            0x00, 0x00, 0xB0, 0x0D, 0x00, 0x01, 0xC1, 0x00, 0x00, 0x00, 0x01, 0xE1, 0x00, 0x00,
            0x00, 0x00, 0x00,
        ];
        // PMT with:
        // - Video HEVC (0x24) PID 0x0101 + DOVI descriptor (0xB0, len 4: v1.0, profile 8 -> 8<<1 = 0x10)
        // - Audio 0: E-AC-3 (0x87) PID 0x0102 + ISO639 (0x0A, len 4: "eng", 0)
        // - Audio 1: LATM HE-AAC (0x11) PID 0x0103 + ISO639 (0x0A, len 4: "yue", 0)
        let pmt_body: &[u8] = &[
            0x24, 0xE1, 0x01, 0xF0, 0x06, 0xB0, 0x04, 0x01, 0x00, 0x10, 0x00,
            0x87, 0xE1, 0x02, 0xF0, 0x06, 0x0A, 0x04, b'e', b'n', b'g', 0x00,
            0x11, 0xE1, 0x03, 0xF0, 0x06, 0x0A, 0x04, b'y', b'u', b'e', 0x00,
        ];
        let sec_len = (9 + pmt_body.len() + 4) as u16;
        let mut pmt_sec = vec![
            0x00,
            0x02,
            0xB0 | ((sec_len >> 8) as u8 & 0x0F),
            (sec_len & 0xFF) as u8,
            0x00, 0x01, 0xC1, 0x00, 0x00, 0xE1, 0x01, 0xF0, 0x00,
        ];
        pmt_sec.extend_from_slice(pmt_body);
        pmt_sec.extend_from_slice(&[0, 0, 0, 0]); // CRC placeholder

        let mut session = TsMediaSession::new("http://live.example.com/uhd_hk.ts", 600.0);
        session.push_chunk(&make_ts_packet(0x0000, true, 0, &pat_sec));
        session.push_chunk(&make_ts_packet(0x0100, true, 0, &pmt_sec));

        let tracks = session.audio_tracks();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].language.as_deref(), Some("eng"));
        assert_eq!(tracks[0].codec, AudioCodec::Eac3);
        assert_eq!(tracks[1].language.as_deref(), Some("yue"));
        assert_eq!(tracks[1].codec, AudioCodec::AacLatm);

        // Switch to Track 1 (`yue` LOAS/LATM HE-AAC v2) and feed PID 0x0103!
        assert!(session.select_audio_track(1));
        assert_eq!(session.selected_audio_track(), 1);
        let yue_pes = encode_pes_pts(0xC0, 90_000, &loas, true);
        let evs = session.push_chunk(&make_ts_packet(0x0103, true, 0, &yue_pes));
        let af = evs
            .iter()
            .find_map(|e| match e {
                PipelineEvent::AudioFrame(a) => Some(a),
                _ => None,
            })
            .expect("expected switched Cantonese HE-AAC v2 audio frame");
        assert_eq!(af.codec, AudioCodec::HeAacV2);
    }

    #[test]
    fn universal_containers_strm_ebml_mp4_and_extended_subtitles() {
        // 1. .strm / .strmlnk pointer with Kodi pipe headers
        let strm = "# Comment\nhttps://media.example.com/movie.mkv|User-Agent=Ferrite%2F0.3&Referer=https://nas.local/\n";
        let ptr = parse_strm_pointer(strm).expect("strm parse");
        assert_eq!(ptr.url, "https://media.example.com/movie.mkv");
        assert_eq!(ptr.user_agent.as_deref(), Some("Ferrite/0.3"));
        assert_eq!(ptr.referer.as_deref(), Some("https://nas.local/"));

        // 2. Universal container extensions coverage
        assert!(is_video_extension("mkv"));
        assert!(is_video_extension("rmvb"));
        #[cfg(feature = "vvc")]
        {
            assert!(is_video_extension("vvc"));
            assert!(is_video_extension("h266"));
        }
        #[cfg(not(feature = "vvc"))]
        {
            assert!(!is_video_extension("vvc"));
            assert!(!is_video_extension("h266"));
        }
        assert!(is_video_extension("wtv"));
        assert!(is_video_extension("bdmv"));
        assert!(is_audio_extension("tta"));
        assert!(is_audio_extension("aiff"));
        assert!(is_audio_extension("alac"));
        assert!(is_subtitle_extension("ass"));
        assert!(is_subtitle_extension("smi"));
        assert!(is_subtitle_extension("sup"));
        assert!(is_subtitle_extension("ttml"));

        let insp = classify_media_path_or_magic("/nas/Film.2026.2160p.flac", &[]);
        assert_eq!(insp.kind, MediaStreamKind::Audio);
        assert!(insp.is_lossless_audio);

        // 3. Minimal EBML Matroska with HEVC video, TrueHD audio & Opening/Credits chapters
        fn ebml_elem(id: &[u8], payload: &[u8]) -> Vec<u8> {
            let mut v = Vec::from(id);
            let len = payload.len();
            assert!(len < 127);
            v.push(0x80 | (len as u8));
            v.extend_from_slice(payload);
            v
        }
        let doctype = ebml_elem(&[0x42, 0x82], b"matroska");
        let header = ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &doctype);

        let title = ebml_elem(&[0x7B, 0xA9], b"Oceanic");
        let info = ebml_elem(&[0x15, 0x49, 0xA9, 0x66], &title);

        let mut v_track = ebml_elem(&[0x83], &[1]);
        v_track.extend_from_slice(&ebml_elem(&[0x86], b"V_MPEGH/ISO/HEVC"));
        let mut a_track = ebml_elem(&[0x83], &[2]);
        a_track.extend_from_slice(&ebml_elem(&[0x86], b"A_TRUEHD"));
        let mut tracks_body = ebml_elem(&[0xAE], &v_track);
        tracks_body.extend_from_slice(&ebml_elem(&[0xAE], &a_track));
        let tracks = ebml_elem(&[0x16, 0x54, 0xAE, 0x6B], &tracks_body);

        let mut ch_intro = ebml_elem(&[0x91], &(10_000u64 * 1_000_000).to_be_bytes());
        ch_intro.extend_from_slice(&ebml_elem(&[0x92], &(95_000u64 * 1_000_000).to_be_bytes()));
        ch_intro.extend_from_slice(&ebml_elem(&[0x80], &ebml_elem(&[0x85], b"Opening Theme")));
        let mut ch_cred = ebml_elem(&[0x91], &(1_300_000u64 * 1_000_000).to_be_bytes());
        ch_cred.extend_from_slice(&ebml_elem(&[0x80], &ebml_elem(&[0x85], b"End Credits")));
        let mut ed_body = ebml_elem(&[0xB6], &ch_intro);
        ed_body.extend_from_slice(&ebml_elem(&[0xB6], &ch_cred));
        let chapters = ebml_elem(&[0x10, 0x43, 0xA7, 0x70], &ebml_elem(&[0x45, 0xB9], &ed_body));

        let mut seg_body = Vec::new();
        seg_body.extend_from_slice(&info);
        seg_body.extend_from_slice(&tracks);
        seg_body.extend_from_slice(&chapters);
        let mut mkv = header;
        mkv.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        mkv.extend_from_slice(&seg_body);

        let meta = inspect_ebml_mkv(&mkv).expect("ebml mkv parse");
        assert_eq!(meta.container, "MKV");
        assert_eq!(meta.title.as_deref(), Some("Oceanic"));
        assert_eq!(meta.video_codec.as_deref(), Some("HEVC"));
        assert_eq!(meta.audio_codec.as_deref(), Some("Dolby TrueHD (Core 7.1 / Passthrough)"));
        assert_eq!(meta.detect_intro_window(), Some((10_000, 95_000)));
        assert_eq!(meta.detect_credits_window(), Some((1_300_000, 1_420_000)));

        // 4. Minimal ISO-BMFF MP4 with Dolby Vision (`dvh1`) & `mvhd` duration
        fn bmff_box(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut v = ((8 + body.len()) as u32).to_be_bytes().to_vec();
            v.extend_from_slice(fourcc);
            v.extend_from_slice(body);
            v
        }
        let ftyp = bmff_box(b"ftyp", b"isom\x00\x00\x02\x00isomdvh1");
        let mut mvhd_body = vec![0u8; 20];
        mvhd_body[12..16].copy_from_slice(&1000u32.to_be_bytes()); // timescale
        mvhd_body[16..20].copy_from_slice(&125_000u32.to_be_bytes()); // duration = 125s
        let dvh1_entry = bmff_box(b"dvh1", &[0u8; 8]);
        let mut stsd_body = vec![0u8; 8];
        stsd_body[4..8].copy_from_slice(&1u32.to_be_bytes());
        stsd_body.extend_from_slice(&dvh1_entry);
        let mut moov_body = bmff_box(b"mvhd", &mvhd_body);
        moov_body.extend_from_slice(&bmff_box(b"trak", &bmff_box(b"stsd", &stsd_body)));
        let mut mp4 = ftyp;
        mp4.extend_from_slice(&bmff_box(b"moov", &moov_body));

        let mp4_meta = inspect_isobmff_mp4(&mp4).expect("mp4 parse");
        assert_eq!(mp4_meta.duration_ms, Some(125_000));
        assert_eq!(mp4_meta.hdr_tag.as_deref(), Some("Dolby Vision"));

        // 5. Extended subtitle formats (ASS/SSA, MicroDVD, MPL2, SAMI, TMP, TTML)
        let ass = "[Script Info]\nTitle: Test\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.50,0:00:04.25,Default,,0,0,0,,{\\i1}Hello\\NWorld\n";
        let ass_cues = parse_subtitles_auto(ass, 0);
        assert_eq!(ass_cues.len(), 1);
        assert_eq!(ass_cues[0].format, SubtitleFormat::SsaAss);
        assert_eq!(ass_cues[0].text, "Hello\nWorld");
        assert_eq!(ass_cues[0].start_pts_90k, 1_500 * 90);

        let mdvd = "{1}{1}25.0\n{25}{75}Frame One|Line Two\n";
        let mdvd_cues = parse_subtitles_auto(mdvd, 0);
        assert_eq!(mdvd_cues.len(), 1);
        assert_eq!(mdvd_cues[0].format, SubtitleFormat::MicroDvd);
        assert_eq!(mdvd_cues[0].start_pts_90k, 1_000 * 90);
        assert_eq!(mdvd_cues[0].end_pts_90k, 3_000 * 90);

        let mpl2 = "[10][35]/Italicized|MPL2 line\n";
        let mpl_cues = parse_subtitles_auto(mpl2, 0);
        assert_eq!(mpl_cues.len(), 1);
        assert_eq!(mpl_cues[0].format, SubtitleFormat::Mpl2);
        assert_eq!(mpl_cues[0].text, "Italicized\nMPL2 line");

        let smi = "<SAMI><BODY><SYNC Start=2000><P>First<br>Line<SYNC Start=5000><P>&nbsp;</BODY></SAMI>";
        let smi_cues = parse_subtitles_auto(smi, 0);
        assert_eq!(smi_cues.len(), 1);
        assert_eq!(smi_cues[0].format, SubtitleFormat::Sami);
        assert_eq!(smi_cues[0].start_pts_90k, 2_000 * 90);

        let tmp = "00:00:05:Hello TMP|Second line\n00:00:08:Bye\n";
        let tmp_cues = parse_subtitles_auto(tmp, 0);
        assert_eq!(tmp_cues.len(), 2);
        assert_eq!(tmp_cues[0].format, SubtitleFormat::Tmp);

        let ttml = "<tt><body><div><p begin=\"00:00:01.000\" end=\"00:00:03.000\">TTML Cue</p></div></body></tt>";
        let ttml_cues = parse_subtitles_auto(ttml, 0);
        assert_eq!(ttml_cues.len(), 1);
        assert_eq!(ttml_cues[0].format, SubtitleFormat::Ttml);
        assert_eq!(ttml_cues[0].text, "TTML Cue");

        // 6. OpenSubtitles 64-bit hash calculation
        let sample = vec![0x01u8; 131_072];
        let mut cursor = std::io::Cursor::new(&sample);
        let hash = compute_opensubtitles_hash_reader(&mut cursor, sample.len() as u64).unwrap();
        assert_eq!(hash.len(), 16);
    }

    #[test]
    fn codec_licensing_policy_iec61937_passthrough_and_disc_encryption() {
        // 1. Tier 1 software decode cut: Dolby AC-4 is passthrough-only
        assert!(!AudioCodec::Ac4.supports_software_decode());
        assert!(AudioCodec::Ac4.supports_iec61937_passthrough());
        assert!(AudioCodec::Ac3.supports_software_decode());
        assert!(AudioCodec::Eac3.supports_software_decode());
        assert!(AudioCodec::Eac3Atmos.supports_software_decode());
        assert!(AudioCodec::TrueHd.supports_software_decode());
        assert!(AudioCodec::Dts.supports_software_decode());
        assert!(AudioCodec::DtsHd.supports_software_decode());
        assert!(!AudioCodec::Flac.supports_iec61937_passthrough());

        // 2. E-AC-3 Atmos emits a clean 5-byte 5.1/7.1 bed `dec3` cookie (no JOC SW object extension)
        //    while keeping the raw syncframe intact for IEC 61937 HDMI passthrough.
        let mut eac3_sync = vec![0x0Bu8, 0x77, 0x00, 0x0F, 0xBF, 0x80]; // frmsiz=15 -> 32 bytes, strmtyp=0, fscod=0 (48kHz), numblkscod=3 (6 blocks)
        eac3_sync.resize(32, 0x00);
        eac3_sync[5] = 16 << 3; // bsid=16 (E-AC-3)
        let mut framer = BroadcastAudioFramer::new();
        let eac3_frames = framer.push_pes(AudioCodec::Eac3Atmos, &eac3_sync, 90_000);
        assert_eq!(eac3_frames.len(), 1);
        assert_eq!(eac3_frames[0].codec, AudioCodec::Eac3Atmos);
        assert_eq!(eac3_frames[0].new_format.as_ref().unwrap().magic_cookie.len(), 5);

        // 3. IEC 61937 compressed bitstream burst framing (`Pa=0xF872`, `Pb=0x4E1F`)
        let burst_cases = [
            (AudioCodec::Ac3, 0x0001u16, 6_144usize),
            (AudioCodec::Eac3Atmos, 0x0015u16, 24_576usize),
            (AudioCodec::Ac4, 0x0017u16, 24_576usize),
            (AudioCodec::DtsHd, 0x0011u16, 32_768usize),
            (AudioCodec::TrueHd, 0x0016u16, 61_440usize),
        ];
        for (codec, expected_pc, expected_len) in burst_cases {
            let f = NormalizedAudioFrame {
                codec,
                data: vec![0x11, 0x22, 0x33, 0x44],
                pts_90k: 0,
                sample_count: 1536,
                new_format: None,
            };
            let burst = pack_iec61937_burst(&f).expect("expected IEC 61937 burst");
            assert_eq!(burst.len(), expected_len);
            assert_eq!(u16::from_le_bytes([burst[0], burst[1]]), 0xF872);
            assert_eq!(u16::from_le_bytes([burst[2], burst[3]]), 0x4E1F);
            assert_eq!(u16::from_le_bytes([burst[4], burst[5]]), expected_pc);
            // Payload words are byte-swapped into 16-bit big-endian wire order
            assert_eq!(&burst[8..12], &[0x22, 0x11, 0x44, 0x33]);
        }

        // 4. Runtime FFmpeg/libmpv fallback helper covers Tier 3 legacy video & unencrypted disc paths
        assert!(requires_ffmpeg_fallback_for_path("/nas/movie.rmvb"));
        assert!(requires_ffmpeg_fallback_for_path("/nas/clip.wmv"));
        assert!(requires_ffmpeg_fallback_for_path("/nas/old.divx"));
        assert!(requires_ffmpeg_fallback_for_path("/nas/disc/BDMV/STREAM/00000.m2ts") == false);
        assert!(requires_ffmpeg_fallback_for_path("/nas/disc.iso"));
        assert!(requires_ffmpeg_fallback_for_path("/nas/audio.truehd"));

        // 5. Cut AACS/BD+/CSS decryption: detect CSS scrambling & AACS/BD+ directories
        let mut clean_vob = vec![0u8; 2048];
        clean_vob[0..4].copy_from_slice(&[0x00, 0x00, 0x01, 0xBA]);
        assert!(!is_mpeg_ps_vob_css_scrambled(&clean_vob));

        let mut css_vob = clean_vob.clone();
        css_vob[20] = 0x30; // PES_scrambling_control != 0
        assert!(is_mpeg_ps_vob_css_scrambled(&css_vob));

        let tmp_base = std::env::temp_dir().join(format!("ferrite_disc_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_base);
        let unenc_bdmv = tmp_base.join("unenc/BDMV/STREAM");
        std::fs::create_dir_all(&unenc_bdmv).unwrap();
        let main_m2ts = unenc_bdmv.join("00000.m2ts");
        std::fs::write(&main_m2ts, vec![0u8; 32]).unwrap();
        assert_eq!(detect_disc_encryption(&tmp_base.join("unenc")), DiscEncryptionStatus::Unencrypted);
        assert_eq!(resolve_unencrypted_disc_title(&tmp_base.join("unenc")).unwrap(), Some(main_m2ts));

        let aacs_dir = tmp_base.join("enc_aacs");
        std::fs::create_dir_all(aacs_dir.join("BDMV/STREAM")).unwrap();
        std::fs::create_dir_all(aacs_dir.join("AACS")).unwrap();
        std::fs::write(aacs_dir.join("AACS/Unit_Key_RO.inf"), b"key").unwrap();
        assert_eq!(detect_disc_encryption(&aacs_dir), DiscEncryptionStatus::EncryptedAacs);
        assert!(resolve_unencrypted_disc_title(&aacs_dir).is_err());

        let bdplus_dir = tmp_base.join("enc_bdplus");
        std::fs::create_dir_all(bdplus_dir.join("BDSVM")).unwrap();
        assert_eq!(detect_disc_encryption(&bdplus_dir), DiscEncryptionStatus::EncryptedBdPlus);
        assert!(resolve_unencrypted_disc_title(&bdplus_dir).is_err());
        let _ = std::fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn simd_crates_symphonia_and_engine_capabilities_work() {
        // 1. EngineCapabilities JSON serialization via serde_json
        let cap_json = engine_capabilities_json();
        assert!(cap_json.contains("\"engineBackend\""));
        assert!(cap_json.contains("Symphonia"));
        assert!(cap_json.contains("\"ac4Policy\""));
        assert!(cap_json.contains("\"spatialObjectsPolicy\""));
        assert!(cap_json.contains("\"dolbyVisionPolicy\""));
        assert!(cap_json.contains("\"discPolicy\""));

        // 2. crc32fast matches standard IEEE 802.3 vector
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);

        // 3. SIMD Annex-B splitting handles 3-byte, 4-byte, and trailing zero padding
        let annex_b = [
            0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x00, 0x00, 0x00,
            0x00, 0x01, 0x65, 0x88, 0x00, 0x00,
        ];
        let nals = split_annex_b_nals(&annex_b);
        assert_eq!(nals.len(), 3);
        assert_eq!(nals[0], &[0x67, 0x42]);
        assert_eq!(nals[1], &[0x68, 0xCE]);
        assert_eq!(nals[2], &[0x65, 0x88]);

        // 4. Symphonia pure-Rust probe reads valid PCM WAV metadata & duration
        let mut wav = Vec::with_capacity(44 + 8000 * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&((36 + 8000 * 2) as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&8000u32.to_le_bytes()); // 8 kHz
        wav.extend_from_slice(&16000u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&((8000 * 2) as u32).to_le_bytes());
        wav.resize(44 + 8000 * 2, 0);

        let meta = inspect_container_with_symphonia(&wav, Some("wav")).expect("symphonia wav");
        assert_eq!(meta.audio_codec.as_deref(), Some("PCM"));
        assert_eq!(meta.duration_ms, Some(1000));
        assert_eq!(meta.tracks.len(), 1);
    }

    #[test]
    fn media_demuxer_security_regression_guards() {
        // 1. FLV oversized data_offset (> 1 MiB) must trigger fallback instead of unbounded buffering
        let mut flv = FlvDemuxer::new();
        let malicious_hdr: [u8; 13] = [
            b'F', b'L', b'V', 0x01, 0x05, // FLV v1 audio+video
            0x7F, 0xFF, 0xFF, 0xFF,       // huge 2 GiB data_offset
            0x00, 0x00, 0x00, 0x00,
        ];
        let events = flv.push_bytes(&malicious_hdr);
        assert!(
            events.iter().any(|ev| matches!(ev, PipelineEvent::FallbackToNativePlayer(_))),
            "FlvDemuxer must reject oversized data_offset"
        );

        // 2. LATM zero sample rate must not panic (divide-by-zero guard)
        let mut audio_framer = BroadcastAudioFramer::new();
        let latm_zero_hz = [0x56, 0xE0, 0x06, 0x20, 0x00, 0x17, 0x80, 0x00, 0x00, 0x00];
        let frames = audio_framer.push_latm_loas_pes(&latm_zero_hz, 90_000);
        assert!(frames.is_empty());

        // 3. Deeply nested EBML Master elements must terminate cleanly without stack overflow
        let mut deep_ebml = vec![0x1A, 0x45, 0xDF, 0xA3, 0x80]; // EBML header
        for _ in 0..80 {
            deep_ebml.extend_from_slice(&[0x10, 0x43, 0xA7, 0x70, 0xFF]);
        }
        let meta = inspect_container_bytes(&deep_ebml, Some("mkv"));
        assert!(meta.map_or(true, |m| m.chapters.is_empty()));
    }
}
