// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Runtime-bound GStreamer 1.0 + `gstapp` hybrid hardware/software playback pipeline for Linux desktop:
// - Primary path: Rust `ferrite-media` (`TsMediaSession` / `HlsLiveTracker` / `UdpEndpoint` IPv4/IPv6 multicast)
//   demuxing into Annex-B H.264/HEVC/AV1 + broadcast audio + live CEA-608/Teletext/WebVTT subtitles
//   -> GStreamer `appsrc` -> VA-API / NVDEC / V4L2 hardware OR software `avdec_*` / `dav1ddec` -> `gtk4paintablesink`.
// - Supports M3U8 variant resolution discovery & max-height cap (`Auto` default), VOD timeline seeking & playback speed,
//   Incoming Codec & Playback Format local stream statistics (zero user telemetry), off-screen audio-only continuation,
//   `SmartRouter` multi-route probing & failover, and HTTP/SOCKS5 proxies.
// - Automatic fallback path: GStreamer `playbin3` / `playbin` (bound to `gtk4paintablesink` when available) and `libmpv`.

#![cfg(target_os = "linux")]

use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::io::ErrorKind;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ferrite_core::{NetworkPolicy, ProxyRoutingMode, SmartRouter, StreamRoute};
use ferrite_media::{
    list_hls_resolutions, pack_iec61937_burst, parse_hls_manifest, parse_hls_subtitle_renditions,
    probe_stream, requires_ffmpeg_fallback_for_path, resolve_relative_url,
    select_best_variant_with_options, AudioCodec, AudioTrackInfo, ContainerFormat, EngineRoute,
    HdrPreference, HlsLiveTracker, HlsManifest, IpFamilyPreference, MpvConfig, MpvRuntimeEngine,
    PipelineEvent, SubtitleCue, SubtitleFormat, SubtitleTrackInfo, TsMediaSession, UdpEndpoint,
    VideoCodec,
};

use crate::curl_net::{http_get_bytes_with_policy, http_stream_chunks_with_policy};
use crate::dl::SharedLib;

pub type GstElement = c_void;
pub type GstBuffer = c_void;
pub type GdkPaintable = c_void;

const GST_STATE_CHANGE_FAILURE: c_int = 0;
const GST_STATE_NULL: c_int = 1;
const GST_STATE_PAUSED: c_int = 3;
const GST_STATE_PLAYING: c_int = 4;

const GST_FORMAT_TIME: c_int = 3;
const GST_SEEK_FLAG_FLUSH: c_int = 1;
const GST_SEEK_FLAG_KEY_UNIT: c_int = 4;
const GST_SEEK_TYPE_NONE: c_int = 0;
const GST_SEEK_TYPE_SET: c_int = 1;

pub struct GstApi {
    _glib: SharedLib,
    _gobj: SharedLib,
    _gst: SharedLib,
    _gstapp: SharedLib,
    gst_init_check: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char, *mut *mut c_void) -> c_int,
    gst_element_factory_find: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    gst_element_factory_make:
        Option<unsafe extern "C" fn(*const c_char, *const c_char) -> *mut GstElement>,
    gst_parse_launch: unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> *mut GstElement,
    gst_bin_get_by_name: unsafe extern "C" fn(*mut GstElement, *const c_char) -> *mut GstElement,
    gst_element_set_state: unsafe extern "C" fn(*mut GstElement, c_int) -> c_int,
    gst_element_get_state: unsafe extern "C" fn(*mut GstElement, *mut c_int, *mut c_int, u64) -> c_int,
    gst_element_seek_simple: Option<unsafe extern "C" fn(*mut GstElement, c_int, c_int, i64) -> c_int>,
    gst_element_seek: Option<
        unsafe extern "C" fn(*mut GstElement, f64, c_int, c_int, c_int, i64, c_int, i64) -> c_int,
    >,
    gst_element_query_position: Option<unsafe extern "C" fn(*mut GstElement, c_int, *mut i64) -> c_int>,
    gst_element_query_duration: Option<unsafe extern "C" fn(*mut GstElement, c_int, *mut i64) -> c_int>,
    gst_object_unref: unsafe extern "C" fn(*mut c_void),
    gst_buffer_new_allocate: unsafe extern "C" fn(*mut c_void, usize, *mut c_void) -> *mut GstBuffer,
    gst_buffer_fill: unsafe extern "C" fn(*mut GstBuffer, usize, *const u8, usize) -> usize,
    gst_app_src_push_buffer: unsafe extern "C" fn(*mut GstElement, *mut GstBuffer) -> c_int,
    gst_app_src_end_of_stream: unsafe extern "C" fn(*mut GstElement) -> c_int,
    pub g_object_get_1: unsafe extern "C" fn(*mut c_void, *const c_char, ...),
    pub g_object_set_str: unsafe extern "C" fn(*mut c_void, *const c_char, ...),
    pub g_object_unref: unsafe extern "C" fn(*mut c_void),
    pub g_error_free: Option<unsafe extern "C" fn(*mut c_void)>,
}

static GST_API: OnceLock<Result<GstApi, String>> = OnceLock::new();

impl GstApi {
    pub fn get() -> Result<&'static Self, String> {
        GST_API
            .get_or_init(|| unsafe {
                let glib = SharedLib::open_any(&["libglib-2.0.so.0", "libglib-2.0.so"])?;
                let gobj = SharedLib::open_any(&["libgobject-2.0.so.0", "libgobject-2.0.so"])?;
                let gst = SharedLib::open_any(&["libgstreamer-1.0.so.0", "libgstreamer-1.0.so"])?;
                let gstapp = SharedLib::open_any(&["libgstapp-1.0.so.0", "libgstapp-1.0.so"])?;
                let g_error_free: Option<unsafe extern "C" fn(*mut c_void)> =
                    glib.sym("g_error_free").ok();

                let init_fn: unsafe extern "C" fn(
                    *mut c_int,
                    *mut *mut *mut c_char,
                    *mut *mut c_void,
                ) -> c_int = gst.sym("gst_init_check")?;
                let mut err: *mut c_void = ptr::null_mut();
                if init_fn(ptr::null_mut(), ptr::null_mut(), &mut err) == 0 {
                    if !err.is_null() {
                        if let Some(free_fn) = g_error_free {
                            free_fn(err);
                        }
                    }
                    return Err("gst_init_check returned false".to_string());
                }

                Ok(Self {
                    gst_init_check: init_fn,
                    gst_element_factory_find: gst.sym("gst_element_factory_find")?,
                    gst_element_factory_make: gst.sym("gst_element_factory_make").ok(),
                    gst_parse_launch: gst.sym("gst_parse_launch")?,
                    gst_bin_get_by_name: gst.sym("gst_bin_get_by_name")?,
                    gst_element_set_state: gst.sym("gst_element_set_state")?,
                    gst_element_get_state: gst.sym("gst_element_get_state")?,
                    gst_element_seek_simple: gst.sym("gst_element_seek_simple").ok(),
                    gst_element_seek: gst.sym("gst_element_seek").ok(),
                    gst_element_query_position: gst.sym("gst_element_query_position").ok(),
                    gst_element_query_duration: gst.sym("gst_element_query_duration").ok(),
                    gst_object_unref: gst.sym("gst_object_unref")?,
                    gst_buffer_new_allocate: gst.sym("gst_buffer_new_allocate")?,
                    gst_buffer_fill: gst.sym("gst_buffer_fill")?,
                    gst_app_src_push_buffer: gstapp.sym("gst_app_src_push_buffer")?,
                    gst_app_src_end_of_stream: gstapp.sym("gst_app_src_end_of_stream")?,
                    g_object_get_1: gobj.sym("g_object_get")?,
                    g_object_set_str: gobj.sym("g_object_set")?,
                    g_object_unref: gobj.sym("g_object_unref")?,
                    g_error_free,
                    _glib: glib,
                    _gobj: gobj,
                    _gst: gst,
                    _gstapp: gstapp,
                })
            })
            .as_ref()
            .map_err(|e| e.clone())
    }

    pub fn has_factory(&self, name: &str) -> bool {
        let Ok(cs) = CString::new(name) else {
            return false;
        };
        unsafe {
            let _ = self.gst_init_check;
            let f = (self.gst_element_factory_find)(cs.as_ptr());
            if !f.is_null() {
                (self.gst_object_unref)(f);
                true
            } else {
                false
            }
        }
    }

    pub fn select_best_video_decoder(&self, codec: VideoCodec) -> (&'static str, bool) {
        self.select_video_decoder_with_mode(codec, "auto")
            .unwrap_or(("decodebin", false))
    }

    pub fn select_video_decoder_with_mode(
        &self,
        codec: VideoCodec,
        decode_mode: &str,
    ) -> Option<(&'static str, bool)> {
        let hw_candidates: &[&str] = match codec {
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
        };

        let sw_decoder = match codec {
            VideoCodec::H264 => "avdec_h264",
            VideoCodec::Hevc => "avdec_h265",
            VideoCodec::Av1 => {
                if self.has_factory("dav1ddec") {
                    "dav1ddec"
                } else {
                    "av1dec"
                }
            }
        };

        if decode_mode.eq_ignore_ascii_case("software") {
            return Some((sw_decoder, false));
        }

        for &cand in hw_candidates {
            if self.has_factory(cand) {
                return Some((cand, true));
            }
        }

        if decode_mode.eq_ignore_ascii_case("hardware") {
            None
        } else {
            Some((sw_decoder, false))
        }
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
        if n == 0 || pos + n > avcc_hvcc.len() {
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

/// Purely local in-memory stream and decoder statistics for the on-screen Statistics overlay
/// (zero user data collection).
#[derive(Debug, Clone, Default)]
pub struct LinuxHudMetrics {
    pub engine_label: String,
    pub incoming_video_codec: String,
    pub incoming_audio_codec: String,
    pub incoming_codec: String,
    pub playback_format: String,
    pub video_summary: String,
    pub audio_summary: String,
    pub hdr_format: String,
    pub decode_badge: String,
    pub decoder_name: String,
    pub network_badge: String,
    pub active_subtitle: String,
    pub subtitle_track_index: Option<usize>,
    pub active_route_index: usize,
    pub audio_codec_name: String,
    pub audio_track_index: usize,
    pub fps: f64,
    pub bit_depth: u8,
    pub rate: f32,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub available_hls_heights: Vec<u32>,
    pub active_hls_max_height: u32,
    pub buffered_ms: f64,
    pub bitrate_mbps: f64,
    pub ts_packets: u64,
    pub cc_errors: u64,
    pub dropped_frames: u64,
    pub startup_ms: Option<u64>,
    pub status_banner: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LinuxSubtitleAppearance {
    pub color: String,
    pub style: String,
    pub font_family: String,
    pub bold: bool,
    pub scale: f32,
    pub bg_opacity: f32,
    pub position: String,
}

impl Default for LinuxSubtitleAppearance {
    fn default() -> Self {
        Self {
            color: "#FFFFFF".to_string(),
            style: "boxed".to_string(),
            font_family: "system".to_string(),
            bold: true,
            scale: 1.0,
            bg_opacity: 0.78,
            position: "bottom".to_string(),
        }
    }
}

struct ActiveGstGraph {
    pipeline: *mut GstElement,
    vsrc: *mut GstElement,
    asrc: *mut GstElement,
}

unsafe impl Send for ActiveGstGraph {}

impl ActiveGstGraph {
    unsafe fn teardown(&mut self, api: &GstApi) {
        if !self.vsrc.is_null() {
            let _ = (api.gst_app_src_end_of_stream)(self.vsrc);
            (api.gst_object_unref)(self.vsrc as *mut c_void);
            self.vsrc = ptr::null_mut();
        }
        if !self.asrc.is_null() {
            let _ = (api.gst_app_src_end_of_stream)(self.asrc);
            (api.gst_object_unref)(self.asrc as *mut c_void);
            self.asrc = ptr::null_mut();
        }
        if !self.pipeline.is_null() {
            (api.gst_element_set_state)(self.pipeline, GST_STATE_NULL);
            (api.gst_object_unref)(self.pipeline as *mut c_void);
            self.pipeline = ptr::null_mut();
        }
    }
}

pub struct LinuxHybridPlayer {
    stop_flag: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    offscreen_audio_only: Arc<AtomicBool>,
    subtitles_enabled: Arc<AtomicBool>,
    hdr_preference: Arc<Mutex<String>>,
    decode_mode: Arc<Mutex<String>>,
    hls_max_height: Arc<Mutex<u32>>,
    playback_speed: Arc<Mutex<f32>>,
    pending_seek_ms: Arc<Mutex<Option<u64>>>,
    pending_rel_seek_ms: Arc<Mutex<Option<i64>>>,
    engine_preference: Arc<Mutex<String>>,
    audio_output_mode: Arc<Mutex<String>>,
    upscaling_mode: Arc<Mutex<String>>,
    subtitle_delay_ms: Arc<Mutex<i32>>,
    subtitle_appearance: Arc<Mutex<LinuxSubtitleAppearance>>,
    network_policy: Arc<Mutex<NetworkPolicy>>,
    smart_router: SmartRouter,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    pending_subtitle_track: Arc<Mutex<Option<Option<usize>>>>,
    audio_tracks: Arc<Mutex<Vec<AudioTrackInfo>>>,
    subtitle_tracks: Arc<Mutex<Vec<SubtitleTrackInfo>>>,
    mpv_engine: Arc<Mutex<Option<MpvRuntimeEngine>>>,
    pub hud: Arc<Mutex<LinuxHudMetrics>>,
    pub pending_paintable: Arc<Mutex<Option<usize>>>,
    worker: Option<JoinHandle<()>>,
}

impl LinuxHybridPlayer {
    pub fn new() -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(false)),
            paused_flag: Arc::new(AtomicBool::new(false)),
            offscreen_audio_only: Arc::new(AtomicBool::new(false)),
            subtitles_enabled: Arc::new(AtomicBool::new(true)),
            hdr_preference: Arc::new(Mutex::new("auto".to_string())),
            decode_mode: Arc::new(Mutex::new("auto".to_string())),
            hls_max_height: Arc::new(Mutex::new(0)),
            playback_speed: Arc::new(Mutex::new(1.0)),
            pending_seek_ms: Arc::new(Mutex::new(None)),
            pending_rel_seek_ms: Arc::new(Mutex::new(None)),
            engine_preference: Arc::new(Mutex::new("auto".to_string())),
            audio_output_mode: Arc::new(Mutex::new("auto".to_string())),
            upscaling_mode: Arc::new(Mutex::new("off".to_string())),
            subtitle_delay_ms: Arc::new(Mutex::new(0)),
            subtitle_appearance: Arc::new(Mutex::new(LinuxSubtitleAppearance::default())),
            network_policy: Arc::new(Mutex::new(NetworkPolicy::default())),
            smart_router: SmartRouter::new(),
            pending_audio_track: Arc::new(Mutex::new(None)),
            pending_subtitle_track: Arc::new(Mutex::new(None)),
            audio_tracks: Arc::new(Mutex::new(Vec::new())),
            subtitle_tracks: Arc::new(Mutex::new(Vec::new())),
            mpv_engine: Arc::new(Mutex::new(None)),
            hud: Arc::new(Mutex::new(LinuxHudMetrics {
                engine_label: "IDLE".to_string(),
                rate: 1.0,
                ..Default::default()
            })),
            pending_paintable: Arc::new(Mutex::new(None)),
            worker: None,
        }
    }

    pub fn mpv_available() -> bool {
        MpvRuntimeEngine::is_library_available()
    }

    pub fn set_hls_max_height(&self, max_height: u32) {
        if let Ok(mut h) = self.hls_max_height.lock() {
            *h = max_height;
        }
        if let Ok(mut hud) = self.hud.lock() {
            hud.active_hls_max_height = max_height;
        }
    }

    pub fn hls_max_height(&self) -> u32 {
        self.hls_max_height.lock().map(|h| *h).unwrap_or(0)
    }

    pub fn set_playback_speed(&self, speed: f32) {
        let clamped = speed.clamp(0.25, 4.0);
        if let Ok(mut s) = self.playback_speed.lock() {
            *s = clamped;
        }
        if let Ok(guard) = self.mpv_engine.lock() {
            if let Some(mpv) = guard.as_ref() {
                let _ = mpv.set_property("speed", &format!("{:.2}", clamped));
            }
        }
        if let Ok(mut hud) = self.hud.lock() {
            hud.rate = if self.paused_flag.load(Ordering::Relaxed) {
                0.0
            } else {
                clamped
            };
        }
    }

    pub fn playback_speed(&self) -> f32 {
        self.playback_speed.lock().map(|s| *s).unwrap_or(1.0)
    }

    pub fn seek_to_ms(&self, target_ms: u64) {
        if let Ok(guard) = self.mpv_engine.lock() {
            if let Some(mpv) = guard.as_ref() {
                mpv.seek_seconds(target_ms as f64 / 1000.0);
                if let Ok(mut hud) = self.hud.lock() {
                    hud.position_ms = target_ms;
                }
                return;
            }
        }
        if let Ok(mut slot) = self.pending_seek_ms.lock() {
            *slot = Some(target_ms);
        }
    }

    pub fn seek_relative_ms(&self, delta_ms: i64) {
        if let Ok(guard) = self.mpv_engine.lock() {
            if let Some(mpv) = guard.as_ref() {
                let cur_secs = mpv
                    .get_property("time-pos")
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let target_secs = (cur_secs + (delta_ms as f64 / 1000.0)).max(0.0);
                mpv.seek_seconds(target_secs);
                if let Ok(mut hud) = self.hud.lock() {
                    hud.position_ms = (target_secs * 1000.0) as u64;
                }
                return;
            }
        }
        if let Ok(mut slot) = self.pending_rel_seek_ms.lock() {
            *slot = Some(delta_ms);
        }
    }

    pub fn set_engine_preference(&self, engine: &str) {
        if let Ok(mut e) = self.engine_preference.lock() {
            *e = engine.to_ascii_lowercase();
        }
    }

    pub fn engine_preference(&self) -> String {
        self.engine_preference
            .lock()
            .map(|e| e.clone())
            .unwrap_or_else(|_| "auto".to_string())
    }

    pub fn set_audio_output_mode(&self, mode: &str) {
        if let Ok(mut m) = self.audio_output_mode.lock() {
            *m = mode.to_ascii_lowercase();
        }
    }

    pub fn audio_output_mode(&self) -> String {
        self.audio_output_mode
            .lock()
            .map(|m| m.clone())
            .unwrap_or_else(|_| "auto".to_string())
    }

    pub fn set_upscaling_mode(&self, mode: &str) {
        if let Ok(mut m) = self.upscaling_mode.lock() {
            *m = mode.to_ascii_lowercase();
        }
    }

    pub fn upscaling_mode(&self) -> String {
        self.upscaling_mode
            .lock()
            .map(|m| m.clone())
            .unwrap_or_else(|_| "off".to_string())
    }

    pub fn set_hdr_preference(&self, code: &str) {
        if let Ok(mut pref) = self.hdr_preference.lock() {
            *pref = code.to_string();
        }
    }

    pub fn hdr_preference(&self) -> String {
        self.hdr_preference
            .lock()
            .map(|p| p.clone())
            .unwrap_or_else(|_| "auto".to_string())
    }

    pub fn set_decode_mode(&self, mode: &str) {
        if let Ok(mut m) = self.decode_mode.lock() {
            *m = mode.to_ascii_lowercase();
        }
    }

    pub fn decode_mode(&self) -> String {
        self.decode_mode
            .lock()
            .map(|m| m.clone())
            .unwrap_or_else(|_| "auto".to_string())
    }

    pub fn set_offscreen_audio_only(&self, offscreen: bool) {
        self.offscreen_audio_only.store(offscreen, Ordering::Relaxed);
    }

    pub fn is_offscreen_audio_only(&self) -> bool {
        self.offscreen_audio_only.load(Ordering::Relaxed)
    }

    pub fn set_subtitles_enabled(&self, enabled: bool) {
        self.subtitles_enabled.store(enabled, Ordering::Relaxed);
        if let Ok(mut slot) = self.pending_subtitle_track.lock() {
            *slot = Some(if enabled { Some(0) } else { None });
        }
        self.apply_mpv_subtitle_style_now();
        if !enabled {
            if let Ok(mut h) = self.hud.lock() {
                h.active_subtitle.clear();
                h.subtitle_track_index = None;
            }
        }
    }

    pub fn subtitles_enabled(&self) -> bool {
        self.subtitles_enabled.load(Ordering::Relaxed)
    }

    pub fn set_subtitle_delay_ms(&self, delay_ms: i32) {
        if let Ok(mut d) = self.subtitle_delay_ms.lock() {
            *d = delay_ms;
        }
        self.apply_mpv_subtitle_style_now();
    }

    pub fn subtitle_delay_ms(&self) -> i32 {
        self.subtitle_delay_ms.lock().map(|d| *d).unwrap_or(0)
    }

    pub fn set_subtitle_appearance(&self, appearance: LinuxSubtitleAppearance) {
        if let Ok(mut a) = self.subtitle_appearance.lock() {
            *a = appearance;
        }
        self.apply_mpv_subtitle_style_now();
    }

    fn apply_mpv_subtitle_style_now(&self) {
        if let Ok(guard) = self.mpv_engine.lock() {
            if let Some(mpv) = guard.as_ref() {
                let enabled = self.subtitles_enabled.load(Ordering::Relaxed);
                let delay = self.subtitle_delay_ms.lock().map(|d| *d as i64).unwrap_or(0);
                let style = self
                    .subtitle_appearance
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_default();
                mpv.apply_subtitle_style(
                    enabled,
                    &style.color,
                    &style.style,
                    &style.font_family,
                    style.bold,
                    style.scale,
                    style.bg_opacity,
                    &style.position,
                    delay,
                );
            }
        }
    }

    pub fn subtitle_tracks(&self) -> Vec<SubtitleTrackInfo> {
        self.subtitle_tracks
            .lock()
            .map(|t| t.clone())
            .unwrap_or_default()
    }

    pub fn select_subtitle_track(&self, index: Option<usize>) {
        self.subtitles_enabled
            .store(index.is_some(), Ordering::Relaxed);
        if let Ok(mut slot) = self.pending_subtitle_track.lock() {
            *slot = Some(index);
        }
        self.apply_mpv_subtitle_style_now();
        if let Ok(mut h) = self.hud.lock() {
            h.subtitle_track_index = index;
            if index.is_none() {
                h.active_subtitle.clear();
            }
        }
    }

    pub fn set_network_policy(&self, policy: NetworkPolicy) {
        if let Ok(mut p) = self.network_policy.lock() {
            *p = policy;
        }
    }

    pub fn network_policy(&self) -> NetworkPolicy {
        self.network_policy
            .lock()
            .map(|p| p.clone())
            .unwrap_or_default()
    }

    pub fn smart_router(&self) -> &SmartRouter {
        &self.smart_router
    }

    pub fn audio_tracks(&self) -> Vec<AudioTrackInfo> {
        self.audio_tracks
            .lock()
            .map(|t| t.clone())
            .unwrap_or_default()
    }

    pub fn select_audio_track(&self, index: usize) {
        if let Ok(mut slot) = self.pending_audio_track.lock() {
            *slot = Some(index);
        }
        if let Ok(mut h) = self.hud.lock() {
            h.audio_track_index = index;
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused_flag.store(paused, Ordering::Relaxed);
        if let Ok(guard) = self.mpv_engine.lock() {
            if let Some(mpv) = guard.as_ref() {
                mpv.set_paused(paused);
            }
        }
    }

    pub fn toggle_pause(&self) -> bool {
        let next = !self.paused_flag.load(Ordering::Relaxed);
        self.set_paused(next);
        next
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.mpv_engine.lock() {
            if let Some(mpv) = guard.take() {
                mpv.stop();
                drop(mpv);
            }
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        if let Ok(mut t) = self.audio_tracks.lock() {
            t.clear();
        }
        if let Ok(mut st) = self.subtitle_tracks.lock() {
            st.clear();
        }
        if let Ok(mut s) = self.pending_seek_ms.lock() {
            *s = None;
        }
        if let Ok(mut rs) = self.pending_rel_seek_ms.lock() {
            *rs = None;
        }
        if let Ok(mut h) = self.hud.lock() {
            h.engine_label = "IDLE".to_string();
            h.incoming_video_codec.clear();
            h.incoming_audio_codec.clear();
            h.incoming_codec.clear();
            h.playback_format.clear();
            h.hdr_format.clear();
            h.active_subtitle.clear();
            h.audio_codec_name.clear();
            h.audio_track_index = 0;
            h.position_ms = 0;
            h.duration_ms = 0;
            h.available_hls_heights.clear();
        }
    }

    pub fn play(
        &mut self,
        url: String,
        user_agent: Option<String>,
        referer: Option<String>,
    ) {
        self.play_routes(
            vec![StreamRoute {
                url,
                label: None,
                user_agent,
                referer,
            }],
            0,
            false,
        );
    }

    pub fn play_routes(
        &mut self,
        routes: Vec<StreamRoute>,
        preferred_idx: usize,
        allow_smart_probe: bool,
    ) {
        if routes.is_empty() {
            return;
        }
        self.stop();
        self.stop_flag = Arc::new(AtomicBool::new(false));
        self.paused_flag.store(false, Ordering::Relaxed);
        if let Ok(mut slot) = self.pending_audio_track.lock() {
            *slot = None;
        }
        if let Ok(mut slot) = self.pending_subtitle_track.lock() {
            *slot = Some(if self.subtitles_enabled() {
                Some(0)
            } else {
                None
            });
        }

        let stop = Arc::clone(&self.stop_flag);
        let paused = Arc::clone(&self.paused_flag);
        let offscreen = Arc::clone(&self.offscreen_audio_only);
        let subs_enabled = Arc::clone(&self.subtitles_enabled);
        let hdr_pref = Arc::clone(&self.hdr_preference);
        let dec_mode = Arc::clone(&self.decode_mode);
        let hls_max_h = Arc::clone(&self.hls_max_height);
        let play_speed = Arc::clone(&self.playback_speed);
        let seek_ms_slot = Arc::clone(&self.pending_seek_ms);
        let rel_seek_slot = Arc::clone(&self.pending_rel_seek_ms);
        let engine_pref = Arc::clone(&self.engine_preference);
        let audio_out = Arc::clone(&self.audio_output_mode);
        let upscaling = Arc::clone(&self.upscaling_mode);
        let sub_delay = Arc::clone(&self.subtitle_delay_ms);
        let sub_appearance = Arc::clone(&self.subtitle_appearance);
        let net_policy = Arc::clone(&self.network_policy);
        let router = self.smart_router.clone();
        let pending_track = Arc::clone(&self.pending_audio_track);
        let pending_sub = Arc::clone(&self.pending_subtitle_track);
        let tracks_out = Arc::clone(&self.audio_tracks);
        let sub_tracks_out = Arc::clone(&self.subtitle_tracks);
        let mpv_slot = Arc::clone(&self.mpv_engine);
        let hud = Arc::clone(&self.hud);
        let paintable_slot = Arc::clone(&self.pending_paintable);

        self.worker = thread::Builder::new()
            .name("ferrite-linux-gst".to_string())
            .spawn(move || {
                run_gst_hybrid_worker(
                    routes,
                    preferred_idx,
                    allow_smart_probe,
                    stop,
                    paused,
                    offscreen,
                    subs_enabled,
                    hdr_pref,
                    dec_mode,
                    hls_max_h,
                    play_speed,
                    seek_ms_slot,
                    rel_seek_slot,
                    engine_pref,
                    audio_out,
                    upscaling,
                    sub_delay,
                    sub_appearance,
                    net_policy,
                    router,
                    pending_track,
                    pending_sub,
                    tracks_out,
                    sub_tracks_out,
                    mpv_slot,
                    hud,
                    paintable_slot,
                );
            })
            .ok();
    }
}

impl Drop for LinuxHybridPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// ABI-stable GStreamer 1.x `GstBuffer` header prefix (`GstMiniObject` + `pool` + `pts`/`dts`/`duration`).
#[repr(C)]
struct GstBufferHeader {
    gtype: usize,
    refcount: c_int,
    lockstate: c_int,
    flags: c_uint,
    copy_fn: *mut c_void,
    dispose_fn: *mut c_void,
    free_fn: *mut c_void,
    priv_uint: c_uint,
    priv_pointer: *mut c_void,
    pool: *mut c_void,
    pts: u64,
    dts: u64,
    duration: u64,
}

const GST_CLOCK_TIME_NONE: u64 = u64::MAX;

#[inline]
fn pts_90k_to_gst_ns(pts_90k: i64, base_pts_90k: i64) -> u64 {
    let rel = pts_90k.saturating_sub(base_pts_90k).max(0) as u128;
    ((rel * 1_000_000_000) / 90_000) as u64
}

unsafe fn push_slice_to_appsrc(
    api: &GstApi,
    appsrc: *mut GstElement,
    bytes: &[u8],
    pts_ns: Option<u64>,
    dts_ns: Option<u64>,
) {
    if appsrc.is_null() || bytes.is_empty() {
        return;
    }
    let buf = (api.gst_buffer_new_allocate)(ptr::null_mut(), bytes.len(), ptr::null_mut());
    if !buf.is_null() {
        (api.gst_buffer_fill)(buf, 0, bytes.as_ptr(), bytes.len());
        if let Some(pts) = pts_ns {
            let hdr = buf as *mut GstBufferHeader;
            if (*hdr).pts == GST_CLOCK_TIME_NONE
                && (*hdr).dts == GST_CLOCK_TIME_NONE
                && (*hdr).duration == GST_CLOCK_TIME_NONE
            {
                (*hdr).pts = pts;
                if let Some(dts) = dts_ns {
                    (*hdr).dts = dts;
                }
            }
        }
        let _ = (api.gst_app_src_push_buffer)(appsrc, buf);
    }
}

/// Binds a `gtk4paintablesink` to a GStreamer `playbin3` / `playbin` element when available
/// so local/VOD files render inline inside the `Video` tab `GtkPicture`.
unsafe fn attach_gtk4_sink_to_playbin(
    api: &GstApi,
    playbin: *mut GstElement,
    paintable_slot: &Mutex<Option<usize>>,
) {
    if !api.has_factory("gtk4paintablesink") {
        return;
    }
    let Some(make_fn) = api.gst_element_factory_make else {
        return;
    };
    let factory_c = CString::new("gtk4paintablesink").unwrap();
    let name_c = CString::new("pbsink").unwrap();
    let sink_el = make_fn(factory_c.as_ptr(), name_c.as_ptr());
    if sink_el.is_null() {
        return;
    }
    let prop_c = CString::new("paintable").unwrap();
    let mut paintable_ptr: *mut c_void = ptr::null_mut();
    (api.g_object_get_1)(
        sink_el as *mut c_void,
        prop_c.as_ptr(),
        &mut paintable_ptr,
        ptr::null::<c_void>(),
    );
    if !paintable_ptr.is_null() {
        let old = paintable_slot
            .lock()
            .ok()
            .and_then(|mut slot| slot.replace(paintable_ptr as usize));
        if let Some(old_ptr) = old {
            (api.g_object_unref)(old_ptr as *mut c_void);
        }
    }
    let vsink_prop = CString::new("video-sink").unwrap();
    (api.g_object_set_str)(
        playbin as *mut c_void,
        vsink_prop.as_ptr(),
        sink_el,
        ptr::null::<c_void>(),
    );
}

/// Pre-resolves an M3U8 master manifest when `hls_max_height > 0` or to populate discovered variant heights
/// before handing off to `libmpv` or `playbin3`.
fn pre_resolve_hls_master_for_native_engine(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    policy: &NetworkPolicy,
    router: &SmartRouter,
    hdr_pref_code: &str,
    max_height: u32,
    hud_arc: &Mutex<LinuxHudMetrics>,
) -> String {
    let lower = url.to_ascii_lowercase();
    if is_local_media_uri(url) || (!lower.contains(".m3u8") && !lower.contains(".m3u")) {
        return url.to_string();
    }
    let Ok(bytes) = http_get_bytes_with_policy(url, user_agent, referer, 8_000, policy, Some(router))
    else {
        return url.to_string();
    };
    let text = String::from_utf8_lossy(&bytes);
    if let HlsManifest::Master(vars) = parse_hls_manifest(url, &text) {
        let heights: Vec<u32> = list_hls_resolutions(&vars).into_iter().map(|o| o.height).collect();
        if let Ok(mut h) = hud_arc.lock() {
            h.available_hls_heights = heights;
            h.active_hls_max_height = max_height;
        }
        if max_height > 0 {
            if let Some(best) = select_best_variant_with_options(
                &vars,
                0,
                max_height,
                HdrPreference::from_code(hdr_pref_code),
            ) {
                if !best.has_external_audio {
                    return best.uri.clone();
                }
            }
        }
    }
    url.to_string()
}

unsafe fn build_rust_appsrc_graph(
    api: &GstApi,
    v_codec: VideoCodec,
    decode_mode: &str,
    a_codec: Option<AudioCodec>,
    passthrough_audio: bool,
    lpcm_rate: u32,
    lpcm_channels: u8,
    paintable_slot: &Mutex<Option<usize>>,
) -> Result<(ActiveGstGraph, String, String, bool), String> {
    let parser = match v_codec {
        VideoCodec::H264 => "h264parse",
        VideoCodec::Hevc => "h265parse",
        VideoCodec::Av1 => "av1parse",
    };
    let Some((dec_elem, is_hw)) = api.select_video_decoder_with_mode(v_codec, decode_mode) else {
        return Err("no_hw_vaapi_nvdec_decoder".to_string());
    };
    let use_gtk4_sink = api.has_factory("gtk4paintablesink");
    let vsink = if use_gtk4_sink {
        "gtk4paintablesink name=vsink"
    } else {
        "autovideosink name=vsink sync=true"
    };

    let asrc_head =
        " appsrc name=asrc is-live=false do-timestamp=false block=false max-bytes=4194304 format=time ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=8000000000";
    let audio_branch: String = match a_codec {
        Some(ac) if passthrough_audio && ac.supports_iec61937_passthrough() => {
            format!(
                " appsrc name=asrc is-live=false do-timestamp=false block=false max-bytes=4194304 format=time caps=\"audio/x-iec958\" ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=8000000000 ! autoaudiosink"
            )
        }
        Some(AudioCodec::Ac4) => String::new(),
        Some(AudioCodec::AacLc)
        | Some(AudioCodec::HeAacV1)
        | Some(AudioCodec::HeAacV2)
        | Some(AudioCodec::AacLatm) => {
            format!(
                "{} ! aacparse ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                asrc_head
            )
        }
        Some(AudioCodec::Ac3) | Some(AudioCodec::Eac3) | Some(AudioCodec::Eac3Atmos) => {
            format!(
                "{} ! ac3parse ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                asrc_head
            )
        }
        Some(AudioCodec::Mp2) | Some(AudioCodec::Mp3) => {
            format!(
                "{} ! mpegaudioparse ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                asrc_head
            )
        }
        Some(AudioCodec::Dts) | Some(AudioCodec::DtsHd) => {
            if api.has_factory("dcaparse") {
                format!(
                    "{} ! dcaparse ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                    asrc_head
                )
            } else {
                format!(
                    "{} ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                    asrc_head
                )
            }
        }
        Some(AudioCodec::Flac) => {
            if api.has_factory("flacparse") {
                format!(
                    "{} ! flacparse ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                    asrc_head
                )
            } else {
                format!(
                    "{} ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                    asrc_head
                )
            }
        }
        Some(AudioCodec::Opus) => {
            let sr = lpcm_rate.max(48_000);
            let ch = lpcm_channels.max(2);
            format!(
                " appsrc name=asrc is-live=false do-timestamp=false block=false max-bytes=4194304 format=time caps=\"audio/x-opus,channel-mapping-family=(int)0,rate=(int){},channels=(int){}\" ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=8000000000 ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                sr, ch
            )
        }
        Some(AudioCodec::Lpcm) => {
            let sr = lpcm_rate.max(8_000);
            let ch = lpcm_channels.max(1);
            format!(
                " appsrc name=asrc is-live=false do-timestamp=false block=false max-bytes=4194304 format=time caps=\"audio/x-raw,format=(string)S16LE,layout=(string)interleaved,rate=(int){},channels=(int){}\" ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=8000000000 ! audioconvert ! audioresample ! autoaudiosink",
                sr, ch
            )
        }
        Some(AudioCodec::TrueHd) => {
            format!(
                "{} ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                asrc_head
            )
        }
        None => String::new(),
    };

    let launch_desc = format!(
        "appsrc name=vsrc is-live=false do-timestamp=false block=false max-bytes=16777216 format=time ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=8000000000 ! {} ! {} ! videoconvert ! {}{}",
        parser, dec_elem, vsink, audio_branch
    );
    let launch_c = CString::new(launch_desc).unwrap();
    let mut err: *mut c_void = ptr::null_mut();
    let pipeline = (api.gst_parse_launch)(launch_c.as_ptr(), &mut err);
    if !err.is_null() {
        if let Some(free_fn) = api.g_error_free {
            free_fn(err);
        }
    }
    if pipeline.is_null() {
        return Err("gst_parse_launch failed for appsrc pipeline".to_string());
    }

    let vsrc_c = CString::new("vsrc").unwrap();
    let vsrc = (api.gst_bin_get_by_name)(pipeline, vsrc_c.as_ptr());

    let asrc = if !audio_branch.is_empty() {
        let asrc_c = CString::new("asrc").unwrap();
        (api.gst_bin_get_by_name)(pipeline, asrc_c.as_ptr())
    } else {
        ptr::null_mut()
    };

    if use_gtk4_sink {
        let vsink_c = CString::new("vsink").unwrap();
        let sink_el = (api.gst_bin_get_by_name)(pipeline, vsink_c.as_ptr());
        if !sink_el.is_null() {
            let prop_c = CString::new("paintable").unwrap();
            let mut paintable_ptr: *mut c_void = ptr::null_mut();
            (api.g_object_get_1)(
                sink_el as *mut c_void,
                prop_c.as_ptr(),
                &mut paintable_ptr,
                ptr::null::<c_void>(),
            );
            if !paintable_ptr.is_null() {
                let old = paintable_slot
                    .lock()
                    .ok()
                    .and_then(|mut slot| slot.replace(paintable_ptr as usize));
                if let Some(old_ptr) = old {
                    (api.g_object_unref)(old_ptr as *mut c_void);
                }
            }
            (api.gst_object_unref)(sink_el as *mut c_void);
        }
    }

    (api.gst_element_set_state)(pipeline, GST_STATE_PLAYING);
    let engine_badge = if is_hw {
        format!("RUST + {} (VA-API/HW)", dec_elem.to_uppercase())
    } else {
        format!("RUST + {} (SW)", dec_elem.to_uppercase())
    };

    Ok((
        ActiveGstGraph {
            pipeline,
            vsrc,
            asrc,
        },
        engine_badge,
        dec_elem.to_string(),
        is_hw,
    ))
}

unsafe fn drive_playbin_loop(
    api: &GstApi,
    pb: *mut GstElement,
    bin_name: &str,
    is_local_file: bool,
    start_time: Instant,
    stop: &AtomicBool,
    paused: &AtomicBool,
    play_speed_arc: &Mutex<f32>,
    seek_ms_slot: &Mutex<Option<u64>>,
    rel_seek_slot: &Mutex<Option<i64>>,
    hud_arc: &Mutex<LinuxHudMetrics>,
) -> bool {
    let mut confirmed_playing = false;
    let mut was_paused = false;
    let mut applied_speed: f32 = 1.0;

    while !stop.load(Ordering::Relaxed) {
        let now_p = paused.load(Ordering::Relaxed);
        if now_p != was_paused {
            was_paused = now_p;
            (api.gst_element_set_state)(
                pb,
                if now_p { GST_STATE_PAUSED } else { GST_STATE_PLAYING },
            );
        }

        // Poll current playback position & duration from GStreamer
        let mut pos_ns: i64 = -1;
        let mut dur_ns: i64 = -1;
        if let Some(q_pos) = api.gst_element_query_position {
            let _ = q_pos(pb, GST_FORMAT_TIME, &mut pos_ns);
        }
        if let Some(q_dur) = api.gst_element_query_duration {
            let _ = q_dur(pb, GST_FORMAT_TIME, &mut dur_ns);
        }
        let cur_pos_ms = if pos_ns > 0 {
            (pos_ns / 1_000_000) as u64
        } else {
            0
        };
        let cur_dur_ms = if dur_ns > 0 {
            (dur_ns / 1_000_000) as u64
        } else {
            0
        };

        // Drain absolute or relative seek requests
        let mut target_seek_ms: Option<u64> = seek_ms_slot.lock().ok().and_then(|mut s| s.take());
        if let Some(delta_ms) = rel_seek_slot.lock().ok().and_then(|mut rs| rs.take()) {
            let base = cur_pos_ms as i64;
            let unclamped = (base + delta_ms).max(0) as u64;
            target_seek_ms = Some(if cur_dur_ms > 0 {
                unclamped.min(cur_dur_ms)
            } else {
                unclamped
            });
        }

        let desired_speed = play_speed_arc
            .lock()
            .map(|s| *s)
            .unwrap_or(1.0)
            .clamp(0.25, 4.0);
        let speed_changed = (desired_speed - applied_speed).abs() > 0.01;

        if confirmed_playing && (target_seek_ms.is_some() || speed_changed) {
            let seek_ns = (target_seek_ms.unwrap_or(cur_pos_ms) as i64).saturating_mul(1_000_000);
            if let Some(seek_fn) = api.gst_element_seek {
                let _ = seek_fn(
                    pb,
                    desired_speed as f64,
                    GST_FORMAT_TIME,
                    GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_KEY_UNIT,
                    GST_SEEK_TYPE_SET,
                    seek_ns,
                    GST_SEEK_TYPE_NONE,
                    -1,
                );
                applied_speed = desired_speed;
            } else if let (Some(simple_fn), Some(_)) = (api.gst_element_seek_simple, target_seek_ms)
            {
                let _ = simple_fn(
                    pb,
                    GST_FORMAT_TIME,
                    GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_KEY_UNIT,
                    seek_ns,
                );
            }
        }

        if let Ok(mut h) = hud_arc.lock() {
            h.position_ms = target_seek_ms.unwrap_or(cur_pos_ms);
            h.duration_ms = cur_dur_ms;
            h.rate = if now_p { 0.0 } else { desired_speed };
        }

        if !confirmed_playing {
            let mut cur_state: c_int = 0;
            let mut pending_state: c_int = 0;
            let rc = (api.gst_element_get_state)(pb, &mut cur_state, &mut pending_state, 150_000_000);
            if rc == GST_STATE_CHANGE_FAILURE {
                if let Ok(mut h) = hud_arc.lock() {
                    h.status_banner = Some(format!("GStreamer {} playback error", bin_name));
                }
                return false;
            }
            if cur_state == GST_STATE_PLAYING {
                confirmed_playing = true;
                if let Ok(mut h) = hud_arc.lock() {
                    h.video_summary = if is_local_file {
                        "Local Media Playback".to_string()
                    } else {
                        "GStreamer Adaptive Playback".to_string()
                    };
                    if h.incoming_codec.is_empty() {
                        h.incoming_codec = format!("GStreamer {} Demux", bin_name);
                    }
                    if h.playback_format.is_empty() {
                        h.playback_format =
                            "GTK4 Paintable Surface · PipeWire/PulseAudio PCM".to_string();
                    }
                    h.startup_ms = Some(start_time.elapsed().as_millis() as u64);
                }
            } else if start_time.elapsed() > Duration::from_secs(15) {
                if let Ok(mut h) = hud_arc.lock() {
                    h.status_banner = Some(format!("GStreamer {} startup timed out", bin_name));
                }
                return false;
            }
        } else {
            thread::sleep(Duration::from_millis(100));
        }
    }
    confirmed_playing
}

#[allow(clippy::too_many_arguments)]
fn run_gst_hybrid_worker(
    routes: Vec<StreamRoute>,
    preferred_idx: usize,
    allow_smart_probe: bool,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    offscreen: Arc<AtomicBool>,
    subs_enabled: Arc<AtomicBool>,
    hdr_pref_arc: Arc<Mutex<String>>,
    decode_mode_arc: Arc<Mutex<String>>,
    hls_max_h_arc: Arc<Mutex<u32>>,
    play_speed_arc: Arc<Mutex<f32>>,
    seek_ms_slot: Arc<Mutex<Option<u64>>>,
    rel_seek_slot: Arc<Mutex<Option<i64>>>,
    engine_pref_arc: Arc<Mutex<String>>,
    audio_out_arc: Arc<Mutex<String>>,
    upscaling_arc: Arc<Mutex<String>>,
    sub_delay_arc: Arc<Mutex<i32>>,
    sub_appearance_arc: Arc<Mutex<LinuxSubtitleAppearance>>,
    net_policy_arc: Arc<Mutex<NetworkPolicy>>,
    router: SmartRouter,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    pending_subtitle_track: Arc<Mutex<Option<Option<usize>>>>,
    audio_tracks_out: Arc<Mutex<Vec<AudioTrackInfo>>>,
    subtitle_tracks_out: Arc<Mutex<Vec<SubtitleTrackInfo>>>,
    mpv_slot: Arc<Mutex<Option<MpvRuntimeEngine>>>,
    hud_arc: Arc<Mutex<LinuxHudMetrics>>,
    paintable_slot: Arc<Mutex<Option<usize>>>,
) {
    let policy = net_policy_arc
        .lock()
        .map(|p| p.clone())
        .unwrap_or_default();

    let engine_pref = engine_pref_arc
        .lock()
        .map(|e| e.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let decode_mode = decode_mode_arc
        .lock()
        .map(|m| m.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let hdr_pref_init = hdr_pref_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let max_hls_height = hls_max_h_arc.lock().map(|h| *h).unwrap_or(0);
    let audio_out = audio_out_arc
        .lock()
        .map(|m| m.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let upscaling = upscaling_arc
        .lock()
        .map(|m| m.clone())
        .unwrap_or_else(|_| "off".to_string());

    let primary_route = &routes[preferred_idx.min(routes.len().saturating_sub(1))];
    let mpv_blocked = linux_mpv_blocked_reason(
        &primary_route.url,
        primary_route.referer.as_deref(),
        &policy,
    );
    let use_mpv = (engine_pref == "mpv"
        || (engine_pref == "auto" && requires_ffmpeg_fallback_for_path(&primary_route.url)))
        && mpv_blocked.is_none()
        && MpvRuntimeEngine::is_library_available();

    if engine_pref == "mpv" && mpv_blocked.is_some() {
        if let Ok(mut h) = hud_arc.lock() {
            h.status_banner = Some(format!(
                "libmpv skipped ({}); using Rust + GStreamer to honor transport policy",
                mpv_blocked.unwrap_or("transport policy")
            ));
        }
    }

    if use_mpv {
        let active_route = primary_route;
        let resolved_url = pre_resolve_hls_master_for_native_engine(
            &active_route.url,
            active_route.user_agent.as_deref(),
            active_route.referer.as_deref(),
            &policy,
            &router,
            &hdr_pref_init,
            max_hls_height,
            &hud_arc,
        );
        let mpv_start = Instant::now();
        let cfg = MpvConfig {
            hwdec: decode_mode != "software",
            passthrough_audio: audio_out == "passthrough",
            upscaling_mode: upscaling.clone(),
            window_id: None,
            user_agent: active_route.user_agent.clone(),
            proxy_url: policy
                .effective_proxy_for_url(&resolved_url, Some(&router))
                .map(|p| p.to_url_string()),
        };
        if let Ok(mpv) = MpvRuntimeEngine::new(&cfg) {
            let init_spd = play_speed_arc.lock().map(|s| *s).unwrap_or(1.0);
            let _ = mpv.set_property("speed", &format!("{:.2}", init_spd));
            if mpv.load_file(&resolved_url).is_ok() {
                let sub_style = sub_appearance_arc
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_default();
                let sub_delay = sub_delay_arc.lock().map(|d| *d as i64).unwrap_or(0);
                mpv.apply_subtitle_style(
                    subs_enabled.load(Ordering::Relaxed),
                    &sub_style.color,
                    &sub_style.style,
                    &sub_style.font_family,
                    sub_style.bold,
                    sub_style.scale,
                    sub_style.bg_opacity,
                    &sub_style.position,
                    sub_delay,
                );
                if let Ok(mut slot) = mpv_slot.lock() {
                    *slot = Some(mpv);
                }
                if let Ok(mut h) = hud_arc.lock() {
                    h.engine_label = if cfg.passthrough_audio {
                        "LIBMPV + FFMPEG (HDMI PASSTHROUGH)".to_string()
                    } else {
                        "LIBMPV + FFMPEG (5.1/7.1 BED)".to_string()
                    };
                    h.video_summary = "Opening stream in libmpv…".to_string();
                    h.audio_summary = audio_out.to_uppercase();
                    h.decode_badge = if cfg.hwdec { "HW".to_string() } else { "SW".to_string() };
                    h.decoder_name = if cfg.hwdec {
                        "libmpv HW (VA-API/NVDEC)".to_string()
                    } else {
                        "libmpv SW (FFmpeg)".to_string()
                    };
                    h.network_badge = format!(
                        "{} · R#{}",
                        policy.ip_stack.as_code().to_uppercase(),
                        preferred_idx + 1
                    );
                    h.active_hls_max_height = max_hls_height;
                    h.startup_ms = None;
                    h.status_banner = None;
                }
                let mut started_playback = false;
                let mut prev_pos: Option<f64> = None;
                let mut last_stats_tick = Instant::now();
                while !stop.load(Ordering::Relaxed) {
                    let (pos, dur, eof, idle, snap_opt) = if let Ok(slot) = mpv_slot.lock() {
                        if let Some(m) = slot.as_ref() {
                            let pos = m
                                .get_property("time-pos")
                                .and_then(|s| s.parse::<f64>().ok())
                                .filter(|v| v.is_finite() && *v >= 0.0);
                            let dur = m
                                .get_property("duration")
                                .and_then(|s| s.parse::<f64>().ok())
                                .filter(|v| v.is_finite() && *v > 0.0);
                            let eof = m.get_property("eof-reached").as_deref() == Some("yes");
                            let idle = m.get_property("idle-active").as_deref() == Some("yes");
                            let snap = if started_playback
                                && last_stats_tick.elapsed() >= Duration::from_millis(450)
                            {
                                Some(m.read_telemetry())
                            } else {
                                None
                            };
                            (pos, dur, eof, idle, snap)
                        } else {
                            (None, None, true, true, None)
                        }
                    } else {
                        (None, None, false, false, None)
                    };

                    if let Some(p) = pos {
                        let advanced = prev_pos.map_or(p > 0.0, |old| p > old);
                        prev_pos = Some(p);
                        if let Ok(mut h) = hud_arc.lock() {
                            h.position_ms = (p * 1000.0) as u64;
                            if let Some(d) = dur {
                                h.duration_ms = (d * 1000.0) as u64;
                            }
                        }
                        if advanced && !started_playback {
                            started_playback = true;
                            let init_snap = mpv_slot
                                .lock()
                                .ok()
                                .and_then(|s| s.as_ref().map(|m| m.read_telemetry()));
                            if let Ok(mut h) = hud_arc.lock() {
                                h.startup_ms = Some(mpv_start.elapsed().as_millis() as u64);
                                if let Some(ref snap) = init_snap {
                                    apply_mpv_stats_to_linux_hud(
                                        &mut h,
                                        snap,
                                        &audio_out,
                                        subs_enabled.load(Ordering::Relaxed),
                                    );
                                } else {
                                    h.video_summary = "libmpv / FFmpeg universal decoder".to_string();
                                }
                                h.status_banner = None;
                            }
                            last_stats_tick = Instant::now();
                        }
                    }

                    if let Some(snap) = snap_opt {
                        last_stats_tick = Instant::now();
                        let cur_spd = play_speed_arc.lock().map(|s| *s).unwrap_or(1.0);
                        if let Ok(mut h) = hud_arc.lock() {
                            h.rate = if paused.load(Ordering::Relaxed) {
                                0.0
                            } else {
                                cur_spd
                            };
                            apply_mpv_stats_to_linux_hud(
                                &mut h,
                                &snap,
                                &audio_out,
                                subs_enabled.load(Ordering::Relaxed),
                            );
                        }
                    }

                    if eof || (started_playback && idle) {
                        break;
                    }
                    if !started_playback && mpv_start.elapsed() > Duration::from_secs(15) {
                        if let Ok(mut h) = hud_arc.lock() {
                            h.status_banner = Some(
                                "libmpv timed out waiting for playback; falling back to Rust + GStreamer"
                                    .to_string(),
                            );
                        }
                        break;
                    }
                    thread::sleep(Duration::from_millis(120));
                }
                if let Ok(mut slot) = mpv_slot.lock() {
                    if let Some(m) = slot.take() {
                        m.stop();
                    }
                }
                if started_playback || stop.load(Ordering::Relaxed) {
                    return;
                }
            }
        }
    }

    let Ok(api) = GstApi::get() else {
        if let Ok(mut h) = hud_arc.lock() {
            h.status_banner = Some("GStreamer 1.0 runtime libraries not found".to_string());
        }
        return;
    };

    let mut cur_route_idx = preferred_idx.min(routes.len().saturating_sub(1));
    let mut via_proxy = policy.proxy_mode == ProxyRoutingMode::All && policy.proxy.is_some();

    if allow_smart_probe
        && policy.smart_routing
        && (routes.len() > 1
            || (policy.proxy_mode == ProxyRoutingMode::Smart && policy.proxy.is_some()))
    {
        if let Some(sel) = router.select_and_probe_route(&routes, cur_route_idx, &policy, 750) {
            cur_route_idx = sel.selected_index.min(routes.len().saturating_sub(1));
            via_proxy = sel.via_proxy;
        }
    }

    let mut tried_indices = HashSet::new();

    while !stop.load(Ordering::Relaxed) {
        tried_indices.insert(cur_route_idx);
        let active_route = &routes[cur_route_idx];
        let url = active_route.url.clone();
        let user_agent = active_route.user_agent.clone();
        let referer = active_route.referer.clone();

        let net_badge = if via_proxy || policy.effective_proxy_for_url(&url, Some(&router)).is_some()
        {
            format!(
                "{} · PROXY · R#{}",
                policy.ip_stack.as_code().to_uppercase(),
                cur_route_idx + 1
            )
        } else {
            format!(
                "{} · DIRECT · R#{}",
                policy.ip_stack.as_code().to_uppercase(),
                cur_route_idx + 1
            )
        };

        let ok = run_single_route_attempt(
            api,
            &url,
            user_agent.as_deref(),
            referer.as_deref(),
            cur_route_idx,
            &net_badge,
            &policy,
            &router,
            &stop,
            &paused,
            &offscreen,
            &subs_enabled,
            &hdr_pref_arc,
            &decode_mode_arc,
            &hls_max_h_arc,
            &play_speed_arc,
            &seek_ms_slot,
            &rel_seek_slot,
            &engine_pref_arc,
            &audio_out,
            &sub_delay_arc,
            &pending_audio_track,
            &pending_subtitle_track,
            &audio_tracks_out,
            &subtitle_tracks_out,
            &hud_arc,
            &paintable_slot,
        );

        if ok || stop.load(Ordering::Relaxed) || routes.len() <= 1 {
            break;
        }

        let next_opt = router
            .next_failover_route(&routes, cur_route_idx)
            .filter(|idx| !tried_indices.contains(idx))
            .or_else(|| (0..routes.len()).find(|idx| !tried_indices.contains(idx)));

        if let Some(next_idx) = next_opt {
            cur_route_idx = next_idx;
            continue;
        } else {
            break;
        }
    }
}

pub(crate) fn is_local_media_uri(url: &str) -> bool {
    url.starts_with("file://") || url.starts_with('/')
}

pub(crate) fn linux_mpv_blocked_reason(
    url: &str,
    referer: Option<&str>,
    policy: &NetworkPolicy,
) -> Option<&'static str> {
    if is_local_media_uri(url) {
        return None;
    }
    if referer.map_or(false, |r| !r.trim().is_empty()) {
        return Some("custom Referer header");
    }
    if policy.ip_stack != ferrite_core::IpStackMode::Auto {
        return Some("strict IPv4/IPv6 stack");
    }
    if let Some(proxy) = policy.effective_proxy_for_url(url, None) {
        if matches!(
            proxy.scheme,
            ferrite_core::ProxyScheme::Socks5 | ferrite_core::ProxyScheme::Socks5RemoteDns
        ) {
            return Some("SOCKS5 proxy policy");
        }
    }
    None
}

pub(crate) fn linux_playbin_blocked_reason(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    policy: &NetworkPolicy,
    router: &SmartRouter,
) -> Option<&'static str> {
    if is_local_media_uri(url) {
        return None;
    }
    if policy.effective_proxy_for_url(url, Some(router)).is_some() {
        return Some("configured HTTP/SOCKS5 proxy");
    }
    if user_agent.map_or(false, |u| !u.trim().is_empty()) {
        return Some("custom User-Agent header");
    }
    if referer.map_or(false, |r| !r.trim().is_empty()) {
        return Some("custom Referer header");
    }
    if policy.ip_stack != ferrite_core::IpStackMode::Auto {
        return Some("strict IPv4/IPv6 stack");
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn run_single_route_attempt(
    api: &'static GstApi,
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    route_idx: usize,
    net_badge: &str,
    policy: &NetworkPolicy,
    router: &SmartRouter,
    stop: &Arc<AtomicBool>,
    paused: &Arc<AtomicBool>,
    offscreen: &Arc<AtomicBool>,
    subs_enabled: &Arc<AtomicBool>,
    hdr_pref_arc: &Arc<Mutex<String>>,
    decode_mode_arc: &Arc<Mutex<String>>,
    hls_max_h_arc: &Arc<Mutex<u32>>,
    play_speed_arc: &Arc<Mutex<f32>>,
    seek_ms_slot: &Arc<Mutex<Option<u64>>>,
    rel_seek_slot: &Arc<Mutex<Option<i64>>>,
    engine_pref_arc: &Arc<Mutex<String>>,
    audio_out_mode: &str,
    sub_delay_arc: &Arc<Mutex<i32>>,
    pending_audio_track: &Arc<Mutex<Option<usize>>>,
    pending_subtitle_track: &Arc<Mutex<Option<Option<usize>>>>,
    audio_tracks_out: &Arc<Mutex<Vec<AudioTrackInfo>>>,
    subtitle_tracks_out: &Arc<Mutex<Vec<SubtitleTrackInfo>>>,
    hud_arc: &Arc<Mutex<LinuxHudMetrics>>,
    paintable_slot: &Arc<Mutex<Option<usize>>>,
) -> bool {
    let start_time = Instant::now();
    let passthrough_audio = audio_out_mode == "passthrough";
    let engine_pref_str = engine_pref_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let hdr_pref_str = hdr_pref_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let max_hls_height = hls_max_h_arc.lock().map(|h| *h).unwrap_or(0);

    let is_local_file = is_local_media_uri(url);
    let playbin_blocked = linux_playbin_blocked_reason(url, user_agent, referer, policy, router);
    if is_local_file || (engine_pref_str == "native" && playbin_blocked.is_none()) {
        let resolved_target = if is_local_file {
            if url.starts_with('/') {
                let mut enc = String::with_capacity(url.len() + 16);
                enc.push_str("file://");
                for &b in url.as_bytes() {
                    if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
                        enc.push(b as char);
                    } else {
                        enc.push_str(&format!("%{:02X}", b));
                    }
                }
                enc
            } else {
                url.to_string()
            }
        } else {
            pre_resolve_hls_master_for_native_engine(
                url,
                user_agent,
                referer,
                policy,
                router,
                &hdr_pref_str,
                max_hls_height,
                hud_arc,
            )
        };
        unsafe {
            let bin_name = if api.has_factory("playbin3") {
                "playbin3"
            } else {
                "playbin"
            };
            let launch = CString::new(bin_name).unwrap();
            let mut err: *mut c_void = ptr::null_mut();
            let pb = (api.gst_parse_launch)(launch.as_ptr(), &mut err);
            if !err.is_null() {
                if let Some(free_fn) = api.g_error_free {
                    free_fn(err);
                }
            }
            if !pb.is_null() {
                attach_gtk4_sink_to_playbin(api, pb, paintable_slot);
                let uri_prop = CString::new("uri").unwrap();
                if let Ok(url_c) = CString::new(resolved_target.as_str()) {
                    (api.g_object_set_str)(
                        pb as *mut c_void,
                        uri_prop.as_ptr(),
                        url_c.as_ptr(),
                        ptr::null::<c_void>(),
                    );
                }
                let set_rc = (api.gst_element_set_state)(pb, GST_STATE_PLAYING);
                if set_rc == GST_STATE_CHANGE_FAILURE {
                    (api.gst_element_set_state)(pb, GST_STATE_NULL);
                    (api.gst_object_unref)(pb as *mut c_void);
                    if let Ok(mut h) = hud_arc.lock() {
                        h.status_banner = Some(format!("GStreamer {} failed to open media", bin_name));
                    }
                    return false;
                }
                if let Ok(mut h) = hud_arc.lock() {
                    h.engine_label = format!("GSTREAMER {}", bin_name.to_uppercase());
                    h.video_summary = if is_local_file {
                        "Opening local media…".to_string()
                    } else {
                        "Connecting via GStreamer…".to_string()
                    };
                    h.network_badge = net_badge.to_string();
                    h.active_hls_max_height = max_hls_height;
                    h.startup_ms = None;
                    h.status_banner = None;
                }
                let ok = drive_playbin_loop(
                    api,
                    pb,
                    bin_name,
                    is_local_file,
                    start_time,
                    stop,
                    paused,
                    play_speed_arc,
                    seek_ms_slot,
                    rel_seek_slot,
                    hud_arc,
                );
                (api.gst_element_set_state)(pb, GST_STATE_NULL);
                (api.gst_object_unref)(pb as *mut c_void);
                return ok;
            }
        }
    } else if engine_pref_str == "native" {
        if let Ok(mut h) = hud_arc.lock() {
            h.status_banner = Some(format!(
                "Native GStreamer skipped ({}); using Rust transport pipeline",
                playbin_blocked.unwrap_or("transport policy")
            ));
        }
    }

    let route = probe_stream(url, None, &[]);
    let mut session = TsMediaSession::new(url, 550.0);
    if !subs_enabled.load(Ordering::Relaxed) {
        let _ = session.select_subtitle_track(None);
    }

    let mut graph = ActiveGstGraph {
        pipeline: ptr::null_mut(),
        vsrc: ptr::null_mut(),
        asrc: ptr::null_mut(),
    };
    let mut active_vcodec: Option<VideoCodec> = None;
    let mut active_acodec: Option<AudioCodec> = None;
    let mut active_is_hw = false;
    let mut active_sample_rate: u32 = 48_000;
    let mut active_channels: u8 = 2;
    let mut param_sets: Vec<Vec<u8>> = Vec::new();
    let mut aac_asc: Vec<u8> = Vec::new();
    let mut subtitle_cues: Vec<SubtitleCue> = Vec::new();
    let mut first_pts_90k: Option<i64> = None;
    let mut latest_pts_90k: Option<i64> = None;
    let mut first_keyframe = false;
    let mut was_paused = false;
    let mut awaiting_keyframe_resume = false;
    let mut was_offscreen = false;
    let mut last_tick = Instant::now();
    let mut last_bytes = 0u64;
    let _ = c_uint::MAX;

    let decode_mode_str = decode_mode_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());

    if let Ok(mut h) = hud_arc.lock() {
        h.engine_label = "RUST + GSTREAMER".to_string();
        h.video_summary = "Probing stream…".to_string();
        h.audio_summary = "—".to_string();
        h.incoming_codec = "Probing…".to_string();
        h.playback_format.clear();
        h.hdr_format.clear();
        h.decode_badge = if decode_mode_str == "software" {
            "SW".to_string()
        } else {
            "HW".to_string()
        };
        h.network_badge = net_badge.to_string();
        h.active_route_index = route_idx;
        h.active_hls_max_height = max_hls_height;
        h.active_subtitle.clear();
        h.audio_codec_name.clear();
        h.startup_ms = None;
        h.status_banner = None;
    }

    let mut handle_events = |events: &[PipelineEvent], sess: &mut TsMediaSession| -> Option<String> {
        if let Ok(mut pending) = pending_audio_track.lock() {
            if let Some(track_idx) = pending.take() {
                let _ = sess.select_audio_track(track_idx);
            }
        }
        if let Ok(mut pending_sub) = pending_subtitle_track.lock() {
            if let Some(sub_sel) = pending_sub.take() {
                let _ = sess.select_subtitle_track(sub_sel);
                subtitle_cues.clear();
            }
        }

        let now_paused = paused.load(Ordering::Relaxed);
        if now_paused != was_paused && !graph.pipeline.is_null() {
            was_paused = now_paused;
            unsafe {
                (api.gst_element_set_state)(
                    graph.pipeline,
                    if now_paused { GST_STATE_PAUSED } else { GST_STATE_PLAYING },
                );
            }
        }

        let now_offscreen = offscreen.load(Ordering::Relaxed);
        if was_offscreen && !now_offscreen {
            awaiting_keyframe_resume = true;
        }
        was_offscreen = now_offscreen;

        for ev in events {
            match ev {
                PipelineEvent::VideoFrame(vf) => {
                    if first_pts_90k.is_none() {
                        first_pts_90k = Some(vf.pts_90k);
                    }
                    latest_pts_90k = Some(vf.pts_90k);
                    if let Some(fmt) = &vf.new_format {
                        param_sets = fmt.parameter_sets.clone();
                        let scan = if fmt.is_interlaced { "i" } else { "p" };
                        let badge = fmt.hdr_badge();
                        let hdr_suffix = if badge != "SDR" {
                            format!(" · {}", badge)
                        } else if fmt.bit_depth > 8 {
                            format!(" · {}b", fmt.bit_depth)
                        } else {
                            String::new()
                        };
                        let fs = sess.format_stats(audio_out_mode);
                        if let Ok(mut h) = hud_arc.lock() {
                            h.hdr_format = badge;
                            h.bit_depth = fmt.bit_depth;
                            h.incoming_video_codec = fs.incoming_video_codec;
                            h.incoming_audio_codec = fs.incoming_audio_codec;
                            h.incoming_codec = fs.incoming_codec;
                            h.playback_format = fs.playback_format;
                            h.video_summary = format!(
                                "{} · {}x{}{}{}",
                                vf.codec.display_name(),
                                fmt.width,
                                fmt.height,
                                scan,
                                hdr_suffix
                            );
                        }
                    }

                    if active_vcodec != Some(vf.codec) {
                        active_vcodec = Some(vf.codec);
                        unsafe {
                            graph.teardown(api);
                            match build_rust_appsrc_graph(
                                api,
                                vf.codec,
                                &decode_mode_str,
                                active_acodec,
                                passthrough_audio,
                                active_sample_rate,
                                active_channels,
                                paintable_slot,
                            ) {
                                Ok((g, badge, dec_name, is_hw)) => {
                                    graph = g;
                                    active_is_hw = is_hw;
                                    if let Ok(mut h) = hud_arc.lock() {
                                        h.engine_label = badge;
                                        h.decoder_name = dec_name;
                                        h.decode_badge = if is_hw {
                                            "HW".to_string()
                                        } else {
                                            "SW".to_string()
                                        };
                                    }
                                }
                                Err(reason) => return Some(reason),
                            }
                        }
                    }

                    if !now_offscreen {
                        if awaiting_keyframe_resume && !vf.is_keyframe {
                            // Wait for IDR/CRA keyframe when returning from off-screen audio mode
                        } else {
                            awaiting_keyframe_resume = false;
                            let base = first_pts_90k.unwrap_or(vf.pts_90k);
                            let pts_ns = Some(pts_90k_to_gst_ns(vf.pts_90k, base));
                            let dts_ns = Some(pts_90k_to_gst_ns(vf.dts_90k, base));
                            if vf.codec == VideoCodec::Av1 {
                                let has_seq_hdr = vf
                                    .avcc_hvcc_data
                                    .first()
                                    .map_or(false, |b0| ((b0 >> 3) & 0x0F) == 1);
                                if vf.is_keyframe && !has_seq_hdr && !param_sets.is_empty() {
                                    let mut obus = Vec::with_capacity(
                                        param_sets[0].len() + vf.avcc_hvcc_data.len(),
                                    );
                                    obus.extend_from_slice(&param_sets[0]);
                                    obus.extend_from_slice(&vf.avcc_hvcc_data);
                                    unsafe {
                                        push_slice_to_appsrc(api, graph.vsrc, &obus, pts_ns, dts_ns);
                                    }
                                } else {
                                    unsafe {
                                        push_slice_to_appsrc(
                                            api,
                                            graph.vsrc,
                                            &vf.avcc_hvcc_data,
                                            pts_ns,
                                            dts_ns,
                                        );
                                    }
                                }
                            } else {
                                let annex_b =
                                    avcc_to_annex_b(&param_sets, &vf.avcc_hvcc_data, vf.is_keyframe);
                                unsafe {
                                    push_slice_to_appsrc(api, graph.vsrc, &annex_b, pts_ns, dts_ns);
                                }
                            }
                        }
                    }

                    if vf.is_keyframe && !first_keyframe {
                        first_keyframe = true;
                        let zap_ms = start_time.elapsed().as_millis() as u64;
                        router.record_route_result(
                            url,
                            true,
                            zap_ms,
                            policy.effective_proxy_for_url(url, Some(router)).is_some(),
                            policy.ip_stack.as_code(),
                        );
                        if let Ok(mut h) = hud_arc.lock() {
                            h.startup_ms = Some(zap_ms);
                        }
                    }
                }
                PipelineEvent::AudioFrame(af) => {
                    if first_pts_90k.is_none() {
                        first_pts_90k = Some(af.pts_90k);
                    }
                    if latest_pts_90k.is_none() {
                        latest_pts_90k = Some(af.pts_90k);
                    }
                    if let Some(fmt) = &af.new_format {
                        aac_asc = fmt.magic_cookie.clone();
                        active_sample_rate = fmt.sample_rate;
                        active_channels = fmt.channels;
                        let fs = sess.format_stats(audio_out_mode);
                        if let Ok(mut h) = hud_arc.lock() {
                            h.audio_codec_name = af.codec.display_name().to_string();
                            h.incoming_video_codec = fs.incoming_video_codec;
                            h.incoming_audio_codec = fs.incoming_audio_codec;
                            h.incoming_codec = fs.incoming_codec;
                            h.playback_format = fs.playback_format;
                            h.audio_summary = if passthrough_audio && af.codec.supports_iec61937_passthrough() {
                                format!("{} · IEC 61937 Passthrough", af.codec.display_name())
                            } else if !af.codec.supports_software_decode() {
                                "AC-4 (Enable HDMI Passthrough)".to_string()
                            } else {
                                format!(
                                    "{} · {} kHz · {}ch",
                                    af.codec.display_name(),
                                    fmt.sample_rate / 1000,
                                    fmt.channels
                                )
                            };
                        }
                    }
                    if active_acodec != Some(af.codec) {
                        active_acodec = Some(af.codec);
                        if let Some(vc) = active_vcodec {
                            unsafe {
                                graph.teardown(api);
                                if let Ok((g, badge, dec_name, is_hw)) = build_rust_appsrc_graph(
                                    api,
                                    vc,
                                    &decode_mode_str,
                                    active_acodec,
                                    passthrough_audio,
                                    active_sample_rate,
                                    active_channels,
                                    paintable_slot,
                                ) {
                                    graph = g;
                                    active_is_hw = is_hw;
                                    if let Ok(mut h) = hud_arc.lock() {
                                        h.engine_label = badge;
                                        h.decoder_name = dec_name;
                                    }
                                }
                            }
                        }
                    }

                    let a_base = first_pts_90k.unwrap_or(af.pts_90k);
                    let a_pts_ns = Some(pts_90k_to_gst_ns(af.pts_90k, a_base));
                    unsafe {
                        if passthrough_audio && af.codec.supports_iec61937_passthrough() {
                            if let Some(burst) = pack_iec61937_burst(af) {
                                push_slice_to_appsrc(api, graph.asrc, &burst, a_pts_ns, a_pts_ns);
                            }
                        } else if af.codec.supports_software_decode() {
                            match af.codec {
                                AudioCodec::AacLc | AudioCodec::HeAacV1 | AudioCodec::HeAacV2 => {
                                    let adts = wrap_raw_aac_in_adts(&aac_asc, &af.data);
                                    push_slice_to_appsrc(api, graph.asrc, &adts, a_pts_ns, a_pts_ns);
                                }
                                AudioCodec::Flac if !aac_asc.is_empty() && af.new_format.is_some() => {
                                    let mut with_hdr =
                                        Vec::with_capacity(aac_asc.len() + af.data.len());
                                    with_hdr.extend_from_slice(&aac_asc);
                                    with_hdr.extend_from_slice(&af.data);
                                    push_slice_to_appsrc(
                                        api,
                                        graph.asrc,
                                        &with_hdr,
                                        a_pts_ns,
                                        a_pts_ns,
                                    );
                                }
                                _ => {
                                    push_slice_to_appsrc(
                                        api,
                                        graph.asrc,
                                        &af.data,
                                        a_pts_ns,
                                        a_pts_ns,
                                    );
                                }
                            }
                        }
                    }
                }
                PipelineEvent::FallbackToNativePlayer(reason) => {
                    return Some(reason.as_code_str().to_string());
                }
            }
        }

        for mut cue in sess.drain_subtitles() {
            if cue.end_pts_90k <= cue.start_pts_90k {
                cue.end_pts_90k = cue.start_pts_90k.saturating_add(3 * 90_000);
            }
            if !cue.text.trim().is_empty() {
                subtitle_cues.push(cue);
                if subtitle_cues.len() > 160 {
                    let drop_n = subtitle_cues.len() - 120;
                    subtitle_cues.drain(0..drop_n);
                }
            }
        }

        let dt = last_tick.elapsed().as_secs_f64();
        if dt >= 0.25 {
            last_tick = Instant::now();
            let rx = sess.bytes_received();
            let delta = rx.saturating_sub(last_bytes);
            last_bytes = rx;
            let mbps = (delta as f64 * 8.0) / (dt * 1_000_000.0);
            let rec_rate = sess.compute_recommended_rate(550.0, dt);
            let ds = sess.demux_stats();
            let fs = sess.format_stats(audio_out_mode);
            if let Ok(mut tracks) = audio_tracks_out.lock() {
                *tracks = sess.audio_tracks().to_vec();
            }
            if let Ok(mut stracks) = subtitle_tracks_out.lock() {
                *stracks = sess.subtitle_tracks();
            }

            let active_sub = if !subs_enabled.load(Ordering::Relaxed) {
                String::new()
            } else if let Some(pts) = latest_pts_90k {
                let delay_90k = sub_delay_arc
                    .lock()
                    .map(|d| *d as i64)
                    .unwrap_or(0)
                    .saturating_mul(90);
                let query_pts = pts.saturating_sub(delay_90k);
                subtitle_cues
                    .iter()
                    .rev()
                    .find(|c| query_pts >= c.start_pts_90k && query_pts <= c.end_pts_90k)
                    .map(|c| c.text.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            };

            let elapsed_ms = match (first_pts_90k, latest_pts_90k) {
                (Some(f), Some(l)) if l >= f => ((l - f) / 90) as u64,
                _ => 0,
            };

            if let Ok(mut h) = hud_arc.lock() {
                h.rate = if now_paused { 0.0 } else { rec_rate };
                h.position_ms = elapsed_ms;
                h.buffered_ms = 550.0;
                h.bitrate_mbps = mbps;
                h.ts_packets = ds.packets_processed;
                h.cc_errors = ds.cc_discontinuities;
                h.incoming_video_codec = fs.incoming_video_codec;
                h.incoming_audio_codec = fs.incoming_audio_codec;
                h.incoming_codec = fs.incoming_codec;
                h.playback_format = fs.playback_format;
                h.audio_track_index = sess.selected_audio_track();
                h.subtitle_track_index = sess.selected_subtitle_track();
                h.active_subtitle = active_sub;
                h.decode_badge = if now_offscreen {
                    "AUDIO".to_string()
                } else if active_is_hw {
                    "HW".to_string()
                } else {
                    "SW".to_string()
                };
            }
        }
        None
    };

    let mut fallback_reason: Option<String> = None;
    let mut stream_succeeded = false;

    match route {
        EngineRoute::RustPipeline(ContainerFormat::UdpRtp) => {
            let fam = IpFamilyPreference::from_code(policy.ip_stack.as_code());
            match UdpEndpoint::parse_with_family(url, fam)
                .and_then(|ep| ep.bind_socket().map_err(|e| e.to_string()))
            {
                Ok(sock) => {
                    let mut buf = [0u8; 65_536];
                    while !stop.load(Ordering::Relaxed) {
                        match sock.recv(&mut buf) {
                            Ok(n) if n > 0 => {
                                stream_succeeded = true;
                                let evs = session.push_udp_datagram(&buf[..n]);
                                if let Some(fb) = handle_events(&evs, &mut session) {
                                    fallback_reason = Some(fb);
                                    break;
                                }
                            }
                            Ok(_) => {}
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    ErrorKind::WouldBlock
                                        | ErrorKind::TimedOut
                                        | ErrorKind::Interrupted
                                ) =>
                            {
                                continue;
                            }
                            Err(e) => {
                                if let Ok(mut h) = hud_arc.lock() {
                                    h.status_banner = Some(e.to_string());
                                }
                                break;
                            }
                        }
                    }
                }
                Err(e) => {
                    if let Ok(mut h) = hud_arc.lock() {
                        h.status_banner = Some(e);
                    }
                }
            }
        }
        EngineRoute::RustPipeline(ContainerFormat::HlsManifest) => {
            let mut tracker = HlsLiveTracker::new(3);
            let mut audio_tracker = HlsLiveTracker::new(3);
            let mut manifest_url = url.to_string();
            let mut audio_manifest_url: Option<String> = None;
            let mut hls_sub_uris: Vec<(usize, String)> = Vec::new();
            let mut fetched_init_map: Option<String> = None;
            let mut fetched_audio_init_map: Option<String> = None;
            let mut fetched_vtt_segs: HashSet<String> = HashSet::new();

            while !stop.load(Ordering::Relaxed) {
                let poll_start = Instant::now();
                match http_get_bytes_with_policy(
                    &manifest_url,
                    user_agent,
                    referer,
                    12_000,
                    policy,
                    Some(router),
                ) {
                    Ok(bytes) => {
                        let text = String::from_utf8_lossy(&bytes);
                        if hls_sub_uris.is_empty() && text.contains("#EXT-X-MEDIA") {
                            for rend in parse_hls_subtitle_renditions(&manifest_url, &text) {
                                let idx = session.register_external_subtitle_track(
                                    &rend.name,
                                    rend.language.as_deref(),
                                    SubtitleFormat::WebVtt,
                                );
                                hls_sub_uris.push((idx, rend.uri));
                            }
                        }

                        match parse_hls_manifest(&manifest_url, &text) {
                            HlsManifest::Master(vars) => {
                                let heights: Vec<u32> = list_hls_resolutions(&vars)
                                    .into_iter()
                                    .map(|o| o.height)
                                    .collect();
                                let cur_cap = hls_max_h_arc.lock().map(|h| *h).unwrap_or(0);
                                if let Ok(mut h) = hud_arc.lock() {
                                    h.available_hls_heights = heights;
                                    h.active_hls_max_height = cur_cap;
                                }
                                let pref_code = hdr_pref_arc
                                    .lock()
                                    .map(|s| s.clone())
                                    .unwrap_or_else(|_| "auto".to_string());
                                if let Some(best) = select_best_variant_with_options(
                                    &vars,
                                    0,
                                    cur_cap,
                                    HdrPreference::from_code(&pref_code),
                                ) {
                                    audio_manifest_url = best.audio_uri.clone();
                                    manifest_url = best.uri.clone();
                                    continue;
                                } else {
                                    fallback_reason = Some("empty_hls_master".to_string());
                                    break;
                                }
                            }
                            HlsManifest::Media(media) => {
                                if let Err(reason) = tracker.ingest_playlist(&media) {
                                    fallback_reason = Some(reason.as_code_str().to_string());
                                    break;
                                }
                                if let Some(map_uri) = &media.init_map_uri {
                                    if fetched_init_map.as_ref() != Some(map_uri) {
                                        let init = http_get_bytes_with_policy(
                                            map_uri,
                                            user_agent,
                                            referer,
                                            12_000,
                                            policy,
                                            Some(router),
                                        );
                                        if !init.is_ok_and(|bytes| session.set_fmp4_init(&bytes)) {
                                            fallback_reason = Some("fmp4_hls".to_string());
                                            break;
                                        }
                                        fetched_init_map = Some(map_uri.clone());
                                    }
                                }
                                if let Some(ref aud_url) = audio_manifest_url {
                                    if let Ok(aud_bytes) = http_get_bytes_with_policy(
                                        aud_url,
                                        user_agent,
                                        referer,
                                        12_000,
                                        policy,
                                        Some(router),
                                    ) {
                                        let aud_txt = String::from_utf8_lossy(&aud_bytes);
                                        if let HlsManifest::Media(aud_media) =
                                            parse_hls_manifest(aud_url, &aud_txt)
                                        {
                                            if audio_tracker.ingest_playlist(&aud_media).is_ok() {
                                                if let Some(aud_map) = &aud_media.init_map_uri {
                                                    if fetched_audio_init_map.as_ref()
                                                        != Some(aud_map)
                                                    {
                                                        if let Ok(init_b) =
                                                            http_get_bytes_with_policy(
                                                                aud_map,
                                                                user_agent,
                                                                referer,
                                                                12_000,
                                                                policy,
                                                                Some(router),
                                                            )
                                                        {
                                                            if session
                                                                .set_external_audio_fmp4_init(
                                                                    &init_b,
                                                                )
                                                            {
                                                                fetched_audio_init_map =
                                                                    Some(aud_map.clone());
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if media.is_endlist {
                                    // VOD HLS playlist: route to seekable GStreamer playbin3 so full timeline seek works
                                    let total_dur_ms: u64 = (media
                                        .segments
                                        .iter()
                                        .map(|s| s.duration_secs)
                                        .sum::<f64>()
                                        * 1000.0)
                                        as u64;
                                    if let Ok(mut h) = hud_arc.lock() {
                                        h.duration_ms = total_dur_ms;
                                    }
                                    if playbin_blocked.is_none() && total_dur_ms > 0 {
                                        fallback_reason = Some("hls_vod_seekable".to_string());
                                        break;
                                    }
                                }
                                let mut downloaded_any = false;
                                loop {
                                    let next_vid = tracker.pop_next_segment();
                                    let next_aud = audio_tracker.pop_next_segment();
                                    if next_vid.is_none() && next_aud.is_none() {
                                        break;
                                    }
                                    if stop.load(Ordering::Relaxed) {
                                        break;
                                    }
                                    if let Some(seg) = next_vid {
                                        downloaded_any = true;
                                        session.notify_segment_boundary(seg.discontinuity);
                                        let seg_res = http_stream_chunks_with_policy(
                                            &seg.uri,
                                            user_agent,
                                            referer,
                                            15_000,
                                            policy,
                                            Some(router),
                                            stop,
                                            |chunk| {
                                                stream_succeeded = true;
                                                let evs = session.push_chunk(chunk);
                                                if let Some(fb) = handle_events(&evs, &mut session) {
                                                    fallback_reason = Some(fb);
                                                    return false;
                                                }
                                                true
                                            },
                                        );
                                        if fallback_reason.is_some() || stop.load(Ordering::Relaxed)
                                        {
                                            break;
                                        }
                                        if seg_res.is_ok() {
                                            let fl = session.flush();
                                            if let Some(fb) = handle_events(&fl, &mut session) {
                                                fallback_reason = Some(fb);
                                                break;
                                            }
                                        }
                                    }
                                    if let Some(aseg) = next_aud {
                                        if stop.load(Ordering::Relaxed) {
                                            break;
                                        }
                                        downloaded_any = true;
                                        session.notify_external_audio_segment(aseg.discontinuity);
                                        let aseg_res = http_stream_chunks_with_policy(
                                            &aseg.uri,
                                            user_agent,
                                            referer,
                                            15_000,
                                            policy,
                                            Some(router),
                                            stop,
                                            |chunk| {
                                                stream_succeeded = true;
                                                let evs = session.push_external_audio_chunk(chunk);
                                                if let Some(fb) = handle_events(&evs, &mut session) {
                                                    fallback_reason = Some(fb);
                                                    return false;
                                                }
                                                true
                                            },
                                        );
                                        if fallback_reason.is_some() || stop.load(Ordering::Relaxed)
                                        {
                                            break;
                                        }
                                        if aseg_res.is_ok() {
                                            let fl = session.flush_external_audio();
                                            if let Some(fb) = handle_events(&fl, &mut session) {
                                                fallback_reason = Some(fb);
                                                break;
                                            }
                                        }
                                    }
                                }

                                if subs_enabled.load(Ordering::Relaxed) && !hls_sub_uris.is_empty()
                                {
                                    let sel_sub = session.selected_subtitle_track().unwrap_or(0);
                                    let target_uri = hls_sub_uris
                                        .iter()
                                        .find(|(idx, _)| *idx == sel_sub)
                                        .or_else(|| hls_sub_uris.first())
                                        .map(|(_, u)| u.as_str());
                                    if let Some(sub_pl_url) = target_uri {
                                        if let Ok(sub_pl_bytes) = http_get_bytes_with_policy(
                                            sub_pl_url,
                                            user_agent,
                                            referer,
                                            8_000,
                                            policy,
                                            Some(router),
                                        ) {
                                            let sub_pl_txt = String::from_utf8_lossy(&sub_pl_bytes);
                                            if sub_pl_txt.trim_start().starts_with("WEBVTT") {
                                                if fetched_vtt_segs.insert(sub_pl_url.to_string()) {
                                                    session.push_subtitle_text(&sub_pl_txt, 0);
                                                }
                                            } else {
                                                let seg_lines: Vec<String> = sub_pl_txt
                                                    .lines()
                                                    .map(str::trim)
                                                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                                                    .map(|l| resolve_relative_url(sub_pl_url, l))
                                                    .collect();
                                                for vtt_u in seg_lines.iter().rev().take(3).rev() {
                                                    if fetched_vtt_segs.len() > 240 {
                                                        fetched_vtt_segs.clear();
                                                    }
                                                    if fetched_vtt_segs.insert(vtt_u.clone()) {
                                                        if let Ok(vb) = http_get_bytes_with_policy(
                                                            vtt_u,
                                                            user_agent,
                                                            referer,
                                                            8_000,
                                                            policy,
                                                            Some(router),
                                                        ) {
                                                            let vt = String::from_utf8_lossy(&vb);
                                                            session.push_subtitle_text(&vt, 0);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                if fallback_reason.is_some() || media.is_endlist {
                                    break;
                                }
                                let min_poll_ms = if downloaded_any {
                                    (media.target_duration_secs * 450.0).clamp(450.0, 2000.0) as u64
                                } else {
                                    (media.target_duration_secs * 250.0).clamp(350.0, 1000.0) as u64
                                };
                                let remaining = Duration::from_millis(min_poll_ms)
                                    .saturating_sub(poll_start.elapsed());
                                if remaining > Duration::from_millis(40) {
                                    thread::sleep(remaining);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        if let Ok(mut h) = hud_arc.lock() {
                            h.status_banner = Some(e);
                        }
                        break;
                    }
                }
            }
        }
        EngineRoute::NativePlayerFallback(reason) if url.to_ascii_lowercase().contains(".mp4") => {
            fallback_reason = Some(reason.as_code_str().to_string());
        }
        _ => {
            let res = http_stream_chunks_with_policy(
                url,
                user_agent,
                referer,
                0,
                policy,
                Some(router),
                stop,
                |chunk| {
                    stream_succeeded = true;
                    let evs = session.push_chunk(chunk);
                    if let Some(fb) = handle_events(&evs, &mut session) {
                        fallback_reason = Some(fb);
                        return false;
                    }
                    true
                },
            );
            if let Err(e) = res {
                if !stop.load(Ordering::Relaxed) {
                    if let Ok(mut h) = hud_arc.lock() {
                        h.status_banner = Some(e);
                    }
                }
            }
        }
    }

    unsafe {
        graph.teardown(api);
    }

    // Automatic GStreamer `playbin3` / `playbin` fallback for encrypted HLS, fMP4, HLS VOD, DASH, or MP4 VOD
    if let Some(reason) = fallback_reason {
        if !stop.load(Ordering::Relaxed) {
            if let Some(blocked) =
                linux_playbin_blocked_reason(url, user_agent, referer, policy, router)
            {
                if let Ok(mut h) = hud_arc.lock() {
                    h.status_banner = Some(format!(
                        "GStreamer fallback blocked ({}) to preserve transport policy ({})",
                        blocked, reason
                    ));
                }
                return false;
            }
            let resolved_fb_url = pre_resolve_hls_master_for_native_engine(
                url,
                user_agent,
                referer,
                policy,
                router,
                &hdr_pref_str,
                max_hls_height,
                hud_arc,
            );
            unsafe {
                let bin_name = if api.has_factory("playbin3") {
                    "playbin3"
                } else {
                    "playbin"
                };
                let launch = CString::new(bin_name).unwrap();
                let mut err: *mut c_void = ptr::null_mut();
                let pb = (api.gst_parse_launch)(launch.as_ptr(), &mut err);
                if !err.is_null() {
                    if let Some(free_fn) = api.g_error_free {
                        free_fn(err);
                    }
                }
                if !pb.is_null() {
                    attach_gtk4_sink_to_playbin(api, pb, paintable_slot);
                    let uri_prop = CString::new("uri").unwrap();
                    if let Ok(url_c) = CString::new(resolved_fb_url.as_str()) {
                        (api.g_object_set_str)(
                            pb as *mut c_void,
                            uri_prop.as_ptr(),
                            url_c.as_ptr(),
                            ptr::null::<c_void>(),
                        );
                    }
                    let set_rc = (api.gst_element_set_state)(pb, GST_STATE_PLAYING);
                    if set_rc == GST_STATE_CHANGE_FAILURE {
                        if let Ok(mut h) = hud_arc.lock() {
                            h.status_banner =
                                Some(format!("GStreamer {} fallback failed to open stream", bin_name));
                        }
                        (api.gst_element_set_state)(pb, GST_STATE_NULL);
                        (api.gst_object_unref)(pb as *mut c_void);
                        return false;
                    }
                    if let Ok(mut h) = hud_arc.lock() {
                        h.engine_label =
                            format!("GSTREAMER {} ({})", bin_name.to_uppercase(), reason);
                        h.video_summary = "Connecting via GStreamer fallback…".to_string();
                        h.startup_ms = None;
                    }
                    let ok = drive_playbin_loop(
                        api,
                        pb,
                        bin_name,
                        false,
                        start_time,
                        stop,
                        paused,
                        play_speed_arc,
                        seek_ms_slot,
                        rel_seek_slot,
                        hud_arc,
                    );
                    if ok {
                        stream_succeeded = true;
                    }
                    (api.gst_element_set_state)(pb, GST_STATE_NULL);
                    (api.gst_object_unref)(pb as *mut c_void);
                }
            }
        }
    }

    stream_succeeded || first_keyframe
}

fn apply_mpv_stats_to_linux_hud(
    h: &mut LinuxHudMetrics,
    snap: &ferrite_media::MpvTelemetrySnapshot,
    audio_out_mode: &str,
    subs_enabled: bool,
) {
    let codec = if snap.video_codec.is_empty() {
        "Video"
    } else {
        snap.video_codec.as_str()
    };
    let res = if snap.width > 0 && snap.height > 0 {
        if snap.fps >= 1.0 {
            format!("{}×{}@{:.0}fps", snap.width, snap.height, snap.fps)
        } else {
            format!("{}×{}", snap.width, snap.height)
        }
    } else {
        String::new()
    };
    let depth = if snap.bit_depth > 0 {
        format!("{}-bit", snap.bit_depth)
    } else {
        "8-bit".to_string()
    };
    let hdr = if !snap.hdr_label.is_empty() {
        snap.hdr_label.as_str()
    } else {
        "SDR"
    };
    let mut v_parts: Vec<String> = vec![codec.to_string()];
    if !res.is_empty() {
        v_parts.push(res);
    }
    v_parts.push(depth.clone());
    v_parts.push(hdr.to_string());
    h.video_summary = v_parts.join(" · ");
    h.fps = snap.fps;
    h.bit_depth = snap.bit_depth;
    h.hdr_format = hdr.to_string();

    let v_in = snap.video_codec.to_uppercase();
    let a_in = snap.audio_codec.to_uppercase();
    h.incoming_video_codec = v_in.clone();
    h.incoming_audio_codec = a_in.clone();
    h.incoming_codec = match (v_in.is_empty(), a_in.is_empty()) {
        (false, false) => format!("{} + {}", v_in, a_in),
        (false, true) => v_in,
        (true, false) => a_in,
        (true, true) => "Probing…".to_string(),
    };

    let pix_surface = if snap.bit_depth >= 10 {
        format!("P010 / VA-API 10-bit {}", hdr)
    } else {
        "NV12 / VA-API 8-bit SDR".to_string()
    };
    let aud_surface = if audio_out_mode == "passthrough" {
        "IEC 61937 Bitstream".to_string()
    } else if snap.audio_sample_rate > 0 {
        format!(
            "PipeWire PCM {:.1}kHz {}",
            snap.audio_sample_rate as f64 / 1000.0,
            if snap.audio_channels.is_empty() {
                "2.0"
            } else {
                snap.audio_channels.as_str()
            }
        )
    } else {
        "PipeWire PCM".to_string()
    };
    h.playback_format = format!("{} · {}", pix_surface, aud_surface);

    if !snap.audio_codec.is_empty() {
        let mut a_parts = vec![snap.audio_codec.to_uppercase()];
        if !snap.audio_channels.is_empty() {
            a_parts.push(snap.audio_channels.clone());
        }
        if snap.audio_sample_rate > 0 {
            a_parts.push(format!("{:.1} kHz", snap.audio_sample_rate as f64 / 1000.0));
        }
        h.audio_summary = a_parts.join(" · ");
        h.audio_codec_name = snap.audio_codec.clone();
    }
    if !snap.decoder_name.is_empty() {
        h.decoder_name = snap.decoder_name.clone();
        h.decode_badge = if snap.decoder_name.starts_with("HW") {
            "HW".to_string()
        } else {
            "SW".to_string()
        };
    }
    if snap.bitrate_kbps > 0 {
        h.bitrate_mbps = snap.bitrate_kbps as f64 / 1000.0;
    }
    h.buffered_ms = snap.buffer_ms as f64;
    h.dropped_frames = snap.dropped_frames;
    if subs_enabled {
        match snap.sub_text.as_deref() {
            Some(sub) => h.active_subtitle = sub.to_string(),
            None => h.active_subtitle.clear(),
        }
    } else {
        h.active_subtitle.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrite_core::IpStackMode;

    #[test]
    fn linux_transport_guards_allow_local_files_and_block_proxy_or_header_bypass() {
        let router = SmartRouter::new();
        let mut policy = NetworkPolicy::default();

        assert!(linux_playbin_blocked_reason("/tmp/movie.mkv", None, None, &policy, &router).is_none());
        assert!(linux_mpv_blocked_reason("/tmp/movie.mkv", Some("http://ref"), &policy).is_none());

        assert!(linux_playbin_blocked_reason(
            "https://cdn.example/live.m3u8",
            Some("CustomUA/1.0"),
            None,
            &policy,
            &router
        )
        .is_some());
        assert!(linux_mpv_blocked_reason(
            "https://cdn.example/live.m3u8",
            Some("https://ref.example"),
            &policy
        )
        .is_some());

        policy.ip_stack = IpStackMode::Ipv6Only;
        assert!(linux_mpv_blocked_reason("https://cdn.example/live.m3u8", None, &policy).is_some());
        assert!(linux_playbin_blocked_reason(
            "https://cdn.example/live.m3u8",
            None,
            None,
            &policy,
            &router
        )
        .is_some());
    }

    #[test]
    fn linux_player_hls_resolution_and_speed_state_roundtrip() {
        let player = LinuxHybridPlayer::new();
        assert_eq!(player.hls_max_height(), 0);
        player.set_hls_max_height(1080);
        assert_eq!(player.hls_max_height(), 1080);
        assert_eq!(player.hud.lock().unwrap().active_hls_max_height, 1080);

        player.set_playback_speed(1.5);
        assert!((player.playback_speed() - 1.5).abs() < 1e-4);
        assert!((player.hud.lock().unwrap().rate - 1.5).abs() < 1e-4);
    }
}
