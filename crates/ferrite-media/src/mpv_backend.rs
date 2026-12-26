// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! IINA-style optional runtime `libmpv` dynamic loader (`dlopen` / `LoadLibraryExW`).
//! Zero build-time crate or linker dependencies — automatically lights up when `libmpv`
//! is installed on macOS (Homebrew/bundle), Linux, or Windows.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;

#[cfg(unix)]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

#[cfg(windows)]
extern "system" {
    fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *mut c_void;
    fn FreeLibrary(h_module: *mut c_void) -> c_int;
}

#[cfg(unix)]
const RTLD_LAZY: c_int = 1;

const MPV_CANDIDATES: &[&str] = &[
    #[cfg(target_os = "macos")]
    "/opt/homebrew/lib/libmpv.2.dylib",
    #[cfg(target_os = "macos")]
    "/usr/local/lib/libmpv.2.dylib",
    #[cfg(target_os = "macos")]
    "libmpv.2.dylib",
    #[cfg(target_os = "macos")]
    "libmpv.dylib",
    #[cfg(target_os = "linux")]
    "/usr/lib/x86_64-linux-gnu/libmpv.so.2",
    #[cfg(target_os = "linux")]
    "/usr/lib/aarch64-linux-gnu/libmpv.so.2",
    #[cfg(target_os = "linux")]
    "/usr/lib64/libmpv.so.2",
    #[cfg(target_os = "linux")]
    "/usr/lib/libmpv.so.2",
    #[cfg(target_os = "linux")]
    "/usr/local/lib/libmpv.so.2",
    #[cfg(target_os = "linux")]
    "libmpv.so.2",
    #[cfg(target_os = "linux")]
    "libmpv.so.1",
    #[cfg(target_os = "linux")]
    "libmpv.so",
    #[cfg(target_os = "windows")]
    "libmpv-2.dll",
    #[cfg(target_os = "windows")]
    "mpv-2.dll",
    #[cfg(target_os = "windows")]
    "libmpv-1.dll",
];

type FnMpvCreate = unsafe extern "C" fn() -> *mut c_void;
type FnMpvInitialize = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnMpvTerminateDestroy = unsafe extern "C" fn(*mut c_void);
type FnMpvCommand = unsafe extern "C" fn(*mut c_void, *mut *const c_char) -> c_int;
type FnMpvCommandString = unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int;
type FnMpvSetOptionString =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnMpvSetPropertyString =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnMpvGetPropertyString = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char;
type FnMpvFree = unsafe extern "C" fn(*mut c_void);

#[cfg(target_os = "linux")]
mod software;
#[cfg(target_os = "linux")]
pub use software::SoftwareRenderer;

pub struct MpvConfig {
    pub hwdec: bool,
    pub passthrough_audio: bool,
    pub upscaling_mode: String, // "off" | "lanczos" | "ai_cas"
    pub window_id: Option<u64>,
    pub user_agent: Option<String>,
    pub proxy_url: Option<String>,
}

impl Default for MpvConfig {
    fn default() -> Self {
        Self {
            hwdec: true,
            passthrough_audio: false,
            upscaling_mode: "off".to_string(),
            window_id: None,
            user_agent: None,
            proxy_url: None,
        }
    }
}

pub struct MpvRuntimeEngine {
    lib_handle: *mut c_void,
    mpv_ctx: *mut c_void,
    fn_terminate: FnMpvTerminateDestroy,
    fn_command: FnMpvCommand,
    fn_command_string: FnMpvCommandString,
    fn_set_property_string: FnMpvSetPropertyString,
    fn_get_property_string: FnMpvGetPropertyString,
    fn_free: FnMpvFree,
}

unsafe impl Send for MpvRuntimeEngine {}
unsafe impl Sync for MpvRuntimeEngine {}

unsafe fn open_lib(name: &str) -> *mut c_void {
    #[cfg(unix)]
    {
        if name.is_empty() || name.contains('\0') {
            return ptr::null_mut();
        }
        let path = std::path::Path::new(name);
        let has_parent = path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
        if has_parent {
            return ptr::null_mut();
        }
        // Only allow trusted absolute paths or bare library sonames (no relative `./` paths).
        if !path.is_absolute() && path.file_name() != Some(name.as_ref()) {
            return ptr::null_mut();
        }
        // On macOS, check bundled ../Frameworks/<soname> beside the app executable before bare dlopen.
        #[cfg(target_os = "macos")]
        if !path.is_absolute() {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(macos_dir) = exe.parent() {
                    let bundled = macos_dir.join("../Frameworks").join(name);
                    if bundled.is_file() {
                        if let Some(s) = bundled.to_str() {
                            if let Ok(c_bundled) = CString::new(s) {
                                let h = dlopen(c_bundled.as_ptr(), RTLD_LAZY);
                                if !h.is_null() {
                                    return h;
                                }
                            }
                        }
                    }
                }
            }
        }
        let Ok(c_name) = CString::new(name) else {
            return ptr::null_mut();
        };
        dlopen(c_name.as_ptr(), RTLD_LAZY)
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x100;
        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
        if name.contains('\0') || std::path::Path::new(name).file_name() != Some(name.as_ref()) {
            return ptr::null_mut();
        }
        let Ok(exe) = std::env::current_exe() else {
            return ptr::null_mut();
        };
        // Keep the working directory and PATH out of dependency resolution too.
        let path = exe.with_file_name(name);
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        LoadLibraryExW(
            wide.as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = name;
        ptr::null_mut()
    }
}

#[cfg(all(test, unix))]
#[test]
fn unix_open_lib_rejects_relative_and_traversal_paths() {
    for invalid in [
        "",
        "../libmpv.so.2",
        "./libmpv.so.2",
        "subdir/libmpv.so.2",
        "/usr/lib/../lib/libmpv.so.2",
        "libmpv.so.2\0suffix",
    ] {
        assert!(unsafe { open_lib(invalid) }.is_null(), "should reject {}", invalid);
    }
}

#[cfg(all(test, windows))]
#[test]
fn top_level_dll_must_be_beside_the_executable() {
    // A bare-name lookup would find this Windows DLL in System32.
    let name = "version.dll";
    assert!(!std::env::current_exe().unwrap().with_file_name(name).exists());
    let handle = unsafe { open_lib(name) };
    unsafe { close_lib(handle) };
    assert!(handle.is_null());
    for invalid in ["../version.dll", "version.dll\0suffix"] {
        assert!(unsafe { open_lib(invalid) }.is_null());
    }
}

unsafe fn close_lib(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    #[cfg(unix)]
    {
        let _ = dlclose(handle);
    }
    #[cfg(windows)]
    {
        let _ = FreeLibrary(handle);
    }
}

unsafe fn load_sym(handle: *mut c_void, sym: &str) -> Option<*mut c_void> {
    let c_sym = CString::new(sym).ok()?;
    #[cfg(unix)]
    let p = dlsym(handle, c_sym.as_ptr());
    #[cfg(windows)]
    let p = GetProcAddress(handle, c_sym.as_ptr());
    #[cfg(not(any(unix, windows)))]
    let p: *mut c_void = ptr::null_mut();
    if p.is_null() {
        None
    } else {
        Some(p)
    }
}

impl MpvRuntimeEngine {
    /// Returns `true` if a compatible `libmpv` shared library can be dynamically loaded on this device.
    pub fn is_library_available() -> bool {
        for cand in MPV_CANDIDATES {
            unsafe {
                let h = open_lib(cand);
                if !h.is_null() {
                    let has_create = load_sym(h, "mpv_create").is_some();
                    close_lib(h);
                    if has_create {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Creates and initializes a new runtime `libmpv` playback instance.
    pub fn new(cfg: &MpvConfig) -> Result<Self, String> {
        let mut found_lib: *mut c_void = ptr::null_mut();
        for cand in MPV_CANDIDATES {
            let h = unsafe { open_lib(cand) };
            if !h.is_null() {
                found_lib = h;
                break;
            }
        }
        if found_lib.is_null() {
            return Err("libmpv is not installed on this system".to_string());
        }

        let engine = unsafe {
            let Some(p_create) = load_sym(found_lib, "mpv_create") else {
                close_lib(found_lib);
                return Err("missing mpv_create".to_string());
            };
            let Some(p_init) = load_sym(found_lib, "mpv_initialize") else {
                close_lib(found_lib);
                return Err("missing mpv_initialize".to_string());
            };
            let Some(p_term) = load_sym(found_lib, "mpv_terminate_destroy") else {
                close_lib(found_lib);
                return Err("missing mpv_terminate_destroy".to_string());
            };
            let Some(p_cmd) = load_sym(found_lib, "mpv_command") else {
                close_lib(found_lib);
                return Err("missing mpv_command".to_string());
            };
            let Some(p_cmd_str) = load_sym(found_lib, "mpv_command_string") else {
                close_lib(found_lib);
                return Err("missing mpv_command_string".to_string());
            };
            let Some(p_set_opt) = load_sym(found_lib, "mpv_set_option_string") else {
                close_lib(found_lib);
                return Err("missing mpv_set_option_string".to_string());
            };
            let Some(p_set_prop) = load_sym(found_lib, "mpv_set_property_string") else {
                close_lib(found_lib);
                return Err("missing mpv_set_property_string".to_string());
            };
            let Some(p_get_prop) = load_sym(found_lib, "mpv_get_property_string") else {
                close_lib(found_lib);
                return Err("missing mpv_get_property_string".to_string());
            };
            let Some(p_free) = load_sym(found_lib, "mpv_free") else {
                close_lib(found_lib);
                return Err("missing mpv_free".to_string());
            };

            let fn_create: FnMpvCreate = std::mem::transmute(p_create);
            let fn_init: FnMpvInitialize = std::mem::transmute(p_init);
            let fn_terminate: FnMpvTerminateDestroy = std::mem::transmute(p_term);
            let fn_command: FnMpvCommand = std::mem::transmute(p_cmd);
            let fn_command_string: FnMpvCommandString = std::mem::transmute(p_cmd_str);
            let fn_set_option_string: FnMpvSetOptionString = std::mem::transmute(p_set_opt);
            let fn_set_property_string: FnMpvSetPropertyString = std::mem::transmute(p_set_prop);
            let fn_get_property_string: FnMpvGetPropertyString = std::mem::transmute(p_get_prop);
            let fn_free: FnMpvFree = std::mem::transmute(p_free);

            let ctx = fn_create();
            if ctx.is_null() {
                close_lib(found_lib);
                return Err("mpv_create returned null".to_string());
            }

            let set_opt = |k: &str, v: &str| {
                if let (Ok(ck), Ok(cv)) = (CString::new(k), CString::new(v)) {
                    let _ = fn_set_option_string(ctx, ck.as_ptr(), cv.as_ptr());
                }
            };

            set_opt("keep-open", "yes");
            set_opt("osc", "no");
            set_opt("osd-level", "0");
            set_opt("hwdec", if cfg.hwdec { "auto-safe" } else { "no" });
            set_opt("audio-display", "no");
            set_opt("ytdl", "no");
            if cfg.passthrough_audio {
                set_opt("audio-spdif", "ac3,eac3,dts,dts-hd,truehd");
                set_opt("audio-channels", "auto");
            } else {
                // Gracefully decode Atmos/DTS:X/TrueHD/DTS-HD into 5.1/7.1 bed channels locally.
                set_opt("audio-channels", "auto-safe");
            }
            // Single-layer Dolby Vision P5/P8 tone-mapping via libdovi + libplacebo (no P7 FEL)
            set_opt("hdr-compute-peak", "auto");
            set_opt("vd-lavc-film-grain", "auto");
            #[cfg(not(feature = "vvc"))]
            {
                // Disable active-patent VVC/H.266 software decoding in default binary releases
                set_opt("vd", "-vvc,-libvvdec");
            }
            match cfg.upscaling_mode.as_str() {
                "lanczos" => set_opt("scale", "ewa_lanczossharp"),
                "ai_cas" => {
                    set_opt("scale", "ewa_lanczossharp");
                    set_opt("sharpen", "0.65");
                }
                _ => {}
            }
            if let Some(wid) = cfg.window_id {
                set_opt("wid", &wid.to_string());
            }
            if let Some(ua) = cfg.user_agent.as_deref() {
                if !ua.is_empty() {
                    set_opt("user-agent", ua);
                }
            }
            if let Some(proxy) = cfg.proxy_url.as_deref() {
                if !proxy.is_empty() {
                    set_opt("http-proxy", proxy);
                }
            }

            if fn_init(ctx) < 0 {
                fn_terminate(ctx);
                close_lib(found_lib);
                return Err("mpv_initialize failed".to_string());
            }

            Self {
                lib_handle: found_lib,
                mpv_ctx: ctx,
                fn_terminate,
                fn_command,
                fn_command_string,
                fn_set_property_string,
                fn_get_property_string,
                fn_free,
            }
        };

        Ok(engine)
    }

    pub fn load_file(&self, url_or_path: &str) -> Result<(), String> {
        validate_mpv_media_uri(url_or_path)?;
        let c_cmd = CString::new("loadfile").map_err(|e| e.to_string())?;
        let c_url = CString::new(url_or_path).map_err(|e| e.to_string())?;
        let c_mode = CString::new("replace").map_err(|e| e.to_string())?;
        let mut args = [c_cmd.as_ptr(), c_url.as_ptr(), c_mode.as_ptr(), ptr::null()];
        let rc = unsafe { (self.fn_command)(self.mpv_ctx, args.as_mut_ptr()) };
        if rc < 0 {
            Err(format!("mpv loadfile error {}", rc))
        } else {
            Ok(())
        }
    }

    pub fn command_string(&self, cmd: &str) -> Result<(), String> {
        let c_cmd = CString::new(cmd).map_err(|e| e.to_string())?;
        let rc = unsafe { (self.fn_command_string)(self.mpv_ctx, c_cmd.as_ptr()) };
        if rc < 0 {
            Err(format!("mpv command error {}", rc))
        } else {
            Ok(())
        }
    }

    pub fn add_subtitle(&self, path_or_url: &str) -> Result<(), String> {
        validate_mpv_media_uri(path_or_url)?;
        let c_cmd = CString::new("sub-add").map_err(|e| e.to_string())?;
        let c_path = CString::new(path_or_url).map_err(|e| e.to_string())?;
        let c_mode = CString::new("select").map_err(|e| e.to_string())?;
        let mut args = [c_cmd.as_ptr(), c_path.as_ptr(), c_mode.as_ptr(), ptr::null()];
        let rc = unsafe { (self.fn_command)(self.mpv_ctx, args.as_mut_ptr()) };
        if rc < 0 {
            Err(format!("mpv sub-add error {}", rc))
        } else {
            Ok(())
        }
    }

    pub fn set_property(&self, name: &str, value: &str) -> Result<(), String> {
        let cn = CString::new(name).map_err(|e| e.to_string())?;
        let cv = CString::new(value).map_err(|e| e.to_string())?;
        let rc = unsafe { (self.fn_set_property_string)(self.mpv_ctx, cn.as_ptr(), cv.as_ptr()) };
        if rc < 0 {
            Err(format!("mpv set_property({}) error {}", name, rc))
        } else {
            Ok(())
        }
    }

    pub fn get_property(&self, name: &str) -> Option<String> {
        let cn = CString::new(name).ok()?;
        unsafe {
            let p = (self.fn_get_property_string)(self.mpv_ctx, cn.as_ptr());
            if p.is_null() {
                return None;
            }
            let out = CStr::from_ptr(p).to_string_lossy().to_string();
            (self.fn_free)(p as *mut c_void);
            Some(out)
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let _ = self.set_property("pause", if paused { "yes" } else { "no" });
    }

    pub fn set_volume(&self, volume_0_to_1: f32) {
        let pct = (volume_0_to_1.clamp(0.0, 1.5) * 100.0).round() as i32;
        let _ = self.set_property("volume", &pct.to_string());
    }

    pub fn seek_seconds(&self, target_secs: f64) {
        let _ = self.command_string(&format!("seek {:.3} absolute", target_secs.max(0.0)));
    }

    pub fn stop(&self) {
        let _ = self.command_string("stop");
    }

    /// Applies user-customizable subtitle visibility, color, style preset, font family, bold,
    /// scale, background opacity, vertical position, and timing delay directly to `libmpv`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_subtitle_style(
        &self,
        enabled: bool,
        color_hex: &str,
        style: &str,
        font_family: &str,
        bold: bool,
        scale: f32,
        bg_opacity: f32,
        position: &str,
        delay_ms: i64,
    ) {
        let _ = self.set_property("sub-visibility", if enabled { "yes" } else { "no" });
        let _ = self.set_property("sub-delay", &format!("{:.3}", delay_ms as f64 / 1000.0));
        let clean_hex = color_hex.trim();
        let hex_rgb = if clean_hex.starts_with('#') && clean_hex.len() == 7 {
            clean_hex
        } else {
            "#FFFFFF"
        };
        let _ = self.set_property("sub-color", hex_rgb);
        let font_size = (52.0 * scale.clamp(0.5, 2.5)).round() as i32;
        let _ = self.set_property("sub-font-size", &font_size.to_string());
        let _ = self.set_property("sub-bold", if bold { "yes" } else { "no" });
        let font_name = match font_family {
            "sans" => "DejaVu Sans",
            "serif" => "DejaVu Serif",
            "mono" => "DejaVu Sans Mono",
            _ => "sans-serif",
        };
        let _ = self.set_property("sub-font", font_name);

        let alpha = (bg_opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        let back_color = format!("#{:02X}000000", alpha);
        match style {
            "outline" => {
                let _ = self.set_property("sub-back-color", "#00000000");
                let _ = self.set_property("sub-border-style", "outline-and-shadow");
                let _ = self.set_property("sub-border-size", "3.5");
                let _ = self.set_property("sub-border-color", "#FF000000");
                let _ = self.set_property("sub-shadow-offset", "0");
            }
            "shadow" => {
                let _ = self.set_property("sub-back-color", "#00000000");
                let _ = self.set_property("sub-border-style", "outline-and-shadow");
                let _ = self.set_property("sub-border-size", "1.5");
                let _ = self.set_property("sub-shadow-offset", "3");
                let _ = self.set_property("sub-shadow-color", "#CC000000");
            }
            "cinema" => {
                let _ = self.set_property("sub-back-color", "#D9000000");
                let _ = self.set_property("sub-border-style", "background-box");
                let _ = self.set_property("sub-border-size", "2.0");
                let _ = self.set_property("sub-shadow-offset", "0");
            }
            _ => {
                // "boxed"
                let _ = self.set_property("sub-back-color", &back_color);
                let _ = self.set_property("sub-border-style", "background-box");
                let _ = self.set_property("sub-border-size", "1.5");
                let _ = self.set_property("sub-shadow-offset", "0");
            }
        }
        let pos = match position {
            "top" => "10",
            "middle" => "55",
            _ => "96",
        };
        let _ = self.set_property("sub-pos", pos);
    }

    /// Reads live stream specifications, decoder info, buffer, drops, and active subtitle cue
    /// from the running `libmpv` instance.
    pub fn read_telemetry(&self) -> MpvTelemetrySnapshot {
        let mut s = MpvTelemetrySnapshot::default();
        if let Some(vc) = self
            .get_property("video-codec")
            .or_else(|| self.get_property("video-format"))
        {
            s.video_codec = vc.trim().to_string();
        }
        if let Some(w) = self.get_property("width").and_then(|v| v.parse::<u32>().ok()) {
            s.width = w;
        }
        if let Some(h) = self.get_property("height").and_then(|v| v.parse::<u32>().ok()) {
            s.height = h;
        }
        if let Some(fps) = self
            .get_property("estimated-vf-fps")
            .or_else(|| self.get_property("container-fps"))
            .and_then(|v| v.parse::<f64>().ok())
        {
            if fps.is_finite() && fps > 0.0 {
                s.fps = fps;
            }
        }
        if let Some(pf) = self.get_property("video-params/pixelformat") {
            let p = pf.trim().to_ascii_lowercase();
            s.pixel_format = pf.trim().to_string();
            s.bit_depth = if p.contains("12") {
                12
            } else if p.contains("10") || p.contains("p010") || p.contains("p016") {
                10
            } else {
                8
            };
        }
        if let Some(trc) = self.get_property("video-params/gamma") {
            let t = trc.trim().to_ascii_lowercase();
            s.hdr_label = if t.contains("pq") || t.contains("2084") {
                "HDR10 (PQ)".to_string()
            } else if t.contains("hlg") {
                "HLG".to_string()
            } else if t.contains("dolby") || t.contains("dovi") {
                "Dolby Vision".to_string()
            } else {
                "SDR".to_string()
            };
        }
        if let Some(ac) = self
            .get_property("audio-codec-name")
            .or_else(|| self.get_property("audio-codec"))
        {
            s.audio_codec = ac.trim().to_string();
        }
        if let Some(ch) = self
            .get_property("audio-params/channels")
            .or_else(|| self.get_property("audio-params/channel-count"))
        {
            s.audio_channels = ch.trim().to_string();
        }
        if let Some(sr) = self
            .get_property("audio-params/samplerate")
            .and_then(|v| v.parse::<u32>().ok())
        {
            s.audio_sample_rate = sr;
        }
        let v_bps = self
            .get_property("video-bitrate")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let a_bps = self
            .get_property("audio-bitrate")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        if v_bps + a_bps > 0.0 {
            s.bitrate_kbps = ((v_bps + a_bps) / 1000.0) as u32;
        }
        if let Some(hw) = self.get_property("hwdec-current") {
            let clean = hw.trim();
            if !clean.is_empty() && clean != "no" {
                s.decoder_name = format!("HW ({})", clean);
            } else {
                s.decoder_name = "SW (FFmpeg)".to_string();
            }
        }
        if let Some(cache) = self
            .get_property("demuxer-cache-duration")
            .and_then(|v| v.parse::<f64>().ok())
        {
            if cache.is_finite() && cache >= 0.0 {
                s.buffer_ms = (cache * 1000.0) as u64;
            }
        }
        if let Some(drops) = self
            .get_property("frame-drop-count")
            .and_then(|v| v.parse::<u64>().ok())
        {
            s.dropped_frames = drops;
        }
        if let Some(sub) = self.get_property("sub-text") {
            let t = sub.trim().to_string();
            if !t.is_empty() {
                s.sub_text = Some(t);
            }
        }
        if let Some(pos) = self
            .get_property("time-pos")
            .and_then(|v| v.parse::<f64>().ok())
        {
            if pos.is_finite() && pos >= 0.0 {
                s.position_secs = pos;
            }
        }
        if let Some(dur) = self
            .get_property("duration")
            .and_then(|v| v.parse::<f64>().ok())
        {
            if dur.is_finite() && dur >= 0.0 {
                s.duration_secs = dur;
            }
        }
        s
    }
}

#[derive(Debug, Clone, Default)]
pub struct MpvTelemetrySnapshot {
    pub video_codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub pixel_format: String,
    pub bit_depth: u8,
    pub hdr_label: String,
    pub audio_codec: String,
    pub audio_channels: String,
    pub audio_sample_rate: u32,
    pub bitrate_kbps: u32,
    pub decoder_name: String,
    pub buffer_ms: u64,
    pub dropped_frames: u64,
    pub sub_text: Option<String>,
    pub position_secs: f64,
    pub duration_secs: f64,
}

impl Drop for MpvRuntimeEngine {
    fn drop(&mut self) {
        unsafe {
            if !self.mpv_ctx.is_null() {
                (self.fn_terminate)(self.mpv_ctx);
                self.mpv_ctx = ptr::null_mut();
            }
            close_lib(self.lib_handle);
            self.lib_handle = ptr::null_mut();
        }
    }
}

/// Returns `true` when a media path or URL uses a container/codec that native OS hardware decoders
/// frequently lack and should auto-route to runtime `FFmpeg` / `libmpv` (with `libdovi` +
/// `libplacebo` for DV P5/P8, `libbluray`/`libdvdnav` for unencrypted menus, and `audio-spdif`
/// HDMI passthrough when enabled).
pub fn requires_ffmpeg_fallback_for_path(url_or_path: &str) -> bool {
    let clean = url_or_path
        .split('#')
        .next()
        .unwrap_or(url_or_path)
        .split('?')
        .next()
        .unwrap_or(url_or_path)
        .to_ascii_lowercase();
    const EXTS: &[&str] = &[
        ".rmvb", ".wmv", ".asf", ".vc1", ".divx", ".avi", ".wtv", ".dvr-ms", ".wma", ".dts",
        ".dtshd", ".thd", ".truehd", ".bdmv", ".vob", ".iso", ".img", ".dvdmedia", ".mkv", ".mka",
    ];
    EXTS.iter().any(|ext| clean.ends_with(ext))
}


/// Validates a URI or local filesystem path before passing it to libmpv `loadfile`/`sub-add`.
/// Blocks dangerous libmpv/FFmpeg pseudo-protocols (`edl://`, `av://`, `fd://`, `lavfi://`, `memory://`, etc.).
pub fn validate_mpv_media_uri(input: &str) -> Result<(), String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.contains(['\r', '\n', '\0']) {
        return Err("Invalid empty or control-character media URI".to_string());
    }
    if let Some(idx) = trimmed.find("://") {
        let scheme = trimmed[..idx].to_ascii_lowercase();
        let allowed = matches!(
            scheme.as_str(),
            "http" | "https" | "udp" | "rtp" | "rtsp" | "rtmp" | "rtmps" | "srt" | "file"
        );
        if !allowed {
            return Err(format!("Blocked unsupported media URI scheme '{}://'", scheme));
        }
    } else if trimmed.starts_with('-') {
        return Err("Media path cannot start with '-' option prefix".to_string());
    }
    Ok(())
}
