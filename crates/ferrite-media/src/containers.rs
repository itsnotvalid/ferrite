// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Universal container inspection, disc folder (`BDMV` / `VIDEO_TS` / `ISO`) resolution,
//! `.strm` / `.strmlnk` stream pointer parsing, Symphonia pure-Rust container probing,
//! and fast `EBML` (Matroska/WebM) & `ISO-BMFF` (MP4/MOV/M4V/3GP) metadata and chapter parsers.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaStreamKind {
    Video,
    Audio,
    Pointer,
    DiscImage,
    Subtitle,
    Playlist,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFileInspection {
    pub extension: String,
    pub container_label: String,
    pub kind: MediaStreamKind,
    pub prefer_rust_pipeline: bool,
    pub is_lossless_audio: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrmPointer {
    pub url: String,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChapterMarker {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub title: String,
}

impl ChapterMarker {
    pub fn is_intro_like(&self) -> bool {
        let t = self.title.trim().to_ascii_lowercase();
        t == "op"
            || t == "opening"
            || t.starts_with("op ")
            || t.contains("intro")
            || t.contains("opening theme")
            || t.contains("opening credits")
            || t.contains("title sequence")
            || t.contains("theme song")
    }

    pub fn is_credits_like(&self) -> bool {
        let t = self.title.trim().to_ascii_lowercase();
        t == "ed"
            || t == "ending"
            || t.starts_with("ed ")
            || t.contains("credits")
            || t.contains("end crawl")
            || t.contains("outro")
            || t.contains("ending theme")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContainerTrack {
    pub kind: &'static str, // "video" | "audio" | "subtitle"
    pub codec_id: String,
    pub language: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContainerMetadata {
    pub container: String,
    pub title: Option<String>,
    pub year: Option<u32>,
    pub overview: Option<String>,
    pub duration_ms: Option<u64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub hdr_tag: Option<String>,
    pub tracks: Vec<ContainerTrack>,
    pub chapters: Vec<ChapterMarker>,
}

impl ContainerMetadata {
    /// Returns `(intro_start_ms, intro_end_ms)` if an embedded chapter marks an intro/OP.
    pub fn detect_intro_window(&self) -> Option<(u64, u64)> {
        for (i, ch) in self.chapters.iter().enumerate() {
            if ch.is_intro_like() {
                let end = ch
                    .end_ms
                    .or_else(|| self.chapters.get(i + 1).map(|n| n.start_ms))
                    .unwrap_or(ch.start_ms.saturating_add(90_000));
                if end > ch.start_ms {
                    return Some((ch.start_ms, end));
                }
            }
        }
        None
    }

    /// Returns `(credits_start_ms, credits_end_ms)` if an embedded chapter marks credits/ED.
    pub fn detect_credits_window(&self) -> Option<(u64, u64)> {
        for ch in self.chapters.iter().rev() {
            if ch.is_credits_like() {
                let end = ch
                    .end_ms
                    .or(self.duration_ms)
                    .unwrap_or(ch.start_ms.saturating_add(120_000));
                if end > ch.start_ms {
                    return Some((ch.start_ms, end));
                }
            }
        }
        None
    }
}

/// Compile-time flag controlling active-patent `VVC / H.266` format support (`--features vvc`).
pub const VVC_ENABLED: bool = cfg!(feature = "vvc");

/// Complete list of supported video container & elementary stream extensions.
/// (`h266` / `vvc` are excluded in default patent-clean releases; enable via `--features vvc`.)
#[cfg(not(feature = "vvc"))]
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "3gp", "3g2", "asf", "av1", "avi", "bdmv", "divx", "dvdmedia", "dvr-ms", "flv", "h264",
    "h265", "hevc", "img", "iso", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts",
    "mxf", "ogm", "ogv", "rmvb", "strm", "strmlnk", "ts", "vc1", "vob", "vp8", "vp9", "webm",
    "wmv", "wtv",
];

#[cfg(feature = "vvc")]
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "3gp", "3g2", "asf", "av1", "avi", "bdmv", "divx", "dvdmedia", "dvr-ms", "flv", "h264",
    "h265", "h266", "hevc", "img", "iso", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg",
    "mts", "mxf", "ogm", "ogv", "rmvb", "strm", "strmlnk", "ts", "vc1", "vob", "vp8", "vp9",
    "vvc", "webm", "wmv", "wtv",
];

/// Complete list of supported audio extensions (all 18 Infuse formats).
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "aac", "ac3", "ac4", "aif", "aiff", "alac", "dts", "dtshd", "eac3", "ec3", "flac", "m4a",
    "mka", "mp2", "mp3", "oga", "ogg", "opus", "pcm", "thd", "truehd", "tta", "wav", "wma",
];

/// Supported subtitle sidecar extensions (all 15 Infuse subtitle specs).
pub const SUBTITLE_EXTENSIONS: &[&str] = &[
    "ass", "dfxp", "idx", "mpl", "mpl2", "pgs", "smi", "srt", "ssa", "sub", "sup", "tmp", "ttml",
    "txt", "vtt", "xml", "xsub",
];

pub fn is_video_extension(ext: &str) -> bool {
    let e = ext.trim_start_matches('.').to_ascii_lowercase();
    VIDEO_EXTENSIONS.contains(&e.as_str())
}

pub fn is_audio_extension(ext: &str) -> bool {
    let e = ext.trim_start_matches('.').to_ascii_lowercase();
    AUDIO_EXTENSIONS.contains(&e.as_str())
}

pub const PLAYLIST_EXTENSIONS: &[&str] = &["m3u", "m3u8"];

pub fn is_playlist_extension(ext: &str) -> bool {
    let e = ext.trim_start_matches('.').to_ascii_lowercase();
    PLAYLIST_EXTENSIONS.contains(&e.as_str())
}

pub fn is_subtitle_extension(ext: &str) -> bool {
    let e = ext.trim_start_matches('.').to_ascii_lowercase();
    SUBTITLE_EXTENSIONS.contains(&e.as_str())
}

pub fn is_media_extension(ext: &str) -> bool {
    is_video_extension(ext) || is_audio_extension(ext) || is_playlist_extension(ext)
}

pub fn extract_extension(path_or_url: &str) -> String {
    let clean = path_or_url
        .split('#')
        .next()
        .unwrap_or(path_or_url)
        .split('?')
        .next()
        .unwrap_or(path_or_url);
    let last_seg = clean.rsplit(['/', '\\']).next().unwrap_or(clean);
    match last_seg.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() && ext.len() <= 10 => ext.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Classifies a media file/URL by extension and optional magic header bytes.
pub fn classify_media_path_or_magic(path_or_url: &str, head_bytes: &[u8]) -> MediaFileInspection {
    let ext = extract_extension(path_or_url);

    // Magic bytes override ambiguous extensions
    if head_bytes.len() >= 4 && &head_bytes[..4] == &[0x1A, 0x45, 0xDF, 0xA3] {
        let is_webm = find_subslice(head_bytes, b"webm").is_some();
        return MediaFileInspection {
            extension: if ext.is_empty() {
                if is_webm { "webm" } else { "mkv" }.to_string()
            } else {
                ext
            },
            container_label: if is_webm { "WebM" } else { "Matroska (MKV)" }.to_string(),
            kind: MediaStreamKind::Video,
            prefer_rust_pipeline: false,
            is_lossless_audio: false,
        };
    }

    if head_bytes.len() >= 12 && matches!(&head_bytes[4..8], b"ftyp" | b"moov" | b"styp") {
        let label = match &head_bytes[8..12] {
            b"qt  " => "QuickTime (MOV)",
            b"M4V " | b"M4VH" => "Apple M4V",
            b"M4A " => "Apple Audio (M4A/ALAC)",
            b"3gp4" | b"3gp5" | b"3gp6" | b"3g2a" => "3GPP",
            _ => "MP4 (ISO-BMFF)",
        };
        let is_audio = &head_bytes[8..12] == b"M4A ";
        return MediaFileInspection {
            extension: if ext.is_empty() {
                if is_audio { "m4a" } else { "mp4" }.to_string()
            } else {
                ext
            },
            container_label: label.to_string(),
            kind: if is_audio {
                MediaStreamKind::Audio
            } else {
                MediaStreamKind::Video
            },
            prefer_rust_pipeline: false,
            is_lossless_audio: is_audio,
        };
    }

    if is_iso_or_udf_magic(head_bytes) {
        return MediaFileInspection {
            extension: if ext.is_empty() { "iso".to_string() } else { ext },
            container_label: "Disc Image (ISO/UDF)".to_string(),
            kind: MediaStreamKind::DiscImage,
            prefer_rust_pipeline: false,
            is_lossless_audio: false,
        };
    }

    match ext.as_str() {
        "strm" | "strmlnk" => MediaFileInspection {
            extension: ext,
            container_label: "Stream Pointer (.strm)".to_string(),
            kind: MediaStreamKind::Pointer,
            prefer_rust_pipeline: false,
            is_lossless_audio: false,
        },
        "m3u" | "m3u8" => MediaFileInspection {
            extension: ext,
            container_label: "HLS / M3U Playlist".to_string(),
            kind: MediaStreamKind::Playlist,
            prefer_rust_pipeline: true,
            is_lossless_audio: false,
        },
        "ts" | "mts" | "m2ts" | "flv" => MediaFileInspection {
            container_label: match ext.as_str() {
                "mts" | "m2ts" => "BDAV MPEG-2 TS (M2TS)",
                "flv" => "Flash Video (FLV)",
                _ => "MPEG Transport Stream (TS)",
            }
            .to_string(),
            extension: ext,
            kind: MediaStreamKind::Video,
            prefer_rust_pipeline: true,
            is_lossless_audio: false,
        },
        "iso" | "img" | "bdmv" | "dvdmedia" | "vob" => MediaFileInspection {
            container_label: match ext.as_str() {
                "bdmv" => "Blu-ray Disc (BDMV)",
                "dvdmedia" => "DVD Package (.dvdmedia)",
                "vob" => "DVD Video Object (VOB)",
                _ => "Disc Image (ISO/IMG)",
            }
            .to_string(),
            extension: ext,
            kind: MediaStreamKind::DiscImage,
            prefer_rust_pipeline: false,
            is_lossless_audio: false,
        },
        "mkv" | "webm" | "mp4" | "m4v" | "mov" | "avi" | "divx" | "asf" | "wmv" | "dvr-ms"
        | "wtv" | "mxf" | "ogm" | "ogv" | "rmvb" | "mpg" | "mpeg" | "3gp" | "3g2" | "h264"
        | "h265" | "hevc" | "av1" | "vp8" | "vp9" | "vc1" => {
            let label = match ext.as_str() {
                "mkv" => "Matroska (MKV)",
                "webm" => "WebM",
                "mp4" => "MP4 (ISO-BMFF)",
                "m4v" => "Apple M4V",
                "mov" => "QuickTime (MOV)",
                "avi" | "divx" => "AVI / DivX",
                "asf" | "wmv" => "Windows Media (ASF/WMV)",
                "dvr-ms" | "wtv" => "Windows Recorded TV",
                "mxf" => "MXF Broadcast",
                "ogm" | "ogv" => "Ogg Video",
                "rmvb" => "RealMedia VBR",
                "mpg" | "mpeg" => "MPEG-1/2 Program Stream",
                "3gp" | "3g2" => "3GPP",
                "hevc" | "h265" => "H.265 / HEVC",
                "h264" => "H.264 / AVC",
                "av1" => "AV1",
                "vp8" => "VP8",
                "vp9" => "VP9",
                "vc1" => "VC-1",
                _ => "Video",
            };
            MediaFileInspection {
                extension: ext,
                container_label: label.to_string(),
                kind: MediaStreamKind::Video,
                prefer_rust_pipeline: false,
                is_lossless_audio: false,
            }
        }
        "h266" | "vvc" => {
            #[cfg(feature = "vvc")]
            {
                MediaFileInspection {
                    extension: ext,
                    container_label: "H.266 / VVC (Optional Patent Flag)".to_string(),
                    kind: MediaStreamKind::Video,
                    prefer_rust_pipeline: false,
                    is_lossless_audio: false,
                }
            }
            #[cfg(not(feature = "vvc"))]
            {
                MediaFileInspection {
                    extension: ext,
                    container_label: "H.266 / VVC (Disabled — build with --enable-vvc)".to_string(),
                    kind: MediaStreamKind::Unknown,
                    prefer_rust_pipeline: false,
                    is_lossless_audio: false,
                }
            }
        }
        "flac" | "alac" | "wav" | "aif" | "aiff" | "tta" | "pcm" | "thd" | "truehd" | "dtshd"
        | "m4a" | "mka" | "aac" | "ac3" | "ac4" | "eac3" | "ec3" | "dts" | "mp2" | "mp3"
        | "ogg" | "oga" | "opus" | "wma" => {
            let lossless = matches!(
                ext.as_str(),
                "flac" | "alac" | "wav" | "aif" | "aiff" | "tta" | "pcm" | "thd" | "truehd" | "dtshd"
            );
            MediaFileInspection {
                container_label: format!("{} Audio", ext.to_ascii_uppercase()),
                extension: ext,
                kind: MediaStreamKind::Audio,
                prefer_rust_pipeline: false,
                is_lossless_audio: lossless,
            }
        }
        e if is_subtitle_extension(e) => MediaFileInspection {
            container_label: format!("Subtitle (.{})", e.to_ascii_uppercase()),
            extension: e.to_string(),
            kind: MediaStreamKind::Subtitle,
            prefer_rust_pipeline: false,
            is_lossless_audio: false,
        },
        _ => MediaFileInspection {
            extension: ext,
            container_label: "Media Stream".to_string(),
            kind: MediaStreamKind::Unknown,
            prefer_rust_pipeline: false,
            is_lossless_audio: false,
        },
    }
}

pub fn is_iso_or_udf_magic(buf: &[u8]) -> bool {
    if buf.len() > 0x8006 && &buf[0x8001..0x8006] == b"CD001" {
        return true;
    }
    if buf.len() > 0x8006
        && matches!(
            &buf[0x8001..0x8006],
            b"BEA01" | b"NSR02" | b"NSR03" | b"BOOT2"
        )
    {
        return true;
    }
    false
}

/// Parses Kodi/Infuse `.strm` and `.strmlnk` stream pointer files, including optional
/// Kodi pipe headers (`|User-Agent=...&Referer=...`) or `#EXTVLCOPT:` directives.
pub fn parse_strm_pointer(raw_text: &str) -> Option<StrmPointer> {
    let mut user_agent: Option<String> = None;
    let mut referer: Option<String> = None;
    let mut url_line: Option<String> = None;

    for raw in raw_text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(opt) = line.strip_prefix("#EXTVLCOPT:") {
            if let Some(v) = opt.strip_prefix("http-user-agent=") {
                user_agent = Some(v.trim().to_string());
            } else if let Some(v) = opt.strip_prefix("http-referrer=") {
                referer = Some(v.trim().to_string());
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        url_line = Some(line.to_string());
        break;
    }

    let full = url_line?;
    let (base_url, pipe_headers) = match full.split_once('|') {
        Some((u, h)) => (u.trim().to_string(), Some(h)),
        None => (full, None),
    };
    if base_url.is_empty() {
        return None;
    }
    if let Some(hdrs) = pipe_headers {
        for kv in hdrs.split('&') {
            if let Some((k, v)) = kv.split_once('=') {
                let key = k.trim().to_ascii_lowercase();
                let val = percent_decode_simple(v.trim());
                if key == "user-agent" && !val.is_empty() {
                    user_agent = Some(val);
                } else if (key == "referer" || key == "referrer") && !val.is_empty() {
                    referer = Some(val);
                }
            }
        }
    }

    Some(StrmPointer {
        url: base_url,
        user_agent,
        referer,
    })
}

/// Encryption status detected on a Blu-ray (`BDMV`) or DVD (`VIDEO_TS`) folder.
/// Ferrite ships **zero** `AACS` / `BD+` / `CSS` decryption code (`libaacs`, `libbdplus`, `libdvdcss`);
/// users must supply external system decryption libraries if playing encrypted commercial discs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscEncryptionStatus {
    Unencrypted,
    EncryptedAacs,
    EncryptedBdPlus,
    EncryptedCss,
}

/// Checks a single DVD MPEG-PS VOB header slice (`2048`-byte packs) for `PES_scrambling_control != 0`.
pub fn is_mpeg_ps_vob_css_scrambled(bytes: &[u8]) -> bool {
    let mut off = 0usize;
    while off + 24 <= bytes.len() {
        // MPEG-2 pack start code `00 00 01 BA`, followed by pack header and first PES packet.
        if bytes[off..off + 4] == [0x00, 0x00, 0x01, 0xBA] && (bytes[off + 20] & 0x30) != 0 {
            return true;
        }
        off += 2048;
    }
    false
}

/// Inspects a Blu-ray or DVD directory for commercial `AACS`, `BD+`, or `CSS` encryption markers.
pub fn detect_disc_encryption(dir: &Path) -> DiscEncryptionStatus {
    if !dir.is_dir() {
        return DiscEncryptionStatus::Unencrypted;
    }
    let root = if dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.eq_ignore_ascii_case("BDMV") || s.eq_ignore_ascii_case("VIDEO_TS"))
        .unwrap_or(false)
    {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    };

    if root.join("BDSVM").is_dir() || dir.join("BDSVM").is_dir() {
        return DiscEncryptionStatus::EncryptedBdPlus;
    }
    if root.join("AACS").join("Unit_Key_RO.inf").exists()
        || root.join("AACS").join("MKB_RO.inf").exists()
        || root.join("AACS").is_dir()
    {
        return DiscEncryptionStatus::EncryptedAacs;
    }

    let vts_dir = if root.join("VIDEO_TS").is_dir() {
        root.join("VIDEO_TS")
    } else if dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.eq_ignore_ascii_case("VIDEO_TS"))
        .unwrap_or(false)
    {
        dir.to_path_buf()
    } else {
        return DiscEncryptionStatus::Unencrypted;
    };

    if let Ok(entries) = std::fs::read_dir(vts_dir) {
        for ent in entries.flatten() {
            let p = ent.path();
            let fname = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            if fname.starts_with("VTS_") && fname.ends_with(".VOB") && !fname.ends_with("_0.VOB") {
                if let Ok(mut f) = std::fs::File::open(&p) {
                    use std::io::Read;
                    let mut buf = vec![0u8; 64 * 1024];
                    if let Ok(n) = f.read(&mut buf) {
                        if is_mpeg_ps_vob_css_scrambled(&buf[..n]) {
                            return DiscEncryptionStatus::EncryptedCss;
                        }
                    }
                }
            }
        }
    }

    DiscEncryptionStatus::Unencrypted
}

/// Resolves an **unencrypted** Blu-ray (`BDMV`) or DVD (`VIDEO_TS` / `.dvdmedia`) folder
/// to its primary feature stream, returning an explanatory error if `AACS`, `BD+`, or `CSS`
/// encryption is detected.
pub fn resolve_unencrypted_disc_title(dir: &Path) -> Result<Option<PathBuf>, &'static str> {
    match detect_disc_encryption(dir) {
        DiscEncryptionStatus::Unencrypted => Ok(resolve_disc_folder(dir)),
        DiscEncryptionStatus::EncryptedAacs => Err(
            "Encrypted Blu-ray (AACS) detected: Ferrite cuts AACS decryption from its core repo. Supply external libaacs via system libbluray/libmpv.",
        ),
        DiscEncryptionStatus::EncryptedBdPlus => Err(
            "Encrypted Blu-ray (BD+) detected: Ferrite cuts BD+ decryption from its core repo. Supply external libbdplus via system libbluray/libmpv.",
        ),
        DiscEncryptionStatus::EncryptedCss => Err(
            "Encrypted DVD (CSS) detected: Ferrite cuts CSS decryption from its core repo. Supply external libdvdcss via system libdvdnav/libmpv.",
        ),
    }
}

/// Resolves an **unencrypted** Blu-ray (`BDMV`) or DVD (`VIDEO_TS` / `.dvdmedia`) folder to its primary feature stream.
pub fn resolve_disc_folder(dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() || detect_disc_encryption(dir) != DiscEncryptionStatus::Unencrypted {
        return None;
    }
    let bdmv_stream = if dir.join("BDMV").join("STREAM").is_dir() {
        Some(dir.join("BDMV").join("STREAM"))
    } else if dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.eq_ignore_ascii_case("BDMV"))
        .unwrap_or(false)
        && dir.join("STREAM").is_dir()
    {
        Some(dir.join("STREAM"))
    } else {
        None
    };

    if let Some(stream_dir) = bdmv_stream {
        let mut best: Option<(u64, PathBuf)> = None;
        if let Ok(entries) = std::fs::read_dir(stream_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("m2ts") || e.eq_ignore_ascii_case("mts"))
                    .unwrap_or(false)
                {
                    let len = ent.metadata().map(|m| m.len()).unwrap_or(0);
                    if best.as_ref().map(|(b, _)| len > *b).unwrap_or(true) {
                        best = Some((len, p));
                    }
                }
            }
        }
        return best.map(|(_, p)| p);
    }

    let video_ts = if dir.join("VIDEO_TS").is_dir() {
        Some(dir.join("VIDEO_TS"))
    } else if dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.eq_ignore_ascii_case("VIDEO_TS"))
        .unwrap_or(false)
    {
        Some(dir.to_path_buf())
    } else {
        None
    };

    if let Some(vts_dir) = video_ts {
        let mut best: Option<(u64, PathBuf)> = None;
        if let Ok(entries) = std::fs::read_dir(vts_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                let fname = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                if fname.starts_with("VTS_") && fname.ends_with(".VOB") && !fname.ends_with("_0.VOB")
                {
                    let len = ent.metadata().map(|m| m.len()).unwrap_or(0);
                    if best.as_ref().map(|(b, _)| len > *b).unwrap_or(true) {
                        best = Some((len, p));
                    }
                }
            }
        }
        return best.map(|(_, p)| p);
    }

    None
}

// ============================================================================
// Matroska / WebM (EBML) Header, Track & Chapter Inspector
// ============================================================================

/// Inspects an `EBML` (`.mkv` / `.webm`) buffer to extract DocType, title, duration,
/// video/audio/subtitle track codecs, and embedded chapters (`Intro` / `Credits` detection).
pub fn inspect_ebml_mkv(bytes: &[u8]) -> Option<ContainerMetadata> {
    if bytes.len() < 12 || &bytes[..4] != &[0x1A, 0x45, 0xDF, 0xA3] {
        return None;
    }
    let mut meta = ContainerMetadata {
        container: "MKV".to_string(),
        ..Default::default()
    };
    let mut timecode_scale_ns: u64 = 1_000_000; // default 1ms
    let mut raw_duration: Option<f64> = None;

    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some((id, id_len)) = read_ebml_id(&bytes[pos..]) else {
            break;
        };
        let Some((size_opt, sz_len)) = read_ebml_size(&bytes[pos + id_len..]) else {
            break;
        };
        let body_start = pos + id_len + sz_len;
        let body_end = match size_opt {
            Some(sz) => body_start.saturating_add(sz as usize).min(bytes.len()),
            None => bytes.len(),
        };
        let body = &bytes[body_start..body_end];

        match id {
            0x1A45_DFA3 => {
                // EBML header -> check DocType (0x4282)
                if let Some(doc) = find_ebml_string(body, 0x4282) {
                    meta.container = if doc.eq_ignore_ascii_case("webm") {
                        "WebM".to_string()
                    } else {
                        "MKV".to_string()
                    };
                }
            }
            0x1853_8067 => {
                // Segment: recurse into top-level children
                parse_ebml_segment(
                    body,
                    &mut meta,
                    &mut timecode_scale_ns,
                    &mut raw_duration,
                );
                break;
            }
            _ => {}
        }

        if body_end <= pos {
            break;
        }
        pos = body_end;
    }

    if let Some(dur) = raw_duration {
        let ns = dur * (timecode_scale_ns as f64);
        if ns.is_finite() && ns > 0.0 {
            meta.duration_ms = Some((ns / 1_000_000.0) as u64);
        }
    }

    Some(meta)
}

fn parse_ebml_segment(
    bytes: &[u8],
    meta: &mut ContainerMetadata,
    timecode_scale_ns: &mut u64,
    raw_duration: &mut Option<f64>,
) {
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some((id, id_len)) = read_ebml_id(&bytes[pos..]) else {
            break;
        };
        let Some((size_opt, sz_len)) = read_ebml_size(&bytes[pos + id_len..]) else {
            break;
        };
        let body_start = pos + id_len + sz_len;
        let body_end = match size_opt {
            Some(sz) => body_start.saturating_add(sz as usize).min(bytes.len()),
            None => bytes.len(),
        };
        let body = &bytes[body_start..body_end];

        match id {
            0x1549_A966 => parse_ebml_info(body, meta, timecode_scale_ns, raw_duration),
            0x1654_AE6B => parse_ebml_tracks(body, meta),
            0x1043_A770 => parse_ebml_chapters(body, meta),
            0x1F43_B675 => break, // Stop at first Cluster
            _ => {}
        }

        if body_end <= pos {
            break;
        }
        pos = body_end;
    }
}

fn parse_ebml_info(
    bytes: &[u8],
    meta: &mut ContainerMetadata,
    timecode_scale_ns: &mut u64,
    raw_duration: &mut Option<f64>,
) {
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some((id, id_len)) = read_ebml_id(&bytes[pos..]) else {
            break;
        };
        let Some((Some(sz), sz_len)) = read_ebml_size(&bytes[pos + id_len..]) else {
            break;
        };
        let s = pos + id_len + sz_len;
        let e = s.saturating_add(sz as usize).min(bytes.len());
        let val = &bytes[s..e];
        match id {
            0x2AD7_B1 => *timecode_scale_ns = read_be_uint(val).max(1),
            0x4489 => {
                *raw_duration = match val.len() {
                    4 => Some(f32::from_be_bytes([val[0], val[1], val[2], val[3]]) as f64),
                    8 => Some(f64::from_be_bytes([
                        val[0], val[1], val[2], val[3], val[4], val[5], val[6], val[7],
                    ])),
                    _ => None,
                };
            }
            0x7BA9 => {
                let t = String::from_utf8_lossy(val).trim().to_string();
                if !t.is_empty() {
                    meta.title = Some(t);
                }
            }
            _ => {}
        }
        if e <= pos {
            break;
        }
        pos = e;
    }
}

fn parse_ebml_tracks(bytes: &[u8], meta: &mut ContainerMetadata) {
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some((id, id_len)) = read_ebml_id(&bytes[pos..]) else {
            break;
        };
        let Some((Some(sz), sz_len)) = read_ebml_size(&bytes[pos + id_len..]) else {
            break;
        };
        let s = pos + id_len + sz_len;
        let e = s.saturating_add(sz as usize).min(bytes.len());
        if id == 0xAE {
            let entry = &bytes[s..e];
            let mut ttype: u64 = 0;
            let mut codec_id = String::new();
            let mut lang: Option<String> = None;
            let mut name: Option<String> = None;
            let mut p = 0usize;
            while p < entry.len() {
                let Some((eid, eid_len)) = read_ebml_id(&entry[p..]) else {
                    break;
                };
                let Some((Some(esz), esz_len)) = read_ebml_size(&entry[p + eid_len..]) else {
                    break;
                };
                let es = p + eid_len + esz_len;
                let ee = es.saturating_add(esz as usize).min(entry.len());
                let ev = &entry[es..ee];
                match eid {
                    0x83 => ttype = read_be_uint(ev),
                    0x86 => codec_id = String::from_utf8_lossy(ev).trim().to_string(),
                    0x22B59C => lang = Some(String::from_utf8_lossy(ev).trim().to_string()),
                    0x536E => name = Some(String::from_utf8_lossy(ev).trim().to_string()),
                    _ => {}
                }
                if ee <= p {
                    break;
                }
                p = ee;
            }
            if !codec_id.is_empty() {
                let kind = match ttype {
                    1 => "video",
                    2 => "audio",
                    17 => "subtitle",
                    _ => "other",
                };
                if kind == "video" && meta.video_codec.is_none() {
                    meta.video_codec = Some(friendly_mkv_codec(&codec_id));
                }
                if kind == "audio" && meta.audio_codec.is_none() {
                    meta.audio_codec = Some(friendly_mkv_codec(&codec_id));
                }
                meta.tracks.push(ContainerTrack {
                    kind,
                    codec_id,
                    language: lang,
                    title: name,
                });
            }
        }
        if e <= pos {
            break;
        }
        pos = e;
    }
}

fn parse_ebml_chapters(bytes: &[u8], meta: &mut ContainerMetadata) {
    parse_ebml_chapters_depth(bytes, meta, 0);
}

fn parse_ebml_chapters_depth(bytes: &[u8], meta: &mut ContainerMetadata, depth: usize) {
    if depth >= 32 {
        return;
    }
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some((id, id_len)) = read_ebml_id(&bytes[pos..]) else {
            break;
        };
        let Some((Some(sz), sz_len)) = read_ebml_size(&bytes[pos + id_len..]) else {
            break;
        };
        let s = pos + id_len + sz_len;
        let e = s.saturating_add(sz as usize).min(bytes.len());
        match id {
            0x45B9 => parse_ebml_chapters_depth(&bytes[s..e], meta, depth + 1), // EditionEntry
            0xB6 => {
                // ChapterAtom
                let atom = &bytes[s..e];
                let mut start_ns: Option<u64> = None;
                let mut end_ns: Option<u64> = None;
                let mut title = String::new();
                let mut p = 0usize;
                while p < atom.len() {
                    let Some((aid, aid_len)) = read_ebml_id(&atom[p..]) else {
                        break;
                    };
                    let Some((Some(asz), asz_len)) = read_ebml_size(&atom[p + aid_len..]) else {
                        break;
                    };
                    let as_ = p + aid_len + asz_len;
                    let ae = as_.saturating_add(asz as usize).min(atom.len());
                    let av = &atom[as_..ae];
                    match aid {
                        0x91 => start_ns = Some(read_be_uint(av)),
                        0x92 => end_ns = Some(read_be_uint(av)),
                        0x80 => {
                            if let Some(t) = find_ebml_string(av, 0x85) {
                                title = t;
                            }
                        }
                        _ => {}
                    }
                    if ae <= p {
                        break;
                    }
                    p = ae;
                }
                if let Some(st) = start_ns {
                    meta.chapters.push(ChapterMarker {
                        start_ms: st / 1_000_000,
                        end_ms: end_ns.map(|v| v / 1_000_000),
                        title,
                    });
                }
            }
            _ => {}
        }
        if e <= pos {
            break;
        }
        pos = e;
    }
}

fn friendly_mkv_codec(id: &str) -> String {
    match id {
        "V_MPEGH/ISO/HEVC" => "HEVC".to_string(),
        #[cfg(feature = "vvc")]
        "V_MPEGI/ISO/VVC" => "VVC (H.266)".to_string(),
        #[cfg(not(feature = "vvc"))]
        "V_MPEGI/ISO/VVC" => "VVC/H.266 (Disabled — build with --enable-vvc)".to_string(),
        "V_MPEG4/ISO/AVC" => "H.264".to_string(),
        "V_AV1" => "AV1".to_string(),
        "V_VP9" => "VP9".to_string(),
        "V_VP8" => "VP8".to_string(),
        "V_MPEG2" => "MPEG-2".to_string(),
        "A_TRUEHD" => "Dolby TrueHD (Core 7.1 / Passthrough)".to_string(),
        "A_EAC3" => "E-AC-3".to_string(),
        "A_AC3" => "AC-3".to_string(),
        "A_DTS" => "DTS / DTS-HD MA (Core 7.1 / Passthrough)".to_string(),
        "A_FLAC" => "FLAC".to_string(),
        "A_OPUS" => "Opus".to_string(),
        "A_VORBIS" => "Ogg Vorbis".to_string(),
        "A_TTA1" => "TTA Lossless".to_string(),
        s if s.starts_with("A_AAC") => "AAC".to_string(),
        s if s.starts_with("A_PCM") => "PCM".to_string(),
        other => other.to_string(),
    }
}

fn read_ebml_id(buf: &[u8]) -> Option<(u32, usize)> {
    let first = *buf.first()?;
    let len = first.leading_zeros() as usize + 1;
    if len == 0 || len > 4 || buf.len() < len {
        return None;
    }
    let mut val = 0u32;
    for &b in &buf[..len] {
        val = (val << 8) | (b as u32);
    }
    Some((val, len))
}

fn read_ebml_size(buf: &[u8]) -> Option<(Option<u64>, usize)> {
    let first = *buf.first()?;
    let len = first.leading_zeros() as usize + 1;
    if len == 0 || len > 8 || buf.len() < len {
        return None;
    }
    let mask = if len >= 8 { 0 } else { 0xFFu8 >> len };
    let mut val = (first & mask) as u64;
    let mut all_ones = (first & mask) == mask;
    for &b in &buf[1..len] {
        val = (val << 8) | (b as u64);
        if b != 0xFF {
            all_ones = false;
        }
    }
    Some((if all_ones { None } else { Some(val) }, len))
}

fn read_be_uint(buf: &[u8]) -> u64 {
    let mut val = 0u64;
    for &b in buf.iter().take(8) {
        val = (val << 8) | (b as u64);
    }
    val
}

fn find_ebml_string(bytes: &[u8], target_id: u32) -> Option<String> {
    let mut pos = 0usize;
    while pos < bytes.len() {
        let (id, id_len) = read_ebml_id(&bytes[pos..])?;
        let (Some(sz), sz_len) = read_ebml_size(&bytes[pos + id_len..])? else {
            return None;
        };
        let s = pos + id_len + sz_len;
        let e = s.saturating_add(sz as usize).min(bytes.len());
        if id == target_id {
            let txt = String::from_utf8_lossy(&bytes[s..e]).trim().to_string();
            return Some(txt);
        }
        if e <= pos {
            break;
        }
        pos = e;
    }
    None
}

// ============================================================================
// ISO-BMFF (MP4 / MOV / M4V / 3GP) Box Inspector
// ============================================================================

/// Inspects an `ISO-BMFF` header/moov buffer to extract duration, codecs, Dolby Vision,
/// title metadata, and Nero `chpl` chapters.
pub fn inspect_isobmff_mp4(bytes: &[u8]) -> Option<ContainerMetadata> {
    if bytes.len() < 12 || !matches!(&bytes[4..8], b"ftyp" | b"moov" | b"styp") {
        return None;
    }
    let mut meta = ContainerMetadata {
        container: "MP4".to_string(),
        ..Default::default()
    };
    parse_bmff_boxes(bytes, &mut meta, 0);
    Some(meta)
}

fn parse_bmff_boxes(bytes: &[u8], meta: &mut ContainerMetadata, depth: u8) {
    if depth > 6 {
        return;
    }
    let mut pos = 0usize;
    while pos + 8 <= bytes.len() {
        let sz32 = u32::from_be_bytes([
            bytes[pos],
            bytes[pos + 1],
            bytes[pos + 2],
            bytes[pos + 3],
        ]) as u64;
        let btype = &bytes[pos + 4..pos + 8];
        let (hdr_len, box_len) = if sz32 == 1 {
            if pos + 16 > bytes.len() {
                break;
            }
            let sz64 = u64::from_be_bytes([
                bytes[pos + 8],
                bytes[pos + 9],
                bytes[pos + 10],
                bytes[pos + 11],
                bytes[pos + 12],
                bytes[pos + 13],
                bytes[pos + 14],
                bytes[pos + 15],
            ]);
            (16usize, sz64)
        } else if sz32 == 0 {
            (8usize, (bytes.len() - pos) as u64)
        } else {
            (8usize, sz32)
        };
        if box_len < hdr_len as u64 {
            break;
        }
        let body_start = pos + hdr_len;
        let box_len_usize = usize::try_from(box_len).unwrap_or(bytes.len());
        let box_end = pos.saturating_add(box_len_usize).min(bytes.len());
        if box_end < body_start {
            break;
        }
        let body = &bytes[body_start..box_end];

        match btype {
            b"ftyp" if body.len() >= 4 => {
                meta.container = match &body[..4] {
                    b"qt  " => "MOV",
                    b"M4V " | b"M4VH" => "M4V",
                    b"M4A " => "M4A",
                    b"3gp4" | b"3gp5" | b"3gp6" => "3GP",
                    _ => "MP4",
                }
                .to_string();
            }
            b"mvhd" if body.len() >= 20 => {
                let version = body[0];
                if version == 0 && body.len() >= 20 {
                    let timescale = u32::from_be_bytes([body[12], body[13], body[14], body[15]]) as u128;
                    let duration = u32::from_be_bytes([body[16], body[17], body[18], body[19]]) as u128;
                    if timescale > 0 && duration > 0 {
                        meta.duration_ms = Some(((duration * 1000) / timescale).min(u64::MAX as u128) as u64);
                    }
                } else if version == 1 && body.len() >= 32 {
                    let timescale = u32::from_be_bytes([body[20], body[21], body[22], body[23]]) as u128;
                    let duration = u64::from_be_bytes([
                        body[24], body[25], body[26], body[27], body[28], body[29], body[30], body[31],
                    ]) as u128;
                    if timescale > 0 && duration > 0 {
                        meta.duration_ms = Some(((duration * 1000) / timescale).min(u64::MAX as u128) as u64);
                    }
                }
            }
            b"stsd" if body.len() >= 16 => {
                let count = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
                let mut sp = 8usize;
                for _ in 0..count.min(16) {
                    if sp + 8 > body.len() {
                        break;
                    }
                    let esz = u32::from_be_bytes([body[sp], body[sp + 1], body[sp + 2], body[sp + 3]]) as usize;
                    let fcc = &body[sp + 4..sp + 8];
                    let fcc_str = String::from_utf8_lossy(fcc).to_string();
                    match fcc {
                        b"dvh1" | b"dvhe" | b"dav1" => {
                            meta.hdr_tag = Some("Dolby Vision".to_string());
                            meta.video_codec.get_or_insert_with(|| {
                                if fcc == b"dav1" { "AV1".to_string() } else { "HEVC".to_string() }
                            });
                            meta.tracks.push(ContainerTrack { kind: "video", codec_id: fcc_str, ..Default::default() });
                        }
                        b"avc1" | b"avc3" => {
                            meta.video_codec.get_or_insert_with(|| "H.264".to_string());
                            meta.tracks.push(ContainerTrack { kind: "video", codec_id: fcc_str, ..Default::default() });
                        }
                        b"hvc1" | b"hev1" => {
                            meta.video_codec.get_or_insert_with(|| "HEVC".to_string());
                            meta.tracks.push(ContainerTrack { kind: "video", codec_id: fcc_str, ..Default::default() });
                        }
                        b"vvc1" | b"vvi1" => {
                            #[cfg(feature = "vvc")]
                            meta.video_codec.get_or_insert_with(|| "VVC (H.266)".to_string());
                            #[cfg(not(feature = "vvc"))]
                            meta.video_codec.get_or_insert_with(|| "VVC/H.266 (Disabled — build with --enable-vvc)".to_string());
                            meta.tracks.push(ContainerTrack { kind: "video", codec_id: fcc_str, ..Default::default() });
                        }
                        b"av01" => {
                            meta.video_codec.get_or_insert_with(|| "AV1".to_string());
                            meta.tracks.push(ContainerTrack { kind: "video", codec_id: fcc_str, ..Default::default() });
                        }
                        b"vp09" => {
                            meta.video_codec.get_or_insert_with(|| "VP9".to_string());
                            meta.tracks.push(ContainerTrack { kind: "video", codec_id: fcc_str, ..Default::default() });
                        }
                        b"ec-3" => {
                            meta.audio_codec.get_or_insert_with(|| "E-AC-3".to_string());
                            meta.tracks.push(ContainerTrack { kind: "audio", codec_id: fcc_str, ..Default::default() });
                        }
                        b"ac-3" => {
                            meta.audio_codec.get_or_insert_with(|| "AC-3".to_string());
                            meta.tracks.push(ContainerTrack { kind: "audio", codec_id: fcc_str, ..Default::default() });
                        }
                        b"ac-4" => {
                            meta.audio_codec.get_or_insert_with(|| "AC-4 (Bitstream Passthrough Only)".to_string());
                            meta.tracks.push(ContainerTrack { kind: "audio", codec_id: fcc_str, ..Default::default() });
                        }
                        b"mlpa" => {
                            meta.audio_codec.get_or_insert_with(|| "Dolby TrueHD (Core 7.1 / Passthrough)".to_string());
                            meta.tracks.push(ContainerTrack { kind: "audio", codec_id: fcc_str, ..Default::default() });
                        }
                        b"dtsh" | b"dtsc" | b"dtsl" | b"dtse" => {
                            meta.audio_codec.get_or_insert_with(|| "DTS-HD".to_string());
                            meta.tracks.push(ContainerTrack { kind: "audio", codec_id: fcc_str, ..Default::default() });
                        }
                        b"mp4a" => {
                            meta.audio_codec.get_or_insert_with(|| "AAC".to_string());
                            meta.tracks.push(ContainerTrack { kind: "audio", codec_id: fcc_str, ..Default::default() });
                        }
                        b"alac" => {
                            meta.audio_codec.get_or_insert_with(|| "ALAC".to_string());
                            meta.tracks.push(ContainerTrack { kind: "audio", codec_id: fcc_str, ..Default::default() });
                        }
                        b"fLaC" => {
                            meta.audio_codec.get_or_insert_with(|| "FLAC".to_string());
                            meta.tracks.push(ContainerTrack { kind: "audio", codec_id: fcc_str, ..Default::default() });
                        }
                        b"Opus" => {
                            meta.audio_codec.get_or_insert_with(|| "Opus".to_string());
                            meta.tracks.push(ContainerTrack { kind: "audio", codec_id: fcc_str, ..Default::default() });
                        }
                        b"tx3g" | b"wvtt" | b"stpp" => {
                            meta.tracks.push(ContainerTrack { kind: "subtitle", codec_id: fcc_str, ..Default::default() });
                        }
                        _ => {}
                    }
                    if esz < 8 {
                        break;
                    }
                    sp = sp.saturating_add(esz);
                }
            }
            b"chpl" if body.len() >= 9 => {
                let count = body[8] as usize;
                let mut cp = 9usize;
                for _ in 0..count {
                    if cp + 9 > body.len() {
                        break;
                    }
                    let start_100ns = u64::from_be_bytes([
                        body[cp],
                        body[cp + 1],
                        body[cp + 2],
                        body[cp + 3],
                        body[cp + 4],
                        body[cp + 5],
                        body[cp + 6],
                        body[cp + 7],
                    ]);
                    let tlen = body[cp + 8] as usize;
                    cp += 9;
                    let te = cp.saturating_add(tlen).min(body.len());
                    let title = String::from_utf8_lossy(&body[cp..te]).to_string();
                    meta.chapters.push(ChapterMarker {
                        start_ms: start_100ns / 10_000,
                        end_ms: None,
                        title,
                    });
                    cp = te;
                }
            }
            b"\xA9nam" => {
                if let Some(t) = extract_ilst_data_utf8(body) {
                    meta.title = Some(t);
                }
            }
            b"\xA9day" => {
                if let Some(t) = extract_ilst_data_utf8(body) {
                    meta.year = t.chars().take(4).collect::<String>().parse::<u32>().ok();
                }
            }
            b"desc" | b"ldes" => {
                if let Some(t) = extract_ilst_data_utf8(body) {
                    meta.overview = Some(t);
                }
            }
            b"meta" if body.len() > 4 => {
                parse_bmff_boxes(&body[4..], meta, depth + 1);
            }
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"udta" | b"ilst" => {
                parse_bmff_boxes(body, meta, depth + 1);
            }
            _ => {}
        }

        if box_end <= pos {
            break;
        }
        pos = box_end;
    }
}

fn extract_ilst_data_utf8(body: &[u8]) -> Option<String> {
    if body.len() >= 16 && &body[4..8] == b"data" {
        let s = String::from_utf8_lossy(&body[16..]).trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

/// Probes a container byte slice using **Symphonia** (pure-Rust demuxer & metadata reader)
/// for patent-safe audio/container formats (`FLAC`, `OGG/Vorbis`, `WAV`, `AIFF`, `MP3`, `AAC`,
/// `ALAC`, `PCM`, `ADPCM`, `MKV/WebM`, `MP4/M4A/MOV`).
pub fn inspect_container_with_symphonia(
    bytes: &[u8],
    ext_hint: Option<&str>,
) -> Option<ContainerMetadata> {
    use symphonia::core::codecs::{
        CODEC_TYPE_AAC, CODEC_TYPE_ALAC, CODEC_TYPE_FLAC, CODEC_TYPE_MP1, CODEC_TYPE_MP2,
        CODEC_TYPE_MP3, CODEC_TYPE_PCM_F32BE, CODEC_TYPE_PCM_F32LE, CODEC_TYPE_PCM_F64BE,
        CODEC_TYPE_PCM_F64LE, CODEC_TYPE_PCM_S16BE, CODEC_TYPE_PCM_S16LE, CODEC_TYPE_PCM_S24BE,
        CODEC_TYPE_PCM_S24LE, CODEC_TYPE_PCM_S32BE, CODEC_TYPE_PCM_S32LE, CODEC_TYPE_VORBIS,
    };
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::{MetadataOptions, StandardTagKey};
    use symphonia::core::probe::Hint;

    if bytes.is_empty() {
        return None;
    }

    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes.to_vec())), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = ext_hint {
        let clean = ext.trim_start_matches('.');
        if !clean.is_empty() {
            hint.with_extension(clean);
        }
    }

    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?;

    let mut meta = ContainerMetadata {
        container: ext_hint
            .map(|e| e.trim_start_matches('.').to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "MEDIA".to_string()),
        ..ContainerMetadata::default()
    };

    for tr in probed.format.tracks() {
        let codec = tr.codec_params.codec;
        let label = match codec {
            CODEC_TYPE_AAC => "AAC",
            CODEC_TYPE_ALAC => "ALAC",
            CODEC_TYPE_FLAC => "FLAC",
            CODEC_TYPE_MP1 | CODEC_TYPE_MP2 => "MP2",
            CODEC_TYPE_MP3 => "MP3",
            CODEC_TYPE_VORBIS => "Vorbis",
            CODEC_TYPE_PCM_S16LE | CODEC_TYPE_PCM_S16BE | CODEC_TYPE_PCM_S24LE
            | CODEC_TYPE_PCM_S24BE | CODEC_TYPE_PCM_S32LE | CODEC_TYPE_PCM_S32BE
            | CODEC_TYPE_PCM_F32LE | CODEC_TYPE_PCM_F32BE | CODEC_TYPE_PCM_F64LE
            | CODEC_TYPE_PCM_F64BE => "PCM",
            _ => "Audio",
        };
        if meta.audio_codec.is_none() {
            meta.audio_codec = Some(label.to_string());
        }
        if meta.duration_ms.is_none() {
            if let (Some(n_frames), Some(tb)) = (tr.codec_params.n_frames, tr.codec_params.time_base)
            {
                let t = tb.calc_time(n_frames);
                meta.duration_ms = Some(t.seconds.saturating_mul(1000) + (t.frac * 1000.0) as u64);
            } else if let (Some(n_frames), Some(sr)) =
                (tr.codec_params.n_frames, tr.codec_params.sample_rate)
            {
                if sr > 0 {
                    meta.duration_ms = Some(n_frames.saturating_mul(1000) / u64::from(sr));
                }
            }
        }
        meta.tracks.push(ContainerTrack {
            kind: "audio",
            codec_id: label.to_string(),
            language: tr.language.clone(),
            title: None,
        });
    }

    if let Some(mrev) = probed.format.metadata().current() {
        for tag in mrev.tags() {
            match tag.std_key {
                Some(StandardTagKey::TrackTitle) if meta.title.is_none() => {
                    meta.title = Some(tag.value.to_string());
                }
                Some(StandardTagKey::Album) if meta.title.is_none() => {
                    meta.title = Some(tag.value.to_string());
                }
                Some(StandardTagKey::Date) if meta.year.is_none() => {
                    let s = tag.value.to_string();
                    if let Some(y) = s.get(..4).and_then(|p| p.parse::<u32>().ok()) {
                        meta.year = Some(y);
                    }
                }
                Some(StandardTagKey::Description) | Some(StandardTagKey::Comment)
                    if meta.overview.is_none() =>
                {
                    meta.overview = Some(tag.value.to_string());
                }
                _ => {}
            }
        }
    }

    if meta.tracks.is_empty() && meta.title.is_none() {
        None
    } else {
        Some(meta)
    }
}

/// Unified container inspector combining fast EBML/ISO-BMFF parsers (preserving Intro/Credits
/// chapters and Dolby Vision `dvh1`/`dvhe` signaling) with **Symphonia** fallback/enrichment.
pub fn inspect_container_bytes(bytes: &[u8], ext_hint: Option<&str>) -> Option<ContainerMetadata> {
    let custom = inspect_ebml_mkv(bytes).or_else(|| inspect_isobmff_mp4(bytes));
    match custom {
        Some(mut c) => {
            if c.duration_ms.is_none() || c.title.is_none() || c.audio_codec.is_none() {
                if let Some(sym) = inspect_container_with_symphonia(bytes, ext_hint) {
                    if c.duration_ms.is_none() {
                        c.duration_ms = sym.duration_ms;
                    }
                    if c.title.is_none() {
                        c.title = sym.title;
                    }
                    if c.audio_codec.is_none() {
                        c.audio_codec = sym.audio_codec;
                    }
                }
            }
            Some(c)
        }
        None => inspect_container_with_symphonia(bytes, ext_hint),
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    memchr::memmem::find(haystack, needle)
}

fn percent_decode_simple(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
