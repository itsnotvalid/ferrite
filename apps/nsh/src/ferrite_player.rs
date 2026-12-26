//! Ferrite native playback component registered with NSH (`ferrite.player`).
//!
//! Renders video inside a `gtk4::Picture` hosted across NSH's `NativeComponent`
//! boundary using GStreamer `gtk4paintablesink` (created and finalized on the GTK
//! main thread so `GstGtk4Paintable` supports DMABuf/GLMemory/MemoryTexture on
//! both X11 and Wayland without GTK 4's `GtkGstMediaFile` teardown bugs).
//!
//! Stream routing, custom HTTP headers (`User-Agent` / `Referer`), multi-route
//! failover, network/proxy policy, and live MPEG-TS / HLS / UDP demuxing use
//! Ferrite's own `ferrite-core`, `ferrite-media`, and `curl_net` modules.

mod mpv;

use std::{
    collections::HashSet,
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    io::ErrorKind,
    ptr,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use ferrite_core::{
    IpStackMode, NetworkPolicy, ParsedHttpUrl, ProxyConfig, ProxyRoutingMode, SmartRouter,
    StreamRoute,
};
use crate::gst_common::{
    avcc_to_annex_b, hardware_decoders, is_local_media_uri, path_to_file_uri, playbin_for_uri,
    pts_90k_to_gst_ns, wrap_raw_aac_in_adts,
};
use ferrite_media::{
    AudioCodec, ContainerFormat, EngineRoute, HdrPreference, HlsLiveTracker, HlsManifest,
    IpFamilyPreference, PipelineEvent, SubtitleCue, SubtitleFormat, TsMediaSession, UdpEndpoint,
    VideoCodec, parse_hls_manifest, parse_hls_subtitle_renditions, probe_stream,
    select_best_variant_with_options,
};
use gtk4::{
    self as gtk, gdk,
    glib::{self, translate::FromGlibPtrFull},
    prelude::*,
};
use nsh_core::JsonValue;
use nsh_platform_linux::{ComponentContext, NativeComponent};
use serde_json::json;

use crate::{
    curl_net::{http_get_bytes_with_policy, http_stream_chunks_with_policy},
    dl::SharedLib,
};

pub const COMPONENT_NAME: &str = "ferrite.player";

type GstElement = c_void;
type GstBuffer = c_void;
type GstBus = c_void;
type GstMessage = c_void;

const GST_STATE_CHANGE_FAILURE: c_int = 0;
const GST_STATE_NULL: c_int = 1;
const GST_STATE_PAUSED: c_int = 3;
const GST_STATE_PLAYING: c_int = 4;

const GST_FORMAT_TIME: c_int = 3;
const GST_SEEK_FLAG_FLUSH: c_int = 1;
const GST_SEEK_FLAG_ACCURATE: c_int = 2;
const GST_SEEK_TYPE_NONE: c_int = 0;
const GST_SEEK_TYPE_SET: c_int = 1;

const GST_MESSAGE_EOS: c_int = 1 << 0;
const GST_MESSAGE_ERROR: c_int = 1 << 1;

const GST_CLOCK_TIME_NONE: u64 = u64::MAX;
const MAX_HLS_MASTER_REDIRECTS: usize = 5;

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *mut c_char,
}

#[repr(C)]
struct GstMessageHeader {
    gtype: usize,
    refcount: c_int,
    lockstate: c_int,
    flags: c_uint,
    copy_fn: *mut c_void,
    dispose_fn: *mut c_void,
    free_fn: *mut c_void,
    priv_uint: c_uint,
    priv_pointer: *mut c_void,
    msg_type: c_int,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::offset_of!(GstMessageHeader, msg_type) == 64);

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

struct GstApi {
    _glib: SharedLib,
    _gobj: SharedLib,
    _gst: SharedLib,
    _gstapp: SharedLib,
    gst_element_factory_find: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    gst_element_factory_make: unsafe extern "C" fn(*const c_char, *const c_char) -> *mut GstElement,
    gst_parse_launch: unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> *mut GstElement,
    gst_bin_get_by_name: unsafe extern "C" fn(*mut GstElement, *const c_char) -> *mut GstElement,
    gst_bin_add: unsafe extern "C" fn(*mut GstElement, *mut GstElement) -> c_int,
    gst_bin_remove: unsafe extern "C" fn(*mut GstElement, *mut GstElement) -> c_int,
    gst_element_link: unsafe extern "C" fn(*mut GstElement, *mut GstElement) -> c_int,
    gst_element_set_state: unsafe extern "C" fn(*mut GstElement, c_int) -> c_int,
    gst_element_get_state: unsafe extern "C" fn(*mut GstElement, *mut c_int, *mut c_int, u64) -> c_int,
    gst_element_get_bus: unsafe extern "C" fn(*mut GstElement) -> *mut GstBus,
    gst_bus_pop_filtered: unsafe extern "C" fn(*mut GstBus, c_int) -> *mut GstMessage,
    gst_message_parse_error:
        unsafe extern "C" fn(*mut GstMessage, *mut *mut GError, *mut *mut c_char),
    gst_mini_object_unref: unsafe extern "C" fn(*mut c_void),
    gst_element_seek: Option<
        unsafe extern "C" fn(*mut GstElement, f64, c_int, c_int, c_int, i64, c_int, i64) -> c_int,
    >,
    gst_element_seek_simple: Option<unsafe extern "C" fn(*mut GstElement, c_int, c_int, i64) -> c_int>,
    gst_element_query_position: Option<unsafe extern "C" fn(*mut GstElement, c_int, *mut i64) -> c_int>,
    gst_element_query_duration: Option<unsafe extern "C" fn(*mut GstElement, c_int, *mut i64) -> c_int>,
    gst_object_ref_sink: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    gst_object_unref: unsafe extern "C" fn(*mut c_void),
    gst_buffer_new_allocate: unsafe extern "C" fn(*mut c_void, usize, *mut c_void) -> *mut GstBuffer,
    gst_buffer_fill: unsafe extern "C" fn(*mut GstBuffer, usize, *const u8, usize) -> usize,
    gst_app_src_push_buffer: unsafe extern "C" fn(*mut GstElement, *mut GstBuffer) -> c_int,
    gst_app_src_end_of_stream: unsafe extern "C" fn(*mut GstElement) -> c_int,
    g_object_get: unsafe extern "C" fn(*mut c_void, *const c_char, ...),
    g_object_set: unsafe extern "C" fn(*mut c_void, *const c_char, ...),
    g_error_free: unsafe extern "C" fn(*mut c_void),
    g_free: unsafe extern "C" fn(*mut c_void),
}

static GST_API: OnceLock<Result<GstApi, String>> = OnceLock::new();

impl GstApi {
    fn get() -> Result<&'static Self, String> {
        GST_API
            .get_or_init(|| unsafe {
                let glib = SharedLib::open_any(&["libglib-2.0.so.0", "libglib-2.0.so"])?;
                let gobj = SharedLib::open_any(&["libgobject-2.0.so.0", "libgobject-2.0.so"])?;
                let gst = SharedLib::open_any(&["libgstreamer-1.0.so.0", "libgstreamer-1.0.so"])?;
                let gstapp = SharedLib::open_any(&["libgstapp-1.0.so.0", "libgstapp-1.0.so"])?;

                let g_error_free: unsafe extern "C" fn(*mut c_void) = glib.sym("g_error_free")?;
                let g_free: unsafe extern "C" fn(*mut c_void) = glib.sym("g_free")?;
                let init_fn: unsafe extern "C" fn(
                    *mut c_int,
                    *mut *mut *mut c_char,
                    *mut *mut c_void,
                ) -> c_int = gst.sym("gst_init_check")?;
                let mut err: *mut c_void = ptr::null_mut();
                if init_fn(ptr::null_mut(), ptr::null_mut(), &mut err) == 0 {
                    if !err.is_null() {
                        g_error_free(err);
                    }
                    return Err("gst_init_check failed".to_string());
                }

                Ok(Self {
                    gst_element_factory_find: gst.sym("gst_element_factory_find")?,
                    gst_element_factory_make: gst.sym("gst_element_factory_make")?,
                    gst_parse_launch: gst.sym("gst_parse_launch")?,
                    gst_bin_get_by_name: gst.sym("gst_bin_get_by_name")?,
                    gst_bin_add: gst.sym("gst_bin_add")?,
                    gst_bin_remove: gst.sym("gst_bin_remove")?,
                    gst_element_link: gst.sym("gst_element_link")?,
                    gst_element_set_state: gst.sym("gst_element_set_state")?,
                    gst_element_get_state: gst.sym("gst_element_get_state")?,
                    gst_element_get_bus: gst.sym("gst_element_get_bus")?,
                    gst_bus_pop_filtered: gst.sym("gst_bus_pop_filtered")?,
                    gst_message_parse_error: gst.sym("gst_message_parse_error")?,
                    gst_mini_object_unref: gst.sym("gst_mini_object_unref")?,
                    gst_element_seek: gst.sym("gst_element_seek").ok(),
                    gst_element_seek_simple: gst.sym("gst_element_seek_simple").ok(),
                    gst_element_query_position: gst.sym("gst_element_query_position").ok(),
                    gst_element_query_duration: gst.sym("gst_element_query_duration").ok(),
                    gst_object_ref_sink: gst.sym("gst_object_ref_sink")?,
                    gst_object_unref: gst.sym("gst_object_unref")?,
                    gst_buffer_new_allocate: gst.sym("gst_buffer_new_allocate")?,
                    gst_buffer_fill: gst.sym("gst_buffer_fill")?,
                    gst_app_src_push_buffer: gstapp.sym("gst_app_src_push_buffer")?,
                    gst_app_src_end_of_stream: gstapp.sym("gst_app_src_end_of_stream")?,
                    g_object_get: gobj.sym("g_object_get")?,
                    g_object_set: gobj.sym("g_object_set")?,
                    g_error_free,
                    g_free,
                    _glib: glib,
                    _gobj: gobj,
                    _gst: gst,
                    _gstapp: gstapp,
                })
            })
            .as_ref()
            .map_err(|e| e.clone())
    }

    fn has_factory(&self, name: &str) -> bool {
        let Ok(cs) = CString::new(name) else {
            return false;
        };
        unsafe {
            let f = (self.gst_element_factory_find)(cs.as_ptr());
            if !f.is_null() {
                (self.gst_object_unref)(f);
                true
            } else {
                false
            }
        }
    }

    fn video_decoder_candidates(&self, codec: VideoCodec, decode_mode: &str) -> Vec<(&'static str, bool)> {
        let sw_candidates: &[&str] = match codec {
            VideoCodec::H264 => &["avdec_h264", "openh264dec"],
            VideoCodec::Hevc => &["avdec_h265"],
            VideoCodec::Av1 => &["dav1ddec", "av1dec"],
        };
        let mut out = Vec::new();
        if !decode_mode.eq_ignore_ascii_case("software") {
            for &cand in hardware_decoders(codec) {
                if self.has_factory(cand) {
                    out.push((cand, true));
                }
            }
        }
        if !decode_mode.eq_ignore_ascii_case("hardware") {
            for &cand in sw_candidates {
                if self.has_factory(cand) {
                    out.push((cand, false));
                }
            }
        }
        out
    }

    unsafe fn take_gerror_message(&self, err: *mut c_void) -> Option<String> {
        if err.is_null() {
            return None;
        }
        let gerr = err as *mut GError;
        let msg = unsafe {
            if !(*gerr).message.is_null() {
                CStr::from_ptr((*gerr).message).to_string_lossy().into_owned()
            } else {
                "GStreamer error".to_string()
            }
        };
        unsafe {
            (self.g_error_free)(err);
        }
        Some(msg)
    }

    unsafe fn parse_bus_error(&self, msg: *mut GstMessage, fallback: &str) -> String {
        let mut gerr: *mut GError = ptr::null_mut();
        let mut dbg: *mut c_char = ptr::null_mut();
        unsafe {
            (self.gst_message_parse_error)(msg, &mut gerr, &mut dbg);
        }
        let text = if !gerr.is_null() && unsafe { !(*gerr).message.is_null() } {
            unsafe { CStr::from_ptr((*gerr).message).to_string_lossy().into_owned() }
        } else {
            fallback.to_string()
        };
        unsafe {
            if !gerr.is_null() {
                (self.g_error_free)(gerr as *mut c_void);
            }
            if !dbg.is_null() {
                (self.g_free)(dbg as *mut c_void);
            }
        }
        text
    }
}

/// Owned strong reference to a GStreamer element (floating ref sunk at creation).
/// Elements carrying GTK/GDK state (`main_thread_unref = true`) are always unref'd
/// back on the default GLib/GTK main context to keep GDK/GL finalization main-thread safe.
struct OwnedGstElement {
    api: &'static GstApi,
    ptr: *mut GstElement,
    main_thread_unref: bool,
}

unsafe impl Send for OwnedGstElement {}

impl OwnedGstElement {
    unsafe fn from_floating(
        api: &'static GstApi,
        raw: *mut GstElement,
        main_thread_unref: bool,
    ) -> Option<Self> {
        if raw.is_null() {
            return None;
        }
        unsafe {
            (api.gst_object_ref_sink)(raw as *mut c_void);
        }
        Some(Self {
            api,
            ptr: raw,
            main_thread_unref,
        })
    }

    fn as_ptr(&self) -> *mut GstElement {
        self.ptr
    }
}

impl Drop for OwnedGstElement {
    fn drop(&mut self) {
        if self.ptr.is_null() {
            return;
        }
        let ptr_addr = self.ptr as usize;
        let api = self.api;
        self.ptr = ptr::null_mut();
        if self.main_thread_unref && !gtk::is_initialized_main_thread() {
            glib::MainContext::default().invoke(move || unsafe {
                (api.gst_object_unref)(ptr_addr as *mut c_void);
            });
        } else {
            unsafe {
                (api.gst_object_unref)(ptr_addr as *mut c_void);
            }
        }
    }
}

/// Must be called on the GTK main thread (enforced by `gstreamer1.0-gtk4` 0.13+).
fn create_gtk4_sink_on_main_thread() -> Result<(OwnedGstElement, gdk::Paintable), String> {
    let api = GstApi::get()?;
    if !api.has_factory("gtk4paintablesink") {
        return Err("GStreamer gtk4paintablesink plugin is not installed.".to_string());
    }
    let factory_c = CString::new("gtk4paintablesink").unwrap();
    let sink = unsafe {
        let raw = (api.gst_element_factory_make)(factory_c.as_ptr(), ptr::null());
        OwnedGstElement::from_floating(api, raw, true)
            .ok_or_else(|| "Cannot create GStreamer gtk4paintablesink.".to_string())?
    };
    let prop_c = CString::new("paintable").unwrap();
    let mut paintable_ptr: *mut c_void = ptr::null_mut();
    unsafe {
        (api.g_object_get)(
            sink.as_ptr() as *mut c_void,
            prop_c.as_ptr(),
            &mut paintable_ptr,
            ptr::null::<c_void>(),
        );
    }
    if paintable_ptr.is_null() {
        return Err("gtk4paintablesink did not return a GdkPaintable.".to_string());
    }
    let paintable =
        unsafe { gdk::Paintable::from_glib_full(paintable_ptr as *mut gtk::gdk::ffi::GdkPaintable) };
    Ok((sink, paintable))
}

/// Process-wide serialized teardown queue so `FerriteVideoComponent::drop` NEVER
/// blocks the GTK main thread (preventing AB-BA deadlocks with `gtk4paintablesink`
/// main-context dispatches and keeping UI responsive during slow network aborts).
struct GlobalTeardown {
    tx: Mutex<mpsc::Sender<JoinHandle<()>>>,
}

static GLOBAL_TEARDOWN: OnceLock<GlobalTeardown> = OnceLock::new();

fn enqueue_teardown(handle: JoinHandle<()>) {
    let queue = GLOBAL_TEARDOWN.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<JoinHandle<()>>();
        let _ = thread::Builder::new()
            .name("ferrite-teardown".to_string())
            .spawn(move || {
                while let Ok(worker) = rx.recv() {
                    let _ = worker.join();
                }
            });
        GlobalTeardown { tx: Mutex::new(tx) }
    });
    if let Ok(tx) = queue.tx.lock() {
        if let Err(err) = tx.send(handle) {
            let _ = err.0;
        }
    }
}

static GLOBAL_ROUTER: OnceLock<SmartRouter> = OnceLock::new();

fn shared_router() -> SmartRouter {
    GLOBAL_ROUTER.get_or_init(SmartRouter::new).clone()
}

struct PlaybackControls {
    archive: bool,
    live: bool,
    prefer_mpv: bool,
    mpv_active: AtomicBool,
    frame: Mutex<Option<mpv::Frame>>,
    stop: AtomicBool,
    paused: AtomicBool,
    muted: AtomicBool,
    volume_bits: AtomicU64,
    video_width: AtomicU32,
    video_height: AtomicU32,
    pending_seek_ms: Mutex<Option<u64>>,
    next_audio: AtomicBool,
    next_subtitle: AtomicBool,
}

impl PlaybackControls {
    fn new(paused: bool, muted: bool, volume: f64, archive: bool) -> Self {
        Self {
            archive,
            live: false,
            prefer_mpv: false,
            mpv_active: AtomicBool::new(false),
            frame: Mutex::new(None),
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(paused),
            muted: AtomicBool::new(muted),
            volume_bits: AtomicU64::new(volume.clamp(0.0, 1.0).to_bits()),
            video_width: AtomicU32::new(0),
            video_height: AtomicU32::new(0),
            pending_seek_ms: Mutex::new(None),
            next_audio: AtomicBool::new(false),
            next_subtitle: AtomicBool::new(false),
        }
    }

    fn volume(&self) -> f64 {
        f64::from_bits(self.volume_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }
}

struct ActiveSession {
    generation: u64,
    controls: Arc<PlaybackControls>,
    worker: Option<JoinHandle<()>>,
    size_signal: Option<(gdk::Paintable, glib::SignalHandlerId)>,
}

pub struct FerriteVideoComponent {
    ctx: ComponentContext,
    picture: gtk::Picture,
    active_generation: Arc<AtomicU64>,
    paused: bool,
    muted: bool,
    volume: f64,
    active: Option<ActiveSession>,
}

pub fn create_component(ctx: ComponentContext) -> Box<dyn NativeComponent> {
    let picture = gtk::Picture::new();
    picture.set_can_shrink(true);
    picture.set_can_target(false);
    picture.set_focusable(false);
    picture.set_content_fit(gtk::ContentFit::Contain);
    Box::new(FerriteVideoComponent {
        ctx,
        picture,
        active_generation: Arc::new(AtomicU64::new(0)),
        paused: false,
        muted: false,
        volume: 1.0,
        active: None,
    })
}

impl FerriteVideoComponent {
    fn stop_active(&mut self, clear_picture: bool) {
        if let Some(mut session) = self.active.take() {
            session.controls.muted.store(true, Ordering::Relaxed);
            session.controls.stop.store(true, Ordering::Release);
            if let Some((paintable, handler)) = session.size_signal.take() {
                paintable.disconnect(handler);
            }
            if let Some(worker) = session.worker.take() {
                enqueue_teardown(worker);
            }
        }
        if clear_picture {
            self.picture.set_paintable(None::<&gdk::Paintable>);
        }
    }

    fn apply_resize_mode(&self, mode: &str) {
        let fit = match mode {
            "cover" => gtk::ContentFit::Cover,
            "stretch" => gtk::ContentFit::Fill,
            "center" | "scale-down" => gtk::ContentFit::ScaleDown,
            _ => gtk::ContentFit::Contain,
        };
        self.picture.set_content_fit(fit);
    }

    fn start_request(&mut self, req: &JsonValue) {
        let Some(generation) = req.get("generation").and_then(JsonValue::as_u64) else {
            self.stop_active(true);
            return;
        };
        if let Some(mode) = req.get("resizeMode").and_then(JsonValue::as_str) {
            self.apply_resize_mode(mode);
        }
        if self.active.as_ref().is_some_and(|a| a.generation == generation) {
            return;
        }
        if let Some(p) = req.get("paused").and_then(JsonValue::as_bool) {
            self.paused = p;
        }
        if let Some(m) = req.get("muted").and_then(JsonValue::as_bool) {
            self.muted = m;
        }
        if let Some(v) = req.get("volume").and_then(JsonValue::as_f64) {
            self.volume = v.clamp(0.0, 1.0);
        }

        self.stop_active(false);
        self.active_generation.store(generation, Ordering::Release);

        let routes = parse_routes(req);
        if routes.is_empty() {
            self.picture.set_paintable(None::<&gdk::Paintable>);
            self.ctx.emit(
                "error",
                json!({
                    "generation": generation,
                    "message": "No valid media source was supplied.",
                }),
            );
            return;
        }
        let preferred_idx = req
            .get("preferredRoute")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0) as usize;
        let decode_mode = req
            .get("decodeMode")
            .and_then(JsonValue::as_str)
            .unwrap_or("auto")
            .to_string();
        let policy = parse_network_policy(req.get("networkPolicy"));

        let (sink, paintable) = match create_gtk4_sink_on_main_thread() {
            Ok(pair) => pair,
            Err(message) => {
                self.picture.set_paintable(None::<&gdk::Paintable>);
                self.ctx.emit(
                    "error",
                    json!({
                        "generation": generation,
                        "message": message,
                    }),
                );
                return;
            }
        };

        let mut controls = PlaybackControls::new(
            self.paused,
            self.muted,
            self.volume,
            req.get("archive")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
        );
        controls.prefer_mpv = req.get("preferMpv").and_then(JsonValue::as_bool) == Some(true);
        controls.live = req.get("live").and_then(JsonValue::as_bool) == Some(true);
        let controls = Arc::new(controls);
        if controls.prefer_mpv {
            mpv::present(&self.picture, &controls, &paintable);
        }
        let ctrl_size = Arc::clone(&controls);
        let gen_ref = Arc::clone(&self.active_generation);
        let size_handler = paintable.connect_invalidate_size(move |p| {
            if gen_ref.load(Ordering::Acquire) != generation {
                return;
            }
            let w = p.intrinsic_width().max(0) as u32;
            let h = p.intrinsic_height().max(0) as u32;
            if w > 0 && h > 0 {
                ctrl_size.video_width.store(w, Ordering::Relaxed);
                ctrl_size.video_height.store(h, Ordering::Relaxed);
            }
        });

        self.picture.set_paintable(Some(&paintable));

        let ctx = self.ctx.clone();
        let ctrl_worker = Arc::clone(&controls);
        let active_gen = Arc::clone(&self.active_generation);
        let router = shared_router();
        let worker = match thread::Builder::new()
            .name("ferrite-nsh-gst".to_string())
            .spawn(move || {
                run_playback_worker(
                    generation,
                    active_gen,
                    routes,
                    preferred_idx,
                    decode_mode,
                    policy,
                    sink,
                    ctrl_worker,
                    router,
                    ctx,
                );
            }) {
            Ok(w) => w,
            Err(_) => {
                paintable.disconnect(size_handler);
                self.picture.set_paintable(None::<&gdk::Paintable>);
                self.ctx.emit(
                    "error",
                    json!({
                        "generation": generation,
                        "message": "Cannot start playback worker thread.",
                    }),
                );
                return;
            }
        };

        self.active = Some(ActiveSession {
            generation,
            controls,
            worker: Some(worker),
            size_signal: Some((paintable, size_handler)),
        });
    }
}

impl NativeComponent for FerriteVideoComponent {
    fn widget(&self) -> gtk::Widget {
        self.picture.clone().upcast()
    }

    fn set_prop(&mut self, name: &str, value: Option<&JsonValue>) {
        match name {
            "request" => match value {
                Some(v) if !v.is_null() => self.start_request(v),
                _ => {
                    self.active_generation.store(0, Ordering::Release);
                    self.stop_active(true);
                }
            },
            "paused" => {
                let paused = value.and_then(JsonValue::as_bool).unwrap_or(false);
                self.paused = paused;
                if let Some(session) = &self.active {
                    session.controls.paused.store(paused, Ordering::Relaxed);
                }
            }
            "muted" => {
                let muted = value.and_then(JsonValue::as_bool).unwrap_or(false);
                self.muted = muted;
                if let Some(session) = &self.active {
                    session.controls.muted.store(muted, Ordering::Relaxed);
                }
            }
            "volume" => {
                let vol = value
                    .and_then(JsonValue::as_f64)
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                self.volume = vol;
                if let Some(session) = &self.active {
                    session
                        .controls
                        .volume_bits
                        .store(vol.to_bits(), Ordering::Relaxed);
                }
            }
            _ => {}
        }
    }

    fn command(&mut self, name: &str, args: &JsonValue) {
        let Some(session) = &self.active else {
            return;
        };
        if name == "nextAudio" {
            session.controls.next_audio.store(true, Ordering::Release);
        } else if name == "nextSubtitle" {
            session
                .controls
                .next_subtitle
                .store(true, Ordering::Release);
        } else if name == "seek" {
            if let Some(secs) = args.get("seconds").and_then(JsonValue::as_f64) {
                if secs.is_finite() && secs >= 0.0 {
                    if let Ok(mut slot) = session.controls.pending_seek_ms.lock() {
                        *slot = Some((secs * 1000.0) as u64);
                    }
                }
            }
        }
    }
}

impl Drop for FerriteVideoComponent {
    fn drop(&mut self) {
        self.active_generation.store(0, Ordering::Release);
        self.stop_active(true);
    }
}

pub fn normalize_media_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return None;
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        return ParsedHttpUrl::parse(trimmed).ok().map(|_| trimmed.to_owned());
    }
    if trimmed.starts_with("udp://") || trimmed.starts_with("rtp://") {
        return (!trimmed.bytes().any(|b| b == b' ')).then(|| trimmed.to_owned());
    }
    if trimmed.starts_with("file:///") || trimmed.starts_with("file://localhost/") {
        let (path, host) = glib::filename_from_uri(trimmed).ok()?;
        if host.is_some_and(|name| !name.is_empty() && name != "localhost") {
            return None;
        }
        return path
            .to_str()
            .filter(|p| !p.contains("://") && !p.bytes().any(|b| b < 0x20 || b == 0x7F))
            .map(str::to_owned);
    }
    (std::path::Path::new(trimmed).is_absolute() && !trimmed.contains("://"))
        .then(|| trimmed.to_owned())
}

fn parse_routes(req: &JsonValue) -> Vec<StreamRoute> {
    let mut out = Vec::new();
    if let Some(arr) = req.get("routes").and_then(JsonValue::as_array) {
        for item in arr {
            let Some(raw_url) = item.get("url").and_then(JsonValue::as_str) else {
                continue;
            };
            let Some(url) = normalize_media_url(raw_url) else {
                continue;
            };
            let label = item
                .get("label")
                .and_then(JsonValue::as_str)
                .map(str::to_owned);
            let user_agent = item
                .get("userAgent")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            let referer = item
                .get("referer")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            out.push(StreamRoute {
                url,
                label,
                user_agent,
                referer,
            });
        }
    }
    out
}

fn parse_network_policy(val: Option<&JsonValue>) -> NetworkPolicy {
    let Some(obj) = val.and_then(JsonValue::as_object) else {
        return NetworkPolicy::default();
    };
    let ip_stack = obj
        .get("ipStack")
        .and_then(JsonValue::as_str)
        .map(IpStackMode::from_code)
        .unwrap_or(IpStackMode::Auto);
    let smart_routing = obj
        .get("smartRouting")
        .and_then(JsonValue::as_bool)
        .unwrap_or(true);
    let proxy_mode = obj
        .get("proxyMode")
        .and_then(JsonValue::as_str)
        .map(ProxyRoutingMode::from_code)
        .unwrap_or(ProxyRoutingMode::Off);
    let proxy = obj
        .get("proxyUrl")
        .and_then(JsonValue::as_str)
        .and_then(|u| ProxyConfig::parse(u).ok());
    let no_proxy: Vec<String> = obj
        .get("noProxy")
        .and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(JsonValue::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    NetworkPolicy {
        ip_stack,
        smart_routing,
        proxy_mode,
        proxy,
        no_proxy_list: if no_proxy.is_empty() {
            NetworkPolicy::default().no_proxy_list
        } else {
            no_proxy
        },
    }
}

fn is_direct_container_url_path(url: &str) -> bool {
    let without_frag = url.split('#').next().unwrap_or(url);
    let without_query = without_frag.split('?').next().unwrap_or(without_frag);
    let path = without_query
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('/').map(|(_, p)| p))
        .unwrap_or(without_query)
        .to_ascii_lowercase();
    path.ends_with(".mp4")
        || path.ends_with(".webm")
        || path.ends_with(".mkv")
        || path.ends_with(".mov")
}

fn playbin_blocked_reason(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    policy: &NetworkPolicy,
    router: &SmartRouter,
) -> Option<&'static str> {
    if is_local_media_uri(url) {
        return None;
    }
    if policy.proxy_mode != ProxyRoutingMode::Off && policy.proxy.is_some() {
        return Some("configured proxy");
    }
    if policy.effective_proxy_for_url(url, Some(router)).is_some() {
        return Some("configured proxy");
    }
    if user_agent.is_some_and(|u| !u.trim().is_empty()) {
        return Some("custom User-Agent header");
    }
    if referer.is_some_and(|r| !r.trim().is_empty()) {
        return Some("custom Referer header");
    }
    if policy.ip_stack != IpStackMode::Auto {
        return Some("strict IPv4/IPv6 stack");
    }
    None
}

fn emit_if_current(
    ctx: &ComponentContext,
    active_gen: &AtomicU64,
    controls: &PlaybackControls,
    generation: u64,
    name: &str,
    data: JsonValue,
) {
    if !controls.stop.load(Ordering::Acquire) && active_gen.load(Ordering::Acquire) == generation {
        ctx.emit(name, data);
    }
}

#[allow(clippy::too_many_arguments)]
fn run_playback_worker(
    generation: u64,
    active_gen: Arc<AtomicU64>,
    routes: Vec<StreamRoute>,
    preferred_idx: usize,
    decode_mode: String,
    policy: NetworkPolicy,
    sink: OwnedGstElement,
    controls: Arc<PlaybackControls>,
    router: SmartRouter,
    ctx: ComponentContext,
) {
    let api = match GstApi::get() {
        Ok(api) => api,
        Err(err) => {
            emit_if_current(
                &ctx,
                &active_gen,
                &controls,
                generation,
                "error",
                json!({ "generation": generation, "message": err }),
            );
            return;
        }
    };

    let mut cur_idx = preferred_idx.min(routes.len().saturating_sub(1));
    if !controls.stop.load(Ordering::Acquire)
        && policy.smart_routing
        && (routes.len() > 1
            || (policy.proxy_mode == ProxyRoutingMode::Smart && policy.proxy.is_some()))
    {
        if let Some(sel) = router.select_and_probe_route(&routes, cur_idx, &policy, 750) {
            cur_idx = sel.selected_index.min(routes.len().saturating_sub(1));
        }
    }

    let mut tried = HashSet::new();
    let mut last_error: Option<String> = None;

    while !controls.stop.load(Ordering::Acquire) {
        tried.insert(cur_idx);
        let route = &routes[cur_idx];
        match run_single_route(
            api,
            generation,
            &active_gen,
            route,
            &decode_mode,
            &policy,
            &router,
            &sink,
            &controls,
            &ctx,
        ) {
            Ok(()) => return,
            Err(err) => {
                last_error = Some(err);
                if controls.stop.load(Ordering::Acquire) || routes.len() <= 1 {
                    break;
                }
                let next_opt = router
                    .next_failover_route(&routes, cur_idx)
                    .filter(|idx| !tried.contains(idx))
                    .or_else(|| (0..routes.len()).find(|idx| !tried.contains(idx)));
                if let Some(next) = next_opt {
                    cur_idx = next;
                    continue;
                }
                break;
            }
        }
    }

    if let Some(message) = last_error {
        emit_if_current(
            &ctx,
            &active_gen,
            &controls,
            generation,
            "error",
            json!({ "generation": generation, "message": message }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn run_single_route(
    api: &'static GstApi,
    generation: u64,
    active_gen: &AtomicU64,
    route: &StreamRoute,
    decode_mode: &str,
    policy: &NetworkPolicy,
    router: &SmartRouter,
    sink: &OwnedGstElement,
    controls: &PlaybackControls,
    ctx: &ComponentContext,
) -> Result<(), String> {
    let url = route.url.as_str();
    let user_agent = route.user_agent.as_deref();
    let referer = route.referer.as_deref();

    // Preserve all routing and header guarantees, including the archive start position.
    if controls.prefer_mpv
        && !controls.archive
        && playbin_blocked_reason(url, user_agent, referer, policy, router).is_none()
    {
        let result = mpv::play(url, decode_mode, controls, generation, |name, data| {
            emit_if_current(ctx, active_gen, controls, generation, name, data)
        });
        if result.is_ok() || controls.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        controls.mpv_active.store(false, Ordering::Release);
        if let Ok(mut slot) = controls.frame.lock() {
            *slot = None;
        }
    }

    if is_local_media_uri(url) {
        let uri = path_to_file_uri(url);
        return run_playbin_session(
            api,
            generation,
            active_gen,
            &uri,
            sink,
            controls,
            ctx,
            None,
        );
    }

    let probe = probe_stream(url, None, &[]);
    // Inspect HLS first. Only a finished playlist can safely use the seekable fallback.
    if controls.archive
        && !matches!(probe, EngineRoute::RustPipeline(ContainerFormat::HlsManifest))
        && playbin_blocked_reason(url, user_agent, referer, policy, router).is_none()
    {
        return run_playbin_session(api, generation, active_gen, url, sink, controls, ctx, None);
    }

    let fallback_reason: Option<String> =
        if matches!(probe, EngineRoute::NativePlayerFallback(_)) && is_direct_container_url_path(url)
        {
            Some("direct_container".to_string())
        } else {
            match run_rust_pipeline_session(
                api,
                generation,
                active_gen,
                url,
                user_agent,
                referer,
                &probe,
                decode_mode,
                policy,
                router,
                sink,
                controls,
                ctx,
            ) {
                Ok(None) => return Ok(()),
                Ok(Some(reason)) => Some(reason),
                Err(err) => return Err(err),
            }
        };

    if let Some(reason) = fallback_reason {
        if controls.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Some(blocked) = playbin_blocked_reason(url, user_agent, referer, policy, router) {
            return Err(format!(
                "Fallback blocked ({blocked}) to preserve transport policy ({reason})."
            ));
        }
        return run_playbin_session(
            api, generation, active_gen, url, sink, controls, ctx, Some(&reason),
        );
    }

    Ok(())
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Tracks {
    audio: usize,
    audio_count: usize,
    subtitle: Option<usize>,
    subtitle_count: usize,
}
impl Tracks {
    fn next_subtitle(self) -> Option<usize> {
        let next = self.subtitle.map_or(0, |n| n + 1);
        (next < self.subtitle_count).then_some(next)
    }

    fn json(self, generation: u64) -> JsonValue {
        json!({"generation":generation,"audio":self.audio+1,"audioCount":self.audio_count,
            "subtitle":self.subtitle.map_or(0,|n|n+1),"subtitleCount":self.subtitle_count})
    }

    fn session(session: &TsMediaSession) -> Self {
        let subtitle_count = session.subtitle_tracks().len();
        Self {
            audio: session.selected_audio_track(),
            audio_count: session.audio_tracks().len(),
            subtitle: session
                .selected_subtitle_track()
                .filter(|i| *i < subtitle_count),
            subtitle_count,
        }
    }
}

unsafe fn playbin_tracks(api: &GstApi, pb: *mut GstElement, controls: &PlaybackControls) -> Tracks {
    let mut na: c_int = 0;
    let mut nt: c_int = 0;
    let mut audio: c_int = -1;
    let mut text: c_int = -1;
    let mut flags: c_uint = 0;
    const TEXT: c_uint = 1 << 2;
    unsafe {
        (api.g_object_get)(
            pb.cast(),
            c"n-audio".as_ptr(),
            &mut na,
            c"n-text".as_ptr(),
            &mut nt,
            c"current-audio".as_ptr(),
            &mut audio,
            c"current-text".as_ptr(),
            &mut text,
            c"flags".as_ptr(),
            &mut flags,
            ptr::null::<c_char>(),
        );
    }
    let tracks = Tracks {
        audio: audio.max(0) as usize,
        audio_count: na.max(0) as usize,
        subtitle: (flags & TEXT != 0 && text >= 0 && text < nt).then_some(text as usize),
        subtitle_count: nt.max(0) as usize,
    };
    if controls.next_audio.swap(false, Ordering::AcqRel) && na > 1 {
        unsafe {
            (api.g_object_set)(
                pb.cast(),
                c"current-audio".as_ptr(),
                (audio + 1) % na,
                ptr::null::<c_char>(),
            )
        };
    }
    if controls.next_subtitle.swap(false, Ordering::AcqRel) && nt > 0 {
        unsafe {
            if let Some(next) = tracks.next_subtitle() {
                (api.g_object_set)(
                    pb.cast(),
                    c"flags".as_ptr(),
                    flags | TEXT,
                    c"current-text".as_ptr(),
                    next as c_int,
                    ptr::null::<c_char>(),
                );
            } else {
                (api.g_object_set)(
                    pb.cast(),
                    c"flags".as_ptr(),
                    flags & !TEXT,
                    ptr::null::<c_char>(),
                );
            }
        }
    }
    tracks
}

#[allow(clippy::too_many_arguments)]
fn run_playbin_session(
    api: &'static GstApi,
    generation: u64,
    active_gen: &AtomicU64,
    uri: &str,
    sink: &OwnedGstElement,
    controls: &PlaybackControls,
    ctx: &ComponentContext,
    fallback_reason: Option<&str>,
) -> Result<(), String> {
    // Only classic playbin exposes the current-audio and current-text properties.
    let bin_name = if api.has_factory("playbin") {
        "playbin"
    } else {
        playbin_for_uri(uri, |name| api.has_factory(name))
    };
    let mut engine_label = format!("GSTREAMER {}", bin_name.to_uppercase());
    if let Some(reason) = fallback_reason {
        engine_label.push_str(&format!(" ({reason})"));
    }
    let bin_c = CString::new(bin_name).unwrap();
    let pb = unsafe {
        let mut err: *mut c_void = ptr::null_mut();
        let raw = (api.gst_parse_launch)(bin_c.as_ptr(), &mut err);
        if let Some(msg) = api.take_gerror_message(err) {
            if !raw.is_null() {
                (api.gst_object_unref)(raw as *mut c_void);
            }
            return Err(msg);
        }
        OwnedGstElement::from_floating(api, raw, false)
            .ok_or_else(|| format!("Failed to construct GStreamer {bin_name}."))?
    };

    let uri_c = CString::new(uri).map_err(|_| "Invalid media URI.".to_string())?;
    let vsink_prop = CString::new("video-sink").unwrap();
    let uri_prop = CString::new("uri").unwrap();
    let mute_prop = CString::new("mute").unwrap();
    let vol_prop = CString::new("volume").unwrap();

    let mut applied_muted = controls.muted.load(Ordering::Relaxed);
    let mut applied_vol = controls.volume();
    let mut applied_paused = controls.paused.load(Ordering::Relaxed);

    unsafe {
        (api.g_object_set)(
            pb.as_ptr() as *mut c_void,
            vsink_prop.as_ptr(),
            sink.as_ptr(),
            ptr::null::<c_void>(),
        );
        (api.g_object_set)(
            pb.as_ptr() as *mut c_void,
            uri_prop.as_ptr(),
            uri_c.as_ptr(),
            ptr::null::<c_void>(),
        );
        (api.g_object_set)(
            pb.as_ptr() as *mut c_void,
            mute_prop.as_ptr(),
            applied_muted as c_int,
            vol_prop.as_ptr(),
            applied_vol,
            ptr::null::<c_void>(),
        );
    }

    let detach_and_stop = |pb_ptr: *mut GstElement| unsafe {
        (api.gst_element_set_state)(pb_ptr, GST_STATE_NULL);
        (api.g_object_set)(
            pb_ptr as *mut c_void,
            vsink_prop.as_ptr(),
            ptr::null::<c_void>(),
            ptr::null::<c_void>(),
        );
    };

    let initial_state = if applied_paused {
        GST_STATE_PAUSED
    } else {
        GST_STATE_PLAYING
    };
    let set_rc = unsafe { (api.gst_element_set_state)(pb.as_ptr(), initial_state) };
    if set_rc == GST_STATE_CHANGE_FAILURE {
        detach_and_stop(pb.as_ptr());
        return Err(format!("GStreamer {bin_name} failed to open source."));
    }

    let bus = unsafe { (api.gst_element_get_bus)(pb.as_ptr()) };
    let start_time = Instant::now();
    let mut loaded_emitted = false;
    let mut last_tracks = None;
    let mut ended = false;
    let mut last_progress = Instant::now() - Duration::from_secs(1);
    let mut result: Result<(), String> = Ok(());

    while !controls.stop.load(Ordering::Acquire) {
        if !bus.is_null() {
            let mut fatal_err: Option<String> = None;
            while let Some(msg) = unsafe {
                let raw = (api.gst_bus_pop_filtered)(bus, GST_MESSAGE_ERROR | GST_MESSAGE_EOS);
                (!raw.is_null()).then_some(raw)
            } {
                let msg_type = unsafe { (*(msg as *const GstMessageHeader)).msg_type };
                if (msg_type & GST_MESSAGE_ERROR) != 0 {
                    let text = unsafe {
                        api.parse_bus_error(msg, &format!("GStreamer {bin_name} playback error."))
                    };
                    unsafe {
                        (api.gst_mini_object_unref)(msg);
                    }
                    fatal_err = Some(text);
                    break;
                } else if (msg_type & GST_MESSAGE_EOS) != 0 {
                    unsafe {
                        (api.gst_mini_object_unref)(msg);
                    }
                    ended = true;
                    emit_if_current(
                        ctx,
                        active_gen,
                        controls,
                        generation,
                        "end",
                        json!({ "generation": generation }),
                    );
                    break;
                } else {
                    unsafe {
                        (api.gst_mini_object_unref)(msg);
                    }
                }
            }
            if let Some(err_text) = fatal_err {
                result = Err(err_text);
                break;
            }
            if ended {
                // Release decoder/FD/audio resources immediately once EOS is reported.
                break;
            }
        }

        let want_muted = controls.muted.load(Ordering::Relaxed);
        let want_vol = controls.volume();
        if want_muted != applied_muted || (want_vol - applied_vol).abs() > 0.005 {
            applied_muted = want_muted;
            applied_vol = want_vol;
            unsafe {
                (api.g_object_set)(
                    pb.as_ptr() as *mut c_void,
                    mute_prop.as_ptr(),
                    applied_muted as c_int,
                    vol_prop.as_ptr(),
                    applied_vol,
                    ptr::null::<c_void>(),
                );
            }
        }

        let want_paused = controls.paused.load(Ordering::Relaxed);
        if want_paused != applied_paused {
            applied_paused = want_paused;
            unsafe {
                (api.gst_element_set_state)(
                    pb.as_ptr(),
                    if applied_paused {
                        GST_STATE_PAUSED
                    } else {
                        GST_STATE_PLAYING
                    },
                );
            }
        }

        let mut pos_ns: i64 = -1;
        let mut dur_ns: i64 = -1;
        let pos_ok = api
            .gst_element_query_position
            .is_some_and(|q| unsafe { q(pb.as_ptr(), GST_FORMAT_TIME, &mut pos_ns) != 0 } && pos_ns >= 0);
        let dur_ok = api
            .gst_element_query_duration
            .is_some_and(|q| unsafe { q(pb.as_ptr(), GST_FORMAT_TIME, &mut dur_ns) != 0 } && dur_ns > 0);
        let dur_secs = if dur_ok { dur_ns as f64 / 1e9 } else { 0.0 };

        let pending_seek = controls
            .pending_seek_ms
            .lock()
            .ok()
            .and_then(|mut s| s.take());
        if loaded_emitted && bin_name == "playbin" {
            let tracks = unsafe { playbin_tracks(api, pb.as_ptr(), controls) };
            if last_tracks != Some(tracks) {
                last_tracks = Some(tracks);
                emit_if_current(
                    ctx,
                    active_gen,
                    controls,
                    generation,
                    "tracks",
                    tracks.json(generation),
                );
            }
        }
        if loaded_emitted {
            if let Some(seek_ms) = pending_seek {
                let target_ns = (seek_ms as i64).saturating_mul(1_000_000);
                if let Some(seek_fn) = api.gst_element_seek {
                    unsafe {
                        let _ = seek_fn(
                            pb.as_ptr(),
                            1.0,
                            GST_FORMAT_TIME,
                            GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_ACCURATE,
                            GST_SEEK_TYPE_SET,
                            target_ns,
                            GST_SEEK_TYPE_NONE,
                            -1,
                        );
                    }
                } else if let Some(simple_fn) = api.gst_element_seek_simple {
                    unsafe {
                        let _ = simple_fn(
                            pb.as_ptr(),
                            GST_FORMAT_TIME,
                            GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_ACCURATE,
                            target_ns,
                        );
                    }
                }
            }
        }

        if !loaded_emitted && !ended {
            let mut cur_state: c_int = 0;
            let mut pending_state: c_int = 0;
            let rc = unsafe {
                (api.gst_element_get_state)(pb.as_ptr(), &mut cur_state, &mut pending_state, 40_000_000)
            };
            if rc == GST_STATE_CHANGE_FAILURE {
                let err_msg = if !bus.is_null() {
                    unsafe { (api.gst_bus_pop_filtered)(bus, GST_MESSAGE_ERROR) }
                } else {
                    ptr::null_mut()
                };
                let msg = if !err_msg.is_null() {
                    let s = unsafe {
                        api.parse_bus_error(
                            err_msg,
                            &format!("GStreamer {bin_name} failed to start playback."),
                        )
                    };
                    unsafe {
                        (api.gst_mini_object_unref)(err_msg);
                    }
                    s
                } else {
                    format!("GStreamer {bin_name} failed to start playback.")
                };
                result = Err(msg);
                break;
            }
            if cur_state == GST_STATE_PLAYING || (applied_paused && cur_state == GST_STATE_PAUSED) {
                loaded_emitted = true;
                let w = controls.video_width.load(Ordering::Relaxed);
                let h = controls.video_height.load(Ordering::Relaxed);
                emit_if_current(
                    ctx,
                    active_gen,
                    controls,
                    generation,
                    "load",
                    json!({
                        "generation": generation,
                        "duration": dur_secs,
                        "width": w,
                        "height": h,
                        "engine": engine_label,
                    }),
                );
            } else if start_time.elapsed() > Duration::from_secs(15) {
                result = Err(format!("GStreamer {bin_name} startup timed out."));
                break;
            }
        } else {
            if !applied_paused && pos_ok && last_progress.elapsed() >= Duration::from_millis(200) {
                last_progress = Instant::now();
                let w = controls.video_width.load(Ordering::Relaxed);
                let h = controls.video_height.load(Ordering::Relaxed);
                emit_if_current(
                    ctx,
                    active_gen,
                    controls,
                    generation,
                    "progress",
                    json!({
                        "generation": generation,
                        "currentTime": pos_ns as f64 / 1e9,
                        "duration": dur_secs,
                        "width": w,
                        "height": h,
                        "engine": engine_label,
                    }),
                );
            }
            thread::sleep(Duration::from_millis(40));
        }
    }

    detach_and_stop(pb.as_ptr());
    if !bus.is_null() {
        unsafe {
            (api.gst_object_unref)(bus);
        }
    }
    drop(pb);
    result
}

struct ActiveAppsrcGraph {
    api: &'static GstApi,
    pipeline: *mut GstElement,
    bus: *mut GstBus,
    vsrc: *mut GstElement,
    asrc: *mut GstElement,
    avol: *mut GstElement,
    attached_sink: *mut GstElement,
}

impl ActiveAppsrcGraph {
    fn empty(api: &'static GstApi) -> Self {
        Self {
            api,
            pipeline: ptr::null_mut(),
            bus: ptr::null_mut(),
            vsrc: ptr::null_mut(),
            asrc: ptr::null_mut(),
            avol: ptr::null_mut(),
            attached_sink: ptr::null_mut(),
        }
    }

    fn poll_bus_error(&self) -> Option<String> {
        if self.bus.is_null() {
            return None;
        }
        let msg = unsafe { (self.api.gst_bus_pop_filtered)(self.bus, GST_MESSAGE_ERROR) };
        if msg.is_null() {
            return None;
        }
        let text = unsafe { self.api.parse_bus_error(msg, "GStreamer appsrc pipeline error.") };
        unsafe {
            (self.api.gst_mini_object_unref)(msg);
        }
        Some(text)
    }

    fn send_eos_and_drain(&self, stop: &AtomicBool, max_wait: Duration) {
        if self.pipeline.is_null() {
            return;
        }
        unsafe {
            if !self.vsrc.is_null() {
                let _ = (self.api.gst_app_src_end_of_stream)(self.vsrc);
            }
            if !self.asrc.is_null() {
                let _ = (self.api.gst_app_src_end_of_stream)(self.asrc);
            }
        }
        if self.bus.is_null() {
            return;
        }
        let start = Instant::now();
        while !stop.load(Ordering::Acquire) && start.elapsed() < max_wait {
            let msg = unsafe {
                (self.api.gst_bus_pop_filtered)(self.bus, GST_MESSAGE_EOS | GST_MESSAGE_ERROR)
            };
            if !msg.is_null() {
                unsafe {
                    (self.api.gst_mini_object_unref)(msg);
                }
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
    }

    unsafe fn teardown(&mut self) {
        unsafe {
            if !self.vsrc.is_null() {
                let _ = (self.api.gst_app_src_end_of_stream)(self.vsrc);
                (self.api.gst_object_unref)(self.vsrc as *mut c_void);
                self.vsrc = ptr::null_mut();
            }
            if !self.asrc.is_null() {
                let _ = (self.api.gst_app_src_end_of_stream)(self.asrc);
                (self.api.gst_object_unref)(self.asrc as *mut c_void);
                self.asrc = ptr::null_mut();
            }
            if !self.avol.is_null() {
                (self.api.gst_object_unref)(self.avol as *mut c_void);
                self.avol = ptr::null_mut();
            }
            if !self.bus.is_null() {
                (self.api.gst_object_unref)(self.bus as *mut c_void);
                self.bus = ptr::null_mut();
            }
            if !self.pipeline.is_null() {
                (self.api.gst_element_set_state)(self.pipeline, GST_STATE_NULL);
                if !self.attached_sink.is_null() {
                    let _ = (self.api.gst_bin_remove)(self.pipeline, self.attached_sink);
                    self.attached_sink = ptr::null_mut();
                }
                (self.api.gst_object_unref)(self.pipeline as *mut c_void);
                self.pipeline = ptr::null_mut();
            }
        }
    }
}

impl Drop for ActiveAppsrcGraph {
    fn drop(&mut self) {
        unsafe {
            self.teardown();
        }
    }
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
    unsafe {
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
}

#[allow(clippy::too_many_arguments)]
unsafe fn build_appsrc_graph(
    api: &'static GstApi,
    v_codec: Option<VideoCodec>,
    decode_mode: &str,
    a_codec: Option<AudioCodec>,
    lpcm_rate: u32,
    lpcm_channels: u8,
    sink: &OwnedGstElement,
    muted: bool,
    volume: f64,
    paused: bool,
) -> Result<(ActiveAppsrcGraph, String), String> {
    let (parser, candidates) = if let Some(codec) = v_codec {
        let parser = match codec {
            VideoCodec::H264 => "h264parse",
            VideoCodec::Hevc => "h265parse",
            VideoCodec::Av1 => "av1parse",
        };
        if !api.has_factory(parser) {
            return Err(format!("Missing GStreamer parser `{parser}`."));
        }
        (parser, api.video_decoder_candidates(codec, decode_mode))
    } else {
        ("", vec![("audio", false)])
    };

    let has_volume = api.has_factory("volume");
    let audio_tail = if has_volume {
        "! audioconvert ! audioresample ! volume name=avol ! autoaudiosink"
    } else {
        "! audioconvert ! audioresample ! autoaudiosink"
    };
    let asrc_head = " appsrc name=asrc is-live=false do-timestamp=false block=false max-bytes=4194304 format=time ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=4000000000 leaky=downstream";
    let audio_branch = match a_codec {
        Some(AudioCodec::Ac4) | None => String::new(),
        Some(
            AudioCodec::AacLc | AudioCodec::HeAacV1 | AudioCodec::HeAacV2 | AudioCodec::AacLatm,
        ) if api.has_factory("aacparse") => {
            format!("{asrc_head} ! aacparse ! decodebin {audio_tail}")
        }
        Some(AudioCodec::Ac3 | AudioCodec::Eac3 | AudioCodec::Eac3Atmos)
            if api.has_factory("ac3parse") =>
        {
            format!("{asrc_head} ! ac3parse ! decodebin {audio_tail}")
        }
        Some(AudioCodec::Mp2 | AudioCodec::Mp3) if api.has_factory("mpegaudioparse") => {
            format!("{asrc_head} ! mpegaudioparse ! decodebin {audio_tail}")
        }
        Some(AudioCodec::Opus) => format!(
            " appsrc name=asrc is-live=false do-timestamp=false block=false max-bytes=4194304 format=time caps=\"audio/x-opus,channel-mapping-family=(int)0,rate=(int){},channels=(int){}\" ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=4000000000 leaky=downstream ! decodebin {audio_tail}",
            lpcm_rate.max(48_000),
            lpcm_channels.max(1)
        ),
        Some(AudioCodec::Lpcm) => format!(
            " appsrc name=asrc is-live=false do-timestamp=false block=false max-bytes=4194304 format=time caps=\"audio/x-raw,format=(string)S16LE,layout=(string)interleaved,rate=(int){},channels=(int){}\" ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=4000000000 leaky=downstream {audio_tail}",
            lpcm_rate.max(8_000),
            lpcm_channels.max(1)
        ),
        Some(_) => format!("{asrc_head} ! decodebin {audio_tail}"),
    };

    if v_codec.is_none() && audio_branch.is_empty() {
        return Err("Unsupported radio codec.".into());
    }
    let mut last_err = String::from("Failed to construct appsrc pipeline.");
    for (dec_elem, is_hw) in candidates {
        // Frame threading loses reference frames when live H.264 arrives in bursts.
        let video_tail = if dec_elem == "avdec_h264" {
            "avdec_h264 thread-type=slice ! videoconvert name=vtail".to_string()
        } else if is_hw {
            format!("{dec_elem} name=vtail")
        } else {
            format!("{dec_elem} ! videoconvert name=vtail")
        };
        let launch_desc = if v_codec.is_none() {
            audio_branch.clone()
        } else {
            format!(
            "appsrc name=vsrc is-live=false do-timestamp=false block=false max-bytes=16777216 format=time ! queue max-size-buffers=0 max-size-bytes=0 max-size-time=4000000000 leaky=downstream ! {parser} ! {video_tail}{audio_branch}"
            )
        };
        let launch_c = CString::new(launch_desc).unwrap();
        let mut err: *mut c_void = ptr::null_mut();
        let pipeline = unsafe { (api.gst_parse_launch)(launch_c.as_ptr(), &mut err) };
        if let Some(err_msg) = unsafe { api.take_gerror_message(err) } {
            if !pipeline.is_null() {
                unsafe {
                    (api.gst_object_unref)(pipeline as *mut c_void);
                }
            }
            last_err = err_msg;
            continue;
        }
        if pipeline.is_null() {
            continue;
        }

        let vsrc = if v_codec.is_some() {
            let vtail_c = CString::new("vtail").unwrap();
            let vtail = unsafe { (api.gst_bin_get_by_name)(pipeline, vtail_c.as_ptr()) };
            if vtail.is_null() {
                unsafe {
                    (api.gst_object_unref)(pipeline as *mut c_void);
                }
                last_err = "Missing video tail element in appsrc pipeline.".to_string();
                continue;
            }
            let added = unsafe { (api.gst_bin_add)(pipeline, sink.as_ptr()) != 0 };
            let linked = added && unsafe { (api.gst_element_link)(vtail, sink.as_ptr()) != 0 };
            unsafe {
                (api.gst_object_unref)(vtail as *mut c_void);
            }
            if !linked {
                unsafe {
                    if added {
                        let _ = (api.gst_bin_remove)(pipeline, sink.as_ptr());
                    }
                    (api.gst_object_unref)(pipeline as *mut c_void);
                }
                last_err = format!("Failed to link `{dec_elem}` to gtk4paintablesink.");
                continue;
            }

            let vsrc_c = CString::new("vsrc").unwrap();
            unsafe { (api.gst_bin_get_by_name)(pipeline, vsrc_c.as_ptr()) }
        } else {
            ptr::null_mut()
        };
        let asrc = if !audio_branch.is_empty() {
            let asrc_c = CString::new("asrc").unwrap();
            unsafe { (api.gst_bin_get_by_name)(pipeline, asrc_c.as_ptr()) }
        } else {
            ptr::null_mut()
        };
        let avol = if !audio_branch.is_empty() && has_volume {
            let avol_c = CString::new("avol").unwrap();
            unsafe { (api.gst_bin_get_by_name)(pipeline, avol_c.as_ptr()) }
        } else {
            ptr::null_mut()
        };
        let bus = unsafe { (api.gst_element_get_bus)(pipeline) };

        if !avol.is_null() {
            let mute_c = CString::new("mute").unwrap();
            let vol_c = CString::new("volume").unwrap();
            unsafe {
                (api.g_object_set)(
                    avol as *mut c_void,
                    mute_c.as_ptr(),
                    muted as c_int,
                    vol_c.as_ptr(),
                    volume,
                    ptr::null::<c_void>(),
                );
            }
        }

        let mut graph = ActiveAppsrcGraph {
            api,
            pipeline,
            bus,
            vsrc,
            asrc,
            avol,
            attached_sink: if v_codec.is_some() { sink.as_ptr() } else { ptr::null_mut() },
        };

        let rc = unsafe {
            (api.gst_element_set_state)(
                graph.pipeline,
                if paused {
                    GST_STATE_PAUSED
                } else {
                    GST_STATE_PLAYING
                },
            )
        };
        if rc == GST_STATE_CHANGE_FAILURE {
            last_err = graph
                .poll_bus_error()
                .unwrap_or_else(|| format!("Decoder `{dec_elem}` failed to start."));
            unsafe {
                graph.teardown();
            }
            continue;
        }

        let badge = if v_codec.is_none() {
            "RUST + AUDIO".into()
        } else if is_hw {
            format!("RUST + {} (HW)", dec_elem.to_uppercase())
        } else {
            format!("RUST + {} (SW)", dec_elem.to_uppercase())
        };
        return Ok((graph, badge));
    }

    Err(last_err)
}

fn is_ts_radio(stats: ferrite_media::TsDemuxStats, external_tracks: usize) -> bool {
    stats.video_pid.is_none() && stats.audio_pid.is_some() && external_tracks == 0
}

fn radio_clock_reset(previous: Option<i64>, pts: i64) -> bool {
    previous.is_some_and(|last| !(-45_000..=450_000).contains(&pts.saturating_sub(last)))
}

fn hls_tracker(archive: bool) -> HlsLiveTracker {
    // An EVENT archive can still be growing while we replay it from the start.
    HlsLiveTracker::new(if archive { usize::MAX } else { 3 })
}

enum SubtitleWindow {
    Live,
    Replay(f64, f64),
    Final(f64),
}

fn subtitle_segments(url: &str, text: &str, window: SubtitleWindow) -> Vec<String> {
    let HlsManifest::Media(list) = parse_hls_manifest(url, text) else {
        return Vec::new();
    };
    let mut offset = 0.0;
    let live_start = list.segments.len().saturating_sub(3);
    let interval = match window {
        SubtitleWindow::Live => None,
        SubtitleWindow::Replay(from, to) => Some((from, to)),
        SubtitleWindow::Final(duration) => {
            let end = list.segments.iter().map(|s| s.duration_secs).sum::<f64>();
            Some((end - duration, end))
        }
    };
    let mut urls = Vec::new();
    for (i, seg) in list.segments.into_iter().enumerate() {
        let end = offset + seg.duration_secs;
        if interval.map_or(i >= live_start, |(from, to)| offset < to && end > from) {
            urls.push(seg.uri);
        }
        offset = end;
    }
    urls
}

fn audio_choices(url: &str, manifest: &str, group: Option<&str>, preferred: &str) -> Vec<String> {
    let mut choices = vec![preferred.to_string()];
    for rendition in ferrite_media::parse_hls_audio_renditions(url, manifest) {
        if Some(rendition.group_id.as_str()) == group && !choices.contains(&rendition.uri) {
            choices.push(rendition.uri);
        }
    }
    choices
}

#[allow(clippy::too_many_arguments)]
fn run_rust_pipeline_session(
    api: &'static GstApi,
    generation: u64,
    active_gen: &AtomicU64,
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    probe: &EngineRoute,
    decode_mode: &str,
    policy: &NetworkPolicy,
    router: &SmartRouter,
    sink: &OwnedGstElement,
    controls: &PlaybackControls,
    ctx: &ComponentContext,
) -> Result<Option<String>, String> {
    let mut session = TsMediaSession::new(url, 550.0);
    let mut graph = ActiveAppsrcGraph::empty(api);
    let mut active_vcodec: Option<VideoCodec> = None;
    let mut active_acodec: Option<AudioCodec> = None;
    let mut active_sample_rate: u32 = 48_000;
    let mut active_channels: u8 = 2;
    let mut param_sets: Vec<Vec<u8>> = Vec::new();
    let mut last_keyframe: Option<(VideoCodec, Vec<u8>, Option<u64>, Option<u64>)> = None;
    let mut aac_asc: Vec<u8> = Vec::new();
    let mut subtitle_cues: Vec<SubtitleCue> = Vec::new();
    let mut first_pts_90k: Option<i64> = None;
    let mut latest_pts_90k: Option<i64> = None;
    let mut load_emitted = false;
    let mut engine_label = String::from("RUST + GSTREAMER");
    let mut active_decode_mode = decode_mode.to_string();
    let mut active_is_hw = false;
    let mut video_w: u32 = 0;
    let mut video_h: u32 = 0;
    let mut was_paused = controls.paused.load(Ordering::Relaxed);
    let mut was_muted = controls.muted.load(Ordering::Relaxed);
    let mut was_vol = controls.volume();
    let mut last_tick = Instant::now();
    let mut pipeline_error: Option<String> = None;
    let start_time = Instant::now();

    let mute_c = CString::new("mute").unwrap();
    let vol_c = CString::new("volume").unwrap();

    let udp = matches!(probe, EngineRoute::RustPipeline(ContainerFormat::UdpRtp));
    let live_hls = std::cell::Cell::new(false);
    let external_audio = std::cell::Cell::new((0usize, 0usize));
    let reload_hls = std::cell::Cell::new(false);
    let playing_segment = std::cell::Cell::new(false);
    let mut archive_origin = None;
    let mut archive_clock = None;
    let mut archive_pause = None;
    let mut waiting_for_keyframe = false;
    let mut last_tracks = None;
    let mut handle_events = |events: &[PipelineEvent],
                             sess: &mut TsMediaSession|
     -> Option<String> {
        let now_paused = controls.paused.load(Ordering::Relaxed);
        let now_muted = controls.muted.load(Ordering::Relaxed);
        let now_vol = controls.volume();

        // Already demuxed archive frames still belong to the old audio track.
        let audio_change = !playing_segment.get() && controls.next_audio.swap(false, Ordering::AcqRel);
        let mut switched_audio = false;
        let sub_change = controls.next_subtitle.swap(false, Ordering::AcqRel);
        if last_tracks.is_none()
            || audio_change
            || sub_change
            || last_tick.elapsed() >= Duration::from_millis(250)
        {
            let mut tracks = Tracks::session(sess);
            let (audio_index, audio_count) = external_audio.get();
            let external = audio_count > 1;
            if audio_change && external {
                external_audio.set(((audio_index + 1) % audio_count, audio_count));
                switched_audio = true;
                if live_hls.get() {
                    reload_hls.set(true);
                }
            } else if audio_change && tracks.audio_count > 1 {
                switched_audio = sess.select_audio_track((tracks.audio + 1) % tracks.audio_count);
            }
            if sub_change {
                sess.drain_subtitles();
                subtitle_cues.clear();
                sess.select_subtitle_track(tracks.next_subtitle());
            }
            if audio_change || sub_change {
                tracks = Tracks::session(sess)
            }
            if external {
                (tracks.audio, tracks.audio_count) = external_audio.get();
            }
            if last_tracks != Some(tracks) {
                last_tracks = Some(tracks);
                emit_if_current(
                    ctx,
                    active_gen,
                    controls,
                    generation,
                    "tracks",
                    tracks.json(generation),
                );
            }
        }

        if let Some(err) = graph.poll_bus_error() {
            // If an auto-selected hardware decoder failed negotiation at runtime, fall back to SW immediately.
            if active_is_hw && !active_decode_mode.eq_ignore_ascii_case("hardware") {
                if let Some(vc) = active_vcodec {
                    active_decode_mode = "software".to_string();
                    active_is_hw = false;
                    unsafe {
                        graph.teardown();
                        if let Ok((g, badge)) = build_appsrc_graph(
                            api,
                            Some(vc),
                            &active_decode_mode,
                            active_acodec,
                            active_sample_rate,
                            active_channels,
                            sink,
                            now_muted,
                            now_vol,
                            now_paused,
                        ) {
                            graph = g;
                            engine_label = badge;
                            was_paused = now_paused;
                            was_muted = now_muted;
                            was_vol = now_vol;
                            if let Some((kc, ref bytes, kpts, kdts)) = last_keyframe {
                                if kc == vc {
                                    push_slice_to_appsrc(api, graph.vsrc, bytes, kpts, kdts);
                                }
                            }
                        } else {
                            pipeline_error = Some(err);
                            return Some("gst_appsrc_error".to_string());
                        }
                    }
                } else {
                    pipeline_error = Some(err);
                    return Some("gst_appsrc_error".to_string());
                }
            } else {
                pipeline_error = Some(err);
                return Some("gst_appsrc_error".to_string());
            }
        }

        // A new graph starts at time zero. Drop queued frames from the old
        // track or UDP timeline and anchor both streams to the next keyframe.
        if live_hls.get() && now_paused {
            reload_hls.set(true);
        }
        if switched_audio || (udp && now_paused) || reload_hls.get() {
            if switched_audio {
                active_acodec = None;
                aac_asc.clear();
            }
            if !waiting_for_keyframe {
                // Keep the last picture until a replacement keyframe arrives.
                if !graph.pipeline.is_null() {
                    unsafe {
                        (api.gst_element_set_state)(graph.pipeline, GST_STATE_PAUSED);
                    }
                }
                active_vcodec = None;
                last_keyframe = None;
                first_pts_90k = None;
                latest_pts_90k = None;
                archive_clock = None;
                archive_pause = None;
                if udp || live_hls.get() {
                    subtitle_cues.clear();
                }
                waiting_for_keyframe = true;
            }
            return None;
        }
        if !waiting_for_keyframe && now_paused != was_paused && !graph.pipeline.is_null() {
            was_paused = now_paused;
            if now_paused {
                archive_pause = Some(Instant::now());
            } else if let (Some(start), Some(pause)) = (&mut archive_clock, archive_pause.take()) {
                *start += pause.elapsed();
            }
            unsafe {
                (api.gst_element_set_state)(
                    graph.pipeline,
                    if now_paused {
                        GST_STATE_PAUSED
                    } else {
                        GST_STATE_PLAYING
                    },
                );
            }
        }
        if (now_muted != was_muted || (now_vol - was_vol).abs() > 0.005) && !graph.avol.is_null() {
            was_muted = now_muted;
            was_vol = now_vol;
            unsafe {
                (api.g_object_set)(
                    graph.avol as *mut c_void,
                    mute_c.as_ptr(),
                    now_muted as c_int,
                    vol_c.as_ptr(),
                    now_vol,
                    ptr::null::<c_void>(),
                );
            }
        }

        let radio = is_ts_radio(sess.demux_stats(), external_audio.get().1);
        let mut pace = |pts90: i64, origin: &mut Option<i64>, restart: bool| {
            if restart {
                archive_clock = None;
                archive_origin = None;
                archive_pause = None;
            }
            let mut base = origin.unwrap_or(pts90);
            // Limit download lead for finite archives even before the sink can report position.
            if (radio && !udp) || controls.archive
                || (matches!(
                    probe,
                    EngineRoute::RustPipeline(ContainerFormat::HlsManifest)
                ) && !live_hls.get())
            {
                archive_origin.get_or_insert(base);
                let pts = Duration::from_nanos(pts_90k_to_gst_ns(pts90, base));
                let start = archive_clock.get_or_insert_with(Instant::now);
                if pts.saturating_sub(start.elapsed()) > Duration::from_secs(5) {
                    base = pts90
                        .saturating_sub((start.elapsed().as_secs_f64() * 90_000.) as i64);
                    *origin = Some(base);
                } else {
                    while pts.saturating_sub(start.elapsed()) > Duration::from_millis(250)
                        && !controls.stop.load(Ordering::Acquire)
                        && !controls.paused.load(Ordering::Acquire)
                    {
                        thread::sleep(Duration::from_millis(20));
                    }
                }
            }
            base
        };
        for ev in events {
            match ev {
                PipelineEvent::VideoFrame(vf) => {
                    if waiting_for_keyframe {
                        if !vf.is_keyframe {
                            if let Some(fmt) = &vf.new_format {
                                param_sets = fmt.parameter_sets.clone();
                            }
                            continue;
                        }
                        waiting_for_keyframe = false;
                    }
                    // Only re-anchor on first frame or large discontinuity (> 5s backward jump), not B-frame reorder.
                    if first_pts_90k.is_none_or(|base| base.saturating_sub(vf.pts_90k) > 450_000) {
                        first_pts_90k = Some(vf.pts_90k);
                    }
                    latest_pts_90k = Some(vf.pts_90k);
                    if let Some(fmt) = &vf.new_format {
                        param_sets = fmt.parameter_sets.clone();
                        video_w = fmt.width;
                        video_h = fmt.height;
                    }
                    if active_vcodec != Some(vf.codec) {
                        active_vcodec = Some(vf.codec);
                        unsafe {
                            graph.teardown();
                            match build_appsrc_graph(
                                api,
                                Some(vf.codec),
                                &active_decode_mode,
                                active_acodec,
                                active_sample_rate,
                                active_channels,
                                sink,
                                now_muted,
                                now_vol,
                                now_paused,
                            ) {
                                Ok((g, badge)) => {
                                    active_is_hw = badge.ends_with("(HW)");
                                    graph = g;
                                    engine_label = badge;
                                    was_paused = now_paused;
                                    was_muted = now_muted;
                                    was_vol = now_vol;
                                }
                                Err(reason) => {
                                    pipeline_error = Some(reason);
                                    return Some("gst_appsrc_build".to_string());
                                }
                            }
                        }
                    }
                    let base = pace(vf.pts_90k, &mut first_pts_90k, false);
                    let pts_ns = Some(pts_90k_to_gst_ns(vf.pts_90k, base));
                    let dts_ns = Some(pts_90k_to_gst_ns(vf.dts_90k, base));
                    let payload = if vf.codec == VideoCodec::Av1 {
                        let has_seq_hdr = vf
                            .avcc_hvcc_data
                            .first()
                            .is_some_and(|b0| ((b0 >> 3) & 0x0F) == 1);
                        if vf.is_keyframe && !has_seq_hdr && !param_sets.is_empty() {
                            let mut obus =
                                Vec::with_capacity(param_sets[0].len() + vf.avcc_hvcc_data.len());
                            obus.extend_from_slice(&param_sets[0]);
                            obus.extend_from_slice(&vf.avcc_hvcc_data);
                            obus
                        } else {
                            vf.avcc_hvcc_data.clone()
                        }
                    } else {
                        avcc_to_annex_b(&param_sets, &vf.avcc_hvcc_data, vf.is_keyframe)
                    };
                    if vf.is_keyframe {
                        last_keyframe = Some((vf.codec, payload.clone(), pts_ns, dts_ns));
                    }
                    unsafe {
                        push_slice_to_appsrc(api, graph.vsrc, &payload, pts_ns, dts_ns);
                    }

                    if vf.is_keyframe && !load_emitted {
                        load_emitted = true;
                        let zap_ms = start_time.elapsed().as_millis() as u64;
                        router.record_route_result(
                            url,
                            true,
                            zap_ms,
                            policy.effective_proxy_for_url(url, Some(router)).is_some(),
                            policy.ip_stack.as_code(),
                        );
                        emit_if_current(
                            ctx,
                            active_gen,
                            controls,
                            generation,
                            "load",
                            json!({
                                "generation": generation,
                                "duration": 0.0,
                                "width": video_w,
                                "height": video_h,
                                "engine": engine_label,
                            }),
                        );
                    }
                }
                PipelineEvent::AudioFrame(af) => {
                    let restart = radio && (waiting_for_keyframe
                        || active_acodec != Some(af.codec)
                        || radio_clock_reset(latest_pts_90k, af.pts_90k));
                    if radio {
                        latest_pts_90k = Some(af.pts_90k);
                        if restart {
                            waiting_for_keyframe = false;
                            active_acodec = None;
                            first_pts_90k = None;
                        }
                    }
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
                    }
                    if waiting_for_keyframe {
                        first_pts_90k = None;
                        latest_pts_90k = None;
                        active_acodec = Some(af.codec);
                        continue;
                    }
                    if active_acodec != Some(af.codec) {
                        active_acodec = Some(af.codec);
                        if radio {
                            if !af.codec.supports_software_decode() {
                                return Some("unsupported_radio_codec".into());
                            }
                            active_vcodec = None;
                            active_is_hw = false;
                            unsafe {
                                graph.teardown();
                                let (g, label) = match build_appsrc_graph(
                                    api, None, &active_decode_mode, active_acodec, active_sample_rate,
                                    active_channels, sink, now_muted, now_vol, now_paused,
                                ) {
                                    Ok(pair) => pair,
                                    Err(reason) => {
                                        pipeline_error = Some(reason);
                                        return Some("gst_radio_build".into());
                                    }
                                };
                                graph = g;
                                engine_label = label;
                            }
                            was_paused = now_paused;
                            was_muted = now_muted;
                            was_vol = now_vol;
                            if !load_emitted {
                                load_emitted = true;
                                router.record_route_result(
                                    url, true, start_time.elapsed().as_millis() as u64,
                                    policy.effective_proxy_for_url(url, Some(router)).is_some(),
                                    policy.ip_stack.as_code(),
                                );
                                emit_if_current(ctx, active_gen, controls, generation, "load",
                                    json!({"generation": generation, "duration": 0.0,
                                        "width": 0, "height": 0, "engine": engine_label}));
                            }
                        } else if let Some(vc) = active_vcodec {
                            unsafe {
                                graph.teardown();
                                match build_appsrc_graph(
                                    api,
                                    Some(vc),
                                    &active_decode_mode,
                                    active_acodec,
                                    active_sample_rate,
                                    active_channels,
                                    sink,
                                    now_muted,
                                    now_vol,
                                    now_paused,
                                ) {
                                    Ok((g, badge)) => {
                                        active_is_hw = badge.ends_with("(HW)");
                                        graph = g;
                                        engine_label = badge;
                                        was_paused = now_paused;
                                        was_muted = now_muted;
                                        was_vol = now_vol;
                                        if let Some((kc, ref bytes, kpts, kdts)) = last_keyframe {
                                            if kc == vc {
                                                push_slice_to_appsrc(
                                                    api, graph.vsrc, bytes, kpts, kdts,
                                                );
                                            }
                                        }
                                    }
                                    Err(_) => {
                                        // Keep video playing if the audio branch fails to build.
                                        if let Ok((g, badge)) = build_appsrc_graph(
                                            api,
                                            Some(vc),
                                            &active_decode_mode,
                                            None,
                                            active_sample_rate,
                                            active_channels,
                                            sink,
                                            now_muted,
                                            now_vol,
                                            now_paused,
                                        ) {
                                            active_is_hw = badge.ends_with("(HW)");
                                            graph = g;
                                            engine_label = badge;
                                            was_paused = now_paused;
                                            was_muted = now_muted;
                                            was_vol = now_vol;
                                            if let Some((kc, ref bytes, kpts, kdts)) = last_keyframe
                                            {
                                                if kc == vc {
                                                    push_slice_to_appsrc(
                                                        api, graph.vsrc, bytes, kpts, kdts,
                                                    );
                                                }
                                            }
                                        } else {
                                            pipeline_error = Some(
                                                "Failed to rebuild appsrc pipeline after audio discovery."
                                                    .to_string(),
                                            );
                                            return Some("gst_appsrc_rebuild".to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let base = if radio {
                        pace(af.pts_90k, &mut first_pts_90k, restart)
                    } else {
                        first_pts_90k.unwrap_or(af.pts_90k)
                    };
                    let a_pts_ns = Some(pts_90k_to_gst_ns(af.pts_90k, base));
                    unsafe {
                        if af.codec.supports_software_decode() {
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

        let selected = sess.selected_subtitle_track();
        for mut cue in sess.drain_subtitles() {
            if !selected
                .and_then(|idx| sess.subtitle_tracks().get(idx).map(|t| t.format))
                .is_some_and(|format| format == cue.format)
            {
                continue;
            }
            if cue.end_pts_90k <= cue.start_pts_90k {
                cue.end_pts_90k = cue.start_pts_90k.saturating_add(3 * 90_000);
            }
            if !cue.text.trim().is_empty() {
                subtitle_cues.push(cue);
                if subtitle_cues.len() > 120 {
                    let drop_n = subtitle_cues.len() - 80;
                    subtitle_cues.drain(0..drop_n);
                }
            }
        }

        if load_emitted && !waiting_for_keyframe && !now_paused && last_tick.elapsed() >= Duration::from_millis(250) {
            last_tick = Instant::now();
            let elapsed_secs = match (archive_origin.or(first_pts_90k), latest_pts_90k) {
                (Some(f), Some(l)) if l >= f => (l - f) as f64 / 90_000.0,
                _ => 0.0,
            };
            let active_sub = latest_pts_90k
                .and_then(|pts| {
                    subtitle_cues
                        .iter()
                        .rev()
                        .find(|c| pts >= c.start_pts_90k && pts <= c.end_pts_90k)
                        .map(|c| c.text.clone())
                })
                .unwrap_or_default();
            let w = if video_w > 0 {
                video_w
            } else {
                controls.video_width.load(Ordering::Relaxed)
            };
            let h = if video_h > 0 {
                video_h
            } else {
                controls.video_height.load(Ordering::Relaxed)
            };
            emit_if_current(
                ctx,
                active_gen,
                controls,
                generation,
                "progress",
                json!({
                    "generation": generation,
                    "currentTime": elapsed_secs,
                    "duration": 0.0,
                    "width": w,
                    "height": h,
                    "engine": engine_label,
                    "subtitle": active_sub,
                }),
            );
        }
        None
    };

    let mut fallback_reason: Option<String> = None;

    match probe {
        EngineRoute::RustPipeline(ContainerFormat::UdpRtp) => {
            let fam = IpFamilyPreference::from_code(policy.ip_stack.as_code());
            let sock = UdpEndpoint::parse_with_family(url, fam)
                .and_then(|ep| ep.bind_socket().map_err(|e| e.to_string()))?;
            let mut buf = [0u8; 65_536];
            let mut skipped_packets = false;
            while !controls.stop.load(Ordering::Acquire) {
                match sock.recv(&mut buf) {
                    Ok(n) if n > 0 => {
                        if controls.paused.load(Ordering::Relaxed) {
                            skipped_packets = true;
                            if let Some(fb) = handle_events(&[], &mut session) {
                                fallback_reason = Some(fb);
                                break;
                            }
                            continue;
                        }
                        if skipped_packets {
                            session.notify_segment_boundary(true);
                            skipped_packets = false;
                        }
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
                        if let Some(fb) = handle_events(&[], &mut session) {
                            fallback_reason = Some(fb);
                            break;
                        }
                        continue;
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
        EngineRoute::RustPipeline(ContainerFormat::HlsManifest) => {
            let mut tracker = hls_tracker(controls.archive);
            let mut audio_tracker = hls_tracker(controls.archive);
            let mut manifest_url = url.to_string();
            let mut audio_urls = Vec::new();
            let mut hls_sub_uris: Vec<(usize, String)> = Vec::new();
            let mut fetched_init_map: Option<String> = None;
            let mut fetched_vtt_segs: HashSet<String> = HashSet::new();
            let mut master_redirects = 0usize;
            let mut consecutive_seg_errors = 0usize;
            let mut last_sub_uri = None;
            let mut audio_index = 0;
            let mut replay_time = 0.0;
            let mut audio_time = 0.0;
            let mut pending_audio = std::collections::VecDeque::new();
            let fetch = |uri: &str| {
                http_get_bytes_with_policy(uri, user_agent, referer, 15_000, policy, Some(router))
            };

            'poll: while !controls.stop.load(Ordering::Acquire) {
                let resuming_live = reload_hls.get();
                if resuming_live {
                    while controls.paused.load(Ordering::Acquire)
                        && !controls.stop.load(Ordering::Acquire)
                    {
                        thread::sleep(Duration::from_millis(40));
                    }
                    if controls.stop.load(Ordering::Acquire) {
                        break;
                    }
                    tracker = hls_tracker(controls.archive);
                    audio_tracker = hls_tracker(controls.archive);
                    audio_index = external_audio.get().0;
                    consecutive_seg_errors = 0;
                    fetched_vtt_segs.clear();
                    session.notify_segment_boundary(true);
                    session.reset_external_audio();
                    reload_hls.set(false);
                }
                let poll_start = Instant::now();
                let bytes = http_get_bytes_with_policy(
                    &manifest_url,
                    user_agent,
                    referer,
                    12_000,
                    policy,
                    Some(router),
                )?;
                if controls.stop.load(Ordering::Acquire) {
                    break;
                }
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
                        master_redirects += 1;
                        if master_redirects > MAX_HLS_MASTER_REDIRECTS {
                            return Err("Too many nested HLS master playlists.".to_string());
                        }
                        if let Some(best) =
                            select_best_variant_with_options(&vars, 0, 0, HdrPreference::Auto)
                        {
                            if best.requires_audio_fallback() {
                                fallback_reason = Some("hls_external_audio".into());
                                break;
                            }
                            if let Some(preferred) = &best.audio_uri {
                                audio_urls = audio_choices(
                                    &manifest_url,
                                    &text,
                                    best.audio_group.as_deref(),
                                    preferred,
                                );
                                external_audio.set((0, audio_urls.len()));
                            }
                            manifest_url = best.uri.clone();
                            continue;
                        } else {
                            fallback_reason = Some("empty_hls_master".into());
                            break;
                        }
                    }
                    HlsManifest::Media(media) => {
                        // ENDLIST can arrive with the last live segments. Keep their original
                        // timeline and rendition queues through the final poll.
                        if replay_time == 0.0 && !resuming_live {
                            live_hls.set(!media.is_endlist && !controls.archive);
                        }
                        if let Err(reason) = tracker.ingest_playlist(&media) {
                            fallback_reason = Some(reason.as_code_str().to_string());
                            break;
                        }
                        if let Some(map_uri) = &media.init_map_uri {
                            if fetched_init_map.as_ref() != Some(map_uri) {
                                if controls.stop.load(Ordering::Acquire) {
                                    break;
                                }
                                let init = http_get_bytes_with_policy(
                                    map_uri,
                                    user_agent,
                                    referer,
                                    12_000,
                                    policy,
                                    Some(router),
                                );
                                if !init.is_ok_and(|b| session.set_fmp4_init(&b)) {
                                    fallback_reason = Some("fmp4_hls".into());
                                    break;
                                }
                                fetched_init_map = Some(map_uri.clone());
                            }
                        }
                        if media.is_endlist
                            && !live_hls.get()
                            && replay_time == 0.0
                            && playbin_blocked_reason(url, user_agent, referer, policy, router)
                                .is_none()
                        {
                            fallback_reason = Some("hls_vod_seekable".into());
                            break;
                        }
                        let mut downloaded_any = false;
                        let mut refresh_audio = true;
                        loop {
                            while controls.paused.load(Ordering::Relaxed)
                                && !controls.stop.load(Ordering::Acquire)
                            {
                                if let Some(fb) = handle_events(&[], &mut session) {
                                    fallback_reason = Some(fb);
                                    break;
                                }
                                thread::sleep(Duration::from_millis(40));
                            }
                            if fallback_reason.is_some() || controls.stop.load(Ordering::Acquire) {
                                break;
                            }
                            if reload_hls.get() {
                                continue 'poll;
                            }
                            if !live_hls.get() && tracker.queued_count() == 0 {
                                break;
                            }
                            // Buffered segments contain the old track. Switch before demuxing the next one.
                            if controls.next_audio.load(Ordering::Acquire)
                                && (!live_hls.get() || is_ts_radio(session.demux_stats(), external_audio.get().1))
                                && let Some(fb) = handle_events(&[], &mut session)
                            {
                                fallback_reason = Some(fb);
                                break;
                            }
                            let changed = audio_index != external_audio.get().0;
                            if changed {
                                audio_index = external_audio.get().0;
                                audio_tracker = hls_tracker(controls.archive);
                                session.reset_external_audio();
                                audio_time = 0.0;
                                pending_audio.clear();
                            }
                            if (refresh_audio || changed)
                                && let Some(uri) = audio_urls.get(audio_index)
                            {
                                refresh_audio = false;
                                if audio_tracker
                                    .ingest_external_audio(uri, &mut session, fetch)
                                    .is_err()
                                {
                                    fallback_reason = Some("hls_external_audio".into());
                                    break;
                                }
                            }
                            if resuming_live && media.is_endlist {
                                // Pace the last video segment and all overlapping audio together.
                                live_hls.set(false);
                                let duration = tracker.retain_tail(0.0);
                                replay_time = media.segments.iter().map(|s| s.duration_secs).sum::<f64>() - duration;
                                audio_time = replay_time + duration - audio_tracker.retain_tail(duration);
                            }
                            let next_vid = tracker.pop_next_segment();
                            let next_aud = if live_hls.get() {
                                audio_tracker.pop_next_segment()
                            } else {
                                None
                            };
                            if (next_vid.is_none() && next_aud.is_none())
                                || controls.stop.load(Ordering::Acquire)
                            {
                                break;
                            }
                            let from = replay_time;
                            if let Some(seg) = &next_vid {
                                let interval = if resuming_live && media.is_endlist {
                                    SubtitleWindow::Final(seg.duration_secs)
                                } else if live_hls.get() {
                                    SubtitleWindow::Live
                                } else {
                                    SubtitleWindow::Replay(replay_time, replay_time + seg.duration_secs)
                                };
                                replay_time += seg.duration_secs;
                                let base = session
                                    .subtitle_tracks()
                                    .len()
                                    .saturating_sub(hls_sub_uris.len());
                                let selected = session
                                    .selected_subtitle_track()
                                    .and_then(|i| i.checked_sub(base));
                                if selected != last_sub_uri {
                                    fetched_vtt_segs.clear();
                                    last_sub_uri = selected;
                                }
                                if let Some((_, uri)) = selected.and_then(|i| hls_sub_uris.get(i))
                                    && !fetched_vtt_segs.contains(uri)
                                    && let Ok(bytes) = fetch(uri)
                                {
                                    let text = String::from_utf8_lossy(&bytes);
                                    if text.trim_start().starts_with("WEBVTT") {
                                        session.push_subtitle_text(&text, 0);
                                        fetched_vtt_segs.insert(uri.clone());
                                    } else {
                                        for url in subtitle_segments(uri, &text, interval) {
                                            if controls.stop.load(Ordering::Acquire) {
                                                break;
                                            }
                                            if fetched_vtt_segs.len() > 240 {
                                                fetched_vtt_segs.clear();
                                            }
                                            if !fetched_vtt_segs.contains(&url)
                                                && let Ok(vtt) = fetch(&url)
                                            {
                                                session.push_subtitle_text(
                                                    &String::from_utf8_lossy(&vtt),
                                                    0,
                                                );
                                                fetched_vtt_segs.insert(url);
                                            }
                                        }
                                    }
                                }
                            }

                            if !live_hls.get() {
                                // Pause and pace outside libcurl's transfer timeout. The GET helper
                                // bounds each segment, and both tracks retain decoder order.
                                let mut video = Vec::new();
                                if let Some(seg) = next_vid {
                                    let bytes = fetch(&seg.uri)?;
                                    session.notify_segment_boundary(seg.discontinuity);
                                    for chunk in bytes.chunks(16384) {
                                        video.extend(session.push_chunk(chunk));
                                    }
                                    video.extend(session.flush());
                                }
                                // Renditions can use different segment lengths. Keep audio beyond
                                // this video interval for the next pass instead of playing it early.
                                while audio_time + 0.05 < replay_time
                                    && !controls.stop.load(Ordering::Acquire)
                                {
                                    let Some(seg) = audio_tracker.pop_next_segment() else {
                                        break;
                                    };
                                    audio_time += seg.duration_secs;
                                    if audio_time <= from + 0.05 {
                                        continue;
                                    }
                                    let bytes = fetch(&seg.uri)?;
                                    session.notify_external_audio_segment(seg.discontinuity);
                                    for chunk in bytes.chunks(16384) {
                                        pending_audio
                                            .extend(session.push_external_audio_chunk(chunk));
                                    }
                                    pending_audio.extend(session.flush_external_audio());
                                    // Bound unmatched audio if the two playlists have unrelated timestamps.
                                    if pending_audio.len() > 8192 {
                                        return Err("HLS audio is out of sync.".into());
                                    }
                                }
                                downloaded_any = true;
                                playing_segment.set(true);
                                let mut video = video.into_iter().peekable();
                                while video.peek().is_some()
                                    || (tracker.queued_count() == 0
                                        && media.is_endlist
                                        && !pending_audio.is_empty())
                                {
                                    if controls.stop.load(Ordering::Acquire) {
                                        break;
                                    }
                                    let batch = if controls.paused.load(Ordering::Acquire) {
                                        thread::sleep(Duration::from_millis(40));
                                        None
                                    } else if matches!(
                                        pending_audio.front(),
                                        Some(PipelineEvent::FallbackToNativePlayer(_))
                                    ) || matches!((pending_audio.front(), video.peek()),
                                        (Some(PipelineEvent::AudioFrame(a)), Some(PipelineEvent::VideoFrame(v)))
                                            if a.pts_90k <= v.pts_90k)
                                    {
                                        pending_audio.pop_front()
                                    } else {
                                        video.next().or_else(|| pending_audio.pop_front())
                                    };
                                    if let Some(fb) = handle_events(batch.as_slice(), &mut session)
                                    {
                                        fallback_reason = Some(fb);
                                        break;
                                    }
                                }
                                playing_segment.set(false);
                                if fallback_reason.is_some() || tracker.queued_count() == 0 {
                                    break;
                                }
                                continue;
                            }
                            if let Some(seg) = next_vid {
                                // Pace radio after download, outside the transfer timeout. A whole
                                // segment can exceed the sink's four-second audio queue.
                                let mut radio_frames = Vec::new();
                                session.notify_segment_boundary(seg.discontinuity);
                                let seg_res = http_stream_chunks_with_policy(
                                    &seg.uri,
                                    user_agent,
                                    referer,
                                    15_000,
                                    policy,
                                    Some(router),
                                    &controls.stop,
                                    |chunk| {
                                        let evs = session.push_chunk(chunk);
                                        if is_ts_radio(session.demux_stats(), external_audio.get().1) {
                                            radio_frames.extend(evs);
                                            if radio_frames.len() > 8192 {
                                                fallback_reason = Some("oversized_radio_segment".into());
                                                return false;
                                            }
                                            return true;
                                        }
                                        if let Some(fb) = handle_events(&evs, &mut session) {
                                            fallback_reason = Some(fb);
                                            return false;
                                        }
                                        true
                                    },
                                );
                                if fallback_reason.is_some()
                                    || controls.stop.load(Ordering::Acquire)
                                {
                                    break;
                                }
                                match seg_res {
                                    Ok(()) => {
                                        downloaded_any = true;
                                        consecutive_seg_errors = 0;
                                        let fl = session.flush();
                                        if radio_frames.is_empty() {
                                            if let Some(fb) = handle_events(&fl, &mut session) {
                                                fallback_reason = Some(fb);
                                                break;
                                            }
                                        } else {
                                            playing_segment.set(true);
                                            for frame in radio_frames.into_iter().chain(fl) {
                                                if reload_hls.get() || controls.stop.load(Ordering::Acquire) {
                                                    break;
                                                }
                                                if let Some(fb) = handle_events(&[frame], &mut session) {
                                                    fallback_reason = Some(fb);
                                                    break;
                                                }
                                            }
                                            playing_segment.set(false);
                                            if fallback_reason.is_some() {
                                                break;
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        consecutive_seg_errors += 1;
                                        if consecutive_seg_errors >= 3 {
                                            return Err(err);
                                        }
                                    }
                                }
                            }
                            if reload_hls.get() {
                                continue 'poll;
                            }
                            if let Some(aseg) = next_aud {
                                if controls.stop.load(Ordering::Acquire) {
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
                                    &controls.stop,
                                    |chunk| {
                                        let evs = session.push_external_audio_chunk(chunk);
                                        if let Some(fb) = handle_events(&evs, &mut session) {
                                            fallback_reason = Some(fb);
                                            return false;
                                        }
                                        true
                                    },
                                );
                                if fallback_reason.is_some()
                                    || controls.stop.load(Ordering::Acquire)
                                {
                                    break;
                                }
                                if aseg_res.is_err() {
                                    fallback_reason = Some("hls_external_audio".into());
                                    break;
                                }
                                let fl = session.flush_external_audio();
                                if let Some(fb) = handle_events(&fl, &mut session) {
                                    fallback_reason = Some(fb);
                                    break;
                                }
                            }
                        }

                        if fallback_reason.is_some() || media.is_endlist {
                            break;
                        }
                        let wait_ms = if downloaded_any {
                            (media.target_duration_secs * 450.0).clamp(450.0, 2000.0) as u64
                        } else {
                            (media.target_duration_secs * 250.0).clamp(350.0, 1000.0) as u64
                        };
                        let rem =
                            Duration::from_millis(wait_ms).saturating_sub(poll_start.elapsed());
                        if rem > Duration::from_millis(40) {
                            let sleep_start = Instant::now();
                            while !controls.stop.load(Ordering::Acquire)
                                && sleep_start.elapsed() < rem
                            {
                                if let Some(fb) = handle_events(&[], &mut session) {
                                    fallback_reason = Some(fb);
                                    break;
                                }
                                thread::sleep(Duration::from_millis(40));
                            }
                            if fallback_reason.is_some() {
                                break;
                            }
                        }
                    }
                }
            }
        }
        _ => {
            let res = http_stream_chunks_with_policy(
                url,
                user_agent,
                referer,
                0,
                policy,
                Some(router),
                &controls.stop,
                |chunk| {
                    // Backpressure the HTTP reader instead of filling a paused appsrc.
                    while controls.paused.load(Ordering::Acquire) {
                        if controls.stop.load(Ordering::Acquire) {
                            return false;
                        }
                        if let Some(fb) = handle_events(&[], &mut session) {
                            fallback_reason = Some(fb);
                            return false;
                        }
                        thread::sleep(Duration::from_millis(40));
                    }
                    let evs = session.push_chunk(chunk);
                    if let Some(fb) = handle_events(&evs, &mut session) {
                        fallback_reason = Some(fb);
                        return false;
                    }
                    true
                },
            );
            if let Err(e) = res {
                if !controls.stop.load(Ordering::Acquire) {
                    return Err(e);
                }
            } else if fallback_reason.is_none()
                && !controls.stop.load(Ordering::Acquire)
            {
                let fl = session.flush();
                if let Some(fb) = handle_events(&fl, &mut session) {
                    fallback_reason = Some(fb);
                }
            }
        }
    }

    drop(handle_events);

    if fallback_reason.is_none()
        && pipeline_error.is_none()
        && load_emitted
        && !controls.stop.load(Ordering::Acquire)
        && !matches!(probe, EngineRoute::RustPipeline(ContainerFormat::UdpRtp))
    {
        graph.send_eos_and_drain(&controls.stop, Duration::from_secs(4));
        emit_if_current(
            ctx,
            active_gen,
            controls,
            generation,
            "end",
            json!({ "generation": generation }),
        );
    }

    unsafe {
        graph.teardown();
    }

    if let Some(err) = pipeline_error {
        return Err(err);
    }
    if let Some(fb) = fallback_reason {
        return Ok(Some(fb));
    }
    if !load_emitted && !controls.stop.load(Ordering::Acquire) {
        return Err("No decodable video stream received.".to_string());
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_standalone_ts_audio_can_start_without_a_video_keyframe() {
        let mut stats = ferrite_media::TsDemuxStats::default();
        assert!(!is_ts_radio(stats, 0));
        stats.audio_pid = Some(258);
        assert!(is_ts_radio(stats, 0));
        assert!(!is_ts_radio(stats, 1));
        stats.video_pid = Some(257);
        assert!(!is_ts_radio(stats, 0));
    }

    #[test]
    fn radio_reanchors_after_timestamp_discontinuities() {
        assert!(radio_clock_reset(Some(900_000), 0));
        assert!(radio_clock_reset(Some(0), 900_000));
        assert!(!radio_clock_reset(Some(45_000), 46_920));
        assert!(!radio_clock_reset(None, 900_000));
    }

    #[test]
    fn rtp_resume_accepts_a_large_sequence_gap() {
        let mut session = TsMediaSession::new("rtp://239.1.2.3:5000", 550.0);
        let mut pkt = [0u8; 200];
        pkt[0] = 0x80;
        pkt[1] = 33;
        pkt[12] = 0x47;
        session.push_udp_datagram(&pkt);
        session.notify_segment_boundary(true);
        pkt[2..4].copy_from_slice(&40000u16.to_be_bytes());
        session.push_udp_datagram(&pkt);
        assert_eq!(session.rtp_stats().rtp_packets, 2);
        assert_eq!(session.rtp_stats().duplicate_or_late, 0);
    }

    #[test]
    fn resume_when_live_broadcast_ends_keeps_only_the_last_segment() {
        let text = "#EXTM3U\n#EXTINF:2,\na\n#EXTINF:2,\nb\n#EXTINF:2,\nc\n#EXT-X-ENDLIST";
        let HlsManifest::Media(list) = parse_hls_manifest("https://example.test/list.m3u8", text)
        else {
            panic!()
        };
        let mut audio = hls_tracker(false);
        audio.ingest_playlist(&list).unwrap();
        let mut video = list.clone();
        video.segments[2].duration_secs = 3.5;
        let mut tracker = hls_tracker(false);
        tracker.ingest_playlist(&video).unwrap();
        let duration = tracker.retain_tail(0.0);
        assert_eq!(duration, 3.5);
        assert_eq!(audio.retain_tail(duration), 4.0);
        assert_eq!(audio.queued_count(), 2);
        assert_eq!(tracker.pop_next_segment().unwrap().uri, "https://example.test/c");
        assert!(tracker.pop_next_segment().is_none());
    }

    #[test]
    fn growing_archive_starts_at_the_beginning_with_matching_subtitles() {
        let url = "https://example.test/list.m3u8";
        let text = "#EXTM3U\n#EXTINF:2,\na\n#EXTINF:2,\nb\n#EXTINF:2,\nc\n#EXTINF:2,\nd";
        let HlsManifest::Media(list) = parse_hls_manifest(url, text) else {
            panic!()
        };
        for (archive, expected) in [(true, 4), (false, 3)] {
            let mut tracker = hls_tracker(archive);
            tracker.ingest_playlist(&list).unwrap();
            assert_eq!(tracker.queued_count(), expected);
        }
        assert_eq!(
            subtitle_segments(url, text, SubtitleWindow::Replay(0., 3.)),
            ["https://example.test/a", "https://example.test/b"]
        );
        assert_eq!(subtitle_segments(url, text, SubtitleWindow::Live).len(), 3);
        assert_eq!(subtitle_segments(url, text, SubtitleWindow::Final(8.)).len(), 4);
        assert_eq!(
            subtitle_segments(url, text, SubtitleWindow::Final(2.)),
            ["https://example.test/d"]
        );
    }

    #[test]
    fn external_choices_stay_in_the_selected_group() {
        let manifest = r#"#EXTM3U
    #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="main",NAME="one",URI="a.m3u8"
    #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="other",NAME="two",URI="b.m3u8"
    #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="main",NAME="three",URI="c.m3u8"
    "#;
        assert_eq!(
            audio_choices(
                "https://example.test/list.m3u8",
                manifest,
                Some("main"),
                "https://example.test/c.m3u8"
            ),
            ["https://example.test/c.m3u8", "https://example.test/a.m3u8"]
        );
    }

    #[test]
    fn empty_native_bypass_keeps_private_suffixes() {
        let policy = parse_network_policy(Some(&json!({"noProxy":["  "]})));
        assert!(policy.should_bypass_proxy("stream.local"));
        assert!(policy.should_bypass_proxy("stream.lan"));
    }

    #[test]
    fn subtitle_selection_cycles_through_off_and_handles_no_tracks() {
        let mut t = Tracks::default();
        assert_eq!(t.next_subtitle(), None);
        t.subtitle_count = 2;
        for expected in [Some(0), Some(1), None, Some(0)] {
            t.subtitle = t.next_subtitle();
            assert_eq!(t.subtitle, expected);
        }
    }

    #[test]
    fn normalizes_local_http_and_multicast_sources_safely() {
        assert_eq!(
            normalize_media_url("file:///films/My%20Movie.mp4").as_deref(),
            Some("/films/My Movie.mp4")
        );
        assert_eq!(
            normalize_media_url("/films/100%25.mp4").as_deref(),
            Some("/films/100%25.mp4")
        );
        assert_eq!(
            normalize_media_url("https://example.invalid/live.m3u8").as_deref(),
            Some("https://example.invalid/live.m3u8")
        );
        assert_eq!(
            normalize_media_url("udp://239.0.0.1:5000").as_deref(),
            Some("udp://239.0.0.1:5000")
        );
        assert_eq!(normalize_media_url("file://host.example/films/film.mp4"), None);
        assert_eq!(normalize_media_url("file:///tmp/movie%00.mp4"), None);
        assert_eq!(normalize_media_url("http://example.invalid/live\r\nX: y"), None);
        assert_eq!(normalize_media_url("http://example.invalid/has space.mp4"), None);
        assert_eq!(normalize_media_url("asset:/missing"), None);
        assert_eq!(normalize_media_url("relative.mp4"), None);
    }

    #[test]
    fn direct_container_check_only_inspects_url_path() {
        assert!(is_direct_container_url_path("https://cdn.example/video.mp4?token=1"));
        assert!(is_direct_container_url_path("https://cdn.example/clip.webm#t=10"));
        assert!(!is_direct_container_url_path("https://edge.mp4.cdn.example/live"));
        assert!(!is_direct_container_url_path("https://cdn.example/live?ext=.mp4"));
    }

    #[test]
    fn playbin_guard_blocks_custom_headers_and_allows_local_paths() {
        let mut policy = NetworkPolicy::default();
        let router = SmartRouter::new();
        assert!(playbin_blocked_reason("/tmp/a.webm", Some("UA"), Some("Ref"), &policy, &router).is_none());
        assert!(playbin_blocked_reason("http://127.0.0.1/live.ts", Some("CustomUA"), None, &policy, &router).is_some());
        assert!(playbin_blocked_reason("http://127.0.0.1/live.ts", None, Some("https://ref"), &policy, &router).is_some());
        assert!(playbin_blocked_reason("http://127.0.0.1/vod.webm", None, None, &policy, &router).is_none());
        policy.ip_stack = IpStackMode::Ipv6Only;
        assert!(playbin_blocked_reason("http://127.0.0.1/vod.webm", None, None, &policy, &router).is_some());
    }
}
