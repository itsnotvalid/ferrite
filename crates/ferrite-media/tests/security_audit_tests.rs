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
