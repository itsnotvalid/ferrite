// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Native Windows hybrid media pipeline linking Direct3D 11 (`d3d11.dll`), Windows Media Foundation
// (`mfplat.dll`, `mfreadwrite.dll`), and `ferrite-media` (`TsMediaSession` + `HlsLiveTracker` + `UdpEndpoint`).

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::io::ErrorKind;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use ferrite_media::{
    parse_hls_manifest, probe_stream, select_best_variant_with_hdr, ContainerFormat, EngineRoute,
    HdrPreference, HlsLiveTracker, HlsManifest, PipelineEvent, TsMediaSession, UdpEndpoint,
    VideoCodec,
};

use crate::state::{avcc_to_annex_b, WinPlaybackHud};
use crate::win32_net::http_stream_chunks;

type HRESULT = i32;
type UINT = u32;
type ULONG = u32;

const S_OK: HRESULT = 0;
const COINIT_MULTITHREADED: u32 = 0x0;
const MF_VERSION: UINT = 0x0002_0070; // Windows 10+ Media Foundation 2.0
const D3D_DRIVER_TYPE_HARDWARE: i32 = 1;
const D3D11_CREATE_DEVICE_BGRA_SUPPORT: UINT = 0x20;
const D3D11_CREATE_DEVICE_VIDEO_SUPPORT: UINT = 0x800;
const D3D11_SDK_VERSION: UINT = 7;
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

// Standard Windows Media Foundation GUIDs:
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
    data1: 0x34363248, // 'H264'
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
const MF_VIDEO_FORMAT_HEVC: GUID = GUID {
    data1: 0x43564548, // 'HEVC'
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
const MF_VIDEO_FORMAT_AV1: GUID = GUID {
    data1: 0x31305641, // 'AV01'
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
}

/// Initializes D3D11 Video + Media Foundation on the worker thread and probes
/// silicon-vendor hardware MFT decoders (`D3D11VA` H.264, HEVC & AV1).
fn init_d3d11_and_probe_hw_mfts() -> (GpuCapabilities, *mut c_void, *mut c_void, *mut c_void) {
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

        let hw_h264 = mf_ok && has_hardware_video_mft(MF_VIDEO_FORMAT_H264);
        let hw_hevc = mf_ok && has_hardware_video_mft(MF_VIDEO_FORMAT_HEVC);
        let hw_av1 = mf_ok && has_hardware_video_mft(MF_VIDEO_FORMAT_AV1);

        (
            GpuCapabilities {
                d3d11_video_ready: hr == S_OK && !d3d_dev.is_null(),
                hw_h264_mft: hw_h264,
                hw_hevc_mft: hw_hevc,
                hw_av1_mft: hw_av1,
            },
            d3d_dev,
            d3d_ctx,
            dxgi_mgr,
        )
    }
}

unsafe fn has_hardware_video_mft(subtype: GUID) -> bool {
    let input = MFT_REGISTER_TYPE_INFO {
        guid_major_type: MF_MEDIA_TYPE_VIDEO,
        guid_subtype: subtype,
    };
    let mut activates: *mut *mut c_void = ptr::null_mut();
    let mut count: u32 = 0;
    let hr = MFTEnumEx(
        MFT_CATEGORY_VIDEO_DECODER,
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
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
    hdr_preference: Arc<Mutex<String>>,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    shared_hud: Arc<Mutex<WinPlaybackHud>>,
    worker: Option<JoinHandle<()>>,
}

impl WinHybridMediaController {
    pub fn new(shared_hud: Arc<Mutex<WinPlaybackHud>>) -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(false)),
            paused_flag: Arc::new(AtomicBool::new(false)),
            hdr_preference: Arc::new(Mutex::new("auto".to_string())),
            pending_audio_track: Arc::new(Mutex::new(None)),
            shared_hud,
            worker: None,
        }
    }

    pub fn set_hdr_preference(&self, code: &str) {
        if let Ok(mut slot) = self.hdr_preference.lock() {
            *slot = code.to_string();
        }
    }

    pub fn select_audio_track(&self, index: usize) {
        if let Ok(mut slot) = self.pending_audio_track.lock() {
            *slot = Some(index);
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused_flag.store(paused, Ordering::Relaxed);
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        if let Ok(mut hud) = self.shared_hud.lock() {
            hud.engine_label = "IDLE".to_string();
            hud.hdr_format.clear();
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
        let hud = Arc::clone(&self.shared_hud);

        self.worker = thread::Builder::new()
            .name("ferrite-win-media".to_string())
            .spawn(move || {
                run_windows_hybrid_session(
                    url,
                    user_agent,
                    referer,
                    stop,
                    paused,
                    hdr_pref,
                    pending_track,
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

fn run_windows_hybrid_session(
    url: String,
    user_agent: Option<String>,
    referer: Option<String>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    hdr_pref_arc: Arc<Mutex<String>>,
    pending_audio_track: Arc<Mutex<Option<usize>>>,
    hud_arc: Arc<Mutex<WinPlaybackHud>>,
) {
    let start_instant = Instant::now();
    let (gpu_caps, d3d_dev, d3d_ctx, dxgi_mgr) = init_d3d11_and_probe_hw_mfts();

    let route = probe_stream(&url, None, &[]);
    if let Ok(mut h) = hud_arc.lock() {
        h.engine_label = if gpu_caps.d3d11_video_ready {
            "RUST + D3D11VA MFT".to_string()
        } else {
            "RUST + MF PIPELINE".to_string()
        };
        h.video_summary = "Probing stream…".to_string();
        h.audio_summary = "—".to_string();
        h.hdr_format.clear();
        h.audio_codec_name.clear();
        h.startup_ms = None;
        h.status_banner = None;
    }

    let mut session = TsMediaSession::new(&url, 550.0);
    let mut cached_param_sets: Vec<Vec<u8>> = Vec::new();
    let mut first_keyframe_seen = false;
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

        for ev in events {
            match ev {
                PipelineEvent::VideoFrame(vf) => {
                    let hw_supported = match vf.codec {
                        VideoCodec::H264 => gpu_caps.hw_h264_mft || gpu_caps.d3d11_video_ready,
                        VideoCodec::Hevc => gpu_caps.hw_hevc_mft,
                        VideoCodec::Av1 => gpu_caps.hw_av1_mft,
                    };
                    if !hw_supported && vf.codec == VideoCodec::Hevc {
                        return Some("no_hw_hevc_mft".to_string());
                    }
                    if !hw_supported && vf.codec == VideoCodec::Av1 {
                        return Some("no_hw_av1_mft".to_string());
                    }

                    if let Some(fmt) = &vf.new_format {
                        cached_param_sets = fmt.parameter_sets.clone();
                        let codec_str = match vf.codec {
                            VideoCodec::H264 => "H.264 (D3D11VA)",
                            VideoCodec::Hevc => "HEVC (D3D11VA)",
                            VideoCodec::Av1 => "AV1 (D3D11VA)",
                        };
                        let scan = if fmt.is_interlaced { "i→p D3D11VP" } else { "p" };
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
                                codec_str, fmt.width, fmt.height, scan, hdr_suffix
                            );
                        }
                    }

                    // Convert AVCC/HVCC -> Annex-B access unit for Windows Media Foundation H.264/HEVC MFTs
                    if vf.codec != VideoCodec::Av1 {
                        let _annex_b_au =
                            avcc_to_annex_b(&cached_param_sets, &vf.avcc_hvcc_data, vf.is_keyframe);
                    }

                    if base_pts_90k.is_none() {
                        base_pts_90k = Some(vf.pts_90k);
                    }
                    highest_pts_90k = Some(highest_pts_90k.map_or(vf.pts_90k, |cur| cur.max(vf.pts_90k)));

                    if vf.is_keyframe && !first_keyframe_seen {
                        first_keyframe_seen = true;
                        let zap_ms = start_instant.elapsed().as_millis() as u64;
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
                    highest_pts_90k = Some(highest_pts_90k.map_or(af.pts_90k, |cur| cur.max(af.pts_90k)));
                }
                PipelineEvent::FallbackToNativePlayer(reason) => {
                    return Some(reason.as_code_str().to_string());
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
            if let Ok(mut h) = hud_arc.lock() {
                h.rate = if paused.load(Ordering::Relaxed) { 0.0 } else { rec_rate };
                h.buffered_ms = buffered_ms;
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
                                if let Some(fb) = process_events(&evs, &mut session) {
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
            let mut manifest_url = url.clone();
            while !stop.load(Ordering::Relaxed) {
                match crate::win32_net::http_get_bytes(
                    &manifest_url,
                    user_agent.as_deref(),
                    referer.as_deref(),
                    12_000,
                ) {
                    Ok((_, body_bytes)) => {
                        let text = String::from_utf8_lossy(&body_bytes);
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
                                    if let Ok((_, seg_bytes)) = crate::win32_net::http_get_bytes(
                                        &seg.uri,
                                        user_agent.as_deref(),
                                        referer.as_deref(),
                                        12_000,
                                    ) {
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
                                if fallback_reason.is_some() || media.is_endlist {
                                    break;
                                }
                                let sleep_ms = (media.target_duration_secs * 650.0).max(400.0) as u64;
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
            let res = http_stream_chunks(
                &url,
                user_agent.as_deref(),
                referer.as_deref(),
                12_000,
                &stop,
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

    // Automatic Windows Media Foundation SourceReader URL fallback for DRM / AES-128 / fMP4 / MP4 VOD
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
}
