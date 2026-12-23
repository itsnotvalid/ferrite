// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Native playback through Media Foundation or libmpv. The Rust demuxer supplies
// local stream diagnostics for transports that do not have a Windows renderer.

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
    list_hls_resolutions, parse_hls_manifest, parse_hls_subtitle_renditions, probe_stream,
    resolve_relative_url, select_best_variant_with_options, ContainerFormat, EngineRoute,
    HdrPreference, HlsLiveTracker, HlsManifest, IpFamilyPreference, MpvConfig, MpvRuntimeEngine,
    PipelineEvent, SubtitleCue, SubtitleFormat, TsMediaSession, UdpEndpoint, VideoCodec,
};

use crate::native_player::NativePlaybackControls;
use crate::state::WinPlaybackHud;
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
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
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
    fn CoUninitialize();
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

fn probe_mfts() -> GpuCapabilities {
    unsafe {
        let com_ok = CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED) >= 0;
        let mf_ok = com_ok && MFStartup(MF_VERSION, 0) >= 0;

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

        com_release(dxgi_mgr);
        com_release(d3d_ctx);
        com_release(d3d_dev);
        if mf_ok {
            let _ = MFShutdown();
        }
        if com_ok {
            CoUninitialize();
        }
        caps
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

impl WinPlaybackHud {
    pub fn has_video_output(&self) -> bool {
        self.startup_ms.is_some() && !self.video_summary.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct WinSubtitleAppearance {
    pub color: String,
    pub style: String,
    pub font_family: String,
    pub bold: bool,
    pub scale: f32,
    pub bg_opacity: f32,
    pub position: String,
}

impl Default for WinSubtitleAppearance {
    fn default() -> Self {
        Self {
            color: "#FFFFFF".to_string(),
            style: "boxed".to_string(),
            font_family: "system".to_string(),
            bold: true,
            scale: 1.0,
            bg_opacity: 0.75,
            position: "bottom".to_string(),
        }
    }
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
    hls_max_height: Arc<Mutex<u32>>,
    subtitle_delay_ms: Arc<Mutex<i32>>,
    subtitle_appearance: Arc<Mutex<WinSubtitleAppearance>>,
    network_policy: Arc<Mutex<NetworkPolicy>>,
    smart_router: SmartRouter,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    pending_subtitle_track: Arc<Mutex<Option<Option<usize>>>>,
    native_controls: Arc<NativePlaybackControls>,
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
            hls_max_height: Arc::new(Mutex::new(0)),
            subtitle_delay_ms: Arc::new(Mutex::new(0)),
            subtitle_appearance: Arc::new(Mutex::new(WinSubtitleAppearance::default())),
            network_policy: Arc::new(Mutex::new(NetworkPolicy::default())),
            smart_router,
            pending_audio_track: Arc::new(Mutex::new(None)),
            pending_subtitle_track: Arc::new(Mutex::new(None)),
            native_controls: Arc::new(NativePlaybackControls::default()),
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

    pub fn set_hls_max_height(&self, max_height: u32) {
        if let Ok(mut slot) = self.hls_max_height.lock() {
            *slot = max_height;
        }
        if let Ok(mut h) = self.shared_hud.lock() {
            h.active_hls_max_height = max_height;
        }
    }

    pub fn seek_to_ms(&self, position_ms: u64) {
        let sec = position_ms as f64 / 1000.0;
        if let Ok(guard) = self.mpv_engine.lock() {
            if let Some(mpv) = guard.as_ref() {
                let _ = mpv.set_property("time-pos", &format!("{:.3}", sec));
                if let Ok(mut h) = self.shared_hud.lock() {
                    h.position_ms = position_ms;
                }
                return;
            }
        }
        if let Ok(mut slot) = self.native_controls.pending_seek_sec.lock() {
            *slot = Some(sec);
        }
    }

    pub fn seek_relative_ms(&self, delta_ms: i64) {
        let delta_sec = delta_ms as f64 / 1000.0;
        if let Ok(guard) = self.mpv_engine.lock() {
            if let Some(mpv) = guard.as_ref() {
                let cur = mpv
                    .get_property("time-pos")
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let target = (cur + delta_sec).max(0.0);
                let _ = mpv.set_property("time-pos", &format!("{:.3}", target));
                if let Ok(mut h) = self.shared_hud.lock() {
                    h.position_ms = (target * 1000.0) as u64;
                }
                return;
            }
        }
        if let Ok(mut slot) = self.native_controls.pending_rel_seek_sec.lock() {
            *slot = Some(delta_sec);
        }
    }

    pub fn set_playback_speed(&self, speed: f32) {
        let clamped = speed.clamp(0.25, 4.0) as f64;
        if let Ok(mut slot) = self.native_controls.playback_rate.lock() {
            *slot = clamped;
        }
        if let Ok(guard) = self.mpv_engine.lock() {
            if let Some(mpv) = guard.as_ref() {
                let _ = mpv.set_property("speed", &format!("{:.2}", clamped));
            }
        }
        if let Ok(mut h) = self.shared_hud.lock() {
            h.playback_speed = clamped as f32;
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
        self.apply_mpv_subtitle_style_now();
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
        self.apply_mpv_subtitle_style_now();
    }

    pub fn set_subtitle_appearance(&self, appearance: WinSubtitleAppearance) {
        if let Ok(mut slot) = self.subtitle_appearance.lock() {
            *slot = appearance;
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

    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn play_requested(&self) -> bool {
        !self.finished() && !self.paused_flag.load(Ordering::Relaxed)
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
        let max_h = self.hls_max_height.lock().map(|v| *v).unwrap_or(0);
        if let Ok(mut hud) = self.shared_hud.lock() {
            *hud = WinPlaybackHud {
                engine_label: "IDLE".into(),
                playback_speed: 1.0,
                active_hls_max_height: max_h,
                ..Default::default()
            };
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
        self.stop();
        if routes.is_empty() {
            return;
        }
        self.stop_flag = Arc::new(AtomicBool::new(false));
        self.paused_flag.store(false, Ordering::Relaxed);
        self.native_controls.reset_seeks();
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
        let hls_max_h = Arc::clone(&self.hls_max_height);
        let sub_delay = Arc::clone(&self.subtitle_delay_ms);
        let sub_appearance = Arc::clone(&self.subtitle_appearance);
        let net_policy = Arc::clone(&self.network_policy);
        let router = self.smart_router.clone();
        let pending_track = Arc::clone(&self.pending_audio_track);
        let pending_sub = Arc::clone(&self.pending_subtitle_track);
        let native_ctrls = Arc::clone(&self.native_controls);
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
                    hls_max_h,
                    sub_delay,
                    sub_appearance,
                    net_policy,
                    router,
                    pending_track,
                    pending_sub,
                    native_ctrls,
                    mpv_slot,
                    Arc::clone(&hud),
                );
                if let Ok(mut h) = hud.lock() {
                    h.startup_ms = None;
                    h.rate = 0.0;
                }
            })
            .map_err(|_| {
                if let Ok(mut hud) = self.shared_hud.lock() {
                    hud.status_banner = Some("Could not start playback worker".into());
                }
            })
            .ok();
    }
}

impl Drop for WinHybridMediaController {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Resolves an HLS master playlist ahead of native/libmpv opening when an explicit resolution cap is active
/// or discovers available HLS resolution heights for the UI selector.
fn pre_resolve_hls_url(
    raw_url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    max_height: u32,
    hdr_pref_code: &str,
    policy: &NetworkPolicy,
    router: &SmartRouter,
    hud_arc: &Arc<Mutex<WinPlaybackHud>>,
) -> String {
    let lower = raw_url.to_ascii_lowercase();
    let is_hls_path = lower
        .split('?')
        .next()
        .unwrap_or(&lower)
        .ends_with(".m3u8");
    if !is_hls_path {
        return raw_url.to_string();
    }
    if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
        if let Ok((_, bytes)) =
            http_get_bytes_with_policy(raw_url, user_agent, referer, 8_000, policy, Some(router))
        {
            let text = String::from_utf8_lossy(&bytes);
            if let HlsManifest::Master(vars) = parse_hls_manifest(raw_url, &text) {
                let heights: Vec<u32> = list_hls_resolutions(&vars)
                    .into_iter()
                    .map(|o| o.height)
                    .collect();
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
        }
    } else {
        if is_unsafe_windows_unc_or_remote_file(raw_url) {
            return raw_url.to_string();
        }
        let local_p = raw_url.strip_prefix("file:///").unwrap_or(raw_url);
        if let Ok(text) = std::fs::read_to_string(local_p) {
            if let HlsManifest::Master(vars) = parse_hls_manifest(raw_url, &text) {
                let heights: Vec<u32> = list_hls_resolutions(&vars)
                    .into_iter()
                    .map(|o| o.height)
                    .collect();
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
        }
    }
    raw_url.to_string()
}

/// Returns `true` if `raw` is a Windows UNC/SMB share (`\\host\share`, `//host/share`),
/// extended UNC/device path (`\\?\UNC\...`, `\\.\...`), or remote `file://host/...` URI
/// that could trigger outbound NTLMv2 credential coercion on Windows.
pub(crate) fn is_unsafe_windows_unc_or_remote_file(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") || trimmed.starts_with(r"\?") {
        return true;
    }
    if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("file://") {
        let rest = &trimmed[7..];
        if let Some(after_slash) = rest.strip_prefix('/') {
            return after_slash.starts_with('/') || after_slash.starts_with('\\');
        }
        if let Some(after_local) = rest
            .strip_prefix("localhost/")
            .or_else(|| rest.strip_prefix("LOCALHOST/"))
        {
            return after_local.starts_with('/') || after_local.starts_with('\\');
        }
        return true;
    }
    false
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
    hls_max_height_arc: Arc<Mutex<u32>>,
    sub_delay_arc: Arc<Mutex<i32>>,
    sub_appearance_arc: Arc<Mutex<WinSubtitleAppearance>>,
    net_policy_arc: Arc<Mutex<NetworkPolicy>>,
    router: SmartRouter,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    pending_subtitle_track: Arc<Mutex<Option<Option<usize>>>>,
    native_controls: Arc<NativePlaybackControls>,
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
    let hdr_pref_code = hdr_pref_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let max_hls_h = hls_max_height_arc.lock().map(|v| *v).unwrap_or(0);
    let target_hwnd = hwnd_arc.lock().ok().and_then(|v| *v);

    let primary_route = &routes[preferred_idx.min(routes.len().saturating_sub(1))];
    // Reject SMB/UNC and remote file:// paths to prevent NTLMv2 credential coercion.
    if is_unsafe_windows_unc_or_remote_file(&primary_route.url) {
        if let Ok(mut h) = hud_arc.lock() {
            h.status_banner = Some("Blocked unsafe UNC network path".to_string());
        }
        return;
    }
    let remote =
        primary_route.url.starts_with("https://") || primary_route.url.starts_with("http://");
    let effective_mpv_proxy = policy.effective_proxy_for_url(&primary_route.url, Some(&router));
    let mpv_socks_blocked = matches!(
        effective_mpv_proxy.as_ref().map(|p| p.scheme),
        Some(ferrite_core::ProxyScheme::Socks5 | ferrite_core::ProxyScheme::Socks5RemoteDns)
    );
    let use_mpv = target_hwnd.is_some()
        && !mpv_socks_blocked
        && (!remote
            || (primary_route.referer.as_deref().unwrap_or_default().is_empty()
                && policy.ip_stack == ferrite_core::IpStackMode::Auto))
        && (engine_pref == "mpv"
            || (engine_pref == "auto"
                && ferrite_media::requires_ffmpeg_fallback_for_path(&primary_route.url)))
        && MpvRuntimeEngine::is_library_available();

    if use_mpv {
        let r = primary_route;
        let effective_url = pre_resolve_hls_url(
            &r.url,
            r.user_agent.as_deref(),
            r.referer.as_deref(),
            max_hls_h,
            &hdr_pref_code,
            &policy,
            &router,
            &hud_arc,
        );
        let cfg = MpvConfig {
            hwdec: decode_mode != "software",
            passthrough_audio: audio_out == "passthrough",
            upscaling_mode: upscaling,
            window_id: target_hwnd,
            user_agent: r.user_agent.clone(),
            proxy_url: effective_mpv_proxy.map(|p| p.to_url_string()),
        };
        if let Ok(mpv) = MpvRuntimeEngine::new(&cfg) {
            if mpv.load_file(&effective_url).is_ok() {
                let desired_speed = native_controls
                    .playback_rate
                    .lock()
                    .map(|s| *s)
                    .unwrap_or(1.0);
                if (desired_speed - 1.0).abs() > 0.01 {
                    let _ = mpv.set_property("speed", &format!("{:.2}", desired_speed));
                }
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
                    mpv.set_paused(paused.load(Ordering::Relaxed));
                    *slot = Some(mpv);
                }
                if let Ok(mut h) = hud_arc.lock() {
                    h.engine_label = if cfg.passthrough_audio {
                        "LIBMPV + FFMPEG (HDMI PASSTHROUGH)".to_string()
                    } else {
                        "LIBMPV + FFMPEG (5.1/7.1 BED)".to_string()
                    };
                    h.active_route_index = preferred_idx.min(routes.len() - 1);
                    h.audio_summary = audio_out.to_uppercase();
                    h.decode_badge = if cfg.hwdec {
                        "HW".to_string()
                    } else {
                        "SW".to_string()
                    };
                    h.decoder_name = if cfg.hwdec {
                        "libmpv HW (D3D11VA)".to_string()
                    } else {
                        "libmpv SW (FFmpeg)".to_string()
                    };
                    h.network_badge = format!(
                        "{} · R#{}",
                        policy.ip_stack.as_code().to_uppercase(),
                        preferred_idx + 1
                    );
                    h.status_banner = Some("Opening media…".into());
                }
                let mut start = Instant::now();
                let mut last_position = None;
                let mut started = false;
                let mut last_stats_tick = Instant::now();
                while !stop.load(Ordering::Relaxed) {
                    thread::sleep(std::time::Duration::from_millis(100));
                    let Ok(slot) = mpv_slot.lock() else { break };
                    let Some(mpv) = slot.as_ref() else { break };
                    if mpv.get_property("eof-reached").as_deref() == Some("yes")
                        || (started && mpv.get_property("idle-active").as_deref() == Some("yes"))
                    {
                        break;
                    }
                    let pos = mpv
                        .get_property("time-pos")
                        .and_then(|p| p.parse::<f64>().ok());
                    let dur = mpv
                        .get_property("duration")
                        .and_then(|d| d.parse::<f64>().ok());
                    if !started {
                        if paused.load(Ordering::Relaxed) {
                            start = Instant::now();
                            last_position = None;
                        } else if pos.is_some_and(|p| {
                            crate::native_player::clock_advanced(&mut last_position, p)
                        }) {
                            started = true;
                            let snap = mpv.read_telemetry();
                            if let Ok(mut h) = hud_arc.lock() {
                                h.startup_ms = Some(start.elapsed().as_millis() as u64);
                                if let Some(p) = pos.filter(|v| v.is_finite() && *v >= 0.0) {
                                    h.position_ms = (p * 1000.0) as u64;
                                }
                                if let Some(d) = dur.filter(|v| v.is_finite() && *v > 0.0) {
                                    h.duration_ms = (d * 1000.0) as u64;
                                }
                                apply_mpv_stats_to_hud(
                                    &mut h,
                                    &snap,
                                    &audio_out,
                                    subs_enabled.load(Ordering::Relaxed),
                                );
                                h.status_banner = None;
                            }
                            last_stats_tick = Instant::now();
                        } else if start.elapsed().as_secs() >= 15 {
                            break;
                        }
                    } else if last_stats_tick.elapsed().as_millis() >= 250 {
                        last_stats_tick = Instant::now();
                        let snap = mpv.read_telemetry();
                        let sp = native_controls
                            .playback_rate
                            .lock()
                            .map(|s| *s as f32)
                            .unwrap_or(1.0);
                        if let Ok(mut h) = hud_arc.lock() {
                            h.playback_speed = sp;
                            h.rate = if paused.load(Ordering::Relaxed) {
                                0.0
                            } else {
                                sp
                            };
                            if let Some(p) = pos.filter(|v| v.is_finite() && *v >= 0.0) {
                                h.position_ms = (p * 1000.0) as u64;
                            }
                            if let Some(d) = dur.filter(|v| v.is_finite() && *v > 0.0) {
                                h.duration_ms = (d * 1000.0) as u64;
                            }
                            apply_mpv_stats_to_hud(
                                &mut h,
                                &snap,
                                &audio_out,
                                subs_enabled.load(Ordering::Relaxed),
                            );
                        }
                    }
                }
                if let Ok(mut slot) = mpv_slot.lock() {
                    if let Some(m) = slot.take() {
                        m.stop();
                    }
                }
                if started || stop.load(Ordering::Relaxed) {
                    return;
                }
            }
        }
    }

    let mut cur_idx = preferred_idx.min(routes.len().saturating_sub(1));
    let mut via_proxy = false;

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
        let proxy = via_proxy || policy.effective_proxy_for_url(&r.url, Some(&router)).is_some();
        let net_badge = if proxy {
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
            target_hwnd,
            proxy,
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
            &audio_out_arc,
            &hdr_pref_arc,
            &dec_mode_arc,
            &hls_max_height_arc,
            &sub_delay_arc,
            &pending_audio_track,
            &pending_subtitle_track,
            &native_controls,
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
            via_proxy = false;
        } else {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_windows_single_route(
    target_hwnd: Option<u64>,
    via_proxy: bool,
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
    audio_out_arc: &Arc<Mutex<String>>,
    hdr_pref_arc: &Arc<Mutex<String>>,
    dec_mode_arc: &Arc<Mutex<String>>,
    hls_max_height_arc: &Arc<Mutex<u32>>,
    sub_delay_arc: &Arc<Mutex<i32>>,
    pending_audio_track: &Arc<Mutex<Option<usize>>>,
    pending_subtitle_track: &Arc<Mutex<Option<Option<usize>>>>,
    native_controls: &Arc<NativePlaybackControls>,
    hud_arc: &Arc<Mutex<WinPlaybackHud>>,
) -> bool {
    if is_unsafe_windows_unc_or_remote_file(url) {
        if let Ok(mut h) = hud_arc.lock() {
            h.status_banner = Some("Blocked unsafe UNC network path".to_string());
        }
        return false;
    }
    let start_instant = Instant::now();
    let engine_pref = engine_pref_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let audio_out = audio_out_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let hdr_pref_code = hdr_pref_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let max_hls_h = hls_max_height_arc.lock().map(|v| *v).unwrap_or(0);
    let decode_mode = dec_mode_arc
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "auto".to_string());
    let force_sw = decode_mode == "software";
    let force_hw = decode_mode == "hardware";

    let route = probe_stream(url, None, &[]);
    let local = url.starts_with("file://") || std::path::Path::new(url).is_absolute();
    // The native URL loader cannot enforce Ferrite's custom transport settings.
    let native_allowed = local
        || ((url.starts_with("https://") || url.starts_with("http://"))
            && user_agent.unwrap_or_default().is_empty()
            && referer.unwrap_or_default().is_empty()
            && !via_proxy
            && policy.ip_stack == ferrite_core::IpStackMode::Auto);
    let play_native = || {
        let resolved_url = if native_allowed && target_hwnd.is_some() {
            pre_resolve_hls_url(
                url,
                user_agent,
                referer,
                max_hls_h,
                &hdr_pref_code,
                policy,
                router,
                hud_arc,
            )
        } else {
            url.to_string()
        };
        let discovered_heights = hud_arc
            .lock()
            .map(|h| h.available_hls_heights.clone())
            .unwrap_or_default();
        if let Ok(mut h) = hud_arc.lock() {
            *h = WinPlaybackHud {
                engine_label: "MEDIA FOUNDATION".into(),
                network_badge: net_badge.to_string(),
                active_route_index: route_idx,
                available_hls_heights: discovered_heights,
                active_hls_max_height: max_hls_h,
                status_banner: Some("Opening media…".into()),
                ..Default::default()
            };
        }
        let error = match target_hwnd {
            _ if !native_allowed => "Native player cannot use this transport".into(),
            None => "No video window available".into(),
            Some(hwnd) => match crate::native_player::play(
                &resolved_url,
                hwnd,
                stop,
                paused,
                native_controls,
                hud_arc,
            ) {
                Ok(()) => return true,
                Err(e) => format!("Playback failed: {}", e.message()),
            },
        };
        if let Ok(mut h) = hud_arc.lock() {
            h.status_banner = Some(error);
            h.startup_ms = None;
            h.video_summary.clear();
            h.audio_summary.clear();
        }
        false
    };
    if local
        || engine_pref == "native"
        || matches!(route, EngineRoute::NativePlayerFallback(_))
        || (engine_pref == "auto" && native_allowed)
    {
        return play_native();
    }

    let gpu_caps = probe_mfts();
    if let Ok(mut h) = hud_arc.lock() {
        h.engine_label = "RUST DEMUX".into();
        h.network_badge = net_badge.to_string();
        h.active_route_index = route_idx;
        h.video_summary = "Probing stream…".to_string();
        h.audio_summary = "—".to_string();
        h.hdr_format.clear();
        h.active_subtitle.clear();
        h.audio_codec_name.clear();
        h.startup_ms = None;
        h.status_banner = Some("Stream diagnostics only — no renderer".into());
    }

    let mut session = TsMediaSession::new(url, 550.0);
    if !subs_enabled.load(Ordering::Relaxed) {
        let _ = session.select_subtitle_track(None);
    }

    let mut subtitle_cues: Vec<SubtitleCue> = Vec::new();
    let mut active_is_hw = !force_sw && gpu_caps.d3d11_video_ready;
    let mut base_pts_90k: Option<i64> = None;
    let mut highest_pts_90k: Option<i64> = None;
    let mut last_tick = Instant::now();
    let mut last_bytes = 0u64;

    let mut process_events =
        |events: &[PipelineEvent], sess: &mut TsMediaSession| -> Option<String> {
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
                            VideoCodec::H264 => gpu_caps.sw_h264_mft,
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
                            let codec_str = match vf.codec {
                                VideoCodec::H264 => "H.264",
                                VideoCodec::Hevc => "HEVC",
                                VideoCodec::Av1 => "AV1",
                            };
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
                                h.bit_depth = fmt.bit_depth;
                                h.video_summary = format!(
                                    "{} · {}x{}{}{}",
                                    codec_str, fmt.width, fmt.height, scan, hdr_suffix
                                );
                            }
                        }

                        if base_pts_90k.is_none() {
                            base_pts_90k = Some(vf.pts_90k);
                        }
                        highest_pts_90k =
                            Some(highest_pts_90k.map_or(vf.pts_90k, |cur| cur.max(vf.pts_90k)));
                    }
                    PipelineEvent::AudioFrame(af) => {
                        if let Some(fmt) = &af.new_format {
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
                let fmt_stats = sess.format_stats(&audio_out);

                let active_sub = if !subs_enabled.load(Ordering::Relaxed) {
                    String::new()
                } else if let Some(hi) = highest_pts_90k {
                    let delay_90k = sub_delay_arc
                        .lock()
                        .map(|d| *d as i64)
                        .unwrap_or(0)
                        .saturating_mul(90);
                    let query_pts = hi.saturating_sub(delay_90k);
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
                    h.incoming_video_codec = fmt_stats.incoming_video_codec;
                    h.incoming_audio_codec = fmt_stats.incoming_audio_codec;
                    h.incoming_codec = fmt_stats.incoming_codec;
                    h.playback_format = fmt_stats.playback_format;
                    h.audio_track_index = sess.selected_audio_track();
                    h.subtitle_track_index = sess.selected_subtitle_track();
                    h.subtitle_tracks_count = sess.subtitle_tracks().len();
                    h.active_subtitle = active_sub;
                    h.decode_badge = if now_offscreen {
                        "OFFSCREEN".to_string()
                    } else if active_is_hw {
                        "HW PROBE".to_string()
                    } else {
                        "SW PROBE".to_string()
                    };
                }
            }
            None
        };

    let mut fallback_reason: Option<String> = None;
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
            let mut tracker = HlsLiveTracker::new(3);
            let mut audio_tracker = HlsLiveTracker::new(3);
            let mut fetched_init_map: Option<String> = None;
            let mut fetched_audio_init_map: Option<String> = None;
            let mut manifest_url = url.to_string();
            let mut audio_manifest_url: Option<String> = None;
            let mut hls_sub_uris: Vec<(usize, String)> = Vec::new();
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
                                let cur_max_h =
                                    hls_max_height_arc.lock().map(|v| *v).unwrap_or(0);
                                let heights: Vec<u32> = list_hls_resolutions(&vars)
                                    .into_iter()
                                    .map(|o| o.height)
                                    .collect();
                                if let Ok(mut h) = hud_arc.lock() {
                                    h.available_hls_heights = heights;
                                    h.active_hls_max_height = cur_max_h;
                                }
                                if let Some(best) = select_best_variant_with_options(
                                    &vars,
                                    0,
                                    cur_max_h,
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
                                        if !init
                                            .is_ok_and(|(_, bytes)| session.set_fmp4_init(&bytes))
                                        {
                                            fallback_reason = Some("fmp4_hls".to_string());
                                            break;
                                        }
                                        fetched_init_map = Some(map_uri.clone());
                                    }
                                }
                                if let Some(ref aud_url) = audio_manifest_url {
                                    if let Ok((_, aud_bytes)) = http_get_bytes_with_policy(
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
                                                        if let Ok((_, init_b)) =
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
                                            |_ct| {},
                                            |chunk| {
                                                let evs = session.push_chunk(chunk);
                                                if let Some(fb) =
                                                    process_events(&evs, &mut session)
                                                {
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
                                            if let Some(fb) = process_events(&fl, &mut session) {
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
                                            |_ct| {},
                                            |chunk| {
                                                let evs = session.push_external_audio_chunk(chunk);
                                                if let Some(fb) =
                                                    process_events(&evs, &mut session)
                                                {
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
                                            if let Some(fb) = process_events(&fl, &mut session) {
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
                                let min_poll_ms = if downloaded_any {
                                    (media.target_duration_secs * 450.0).clamp(450.0, 2000.0) as u64
                                } else {
                                    (media.target_duration_secs * 250.0).clamp(350.0, 1000.0) as u64
                                };
                                let remaining = std::time::Duration::from_millis(min_poll_ms)
                                    .saturating_sub(poll_start.elapsed());
                                if remaining > std::time::Duration::from_millis(40) {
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
                12_000,
                policy,
                Some(router),
                stop,
                |_ct| {},
                |chunk| {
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

    fallback_reason.is_some() && !stop.load(Ordering::Relaxed) && play_native()
}

fn apply_mpv_stats_to_hud(
    h: &mut WinPlaybackHud,
    snap: &ferrite_media::MpvTelemetrySnapshot,
    audio_out: &str,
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
        String::new()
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
    if !depth.is_empty() {
        v_parts.push(depth);
    }
    v_parts.push(hdr.to_string());
    h.video_summary = v_parts.join(" · ");
    h.fps = snap.fps;
    h.bit_depth = snap.bit_depth;
    h.hdr_format = hdr.to_string();
    h.incoming_video_codec = codec.to_uppercase();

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
        h.incoming_audio_codec = snap.audio_codec.to_uppercase();
        h.audio_channels = snap.audio_channels.clone();
        h.audio_sample_rate = snap.audio_sample_rate;
    }
    h.incoming_codec = match (
        h.incoming_video_codec.is_empty(),
        h.incoming_audio_codec.is_empty(),
    ) {
        (false, false) => format!("{} + {}", h.incoming_video_codec, h.incoming_audio_codec),
        (false, true) => h.incoming_video_codec.clone(),
        (true, false) => h.incoming_audio_codec.clone(),
        (true, true) => "Probing…".to_string(),
    };
    let pix_surface = if snap.bit_depth >= 10 {
        format!("P010 {}-bit {}", snap.bit_depth, hdr)
    } else {
        format!("NV12 8-bit {}", hdr)
    };
    let audio_surface = if audio_out == "passthrough" {
        "IEC 61937 HDMI Bitstream".to_string()
    } else if snap.audio_sample_rate > 0 {
        format!(
            "WASAPI PCM {:.1}kHz {}",
            snap.audio_sample_rate as f64 / 1000.0,
            snap.audio_channels
        )
    } else {
        "WASAPI PCM".to_string()
    };
    h.playback_format = format!("{} · {}", pix_surface, audio_surface);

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
mod unc_security_tests {
    use super::is_unsafe_windows_unc_or_remote_file;

    #[test]
    fn blocks_unc_device_and_remote_file_uris_while_allowing_local_files() {
        assert!(is_unsafe_windows_unc_or_remote_file(r"\\attacker.com\share\clip.mp4"));
        assert!(is_unsafe_windows_unc_or_remote_file(r"  \\attacker.com\share\clip.mp4"));
        assert!(is_unsafe_windows_unc_or_remote_file("//attacker.com/share/clip.mp4"));
        assert!(is_unsafe_windows_unc_or_remote_file(r"\\?\UNC\attacker.com\share\clip.mp4"));
        assert!(is_unsafe_windows_unc_or_remote_file(r"\?\UNC\attacker.com\share\clip.mp4"));
        assert!(is_unsafe_windows_unc_or_remote_file("file://attacker.com/share/clip.mp4"));
        assert!(is_unsafe_windows_unc_or_remote_file(r"file:///\\attacker.com\share\clip.mp4"));
        assert!(is_unsafe_windows_unc_or_remote_file("file:////attacker.com/share/clip.mp4"));

        assert!(!is_unsafe_windows_unc_or_remote_file(r"C:\Users\demo\video.mp4"));
        assert!(!is_unsafe_windows_unc_or_remote_file("file:///C:/Users/demo/video.mp4"));
        assert!(!is_unsafe_windows_unc_or_remote_file("https://cdn.example.com/live.m3u8"));
    }
}

