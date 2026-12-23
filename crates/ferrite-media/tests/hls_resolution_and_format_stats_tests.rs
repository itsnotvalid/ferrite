// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Integration tests for M3U8 variant resolution discovery, max-height selection (Auto = 0 default),
// audio-only variant exclusion, VP9 Profile 2 HDR10 scoring, playlist extension recognition,
// and local Incoming Codec + Playback Format stream inspection.

use ferrite_media::{
    describe_stream_and_playback_formats, is_playlist_extension, list_hls_resolutions,
    parse_hls_manifest, probe_stream, select_best_variant_with_options, AudioCodec, AudioFormat,
    ContainerFormat, EngineRoute, FallbackReason, HdrFormat, HdrPreference, HlsLiveTracker,
    HlsManifest, PipelineEvent, TsMediaSession, VideoCodec, VideoColorimetry, VideoFormat,
};

#[test]
fn hls_variant_resolution_discovery_excludes_audio_only_and_orders_descending() {
    let manifest_text = "\
#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=192000,CODECS=\"mp4a.40.2\"
audio_only.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1400000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\"
360p.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4800000,RESOLUTION=1920x1080,FRAME-RATE=50.0,CODECS=\"avc1.640028,mp4a.40.2\"
1080p_50.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=6200000,RESOLUTION=1920x1080,FRAME-RATE=60.0,CODECS=\"hvc1.1.6.L120.90,ec-3\"
1080p_60.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=16000000,RESOLUTION=3840x2160,FRAME-RATE=60.0,VIDEO-RANGE=PQ,CODECS=\"vp09.02.51.10,opus\"
2160p_vp9_hdr10.m3u8
";
    let HlsManifest::Master(variants) =
        parse_hls_manifest("https://cdn.example.com/master.m3u8", manifest_text)
    else {
        panic!("expected HLS master manifest");
    };

    let options = list_hls_resolutions(&variants);
    let heights: Vec<u32> = options.iter().map(|o| o.height).collect();
    assert_eq!(heights, vec![2160, 1080, 360]);
    assert_eq!(options[0].label, "2160p (4K)");
    assert_eq!(options[0].video_range, "PQ");
    assert_eq!(options[1].max_bandwidth, 6_200_000);

    // Default Auto (max_height = 0) picks 2160p HDR10 VP9.2
    let auto = select_best_variant_with_options(&variants, 0, 0, HdrPreference::Auto)
        .expect("select Auto variant");
    assert_eq!(auto.height, Some(2160));
    assert!(auto.uri.ends_with("2160p_vp9_hdr10.m3u8"));

    // Capped at 1080p picks highest-quality 1080p variant (6.2 Mbps HEVC)
    let cap_1080 = select_best_variant_with_options(&variants, 0, 1080, HdrPreference::Auto)
        .expect("select 1080p capped variant");
    assert_eq!(cap_1080.height, Some(1080));
    assert!(cap_1080.uri.ends_with("1080p_60.m3u8"));

    // Cap below minimum video height (240p) falls back gracefully to lowest real video rung (360p), never audio-only
    let cap_240 = select_best_variant_with_options(&variants, 0, 240, HdrPreference::Auto)
        .expect("select fallback lowest video variant");
    assert_eq!(cap_240.height, Some(360));
    assert!(cap_240.uri.ends_with("360p.m3u8"));
}

#[test]
fn playlist_extensions_and_stream_format_statistics_describe_incoming_and_playback_formats() {
    assert!(is_playlist_extension("m3u8"));
    assert!(is_playlist_extension("M3U8"));
    assert!(is_playlist_extension("m3u"));
    assert!(!is_playlist_extension("mkv"));

    let vfmt = VideoFormat {
        codec: VideoCodec::Hevc,
        width: 3840,
        height: 2160,
        bit_depth: 10,
        is_interlaced: false,
        hdr_format: HdrFormat::Hdr10,
        dolby_vision_profile: None,
        colorimetry: VideoColorimetry {
            color_primaries: 9,
            transfer_characteristics: 16,
            matrix_coefficients: 9,
            full_range: false,
        },
        hdr_static: ferrite_media::HdrStaticMetadata::default(),
        profile_idc: 2,
        level_idc: 150,
        parameter_sets: vec![vec![0x40, 0x01], vec![0x42, 0x01], vec![0x44, 0x01]],
    };
    let afmt = AudioFormat {
        codec: AudioCodec::Eac3Atmos,
        sample_rate: 48_000,
        channels: 6,
        bit_depth: 16,
        samples_per_frame: 1536,
        magic_cookie: Vec::new(),
    };

    let pcm_stats = describe_stream_and_playback_formats(Some(&vfmt), Some(&afmt), "auto");
    assert!(pcm_stats.incoming_codec.contains("HEVC") || pcm_stats.incoming_codec.contains("H.265"));
    assert!(pcm_stats.incoming_codec.contains("Atmos") || pcm_stats.incoming_codec.contains("E-AC-3"));
    assert!(pcm_stats.playback_video_format.contains("10-bit"));
    assert!(pcm_stats.playback_video_format.contains("HDR10"));
    assert!(pcm_stats.playback_audio_format.contains("PCM"));

    let pass_stats = describe_stream_and_playback_formats(Some(&vfmt), Some(&afmt), "passthrough");
    assert!(pass_stats.playback_audio_format.contains("IEC 61937"));

    // Verify TsMediaSession::format_stats works cleanly on an idle/probing session
    let sess = TsMediaSession::new("https://live.example.com/stream.m3u8", 500.0);
    let idle_stats = sess.format_stats("auto");
    assert!(!idle_stats.incoming_codec.is_empty());
}

fn mp4_box(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
    out.extend_from_slice(fourcc);
    out.extend_from_slice(payload);
    out
}

#[test]
fn only_variants_referencing_separate_audio_need_the_master() {
    let master = r#"#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=900000,AUDIO="main"
video.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=400000,AUDIO="inline"
combined.m3u8
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="inline",NAME="English"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="inline",URI="sub.m3u8"
#EXT-X-MEDIA:URI="audio.m3u8",NAME="English, stereo",GROUP-ID="main",TYPE=AUDIO
"#;
    let HlsManifest::Master(variants) = parse_hls_manifest("https://example.com/", master) else {
        panic!("expected master playlist");
    };
    assert!(variants[0].has_external_audio);
    assert_eq!(variants[0].audio_group.as_deref(), Some("main"));
    assert_eq!(
        variants[0].audio_uri.as_deref(),
        Some("https://example.com/audio.m3u8")
    );
    assert!(!variants[1].has_external_audio);
    assert_eq!(variants[1].audio_uri, None);
}

#[test]
fn unsupported_hls_layouts_fall_back_before_advancing_the_live_window() {
    let base = "https://example.com/live.m3u8";
    let mut tracker = HlsLiveTracker::new(2);
    let parse = |text: &str| {
        let HlsManifest::Media(media) = parse_hls_manifest(base, text) else {
            panic!("expected media playlist");
        };
        media
    };
    let map = "#EXT-X-MAP:URI=\"init.mp4\"";
    let empty = parse(&format!("#EXTM3U\n{map}\n"));
    assert!(!empty.has_fmp4_init_map && empty.init_map_uri.is_none());
    let mut live = HlsLiveTracker::new(2);
    live.ingest_playlist(&empty).unwrap();
    live.ingest_playlist(&parse("#EXTM3U\n#EXTINF:2,\nfirst.ts"))
        .unwrap();
    assert!(live.pop_next_segment().unwrap().uri.ends_with("first.ts"));
    let segment = "#EXTINF:2,\npart.m4s";
    for (body, reason) in [
        (
            format!("{map},BYTERANGE=\"800@0\"\n{segment}"),
            FallbackReason::HlsByteRange,
        ),
        (
            "#EXTINF:2,\n#EXT-X-BYTERANGE:500@800\none.ts".into(),
            FallbackReason::HlsByteRange,
        ),
        (
            format!("#EXT-X-MAP:URI=\"\"\n{segment}"),
            FallbackReason::FragmentedMp4Hls,
        ),
        (
            format!("#EXT-X-MAP:URI=\"file:///media.mp4\"\n{segment}"),
            FallbackReason::FragmentedMp4Hls,
        ),
        (
            format!("{segment}\n{map}\n{segment}"),
            FallbackReason::FragmentedMp4Hls,
        ),
        (
            format!("{map}\n{segment}\n#EXT-X-DISCONTINUITY\n#EXT-X-MAP:URI=\"b.mp4\"\n{segment}"),
            FallbackReason::FragmentedMp4Hls,
        ),
        (
            format!("#EXT-X-KEY:METHOD=AES-128,URI=\"key\"\n{map}\n{segment}"),
            FallbackReason::EncryptedHls,
        ),
    ] {
        let text = format!("#EXTM3U\n{body}\n");
        assert_eq!(
            probe_stream(base, None, text.as_bytes()),
            EngineRoute::NativePlayerFallback(reason.clone())
        );
        assert_eq!(tracker.ingest_playlist(&parse(&text)), Err(reason));
        assert_eq!(tracker.queued_count(), 0);
    }
    let first = format!("#EXTM3U\n{map}\n{segment}\n");
    assert_eq!(
        probe_stream(base, None, first.as_bytes()),
        EngineRoute::RustPipeline(ContainerFormat::HlsManifest)
    );
    tracker.ingest_playlist(&parse(&first)).unwrap();
    assert_eq!(tracker.pop_next_segment().unwrap().sequence, 0);
    let next = format!("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:1\n{map}\n{segment}\n");
    for changed in [next.replace("init.mp4", "other.mp4"), next.replace(map, "")] {
        assert_eq!(
            tracker.ingest_playlist(&parse(&changed)),
            Err(FallbackReason::FragmentedMp4Hls)
        );
        assert_eq!(tracker.queued_count(), 0);
    }
    tracker.ingest_playlist(&parse(&next)).unwrap();
    assert_eq!(tracker.pop_next_segment().unwrap().sequence, 1);
}

#[test]
fn fmp4_hls_init_map_and_cmaf_demuxer_decode_video_and_audio_without_fallback() {
    let media_m3u8 = "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:4
#EXT-X-MEDIA-SEQUENCE:10
#EXT-X-MAP:URI=\"init/main_init.mp4\"
#EXTINF:4.000,
seg_10.m4s
";
    match parse_hls_manifest("https://cdn.example.com/live/1080p/index.m3u8", media_m3u8) {
        HlsManifest::Media(m) => {
            assert!(m.has_fmp4_init_map);
            assert_eq!(
                m.init_map_uri.as_deref(),
                Some("https://cdn.example.com/live/1080p/init/main_init.mp4")
            );
            assert_eq!(m.segments.len(), 1);
            assert_eq!(
                m.segments[0].uri,
                "https://cdn.example.com/live/1080p/seg_10.m4s"
            );
        }
        _ => panic!("expected media playlist"),
    }

    // Build synthetic CMAF init segment (`ftyp` + `moov` with H.264 track 1 + AAC track 2)
    let ftyp = mp4_box(b"ftyp", b"iso5\x00\x00\x00\x01iso6mp41");

    // Video trak (track_id = 1, timescale = 90000, avc1 + avcC)
    let mut tkhd_v = vec![0u8; 84];
    tkhd_v[12..16].copy_from_slice(&1u32.to_be_bytes());
    let mut mdhd_v = vec![0u8; 24];
    mdhd_v[12..16].copy_from_slice(&90_000u32.to_be_bytes());
    let mut hdlr_v = vec![0u8; 25];
    hdlr_v[8..12].copy_from_slice(b"vide");
    let sps = vec![0x67, 0x64, 0x00, 0x28];
    let pps = vec![0x68, 0xEE, 0x3C, 0x80];
    let mut avcc_body = vec![1, 0x64, 0x00, 0x28, 0xFF, 0xE1];
    avcc_body.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    avcc_body.extend_from_slice(&sps);
    avcc_body.push(1);
    avcc_body.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    avcc_body.extend_from_slice(&pps);
    let mut avc1_body = vec![0u8; 78];
    avc1_body[24..26].copy_from_slice(&1920u16.to_be_bytes());
    avc1_body[26..28].copy_from_slice(&1080u16.to_be_bytes());
    avc1_body.extend_from_slice(&mp4_box(b"avcC", &avcc_body));
    let mut stsd_v = vec![0u8; 8];
    stsd_v[4..8].copy_from_slice(&1u32.to_be_bytes());
    stsd_v.extend_from_slice(&mp4_box(b"avc1", &avc1_body));
    let mut mdia_v = Vec::new();
    mdia_v.extend_from_slice(&mp4_box(b"mdhd", &mdhd_v));
    mdia_v.extend_from_slice(&mp4_box(b"hdlr", &hdlr_v));
    mdia_v.extend_from_slice(&mp4_box(b"minf", &mp4_box(b"stbl", &mp4_box(b"stsd", &stsd_v))));
    let mut trak_v = Vec::new();
    trak_v.extend_from_slice(&mp4_box(b"tkhd", &tkhd_v));
    trak_v.extend_from_slice(&mp4_box(b"mdia", &mdia_v));

    // Audio trak (track_id = 2, timescale = 48000, mp4a + esds with 48kHz stereo AAC-LC ASC 0x11 0x90)
    let mut tkhd_a = vec![0u8; 84];
    tkhd_a[12..16].copy_from_slice(&2u32.to_be_bytes());
    let mut mdhd_a = vec![0u8; 24];
    mdhd_a[12..16].copy_from_slice(&48_000u32.to_be_bytes());
    let mut hdlr_a = vec![0u8; 25];
    hdlr_a[8..12].copy_from_slice(b"soun");
    let mut esds_body = vec![0u8; 4]; // fullbox version/flags
    // ES_Descriptor (0x03) -> DecoderConfigDescriptor (0x04) -> DecoderSpecificInfo (0x05) = [0x11, 0x90]
    esds_body.extend_from_slice(&[
        0x03, 22, 0x00, 0x02, 0x00,
        0x04, 17, 0x40, 0x15, 0x00, 0x00, 0x00, 0x00, 0x01, 0xF4, 0x00, 0x00, 0x01, 0xF4, 0x00,
        0x05, 2, 0x11, 0x90,
    ]);
    let mut mp4a_body = vec![0u8; 28];
    mp4a_body[16..18].copy_from_slice(&2u16.to_be_bytes());
    mp4a_body[18..20].copy_from_slice(&16u16.to_be_bytes());
    mp4a_body[24..28].copy_from_slice(&(48_000u32 << 16).to_be_bytes());
    mp4a_body.extend_from_slice(&mp4_box(b"esds", &esds_body));
    let mut stsd_a = vec![0u8; 8];
    stsd_a[4..8].copy_from_slice(&1u32.to_be_bytes());
    stsd_a.extend_from_slice(&mp4_box(b"mp4a", &mp4a_body));
    let mut mdia_a = Vec::new();
    mdia_a.extend_from_slice(&mp4_box(b"mdhd", &mdhd_a));
    mdia_a.extend_from_slice(&mp4_box(b"hdlr", &hdlr_a));
    mdia_a.extend_from_slice(&mp4_box(b"minf", &mp4_box(b"stbl", &mp4_box(b"stsd", &stsd_a))));
    let mut trak_a = Vec::new();
    trak_a.extend_from_slice(&mp4_box(b"tkhd", &tkhd_a));
    trak_a.extend_from_slice(&mp4_box(b"mdia", &mdia_a));

    let mut moov_body = Vec::new();
    moov_body.extend_from_slice(&mp4_box(b"trak", &trak_v));
    moov_body.extend_from_slice(&mp4_box(b"trak", &trak_a));
    let mut init_seg = ftyp;
    init_seg.extend_from_slice(&mp4_box(b"moov", &moov_body));

    // Build synthetic media fragment (`moof` + `mdat`) with 1 video IDR frame + 1 AAC frame
    let vid_sample = vec![0x00, 0x00, 0x00, 0x04, 0x65, 0x88, 0x84, 0x21];
    let aud_sample = vec![0x21, 0x10, 0x04, 0x60, 0x8C, 0x1C];

    let build_moof = |vid_data_off: i32, aud_data_off: i32| -> Vec<u8> {
        let mut tfhd_v = vec![0u8; 8];
        tfhd_v[4..8].copy_from_slice(&1u32.to_be_bytes());
        let mut tfdt_v = vec![0u8; 8];
        tfdt_v[4..8].copy_from_slice(&90_000u32.to_be_bytes());
        let mut trun_v = vec![0x00, 0x00, 0x03, 0x01]; // data_offset + sample_dur + sample_size
        trun_v.extend_from_slice(&1u32.to_be_bytes());
        trun_v.extend_from_slice(&vid_data_off.to_be_bytes());
        trun_v.extend_from_slice(&3000u32.to_be_bytes());
        trun_v.extend_from_slice(&(vid_sample.len() as u32).to_be_bytes());
        let mut traf_v = Vec::new();
        traf_v.extend_from_slice(&mp4_box(b"tfhd", &tfhd_v));
        traf_v.extend_from_slice(&mp4_box(b"tfdt", &tfdt_v));
        traf_v.extend_from_slice(&mp4_box(b"trun", &trun_v));

        let mut tfhd_a = vec![0u8; 8];
        tfhd_a[4..8].copy_from_slice(&2u32.to_be_bytes());
        let mut tfdt_a = vec![0u8; 8];
        tfdt_a[4..8].copy_from_slice(&48_000u32.to_be_bytes());
        let mut trun_a = vec![0x00, 0x00, 0x03, 0x01];
        trun_a.extend_from_slice(&1u32.to_be_bytes());
        trun_a.extend_from_slice(&aud_data_off.to_be_bytes());
        trun_a.extend_from_slice(&1024u32.to_be_bytes());
        trun_a.extend_from_slice(&(aud_sample.len() as u32).to_be_bytes());
        let mut traf_a = Vec::new();
        traf_a.extend_from_slice(&mp4_box(b"tfhd", &tfhd_a));
        traf_a.extend_from_slice(&mp4_box(b"tfdt", &tfdt_a));
        traf_a.extend_from_slice(&mp4_box(b"trun", &trun_a));

        let mut moof_body = Vec::new();
        moof_body.extend_from_slice(&mp4_box(b"traf", &traf_v));
        moof_body.extend_from_slice(&mp4_box(b"traf", &traf_a));
        mp4_box(b"moof", &moof_body)
    };

    let moof_len = build_moof(0, 0).len() as i32;
    let moof = build_moof(moof_len + 8, moof_len + 8 + vid_sample.len() as i32);
    let mut mdat_payload = Vec::new();
    mdat_payload.extend_from_slice(&vid_sample);
    mdat_payload.extend_from_slice(&aud_sample);
    let mdat = mp4_box(b"mdat", &mdat_payload);

    let mut sess = TsMediaSession::new("https://cdn.example.com/live/1080p/index.m3u8", 500.0);
    let ev1 = sess.push_chunk(&init_seg);
    assert!(ev1.is_empty());

    let mut frag = moof;
    frag.extend_from_slice(&mdat);
    let mut checked = TsMediaSession::new("https://example.com/live.m3u8", 500.0);
    assert!(matches!(
        checked.push_chunk(&frag).as_slice(),
        [PipelineEvent::FallbackToNativePlayer(
            FallbackReason::FragmentedMp4Hls
        )]
    ));
    for bad in [
        &[][..],
        b"not an init segment",
        &init_seg[..init_seg.len() - 1],
        &frag,
    ] {
        assert!(!checked.set_fmp4_init(bad));
    }
    assert!(checked.set_fmp4_init(&init_seg));
    for tag in [b"avc1", b"mp4a", b"avcC", b"esds"] {
        let mut bad = init_seg.clone();
        let pos = bad.windows(4).position(|w| w == tag).unwrap();
        bad[pos..pos + 4].copy_from_slice(b"free");
        assert!(!checked.set_fmp4_init(&bad));
    }
    let mut truncated = init_seg.clone();
    let audio = truncated.windows(4).rposition(|w| w == b"trak").unwrap();
    truncated[audio - 4..audio].copy_from_slice(&(trak_a.len() as u32 + 9).to_be_bytes());
    assert!(!checked.set_fmp4_init(&truncated));

    let mut excessive = frag.clone();
    let trun = excessive.windows(4).position(|w| w == b"trun").unwrap();
    excessive[trun + 8..trun + 12].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(matches!(
        checked.push_chunk(&excessive).as_slice(),
        [PipelineEvent::FallbackToNativePlayer(
            FallbackReason::FragmentedMp4Hls
        )]
    ));
    checked.notify_segment_boundary(true);
    let mut split = TsMediaSession::new("https://example.com/live.m3u8", 500.0);
    for bytes in init_seg.chunks(4) {
        assert!(split.push_chunk(bytes).is_empty());
    }
    let ev2 = sess.push_chunk(&frag);
    for output in [checked.push_chunk(&frag), split.push_chunk(&frag)] {
        assert_eq!(output.len(), 2);
        assert!(output
            .iter()
            .any(|e| matches!(e, PipelineEvent::VideoFrame(_))));
        assert!(output
            .iter()
            .any(|e| matches!(e, PipelineEvent::AudioFrame(_))));
    }
    assert!(
        !ev2.iter().any(|e| matches!(e, ferrite_media::PipelineEvent::FallbackToNativePlayer(_))),
        "CMAF fMP4 must decode natively without fallback"
    );
    let vframe = ev2
        .iter()
        .find_map(|e| match e {
            ferrite_media::PipelineEvent::VideoFrame(vf) => Some(vf),
            _ => None,
        })
        .expect("expected decoded fMP4 VideoFrame");
    assert_eq!(vframe.codec, VideoCodec::H264);
    assert!(vframe.is_keyframe);
    assert_eq!(vframe.pts_90k, 90_000);
    let vf_fmt = vframe.new_format.as_ref().expect("expected initial VideoFormat");
    assert_eq!((vf_fmt.width, vf_fmt.height), (1920, 1080));
    assert_eq!(vf_fmt.parameter_sets.len(), 2);

    let aframe = ev2
        .iter()
        .find_map(|e| match e {
            ferrite_media::PipelineEvent::AudioFrame(af) => Some(af),
            _ => None,
        })
        .expect("expected decoded fMP4 AudioFrame");
    assert_eq!(aframe.codec, AudioCodec::AacLc);
    assert_eq!(aframe.pts_90k, 90_000);
    assert_eq!(aframe.data, aud_sample);
    let af_fmt = aframe.new_format.as_ref().expect("expected initial AudioFormat");
    assert_eq!((af_fmt.sample_rate, af_fmt.channels), (48_000, 2));
    assert_eq!(af_fmt.magic_cookie, vec![0x11, 0x90]);
}

#[test]
fn fmp4_streams_samples_progressively_before_mdat_completes_and_preserves_dts_without_tfdt() {
    // Build minimal CMAF init segment with H.264 track 1 (90 kHz timescale).
    let ftyp = mp4_box(b"ftyp", b"iso5\x00\x00\x00\x01iso6mp41");
    let mut tkhd_v = vec![0u8; 84];
    tkhd_v[12..16].copy_from_slice(&1u32.to_be_bytes());
    let mut mdhd_v = vec![0u8; 24];
    mdhd_v[12..16].copy_from_slice(&90_000u32.to_be_bytes());
    let mut hdlr_v = vec![0u8; 25];
    hdlr_v[8..12].copy_from_slice(b"vide");
    let sps = vec![0x67, 0x64, 0x00, 0x28];
    let pps = vec![0x68, 0xEE, 0x3C, 0x80];
    let mut avcc_body = vec![1, 0x64, 0x00, 0x28, 0xFF, 0xE1];
    avcc_body.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    avcc_body.extend_from_slice(&sps);
    avcc_body.push(1);
    avcc_body.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    avcc_body.extend_from_slice(&pps);
    let mut avc1_body = vec![0u8; 78];
    avc1_body[24..26].copy_from_slice(&1280u16.to_be_bytes());
    avc1_body[26..28].copy_from_slice(&720u16.to_be_bytes());
    avc1_body.extend_from_slice(&mp4_box(b"avcC", &avcc_body));
    let mut stsd_v = vec![0u8; 8];
    stsd_v[4..8].copy_from_slice(&1u32.to_be_bytes());
    stsd_v.extend_from_slice(&mp4_box(b"avc1", &avc1_body));
    let mut mdia_v = Vec::new();
    mdia_v.extend_from_slice(&mp4_box(b"mdhd", &mdhd_v));
    mdia_v.extend_from_slice(&mp4_box(b"hdlr", &hdlr_v));
    mdia_v.extend_from_slice(&mp4_box(b"minf", &mp4_box(b"stbl", &mp4_box(b"stsd", &stsd_v))));
    let mut trak_v = Vec::new();
    trak_v.extend_from_slice(&mp4_box(b"tkhd", &tkhd_v));
    trak_v.extend_from_slice(&mp4_box(b"mdia", &mdia_v));
    let mut init_seg = ftyp;
    init_seg.extend_from_slice(&mp4_box(b"moov", &mp4_box(b"trak", &trak_v)));

    // Create 3 distinct video frames inside one large mdat (~96 KiB) with an intervening `free` box.
    let make_frame = |nal_type: u8, body_len: usize| -> Vec<u8> {
        let mut f = Vec::with_capacity(4 + 1 + body_len);
        f.extend_from_slice(&((1 + body_len) as u32).to_be_bytes());
        f.push(nal_type);
        f.resize(4 + 1 + body_len, 0xAA);
        f
    };
    let f1 = make_frame(0x65, 32 * 1024);
    let f2 = make_frame(0x41, 32 * 1024);
    let f3 = make_frame(0x41, 32 * 1024);
    let free_gap = mp4_box(b"free", &[0u8; 16]);

    let build_moof = |data_off: i32, include_tfdt: bool, base_dts: u32, sizes: &[usize]| -> Vec<u8> {
        let mut tfhd = vec![0u8; 8];
        tfhd[4..8].copy_from_slice(&1u32.to_be_bytes());
        let mut trun = vec![0x00, 0x00, 0x03, 0x01]; // data_offset + dur + size
        trun.extend_from_slice(&(sizes.len() as u32).to_be_bytes());
        trun.extend_from_slice(&data_off.to_be_bytes());
        for &sz in sizes {
            trun.extend_from_slice(&3000u32.to_be_bytes()); // 33.3ms @ 90kHz
            trun.extend_from_slice(&(sz as u32).to_be_bytes());
        }
        let mut traf = Vec::new();
        traf.extend_from_slice(&mp4_box(b"tfhd", &tfhd));
        if include_tfdt {
            let mut tfdt = vec![0u8; 8];
            tfdt[4..8].copy_from_slice(&base_dts.to_be_bytes());
            traf.extend_from_slice(&mp4_box(b"tfdt", &tfdt));
        }
        traf.extend_from_slice(&mp4_box(b"trun", &trun));
        mp4_box(b"moof", &mp4_box(b"traf", &traf))
    };

    let moof1_probe = build_moof(0, true, 90_000, &[f1.len(), f2.len(), f3.len()]);
    let moof1 = build_moof(
        (moof1_probe.len() + free_gap.len() + 8) as i32,
        true,
        90_000,
        &[f1.len(), f2.len(), f3.len()],
    );
    let mut mdat1_body = Vec::new();
    mdat1_body.extend_from_slice(&f1);
    mdat1_body.extend_from_slice(&f2);
    mdat1_body.extend_from_slice(&f3);
    let mdat1 = mp4_box(b"mdat", &mdat1_body);

    let mut frag1 = Vec::new();
    frag1.extend_from_slice(&moof1);
    frag1.extend_from_slice(&free_gap);
    frag1.extend_from_slice(&mdat1);

    let mut sess = TsMediaSession::new("https://cdn.example.com/live/index.m3u8", 500.0);
    assert!(sess.set_fmp4_init(&init_seg));

    // Feed fragment 1 in small 8 KiB network chunks and assert frame 1 arrives BEFORE the end of mdat!
    let mut emitted_pts = Vec::new();
    let mut first_frame_chunk_idx = None;
    let chunks: Vec<&[u8]> = frag1.chunks(8 * 1024).collect();
    for (idx, ch) in chunks.iter().enumerate() {
        for ev in sess.push_chunk(ch) {
            if let PipelineEvent::VideoFrame(vf) = ev {
                if first_frame_chunk_idx.is_none() {
                    first_frame_chunk_idx = Some(idx);
                }
                emitted_pts.push(vf.pts_90k);
            }
        }
    }
    assert_eq!(emitted_pts, vec![90_000, 93_000, 96_000]);
    assert!(
        first_frame_chunk_idx.unwrap() < chunks.len() / 2,
        "fMP4 demuxer must emit early frames progressively before full mdat finishes (chunk {:?} of {})",
        first_frame_chunk_idx,
        chunks.len()
    );

    // Fragment 2 omits `tfdt`: DTS must continue smoothly from 99_000 instead of resetting to 0!
    let f4 = make_frame(0x65, 1024);
    let moof2_probe = build_moof(0, false, 0, &[f4.len()]);
    let moof2 = build_moof((moof2_probe.len() + 8) as i32, false, 0, &[f4.len()]);
    let mut frag2 = moof2;
    frag2.extend_from_slice(&mp4_box(b"mdat", &f4));
    let evs2 = sess.push_chunk(&frag2);
    let pts2: Vec<i64> = evs2
        .iter()
        .filter_map(|e| match e {
            PipelineEvent::VideoFrame(vf) => Some(vf.pts_90k),
            _ => None,
        })
        .collect();
    assert_eq!(pts2, vec![99_000]);

    let mut next = TsMediaSession::new("https://example.com/live.m3u8", 500.0);
    assert!(next.set_fmp4_init(&init_seg));
    let start = frag1.len() - mdat1.len();
    frag1[start..start + 4].fill(0);
    for chunk in frag1.chunks(8192) {
        next.push_chunk(chunk);
    }
    assert_eq!(next.video_frames_emitted(), 3);
    next.flush();
    next.notify_segment_boundary(false);
    assert_eq!(next.push_chunk(&frag2), evs2);
    next.notify_segment_boundary(false);
    next.push_chunk(&frag1[..frag1.len() - 1]);
    next.notify_segment_boundary(false);
    assert_eq!(next.push_chunk(&frag2), evs2);
}

#[test]
fn mixed_audio_groups_honor_the_default_without_combining_tracks() {
    let url = "https://example.com/master.m3u8";
    for external in [false, true] {
        let master = format!(r#"#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="French",URI="fr.m3u8",DEFAULT={},AUTOSELECT=YES
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="English",DEFAULT={},AUTOSELECT=YES
#EXT-X-STREAM-INF:BANDWIDTH=900000,AUDIO="a"
video.m3u8"#, if external { "YES" } else { "NO" }, if external { "NO" } else { "YES" });
        let HlsManifest::Master(variants) = parse_hls_manifest(url, &master) else { panic!() };
        assert_eq!(variants[0].audio_uri, None);
        assert_eq!(variants[0].requires_audio_fallback(), external);
        let invalid = master.replace("NAME=\"English\"", "NAME=\"English\",URI=\"file:///invalid\"");
        let HlsManifest::Master(valid) = parse_hls_manifest(url, &invalid) else { panic!() };
        assert_eq!(valid[0].audio_uri.as_deref(), Some("https://example.com/fr.m3u8"));
        assert_eq!(ferrite_media::parse_hls_audio_renditions(url, &master).len(), 1);
    }
}

#[test]
fn unusable_audio_segments_request_fallback_once() {
    for bad in [b"".as_slice(), b"<html>Unavailable</html>", b"\0\0\0\x08moof"] {
        let mut session = TsMediaSession::new("https://example.com/a.m3u8", 500.0);
        session.notify_external_audio_segment(false);
        let mut events = session.push_external_audio_chunk(bad);
        events.extend(session.flush_external_audio());
        assert!(matches!(events.as_slice(), [PipelineEvent::FallbackToNativePlayer(_)]));
        assert!(session.flush_external_audio().is_empty());
        assert_eq!(session.audio_frames_emitted(), 0);
    }
}

#[test]
fn external_audio_errors_do_not_queue_segments_or_advance_the_window() {
    let url = "https://example.com/a.m3u8";
    let mut session = TsMediaSession::new(url, 500.0);
    let mut tracker = HlsLiveTracker::new(3);
    for manifest in [
        "unavailable",
        "#EXTM3U\n#EXT-X-ENDLIST",
        "#EXTM3U\n#EXT-X-BYTERANGE:100@0\n#EXTINF:1,\na.ts",
        "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:1,\na.m4s",
    ] {
        let result = tracker.ingest_external_audio(url, &mut session, |uri| {
            if uri == url { Ok(manifest.as_bytes().to_vec()) } else { Ok(vec![0]) }
        });
        assert!(result.is_err());
        assert!(tracker.pop_next_segment().is_none());
    }
    tracker.ingest_external_audio(url, &mut session, |_| {
        Ok(b"#EXTM3U\n#EXTINF:1,\na.ts".to_vec())
    }).unwrap();
    assert_eq!(tracker.pop_next_segment().unwrap().sequence, 0);
}

#[test]
fn hls_external_audio_rendition_selection_and_packed_id3_adts_demux() {
    let master = r#"#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud-hi",NAME="French",LANGUAGE="fr",CHANNELS="2",URI="audio_fr.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud-hi",NAME="English",LANGUAGE="en",CHANNELS="6",DEFAULT=YES,AUTOSELECT=YES,URI="audio_en_51.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=8000000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2",AUDIO="aud-hi"
video_1080p.m3u8
"#;
    let rends = ferrite_media::parse_hls_audio_renditions("https://cdn.example.com/live/master.m3u8", master);
    assert_eq!(rends.len(), 2);
    assert_eq!(rends[1].language.as_deref(), Some("en"));
    assert_eq!(rends[1].channels, Some(6));
    assert!(rends[1].is_default);

    let HlsManifest::Master(variants) =
        parse_hls_manifest("https://cdn.example.com/live/master.m3u8", master)
    else {
        panic!("expected master");
    };
    assert_eq!(variants.len(), 1);
    assert!(variants[0].has_external_audio);
    assert_eq!(variants[0].audio_group.as_deref(), Some("aud-hi"));
    assert_eq!(
        variants[0].audio_uri.as_deref(),
        Some("https://cdn.example.com/live/audio_en_51.m3u8")
    );
    assert_eq!(variants[0].audio_channels, Some(6));

    // Build an RFC 8216 §3.4 ID3v2.4 header with PRIV "com.apple.streaming.transportStreamTimestamp" = 270_000 (3.0s)
    let owner = b"com.apple.streaming.transportStreamTimestamp\0";
    let ts_90k: u64 = 270_000;
    let mut priv_payload = Vec::new();
    priv_payload.extend_from_slice(owner);
    priv_payload.extend_from_slice(&ts_90k.to_be_bytes());

    let mut id3_body = Vec::new();
    id3_body.extend_from_slice(b"PRIV");
    let fsz = priv_payload.len();
    id3_body.extend_from_slice(&[
        ((fsz >> 21) & 0x7F) as u8,
        ((fsz >> 14) & 0x7F) as u8,
        ((fsz >> 7) & 0x7F) as u8,
        (fsz & 0x7F) as u8,
        0,
        0,
    ]);
    id3_body.extend_from_slice(&priv_payload);

    let mut packed_seg = Vec::new();
    packed_seg.extend_from_slice(b"ID3\x04\x00\x00");
    let bsz = id3_body.len();
    packed_seg.extend_from_slice(&[
        ((bsz >> 21) & 0x7F) as u8,
        ((bsz >> 14) & 0x7F) as u8,
        ((bsz >> 7) & 0x7F) as u8,
        (bsz & 0x7F) as u8,
    ]);
    packed_seg.extend_from_slice(&id3_body);

    // Append two valid 48 kHz stereo ADTS AAC-LC frames (11 bytes each: 7B header + 4B payload)
    let adts_frame: [u8; 11] = [
        0xFF, 0xF1, 0x4C, 0x80, 0x01, 0x7F, 0xFC, 0x21, 0x10, 0x04, 0x60,
    ];
    packed_seg.extend_from_slice(&adts_frame);
    packed_seg.extend_from_slice(&adts_frame);

    let mut sess = TsMediaSession::new("https://cdn.example.com/live/master.m3u8", 500.0);
    sess.notify_external_audio_segment(false);
    let mut events = Vec::new();
    for chunk in packed_seg.chunks(13) {
        events.extend(sess.push_external_audio_chunk(chunk));
    }
    events.extend(sess.flush_external_audio());

    let audio_frames: Vec<_> = events
        .into_iter()
        .filter_map(|e| match e {
            PipelineEvent::AudioFrame(af) => Some(af),
            _ => None,
        })
        .collect();
    assert_eq!(audio_frames.len(), 2);
    assert_eq!(audio_frames[0].pts_90k, 270_000);
    // 1024 samples @ 48 kHz = 1920 ticks on the 90 kHz clock
    assert_eq!(audio_frames[1].pts_90k, 271_920);
    let afmt = audio_frames[0].new_format.as_ref().unwrap();
    assert_eq!(afmt.sample_rate, 48_000);
    assert_eq!(afmt.channels, 2);
    assert_eq!(sess.audio_frames_emitted(), 2);
    assert_eq!(sess.format_stats("auto").incoming_audio_codec, "AAC-LC");
}

#[test]
fn hls_external_audio_fmp4_and_video_fmp4_dual_rendition_session() {
    fn full_box(fourcc: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::with_capacity(4 + payload.len());
        body.push(version);
        body.push(((flags >> 16) & 0xFF) as u8);
        body.push(((flags >> 8) & 0xFF) as u8);
        body.push((flags & 0xFF) as u8);
        body.extend_from_slice(payload);
        mp4_box(fourcc, &body)
    }

    // 1. Video-only fMP4 init (track 1, avc1 1920x1080)
    let sps: &[u8] = &[
        0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00,
        0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58,
    ];
    let pps: &[u8] = &[0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];
    let mut avcc = vec![1, sps[1], sps[2], sps[3], 0xFF, 0xE1];
    avcc.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(sps);
    avcc.push(1);
    avcc.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(pps);
    let mut avc1_body = vec![0u8; 78];
    avc1_body[24..26].copy_from_slice(&1920u16.to_be_bytes());
    avc1_body[26..28].copy_from_slice(&1080u16.to_be_bytes());
    avc1_body.extend_from_slice(&mp4_box(b"avcC", &avcc));
    let mut v_stsd_body = Vec::new();
    v_stsd_body.extend_from_slice(&1u32.to_be_bytes());
    v_stsd_body.extend_from_slice(&mp4_box(b"avc1", &avc1_body));
    let v_stsd = full_box(b"stsd", 0, 0, &v_stsd_body);

    let mut v_tkhd_body = vec![0u8; 80];
    v_tkhd_body[8..12].copy_from_slice(&1u32.to_be_bytes());
    let mut v_mdhd_body = vec![0u8; 20];
    v_mdhd_body[8..12].copy_from_slice(&90_000u32.to_be_bytes());
    let mut v_hdlr_body = vec![0u8; 20];
    v_hdlr_body[4..8].copy_from_slice(b"vide");
    let mut v_mdia = full_box(b"mdhd", 0, 0, &v_mdhd_body);
    v_mdia.extend_from_slice(&full_box(b"hdlr", 0, 0, &v_hdlr_body));
    v_mdia.extend_from_slice(&mp4_box(b"minf", &mp4_box(b"stbl", &v_stsd)));
    let mut v_trak = full_box(b"tkhd", 0, 3, &v_tkhd_body);
    v_trak.extend_from_slice(&mp4_box(b"mdia", &v_mdia));
    let mut v_trex_body = Vec::new();
    v_trex_body.extend_from_slice(&1u32.to_be_bytes());
    v_trex_body.extend_from_slice(&1u32.to_be_bytes());
    v_trex_body.extend_from_slice(&3000u32.to_be_bytes());
    v_trex_body.extend_from_slice(&0u32.to_be_bytes());
    v_trex_body.extend_from_slice(&0u32.to_be_bytes());
    let mut v_moov = mp4_box(b"trak", &v_trak);
    v_moov.extend_from_slice(&mp4_box(b"mvex", &full_box(b"trex", 0, 0, &v_trex_body)));
    let mut video_init = mp4_box(b"ftyp", b"isom\x00\x00\x02\x00isomcmfc");
    video_init.extend_from_slice(&mp4_box(b"moov", &v_moov));

    // 2. Audio-only fMP4 init (track 2, mp4a 48 kHz stereo with esds ASC 0x11 0x90)
    let esds_payload: [u8; 24] = [
        0x03, 22, 0x00, 0x02, 0x00, // ES_Descriptor (3B hdr + 19B child)
        0x04, 17, 0x40, 0x15, 0x00, 0x00, 0x00, 0x00, 0x01, 0xF4, 0x00, 0x00, 0x01, 0xF4, 0x00, // DecoderConfig (13B hdr + 4B child)
        0x05, 2, 0x11, 0x90, // DecoderSpecificInfo (AAC-LC 48kHz stereo)
    ];
    let mut mp4a_body = vec![0u8; 28];
    mp4a_body[16..18].copy_from_slice(&2u16.to_be_bytes()); // channelcount = 2
    mp4a_body[24..26].copy_from_slice(&48_000u16.to_be_bytes()); // samplerate integer part
    mp4a_body.extend_from_slice(&full_box(b"esds", 0, 0, &esds_payload));
    let mut a_stsd_body = Vec::new();
    a_stsd_body.extend_from_slice(&1u32.to_be_bytes());
    a_stsd_body.extend_from_slice(&mp4_box(b"mp4a", &mp4a_body));
    let a_stsd = full_box(b"stsd", 0, 0, &a_stsd_body);

    let mut a_tkhd_body = vec![0u8; 80];
    a_tkhd_body[8..12].copy_from_slice(&2u32.to_be_bytes());
    let mut a_mdhd_body = vec![0u8; 20];
    a_mdhd_body[8..12].copy_from_slice(&48_000u32.to_be_bytes());
    let mut a_hdlr_body = vec![0u8; 20];
    a_hdlr_body[4..8].copy_from_slice(b"soun");
    let mut a_mdia = full_box(b"mdhd", 0, 0, &a_mdhd_body);
    a_mdia.extend_from_slice(&full_box(b"hdlr", 0, 0, &a_hdlr_body));
    a_mdia.extend_from_slice(&mp4_box(b"minf", &mp4_box(b"stbl", &a_stsd)));
    let mut a_trak = full_box(b"tkhd", 0, 3, &a_tkhd_body);
    a_trak.extend_from_slice(&mp4_box(b"mdia", &a_mdia));
    let mut a_trex_body = Vec::new();
    a_trex_body.extend_from_slice(&2u32.to_be_bytes());
    a_trex_body.extend_from_slice(&1u32.to_be_bytes());
    a_trex_body.extend_from_slice(&1024u32.to_be_bytes());
    a_trex_body.extend_from_slice(&0u32.to_be_bytes());
    a_trex_body.extend_from_slice(&0u32.to_be_bytes());
    let mut a_moov = mp4_box(b"trak", &a_trak);
    a_moov.extend_from_slice(&mp4_box(b"mvex", &full_box(b"trex", 0, 0, &a_trex_body)));
    let mut audio_init = mp4_box(b"ftyp", b"isom\x00\x00\x02\x00isomcmfc");
    audio_init.extend_from_slice(&mp4_box(b"moov", &a_moov));

    let build_single_sample_frag = |track_id: u32, base_dts: u64, payload: &[u8]| -> Vec<u8> {
        let make_moof = |data_offset: i32| -> Vec<u8> {
            let mut tfhd_body = Vec::new();
            tfhd_body.extend_from_slice(&track_id.to_be_bytes());
            let tfhd = full_box(b"tfhd", 0, 0x02_0000, &tfhd_body);
            let tfdt = full_box(b"tfdt", 1, 0, &base_dts.to_be_bytes());
            let mut trun_body = Vec::new();
            trun_body.extend_from_slice(&1u32.to_be_bytes());
            trun_body.extend_from_slice(&data_offset.to_be_bytes());
            trun_body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            let trun = full_box(b"trun", 0, 0x000201, &trun_body);
            let mut traf_body = tfhd;
            traf_body.extend_from_slice(&tfdt);
            traf_body.extend_from_slice(&trun);
            let mut moof_body = full_box(b"mfhd", 0, 0, &1u32.to_be_bytes());
            moof_body.extend_from_slice(&mp4_box(b"traf", &traf_body));
            mp4_box(b"moof", &moof_body)
        };
        let probe = make_moof(0);
        let mut frag = make_moof((probe.len() + 8) as i32);
        frag.extend_from_slice(&mp4_box(b"mdat", payload));
        frag
    };

    let mut v_sample = Vec::new();
    v_sample.extend_from_slice(&4u32.to_be_bytes());
    v_sample.extend_from_slice(&[0x65, 0x88, 0x84, 0x21]);
    let v_frag = build_single_sample_frag(1, 90_000, &v_sample);

    let a_sample = [0x21u8, 0x10, 0x04, 0x60, 0xAA, 0xBB];
    let a_frag = build_single_sample_frag(2, 48_000, &a_sample); // 1.0s @ 48 kHz = 90_000 ticks @ 90 kHz!

    let mut sess = TsMediaSession::new("https://cdn.example.com/cmaf/master.m3u8", 500.0);
    assert!(sess.set_fmp4_init(&video_init));
    assert!(matches!(
        sess.push_external_audio_chunk(&a_frag).as_slice(),
        [PipelineEvent::FallbackToNativePlayer(FallbackReason::FragmentedMp4Hls)]
    ));
    assert!(sess.set_external_audio_fmp4_init(&audio_init));
    assert!(!sess.set_external_audio_fmp4_init(&video_init));

    let v_evs = sess.push_chunk(&v_frag);
    let a_evs = sess.push_external_audio_chunk(&a_frag);

    let vf = v_evs
        .iter()
        .find_map(|e| match e {
            PipelineEvent::VideoFrame(vf) => Some(vf),
            _ => None,
        })
        .expect("expected video frame from primary fMP4 rendition");
    let af = a_evs
        .iter()
        .find_map(|e| match e {
            PipelineEvent::AudioFrame(af) => Some(af),
            _ => None,
        })
        .expect("expected audio frame from external fMP4 rendition");

    assert_eq!(vf.pts_90k, 90_000);
    assert_eq!(af.pts_90k, 90_000);
    assert_eq!(sess.video_frames_emitted(), 1);
    assert_eq!(sess.audio_frames_emitted(), 1);

    let mut open = a_frag.clone();
    let start = open.len() - a_sample.len() - 8;
    open[start..start + 4].fill(0);
    assert_eq!(sess.push_external_audio_chunk(&open).len(), 1);
    sess.flush_external_audio();
    sess.notify_external_audio_segment(false);
    assert_eq!(sess.push_external_audio_chunk(&a_frag).len(), 1);

    let stats = sess.format_stats("auto");
    assert!(stats.incoming_codec.contains("H.264"));
    assert!(stats.incoming_codec.contains("AAC"));
}


