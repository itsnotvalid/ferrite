// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Runtime-bound GStreamer 1.0 + `gstapp` hybrid hardware playback pipeline for Linux desktop:
// - Primary path: Rust `ferrite-media` (`TsMediaSession` / `HlsLiveTracker` / `UdpEndpoint` multicast)
//   demuxing into Annex-B H.264/HEVC + broadcast audio -> GStreamer `appsrc` -> VA-API / NVDEC / V4L2
//   hardware decoder (`vah264dec`, `vaapih264dec`, `nvh264dec`, `v4l2slh264dec`, etc.) -> `gtk4paintablesink`.
// - Automatic fallback path: GStreamer `playbin3` / `playbin` for DRM, encrypted/fMP4 HLS, and MP4 VOD.

#![cfg(target_os = "linux")]

use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::io::ErrorKind;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ferrite_media::{
    parse_hls_manifest, probe_stream, select_best_variant_with_hdr, AudioCodec, AudioTrackInfo,
    ContainerFormat, EngineRoute, HdrPreference, HlsLiveTracker, HlsManifest, PipelineEvent,
    TsMediaSession, UdpEndpoint, VideoCodec,
};

use crate::curl_net::{http_get_bytes, http_stream_chunks};
use crate::dl::SharedLib;

pub type GstElement = c_void;
pub type GstBuffer = c_void;
pub type GdkPaintable = c_void;

const GST_STATE_NULL: c_int = 1;
const GST_STATE_PAUSED: c_int = 3;
const GST_STATE_PLAYING: c_int = 4;

pub struct GstApi {
    _glib: SharedLib,
    _gobj: SharedLib,
    _gst: SharedLib,
    _gstapp: SharedLib,
    gst_init_check: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char, *mut *mut c_void) -> c_int,
    gst_element_factory_find: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    gst_parse_launch: unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> *mut GstElement,
    gst_bin_get_by_name: unsafe extern "C" fn(*mut GstElement, *const c_char) -> *mut GstElement,
    gst_element_set_state: unsafe extern "C" fn(*mut GstElement, c_int) -> c_int,
    gst_object_unref: unsafe extern "C" fn(*mut c_void),
    gst_buffer_new_allocate: unsafe extern "C" fn(*mut c_void, usize, *mut c_void) -> *mut GstBuffer,
    gst_buffer_fill: unsafe extern "C" fn(*mut GstBuffer, usize, *const u8, usize) -> usize,
    gst_app_src_push_buffer: unsafe extern "C" fn(*mut GstElement, *mut GstBuffer) -> c_int,
    gst_app_src_end_of_stream: unsafe extern "C" fn(*mut GstElement) -> c_int,
    pub g_object_get_1: unsafe extern "C" fn(*mut c_void, *const c_char, *mut *mut c_void, *const c_char),
    pub g_object_set_str: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char),
    pub g_object_unref: unsafe extern "C" fn(*mut c_void),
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

                let init_fn: unsafe extern "C" fn(
                    *mut c_int,
                    *mut *mut *mut c_char,
                    *mut *mut c_void,
                ) -> c_int = gst.sym("gst_init_check")?;
                let mut err: *mut c_void = ptr::null_mut();
                if init_fn(ptr::null_mut(), ptr::null_mut(), &mut err) == 0 {
                    return Err("gst_init_check returned false".to_string());
                }

                Ok(Self {
                    gst_init_check: init_fn,
                    gst_element_factory_find: gst.sym("gst_element_factory_find")?,
                    gst_parse_launch: gst.sym("gst_parse_launch")?,
                    gst_bin_get_by_name: gst.sym("gst_bin_get_by_name")?,
                    gst_element_set_state: gst.sym("gst_element_set_state")?,
                    gst_object_unref: gst.sym("gst_object_unref")?,
                    gst_buffer_new_allocate: gst.sym("gst_buffer_new_allocate")?,
                    gst_buffer_fill: gst.sym("gst_buffer_fill")?,
                    gst_app_src_push_buffer: gstapp.sym("gst_app_src_push_buffer")?,
                    gst_app_src_end_of_stream: gstapp.sym("gst_app_src_end_of_stream")?,
                    g_object_get_1: gobj.sym("g_object_get")?,
                    g_object_set_str: gobj.sym("g_object_set")?,
                    g_object_unref: gobj.sym("g_object_unref")?,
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
        for &cand in hw_candidates {
            if self.has_factory(cand) {
                return (cand, true);
            }
        }
        match codec {
            VideoCodec::H264 => ("avdec_h264", false),
            VideoCodec::Hevc => ("avdec_h265", false),
            VideoCodec::Av1 => {
                if self.has_factory("dav1ddec") {
                    ("dav1ddec", false)
                } else {
                    ("av1dec", false)
                }
            }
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
        // Explicit HE-AAC v1 (AOT 5) / HE-AAC v2 (AOT 29) puts extension sample rate first;
        // ADTS header always signals AAC-LC core profile (1) with the core sample rate!
        let adts_profile = if aot == 5 || aot == 29 || aot == 0 {
            1u8
        } else {
            aot.saturating_sub(1) & 0x03
        };
        (adts_profile, f_idx, c_cfg)
    } else {
        (1u8, 3u8, 2u8) // AAC-LC 48 kHz Stereo default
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

#[derive(Debug, Clone, Default)]
pub struct LinuxHudMetrics {
    pub engine_label: String,
    pub video_summary: String,
    pub audio_summary: String,
    pub hdr_format: String,
    pub audio_codec_name: String,
    pub audio_track_index: usize,
    pub rate: f32,
    pub buffered_ms: f64,
    pub bitrate_mbps: f64,
    pub ts_packets: u64,
    pub cc_errors: u64,
    pub startup_ms: Option<u64>,
    pub status_banner: Option<String>,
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
    hdr_preference: Arc<Mutex<String>>,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    audio_tracks: Arc<Mutex<Vec<AudioTrackInfo>>>,
    pub hud: Arc<Mutex<LinuxHudMetrics>>,
    pub pending_paintable: Arc<Mutex<Option<usize>>>,
    worker: Option<JoinHandle<()>>,
}

impl LinuxHybridPlayer {
    pub fn new() -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(false)),
            paused_flag: Arc::new(AtomicBool::new(false)),
            hdr_preference: Arc::new(Mutex::new("auto".to_string())),
            pending_audio_track: Arc::new(Mutex::new(None)),
            audio_tracks: Arc::new(Mutex::new(Vec::new())),
            hud: Arc::new(Mutex::new(LinuxHudMetrics {
                engine_label: "IDLE".to_string(),
                rate: 1.0,
                ..Default::default()
            })),
            pending_paintable: Arc::new(Mutex::new(None)),
            worker: None,
        }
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

    pub fn toggle_pause(&self) -> bool {
        let prev = self.paused_flag.load(Ordering::Relaxed);
        self.paused_flag.store(!prev, Ordering::Relaxed);
        !prev
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        if let Ok(mut t) = self.audio_tracks.lock() {
            t.clear();
        }
        if let Ok(mut h) = self.hud.lock() {
            h.engine_label = "IDLE".to_string();
            h.hdr_format.clear();
            h.audio_codec_name.clear();
            h.audio_track_index = 0;
        }
    }

    pub fn play(
        &mut self,
        url: String,
        user_agent: Option<String>,
        referer: Option<String>,
    ) {
        self.stop();
        self.stop_flag = Arc::new(AtomicBool::new(false));
        self.paused_flag.store(false, Ordering::Relaxed);
        if let Ok(mut slot) = self.pending_audio_track.lock() {
            *slot = None;
        }

        let stop = Arc::clone(&self.stop_flag);
        let paused = Arc::clone(&self.paused_flag);
        let hdr_pref = Arc::clone(&self.hdr_preference);
        let pending_track = Arc::clone(&self.pending_audio_track);
        let tracks_out = Arc::clone(&self.audio_tracks);
        let hud = Arc::clone(&self.hud);
        let paintable_slot = Arc::clone(&self.pending_paintable);

        self.worker = thread::Builder::new()
            .name("ferrite-linux-gst".to_string())
            .spawn(move || {
                run_gst_hybrid_worker(
                    url,
                    user_agent,
                    referer,
                    stop,
                    paused,
                    hdr_pref,
                    pending_track,
                    tracks_out,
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

unsafe fn push_slice_to_appsrc(api: &GstApi, appsrc: *mut GstElement, bytes: &[u8]) {
    if appsrc.is_null() || bytes.is_null_or_empty() {
        return;
    }
    let buf = (api.gst_buffer_new_allocate)(ptr::null_mut(), bytes.len(), ptr::null_mut());
    if !buf.is_null() {
        (api.gst_buffer_fill)(buf, 0, bytes.as_ptr(), bytes.len());
        // Note: gst_app_src_push_buffer takes ownership of `buf`!
        let _ = (api.gst_app_src_push_buffer)(appsrc, buf);
    }
}

trait SliceExt {
    fn is_null_or_empty(&self) -> bool;
}
impl SliceExt for [u8] {
    fn is_null_or_empty(&self) -> bool {
        self.is_empty()
    }
}

unsafe fn build_rust_appsrc_graph(
    api: &GstApi,
    v_codec: VideoCodec,
    a_codec: Option<AudioCodec>,
    lpcm_rate: u32,
    lpcm_channels: u8,
    paintable_slot: &Mutex<Option<usize>>,
) -> Result<(ActiveGstGraph, String), String> {
    let parser = match v_codec {
        VideoCodec::H264 => "h264parse",
        VideoCodec::Hevc => "h265parse",
        VideoCodec::Av1 => "av1parse",
    };
    let (dec_elem, is_hw) = api.select_best_video_decoder(v_codec);
    let use_gtk4_sink = api.has_factory("gtk4paintablesink");
    let vsink = if use_gtk4_sink {
        "gtk4paintablesink name=vsink"
    } else {
        "autovideosink name=vsink sync=true"
    };

    let audio_branch: String = match a_codec {
        Some(AudioCodec::AacLc)
        | Some(AudioCodec::HeAacV1)
        | Some(AudioCodec::HeAacV2)
        | Some(AudioCodec::AacLatm) => {
            " appsrc name=asrc is-live=true do-timestamp=true format=time ! aacparse ! decodebin ! audioconvert ! audioresample ! autoaudiosink".to_string()
        }
        Some(AudioCodec::Ac3) | Some(AudioCodec::Eac3) | Some(AudioCodec::Eac3Atmos) => {
            " appsrc name=asrc is-live=true do-timestamp=true format=time ! ac3parse ! decodebin ! audioconvert ! audioresample ! autoaudiosink".to_string()
        }
        Some(AudioCodec::Mp2) | Some(AudioCodec::Mp3) => {
            " appsrc name=asrc is-live=true do-timestamp=true format=time ! mpegaudioparse ! decodebin ! audioconvert ! audioresample ! autoaudiosink".to_string()
        }
        Some(AudioCodec::Dts) | Some(AudioCodec::DtsHd) => {
            if api.has_factory("dcaparse") {
                " appsrc name=asrc is-live=true do-timestamp=true format=time ! dcaparse ! decodebin ! audioconvert ! audioresample ! autoaudiosink".to_string()
            } else {
                " appsrc name=asrc is-live=true do-timestamp=true format=time ! decodebin ! audioconvert ! audioresample ! autoaudiosink".to_string()
            }
        }
        Some(AudioCodec::Flac) => {
            if api.has_factory("flacparse") {
                " appsrc name=asrc is-live=true do-timestamp=true format=time ! flacparse ! decodebin ! audioconvert ! audioresample ! autoaudiosink".to_string()
            } else {
                " appsrc name=asrc is-live=true do-timestamp=true format=time ! decodebin ! audioconvert ! audioresample ! autoaudiosink".to_string()
            }
        }
        Some(AudioCodec::Opus) => {
            let sr = lpcm_rate.max(48_000);
            let ch = lpcm_channels.max(2);
            format!(
                " appsrc name=asrc is-live=true do-timestamp=true format=time caps=\"audio/x-opus,channel-mapping-family=(int)0,rate=(int){},channels=(int){}\" ! decodebin ! audioconvert ! audioresample ! autoaudiosink",
                sr, ch
            )
        }
        Some(AudioCodec::Lpcm) => {
            let sr = lpcm_rate.max(8_000);
            let ch = lpcm_channels.max(1);
            format!(
                " appsrc name=asrc is-live=true do-timestamp=true format=time caps=\"audio/x-raw,format=(string)S16LE,layout=(string)interleaved,rate=(int){},channels=(int){}\" ! audioconvert ! audioresample ! autoaudiosink",
                sr, ch
            )
        }
        Some(AudioCodec::Ac4) | Some(AudioCodec::TrueHd) => {
            " appsrc name=asrc is-live=true do-timestamp=true format=time ! decodebin ! audioconvert ! audioresample ! autoaudiosink".to_string()
        }
        None => String::new(),
    };

    let launch_desc = format!(
        "appsrc name=vsrc is-live=true do-timestamp=true format=time ! {} ! {} ! videoconvert ! {}{}",
        parser, dec_elem, vsink, audio_branch
    );
    let launch_c = CString::new(launch_desc).unwrap();
    let mut err: *mut c_void = ptr::null_mut();
    let pipeline = (api.gst_parse_launch)(launch_c.as_ptr(), &mut err);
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
                ptr::null(),
            );
            if !paintable_ptr.is_null() {
                if let Ok(mut slot) = paintable_slot.lock() {
                    *slot = Some(paintable_ptr as usize);
                }
            }
            (api.gst_object_unref)(sink_el as *mut c_void);
        }
    }

    (api.gst_element_set_state)(pipeline, GST_STATE_PLAYING);
    let engine_badge = if is_hw {
        format!("RUST + {} (VA-API/HW)", dec_elem.to_uppercase())
    } else {
        format!("RUST + {} (GST)", dec_elem.to_uppercase())
    };

    Ok((
        ActiveGstGraph {
            pipeline,
            vsrc,
            asrc,
        },
        engine_badge,
    ))
}

fn run_gst_hybrid_worker(
    url: String,
    user_agent: Option<String>,
    referer: Option<String>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    hdr_pref_arc: Arc<Mutex<String>>,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    audio_tracks_out: Arc<Mutex<Vec<AudioTrackInfo>>>,
    hud_arc: Arc<Mutex<LinuxHudMetrics>>,
    paintable_slot: Arc<Mutex<Option<usize>>>,
) {
    let Ok(api) = GstApi::get() else {
        if let Ok(mut h) = hud_arc.lock() {
            h.status_banner = Some("GStreamer 1.0 runtime libraries not found".to_string());
        }
        return;
    };

    let start_time = Instant::now();
    let route = probe_stream(&url, None, &[]);
    let mut session = TsMediaSession::new(&url, 550.0);
    let mut graph = ActiveGstGraph {
        pipeline: ptr::null_mut(),
        vsrc: ptr::null_mut(),
        asrc: ptr::null_mut(),
    };
    let mut active_vcodec: Option<VideoCodec> = None;
    let mut active_acodec: Option<AudioCodec> = None;
    let mut active_sample_rate: u32 = 48_000;
    let mut active_channels: u8 = 2;
    let mut param_sets: Vec<Vec<u8>> = Vec::new();
    let mut aac_asc: Vec<u8> = Vec::new();
    let mut first_keyframe = false;
    let mut was_paused = false;
    let mut last_tick = Instant::now();
    let mut last_bytes = 0u64;
    let _ = c_uint::MAX;

    if let Ok(mut h) = hud_arc.lock() {
        h.engine_label = "RUST + GSTREAMER".to_string();
        h.video_summary = "Probing stream…".to_string();
        h.audio_summary = "—".to_string();
        h.hdr_format.clear();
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

        for ev in events {
            match ev {
                PipelineEvent::VideoFrame(vf) => {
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
                        if let Ok(mut h) = hud_arc.lock() {
                            h.hdr_format = badge;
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
                                active_acodec,
                                active_sample_rate,
                                active_channels,
                                &paintable_slot,
                            ) {
                                Ok((g, badge)) => {
                                    graph = g;
                                    if let Ok(mut h) = hud_arc.lock() {
                                        h.engine_label = badge;
                                    }
                                }
                                Err(_) => return Some("gst_appsrc_build_failed".to_string()),
                            }
                        }
                    }

                    if vf.codec == VideoCodec::Av1 {
                        // AV1 expects raw OBUs (prepend Sequence Header OBU on keyframes if absent)
                        let has_seq_hdr = vf
                            .avcc_hvcc_data
                            .first()
                            .map_or(false, |b0| ((b0 >> 3) & 0x0F) == 1);
                        if vf.is_keyframe && !has_seq_hdr && !param_sets.is_empty() {
                            let mut obus =
                                Vec::with_capacity(param_sets[0].len() + vf.avcc_hvcc_data.len());
                            obus.extend_from_slice(&param_sets[0]);
                            obus.extend_from_slice(&vf.avcc_hvcc_data);
                            unsafe {
                                push_slice_to_appsrc(api, graph.vsrc, &obus);
                            }
                        } else {
                            unsafe {
                                push_slice_to_appsrc(api, graph.vsrc, &vf.avcc_hvcc_data);
                            }
                        }
                    } else {
                        let annex_b =
                            avcc_to_annex_b(&param_sets, &vf.avcc_hvcc_data, vf.is_keyframe);
                        unsafe {
                            push_slice_to_appsrc(api, graph.vsrc, &annex_b);
                        }
                    }

                    if vf.is_keyframe && !first_keyframe {
                        first_keyframe = true;
                        if let Ok(mut h) = hud_arc.lock() {
                            h.startup_ms = Some(start_time.elapsed().as_millis() as u64);
                        }
                    }
                }
                PipelineEvent::AudioFrame(af) => {
                    if let Some(fmt) = &af.new_format {
                        aac_asc = fmt.magic_cookie.clone();
                        active_sample_rate = fmt.sample_rate;
                        active_channels = fmt.channels;
                        if let Ok(mut h) = hud_arc.lock() {
                            h.audio_codec_name = af.codec.display_name().to_string();
                            h.audio_summary = format!(
                                "{} · {} kHz · {}ch",
                                af.codec.display_name(),
                                fmt.sample_rate / 1000,
                                fmt.channels
                            );
                        }
                    }
                    if active_acodec != Some(af.codec) {
                        active_acodec = Some(af.codec);
                        if let Some(vc) = active_vcodec {
                            unsafe {
                                graph.teardown(api);
                                if let Ok((g, badge)) = build_rust_appsrc_graph(
                                    api,
                                    vc,
                                    active_acodec,
                                    active_sample_rate,
                                    active_channels,
                                    &paintable_slot,
                                ) {
                                    graph = g;
                                    if let Ok(mut h) = hud_arc.lock() {
                                        h.engine_label = badge;
                                    }
                                }
                            }
                        }
                    }

                    unsafe {
                        match af.codec {
                            AudioCodec::AacLc | AudioCodec::HeAacV1 | AudioCodec::HeAacV2 => {
                                let adts = wrap_raw_aac_in_adts(&aac_asc, &af.data);
                                push_slice_to_appsrc(api, graph.asrc, &adts);
                            }
                            AudioCodec::Flac if !aac_asc.is_empty() && af.new_format.is_some() => {
                                let mut with_hdr =
                                    Vec::with_capacity(aac_asc.len() + af.data.len());
                                with_hdr.extend_from_slice(&aac_asc);
                                with_hdr.extend_from_slice(&af.data);
                                push_slice_to_appsrc(api, graph.asrc, &with_hdr);
                            }
                            _ => {
                                push_slice_to_appsrc(api, graph.asrc, &af.data);
                            }
                        }
                    }
                }
                PipelineEvent::FallbackToNativePlayer(reason) => {
                    return Some(reason.as_code_str().to_string());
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
            if let Ok(mut tracks) = audio_tracks_out.lock() {
                *tracks = sess.audio_tracks().to_vec();
            }
            if let Ok(mut h) = hud_arc.lock() {
                h.rate = if now_paused { 0.0 } else { rec_rate };
                h.buffered_ms = 550.0;
                h.bitrate_mbps = mbps;
                h.ts_packets = ds.packets_processed;
                h.cc_errors = ds.cc_discontinuities;
                h.audio_track_index = sess.selected_audio_track();
            }
        }
        None
    };

    let mut fallback_reason: Option<String> = None;

    match route {
        EngineRoute::RustPipeline(ContainerFormat::UdpRtp) => {
            match UdpEndpoint::parse(&url).and_then(|ep| ep.bind_socket().map_err(|e| e.to_string())) {
                Ok(sock) => {
                    let mut buf = [0u8; 65_536];
                    while !stop.load(Ordering::Relaxed) {
                        match sock.recv(&mut buf) {
                            Ok(n) if n > 0 => {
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
                                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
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
            let mut tracker = HlsLiveTracker::new(2);
            let mut manifest_url = url.clone();
            while !stop.load(Ordering::Relaxed) {
                match http_get_bytes(
                    &manifest_url,
                    user_agent.as_deref(),
                    referer.as_deref(),
                    12_000,
                ) {
                    Ok(bytes) => {
                        let text = String::from_utf8_lossy(&bytes);
                        match parse_hls_manifest(&manifest_url, &text) {
                            HlsManifest::Master(vars) => {
                                let pref_code = hdr_pref_arc
                                    .lock()
                                    .map(|s| s.clone())
                                    .unwrap_or_else(|_| "auto".to_string());
                                if let Some(best) = select_best_variant_with_hdr(
                                    &vars,
                                    0,
                                    HdrPreference::from_code(&pref_code),
                                ) {
                                    manifest_url = best.uri.clone();
                                    continue;
                                } else {
                                    fallback_reason = Some("empty_hls_master".to_string());
                                    break;
                                }
                            }
                            HlsManifest::Media(media) => {
                                if media.is_encrypted {
                                    fallback_reason = Some("encrypted_hls".to_string());
                                    break;
                                }
                                if media.has_fmp4_init_map {
                                    fallback_reason = Some("fmp4_hls".to_string());
                                    break;
                                }
                                tracker.ingest_playlist(&media);
                                while let Some(seg) = tracker.pop_next_segment() {
                                    if stop.load(Ordering::Relaxed) {
                                        break;
                                    }
                                    if let Ok(seg_bytes) = http_get_bytes(
                                        &seg.uri,
                                        user_agent.as_deref(),
                                        referer.as_deref(),
                                        12_000,
                                    ) {
                                        session.notify_segment_boundary(seg.discontinuity);
                                        let evs = session.push_chunk(&seg_bytes);
                                        if let Some(fb) = handle_events(&evs, &mut session) {
                                            fallback_reason = Some(fb);
                                            break;
                                        }
                                        let fl = session.flush();
                                        if let Some(fb) = handle_events(&fl, &mut session) {
                                            fallback_reason = Some(fb);
                                            break;
                                        }
                                    }
                                }
                                if fallback_reason.is_some() || media.is_endlist {
                                    break;
                                }
                                let sleep_ms = (media.target_duration_secs * 650.0).max(400.0) as u64;
                                thread::sleep(Duration::from_millis(sleep_ms));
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
            let res = http_stream_chunks(
                &url,
                user_agent.as_deref(),
                referer.as_deref(),
                0,
                &stop,
                |chunk| {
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

    // Automatic GStreamer `playbin3` / `playbin` fallback for encrypted HLS, fMP4, DASH, or MP4 VOD!
    if let Some(reason) = fallback_reason {
        if !stop.load(Ordering::Relaxed) {
            unsafe {
                let bin_name = if api.has_factory("playbin3") {
                    "playbin3"
                } else {
                    "playbin"
                };
                let launch = CString::new(bin_name).unwrap();
                let mut err: *mut c_void = ptr::null_mut();
                let pb = (api.gst_parse_launch)(launch.as_ptr(), &mut err);
                if !pb.is_null() {
                    let uri_prop = CString::new("uri").unwrap();
                    if let Ok(url_c) = CString::new(url.as_str()) {
                        (api.g_object_set_str)(
                            pb as *mut c_void,
                            uri_prop.as_ptr(),
                            url_c.as_ptr(),
                            ptr::null(),
                        );
                    }
                    (api.gst_element_set_state)(pb, GST_STATE_PLAYING);
                    if let Ok(mut h) = hud_arc.lock() {
                        h.engine_label = format!("GSTREAMER {} ({})", bin_name.to_uppercase(), reason);
                        h.video_summary = "Native GStreamer Fallback".to_string();
                        h.startup_ms = Some(start_time.elapsed().as_millis() as u64);
                    }
                    while !stop.load(Ordering::Relaxed) {
                        thread::sleep(Duration::from_millis(100));
                    }
                    (api.gst_element_set_state)(pb, GST_STATE_NULL);
                    (api.gst_object_unref)(pb as *mut c_void);
                }
            }
        }
    }
}
