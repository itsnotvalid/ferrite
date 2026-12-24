// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use ferrite_media::VideoCodec;

pub fn is_local_media_uri(url: &str) -> bool {
    url.starts_with("file://") || url.starts_with('/')
}

pub fn path_to_file_uri(path: &str) -> String {
    if path.starts_with("file://") {
        return path.to_owned();
    }
    let mut enc = String::with_capacity(path.len() + 16);
    enc.push_str("file://");
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{:02X}", b));
        }
    }
    enc
}

pub fn playbin_for_uri(uri: &str, has_factory: impl Fn(&str) -> bool) -> &'static str {
    // GStreamer 1.26.2 playbin3 can stall in READY when switching local WebM files.
    let local_webm = is_local_media_uri(uri)
        && uri
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("webm"));
    if local_webm && has_factory("playbin") {
        "playbin"
    } else if has_factory("playbin3") {
        "playbin3"
    } else {
        "playbin"
    }
}

pub fn hardware_decoders(codec: VideoCodec) -> &'static [&'static str] {
    match codec {
        VideoCodec::H264 => &[
            "vah264dec",
            "vaapih264dec",
            "nvh264dec",
            "v4l2slh264dec",
            "v4l2h264dec",
        ],
        VideoCodec::Hevc => &[
            "vah265dec",
            "vaapih265dec",
            "nvh265dec",
            "v4l2slh265dec",
            "v4l2h265dec",
        ],
        VideoCodec::Av1 => &[
            "vaav1dec",
            "vaapiav1dec",
            "nvav1dec",
            "v4l2slav1dec",
            "v4l2av1dec",
        ],
    }
}

pub fn avcc_to_annex_b(parameter_sets: &[Vec<u8>], avcc_hvcc: &[u8], prepend_ps: bool) -> Vec<u8> {
    let ps_len: usize = if prepend_ps {
        parameter_sets.iter().map(|p| 4 + p.len()).sum()
    } else {
        0
    };
    let mut out = Vec::with_capacity(ps_len + avcc_hvcc.len());
    if prepend_ps {
        for ps in parameter_sets {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(ps);
        }
    }
    let mut pos = 0usize;
    while pos + 4 <= avcc_hvcc.len() {
        let n = u32::from_be_bytes([
            avcc_hvcc[pos],
            avcc_hvcc[pos + 1],
            avcc_hvcc[pos + 2],
            avcc_hvcc[pos + 3],
        ]) as usize;
        pos += 4;
        if n == 0 || n > avcc_hvcc.len() - pos {
            break;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&avcc_hvcc[pos..pos + n]);
        pos += n;
    }
    out
}

/// Prepends a 7-byte ADTS header onto a raw AAC-LC / HE-AAC v1 (SBR) / HE-AAC v2 (SBR+PS) frame
/// so GStreamer `aacparse ! decodebin` can synchronize mid-stream without out-of-band caps.
pub fn wrap_raw_aac_in_adts(asc: &[u8], raw_aac: &[u8]) -> Vec<u8> {
    let frame_len = raw_aac.len() + 7;
    let (profile_minus_1, freq_idx, chan_cfg) = if asc.len() >= 2 {
        let aot = (asc[0] >> 3) & 0x1F;
        let f_idx = ((asc[0] & 0x07) << 1) | ((asc[1] >> 7) & 0x01);
        let c_cfg = (asc[1] >> 3) & 0x07;
        let adts_profile = if aot == 5 || aot == 29 || aot == 0 {
            1u8
        } else {
            aot.saturating_sub(1) & 0x03
        };
        (adts_profile, f_idx, c_cfg)
    } else {
        (1u8, 3u8, 2u8)
    };

    let mut out = Vec::with_capacity(frame_len);
    out.push(0xFF);
    out.push(0xF1);
    out.push((profile_minus_1 << 6) | ((freq_idx & 0x0F) << 2) | ((chan_cfg >> 2) & 0x01));
    out.push(((chan_cfg & 0x03) << 6) | (((frame_len >> 11) & 0x03) as u8));
    out.push(((frame_len >> 3) & 0xFF) as u8);
    out.push((((frame_len & 0x07) as u8) << 5) | 0x1F);
    out.push(0xFC);
    out.extend_from_slice(raw_aac);
    out
}

#[inline]
pub fn pts_90k_to_gst_ns(pts_90k: i64, base_pts_90k: i64) -> u64 {
    let rel = pts_90k.saturating_sub(base_pts_90k).max(0) as u128;
    ((rel * 1_000_000_000) / 90_000) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_webm_prefers_playbin_when_both_are_available() {
        let file = path_to_file_uri("/tmp/a b#1.WebM");
        assert_eq!(file, "file:///tmp/a%20b%231.WebM");
        assert_eq!(path_to_file_uri(&file), file);
        assert_eq!(playbin_for_uri(&file, |_| true), "playbin");
        assert_eq!(playbin_for_uri(&file, |f| f == "playbin3"), "playbin3");
        for other in ["file:///tmp/a.mp4", "https://example.com/a.webm"] {
            assert_eq!(playbin_for_uri(other, |_| true), "playbin3");
            assert_eq!(playbin_for_uri(other, |f| f == "playbin"), "playbin");
        }
    }

    #[test]
    fn annex_b_preserves_complete_units_and_stops_at_truncated_lengths() {
        let frame = [0, 0, 0, 2, 0x65, 1, 0xff, 0xff, 0xff, 0xff];
        let headers = [vec![0x67]];
        assert_eq!(
            avcc_to_annex_b(&headers, &frame, true),
            [0, 0, 0, 1, 0x67, 0, 0, 0, 1, 0x65, 1]
        );
        assert_eq!(
            avcc_to_annex_b(&headers, &frame, false),
            [0, 0, 0, 1, 0x65, 1]
        );
    }

    #[test]
    fn adts_and_timestamp_conversion_match_gstreamer_inputs() {
        let frame = wrap_raw_aac_in_adts(&[0x11, 0x90], &[7, 8]);
        assert_eq!(frame, [0xff, 0xf1, 0x4c, 0x80, 1, 0x3f, 0xfc, 7, 8]);
        assert_eq!(pts_90k_to_gst_ns(0, 1), 0);
        assert_eq!(pts_90k_to_gst_ns(99000, 9000), 1_000_000_000);
    }
}
