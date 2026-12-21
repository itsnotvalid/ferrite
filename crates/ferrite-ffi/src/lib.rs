// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

pub mod jni_bridge;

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
use ferrite_core::{build_xtream_api_urls, run_stdio_proxy, CatalogStore, McpServer};
use ferrite_media::{
    parse_hls_manifest, probe_stream, select_best_variant_with_hdr, AudioTrackInfo,
    ContainerFormat, EngineRoute, HdrPreference, HlsLiveTracker, HlsManifest, LiveRateController,
    PipelineEvent, TsMediaSession, UdpEndpoint, VideoFormat,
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
    store: Arc<Mutex<CatalogStore>>,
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

// MARK: - Native UDP / RTP Multicast & Unicast Socket Worker

#[no_mangle]
pub unsafe extern "C" fn ferrite_udp_session_start(
    udp_or_rtp_url: *const c_char,
    target_buffer_ms: f64,
    callbacks: FerriteMediaCallbacks,
) -> *mut FerriteUdpSessionHandle {
    catch_unwind(AssertUnwindSafe(|| {
        let url_str = opt_cstr(udp_or_rtp_url)?.to_string();
        let endpoint = UdpEndpoint::parse(&url_str).ok()?;
        let sock = endpoint.bind_socket().ok()?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let shared_stats = Arc::new(Mutex::new(FerriteDemuxStats::default()));
        let shared_tracks = Arc::new(Mutex::new((0usize, Vec::<AudioTrackInfo>::new())));
        let pending_track_select = Arc::new(Mutex::new(None::<usize>));

        let worker_stop = Arc::clone(&stop_flag);
        let worker_stats = Arc::clone(&shared_stats);
        let worker_tracks = Arc::clone(&shared_tracks);
        let worker_select = Arc::clone(&pending_track_select);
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
                    match sock.recv(&mut recv_buf) {
                        Ok(n) if n > 0 => {
                            let events = session.push_udp_datagram(&recv_buf[..n]);
                            unsafe {
                                dispatch_pipeline_events(&cbs, &events);
                            }
                            if let Ok(mut st) = worker_stats.lock() {
                                *st = snapshot_session_stats(&session);
                            }
                            if let Ok(mut tr) = worker_tracks.lock() {
                                tr.0 = session.selected_audio_track();
                                if tr.1.len() != session.audio_tracks().len() {
                                    tr.1 = session.audio_tracks().to_vec();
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
            HlsManifest::Master(variants) => {
                if let Some(best) =
                    select_best_variant_with_hdr(&variants, max_bandwidth_bps, hdr_pref)
                {
                    let mut out = String::from("{\"kind\":\"variant\",\"uri\":");
                    push_json_str(&mut out, &best.uri);
                    out.push_str(",\"bandwidth\":");
                    out.push_str(&best.bandwidth.to_string());
                    out.push_str(",\"videoRange\":");
                    push_json_str(&mut out, best.effective_video_range());
                    out.push('}');
                    into_c_string(out)
                } else {
                    into_c_string("{\"kind\":\"fallback\",\"reason\":\"empty_master\"}".to_string())
                }
            }
            HlsManifest::Media(media) => {
                if media.is_encrypted {
                    return into_c_string(
                        "{\"kind\":\"fallback\",\"reason\":\"encrypted_hls\"}".to_string(),
                    );
                }
                if media.has_fmp4_init_map {
                    return into_c_string(
                        "{\"kind\":\"fallback\",\"reason\":\"fmp4_hls\"}".to_string(),
                    );
                }

                let h = &mut *handle;
                h.tracker.ingest_playlist(&media);

                let mut out = String::from("{\"kind\":\"segments\",\"targetDuration\":");
                out.push_str(&format!("{:.3}", media.target_duration_secs));
                out.push_str(",\"isEndlist\":");
                out.push_str(if media.is_endlist { "true" } else { "false" });
                out.push_str(",\"segments\":[");
                let mut first = true;
                while let Some(seg) = h.tracker.pop_next_segment() {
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
                into_c_string(out)
            }
        }
    }))
    .unwrap_or_else(|_| json_error("panic_in_hls_ingest"))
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
        let server = McpServer::start_with_shared_store(shared, port, allow_lan).ok()?;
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
