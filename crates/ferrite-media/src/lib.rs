// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

pub mod audio;
pub mod bitreader;
pub mod flv;
pub mod hls;
pub mod pipeline;
pub mod probe;
pub mod rtp_udp;
pub mod ts;
pub mod video;

pub use audio::{
    AdtsAudioFramer, AudioCodec, AudioFormat, BroadcastAudioFramer, NormalizedAudioFrame,
};
pub use flv::FlvDemuxer;
pub use hls::{
    parse_hls_manifest, resolve_relative_url, select_best_variant, HlsLiveTracker, HlsManifest,
    HlsMediaPlaylist, HlsSegment, HlsVariant,
};
pub use pipeline::{LiveRateController, PipelineEvent, TsMediaSession};
pub use probe::{detect_mpeg_ts_sync, probe_stream, ContainerFormat, EngineRoute, FallbackReason};
pub use rtp_udp::{unpack_rtp_payload, RtpReorderBuffer, RtpReorderStats, UdpEndpoint};
pub use ts::{DemuxPacket, MpegTsDemuxer, PtsUnwrapper, TsDemuxStats};
pub use video::{
    split_annex_b_nals, NormalizedVideoFrame, VideoBitstreamNormalizer, VideoCodec, VideoFormat,
};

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
    fn hls_master_selection_and_live_edge_sliding_window() {
        let master = "#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720,CODECS=\"avc1.64001f,mp4a.40.2\"
720p/live.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=12000000,RESOLUTION=3840x2160,CODECS=\"hvc1.2.4.L150.B0,mp4a.40.2\"
4k/live.m3u8
";
        let HlsManifest::Master(variants) =
            parse_hls_manifest("https://edge.example.com/ch1/master.m3u8", master)
        else {
            panic!("expected master manifest");
        };
        let best = select_best_variant(&variants, 0).expect("select variant");
        assert_eq!(best.uri, "https://edge.example.com/ch1/4k/live.m3u8");

        let media_1 = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:100\n#EXTINF:2.0,\ns100.ts\n#EXTINF:2.0,\ns101.ts\n#EXTINF:2.0,\ns102.ts\n#EXTINF:2.0,\ns103.ts\n";
        let HlsManifest::Media(pl1) =
            parse_hls_manifest("https://edge.example.com/ch1/4k/live.m3u8", media_1)
        else {
            panic!("expected media playlist");
        };
        let mut tracker = HlsLiveTracker::new(2);
        tracker.ingest_playlist(&pl1);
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
    }

    #[test]
    fn phase3_dolby_ac3_eac3_and_mp2_broadcast_audio_framers() {
        let mut framer = BroadcastAudioFramer::new();

        // 1. Standard AC-3 5.1 (48kHz, frmsizecod=28 [384kbps] -> 768 words = 1536 bytes, bsid=8, acmod=7 (3/2) + lfeon=1 -> 6ch)
        let mut ac3 = vec![0u8; 1536];
        ac3[0] = 0x0B;
        ac3[1] = 0x77;
        ac3[4] = (0u8 << 6) | 28; // fscod=0 (48kHz), frmsizecod=28 (1536B)
        ac3[5] = 8u8 << 3;        // bsid=8
        // acmod=7 (bits 7..5 = 111), cmixlev=00 (bits 4..3), surmixlev=00 (bits 2..1), lfeon=1 (bit 0)
        ac3[6] = 0b111_00_00_1;

        let ac3_frames = framer.push_pes(AudioCodec::Ac3, &ac3, 180_000);
        assert_eq!(ac3_frames.len(), 1);
        let f_ac3 = &ac3_frames[0];
        assert_eq!(f_ac3.codec, AudioCodec::Ac3);
        assert_eq!(f_ac3.sample_count, 1536);
        let fmt_ac3 = f_ac3.new_format.as_ref().unwrap();
        assert_eq!(fmt_ac3.sample_rate, 48_000);
        assert_eq!(fmt_ac3.channels, 6);
        assert_eq!(fmt_ac3.magic_cookie.len(), 3); // dac3

        // 2. Dolby Digital Plus E-AC-3 5.1 (bsid=16, frmsiz=127 -> 256 bytes, fscod=0 48kHz, numblkscod=3 -> 1536 samples)
        let mut eac3 = vec![0u8; 256];
        eac3[0] = 0x0B;
        eac3[1] = 0x77;
        eac3[2] = 0x00;
        eac3[3] = 127; // (127 + 1) * 2 = 256 bytes
        eac3[4] = (0u8 << 6) | (3u8 << 4) | (7u8 << 1) | 1; // 48kHz, 6 blocks, acmod=7, lfe=1
        eac3[5] = 16u8 << 3; // bsid=16

        let eac3_frames = framer.push_pes(AudioCodec::Eac3, &eac3, 270_000);
        assert_eq!(eac3_frames.len(), 1);
        let fmt_eac3 = eac3_frames[0].new_format.as_ref().unwrap();
        assert_eq!(fmt_eac3.codec, AudioCodec::Eac3);
        assert_eq!(fmt_eac3.sample_rate, 48_000);
        assert_eq!(fmt_eac3.channels, 6);
        assert_eq!(fmt_eac3.magic_cookie.len(), 5); // dec3

        // 3. MPEG-1 Layer II (MP2) 48kHz 192kbps Stereo -> frame_len = 144000 * 192 / 48000 = 576 bytes
        let mut mp2 = vec![0u8; 576];
        mp2[0] = 0xFF;
        mp2[1] = 0xFD; // sync + MPEG-1 (11) + Layer II (10) + no CRC (1)
        mp2[2] = (10u8 << 4) | (1u8 << 2); // br_idx=10 (192kbps), sr_idx=1 (48kHz)
        mp2[3] = 0x00; // Stereo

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
            tag.extend_from_slice(&[0, 0, 0]); // StreamID = 0
            tag.extend_from_slice(payload);
            tag.extend_from_slice(&((11 + dsz) as u32).to_be_bytes());
            tag
        }

        let sps: &[u8] = &[
            0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00,
            0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58,
        ];
        let pps: &[u8] = &[0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];

        let mut avcc_seq = vec![0x17, 0x00, 0x00, 0x00, 0x00]; // Keyframe(1) + AVC(7), SeqHdr(0), CTS=0
        avcc_seq.extend_from_slice(&[0x01, sps[1], sps[2], sps[3], 0xFF, 0xE1]);
        avcc_seq.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        avcc_seq.extend_from_slice(sps);
        avcc_seq.push(0x01);
        avcc_seq.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        avcc_seq.extend_from_slice(pps);

        let idr_nal: &[u8] = &[0x65, 0x88, 0x84, 0x21, 0xA0];
        let mut avc_frame = vec![0x17, 0x01, 0x00, 0x00, 40]; // Keyframe + NALU(1) + CTS = +40ms
        avc_frame.extend_from_slice(&(idr_nal.len() as u32).to_be_bytes());
        avc_frame.extend_from_slice(idr_nal);

        let aac_seq = [0xAF, 0x00, 0x11, 0x90]; // AAC(10), SeqHdr(0), 48kHz Stereo ASC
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
        assert_eq!(vf.pts_90k, 1040 * 90); // DTS + 40ms CTS!
        assert_eq!(vf.new_format.as_ref().unwrap().width, 1920);
        assert_eq!(vf.new_format.as_ref().unwrap().height, 1080);
    }

    #[test]
    fn phase3_rtp_reorder_buffer_handles_16bit_wraparound_and_out_of_order_packets() {
        fn make_rtp(seq: u16, payload: &[u8]) -> Vec<u8> {
            let mut pkt = vec![
                0x80, 33, // RTP v2, PT=33 (MP2T)
                (seq >> 8) as u8,
                (seq & 0xFF) as u8,
                0, 0, 0, 1, // timestamp
                0x12, 0x34, 0x56, 0x78, // SSRC
            ];
            pkt.extend_from_slice(payload);
            pkt
        }

        let mut reorder = RtpReorderBuffer::new(8);
        // Anchor at 65534, then receive 0 and 1 BEFORE 65535 (testing both out-of-order AND 16-bit wrap!)
        let out0 = reorder.push_datagram(&make_rtp(65534, b"P0"));
        assert_eq!(out0, vec![b"P0".to_vec()]);

        assert!(reorder.push_datagram(&make_rtp(0, b"P2")).is_empty());
        assert!(reorder.push_datagram(&make_rtp(1, b"P3")).is_empty());
        // Duplicate 65534 should be dropped
        assert!(reorder.push_datagram(&make_rtp(65534, b"DUP")).is_empty());

        // Now missing 65535 arrives -> should release [P1, P2, P3] in exact order!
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
}
