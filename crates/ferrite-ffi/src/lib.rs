// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

pub mod jni_bridge;
pub mod universal_ffi;
pub mod universal_jni;
pub use universal_ffi::*;

use std::ffi::{c_char, c_void, CStr, CString};
use std::io::ErrorKind;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use ferrite_core::json::{parse_json, push_json_opt_str, push_json_str, JsonValue};
use ferrite_core::{
    build_xtream_api_urls, run_stdio_proxy, CastManager, CastProtocol, CatalogStore, IpStackMode,
    McpServer, SmartRouter,
};
use ferrite_media::{
    list_hls_resolutions_from_manifest, parse_hls_manifest, parse_hls_subtitle_renditions,
    probe_stream, select_best_variant_with_options, AudioTrackInfo, ContainerFormat, EngineRoute,
    HdrPreference, HlsLiveTracker, HlsManifest, IpFamilyPreference, LiveRateController,
    PipelineEvent, StreamFormatStats, SubtitleCue, SubtitleFormat, SubtitleTrackInfo,
    TsMediaSession, UdpEndpoint, VideoFormat,
};

pub const FERRITE_VIDEO_CODEC_H264: u32 = 1;
pub const FERRITE_VIDEO_CODEC_HEVC: u32 = 2;
pub const FERRITE_VIDEO_CODEC_AV1: u32 = 3;

pub const FERRITE_HDR_FORMAT_SDR: u32 = 0;
pub const FERRITE_HDR_FORMAT_HLG: u32 = 1;
pub const FERRITE_HDR_FORMAT_HDR10: u32 = 2;
pub const FERRITE_HDR_FORMAT_HDR10_PLUS: u32 = 3;
pub const FERRITE_HDR_FORMAT_DOLBY_VISION: u32 = 4;
pub const FERRITE_HDR_FORMAT_HDR_VIVID: u32 = 5;
pub const FERRITE_HDR_FORMAT_SL_HDR: u32 = 6;

pub const FERRITE_AUDIO_CODEC_AAC_LC: u32 = 1;
pub const FERRITE_AUDIO_CODEC_MP2: u32 = 2;
pub const FERRITE_AUDIO_CODEC_MP3: u32 = 3;
pub const FERRITE_AUDIO_CODEC_AC3: u32 = 4;
pub const FERRITE_AUDIO_CODEC_EAC3: u32 = 5;
pub const FERRITE_AUDIO_CODEC_EAC3_ATMOS: u32 = 6;
pub const FERRITE_AUDIO_CODEC_HE_AAC_V1: u32 = 7;
pub const FERRITE_AUDIO_CODEC_HE_AAC_V2: u32 = 8;
pub const FERRITE_AUDIO_CODEC_AC4: u32 = 9;
pub const FERRITE_AUDIO_CODEC_DTS: u32 = 10;
pub const FERRITE_AUDIO_CODEC_DTS_HD: u32 = 11;
pub const FERRITE_AUDIO_CODEC_FLAC: u32 = 12;
pub const FERRITE_AUDIO_CODEC_OPUS: u32 = 13;
pub const FERRITE_AUDIO_CODEC_LPCM: u32 = 14;
pub const FERRITE_AUDIO_CODEC_TRUEHD: u32 = 15;

pub const FERRITE_ROUTE_NATIVE_FALLBACK: i32 = 0;
pub const FERRITE_ROUTE_RUST_MPEG_TS: i32 = 1;
pub const FERRITE_ROUTE_RUST_HLS: i32 = 2;
pub const FERRITE_ROUTE_RUST_FLV: i32 = 3;
pub const FERRITE_ROUTE_RUST_UDP_RTP: i32 = 4;

pub struct FerriteStoreHandle {
    pub(crate) store: Arc<Mutex<CatalogStore>>,
    router: SmartRouter,
    cast: CastManager,
}

pub struct FerriteMcpServerHandle {
    server: McpServer,
}

pub struct FerriteMediaSessionHandle {
    session: TsMediaSession,
    callbacks: FerriteMediaCallbacks,
}

pub struct FerriteHlsSessionHandle {
    tracker: HlsLiveTracker,
}

pub struct FerriteUdpSessionHandle {
    stop_flag: Arc<AtomicBool>,
    shared_stats: Arc<Mutex<FerriteDemuxStats>>,
    shared_tracks: Arc<Mutex<(usize, Vec<AudioTrackInfo>)>>,
    pending_track_select: Arc<Mutex<Option<usize>>>,
    shared_sub_tracks: Arc<Mutex<(Option<usize>, Vec<SubtitleTrackInfo>)>>,
    pending_sub_select: Arc<Mutex<Option<Option<usize>>>>,
    shared_sub_cues: Arc<Mutex<Vec<SubtitleCue>>>,
    shared_format_stats: Arc<Mutex<StreamFormatStats>>,
    rate_ctrl: Mutex<LiveRateController>,
    worker: Option<JoinHandle<()>>,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FerriteDemuxStats {
    pub bytes_received: u64,
    pub ts_packets: u64,
    pub transport_errors: u64,
    pub cc_discontinuities: u64,
    pub video_frames: u64,
    pub audio_frames: u64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FerriteVideoHdrMetadata {
    pub hdr_format: u32,
    pub dolby_vision_profile: u8,
    pub color_primaries: u8,
    pub transfer_characteristics: u8,
    pub matrix_coefficients: u8,
    pub full_range: bool,
    pub has_mdcv: bool,
    pub mdcv_24b: [u8; 24],
    pub has_cll: bool,
    pub cll_4b: [u8; 4],
    pub max_mastering_nits: u32,
    pub max_cll: u16,
    pub max_fall: u16,
}

impl FerriteVideoHdrMetadata {
    fn from_video_format(fmt: &VideoFormat) -> Self {
        let mdcv = fmt.hdr_static.mdcv_24b;
        let cll = fmt.hdr_static.cll_4b_be();
        Self {
            hdr_format: fmt.hdr_format.ffi_id(),
            dolby_vision_profile: fmt.dolby_vision_profile.unwrap_or(0),
            color_primaries: fmt.colorimetry.color_primaries,
            transfer_characteristics: fmt.colorimetry.transfer_characteristics,
            matrix_coefficients: fmt.colorimetry.matrix_coefficients,
            full_range: fmt.colorimetry.full_range,
            has_mdcv: mdcv.is_some(),
            mdcv_24b: mdcv.unwrap_or([0u8; 24]),
            has_cll: cll.is_some(),
            cll_4b: cll.unwrap_or([0u8; 4]),
            max_mastering_nits: fmt.hdr_static.max_mastering_luminance_nits,
            max_cll: fmt.hdr_static.max_cll,
            max_fall: fmt.hdr_static.max_fall,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FerriteMediaCallbacks {
    pub user_ctx: *mut c_void,
    pub on_video_format: Option<
        unsafe extern "C" fn(
            user_ctx: *mut c_void,
            codec_id: u32,
            width: u32,
            height: u32,
            bit_depth: u8,
            is_interlaced: bool,
            hdr_meta: *const FerriteVideoHdrMetadata,
            param_set_ptrs: *const *const u8,
            param_set_sizes: *const usize,
            param_set_count: usize,
        ),
    >,
    pub on_video_sample: Option<
        unsafe extern "C" fn(
            user_ctx: *mut c_void,
            codec_id: u32,
            avcc_hvcc_ptr: *const u8,
            avcc_hvcc_len: usize,
            pts_90k: i64,
            dts_90k: i64,
            is_keyframe: bool,
        ),
    >,
    pub on_audio_format: Option<
        unsafe extern "C" fn(
            user_ctx: *mut c_void,
            codec_id: u32,
            sample_rate: u32,
            channels: u8,
            samples_per_frame: u32,
            cookie_ptr: *const u8,
            cookie_len: usize,
        ),
    >,
    pub on_audio_sample: Option<
        unsafe extern "C" fn(
            user_ctx: *mut c_void,
            codec_id: u32,
            data_ptr: *const u8,
            data_len: usize,
            pts_90k: i64,
            sample_count: u32,
        ),
    >,
    pub on_fallback_required:
        Option<unsafe extern "C" fn(user_ctx: *mut c_void, reason_code: *const c_char)>,
}

unsafe impl Send for FerriteMediaCallbacks {}

unsafe fn opt_cstr<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        None
    } else {
        CStr::from_ptr(ptr).to_str().ok()
    }
}

fn into_c_string(s: String) -> *mut c_char {
    match CString::new(s) {
        Ok(cs) => cs.into_raw(),
        Err(_) => CString::new("{\"error\":\"interior_nul\"}")
            .unwrap()
            .into_raw(),
    }
}

fn json_error(msg: &str) -> *mut c_char {
    let mut out = String::from("{\"error\":");
    push_json_str(&mut out, msg);
    out.push('}');
    into_c_string(out)
}

pub(crate) fn serialize_audio_tracks_json(selected_idx: usize, tracks: &[AudioTrackInfo]) -> String {
    let mut out = String::from("{\"selectedIndex\":");
    out.push_str(&selected_idx.to_string());
    out.push_str(",\"tracks\":[");
    for (i, t) in tracks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"index\":");
        out.push_str(&t.index.to_string());
        out.push_str(",\"pid\":");
        out.push_str(&t.pid.to_string());
        out.push_str(",\"codecId\":");
        out.push_str(&t.codec.ffi_id().to_string());
        out.push_str(",\"codec\":");
        push_json_str(&mut out, t.codec.display_name());
        out.push_str(",\"language\":");
        push_json_opt_str(&mut out, t.language.as_deref());
        out.push_str(",\"isAtmos\":");
        out.push_str(if t.is_atmos { "true" } else { "false" });
        out.push('}');
    }
    out.push_str("]}");
    out
}

pub(crate) fn parse_subtitle_format_code(raw: &str) -> SubtitleFormat {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cea608" | "cc" | "608" => SubtitleFormat::Cea608,
        "teletext" | "ttx" => SubtitleFormat::Teletext,
        "dvb" | "dvb_sub" | "dvbsub" => SubtitleFormat::DvbSubtitles,
        "srt" | "subrip" => SubtitleFormat::SubRip,
        _ => SubtitleFormat::WebVtt,
    }
}

pub(crate) fn serialize_subtitle_tracks_json(
    selected_idx: Option<usize>,
    tracks: &[SubtitleTrackInfo],
) -> String {
    let mut out = String::from("{\"selectedIndex\":");
    match selected_idx {
        Some(idx) => out.push_str(&idx.to_string()),
        None => out.push_str("-1"),
    }
    out.push_str(",\"tracks\":[");
    for (i, t) in tracks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"index\":");
        out.push_str(&t.index.to_string());
        out.push_str(",\"pid\":");
        out.push_str(&t.pid.to_string());
        out.push_str(",\"formatId\":");
        out.push_str(&t.format.ffi_id().to_string());
        out.push_str(",\"format\":");
        push_json_str(&mut out, t.format.display_name());
        out.push_str(",\"language\":");
        push_json_opt_str(&mut out, t.language.as_deref());
        out.push_str(",\"label\":");
        push_json_str(&mut out, &t.label);
        out.push_str(",\"hearingImpaired\":");
        out.push_str(if t.hearing_impaired { "true" } else { "false" });
        out.push_str(",\"teletextPage\":");
        match t.teletext_page {
            Some(p) => out.push_str(&p.to_string()),
            None => out.push_str("null"),
        }
        out.push('}');
    }
    out.push_str("]}");
    out
}

pub(crate) fn serialize_subtitle_cues_json(cues: &[SubtitleCue]) -> String {
    if cues.is_empty() {
        return "[]".to_string();
    }
    let mut out = String::from("[");
    for (i, c) in cues.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let start_ms = c.start_pts_90k / 90;
        let end_ms = c.end_pts_90k / 90;
        out.push_str("{\"startMs\":");
        out.push_str(&start_ms.to_string());
        out.push_str(",\"endMs\":");
        out.push_str(&end_ms.to_string());
        out.push_str(",\"startPts90k\":");
        out.push_str(&c.start_pts_90k.to_string());
        out.push_str(",\"endPts90k\":");
        out.push_str(&c.end_pts_90k.to_string());
        out.push_str(",\"text\":");
        push_json_str(&mut out, &c.text);
        out.push_str(",\"format\":");
        push_json_str(&mut out, c.format.display_name());
        out.push('}');
    }
    out.push(']');
    out
}

pub(crate) fn serialize_format_stats_json(t: &StreamFormatStats) -> String {
    let mut out = String::from("{\"incomingVideoCodec\":");
    push_json_str(&mut out, &t.incoming_video_codec);
    out.push_str(",\"incomingAudioCodec\":");
    push_json_str(&mut out, &t.incoming_audio_codec);
    out.push_str(",\"incomingCodec\":");
    push_json_str(&mut out, &t.incoming_codec);
    out.push_str(",\"playbackVideoFormat\":");
    push_json_str(&mut out, &t.playback_video_format);
    out.push_str(",\"playbackAudioFormat\":");
    push_json_str(&mut out, &t.playback_audio_format);
    out.push_str(",\"playbackFormat\":");
    push_json_str(&mut out, &t.playback_format);
    out.push('}');
    out
}

pub(crate) fn serialize_hls_variants_json(base_url: &str, body: &str) -> String {
    let opts = list_hls_resolutions_from_manifest(base_url, body);
    if opts.is_empty() {
        return "[]".to_string();
    }
    let mut out = String::from("[");
    for (i, o) in opts.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"height\":");
        out.push_str(&o.height.to_string());
        out.push_str(",\"width\":");
        match o.width {
            Some(w) => out.push_str(&w.to_string()),
            None => out.push_str("null"),
        }
        out.push_str(",\"maxBandwidth\":");
        out.push_str(&o.max_bandwidth.to_string());
        out.push_str(",\"frameRate\":");
        match o.frame_rate {
            Some(fps) => out.push_str(&format!("{:.2}", fps)),
            None => out.push_str("null"),
        }
        out.push_str(",\"videoRange\":");
        push_json_str(&mut out, &o.video_range);
        out.push_str(",\"codecs\":");
        push_json_opt_str(&mut out, o.codecs.as_deref());
        out.push_str(",\"label\":");
        push_json_str(&mut out, &o.label);
        out.push('}');
    }
    out.push(']');
    out
}

pub(crate) fn serialize_hls_subtitles_json(base_url: &str, body: &str) -> String {
    let rends = parse_hls_subtitle_renditions(base_url, body);
    if rends.is_empty() {
        return "[]".to_string();
    }
    let mut out = String::from("[");
    for (i, r) in rends.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"groupId\":");
        push_json_str(&mut out, &r.group_id);
        out.push_str(",\"name\":");
        push_json_str(&mut out, &r.name);
        out.push_str(",\"language\":");
        push_json_opt_str(&mut out, r.language.as_deref());
        out.push_str(",\"isDefault\":");
        out.push_str(if r.is_default { "true" } else { "false" });
        out.push_str(",\"isForced\":");
        out.push_str(if r.is_forced { "true" } else { "false" });
        out.push_str(",\"uri\":");
        push_json_str(&mut out, &r.uri);
        out.push('}');
    }
    out.push(']');
    out
}

pub(crate) fn smart_route_select_json_str(
    store_arc: &Arc<Mutex<CatalogStore>>,
    router: &SmartRouter,
    channel_id: i64,
    preferred_idx: i32,
    timeout_ms: u32,
) -> Result<String, String> {
    let (routes, settings) = {
        let guard = store_arc
            .lock()
            .map_err(|_| "store_poisoned".to_string())?;
        let r = guard
            .get_channel_streams(channel_id)
            .map_err(|e| e.to_string())?;
        let s = guard.get_settings().unwrap_or_default();
        (r, s)
    };
    if routes.is_empty() {
        return Err("no_stream_routes".to_string());
    }
    let pref = (preferred_idx.max(0) as usize).min(routes.len() - 1);
    let policy = settings.network_policy();

    let sel = if policy.smart_routing && timeout_ms > 0 {
        router
            .select_and_probe_route(&routes, pref, &policy, u64::from(timeout_ms))
            .unwrap_or_else(|| ferrite_core::SmartRouteSelection {
                selected_index: pref,
                url: routes[pref].url.clone(),
                via_proxy: policy.proxy.is_some()
                    && policy.proxy_mode != ferrite_core::ProxyRoutingMode::Off,
                proxy_url: policy.proxy.as_ref().map(|p| p.to_url_string()),
                ip_family: policy.ip_stack.as_code(),
                latency_ms: 0,
            })
    } else {
        let idx = router
            .rank_route_indices(&routes, pref)
            .into_iter()
            .next()
            .unwrap_or(pref);
        let via_proxy = policy.proxy.is_some()
            && match policy.proxy_mode {
                ferrite_core::ProxyRoutingMode::Off => false,
                ferrite_core::ProxyRoutingMode::All => true,
                ferrite_core::ProxyRoutingMode::Smart => ferrite_core::ParsedHttpUrl::parse(&routes[idx].url)
                    .ok()
                    .map_or(false, |u| router.host_prefers_proxy(&u.host)),
            };
        ferrite_core::SmartRouteSelection {
            selected_index: idx,
            url: routes[idx].url.clone(),
            via_proxy,
            proxy_url: if via_proxy {
                policy.proxy.as_ref().map(|p| p.to_url_string())
            } else {
                None
            },
            ip_family: policy.ip_stack.as_code(),
            latency_ms: 0,
        }
    };

    let picked = &routes[sel.selected_index.min(routes.len() - 1)];
    let mut out = String::from("{\"selectedIndex\":");
    out.push_str(&sel.selected_index.to_string());
    out.push_str(",\"url\":");
    push_json_str(&mut out, &sel.url);
    out.push_str(",\"label\":");
    push_json_opt_str(&mut out, picked.label.as_deref());
    out.push_str(",\"userAgent\":");
    push_json_opt_str(&mut out, picked.user_agent.as_deref());
    out.push_str(",\"referer\":");
    push_json_opt_str(&mut out, picked.referer.as_deref());
    out.push_str(",\"viaProxy\":");
    out.push_str(if sel.via_proxy { "true" } else { "false" });
    out.push_str(",\"proxyUrl\":");
    push_json_opt_str(&mut out, sel.proxy_url.as_deref());
    out.push_str(",\"ipFamily\":");
    push_json_str(&mut out, sel.ip_family);
    out.push_str(",\"ipStackMode\":");
    push_json_str(&mut out, &settings.ip_stack_mode);
    out.push_str(",\"proxyMode\":");
    push_json_str(&mut out, &settings.proxy_mode);
    out.push_str(",\"latencyMs\":");
    out.push_str(&sel.latency_ms.to_string());
    out.push('}');
    Ok(out)
}

pub(crate) fn smart_route_failover_json_str(
    store_arc: &Arc<Mutex<CatalogStore>>,
    router: &SmartRouter,
    channel_id: i64,
    failed_idx: i32,
) -> Result<String, String> {
    let routes = {
        let guard = store_arc
            .lock()
            .map_err(|_| "store_poisoned".to_string())?;
        guard
            .get_channel_streams(channel_id)
            .map_err(|e| e.to_string())?
    };
    if routes.is_empty() {
        return Ok("{\"selectedIndex\":-1}".to_string());
    }
    let fidx = (failed_idx.max(0) as usize).min(routes.len() - 1);
    match router.next_failover_route(&routes, fidx) {
        Some(next_idx) => {
            let r = &routes[next_idx];
            let mut out = String::from("{\"selectedIndex\":");
            out.push_str(&next_idx.to_string());
            out.push_str(",\"url\":");
            push_json_str(&mut out, &r.url);
            out.push_str(",\"label\":");
            push_json_opt_str(&mut out, r.label.as_deref());
            out.push_str(",\"userAgent\":");
            push_json_opt_str(&mut out, r.user_agent.as_deref());
            out.push_str(",\"referer\":");
            push_json_opt_str(&mut out, r.referer.as_deref());
            out.push('}');
            Ok(out)
        }
        None => Ok("{\"selectedIndex\":-1}".to_string()),
    }
}

pub(crate) fn cast_discover_json_str(
    store_arc: &Arc<Mutex<CatalogStore>>,
    cast: &CastManager,
    timeout_ms: u32,
) -> String {
    let ip_stack = store_arc
        .lock()
        .ok()
        .and_then(|g| g.get_settings().ok())
        .map(|s| IpStackMode::from_code(&s.ip_stack_mode))
        .unwrap_or(IpStackMode::Auto);

    let devices = if timeout_ms > 0 {
        cast.discover(u64::from(timeout_ms), ip_stack)
    } else {
        cast.list_cached_devices()
    };
    let sess = cast.session_state();
    let mut out = String::from("{\"devices\":[");
    for (i, d) in devices.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        d.to_json(&mut out);
    }
    out.push_str("],\"session\":");
    sess.to_json(&mut out);
    out.push('}');
    out
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = CString::from_raw(ptr);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_probe_stream(
    url: *const c_char,
    content_type: *const c_char,
    initial_bytes: *const u8,
    initial_len: usize,
) -> i32 {
    catch_unwind(|| {
        let url_str = opt_cstr(url).unwrap_or("");
        let ct_str = opt_cstr(content_type);
        let bytes = if initial_bytes.is_null() || initial_len == 0 {
            &[][..]
        } else {
            slice::from_raw_parts(initial_bytes, initial_len)
        };
        match probe_stream(url_str, ct_str, bytes) {
            EngineRoute::RustPipeline(ContainerFormat::MpegTs { .. }) => FERRITE_ROUTE_RUST_MPEG_TS,
            EngineRoute::RustPipeline(ContainerFormat::HlsManifest) => FERRITE_ROUTE_RUST_HLS,
            EngineRoute::RustPipeline(ContainerFormat::Flv) => FERRITE_ROUTE_RUST_FLV,
            EngineRoute::RustPipeline(ContainerFormat::UdpRtp) => FERRITE_ROUTE_RUST_UDP_RTP,
            _ => FERRITE_ROUTE_NATIVE_FALLBACK,
        }
    })
    .unwrap_or(FERRITE_ROUTE_NATIVE_FALLBACK)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_new(
    url: *const c_char,
    target_buffer_ms: f64,
    callbacks: FerriteMediaCallbacks,
) -> *mut FerriteMediaSessionHandle {
    catch_unwind(AssertUnwindSafe(|| {
        let url_str = opt_cstr(url).unwrap_or("");
        let handle = Box::new(FerriteMediaSessionHandle {
            session: TsMediaSession::new(url_str, target_buffer_ms),
            callbacks,
        });
        Box::into_raw(handle)
    }))
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_notify_segment(
    handle: *mut FerriteMediaSessionHandle,
    discontinuity: bool,
) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        (*handle).session.notify_segment_boundary(discontinuity);
    }));
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_set_fmp4_init(
    handle: *mut FerriteMediaSessionHandle,
    data: *const u8,
    len: usize,
) -> bool {
    if handle.is_null() || data.is_null() || len == 0 {
        return false;
    }
    catch_unwind(AssertUnwindSafe(|| {
        (*handle)
            .session
            .set_fmp4_init(slice::from_raw_parts(data, len))
    }))
    .unwrap_or(false)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_push(
    handle: *mut FerriteMediaSessionHandle,
    chunk_ptr: *const u8,
    chunk_len: usize,
) -> i32 {
    if handle.is_null() || (chunk_ptr.is_null() && chunk_len > 0) {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &mut *handle;
        let chunk = if chunk_len == 0 {
            &[][..]
        } else {
            slice::from_raw_parts(chunk_ptr, chunk_len)
        };
        let events = h.session.push_chunk(chunk);
        dispatch_pipeline_events(&h.callbacks, &events);
        0
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_push_datagram(
    handle: *mut FerriteMediaSessionHandle,
    datagram_ptr: *const u8,
    datagram_len: usize,
) -> i32 {
    if handle.is_null() || (datagram_ptr.is_null() && datagram_len > 0) {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &mut *handle;
        let dgram = if datagram_len == 0 {
            &[][..]
        } else {
            slice::from_raw_parts(datagram_ptr, datagram_len)
        };
        let events = h.session.push_udp_datagram(dgram);
        dispatch_pipeline_events(&h.callbacks, &events);
        0
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_flush(handle: *mut FerriteMediaSessionHandle) -> i32 {
    if handle.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &mut *handle;
        let events = h.session.flush();
        dispatch_pipeline_events(&h.callbacks, &events);
        0
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_set_external_audio_fmp4_init(
    handle: *mut FerriteMediaSessionHandle,
    data: *const u8,
    len: usize,
) -> bool {
    if handle.is_null() || data.is_null() || len == 0 {
        return false;
    }
    catch_unwind(AssertUnwindSafe(|| {
        (*handle)
            .session
            .set_external_audio_fmp4_init(slice::from_raw_parts(data, len))
    }))
    .unwrap_or(false)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_notify_external_audio_segment(
    handle: *mut FerriteMediaSessionHandle,
    discontinuity: bool,
) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        (*handle)
            .session
            .notify_external_audio_segment(discontinuity);
    }));
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_push_external_audio(
    handle: *mut FerriteMediaSessionHandle,
    chunk_ptr: *const u8,
    chunk_len: usize,
) -> i32 {
    if handle.is_null() || (chunk_ptr.is_null() && chunk_len > 0) {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &mut *handle;
        let chunk = if chunk_len == 0 {
            &[][..]
        } else {
            slice::from_raw_parts(chunk_ptr, chunk_len)
        };
        let events = h.session.push_external_audio_chunk(chunk);
        dispatch_pipeline_events(&h.callbacks, &events);
        0
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_flush_external_audio(
    handle: *mut FerriteMediaSessionHandle,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &mut *handle;
        let events = h.session.flush_external_audio();
        dispatch_pipeline_events(&h.callbacks, &events);
        0
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_recommended_rate(
    handle: *mut FerriteMediaSessionHandle,
    buffered_ms: f64,
    dt_secs: f64,
) -> f32 {
    if handle.is_null() {
        return 1.0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        (*handle)
            .session
            .compute_recommended_rate(buffered_ms, dt_secs)
    }))
    .unwrap_or(1.0)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_stats(
    handle: *const FerriteMediaSessionHandle,
) -> FerriteDemuxStats {
    if handle.is_null() {
        return FerriteDemuxStats::default();
    }
    catch_unwind(AssertUnwindSafe(|| snapshot_session_stats(&(*handle).session)))
        .unwrap_or_default()
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_audio_tracks_json(
    handle: *const FerriteMediaSessionHandle,
) -> *mut c_char {
    if handle.is_null() {
        return into_c_string("{\"selectedIndex\":0,\"tracks\":[]}".to_string());
    }
    catch_unwind(AssertUnwindSafe(|| {
        let s = &(*handle).session;
        into_c_string(serialize_audio_tracks_json(
            s.selected_audio_track(),
            s.audio_tracks(),
        ))
    }))
    .unwrap_or_else(|_| json_error("panic_in_audio_tracks"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_select_audio_track(
    handle: *mut FerriteMediaSessionHandle,
    track_index: usize,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        if (*handle).session.select_audio_track(track_index) {
            0
        } else {
            -1
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_subtitle_tracks_json(
    handle: *const FerriteMediaSessionHandle,
) -> *mut c_char {
    if handle.is_null() {
        return into_c_string("{\"selectedIndex\":-1,\"tracks\":[]}".to_string());
    }
    catch_unwind(AssertUnwindSafe(|| {
        let s = &(*handle).session;
        let tracks = s.subtitle_tracks();
        into_c_string(serialize_subtitle_tracks_json(
            s.selected_subtitle_track(),
            &tracks,
        ))
    }))
    .unwrap_or_else(|_| json_error("panic_in_subtitle_tracks"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_select_subtitle_track(
    handle: *mut FerriteMediaSessionHandle,
    track_index: i32,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let sel = if track_index < 0 {
            None
        } else {
            Some(track_index as usize)
        };
        if (*handle).session.select_subtitle_track(sel) {
            0
        } else {
            -1
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_register_external_subtitle(
    handle: *mut FerriteMediaSessionHandle,
    label: *const c_char,
    language: *const c_char,
    format_code: *const c_char,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let lbl = opt_cstr(label).unwrap_or("Subtitles");
        let lang = opt_cstr(language).filter(|s| !s.is_empty());
        let fmt = opt_cstr(format_code)
            .map(parse_subtitle_format_code)
            .unwrap_or(SubtitleFormat::WebVtt);
        (*handle)
            .session
            .register_external_subtitle_track(lbl, lang, fmt) as i32
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_push_subtitle_text(
    handle: *mut FerriteMediaSessionHandle,
    raw_utf8: *const c_char,
    base_pts_90k: i64,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(txt) = opt_cstr(raw_utf8) else {
            return 0;
        };
        (*handle).session.push_subtitle_text(txt, base_pts_90k) as i32
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_poll_subtitles_json(
    handle: *mut FerriteMediaSessionHandle,
) -> *mut c_char {
    if handle.is_null() {
        return into_c_string("[]".to_string());
    }
    catch_unwind(AssertUnwindSafe(|| {
        let cues = (*handle).session.drain_subtitles();
        into_c_string(serialize_subtitle_cues_json(&cues))
    }))
    .unwrap_or_else(|_| into_c_string("[]".to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_format_stats_json(
    handle: *const FerriteMediaSessionHandle,
    audio_output_mode: *const c_char,
) -> *mut c_char {
    if handle.is_null() {
        return into_c_string(serialize_format_stats_json(&StreamFormatStats::default()));
    }
    catch_unwind(AssertUnwindSafe(|| {
        let mode = opt_cstr(audio_output_mode).unwrap_or("auto");
        let t = (*handle).session.format_stats(mode);
        into_c_string(serialize_format_stats_json(&t))
    }))
    .unwrap_or_else(|_| json_error("panic_in_format_stats"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_media_session_free(handle: *mut FerriteMediaSessionHandle) {
    if !handle.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            drop(Box::from_raw(handle));
        }));
    }
}

fn snapshot_session_stats(session: &TsMediaSession) -> FerriteDemuxStats {
    let ds = session.demux_stats();
    FerriteDemuxStats {
        bytes_received: session.bytes_received(),
        ts_packets: ds.packets_processed,
        transport_errors: ds.transport_errors,
        cc_discontinuities: ds.cc_discontinuities,
        video_frames: session.video_frames_emitted(),
        audio_frames: session.audio_frames_emitted(),
    }
}

// MARK: - Native UDP / RTP Multicast & Unicast Socket Worker (IPv4 & IPv6)

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_start(
    udp_or_rtp_url: *const c_char,
    target_buffer_ms: f64,
    callbacks: FerriteMediaCallbacks,
) -> *mut FerriteUdpSessionHandle {
    ferrite_udp_session_start_with_ip_stack(udp_or_rtp_url, target_buffer_ms, ptr::null(), callbacks)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_start_with_ip_stack(
    udp_or_rtp_url: *const c_char,
    target_buffer_ms: f64,
    ip_stack_mode: *const c_char,
    callbacks: FerriteMediaCallbacks,
) -> *mut FerriteUdpSessionHandle {
    catch_unwind(AssertUnwindSafe(|| {
        let url_str = opt_cstr(udp_or_rtp_url)?.to_string();
        let family = opt_cstr(ip_stack_mode)
            .map(IpFamilyPreference::from_code)
            .unwrap_or(IpFamilyPreference::Auto);
        let endpoint = UdpEndpoint::parse_with_family(&url_str, family).ok()?;
        let sock = endpoint.bind_socket().ok()?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let shared_stats = Arc::new(Mutex::new(FerriteDemuxStats::default()));
        let shared_tracks = Arc::new(Mutex::new((0usize, Vec::<AudioTrackInfo>::new())));
        let pending_track_select = Arc::new(Mutex::new(None::<usize>));
        let shared_sub_tracks =
            Arc::new(Mutex::new((Some(0usize), Vec::<SubtitleTrackInfo>::new())));
        let pending_sub_select = Arc::new(Mutex::new(None::<Option<usize>>));
        let shared_sub_cues = Arc::new(Mutex::new(Vec::<SubtitleCue>::new()));
        let shared_format_stats = Arc::new(Mutex::new(StreamFormatStats::default()));

        let worker_stop = Arc::clone(&stop_flag);
        let worker_stats = Arc::clone(&shared_stats);
        let worker_tracks = Arc::clone(&shared_tracks);
        let worker_select = Arc::clone(&pending_track_select);
        let worker_sub_tracks = Arc::clone(&shared_sub_tracks);
        let worker_sub_select = Arc::clone(&pending_sub_select);
        let worker_sub_cues = Arc::clone(&shared_sub_cues);
        let worker_format_stats = Arc::clone(&shared_format_stats);
        let cbs = callbacks;

        let worker = thread::Builder::new()
            .name("ferrite-udp-rtp".to_string())
            .spawn(move || {
                let mut session = TsMediaSession::new(&url_str, target_buffer_ms);
                let mut recv_buf = [0u8; 65_536];

                while !worker_stop.load(Ordering::Relaxed) {
                    if let Ok(mut pending) = worker_select.lock() {
                        if let Some(idx) = pending.take() {
                            let _ = session.select_audio_track(idx);
                        }
                    }
                    if let Ok(mut pending_sub) = worker_sub_select.lock() {
                        if let Some(sel) = pending_sub.take() {
                            let _ = session.select_subtitle_track(sel);
                        }
                    }
                    match sock.recv(&mut recv_buf) {
                        Ok(n) if n > 0 => {
                            let events = session.push_udp_datagram(&recv_buf[..n]);
                            unsafe {
                                dispatch_pipeline_events(&cbs, &events);
                            }
                            if let Ok(mut st) = worker_stats.lock() {
                                *st = snapshot_session_stats(&session);
                            }
                            if events.iter().any(|ev| matches!(
                                ev,
                                PipelineEvent::VideoFrame(vf) if vf.new_format.is_some()
                            ) || matches!(
                                ev,
                                PipelineEvent::AudioFrame(af) if af.new_format.is_some()
                            )) {
                                if let Ok(mut tel) = worker_format_stats.lock() {
                                    *tel = session.format_stats("auto");
                                }
                            }
                            if let Ok(mut tr) = worker_tracks.lock() {
                                tr.0 = session.selected_audio_track();
                                if tr.1.len() != session.audio_tracks().len() {
                                    tr.1 = session.audio_tracks().to_vec();
                                }
                            }
                            let subs = session.subtitle_tracks();
                            if let Ok(mut stracks) = worker_sub_tracks.lock() {
                                stracks.0 = session.selected_subtitle_track();
                                if stracks.1.len() != subs.len() {
                                    stracks.1 = subs;
                                }
                            }
                            let cues = session.drain_subtitles();
                            if !cues.is_empty() {
                                if let Ok(mut sc) = worker_sub_cues.lock() {
                                    if sc.len() > 256 {
                                        sc.drain(..128);
                                    }
                                    sc.extend(cues);
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    }
                }
            })
            .ok()?;

        Some(Box::into_raw(Box::new(FerriteUdpSessionHandle {
            stop_flag,
            shared_stats,
            shared_tracks,
            pending_track_select,
            shared_sub_tracks,
            pending_sub_select,
            shared_sub_cues,
            shared_format_stats,
            rate_ctrl: Mutex::new(LiveRateController::new(target_buffer_ms)),
            worker: Some(worker),
        })))
    }))
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_recommended_rate(
    handle: *mut FerriteUdpSessionHandle,
    buffered_ms: f64,
    dt_secs: f64,
) -> f32 {
    if handle.is_null() {
        return 1.0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        (*handle)
            .rate_ctrl
            .lock()
            .map(|mut rc| rc.compute_rate(buffered_ms, dt_secs))
            .unwrap_or(1.0)
    }))
    .unwrap_or(1.0)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_stats(
    handle: *const FerriteUdpSessionHandle,
) -> FerriteDemuxStats {
    if handle.is_null() {
        return FerriteDemuxStats::default();
    }
    catch_unwind(AssertUnwindSafe(|| {
        (*handle)
            .shared_stats
            .lock()
            .map(|g| *g)
            .unwrap_or_default()
    }))
    .unwrap_or_default()
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_audio_tracks_json(
    handle: *const FerriteUdpSessionHandle,
) -> *mut c_char {
    if handle.is_null() {
        return into_c_string("{\"selectedIndex\":0,\"tracks\":[]}".to_string());
    }
    catch_unwind(AssertUnwindSafe(|| {
        if let Ok(g) = (*handle).shared_tracks.lock() {
            into_c_string(serialize_audio_tracks_json(g.0, &g.1))
        } else {
            into_c_string("{\"selectedIndex\":0,\"tracks\":[]}".to_string())
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_udp_audio_tracks"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_select_audio_track(
    handle: *mut FerriteUdpSessionHandle,
    track_index: usize,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        if let Ok(mut g) = (*handle).pending_track_select.lock() {
            *g = Some(track_index);
            0
        } else {
            -1
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_subtitle_tracks_json(
    handle: *const FerriteUdpSessionHandle,
) -> *mut c_char {
    if handle.is_null() {
        return into_c_string("{\"selectedIndex\":-1,\"tracks\":[]}".to_string());
    }
    catch_unwind(AssertUnwindSafe(|| {
        if let Ok(g) = (*handle).shared_sub_tracks.lock() {
            into_c_string(serialize_subtitle_tracks_json(g.0, &g.1))
        } else {
            into_c_string("{\"selectedIndex\":-1,\"tracks\":[]}".to_string())
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_udp_subtitle_tracks"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_select_subtitle_track(
    handle: *mut FerriteUdpSessionHandle,
    track_index: i32,
) -> i32 {
    if handle.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let sel = if track_index < 0 {
            None
        } else {
            Some(track_index as usize)
        };
        if let Ok(mut g) = (*handle).pending_sub_select.lock() {
            *g = Some(sel);
            0
        } else {
            -1
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_poll_subtitles_json(
    handle: *mut FerriteUdpSessionHandle,
) -> *mut c_char {
    if handle.is_null() {
        return into_c_string("[]".to_string());
    }
    catch_unwind(AssertUnwindSafe(|| {
        if let Ok(mut g) = (*handle).shared_sub_cues.lock() {
            if g.is_empty() {
                return into_c_string("[]".to_string());
            }
            let drained: Vec<SubtitleCue> = g.drain(..).collect();
            into_c_string(serialize_subtitle_cues_json(&drained))
        } else {
            into_c_string("[]".to_string())
        }
    }))
    .unwrap_or_else(|_| into_c_string("[]".to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_format_stats_json(
    handle: *const FerriteUdpSessionHandle,
    _audio_output_mode: *const c_char,
) -> *mut c_char {
    if handle.is_null() {
        return into_c_string(serialize_format_stats_json(&StreamFormatStats::default()));
    }
    catch_unwind(AssertUnwindSafe(|| {
        if let Ok(g) = (*handle).shared_format_stats.lock() {
            into_c_string(serialize_format_stats_json(&g))
        } else {
            into_c_string(serialize_format_stats_json(&StreamFormatStats::default()))
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_udp_format_stats"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_stop(handle: *mut FerriteUdpSessionHandle) {
    if !handle.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let mut boxed = Box::from_raw(handle);
            boxed.stop_flag.store(true, Ordering::Relaxed);
            if let Some(w) = boxed.worker.take() {
                let _ = w.join();
            }
        }));
    }
}

unsafe fn dispatch_pipeline_events(cbs: &FerriteMediaCallbacks, events: &[PipelineEvent]) {
    for ev in events {
        match ev {
            PipelineEvent::VideoFrame(vf) => {
                let codec_id = vf.codec.ffi_id();
                if let (Some(fmt), Some(cb_fmt)) = (&vf.new_format, cbs.on_video_format) {
                    let hdr_meta = FerriteVideoHdrMetadata::from_video_format(fmt);
                    let ptrs: Vec<*const u8> =
                        fmt.parameter_sets.iter().map(|ps| ps.as_ptr()).collect();
                    let lens: Vec<usize> = fmt.parameter_sets.iter().map(|ps| ps.len()).collect();
                    cb_fmt(
                        cbs.user_ctx,
                        codec_id,
                        fmt.width,
                        fmt.height,
                        fmt.bit_depth,
                        fmt.is_interlaced,
                        &hdr_meta,
                        ptrs.as_ptr(),
                        lens.as_ptr(),
                        ptrs.len(),
                    );
                }
                if let Some(cb_sample) = cbs.on_video_sample {
                    cb_sample(
                        cbs.user_ctx,
                        codec_id,
                        vf.avcc_hvcc_data.as_ptr(),
                        vf.avcc_hvcc_data.len(),
                        vf.pts_90k,
                        vf.dts_90k,
                        vf.is_keyframe,
                    );
                }
            }
            PipelineEvent::AudioFrame(af) => {
                let codec_id = af.codec.ffi_id();
                if let (Some(fmt), Some(cb_fmt)) = (&af.new_format, cbs.on_audio_format) {
                    let cookie_ptr = if fmt.magic_cookie.is_empty() {
                        ptr::null()
                    } else {
                        fmt.magic_cookie.as_ptr()
                    };
                    cb_fmt(
                        cbs.user_ctx,
                        codec_id,
                        fmt.sample_rate,
                        fmt.channels,
                        fmt.samples_per_frame,
                        cookie_ptr,
                        fmt.magic_cookie.len(),
                    );
                }
                if let Some(cb_sample) = cbs.on_audio_sample {
                    cb_sample(
                        cbs.user_ctx,
                        codec_id,
                        af.data.as_ptr(),
                        af.data.len(),
                        af.pts_90k,
                        af.sample_count,
                    );
                }
            }
            PipelineEvent::FallbackToNativePlayer(reason) => {
                if let Some(cb_fb) = cbs.on_fallback_required {
                    if let Ok(cs) = CString::new(reason.as_code_str()) {
                        cb_fb(cbs.user_ctx, cs.as_ptr());
                    }
                }
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_hls_session_new(
    live_edge_segments: usize,
) -> *mut FerriteHlsSessionHandle {
    catch_unwind(|| {
        Box::into_raw(Box::new(FerriteHlsSessionHandle {
            tracker: HlsLiveTracker::new(live_edge_segments),
        }))
    })
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_hls_session_ingest_json(
    handle: *mut FerriteHlsSessionHandle,
    manifest_url: *const c_char,
    manifest_text: *const c_char,
    max_bandwidth_bps: u64,
) -> *mut c_char {
    ferrite_hls_session_ingest_with_hdr_json(
        handle,
        manifest_url,
        manifest_text,
        max_bandwidth_bps,
        ptr::null(),
    )
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_hls_session_ingest_with_hdr_json(
    handle: *mut FerriteHlsSessionHandle,
    manifest_url: *const c_char,
    manifest_text: *const c_char,
    max_bandwidth_bps: u64,
    hdr_preference: *const c_char,
) -> *mut c_char {
    ferrite_hls_session_ingest_with_options_json(
        handle,
        manifest_url,
        manifest_text,
        max_bandwidth_bps,
        0,
        hdr_preference,
    )
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_hls_session_ingest_with_options_json(
    handle: *mut FerriteHlsSessionHandle,
    manifest_url: *const c_char,
    manifest_text: *const c_char,
    max_bandwidth_bps: u64,
    max_height: u32,
    hdr_preference: *const c_char,
) -> *mut c_char {
    if handle.is_null() {
        return json_error("null_hls_handle");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(base_url) = opt_cstr(manifest_url) else {
            return json_error("invalid_manifest_url");
        };
        let Some(body) = opt_cstr(manifest_text) else {
            return json_error("invalid_manifest_text");
        };
        let hdr_pref = opt_cstr(hdr_preference)
            .map(HdrPreference::from_code)
            .unwrap_or(HdrPreference::Auto);

        match parse_hls_manifest(base_url, body) {
            HlsManifest::Master(variants) => into_c_string(hls_variant_json(
                select_best_variant_with_options(&variants, max_bandwidth_bps, max_height, hdr_pref),
            )),
            HlsManifest::Media(media) => {
                into_c_string(hls_segments_json(&mut (*handle).tracker, &media))
            }
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_hls_ingest"))
}

fn hls_variant_json(best: Option<&ferrite_media::HlsVariant>) -> String {
    let Some(best) = best else {
        return r#"{"kind":"fallback","reason":"empty_master"}"#.to_string();
    };
    if best.requires_audio_fallback() {
        return r#"{"kind":"fallback","reason":"hls_external_audio"}"#.to_string();
    }
    let mut out = String::from("{\"kind\":\"variant\",\"uri\":");
    push_json_str(&mut out, &best.uri);
    out.push_str(",\"bandwidth\":");
    out.push_str(&best.bandwidth.to_string());
    out.push_str(",\"width\":");
    match best.width {
        Some(w) => out.push_str(&w.to_string()),
        None => out.push_str("null"),
    }
    out.push_str(",\"height\":");
    match best.height {
        Some(h) => out.push_str(&h.to_string()),
        None => out.push_str("null"),
    }
    out.push_str(",\"codecs\":");
    push_json_opt_str(&mut out, best.codecs.as_deref());
    out.push_str(",\"resolutionLabel\":");
    push_json_str(&mut out, &best.resolution_label());
    out.push_str(",\"videoRange\":");
    push_json_str(&mut out, best.effective_video_range());
    out.push_str(",\"audioGroup\":");
    push_json_opt_str(&mut out, best.audio_group.as_deref());
    out.push_str(",\"audioUri\":");
    push_json_opt_str(&mut out, best.audio_uri.as_deref());
    out.push_str(",\"hasExternalAudio\":");
    out.push_str(if best.has_external_audio { "true" } else { "false" });
    out.push('}');
    out
}

fn hls_segments_json(
    tracker: &mut HlsLiveTracker,
    media: &ferrite_media::HlsMediaPlaylist,
) -> String {
    if let Err(reason) = tracker.ingest_playlist(media) {
        return format!(
            r#"{{"kind":"fallback","reason":"{}"}}"#,
            reason.as_code_str()
        );
    }
    let mut out = String::from("{\"kind\":\"segments\",\"targetDuration\":");
    out.push_str(&format!("{:.3}", media.target_duration_secs));
    out.push_str(",\"isEndlist\":");
    out.push_str(if media.is_endlist { "true" } else { "false" });
    out.push_str(",\"initMapUri\":");
    push_json_opt_str(&mut out, media.init_map_uri.as_deref());
    out.push_str(",\"segments\":[");
    let mut first = true;
    while let Some(seg) = tracker.pop_next_segment() {
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str("{\"sequence\":");
        out.push_str(&seg.sequence.to_string());
        out.push_str(",\"uri\":");
        push_json_str(&mut out, &seg.uri);
        out.push_str(",\"duration\":");
        out.push_str(&format!("{:.3}", seg.duration_secs));
        out.push_str(",\"discontinuity\":");
        out.push_str(if seg.discontinuity { "true" } else { "false" });
        out.push('}');
    }
    out.push_str("]}");
    out
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_hls_parse_variants_json(
    manifest_url: *const c_char,
    manifest_text: *const c_char,
) -> *mut c_char {
    catch_unwind(|| {
        let base_url = opt_cstr(manifest_url).unwrap_or("");
        let Some(body) = opt_cstr(manifest_text) else {
            return into_c_string("[]".to_string());
        };
        into_c_string(serialize_hls_variants_json(base_url, body))
    })
    .unwrap_or_else(|_| into_c_string("[]".to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_hls_parse_subtitles_json(
    manifest_url: *const c_char,
    manifest_text: *const c_char,
) -> *mut c_char {
    catch_unwind(|| {
        let base_url = opt_cstr(manifest_url).unwrap_or("");
        let Some(body) = opt_cstr(manifest_text) else {
            return into_c_string("[]".to_string());
        };
        into_c_string(serialize_hls_subtitles_json(base_url, body))
    })
    .unwrap_or_else(|_| into_c_string("[]".to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_hls_session_free(handle: *mut FerriteHlsSessionHandle) {
    if !handle.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            drop(Box::from_raw(handle));
        }));
    }
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_xtream_api_urls_json(
    server_url: *const c_char,
    username: *const c_char,
    password: *const c_char,
) -> *mut c_char {
    catch_unwind(|| {
        let srv = opt_cstr(server_url).unwrap_or("");
        let usr = opt_cstr(username).unwrap_or("");
        let pwd = opt_cstr(password).unwrap_or("");
        match build_xtream_api_urls(srv, usr, pwd) {
            Ok((auth, cats, streams, xmltv)) => {
                let mut out = String::from("{\"authUrl\":");
                push_json_str(&mut out, &auth);
                out.push_str(",\"categoriesUrl\":");
                push_json_str(&mut out, &cats);
                out.push_str(",\"liveStreamsUrl\":");
                push_json_str(&mut out, &streams);
                out.push_str(",\"xmltvUrl\":");
                push_json_str(&mut out, &xmltv);
                out.push('}');
                into_c_string(out)
            }
            Err(e) => json_error(&e),
        }
    })
    .unwrap_or_else(|_| json_error("panic_in_xtream_urls"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_open(db_path: *const c_char) -> *mut FerriteStoreHandle {
    catch_unwind(|| {
        let path_str = opt_cstr(db_path)?;
        let store = CatalogStore::open(Path::new(path_str)).ok()?;
        Some(Box::into_raw(Box::new(FerriteStoreHandle {
            store: Arc::new(Mutex::new(store)),
            router: SmartRouter::new(),
            cast: CastManager::new(),
        })))
    })
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_open_in_memory() -> *mut FerriteStoreHandle {
    catch_unwind(|| {
        let store = CatalogStore::open_in_memory().ok()?;
        Some(Box::into_raw(Box::new(FerriteStoreHandle {
            store: Arc::new(Mutex::new(store)),
            router: SmartRouter::new(),
            cast: CastManager::new(),
        })))
    })
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_free(store: *mut FerriteStoreHandle) {
    if !store.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            drop(Box::from_raw(store));
        }));
    }
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_import_playlist_json(
    store: *mut FerriteStoreHandle,
    existing_playlist_id: i64,
    name: *const c_char,
    source_url: *const c_char,
    raw_text: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let name_str = opt_cstr(name).unwrap_or("Playlist");
        let src_str = opt_cstr(source_url).filter(|s| !s.is_empty());
        let Some(body) = opt_cstr(raw_text) else {
            return json_error("invalid_playlist_utf8");
        };
        let pid = if existing_playlist_id > 0 {
            Some(existing_playlist_id)
        } else {
            None
        };
        let Ok(mut guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.import_playlist_text(pid, name_str, src_str, body) {
            Ok(summary) => {
                let mut out = String::new();
                summary.to_json(&mut out);
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_import"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_import_xtream_json(
    store: *mut FerriteStoreHandle,
    existing_playlist_id: i64,
    name: *const c_char,
    server_url: *const c_char,
    username: *const c_char,
    password: *const c_char,
    auth_json: *const c_char,
    categories_json: *const c_char,
    live_streams_json: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let name_str = opt_cstr(name).unwrap_or("Xtream Codes");
        let srv = opt_cstr(server_url).unwrap_or("");
        let usr = opt_cstr(username).unwrap_or("");
        let pwd = opt_cstr(password).unwrap_or("");
        let auth = opt_cstr(auth_json).filter(|s| !s.is_empty());
        let cats = opt_cstr(categories_json).unwrap_or("[]");
        let Some(streams) = opt_cstr(live_streams_json) else {
            return json_error("invalid_streams_json");
        };
        let pid = if existing_playlist_id > 0 {
            Some(existing_playlist_id)
        } else {
            None
        };

        let Ok(mut guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.import_xtream_json(pid, name_str, srv, usr, pwd, auth, cats, streams) {
            Ok(summary) => {
                let mut out = String::new();
                summary.to_json(&mut out);
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_xtream_import"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_import_epg_bytes_json(
    store: *mut FerriteStoreHandle,
    bytes_ptr: *const u8,
    bytes_len: usize,
    retain_from_ts: i64,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    if bytes_ptr.is_null() || bytes_len == 0 {
        return json_error("empty_epg_payload");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let payload = slice::from_raw_parts(bytes_ptr, bytes_len);
        let Ok(mut guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.import_epg_bytes(payload, retain_from_ts) {
            Ok(sum) => {
                let out = format!(
                    "{{\"channelsParsed\":{},\"programmesImported\":{},\"matchedChannels\":{}}}",
                    sum.channels_parsed, sum.programmes_imported, sum.matched_channels
                );
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_epg_import"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_list_playlists_json(
    store: *mut FerriteStoreHandle,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.list_playlists() {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, p) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    p.to_json(&mut out);
                }
                out.push(']');
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_list_playlists"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_list_groups_json(
    store: *mut FerriteStoreHandle,
    playlist_id: i64,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let pid = if playlist_id > 0 {
            Some(playlist_id)
        } else {
            None
        };
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.list_groups(pid) {
            Ok(groups) => {
                let mut out = String::from("[");
                for (i, g) in groups.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"name\":");
                    push_json_str(&mut out, &g.name);
                    out.push_str(",\"channelCount\":");
                    out.push_str(&g.channel_count.to_string());
                    out.push('}');
                }
                out.push(']');
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_list_groups"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_list_channels_json(
    store: *mut FerriteStoreHandle,
    playlist_id: i64,
    group_name: *const c_char,
    favorites_only: bool,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let pid = if playlist_id > 0 {
            Some(playlist_id)
        } else {
            None
        };
        let grp = opt_cstr(group_name).filter(|s| !s.is_empty());
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.list_channels(pid, grp, favorites_only) {
            Ok(channels) => {
                let mut out = String::with_capacity(channels.len() * 192 + 2);
                out.push('[');
                for (i, ch) in channels.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    ch.to_json(&mut out);
                }
                out.push(']');
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_list_channels"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_list_channels_filtered_json(
    store: *mut FerriteStoreHandle,
    playlist_id: i64,
    group_name: *const c_char,
    favorites_only: bool,
    stream_filter: *const c_char,
    search_query: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let pid = if playlist_id > 0 {
            Some(playlist_id)
        } else {
            None
        };
        let grp = opt_cstr(group_name).filter(|s| !s.is_empty());
        let sfilt = opt_cstr(stream_filter).filter(|s| !s.is_empty());
        let sq = opt_cstr(search_query).filter(|s| !s.is_empty());
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.list_channels_filtered(pid, grp, favorites_only, sfilt, sq, false) {
            Ok(channels) => {
                let mut out = String::with_capacity(channels.len() * 192 + 2);
                out.push('[');
                for (i, ch) in channels.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    ch.to_json(&mut out);
                }
                out.push(']');
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_list_channels_filtered"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_search_channels_json(
    store: *mut FerriteStoreHandle,
    query: *const c_char,
    limit: usize,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let q = opt_cstr(query).unwrap_or("");
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.search_channels(q, limit) {
            Ok(channels) => {
                let mut out = String::with_capacity(channels.len() * 192 + 2);
                out.push('[');
                for (i, ch) in channels.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    ch.to_json(&mut out);
                }
                out.push(']');
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_search"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_get_streams_json(
    store: *mut FerriteStoreHandle,
    channel_id: i64,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.get_channel_streams(channel_id) {
            Ok(routes) => {
                let mut out = String::from("[");
                for (i, r) in routes.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"index\":");
                    out.push_str(&i.to_string());
                    out.push_str(",\"url\":");
                    push_json_str(&mut out, &r.url);
                    out.push_str(",\"label\":");
                    push_json_opt_str(&mut out, r.label.as_deref());
                    out.push_str(",\"userAgent\":");
                    push_json_opt_str(&mut out, r.user_agent.as_deref());
                    out.push_str(",\"referer\":");
                    push_json_opt_str(&mut out, r.referer.as_deref());
                    out.push('}');
                }
                out.push(']');
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_get_streams"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_list_now_playing_json(
    store: *mut FerriteStoreHandle,
    playlist_id: i64,
    now_ts: i64,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let pid = if playlist_id > 0 {
            Some(playlist_id)
        } else {
            None
        };
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.list_now_playing(pid, now_ts) {
            Ok(items) => {
                let mut out = String::with_capacity(items.len() * 140 + 2);
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.to_json(&mut out);
                }
                out.push(']');
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_now_playing"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_list_channel_programmes_json(
    store: *mut FerriteStoreHandle,
    channel_id: i64,
    from_ts: i64,
    to_ts: i64,
    now_ts: i64,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.list_channel_programmes(channel_id, from_ts, to_ts, now_ts) {
            Ok(list) => {
                let mut out = String::with_capacity(list.len() * 180 + 2);
                out.push('[');
                for (i, p) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    p.to_json(&mut out);
                }
                out.push(']');
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_channel_programmes"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_search_programmes_json(
    store: *mut FerriteStoreHandle,
    query: *const c_char,
    now_ts: i64,
    limit: usize,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let q = opt_cstr(query).unwrap_or("");
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.search_programmes(q, now_ts, limit) {
            Ok(hits) => {
                let mut out = String::with_capacity(hits.len() * 180 + 2);
                out.push('[');
                for (i, h) in hits.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    h.to_json(&mut out);
                }
                out.push(']');
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_search_programmes"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_resolve_catchup_url(
    store: *mut FerriteStoreHandle,
    channel_id: i64,
    start_ts: i64,
    stop_ts: i64,
    now_ts: i64,
) -> *mut c_char {
    if store.is_null() {
        return ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let guard = (*store).store.lock().ok()?;
        match guard.resolve_channel_catchup_url(channel_id, start_ts, stop_ts, now_ts) {
            Ok(Some(url)) => Some(into_c_string(url)),
            _ => None,
        }
    }))
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_set_favorite(
    store: *mut FerriteStoreHandle,
    channel_id: i64,
    is_favorite: bool,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return -2;
        };
        match guard.set_favorite(channel_id, is_favorite) {
            Ok(()) => 0,
            Err(_) => -1,
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_set_preferred_stream(
    store: *mut FerriteStoreHandle,
    channel_id: i64,
    stream_idx: usize,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return -2;
        };
        match guard.set_preferred_stream(channel_id, stream_idx) {
            Ok(()) => 0,
            Err(_) => -1,
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_delete_playlist(
    store: *mut FerriteStoreHandle,
    playlist_id: i64,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(mut guard) = (*store).store.lock() else {
            return -2;
        };
        match guard.delete_playlist(playlist_id) {
            Ok(()) => 0,
            Err(_) => -1,
        }
    }))
    .unwrap_or(-2)
}

// MARK: - Persistent App Settings & Extended Channel CRUD

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_get_settings_json(
    store: *mut FerriteStoreHandle,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.get_settings() {
            Ok(settings) => {
                let mut out = String::new();
                settings.to_json(&mut out);
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_get_settings"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_update_settings_json(
    store: *mut FerriteStoreHandle,
    patch_json: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(patch) = opt_cstr(patch_json) else {
            return json_error("invalid_patch_json");
        };
        let Ok(guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.update_settings_json(patch) {
            Ok(settings) => {
                let mut out = String::new();
                settings.to_json(&mut out);
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_update_settings"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_add_channel_json(
    store: *mut FerriteStoreHandle,
    playlist_id: i64,
    name: *const c_char,
    group_name: *const c_char,
    stream_url: *const c_char,
    logo_url: *const c_char,
    tvg_id: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let ch_name = opt_cstr(name).unwrap_or("Custom Channel");
        let grp_name = opt_cstr(group_name).unwrap_or("Custom");
        let Some(url) = opt_cstr(stream_url).filter(|s| !s.trim().is_empty()) else {
            return json_error("empty_stream_url");
        };
        let logo = opt_cstr(logo_url).filter(|s| !s.is_empty());
        let tvg = opt_cstr(tvg_id).filter(|s| !s.is_empty());
        let pid = if playlist_id > 0 {
            Some(playlist_id)
        } else {
            None
        };
        let Ok(mut guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.add_channel(pid, ch_name, grp_name, url, logo, tvg, None, None) {
            Ok(rec) => {
                let mut out = String::new();
                rec.to_json(&mut out);
                into_c_string(out)
            }
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_add_channel"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_update_channel_json(
    store: *mut FerriteStoreHandle,
    channel_id: i64,
    patch_json: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = opt_cstr(patch_json) else {
            return json_error("invalid_patch_json");
        };
        let Ok(parsed) = parse_json(raw) else {
            return json_error("malformed_patch_json");
        };
        let Some(obj) = parsed.as_object() else {
            return json_error("expected_json_object");
        };
        let name = obj.get("name").and_then(JsonValue::as_str);
        let group_name = obj
            .get("groupName")
            .or_else(|| obj.get("group_name"))
            .and_then(JsonValue::as_str);
        let stream_url = obj
            .get("streamUrl")
            .or_else(|| obj.get("stream_url"))
            .and_then(JsonValue::as_str);
        let logo_url = obj
            .get("logoUrl")
            .or_else(|| obj.get("logo_url"))
            .and_then(JsonValue::as_str);
        let tvg_id = obj
            .get("tvgId")
            .or_else(|| obj.get("tvg_id"))
            .and_then(JsonValue::as_str);
        let is_fav = obj
            .get("isFavorite")
            .or_else(|| obj.get("is_favorite"))
            .and_then(JsonValue::as_bool);
        let is_hid = obj
            .get("isHidden")
            .or_else(|| obj.get("is_hidden"))
            .and_then(JsonValue::as_bool);
        let pref_idx = obj
            .get("preferredStreamIdx")
            .or_else(|| obj.get("preferred_stream_idx"))
            .and_then(JsonValue::as_flexible_i64)
            .map(|v| v.max(0) as usize);

        let Ok(mut guard) = (*store).store.lock() else {
            return json_error("store_poisoned");
        };
        match guard.update_channel(
            channel_id, name, group_name, stream_url, logo_url, tvg_id, is_fav, is_hid, pref_idx,
        ) {
            Ok(Some(rec)) => {
                let mut out = String::new();
                rec.to_json(&mut out);
                into_c_string(out)
            }
            Ok(None) => json_error("channel_not_found"),
            Err(e) => json_error(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_update_channel"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_delete_channel(
    store: *mut FerriteStoreHandle,
    channel_id: i64,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(mut guard) = (*store).store.lock() else {
            return -2;
        };
        match guard.delete_channel(channel_id) {
            Ok(true) => 0,
            Ok(false) => 1,
            Err(_) => -1,
        }
    }))
    .unwrap_or(-2)
}

// MARK: - Embedded MCP Server & CLI `--mcp-stdio` Bridge

#[no_mangle]
pub unsafe extern "C" fn ferrite_mcp_run_stdio_proxy(host: *const c_char, port: u16) -> i32 {
    catch_unwind(|| {
        let host_str = opt_cstr(host)
            .filter(|s| !s.is_empty())
            .unwrap_or("127.0.0.1");
        let actual_port = if port == 0 {
            ferrite_core::MCP_DEFAULT_PORT
        } else {
            port
        };
        run_stdio_proxy(host_str, actual_port)
    })
    .unwrap_or(1)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_mcp_server_start(
    store: *mut FerriteStoreHandle,
    port: u16,
    allow_lan: bool,
) -> *mut FerriteMcpServerHandle {
    if store.is_null() {
        return ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let shared = Arc::clone(&(*store).store);
        let cast = (*store).cast.clone();
        let server =
            McpServer::start_with_shared_store_and_cast(shared, cast, port, allow_lan).ok()?;
        Some(Box::into_raw(Box::new(FerriteMcpServerHandle { server })))
    }))
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_mcp_server_stop(mcp: *mut FerriteMcpServerHandle) {
    if !mcp.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let mut boxed = Box::from_raw(mcp);
            boxed.server.stop();
        }));
    }
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_mcp_server_port(mcp: *const FerriteMcpServerHandle) -> u16 {
    if mcp.is_null() {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| (*mcp).server.port())).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_mcp_server_endpoint_url(
    mcp: *const FerriteMcpServerHandle,
) -> *mut c_char {
    if mcp.is_null() {
        return ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        into_c_string((*mcp).server.endpoint_url())
    }))
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_mcp_server_poll_commands_json(
    mcp: *mut FerriteMcpServerHandle,
) -> *mut c_char {
    if mcp.is_null() {
        return into_c_string("[]".to_string());
    }
    catch_unwind(AssertUnwindSafe(|| {
        into_c_string((*mcp).server.poll_commands_json())
    }))
    .unwrap_or_else(|_| into_c_string("[]".to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_mcp_server_update_status_json(
    mcp: *mut FerriteMcpServerHandle,
    status_json: *const c_char,
) {
    if mcp.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(raw) = opt_cstr(status_json) {
            (*mcp).server.update_player_status_json(raw);
        }
    }));
}

// MARK: - Smart Routing & AirPlay / DLNA / Google Cast C-ABI

#[no_mangle]
pub unsafe extern "C" fn ferrite_smart_route_select_json(
    store: *mut FerriteStoreHandle,
    channel_id: i64,
    preferred_idx: i32,
    timeout_ms: u32,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &*store;
        match smart_route_select_json_str(&h.store, &h.router, channel_id, preferred_idx, timeout_ms)
        {
            Ok(json) => into_c_string(json),
            Err(e) => json_error(&e),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_smart_route_select"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_smart_route_report(
    store: *mut FerriteStoreHandle,
    url: *const c_char,
    success: bool,
    latency_ms: u64,
    used_proxy: bool,
) {
    if store.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(u) = opt_cstr(url) {
            (*store)
                .router
                .record_route_result(u, success, latency_ms, used_proxy, "—");
        }
    }));
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_smart_route_failover_json(
    store: *mut FerriteStoreHandle,
    channel_id: i64,
    failed_idx: i32,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &*store;
        match smart_route_failover_json_str(&h.store, &h.router, channel_id, failed_idx) {
            Ok(json) => into_c_string(json),
            Err(e) => json_error(&e),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_smart_route_failover"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_cast_discover_json(
    store: *mut FerriteStoreHandle,
    timeout_ms: u32,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &*store;
        into_c_string(cast_discover_json_str(&h.store, &h.cast, timeout_ms))
    }))
    .unwrap_or_else(|_| json_error("panic_in_cast_discover"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_cast_add_manual_json(
    store: *mut FerriteStoreHandle,
    name: *const c_char,
    protocol: *const c_char,
    endpoint: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let nm = opt_cstr(name).unwrap_or("");
        let proto = CastProtocol::from_code(opt_cstr(protocol).unwrap_or("dlna"));
        let Some(ep) = opt_cstr(endpoint).filter(|s| !s.trim().is_empty()) else {
            return json_error("empty_cast_endpoint");
        };
        match (*store).cast.add_manual_device(nm, proto, ep, 0) {
            Ok(dev) => {
                let mut out = String::new();
                dev.to_json(&mut out);
                into_c_string(out)
            }
            Err(e) => json_error(&e),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_cast_add_manual"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_cast_start_json(
    store: *mut FerriteStoreHandle,
    device_id: *const c_char,
    stream_url: *const c_char,
    title: *const c_char,
    logo_url: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(dev_id) = opt_cstr(device_id).filter(|s| !s.trim().is_empty()) else {
            return json_error("empty_device_id");
        };
        let Some(url) = opt_cstr(stream_url).filter(|s| !s.trim().is_empty()) else {
            return json_error("empty_stream_url");
        };
        let ttl = opt_cstr(title).unwrap_or("Ferrite Live Stream");
        let logo = opt_cstr(logo_url).filter(|s| !s.is_empty());
        match (*store).cast.cast_stream(dev_id, url, ttl, logo) {
            Ok(st) => {
                let mut out = String::new();
                st.to_json(&mut out);
                into_c_string(out)
            }
            Err(e) => json_error(&e),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_cast_start"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_cast_control_json(
    store: *mut FerriteStoreHandle,
    action: *const c_char,
    volume: f32,
) -> *mut c_char {
    if store.is_null() {
        return json_error("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let act = opt_cstr(action).unwrap_or("status");
        let vol_opt = if volume >= 0.0 { Some(volume) } else { None };
        match (*store).cast.control(act, vol_opt) {
            Ok(st) => {
                let mut out = String::new();
                st.to_json(&mut out);
                into_c_string(out)
            }
            Err(e) => json_error(&e),
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_cast_control"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn ffi_store_epg_xtream_and_udp_rtp_socket_roundtrip() {
        unsafe {
            let store = ferrite_store_open_in_memory();
            assert!(!store.is_null());

            let name = CString::new("Demo").unwrap();
            let m3u = CString::new(
                "#EXTM3U catchup=\"shift\"\n#EXTINF:-1 tvg-id=\"rthk31\" group-title=\"HK\",RTHK 31\nhttps://example.com/rthk31.m3u8\n",
            )
            .unwrap();
            let res_ptr = ferrite_store_import_playlist_json(
                store,
                0,
                name.as_ptr(),
                ptr::null(),
                m3u.as_ptr(),
            );
            let res_json = CStr::from_ptr(res_ptr).to_string_lossy().into_owned();
            ferrite_string_free(res_ptr);
            assert!(res_json.contains("\"channelCount\":1"));
            ferrite_store_free(store);

            // Live loopback UDP socket session test!
            static PKTS_SEEN: AtomicUsize = AtomicUsize::new(0);
            PKTS_SEEN.store(0, Ordering::SeqCst);

            let probe_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
            let free_port = probe_sock.local_addr().unwrap().port();
            drop(probe_sock);

            let udp_url = CString::new(format!("udp://127.0.0.1:{}", free_port)).unwrap();
            let cbs = FerriteMediaCallbacks {
                user_ctx: ptr::null_mut(),
                on_video_format: None,
                on_video_sample: None,
                on_audio_format: None,
                on_audio_sample: None,
                on_fallback_required: None,
            };

            let udp_handle = ferrite_udp_session_start(udp_url.as_ptr(), 400.0, cbs);
            assert!(!udp_handle.is_null());

            // Send 4 valid 188-byte null MPEG-TS packets over UDP loopback
            let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
            let mut ts_dgram = [0xFFu8; 188 * 4];
            for i in 0..4 {
                ts_dgram[i * 188] = 0x47;
                ts_dgram[i * 188 + 1] = 0x1F;
                ts_dgram[i * 188 + 2] = 0xFF;
                ts_dgram[i * 188 + 3] = 0x10;
            }
            sender
                .send_to(&ts_dgram, format!("127.0.0.1:{}", free_port))
                .unwrap();

            // Wait briefly for worker thread to process datagram
            for _ in 0..25 {
                let st = ferrite_udp_session_stats(udp_handle);
                if st.ts_packets >= 4 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }

            let final_st = ferrite_udp_session_stats(udp_handle);
            assert_eq!(final_st.ts_packets, 4);
            assert_eq!(final_st.bytes_received, 188 * 4);
            ferrite_udp_session_stop(udp_handle);
        }
    }
}
