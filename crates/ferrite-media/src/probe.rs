// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerFormat {
    MpegTs { packet_stride: usize, sync_offset: usize },
    HlsManifest,
    Flv,
    UdpRtp,
    IsoBmffMp4,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallbackReason {
    EncryptedHls,
    FragmentedMp4Hls,
    HlsByteRange,
    DirectMp4Vod,
    UnsupportedCodec(String),
    UnknownFormat,
}

impl FallbackReason {
    pub fn as_code_str(&self) -> &'static str {
        match self {
            Self::EncryptedHls => "encrypted_hls",
            Self::FragmentedMp4Hls => "fmp4_hls",
            Self::HlsByteRange => "hls_byte_range",
            Self::DirectMp4Vod => "mp4_vod",
            Self::UnsupportedCodec(_) => "unsupported_codec",
            Self::UnknownFormat => "unknown_format",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineRoute {
    /// Handle directly in Ferrite's low-latency Rust demux + native OS hardware decode pipeline.
    RustPipeline(ContainerFormat),
    /// Route directly (or fall back) to the platform's native media player (AVPlayer / ExoPlayer / Media Engine / GStreamer playbin3).
    NativePlayerFallback(FallbackReason),
}

/// Probes a stream from URL hints, optional HTTP `Content-Type`, and the first bytes received.
/// Detects MPEG-TS (even behind disguised PNG/JPEG headers), HLS, HTTP-FLV (`FLV\x01`), and UDP/RTP multicast.
pub fn probe_stream(url: &str, content_type: Option<&str>, initial_bytes: &[u8]) -> EngineRoute {
    let path_lower = url
        .split('?')
        .next()
        .unwrap_or(url)
        .trim()
        .to_ascii_lowercase();

    if path_lower.starts_with("udp://") || path_lower.starts_with("rtp://") {
        return EngineRoute::RustPipeline(ContainerFormat::UdpRtp);
    }

    if !initial_bytes.is_empty() {
        let trimmed = strip_utf8_bom_and_ws(initial_bytes);
        if starts_with_ci(trimmed, b"#EXTM3U") {
            if contains_subslice_ci(trimmed, b"#EXT-X-KEY:METHOD=SAMPLE-AES")
                || contains_subslice_ci(trimmed, b"KEYFORMAT=\"com.apple.streamingkeydelivery\"")
                || contains_subslice_ci(trimmed, b"#EXT-X-KEY:METHOD=AES-128")
            {
                return EngineRoute::NativePlayerFallback(FallbackReason::EncryptedHls);
            }
            if contains_subslice_ci(trimmed, b"#EXT-X-MAP:")
                || contains_subslice_ci(trimmed, b"#EXT-X-BYTERANGE:")
            {
                if let crate::HlsManifest::Media(media) =
                    crate::parse_hls_manifest(url, &String::from_utf8_lossy(trimmed))
                {
                    if let Some(reason) = media.fallback_reason() {
                        return EngineRoute::NativePlayerFallback(reason);
                    }
                }
            }
            return EngineRoute::RustPipeline(ContainerFormat::HlsManifest);
        }

        if initial_bytes.len() >= 4 && &initial_bytes[..4] == b"FLV\x01" {
            return EngineRoute::RustPipeline(ContainerFormat::Flv);
        }

        if is_isobmff_header(initial_bytes) {
            return EngineRoute::NativePlayerFallback(FallbackReason::DirectMp4Vod);
        }

        if let Some((stride, offset)) = detect_mpeg_ts_sync(initial_bytes) {
            return EngineRoute::RustPipeline(ContainerFormat::MpegTs {
                packet_stride: stride,
                sync_offset: offset,
            });
        }
    }

    let ct_lower = content_type.unwrap_or("").to_ascii_lowercase();

    if ct_lower.contains("mpegurl") || path_lower.ends_with(".m3u8") || path_lower.ends_with(".m3u")
    {
        return EngineRoute::RustPipeline(ContainerFormat::HlsManifest);
    }

    if ct_lower.contains("x-flv") || path_lower.ends_with(".flv") {
        return EngineRoute::RustPipeline(ContainerFormat::Flv);
    }

    if ct_lower.contains("mp2t")
        || path_lower.ends_with(".ts")
        || path_lower.ends_with(".m2ts")
        || path_lower.ends_with(".mts")
    {
        return EngineRoute::RustPipeline(ContainerFormat::MpegTs {
            packet_stride: if path_lower.ends_with(".m2ts") || path_lower.ends_with(".mts") {
                192
            } else {
                188
            },
            sync_offset: 0,
        });
    }

    if ct_lower.contains("video/mp4")
        || path_lower.ends_with(".mp4")
        || path_lower.ends_with(".m4v")
        || path_lower.ends_with(".mov")
        || path_lower.ends_with(".3gp")
        || path_lower.ends_with(".mkv")
        || path_lower.ends_with(".webm")
        || path_lower.ends_with(".avi")
        || path_lower.ends_with(".divx")
        || path_lower.ends_with(".wmv")
        || path_lower.ends_with(".asf")
        || path_lower.ends_with(".mxf")
        || path_lower.ends_with(".ogv")
        || path_lower.ends_with(".ogm")
        || path_lower.ends_with(".rmvb")
        || path_lower.ends_with(".vob")
        || path_lower.ends_with(".iso")
        || path_lower.ends_with(".img")
        || path_lower.ends_with(".wtv")
        || path_lower.ends_with(".dvr-ms")
    {
        return EngineRoute::NativePlayerFallback(FallbackReason::DirectMp4Vod);
    }

    EngineRoute::NativePlayerFallback(FallbackReason::UnknownFormat)
}

/// Scans `buf` for MPEG-TS `0x47` sync lock across standard `188`, `192` (M2TS), and `204` (FEC)
/// packet strides. Allows up to 2 KB of disguised prefix header (e.g., fake PNG/JPEG header).
pub fn detect_mpeg_ts_sync(buf: &[u8]) -> Option<(usize, usize)> {
    const STRIDES: [usize; 3] = [188, 192, 204];
    let max_scan = buf.len().min(2048);

    for &stride in &STRIDES {
        if buf.len() < stride * 2 + 1 {
            continue;
        }
        let required_locks = if buf.len() >= stride * 3 + 1 { 4 } else { 3 };
        let limit = max_scan.min(buf.len() - (required_locks - 1) * stride);

        for offset in memchr::memchr_iter(0x47, &buf[..limit]) {
            let mut locked = true;
            for step in 1..required_locks {
                if buf[offset + step * stride] != 0x47 {
                    locked = false;
                    break;
                }
            }
            if locked {
                return Some((stride, offset));
            }
        }
    }
    None
}

fn is_isobmff_header(buf: &[u8]) -> bool {
    if buf.len() < 12 {
        return false;
    }
    matches!(
        &buf[4..8],
        b"ftyp" | b"styp" | b"moov" | b"moof" | b"sidx" | b"emsg"
    )
}

fn strip_utf8_bom_and_ws(mut b: &[u8]) -> &[u8] {
    if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        b = &b[3..];
    }
    while let Some(&first) = b.first() {
        if first.is_ascii_whitespace() {
            b = &b[1..];
        } else {
            break;
        }
    }
    b
}

fn starts_with_ci(haystack: &[u8], needle_upper: &[u8]) -> bool {
    haystack.len() >= needle_upper.len()
        && haystack[..needle_upper.len()]
            .iter()
            .zip(needle_upper.iter())
            .all(|(a, b)| a.to_ascii_uppercase() == *b)
}

fn contains_subslice_ci(haystack: &[u8], needle_upper: &[u8]) -> bool {
    if needle_upper.is_empty() || haystack.len() < needle_upper.len() {
        return false;
    }
    haystack
        .windows(needle_upper.len())
        .any(|w| starts_with_ci(w, needle_upper))
}
