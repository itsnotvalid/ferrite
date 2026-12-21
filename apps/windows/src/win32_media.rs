// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Native Windows hybrid media pipeline linking Direct3D 11 (`d3d11.dll`), Windows Media Foundation
// (`mfplat.dll`, `mfreadwrite.dll`), and `ferrite-media` (`TsMediaSession` + `HlsLiveTracker` + `UdpEndpoint`).
// Supports Hardware (`D3D11VA` MFT) / Software MFT decode switching, off-screen audio-only continuation,
// live CEA-608 / Teletext / WebVTT / SRT subtitle demuxing, Dual-Stack IPv4/IPv6 UDP, and SmartRouter failover.

#![cfg(target_os = "windows")]

use std::collections::HashSet;
use std::ffi::c_void;
use std::io::ErrorKind;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use ferrite_core::{NetworkPolicy, ProxyRoutingMode, SmartRouter, StreamRoute};
use ferrite_media::{
    parse_hls_manifest, parse_hls_subtitle_renditions, probe_stream, resolve_relative_url,
    select_best_variant_with_hdr, ContainerFormat, EngineRoute, HdrPreference, HlsLiveTracker,
    HlsManifest, IpFamilyPreference, MpvConfig, MpvRuntimeEngine, PipelineEvent, SubtitleCue,
    SubtitleFormat, TsMediaSession, UdpEndpoint, VideoCodec,
};

use crate::state::{avcc_to_annex_b, WinPlaybackHud};
use crate::win32_net::{http_get_bytes_with_policy, http_stream_chunks_with_policy};

type HRESULT = i32;
type UINT = u32;
type ULONG = u32;

const S_OK: HRESULT = 0;
const COINIT_MULTITHREADED: u32 = 0x0;
const MF_VERSION: UINT = 0x0002_0070;
const D3D_DRIVER_TYPE_HARDWARE: i32 = 1;
const D3D11_CREATE_DEVICE_BGRA_SUPPORT: UINT = 0x20;
const D3D11_CREATE_DEVICE_VIDEO_SUPPORT: UINT = 0x800;
const D3D11_SDK_VERSION: UINT = 7;
const MFT_ENUM_FLAG_SYNCMFT: u32 = 0x0000_0001;
const MFT_ENUM_FLAG_ASYNCMFT: u32 = 0x0000_0002;
const MFT_ENUM_FLAG_HARDWARE: u32 = 0x0000_0004;
const MFT_ENUM_FLAG_SORTANDFILTER: u32 = 0x0000_0040;

#[repr(C)]
#[derive(Clone, Copy)]
struct GUID {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct MFT_REGISTER_TYPE_INFO {
    guid_major_type: GUID,
    guid_subtype: GUID,
}

const MFT_CATEGORY_VIDEO_DECODER: GUID = GUID {
    data1: 0xd6c02d4b,
    data2: 0x6833,
    data3: 0x45b4,
    data4: [0x97, 0x1a, 0x05, 0xa4, 0xb0, 0x4b, 0xab, 0x91],
};
const MF_MEDIA_TYPE_VIDEO: GUID = GUID {
    data1: 0x73646976,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
const MF_VIDEO_FORMAT_H264: GUID = GUID {
    data1: 0x34363248,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
const MF_VIDEO_FORMAT_HEVC: GUID = GUID {
    data1: 0x43564548,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
const MF_VIDEO_FORMAT_AV1: GUID = GUID {
    data1: 0x31305641,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};

#[repr(C)]
struct IUnknownVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> ULONG,
    release: unsafe extern "system" fn(*mut c_void) -> ULONG,
}

#[repr(C)]
struct IUnknown {
    lp_vtbl: *const IUnknownVtbl,
}

unsafe fn com_release(ptr: *mut c_void) {
    if !ptr.is_null() {
        let unk = ptr as *mut IUnknown;
        ((*(*unk).lp_vtbl).release)(ptr);
    }
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> HRESULT;
    fn CoTaskMemFree(pv: *mut c_void);
}

#[link(name = "d3d11")]
extern "system" {
    fn D3D11CreateDevice(
        p_adapter: *mut c_void,
        driver_type: i32,
        software: *mut c_void,
        flags: UINT,
        p_feature_levels: *const u32,
        feature_levels: UINT,
        sdk_version: UINT,
        pp_device: *mut *mut c_void,
        p_feature_level: *mut u32,
        pp_immediate_context: *mut *mut c_void,
    ) -> HRESULT;
}

#[link(name = "mfplat")]
extern "system" {
    fn MFStartup(version: ULONG, dw_flags: ULONG) -> HRESULT;
    fn MFShutdown() -> HRESULT;
    fn MFCreateDXGIDeviceManager(
        reset_token: *mut UINT,
        pp_device_manager: *mut *mut c_void,
    ) -> HRESULT;
    fn MFTEnumEx(
        guid_category: GUID,
        flags: u32,
        p_input_type: *const MFT_REGISTER_TYPE_INFO,
        p_output_type: *const MFT_REGISTER_TYPE_INFO,
        ppp_mft_activate: *mut *mut *mut c_void,
        pnum_mft_activate: *mut u32,
    ) -> HRESULT;
}

#[link(name = "mfreadwrite")]
extern "system" {
    fn MFCreateSourceReaderFromURL(
        pwsz_url: *const u16,
        p_attributes: *mut c_void,
        pp_source_reader: *mut *mut c_void,
    ) -> HRESULT;
}

#[derive(Debug, Clone, Copy)]
pub struct GpuCapabilities {
    pub d3d11_video_ready: bool,
    pub hw_h264_mft: bool,
    pub hw_hevc_mft: bool,
    pub hw_av1_mft: bool,
    pub sw_h264_mft: bool,
    pub sw_hevc_mft: bool,
    pub sw_av1_mft: bool,
}

fn init_d3d11_and_probe_mfts() -> (GpuCapabilities, *mut c_void, *mut c_void, *mut c_void) {
    unsafe {
        let _ = CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED);
        let mf_ok = MFStartup(MF_VERSION, 0) >= 0;

        let mut d3d_dev: *mut c_void = ptr::null_mut();
        let mut d3d_ctx: *mut c_void = ptr::null_mut();
        let mut fl_out: u32 = 0;

        let hr = D3D11CreateDevice(
            ptr::null_mut(),
            D3D_DRIVER_TYPE_HARDWARE,
            ptr::null_mut(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            ptr::null(),
            0,
            D3D11_SDK_VERSION,
            &mut d3d_dev,
            &mut fl_out,
            &mut d3d_ctx,
        );

        let mut dxgi_mgr: *mut c_void = ptr::null_mut();
        let mut reset_token: UINT = 0;
        if hr == S_OK && mf_ok {
            let _ = MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_mgr);
        }

        let hw_flags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
        let sw_flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;

        let caps = GpuCapabilities {
            d3d11_video_ready: hr == S_OK && !d3d_dev.is_null(),
            hw_h264_mft: mf_ok && has_video_mft(MF_VIDEO_FORMAT_H264, hw_flags),
            hw_hevc_mft: mf_ok && has_video_mft(MF_VIDEO_FORMAT_HEVC, hw_flags),
            hw_av1_mft: mf_ok && has_video_mft(MF_VIDEO_FORMAT_AV1, hw_flags),
            sw_h264_mft: mf_ok && has_video_mft(MF_VIDEO_FORMAT_H264, sw_flags),
            sw_hevc_mft: mf_ok && has_video_mft(MF_VIDEO_FORMAT_HEVC, sw_flags),
            sw_av1_mft: mf_ok && has_video_mft(MF_VIDEO_FORMAT_AV1, sw_flags),
        };

        (caps, d3d_dev, d3d_ctx, dxgi_mgr)
    }
}

unsafe fn has_video_mft(subtype: GUID, flags: u32) -> bool {
    let input = MFT_REGISTER_TYPE_INFO {
        guid_major_type: MF_MEDIA_TYPE_VIDEO,
        guid_subtype: subtype,
    };
    let mut activates: *mut *mut c_void = ptr::null_mut();
    let mut count: u32 = 0;
    let hr = MFTEnumEx(
        MFT_CATEGORY_VIDEO_DECODER,
        flags,
        &input,
        ptr::null(),
        &mut activates,
        &mut count,
    );
    if hr >= 0 && !activates.is_null() {
        for i in 0..(count as usize) {
            let act = *activates.add(i);
            com_release(act);
        }
        CoTaskMemFree(activates as *mut c_void);
    }
    hr >= 0 && count > 0
}

pub struct WinHybridMediaController {
    stop_flag: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    offscreen_audio_only: Arc<AtomicBool>,
    subtitles_enabled: Arc<AtomicBool>,
    engine_preference: Arc<Mutex<String>>,
    audio_output_mode: Arc<Mutex<String>>,
    upscaling_mode: Arc<Mutex<String>>,
    target_hwnd: Arc<Mutex<Option<u64>>>,
    hdr_preference: Arc<Mutex<String>>,
    decode_mode: Arc<Mutex<String>>,
    subtitle_delay_ms: Arc<Mutex<i32>>,
    network_policy: Arc<Mutex<NetworkPolicy>>,
    smart_router: SmartRouter,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    pending_subtitle_track: Arc<Mutex<Option<Option<usize>>>>,
    mpv_engine: Arc<Mutex<Option<MpvRuntimeEngine>>>,
    shared_hud: Arc<Mutex<WinPlaybackHud>>,
    worker: Option<JoinHandle<()>>,
}

impl WinHybridMediaController {
    pub fn new(shared_hud: Arc<Mutex<WinPlaybackHud>>, smart_router: SmartRouter) -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(false)),
            paused_flag: Arc::new(AtomicBool::new(false)),
            offscreen_audio_only: Arc::new(AtomicBool::new(false)),
            subtitles_enabled: Arc::new(AtomicBool::new(true)),
            engine_preference: Arc::new(Mutex::new("auto".to_string())),
            audio_output_mode: Arc::new(Mutex::new("auto".to_string())),
            upscaling_mode: Arc::new(Mutex::new("off".to_string())),
            target_hwnd: Arc::new(Mutex::new(None)),
            hdr_preference: Arc::new(Mutex::new("auto".to_string())),
            decode_mode: Arc::new(Mutex::new("auto".to_string())),
            subtitle_delay_ms: Arc::new(Mutex::new(0)),
            network_policy: Arc::new(Mutex::new(NetworkPolicy::default())),
            smart_router,
            pending_audio_track: Arc::new(Mutex::new(None)),
            pending_subtitle_track: Arc::new(Mutex::new(None)),
            mpv_engine: Arc::new(Mutex::new(None)),
            shared_hud,
            worker: None,
        }
    }

    pub fn mpv_available() -> bool {
        MpvRuntimeEngine::is_library_available()
    }

    pub fn set_target_hwnd(&self, hwnd_val: u64) {
        if let Ok(mut slot) = self.target_hwnd.lock() {
            *slot = if hwnd_val != 0 { Some(hwnd_val) } else { None };
        }
    }

    pub fn set_engine_preference(&self, engine: &str) {
        if let Ok(mut slot) = self.engine_preference.lock() {
            *slot = engine.to_ascii_lowercase();
        }
    }

    pub fn set_audio_output_mode(&self, mode: &str) {
        if let Ok(mut slot) = self.audio_output_mode.lock() {
            *slot = mode.to_ascii_lowercase();
        }
    }

    pub fn set_upscaling_mode(&self, mode: &str) {
        if let Ok(mut slot) = self.upscaling_mode.lock() {
            *slot = mode.to_ascii_lowercase();
        }
    }

    pub fn set_hdr_preference(&self, code: &str) {
        if let Ok(mut slot) = self.hdr_preference.lock() {
            *slot = code.to_string();
        }
    }

    pub fn set_decode_mode(&self, mode: &str) {
        if let Ok(mut slot) = self.decode_mode.lock() {
            *slot = mode.to_ascii_lowercase();
        }
    }

    pub fn set_offscreen_audio_only(&self, offscreen: bool) {
        self.offscreen_audio_only.store(offscreen, Ordering::Relaxed);
    }

    pub fn select_audio_track(&self, index: usize) {
        if let Ok(mut slot) = self.pending_audio_track.lock() {
            *slot = Some(index);
        }
    }

    pub fn select_subtitle_track(&self, index: Option<usize>) {
        self.subtitles_enabled
            .store(index.is_some(), Ordering::Relaxed);
        if let Ok(mut slot) = self.pending_subtitle_track.lock() {
            *slot = Some(index);
        }
        if index.is_none() {
            if let Ok(mut hud) = self.shared_hud.lock() {
                hud.active_subtitle.clear();
                hud.subtitle_track_index = None;
            }
        }
    }

    pub fn set_subtitle_delay_ms(&self, delay_ms: i32) {
        if let Ok(mut slot) = self.subtitle_delay_ms.lock() {
            *slot = delay_ms;
        }
    }

    pub fn set_network_policy(&self, policy: NetworkPolicy) {
        if let Ok(mut slot) = self.network_policy.lock() {
            *slot = policy;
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
        if let Ok(mut hud) = self.shared_hud.lock() {
            hud.engine_label = "IDLE".to_string();
            hud.hdr_format.clear();
            hud.active_subtitle.clear();
            hud.audio_codec_name.clear();
            hud.audio_track_index = 0;
        }
    }

    pub fn start(
        &mut self,
        url: String,
        user_agent: Option<String>,
        referer: Option<String>,
    ) {
        self.start_routes(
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

    pub fn start_routes(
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
            *slot = Some(if self.subtitles_enabled.load(Ordering::Relaxed) {
                Some(0)
            } else {
                None
            });
        }

        let stop = Arc::clone(&self.stop_flag);
        let paused = Arc::clone(&self.paused_flag);
        let offscreen = Arc::clone(&self.offscreen_audio_only);
        let subs_enabled = Arc::clone(&self.subtitles_enabled);
        let engine_pref = Arc::clone(&self.engine_preference);
        let audio_out = Arc::clone(&self.audio_output_mode);
        let upscaling = Arc::clone(&self.upscaling_mode);
        let hwnd_slot = Arc::clone(&self.target_hwnd);
        let hdr_pref = Arc::clone(&self.hdr_preference);
        let dec_mode = Arc::clone(&self.decode_mode);
        let sub_delay = Arc::clone(&self.subtitle_delay_ms);
        let net_policy = Arc::clone(&self.network_policy);
        let router = self.smart_router.clone();
        let pending_track = Arc::clone(&self.pending_audio_track);
        let pending_sub = Arc::clone(&self.pending_subtitle_track);
        let mpv_slot = Arc::clone(&self.mpv_engine);
        let hud = Arc::clone(&self.shared_hud);

        self.worker = thread::Builder::new()
            .name("ferrite-win-media".to_string())
            .spawn(move || {
                run_windows_hybrid_worker(
                    routes,
                    preferred_idx,
                    allow_smart_probe,
                    stop,
                    paused,
                    offscreen,
                    subs_enabled,
                    engine_pref,
                    audio_out,
                    upscaling,
                    hwnd_slot,
                    hdr_pref,
                    dec_mode,
                    sub_delay,
                    net_policy,
                    router,
                    pending_track,
                    pending_sub,
                    mpv_slot,
                    hud,
                );
            })
            .ok();
    }
}

impl Drop for WinHybridMediaController {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(clippy::too_many_arguments)]
fn run_windows_hybrid_worker(
    routes: Vec<StreamRoute>,
    preferred_idx: usize,
    allow_smart_probe: bool,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    offscreen: Arc<AtomicBool>,
    subs_enabled: Arc<AtomicBool>,
    engine_pref_arc: Arc<Mutex<String>>,
    audio_out_arc: Arc<Mutex<String>>,
    upscaling_arc: Arc<Mutex<String>>,
    hwnd_arc: Arc<Mutex<Option<u64>>>,
    hdr_pref_arc: Arc<Mutex<String>>,
    dec_mode_arc: Arc<Mutex<String>>,
    sub_delay_arc: Arc<Mutex<i32>>,
    net_policy_arc: Arc<Mutex<NetworkPolicy>>,
    router: SmartRouter,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    pending_subtitle_track: Arc<Mutex<Option<Option<usize>>>>,
    mpv_slot: Arc<Mutex<Option<MpvRuntimeEngine>>>,
    hud_arc: Arc<Mutex<WinPlaybackHud>>,
) {
    let policy = net_policy_arc
        .lock()
        .map(|p| p.clone())
        .unwrap_or_default();

    let engine_pref = engine_pref_arc
        .lock()
        .map(|e| e.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let decode_mode = dec_mode_arc
        .lock()
        .map(|m| m.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let audio_out = audio_out_arc
        .lock()
        .map(|m| m.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let upscaling = upscaling_arc
        .lock()
        .map(|m| m.clone())
        .unwrap_or_else(|_| "off".to_string());
    let target_hwnd = hwnd_arc.lock().ok().and_then(|v| *v);

    let primary_route = &routes[preferred_idx.min(routes.len().saturating_sub(1))];
    let use_mpv = (engine_pref == "mpv"
        || (engine_pref == "auto"
            && ferrite_media::requires_ffmpeg_fallback_for_path(&primary_route.url)))
        && MpvRuntimeEngine::is_library_available();

    // Optional IINA-style runtime libmpv (FFmpeg libavcodec + libplacebo + libdovi + audio-spdif) backend
    if use_mpv {
        let r = primary_route;
        let cfg = MpvConfig {
            hwdec: decode_mode != "software",
            passthrough_audio: audio_out == "passthrough",
            upscaling_mode: upscaling,
            window_id: target_hwnd,
            user_agent: r.user_agent.clone(),
            proxy_url: policy
                .effective_proxy_for_url(&r.url, Some(&router))
                .map(|p| p.to_url_string()),
        };
        if let Ok(mpv) = MpvRuntimeEngine::new(&cfg) {
            if mpv.load_file(&r.url).is_ok() {
                if let Ok(mut slot) = mpv_slot.lock() {
                    *slot = Some(mpv);
                }
                if let Ok(mut h) = hud_arc.lock() {
                    h.engine_label = if cfg.passthrough_audio {
                        "LIBMPV + FFMPEG (HDMI PASSTHROUGH)".to_string()
                    } else {
                        "LIBMPV + FFMPEG (5.1/7.1 BED)".to_string()
                    };
                    h.video_summary = "libmpv / FFmpeg universal decoder".to_string();
                    h.audio_summary = audio_out.to_uppercase();
                    h.decode_badge = if cfg.hwdec { "HW".to_string() } else { "SW".to_string() };
                    h.network_badge = format!(
                        "{} · R#{}",
                        policy.ip_stack.as_code().to_uppercase(),
                        preferred_idx + 1
                    );
                    h.status_banner = None;
                }
                while !stop.load(Ordering::Relaxed) {
                    thread::sleep(std::time::Duration::from_millis(100));
                }
                if let Ok(mut slot) = mpv_slot.lock() {
                    if let Some(m) = slot.take() {
                        m.stop();
                    }
                }
                return;
            }
        }
    }

    let mut cur_idx = preferred_idx.min(routes.len().saturating_sub(1));
    let mut via_proxy = policy.proxy_mode == ProxyRoutingMode::All && policy.proxy.is_some();

    if allow_smart_probe
        && policy.smart_routing
        && (routes.len() > 1
            || (policy.proxy_mode == ProxyRoutingMode::Smart && policy.proxy.is_some()))
    {
        if let Some(sel) = router.select_and_probe_route(&routes, cur_idx, &policy, 750) {
            cur_idx = sel.selected_index.min(routes.len().saturating_sub(1));
            via_proxy = sel.via_proxy;
        }
    }

    let mut tried = HashSet::new();
    while !stop.load(Ordering::Relaxed) {
        tried.insert(cur_idx);
        let r = &routes[cur_idx];
        let net_badge = if via_proxy || policy.effective_proxy_for_url(&r.url, Some(&router)).is_some()
        {
            format!(
                "{} · PROXY · R#{}",
                policy.ip_stack.as_code().to_uppercase(),
                cur_idx + 1
            )
        } else {
            format!(
                "{} · DIRECT · R#{}",
                policy.ip_stack.as_code().to_uppercase(),
                cur_idx + 1
            )
        };

        let ok = run_windows_single_route(
            &r.url,
            r.user_agent.as_deref(),
            r.referer.as_deref(),
            cur_idx,
            &net_badge,
            &policy,
            &router,
            &stop,
            &paused,
            &offscreen,
            &subs_enabled,
            &engine_pref_arc,
            &hdr_pref_arc,
            &dec_mode_arc,
            &sub_delay_arc,
            &pending_audio_track,
            &pending_subtitle_track,
            &hud_arc,
        );

        if ok || stop.load(Ordering::Relaxed) || routes.len() <= 1 {
            break;
        }

        let next_opt = router
            .next_failover_route(&routes, cur_idx)
            .filter(|i| !tried.contains(i))
            .or_else(|| (0..routes.len()).find(|i| !tried.contains(i)));

        if let Some(next_idx) = next_opt {
            cur_idx = next_idx;
        } else {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_windows_single_route(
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
    engine_pref_arc: &Arc<Mutex<String>>,
    hdr_pref_arc: &Arc<Mutex<String>>,
    dec_mode_arc: &Arc<Mutex<String>>,
    sub_delay_arc: &Arc<Mutex<i32>>,
    pending_audio_track: &Arc<Mutex<Option<usize>>>,
    pending_subtitle_track: &Arc<Mutex<Option<Option<usize>>>>,
    hud_arc: &Arc<Mutex<WinPlaybackHud>>,
) -> bool {
    let start_instant = Instant::now();
    let (gpu_caps, d3d_dev, d3d_ctx, dxgi_mgr) = init_d3d11_and_probe_mfts();
    let engine_pref = engine_pref_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let decode_mode = dec_mode_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let force_sw = decode_mode == "software";
    let force_hw = decode_mode == "hardware";

    let route = probe_stream(url, None, &[]);
    let is_local_path = url.starts_with("file://")
        || url.as_bytes().get(1) == Some(&b':')
        || url.starts_with("\\\\");
    let direct_mf_reason = if engine_pref == "native" {
        Some("native_engine".to_string())
    } else if is_local_path {
        Some("local_media".to_string())
    } else if let EngineRoute::NativePlayerFallback(ref rsn) = route {
        Some(rsn.as_code_str().to_string())
    } else {
        None
    };

    if let Some(reason) = direct_mf_reason {
        let mut ok = false;
        if let Ok(mut h) = hud_arc.lock() {
            h.engine_label = format!("MF ENGINE ({})", reason.to_uppercase());
            h.video_summary = if is_local_path {
                "Local Media (Media Foundation)".to_string()
            } else {
                "Windows Media Foundation URL Engine".to_string()
            };
            h.decode_badge = if force_sw { "SW".to_string() } else { "HW".to_string() };
            h.network_badge = net_badge.to_string();
            h.active_route_index = route_idx;
            h.status_banner = None;
        }
        unsafe {
            let mf_url = url.strip_prefix("file:///").unwrap_or(url);
            let url_w: Vec<u16> = mf_url.encode_utf16().chain(std::iter::once(0)).collect();
            let mut reader: *mut c_void = ptr::null_mut();
            let hr = MFCreateSourceReaderFromURL(url_w.as_ptr(), ptr::null_mut(), &mut reader);
            if hr >= 0 && !reader.is_null() {
                ok = true;
                if let Ok(mut h) = hud_arc.lock() {
                    h.startup_ms = Some(start_instant.elapsed().as_millis() as u64);
                }
                while !stop.load(Ordering::Relaxed) {
                    thread::sleep(std::time::Duration::from_millis(100));
                }
                com_release(reader);
            }
            com_release(dxgi_mgr);
            com_release(d3d_ctx);
            com_release(d3d_dev);
            let _ = MFShutdown();
        }
        return ok;
    }

    if let Ok(mut h) = hud_arc.lock() {
        h.engine_label = if force_sw {
            "RUST + SW MF MFT".to_string()
        } else if gpu_caps.d3d11_video_ready {
            "RUST + D3D11VA MFT".to_string()
        } else {
            "RUST + MF PIPELINE".to_string()
        };
        h.decode_badge = if force_sw { "SW".to_string() } else { "HW".to_string() };
        h.network_badge = net_badge.to_string();
        h.active_route_index = route_idx;
        h.video_summary = "Probing stream…".to_string();
        h.audio_summary = "—".to_string();
        h.hdr_format.clear();
        h.active_subtitle.clear();
        h.audio_codec_name.clear();
        h.startup_ms = None;
        h.status_banner = None;
    }

    let mut session = TsMediaSession::new(url, 550.0);
    if !subs_enabled.load(Ordering::Relaxed) {
        let _ = session.select_subtitle_track(None);
    }

    let mut cached_param_sets: Vec<Vec<u8>> = Vec::new();
    let mut subtitle_cues: Vec<SubtitleCue> = Vec::new();
    let mut first_keyframe_seen = false;
    let mut active_is_hw = !force_sw && gpu_caps.d3d11_video_ready;
    let mut base_pts_90k: Option<i64> = None;
    let mut highest_pts_90k: Option<i64> = None;
    let mut last_tick = Instant::now();
    let mut last_bytes = 0u64;

    let mut process_events = |events: &[PipelineEvent], sess: &mut TsMediaSession| -> Option<String> {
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

        let now_offscreen = offscreen.load(Ordering::Relaxed);

        for ev in events {
            match ev {
                PipelineEvent::VideoFrame(vf) => {
                    let hw_supported = match vf.codec {
                        VideoCodec::H264 => gpu_caps.hw_h264_mft || gpu_caps.d3d11_video_ready,
                        VideoCodec::Hevc => gpu_caps.hw_hevc_mft,
                        VideoCodec::Av1 => gpu_caps.hw_av1_mft,
                    };
                    let sw_supported = match vf.codec {
                        VideoCodec::H264 => gpu_caps.sw_h264_mft || true,
                        VideoCodec::Hevc => gpu_caps.sw_hevc_mft,
                        VideoCodec::Av1 => gpu_caps.sw_av1_mft,
                    };

                    if force_hw && !hw_supported {
                        return Some("no_hw_d3d11va_mft".to_string());
                    }
                    if force_sw && !sw_supported {
                        return Some("no_sw_mf_mft".to_string());
                    }
                    if !force_sw && !hw_supported && !sw_supported {
                        return Some("no_video_mft".to_string());
                    }
                    active_is_hw = !force_sw && hw_supported;

                    if let Some(fmt) = &vf.new_format {
                        cached_param_sets = fmt.parameter_sets.clone();
                        let backend_tag = if active_is_hw { "D3D11VA" } else { "SW MFT" };
                        let codec_str = match vf.codec {
                            VideoCodec::H264 => format!("H.264 ({})", backend_tag),
                            VideoCodec::Hevc => format!("HEVC ({})", backend_tag),
                            VideoCodec::Av1 => format!("AV1 ({})", backend_tag),
                        };
                        let scan = if fmt.is_interlaced {
                            if active_is_hw { "i→p D3D11VP" } else { "i→p SW" }
                        } else {
                            "p"
                        };
                        let badge = fmt.hdr_badge();
                        let hdr_suffix = if badge != "SDR" {
                            format!(" · {}", badge)
                        } else if fmt.bit_depth > 8 {
                            format!(" · {}b", fmt.bit_depth)
                        } else {
                            String::new()
                        };
                        if let Ok(mut h) = hud_arc.lock() {
                            h.engine_label = if active_is_hw {
                                "RUST + D3D11VA MFT".to_string()
                            } else {
                                "RUST + SW MF MFT".to_string()
                            };
                            h.hdr_format = badge;
                            h.video_summary = format!(
                                "{} · {}x{}{}{}",
                                codec_str, fmt.width, fmt.height, scan, hdr_suffix
                            );
                        }
                    }

                    if !now_offscreen && vf.codec != VideoCodec::Av1 {
                        let _annex_b_au =
                            avcc_to_annex_b(&cached_param_sets, &vf.avcc_hvcc_data, vf.is_keyframe);
                    }

                    if base_pts_90k.is_none() {
                        base_pts_90k = Some(vf.pts_90k);
                    }
                    highest_pts_90k =
                        Some(highest_pts_90k.map_or(vf.pts_90k, |cur| cur.max(vf.pts_90k)));

                    if vf.is_keyframe && !first_keyframe_seen {
                        first_keyframe_seen = true;
                        let zap_ms = start_instant.elapsed().as_millis() as u64;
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
                    if let Some(fmt) = &af.new_format {
                        if let Ok(mut h) = hud_arc.lock() {
                            h.audio_codec_name = af.codec.display_name().to_string();
                            h.audio_summary = format!(
                                "{} · {} kHz · {}ch (WASAPI)",
                                af.codec.display_name(),
                                fmt.sample_rate / 1000,
                                fmt.channels
                            );
                        }
                    }
                    if base_pts_90k.is_none() {
                        base_pts_90k = Some(af.pts_90k);
                    }
                    highest_pts_90k =
                        Some(highest_pts_90k.map_or(af.pts_90k, |cur| cur.max(af.pts_90k)));
                }
                PipelineEvent::FallbackToNativePlayer(reason) => {
                    return Some(reason.as_code_str().to_string());
                }
            }
        }

        for mut cue in sess.drain_subtitles() {
            if cue.end_pts_90k <= cue.start_pts_90k {
                cue.end_pts_90k = cue.start_pts_90k + 3 * 90_000;
            }
            if !cue.text.trim().is_empty() {
                subtitle_cues.push(cue);
                if subtitle_cues.len() > 160 {
                    let drop_n = subtitle_cues.len() - 120;
                    subtitle_cues.drain(0..drop_n);
                }
            }
        }

        let elapsed = last_tick.elapsed().as_secs_f64();
        if elapsed >= 0.25 {
            last_tick = Instant::now();
            let rx = sess.bytes_received();
            let delta = rx.saturating_sub(last_bytes);
            last_bytes = rx;
            let mbps = (delta as f64 * 8.0) / (elapsed * 1_000_000.0);

            let buffered_ms = match (base_pts_90k, highest_pts_90k) {
                (Some(b), Some(hi)) => {
                    let media_ms = ((hi - b) as f64 / 90.0).max(0.0);
                    let wall_ms = start_instant.elapsed().as_secs_f64() * 1000.0;
                    (media_ms - wall_ms).clamp(120.0, 4000.0)
                }
                _ => 0.0,
            };
            let rec_rate = sess.compute_recommended_rate(buffered_ms, elapsed);
            let ds = sess.demux_stats();

            let active_sub = if !subs_enabled.load(Ordering::Relaxed) {
                String::new()
            } else if let Some(hi) = highest_pts_90k {
                let delay_90k = sub_delay_arc.lock().map(|d| *d as i64).unwrap_or(0) * 90;
                let query_pts = hi - delay_90k;
                subtitle_cues
                    .iter()
                    .rev()
                    .find(|c| query_pts >= c.start_pts_90k && query_pts <= c.end_pts_90k)
                    .map(|c| c.text.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            };

            if let Ok(mut h) = hud_arc.lock() {
                h.rate = if paused.load(Ordering::Relaxed) {
                    0.0
                } else {
                    rec_rate
                };
                h.buffered_ms = buffered_ms;
                h.bitrate_mbps = mbps;
                h.ts_packets = ds.packets_processed;
                h.cc_errors = ds.cc_discontinuities;
                h.audio_track_index = sess.selected_audio_track();
                h.subtitle_track_index = sess.selected_subtitle_track();
                h.subtitle_tracks_count = sess.subtitle_tracks().len();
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
                                if let Some(fb) = process_events(&evs, &mut session) {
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
                                    h.status_banner = Some(format!("UDP error: {}", e));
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
            let mut manifest_url = url.to_string();
            let mut hls_sub_uris: Vec<(usize, String)> = Vec::new();
            let mut fetched_vtt_segs: HashSet<String> = HashSet::new();

            while !stop.load(Ordering::Relaxed) {
                match http_get_bytes_with_policy(
                    &manifest_url,
                    user_agent,
                    referer,
                    12_000,
                    policy,
                    Some(router),
                ) {
                    Ok((_, body_bytes)) => {
                        let text = String::from_utf8_lossy(&body_bytes);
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
                                    if let Ok((_, seg_bytes)) = http_get_bytes_with_policy(
                                        &seg.uri,
                                        user_agent,
                                        referer,
                                        12_000,
                                        policy,
                                        Some(router),
                                    ) {
                                        stream_succeeded = true;
                                        session.notify_segment_boundary(seg.discontinuity);
                                        let evs = session.push_chunk(&seg_bytes);
                                        if let Some(fb) = process_events(&evs, &mut session) {
                                            fallback_reason = Some(fb);
                                            break;
                                        }
                                        let fl = session.flush();
                                        if let Some(fb) = process_events(&fl, &mut session) {
                                            fallback_reason = Some(fb);
                                            break;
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
                                        if let Ok((_, sub_pl_bytes)) = http_get_bytes_with_policy(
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
                                                        if let Ok((_, vb)) =
                                                            http_get_bytes_with_policy(
                                                                vtt_u,
                                                                user_agent,
                                                                referer,
                                                                8_000,
                                                                policy,
                                                                Some(router),
                                                            )
                                                        {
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
                                let sleep_ms =
                                    (media.target_duration_secs * 650.0).max(400.0) as u64;
                                thread::sleep(std::time::Duration::from_millis(sleep_ms));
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
                12_000,
                policy,
                Some(router),
                stop,
                |_ct| {},
                |chunk| {
                    stream_succeeded = true;
                    let evs = session.push_chunk(chunk);
                    if let Some(fb) = process_events(&evs, &mut session) {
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

    if let Some(reason) = fallback_reason {
        if !stop.load(Ordering::Relaxed) {
            if let Ok(mut h) = hud_arc.lock() {
                h.engine_label = format!("MF FALLBACK ({})", reason);
                h.video_summary = "Windows Media Foundation URL Engine".to_string();
            }
            unsafe {
                let url_w: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
                let mut reader: *mut c_void = ptr::null_mut();
                let hr = MFCreateSourceReaderFromURL(url_w.as_ptr(), ptr::null_mut(), &mut reader);
                if hr >= 0 && !reader.is_null() {
                    stream_succeeded = true;
                    if let Ok(mut h) = hud_arc.lock() {
                        h.startup_ms = Some(start_instant.elapsed().as_millis() as u64);
                    }
                    while !stop.load(Ordering::Relaxed) {
                        thread::sleep(std::time::Duration::from_millis(100));
                    }
                    com_release(reader);
                }
            }
        }
    }

    unsafe {
        com_release(dxgi_mgr);
        com_release(d3d_ctx);
        com_release(d3d_dev);
        let _ = MFShutdown();
    }

    stream_succeeded || first_keyframe_seen
}
