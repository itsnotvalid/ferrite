// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Integration tests for M3U8 variant resolution discovery, max-height selection (Auto = 0 default),
// audio-only variant exclusion, VP9 Profile 2 HDR10 scoring, playlist extension recognition,
// and local Incoming Codec + Playback Format stream inspection.

use ferrite_media::{
    describe_stream_and_playback_formats, is_playlist_extension, list_hls_resolutions,
    parse_hls_manifest, select_best_variant_with_options, AudioCodec, AudioFormat, HdrFormat,
    HdrPreference, HlsManifest, TsMediaSession, VideoCodec, VideoColorimetry, VideoFormat,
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
