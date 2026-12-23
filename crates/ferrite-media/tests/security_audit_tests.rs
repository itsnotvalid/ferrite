// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Security & bug regression tests for ferrite-media audit findings.

use ferrite_media::containers::{ChapterMarker, ContainerMetadata};
use ferrite_media::hls::{parse_hls_manifest, resolve_relative_url, HlsLiveTracker, HlsManifest};
use ferrite_media::mpv_backend::validate_mpv_media_uri;
use ferrite_media::rtp_udp::UdpEndpoint;

#[test]
fn h08_hls_resolver_blocks_remote_to_file_uri_transition() {
    assert_eq!(
        resolve_relative_url("https://cdn.example.com/live/index.m3u8", "file:///etc/passwd"),
        ""
    );
    assert_eq!(
        resolve_relative_url("http://cdn.example.com/live/index.m3u8", "FILE:///C:/Windows/win.ini"),
        ""
    );
    // Local base URLs may still resolve local file:// URIs
    assert_eq!(
        resolve_relative_url("file:///tmp/index.m3u8", "file:///tmp/seg0.ts"),
        "file:///tmp/seg0.ts"
    );
    // Normal remote relative resolution still works
    assert_eq!(
        resolve_relative_url("https://cdn.example.com/live/index.m3u8", "seg1.ts"),
        "https://cdn.example.com/live/seg1.ts"
    );
}

#[test]
fn h09_mpv_uri_validation_blocks_dangerous_pseudo_protocols() {
    assert!(validate_mpv_media_uri("https://cdn.example.com/live.m3u8").is_ok());
    assert!(validate_mpv_media_uri("http://192.168.1.5:8080/stream.ts").is_ok());
    assert!(validate_mpv_media_uri("/tmp/video.mp4").is_ok());
    assert!(validate_mpv_media_uri("edl://%10%/etc/passwd").is_err());
    assert!(validate_mpv_media_uri("av://lavfi:testsrc").is_err());
    assert!(validate_mpv_media_uri("fd://0").is_err());
    assert!(validate_mpv_media_uri("--script=/tmp/evil.lua").is_err());
    assert!(validate_mpv_media_uri("https://example.com/a\r\nb").is_err());
}

#[test]
fn m15_hls_sequence_u64_max_does_not_overflow() {
    let manifest = "#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:6
#EXT-X-MEDIA-SEQUENCE:18446744073709551615
#EXTINF:6.0,
seg0.ts
#EXTINF:6.0,
seg1.ts
";
    let parsed = parse_hls_manifest("https://cdn.example.com/live.m3u8", manifest);
    if let HlsManifest::Media(media) = parsed {
        assert_eq!(media.segments.len(), 2);
        assert_eq!(media.segments[0].sequence, u64::MAX);
        assert_eq!(media.segments[1].sequence, u64::MAX);
        let mut tracker = HlsLiveTracker::new(3);
        tracker.ingest_playlist(&media).unwrap();
        tracker.ingest_playlist(&media).unwrap();
        assert!(tracker.queued_count() <= 2);
    } else {
        panic!("Expected media playlist");
    }
}

#[test]
fn m17_ssm_endpoint_refuses_silent_asm_fallback() {
    let ep = UdpEndpoint::parse("udp://10.0.0.1@239.1.1.1:5000").expect("valid SSM URI");
    assert!(ep.ssm_source.is_some());
    let err = ep.bind_socket().expect_err("SSM must not silently fall back to ASM");
    assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
}

#[test]
fn l12_chapter_window_detection_handles_u64_max_start() {
    let meta = ContainerMetadata {
        chapters: vec![
            ChapterMarker {
                title: "Opening".to_string(),
                start_ms: u64::MAX - 10,
                end_ms: None,
            },
            ChapterMarker {
                title: "Ending Credits".to_string(),
                start_ms: u64::MAX - 5,
                end_ms: None,
            },
        ],
        ..Default::default()
    };
    let intro = meta.detect_intro_window();
    assert_eq!(intro, Some((u64::MAX - 10, u64::MAX - 5)));
    let credits = meta.detect_credits_window();
    assert_eq!(credits, Some((u64::MAX - 5, u64::MAX)));
}

#[test]
fn h02_fmp4_nested_esds_and_hls_non_finite_floats_and_protocol_relative_urls() {
    // 1. Protocol-relative HLS URL resolution & query-without-slash base URL
    assert_eq!(
        resolve_relative_url("https://origin.example.com/live/index.m3u8", "//cdn.example.com/seg0.ts"),
        "https://cdn.example.com/seg0.ts"
    );
    assert_eq!(
        resolve_relative_url("https://origin.example.com?token=abc", "/live/seg1.ts"),
        "https://origin.example.com/live/seg1.ts"
    );

    // 2. HLS parser must reject NaN / Infinity in FRAME-RATE, TARGETDURATION, and EXTINF
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000000,FRAME-RATE=NaN\nlow.m3u8\n";
    if let HlsManifest::Master(vars) = parse_hls_manifest("https://cdn.example.com/m.m3u8", master) {
        assert_eq!(vars[0].frame_rate, None);
    } else {
        panic!("expected master");
    }
    let media = "#EXTM3U\n#EXT-X-TARGETDURATION:inf\n#EXTINF:NaN,\nseg0.ts\n";
    if let HlsManifest::Media(m) = parse_hls_manifest("https://cdn.example.com/p.m3u8", media) {
        assert!(m.target_duration_secs.is_finite());
        assert!(m.segments[0].duration_secs.is_finite());
    } else {
        panic!("expected media");
    }

    // 3. Subtitle timestamp overflow must not panic on huge numbers
    let cues = ferrite_media::subtitles::parse_srt(
        "1\n0:999999999999999999:00,000 --> 0:999999999999999999:05,000\nOverflow test\n",
        0,
    );
    assert!(cues.is_empty());

    // 4. Deeply nested esds descriptors inside moov->trak->mdia->minf->stbl->stsd->mp4a must not stack-overflow
    fn make_box(btype: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(btype);
        out.extend_from_slice(body);
        out
    }
    let mut inner = vec![0x05u8, 0x02, 0x11, 0x90];
    for _ in 0..2000 {
        let mut next = Vec::with_capacity(inner.len() + 8);
        next.push(0x03);
        let payload_len = 3 + inner.len();
        next.push(((payload_len >> 21) as u8 & 0x7F) | 0x80);
        next.push(((payload_len >> 14) as u8 & 0x7F) | 0x80);
        next.push(((payload_len >> 7) as u8 & 0x7F) | 0x80);
        next.push((payload_len as u8) & 0x7F);
        next.extend_from_slice(&[0x00, 0x01, 0x00]);
        next.extend_from_slice(&inner);
        inner = next;
    }
    let mut esds_body = vec![0u8; 4];
    esds_body.extend_from_slice(&inner);
    let esds_box = make_box(b"esds", &esds_body);
    let mut mp4a_body = vec![0u8; 28];
    mp4a_body[16..18].copy_from_slice(&2u16.to_be_bytes()); // channels
    mp4a_body[24..26].copy_from_slice(&48000u16.to_be_bytes()); // sample rate
    mp4a_body.extend_from_slice(&esds_box);
    let mp4a_box = make_box(b"mp4a", &mp4a_body);
    let mut stsd_body = vec![0u8; 8];
    stsd_body[4..8].copy_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(&mp4a_box);
    let stsd_box = make_box(b"stsd", &stsd_body);
    let stbl_box = make_box(b"stbl", &stsd_box);
    let minf_box = make_box(b"minf", &stbl_box);
    let mut mdhd_body = vec![0u8; 24];
    mdhd_body[12..16].copy_from_slice(&48000u32.to_be_bytes());
    let mdhd_box = make_box(b"mdhd", &mdhd_body);
    let mut hdlr_body = vec![0u8; 16];
    hdlr_body[8..12].copy_from_slice(b"soun");
    let hdlr_box = make_box(b"hdlr", &hdlr_body);
    let mut mdia_body = Vec::new();
    mdia_body.extend_from_slice(&mdhd_box);
    mdia_body.extend_from_slice(&hdlr_box);
    mdia_body.extend_from_slice(&minf_box);
    let mdia_box = make_box(b"mdia", &mdia_body);
    let mut tkhd_body = vec![0u8; 24];
    tkhd_body[12..16].copy_from_slice(&1u32.to_be_bytes());
    let tkhd_box = make_box(b"tkhd", &tkhd_body);
    let mut trak_body = Vec::new();
    trak_body.extend_from_slice(&tkhd_box);
    trak_body.extend_from_slice(&mdia_box);
    let trak_box = make_box(b"trak", &trak_body);
    let moov_box = make_box(b"moov", &trak_box);

    let mut demux = ferrite_media::fmp4::Fmp4Demuxer::new();
    let events = demux.push_bytes(&moov_box);
    assert!(
        events
            .iter()
            .all(|e| matches!(e, ferrite_media::PipelineEvent::FallbackToNativePlayer(_))),
        "2000-deep esds recursion must bail out safely without stack overflow or bogus tracks, got: {:?}",
        events
    );
}

