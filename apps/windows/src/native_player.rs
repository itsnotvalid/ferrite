// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{implement, Error, Interface, Result, BSTR};
use windows::Win32::Foundation::{E_FAIL, HWND, RECT};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use crate::state::WinPlaybackHud;

pub fn clock_advanced(previous: &mut Option<f64>, position: f64) -> bool {
    position.is_finite()
        && previous
            .replace(position)
            .is_some_and(|last| position > last)
}

#[derive(Debug)]
pub struct NativePlaybackControls {
    pub pending_seek_sec: Mutex<Option<f64>>,
    pub pending_rel_seek_sec: Mutex<Option<f64>>,
    pub playback_rate: Mutex<f64>,
}

impl Default for NativePlaybackControls {
    fn default() -> Self {
        Self {
            pending_seek_sec: Mutex::new(None),
            pending_rel_seek_sec: Mutex::new(None),
            playback_rate: Mutex::new(1.0),
        }
    }
}

impl NativePlaybackControls {
    pub fn reset_seeks(&self) {
        if let Ok(mut s) = self.pending_seek_sec.lock() {
            *s = None;
        }
        if let Ok(mut r) = self.pending_rel_seek_sec.lock() {
            *r = None;
        }
    }
}

fn infer_mf_incoming_codecs(url: &str, has_video: bool, has_audio: bool) -> (String, String, String) {
    let lower = url.to_ascii_lowercase();
    let base = lower.split('?').next().unwrap_or(&lower);
    let v = if !has_video {
        String::new()
    } else if base.contains("hevc") || base.contains("h265") || base.contains("x265") {
        "HEVC".to_string()
    } else if base.contains("av1") {
        "AV1".to_string()
    } else if base.ends_with(".webm") {
        "VP9 / AV1".to_string()
    } else if base.ends_with(".m3u8") {
        "HLS Video (H.264/HEVC)".to_string()
    } else if base.ends_with(".mp4") || base.ends_with(".m4v") || base.ends_with(".mov") {
        "MP4 Video (H.264/HEVC)".to_string()
    } else if base.ends_with(".mkv") {
        "Matroska Video".to_string()
    } else {
        "MF Video Stream".to_string()
    };

    let a = if !has_audio {
        String::new()
    } else if base.ends_with(".flac") {
        "FLAC".to_string()
    } else if base.ends_with(".mp3") {
        "MP3".to_string()
    } else if base.ends_with(".webm") || base.ends_with(".ogg") {
        "Opus / Vorbis".to_string()
    } else if base.contains("eac3") || base.contains("ddp") {
        "E-AC-3".to_string()
    } else if base.contains("ac3") {
        "AC-3".to_string()
    } else {
        "AAC / MF Audio".to_string()
    };

    let combined = match (v.is_empty(), a.is_empty()) {
        (false, false) => format!("{v} + {a}"),
        (false, true) => v.clone(),
        (true, false) => a.clone(),
        (true, true) => "Media Foundation".to_string(),
    };
    (v, a, combined)
}

#[implement(IMFMediaEngineNotify)]
struct Notify(mpsc::Sender<MF_MEDIA_ENGINE_EVENT>);

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> Result<()> {
        let event = MF_MEDIA_ENGINE_EVENT(event as i32);
        if matches!(
            event,
            MF_MEDIA_ENGINE_EVENT_PLAYING
                | MF_MEDIA_ENGINE_EVENT_PAUSE
                | MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY
                | MF_MEDIA_ENGINE_EVENT_ERROR
                | MF_MEDIA_ENGINE_EVENT_ENDED
        ) {
            let _ = self.0.send(event);
        }
        Ok(())
    }
}

pub fn play(
    url: &str,
    window: u64,
    stop: &AtomicBool,
    paused: &AtomicBool,
    controls: &NativePlaybackControls,
    hud: &Mutex<WinPlaybackHud>,
) -> Result<()> {
    // COM and Media Foundation must be balanced on the playback worker, including failed opens.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = MFStartup(MF_VERSION, MFSTARTUP_FULL).and_then(|_| {
            let result = run(url, window, stop, paused, controls, hud);
            let _ = MFShutdown();
            result
        });
        CoUninitialize();
        result
    }
}

unsafe fn run(
    url: &str,
    window: u64,
    stop: &AtomicBool,
    paused: &AtomicBool,
    controls: &NativePlaybackControls,
    hud: &Mutex<WinPlaybackHud>,
) -> Result<()> {
    let (tx, events) = mpsc::channel();
    let callback: IMFMediaEngineNotify = Notify(tx).into();
    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 2)?;
    let attrs = attrs.ok_or_else(|| Error::from_hresult(E_FAIL))?;
    attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &callback)?;
    attrs.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, window)?;
    let factory: IMFMediaEngineClassFactory =
        CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
    let player = factory.CreateInstance(0, &attrs)?;
    let result = (|| {
        let video: IMFMediaEngineEx = player.cast()?;
        let mut start = Instant::now();
        player.SetSource(&BSTR::from(url))?;
        let mut applied_rate = 1.0_f64;
        if let Ok(g) = controls.playback_rate.lock() {
            let desired = (*g).clamp(0.25, 4.0);
            if (desired - 1.0).abs() > 0.01 {
                let _ = player.SetDefaultPlaybackRate(desired);
                let _ = player.SetPlaybackRate(desired);
                applied_rate = desired;
            }
        }
        player.Play()?;
        let mut playing = false;
        let mut frame_ready = false;
        let mut started = false;
        let mut last_position = None;
        let mut suspended = false;
        let mut bounds = RECT::default();
        let mut last_metrics_tick = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let pause = paused.load(Ordering::Relaxed);
            if pause != suspended {
                if pause {
                    player.Pause()?;
                } else {
                    start = Instant::now();
                    player.Play()?;
                }
                suspended = pause;
            }
            if started {
                if let Ok(g) = controls.playback_rate.lock() {
                    let desired = (*g).clamp(0.25, 4.0);
                    if (desired - applied_rate).abs() > 0.01 {
                        let _ = player.SetDefaultPlaybackRate(desired);
                        let _ = player.SetPlaybackRate(desired);
                        applied_rate = desired;
                    }
                }
                let abs_seek = controls.pending_seek_sec.lock().ok().and_then(|mut s| s.take());
                let rel_seek = controls.pending_rel_seek_sec.lock().ok().and_then(|mut s| s.take());
                if let Some(target_sec) = abs_seek.or_else(|| {
                    rel_seek.map(|delta| {
                        let cur = player.GetCurrentTime();
                        if cur.is_finite() { (cur + delta).max(0.0) } else { 0.0 }
                    })
                }) {
                    let dur = player.GetDuration();
                    let clamped = if dur.is_finite() && dur > 0.0 {
                        target_sec.clamp(0.0, dur)
                    } else {
                        target_sec.max(0.0)
                    };
                    let _ = player.SetCurrentTime(clamped);
                    if let Ok(mut h) = hud.lock() {
                        h.position_ms = (clamped * 1000.0) as u64;
                    }
                }
            }
            if player.HasVideo().as_bool() {
                let mut rect = RECT::default();
                GetClientRect(HWND(window as _), &mut rect)?;
                if rect != bounds && rect.right > 0 && rect.bottom > 0 {
                    video.UpdateVideoStream(None, Some(&rect), None)?;
                    bounds = rect;
                }
            }
            match events.recv_timeout(Duration::from_millis(50)) {
                Ok(MF_MEDIA_ENGINE_EVENT_ERROR) => {
                    return Err(Error::new(E_FAIL, "Media source failed"))
                }
                Ok(MF_MEDIA_ENGINE_EVENT_ENDED) if started => return Ok(()),
                Ok(MF_MEDIA_ENGINE_EVENT_ENDED) => {
                    return Err(Error::new(E_FAIL, "No media played"))
                }
                Ok(event @ (MF_MEDIA_ENGINE_EVENT_PLAYING | MF_MEDIA_ENGINE_EVENT_PAUSE)) => {
                    playing = event == MF_MEDIA_ENGINE_EVENT_PLAYING;
                    if let Ok(mut h) = hud.lock() {
                        h.rate = if playing { applied_rate as f32 } else { 0.0 };
                        h.playback_speed = applied_rate as f32;
                    }
                }
                Ok(MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY) => frame_ready = true,
                _ => {}
            }
            if !started && playing && !pause {
                let has_video = player.HasVideo().as_bool();
                let has_audio = player.HasAudio().as_bool();
                let ready = if has_video { frame_ready } else { has_audio };
                if clock_advanced(&mut last_position, player.GetCurrentTime()) && ready {
                    started = true;
                    let (inc_v, inc_a, inc_all) =
                        infer_mf_incoming_codecs(url, has_video, has_audio);
                    let cur_sec = player.GetCurrentTime();
                    let dur_sec = player.GetDuration();
                    if let Ok(mut h) = hud.lock() {
                        h.startup_ms = Some(start.elapsed().as_millis() as u64);
                        h.decoder_name = "Media Foundation (D3D11VA)".into();
                        h.decode_badge = "HW".into();
                        h.incoming_video_codec = inc_v;
                        h.incoming_audio_codec = inc_a;
                        h.incoming_codec = inc_all;
                        h.playback_format = if has_video && has_audio {
                            "NV12/P010 D3D11VA Surface · WASAPI PCM".into()
                        } else if has_video {
                            "NV12/P010 D3D11VA Surface".into()
                        } else {
                            "WASAPI Shared Float32 PCM".into()
                        };
                        if cur_sec.is_finite() && cur_sec >= 0.0 {
                            h.position_ms = (cur_sec * 1000.0) as u64;
                        }
                        if dur_sec.is_finite() && dur_sec > 0.0 {
                            h.duration_ms = (dur_sec * 1000.0) as u64;
                        }
                        h.playback_speed = applied_rate as f32;
                        if has_video {
                            let (mut width, mut height) = (0, 0);
                            h.video_summary = if player
                                .GetNativeVideoSize(Some(&mut width), Some(&mut height))
                                .is_ok()
                                && width > 0
                                && height > 0
                            {
                                format!("{width}×{height} · Media Foundation")
                            } else {
                                "Media Foundation".into()
                            };
                        }
                        if has_audio {
                            h.audio_summary = "Media Foundation".into();
                        }
                        h.status_banner = None;
                    }
                }
            } else if started && last_metrics_tick.elapsed() >= Duration::from_millis(250) {
                last_metrics_tick = Instant::now();
                let cur_time = player.GetCurrentTime();
                let dur_time = player.GetDuration();
                let rate = if playing && !pause {
                    let r = player.GetPlaybackRate() as f32;
                    if r.is_finite() && r > 0.0 {
                        r
                    } else {
                        applied_rate as f32
                    }
                } else {
                    0.0
                };
                let mut buffered_ms = 0.0_f64;
                if let Ok(ranges) = player.GetBuffered() {
                    let count = ranges.GetLength();
                    for i in 0..count {
                        if let Ok(end_sec) = ranges.GetEnd(i) {
                            if end_sec.is_finite() && cur_time.is_finite() && end_sec >= cur_time {
                                buffered_ms = buffered_ms.max((end_sec - cur_time) * 1000.0);
                            }
                        }
                    }
                }
                let mut width = 0u32;
                let mut height = 0u32;
                let has_size = player.HasVideo().as_bool()
                    && player
                        .GetNativeVideoSize(Some(&mut width), Some(&mut height))
                        .is_ok()
                    && width > 0
                    && height > 0;
                if let Ok(mut h) = hud.lock() {
                    h.rate = rate;
                    h.playback_speed = applied_rate as f32;
                    h.buffered_ms = buffered_ms;
                    if cur_time.is_finite() && cur_time >= 0.0 {
                        h.position_ms = (cur_time * 1000.0) as u64;
                    }
                    if dur_time.is_finite() && dur_time > 0.0 {
                        h.duration_ms = (dur_time * 1000.0) as u64;
                    }
                    if h.decoder_name.is_empty() {
                        h.decoder_name = "Media Foundation (D3D11VA)".into();
                    }
                    if has_size {
                        h.video_summary = format!("{width}×{height} · Media Foundation");
                    }
                }
            }
            if !started && !pause && start.elapsed() > Duration::from_secs(15) {
                return Err(Error::new(E_FAIL, "Playback startup timed out"));
            }
        }
        Ok(())
    })();
    let _ = player.Shutdown();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32_media::WinHybridMediaController;
    use ferrite_core::{NetworkPolicy, SmartRouter};
    use std::sync::Arc;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, MSG, PM_REMOVE, WS_POPUP,
    };

    fn wait_until(ready: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !ready() {
            assert!(Instant::now() < until, "playback operation timed out");
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn clock_requires_progress_even_when_playback_starts_at_an_offset() {
        let mut previous = None;
        for position in [42.0, 42.0, f64::NAN, 41.0] {
            assert!(!clock_advanced(&mut previous, position));
        }
        assert!(clock_advanced(&mut previous, 41.1));
    }

    #[test]
    fn native_playback_rejects_missing_window_and_custom_transport_without_starting() {
        let hud = Arc::new(Mutex::new(WinPlaybackHud::default()));
        let mut player = WinHybridMediaController::new(hud.clone(), SmartRouter::new());
        let proxy = NetworkPolicy::from_settings_fields(
            "auto",
            false,
            "all",
            "http://proxy.invalid:8080",
            "",
        );
        let restricted = "cannot use this transport";
        for (policy, agent, referer, reason) in [
            (NetworkPolicy::default(), None, None, "No video window"),
            (
                NetworkPolicy::default(),
                None,
                Some("custom".into()),
                restricted,
            ),
            (
                NetworkPolicy::default(),
                Some("custom".into()),
                None,
                restricted,
            ),
            (proxy, None, None, restricted),
        ] {
            player.set_network_policy(policy);
            player.start("https://example.invalid/clip.mp4".into(), agent, referer);
            wait_until(|| player.finished());
            let h = hud.lock().unwrap();
            assert!(h.status_banner.as_ref().unwrap().contains(reason));
            assert!(!h.has_video_output());
            assert_eq!(h.startup_ms, None);
        }
    }

    #[test]
    #[ignore = "requires a short local video with audio in FERRITE_TEST_VIDEO and a Windows desktop"]
    fn plays_local_video_to_completion() {
        let path = std::env::var("FERRITE_TEST_VIDEO").unwrap();
        let window = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                320,
                180,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let hud = Arc::new(Mutex::new(WinPlaybackHud::default()));
        let mut player = WinHybridMediaController::new(hud.clone(), SmartRouter::new());
        player.set_target_hwnd(window.0 as u64);
        player.start(path.clone(), None, None);
        wait_until(|| player.finished() || hud.lock().unwrap().has_video_output());
        {
            let h = hud.lock().unwrap();
            assert!(h.has_video_output(), "{h:?}");
            assert!(h.startup_ms.is_some());
            assert!(!h.audio_summary.is_empty());
            assert!(h.status_banner.is_none());
        }
        player.set_paused(true);
        wait_until(|| hud.lock().unwrap().rate == 0.0);
        assert!(!player.finished());
        player.set_paused(false);
        wait_until(|| hud.lock().unwrap().rate == 1.0);
        wait_until(|| player.finished());
        assert!(hud.lock().unwrap().status_banner.is_none());
        assert!(!hud.lock().unwrap().has_video_output());
        assert!(!player.play_requested());

        player.start(format!("{path}.missing.mp4"), None, None);
        wait_until(|| player.finished());
        {
            let h = hud.lock().unwrap();
            assert!(!h.has_video_output());
            assert!(h.startup_ms.is_none());
            assert!(h.status_banner.as_ref().unwrap().contains("failed"));
        }
        player.start(path, None, None);
        wait_until(|| hud.lock().unwrap().has_video_output());
        player.stop();
        assert!(!hud.lock().unwrap().has_video_output());
        assert!(hud.lock().unwrap().startup_ms.is_none());
        unsafe { DestroyWindow(window).unwrap() };
    }
}
