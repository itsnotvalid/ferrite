// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Native zero-dependency Win32 Dark-Cinema GUI (`user32.dll`, `gdi32.dll`, `dwmapi.dll`)
// for Ferrite on Windows 10/11 x86_64 & ARM64.
// Supports live subtitle caption overlays, Hardware (D3D11VA) / Software MFT decode switching,
// off-screen minimized audio continuation, DLNA / AirPlay / Google Cast LAN casting,
// Dual-Stack IPv4/IPv6 + Smart Multi-Route Probing + HTTP/SOCKS5/SOCKS5h Proxy controls, and MCP.

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex};

use ferrite_core::{build_xtream_api_urls, CastProtocol, IpStackMode};

use crate::state::{
    compute_workspace_layout, RectI32, SidebarFilter, WinAppState, WinMcpEffect, WinPlaybackHud,
};
use crate::win32_media::WinHybridMediaController;
use crate::win32_net::http_get_bytes_with_policy;

type HWND = *mut c_void;
type HDC = *mut c_void;
type HBITMAP = *mut c_void;
type HGDIOBJ = *mut c_void;
type HBRUSH = *mut c_void;
type HFONT = *mut c_void;
type HINSTANCE = *mut c_void;
type HICON = *mut c_void;
type HCURSOR = *mut c_void;
type HMENU = *mut c_void;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type UINT = u32;
type DWORD = u32;
type BOOL = i32;

const WS_OVERLAPPEDWINDOW: DWORD = 0x00CF_0000;
const WS_CLIPCHILDREN: DWORD = 0x0200_0000;
const WS_VISIBLE: DWORD = 0x1000_0000;
const CW_USEDEFAULT: i32 = -2147483648i32;

const WM_CREATE: UINT = 0x0001;
const WM_DESTROY: UINT = 0x0002;
const WM_SIZE: UINT = 0x0005;
const WM_PAINT: UINT = 0x000F;
const WM_ERASEBKGND: UINT = 0x0014;
const WM_KEYDOWN: UINT = 0x0100;
const WM_CHAR: UINT = 0x0102;
const WM_COMMAND: UINT = 0x0111;
const WM_TIMER: UINT = 0x0113;
const WM_LBUTTONDOWN: UINT = 0x0201;
const WM_MOUSEWHEEL: UINT = 0x020A;
const SIZE_MINIMIZED: WPARAM = 1;

const MF_STRING: UINT = 0x0000;
const MF_CHECKED: UINT = 0x0008;
const MF_UNCHECKED: UINT = 0x0000;
const MF_POPUP: UINT = 0x0010;
const MF_BYCOMMAND: UINT = 0x0000;

const IDM_IMPORT_CLIPBOARD: usize = 1001;
const IDM_PLAY_PAUSE: usize = 2001;
const IDM_TOGGLE_EPG: usize = 2002;
const IDM_TOGGLE_HUD: usize = 2003;
const IDM_TOGGLE_MULTIVIEW: usize = 2004;
const IDM_TOGGLE_FULLSCREEN: usize = 2005;
const IDM_CYCLE_AUDIO: usize = 2006;
const IDM_CYCLE_HDR: usize = 2007;
const IDM_CYCLE_DECODE: usize = 2008;
const IDM_TOGGLE_OFFSCREEN: usize = 2009;
const IDM_CYCLE_SUBTITLES: usize = 2010;
const IDM_CYCLE_SUB_DELAY: usize = 2011;
const IDM_CYCLE_SUB_SCALE: usize = 2012;

const IDM_MCP_TOGGLE: usize = 3001;
const IDM_MCP_ALLOW_LAN: usize = 3002;

const IDM_CAST_SCAN_AND_CAST: usize = 4001;
const IDM_CAST_IMPORT_CLIPBOARD: usize = 4002;
const IDM_CAST_STOP: usize = 4003;

const IDM_NET_CYCLE_IP_STACK: usize = 5001;
const IDM_NET_TOGGLE_SMART_ROUTE: usize = 5002;
const IDM_NET_CYCLE_PROXY_MODE: usize = 5003;
const IDM_NET_IMPORT_PROXY_CLIPBOARD: usize = 5004;

const VK_BACK: WPARAM = 0x08;
const VK_RETURN: WPARAM = 0x0D;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_ESCAPE: WPARAM = 0x1B;
const VK_SPACE: WPARAM = 0x20;
const VK_UP: WPARAM = 0x26;
const VK_DOWN: WPARAM = 0x28;
const VK_F11: WPARAM = 0x7A;

const IDC_ARROW: *const u16 = 32512 as *const u16;
const TRANSPARENT: i32 = 1;
const DT_CENTER: UINT = 0x0001;
const DT_VCENTER: UINT = 0x0004;
const DT_SINGLELINE: UINT = 0x0020;
const DT_NOPREFIX: UINT = 0x0800;
const DT_END_ELLIPSIS: UINT = 0x8000;
const CLEARTYPE_QUALITY: DWORD = 5;
const FW_REGULAR: i32 = 400;
const FW_SEMIBOLD: i32 = 600;
const FW_BOLD: i32 = 700;
const CF_UNICODETEXT: UINT = 13;
const DWMWA_USE_IMMERSIVE_DARK_MODE: DWORD = 20;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    f_erase: BOOL,
    rc_paint: RECT,
    f_restore: BOOL,
    f_inc_update: BOOL,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: UINT,
    w_param: WPARAM,
    l_param: LPARAM,
    time: DWORD,
    pt: POINT,
}

#[repr(C)]
struct WNDCLASSEXW {
    cb_size: UINT,
    style: UINT,
    lpfn_wnd_proc: unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HINSTANCE,
    h_icon: HICON,
    h_cursor: HCURSOR,
    hbr_background: HBRUSH,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: HICON,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> HINSTANCE;
    fn GlobalLock(h_mem: *mut c_void) -> *const u16;
    fn GlobalUnlock(h_mem: *mut c_void) -> BOOL;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        dw_attribute: DWORD,
        pv_attribute: *const c_void,
        cb_attribute: DWORD,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(lpwcx: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        dw_ex_style: DWORD,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: DWORD,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: HWND,
        h_menu: HMENU,
        h_instance: HINSTANCE,
        lp_param: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
    fn ShowWindow(h_wnd: HWND, n_cmd_show: i32) -> BOOL;
    fn UpdateWindow(h_wnd: HWND) -> BOOL;
    fn GetMessageW(lp_msg: *mut MSG, h_wnd: HWND, w_msg_filter_min: UINT, w_msg_filter_max: UINT) -> BOOL;
    fn TranslateMessage(lp_msg: *const MSG) -> BOOL;
    fn DispatchMessageW(lp_msg: *const MSG) -> LRESULT;
    fn PostQuitMessage(n_exit_code: i32);
    fn BeginPaint(h_wnd: HWND, lp_paint: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(h_wnd: HWND, lp_paint: *const PAINTSTRUCT) -> BOOL;
    fn GetClientRect(h_wnd: HWND, lp_rect: *mut RECT) -> BOOL;
    fn InvalidateRect(h_wnd: HWND, lp_rect: *const RECT, b_erase: BOOL) -> BOOL;
    fn FillRect(h_dc: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
    fn DrawTextW(h_dc: HDC, lpch_text: *const u16, cch_text: i32, lprc: *mut RECT, format: UINT) -> i32;
    fn LoadCursorW(h_instance: HINSTANCE, lp_cursor_name: *const u16) -> HCURSOR;
    fn LoadIconW(h_instance: HINSTANCE, lp_icon_name: *const u16) -> HICON;
    fn SetTimer(h_wnd: HWND, n_id_event: usize, u_elapse: UINT, lp_timer_func: *const c_void) -> usize;
    fn GetKeyState(n_virt_key: i32) -> i16;
    fn OpenClipboard(h_wnd_new_owner: HWND) -> BOOL;
    fn CloseClipboard() -> BOOL;
    fn GetClipboardData(u_format: UINT) -> *mut c_void;
    fn CreateMenu() -> HMENU;
    fn CreatePopupMenu() -> HMENU;
    fn AppendMenuW(h_menu: HMENU, u_flags: UINT, u_id_new_item: usize, lp_new_item: *const u16) -> BOOL;
    fn SetMenu(h_wnd: HWND, h_menu: HMENU) -> BOOL;
    fn CheckMenuItem(h_menu: HMENU, u_id_check_item: UINT, u_check: UINT) -> DWORD;
    fn DrawMenuBar(h_wnd: HWND) -> BOOL;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: HDC) -> HDC;
    fn CreateCompatibleBitmap(hdc: HDC, cx: i32, cy: i32) -> HBITMAP;
    fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
    fn DeleteObject(ho: HGDIOBJ) -> BOOL;
    fn DeleteDC(hdc: HDC) -> BOOL;
    fn BitBlt(
        hdc: HDC,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        hdc_src: HDC,
        x1: i32,
        y1: i32,
        rop: DWORD,
    ) -> BOOL;
    fn CreateSolidBrush(color: DWORD) -> HBRUSH;
    fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    fn SetTextColor(hdc: HDC, color: DWORD) -> DWORD;
    fn CreateFontW(
        c_height: i32,
        c_width: i32,
        c_escapement: i32,
        c_orientation: i32,
        c_weight: i32,
        b_italic: DWORD,
        b_underline: DWORD,
        b_strike_out: DWORD,
        i_char_set: DWORD,
        i_out_precision: DWORD,
        i_clip_precision: DWORD,
        i_quality: DWORD,
        i_pitch_and_family: DWORD,
        psz_face_name: *const u16,
    ) -> HFONT;
}

const SRCCOPY: DWORD = 0x00CC_0020;

#[inline]
const fn rgb(r: u8, g: u8, b: u8) -> DWORD {
    (r as DWORD) | ((g as DWORD) << 8) | ((b as DWORD) << 16)
}

fn wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn to_win_rect(r: RectI32) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

unsafe fn fill_solid(hdc: HDC, r: RectI32, color: DWORD) {
    if r.w <= 0 || r.h <= 0 {
        return;
    }
    let br = CreateSolidBrush(color);
    let rc = to_win_rect(r);
    FillRect(hdc, &rc, br);
    DeleteObject(br);
}

unsafe fn draw_text_line(hdc: HDC, font: HFONT, text: &str, r: RectI32, color: DWORD) {
    draw_text_aligned(
        hdc,
        font,
        text,
        r,
        color,
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
}

unsafe fn draw_text_aligned(
    hdc: HDC,
    font: HFONT,
    text: &str,
    r: RectI32,
    color: DWORD,
    flags: UINT,
) {
    if r.w <= 4 || r.h <= 4 || text.is_empty() {
        return;
    }
    let old_font = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    let utf16: Vec<u16> = text.encode_utf16().collect();
    let mut rc = to_win_rect(r);
    DrawTextW(hdc, utf16.as_ptr(), utf16.len() as i32, &mut rc, flags);
    SelectObject(hdc, old_font);
}

struct WinRuntime {
    app: WinAppState,
    shared_hud: Arc<Mutex<WinPlaybackHud>>,
    media: WinHybridMediaController,
    menu_bar: HMENU,
    font_title: HFONT,
    font_subtitle: HFONT,
    font_body: HFONT,
    font_bold: HFONT,
    font_mono: HFONT,
    add_btn_rect: RectI32,
    mcp_btn_rect: RectI32,
    ui_toast: Option<(String, u8)>,
}

impl WinRuntime {
    fn show_toast(&mut self, msg: String) {
        self.ui_toast = Some((msg, 18));
    }

    unsafe fn rebuild_subtitle_font(&mut self) {
        if !self.font_subtitle.is_null() {
            DeleteObject(self.font_subtitle);
        }
        let segoe = wide_nul("Segoe UI");
        let px = (-18.0 * self.app.subtitle_scale.clamp(0.6, 2.2)).round() as i32;
        self.font_subtitle = CreateFontW(
            px,
            0,
            0,
            0,
            FW_BOLD,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            segoe.as_ptr(),
        );
    }

    fn restart_current_stream(&mut self, smart_probe: bool) {
        if self.app.is_playing && !self.app.active_routes.is_empty() {
            self.media.set_network_policy(self.app.network_policy());
            self.media.start_routes(
                self.app.active_routes.clone(),
                self.app.active_route_idx,
                smart_probe,
            );
        }
    }
}

static mut GLOBAL_RUNTIME: *mut WinRuntime = ptr::null_mut();

fn default_windows_db_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)?;
    let dir = base.join("Ferrite");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join("catalog.db"))
}

unsafe fn build_main_menu_bar() -> HMENU {
    let bar = CreateMenu();

    let sources_menu = CreatePopupMenu();
    AppendMenuW(
        sources_menu,
        MF_STRING,
        IDM_IMPORT_CLIPBOARD,
        wide_nul("Import Source / EPG / Proxy / Cast from Clipboard\tCtrl+O").as_ptr(),
    );
    AppendMenuW(
        bar,
        MF_POPUP,
        sources_menu as usize,
        wide_nul("&Sources").as_ptr(),
    );

    let playback_menu = CreatePopupMenu();
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_PLAY_PAUSE,
        wide_nul("Play / Pause\tSpace").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_TOGGLE_EPG,
        wide_nul("Toggle Programme Guide\tCtrl+G").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_TOGGLE_HUD,
        wide_nul("Toggle Diagnostics HUD\tCtrl+I").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_TOGGLE_MULTIVIEW,
        wide_nul("Toggle 4-Stream Multi-View\tCtrl+M").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_TOGGLE_FULLSCREEN,
        wide_nul("Toggle Fullscreen\tF11").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_CYCLE_DECODE,
        wide_nul("Cycle Video Decode Mode (Auto / D3D11VA HW / Software MFT)").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_TOGGLE_OFFSCREEN,
        wide_nul("Off-Screen Background Audio Playback").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_CYCLE_AUDIO,
        wide_nul("Cycle Broadcast Audio Track").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_CYCLE_HDR,
        wide_nul("Cycle HDR Output Preference").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_CYCLE_SUBTITLES,
        wide_nul("Cycle Subtitle Track / Toggle Captions\tC").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_CYCLE_SUB_DELAY,
        wide_nul("Cycle Subtitle Sync Offset (±250 ms)").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_CYCLE_SUB_SCALE,
        wide_nul("Cycle Subtitle Font Size").as_ptr(),
    );
    AppendMenuW(
        bar,
        MF_POPUP,
        playback_menu as usize,
        wide_nul("&Playback").as_ptr(),
    );

    let cast_menu = CreatePopupMenu();
    AppendMenuW(
        cast_menu,
        MF_STRING,
        IDM_CAST_SCAN_AND_CAST,
        wide_nul("Scan LAN & Cast Current Channel (DLNA / AirPlay / Google Cast)").as_ptr(),
    );
    AppendMenuW(
        cast_menu,
        MF_STRING,
        IDM_CAST_IMPORT_CLIPBOARD,
        wide_nul("Add Manual Cast Target from Clipboard (cast://dlna@ip:port)").as_ptr(),
    );
    AppendMenuW(
        cast_menu,
        MF_STRING,
        IDM_CAST_STOP,
        wide_nul("Stop Active Remote Cast Session").as_ptr(),
    );
    AppendMenuW(bar, MF_POPUP, cast_menu as usize, wide_nul("&Cast").as_ptr());

    let net_menu = CreatePopupMenu();
    AppendMenuW(
        net_menu,
        MF_STRING,
        IDM_NET_CYCLE_IP_STACK,
        wide_nul("Cycle IPv4 / IPv6 Stack (Auto / Prefer IPv6 / IPv4 / IPv6)").as_ptr(),
    );
    AppendMenuW(
        net_menu,
        MF_STRING,
        IDM_NET_TOGGLE_SMART_ROUTE,
        wide_nul("Smart Multi-Route Probing & Auto-Failover").as_ptr(),
    );
    AppendMenuW(
        net_menu,
        MF_STRING,
        IDM_NET_CYCLE_PROXY_MODE,
        wide_nul("Cycle Proxy Mode (Off / Smart Split-Proxy / All)").as_ptr(),
    );
    AppendMenuW(
        net_menu,
        MF_STRING,
        IDM_NET_IMPORT_PROXY_CLIPBOARD,
        wide_nul("Set HTTP / SOCKS5 Proxy URL from Clipboard").as_ptr(),
    );
    AppendMenuW(
        bar,
        MF_POPUP,
        net_menu as usize,
        wide_nul("&Network").as_ptr(),
    );

    let mcp_menu = CreatePopupMenu();
    AppendMenuW(
        mcp_menu,
        MF_STRING,
        IDM_MCP_TOGGLE,
        wide_nul("Enable MCP Server (:9876)\tCtrl+Shift+M").as_ptr(),
    );
    AppendMenuW(
        mcp_menu,
        MF_STRING,
        IDM_MCP_ALLOW_LAN,
        wide_nul("Allow LAN MCP Connections").as_ptr(),
    );
    AppendMenuW(
        bar,
        MF_POPUP,
        mcp_menu as usize,
        wide_nul("&MCP Server").as_ptr(),
    );

    bar
}

unsafe fn sync_menu_checks(hwnd: HWND, rt: &WinRuntime) {
    if rt.menu_bar.is_null() {
        return;
    }
    let off_flag = if rt.app.background_play_offscreen {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let smart_flag = if rt.app.smart_routing_enabled {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let mcp_flag = if rt.app.mcp_enabled {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let lan_flag = if rt.app.mcp_allow_lan {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    CheckMenuItem(
        rt.menu_bar,
        IDM_TOGGLE_OFFSCREEN as UINT,
        MF_BYCOMMAND | off_flag,
    );
    CheckMenuItem(
        rt.menu_bar,
        IDM_NET_TOGGLE_SMART_ROUTE as UINT,
        MF_BYCOMMAND | smart_flag,
    );
    CheckMenuItem(rt.menu_bar, IDM_MCP_TOGGLE as UINT, MF_BYCOMMAND | mcp_flag);
    CheckMenuItem(
        rt.menu_bar,
        IDM_MCP_ALLOW_LAN as UINT,
        MF_BYCOMMAND | lan_flag,
    );
    let _ = DrawMenuBar(hwnd);
}

pub fn run_windows_app() -> Result<(), String> {
    let db_path = default_windows_db_path();
    let app = WinAppState::open(db_path.as_deref())?;
    let shared_hud = Arc::new(Mutex::new(app.hud.clone()));
    let media = WinHybridMediaController::new(Arc::clone(&shared_hud), app.smart_router.clone());
    media.set_hdr_preference(&app.hdr_preference);
    media.set_decode_mode(&app.decode_mode);
    media.select_subtitle_track(if app.subtitles_enabled { Some(0) } else { None });
    media.set_subtitle_delay_ms(app.subtitle_delay_ms);
    media.set_network_policy(app.network_policy());

    unsafe {
        let segoe = wide_nul("Segoe UI");
        let consolas = wide_nul("Consolas");
        let font_title = CreateFontW(
            -20,
            0,
            0,
            0,
            FW_BOLD,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            segoe.as_ptr(),
        );
        let sub_px = (-18.0 * app.subtitle_scale.clamp(0.6, 2.2)).round() as i32;
        let font_subtitle = CreateFontW(
            sub_px,
            0,
            0,
            0,
            FW_BOLD,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            segoe.as_ptr(),
        );
        let font_bold = CreateFontW(
            -14,
            0,
            0,
            0,
            FW_SEMIBOLD,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            segoe.as_ptr(),
        );
        let font_body = CreateFontW(
            -13,
            0,
            0,
            0,
            FW_REGULAR,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            segoe.as_ptr(),
        );
        let font_mono = CreateFontW(
            -12,
            0,
            0,
            0,
            FW_REGULAR,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            consolas.as_ptr(),
        );
        let menu_bar = build_main_menu_bar();

        let boxed = Box::new(WinRuntime {
            app,
            shared_hud,
            media,
            menu_bar,
            font_title,
            font_subtitle,
            font_body,
            font_bold,
            font_mono,
            add_btn_rect: RectI32 {
                x: 12,
                y: 50,
                w: 186,
                h: 30,
            },
            mcp_btn_rect: RectI32 {
                x: 12,
                y: 86,
                w: 186,
                h: 28,
            },
            ui_toast: None,
        });
        GLOBAL_RUNTIME = Box::into_raw(boxed);

        let h_inst = GetModuleHandleW(ptr::null());
        let class_name = wide_nul("FerriteWin32MainWindow");
        let window_title = wide_nul("Ferrite — IPTV Player");

        let app_icon = LoadIconW(h_inst, 1 as *const u16);
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as UINT,
            style: 0x0003,
            lpfn_wnd_proc: wnd_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: h_inst,
            h_icon: app_icon,
            h_cursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbr_background: ptr::null_mut(),
            lpsz_menu_name: ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: app_icon,
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1380,
            840,
            ptr::null_mut(),
            menu_bar,
            h_inst,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowExW failed".to_string());
        }
        let _ = SetMenu(hwnd, menu_bar);
        sync_menu_checks(hwnd, &*GLOBAL_RUNTIME);

        let dark_on: BOOL = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_on as *const _ as *const c_void,
            std::mem::size_of::<BOOL>() as DWORD,
        );

        ShowWindow(hwnd, 5);
        UpdateWindow(hwnd);
        SetTimer(hwnd, 1, 250, ptr::null());

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let rt = Box::from_raw(GLOBAL_RUNTIME);
        GLOBAL_RUNTIME = ptr::null_mut();
        DeleteObject(rt.font_title);
        DeleteObject(rt.font_subtitle);
        DeleteObject(rt.font_bold);
        DeleteObject(rt.font_body);
        DeleteObject(rt.font_mono);
    }
    Ok(())
}

unsafe fn read_clipboard_string(hwnd: HWND) -> Option<String> {
    if OpenClipboard(hwnd) == 0 {
        return None;
    }
    let handle = GetClipboardData(CF_UNICODETEXT);
    let out = if !handle.is_null() {
        let ptr = GlobalLock(handle);
        if !ptr.is_null() {
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            GlobalUnlock(handle);
            Some(s)
        } else {
            None
        }
    } else {
        None
    };
    CloseClipboard();
    out
}

fn import_xtream_blocking(
    rt: &mut WinRuntime,
    name: &str,
    server: &str,
    user: &str,
    pass: &str,
) {
    let pol = rt.app.network_policy();
    let rtr = rt.app.smart_router.clone();
    if let Ok((auth_u, cats_u, streams_u, xmltv_u)) = build_xtream_api_urls(server, user, pass) {
        let auth = http_get_bytes_with_policy(&auth_u, None, None, 20_000, &pol, Some(&rtr))
            .ok()
            .map(|(_, b)| String::from_utf8_lossy(&b).into_owned());
        let cats = http_get_bytes_with_policy(&cats_u, None, None, 25_000, &pol, Some(&rtr))
            .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_else(|_| "[]".to_string());
        if let Ok((_, s_bytes)) =
            http_get_bytes_with_policy(&streams_u, None, None, 35_000, &pol, Some(&rtr))
        {
            let streams = String::from_utf8_lossy(&s_bytes);
            let ok = rt
                .app
                .store
                .lock()
                .map(|mut g| {
                    g.import_xtream_json(
                        None,
                        name,
                        server,
                        user,
                        pass,
                        auth.as_deref(),
                        &cats,
                        &streams,
                    )
                    .is_ok()
                })
                .unwrap_or(false);
            if ok {
                if let Ok((_, epg_bytes)) =
                    http_get_bytes_with_policy(&xmltv_u, None, None, 35_000, &pol, Some(&rtr))
                {
                    if let Ok(mut g) = rt.app.store.lock() {
                        let _ = g.import_epg_bytes(&epg_bytes, WinAppState::unix_now() - 7 * 86_400);
                    }
                }
                rt.app.reload_all();
                rt.show_toast(format!("Imported Xtream source '{}'", name));
            }
        }
    }
}

fn import_m3u_url_blocking(rt: &mut WinRuntime, name: &str, url: &str, extra_epg: Option<&str>) {
    let pol = rt.app.network_policy();
    let rtr = rt.app.smart_router.clone();
    if let Ok((_, bytes)) = http_get_bytes_with_policy(url, None, None, 25_000, &pol, Some(&rtr)) {
        if url.ends_with(".xml") || url.ends_with(".xml.gz") {
            if let Ok(mut g) = rt.app.store.lock() {
                let _ = g.import_epg_bytes(&bytes, WinAppState::unix_now() - 7 * 86_400);
            }
            rt.app.reload_all();
            rt.show_toast("Imported XMLTV EPG guide".to_string());
        } else {
            let body = String::from_utf8_lossy(&bytes);
            let maybe_epg = rt
                .app
                .store
                .lock()
                .ok()
                .and_then(|mut g| g.import_playlist_text(None, name, Some(url), &body).ok())
                .and_then(|sum| sum.epg_url);
            if let Some(epg_url) = extra_epg.map(String::from).or(maybe_epg) {
                if let Ok((_, epg_bytes)) =
                    http_get_bytes_with_policy(&epg_url, None, None, 30_000, &pol, Some(&rtr))
                {
                    if let Ok(mut g) = rt.app.store.lock() {
                        let _ = g.import_epg_bytes(&epg_bytes, WinAppState::unix_now() - 7 * 86_400);
                    }
                }
            }
            rt.app.reload_all();
            rt.show_toast(format!("Imported playlist '{}'", name));
        }
    }
}

unsafe fn apply_proxy_from_clipboard(hwnd: HWND, rt: &mut WinRuntime) {
    let raw = read_clipboard_string(hwnd).unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        rt.app.proxy_url.clear();
        rt.app.proxy_mode = "off".to_string();
        if let Ok(guard) = rt.app.store.lock() {
            let _ = guard.set_setting("proxy_url", "");
            let _ = guard.set_setting("proxy_mode", "off");
        }
        rt.media.set_network_policy(rt.app.network_policy());
        rt.show_toast("Cleared Proxy URL (Direct Mode)".to_string());
        return;
    }
    rt.app.proxy_url = trimmed.to_string();
    if rt.app.proxy_mode == "off" {
        rt.app.proxy_mode = "smart".to_string();
    }
    if let Ok(guard) = rt.app.store.lock() {
        let _ = guard.set_setting("proxy_url", &rt.app.proxy_url);
        let _ = guard.set_setting("proxy_mode", &rt.app.proxy_mode);
    }
    rt.media.set_network_policy(rt.app.network_policy());
    rt.show_toast(format!(
        "Proxy {} ({})",
        rt.app.proxy_url,
        rt.app.proxy_mode.to_uppercase()
    ));
    rt.restart_current_stream(true);
}

unsafe fn import_manual_cast_from_clipboard(hwnd: HWND, rt: &mut WinRuntime) {
    let Some(clip) = read_clipboard_string(hwnd) else {
        rt.show_toast("Clipboard is empty".to_string());
        return;
    };
    let trimmed = clip.trim();
    let body = trimmed.strip_prefix("cast://").unwrap_or(trimmed);
    let (proto_code, endpoint) = body.split_once('@').unwrap_or(("dlna", body));
    let proto = CastProtocol::from_code(proto_code);
    match rt
        .app
        .cast_manager
        .add_manual_device("Manual Receiver", proto, endpoint, 0)
    {
        Ok(dev) => {
            rt.app.discovered_cast_devices = rt.app.cast_manager.list_cached_devices();
            rt.show_toast(format!(
                "Added Cast Receiver: {} [{}]",
                dev.name,
                dev.protocol.display_name()
            ));
        }
        Err(err) => rt.show_toast(format!("Cast Receiver Error: {}", err)),
    }
}

unsafe fn import_from_clipboard(hwnd: HWND, rt: &mut WinRuntime) {
    let Some(clip) = read_clipboard_string(hwnd) else {
        rt.show_toast("Clipboard is empty".to_string());
        return;
    };
    let trimmed = clip.trim();
    if trimmed.is_empty() {
        return;
    }

    if trimmed.starts_with("socks5://") || trimmed.starts_with("socks5h://") {
        apply_proxy_from_clipboard(hwnd, rt);
    } else if trimmed.starts_with("cast://") {
        import_manual_cast_from_clipboard(hwnd, rt);
    } else if trimmed.starts_with("#EXTM3U")
        || trimmed.contains("#EXTINF")
        || trimmed.contains(",#genre#")
    {
        let pol = rt.app.network_policy();
        let rtr = rt.app.smart_router.clone();
        let maybe_epg = rt
            .app
            .store
            .lock()
            .ok()
            .and_then(|mut g| g.import_playlist_text(None, "Clipboard Playlist", None, trimmed).ok())
            .and_then(|sum| sum.epg_url);
        if let Some(epg_url) = maybe_epg {
            if let Ok((_, epg_bytes)) =
                http_get_bytes_with_policy(&epg_url, None, None, 30_000, &pol, Some(&rtr))
            {
                if let Ok(mut g) = rt.app.store.lock() {
                    let _ = g.import_epg_bytes(&epg_bytes, WinAppState::unix_now() - 7 * 86_400);
                }
            }
        }
        rt.app.reload_all();
        rt.show_toast("Imported M3U Playlist from Clipboard".to_string());
    } else if let Some(rest) = trimmed.strip_prefix("xtream://") {
        if let Some((creds, host)) = rest.split_once('@') {
            if let Some((user, pass)) = creds.split_once(':') {
                let server = format!("http://{}", host);
                import_xtream_blocking(rt, "Xtream IPTV", &server, user, pass);
            }
        }
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        import_m3u_url_blocking(rt, "Imported URL", trimmed, None);
    }
}

fn cycle_subtitles(rt: &mut WinRuntime) {
    let total = rt.app.hud.subtitle_tracks_count;
    let cur = if !rt.app.subtitles_enabled {
        None
    } else {
        rt.app.hud.subtitle_track_index.or(Some(0))
    };

    let next: Option<usize> = if total == 0 {
        if rt.app.subtitles_enabled {
            None
        } else {
            Some(0)
        }
    } else {
        match cur {
            None => Some(0),
            Some(idx) if idx + 1 < total => Some(idx + 1),
            Some(_) => None,
        }
    };

    rt.app.subtitles_enabled = next.is_some();
    rt.media.select_subtitle_track(next);
    if let Ok(guard) = rt.app.store.lock() {
        let _ = guard.set_setting(
            "subtitles_enabled",
            if rt.app.subtitles_enabled {
                "true"
            } else {
                "false"
            },
        );
    }
    match next {
        Some(i) => rt.show_toast(format!("Subtitles ON (Track #{})", i + 1)),
        None => rt.show_toast("Subtitles OFF".to_string()),
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: UINT,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    let rt_ptr = GLOBAL_RUNTIME;
    if rt_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w_param, l_param);
    }
    let rt = &mut *rt_ptr;

    match msg {
        WM_CREATE => 0,
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            if w_param == SIZE_MINIMIZED {
                if rt.app.background_play_offscreen {
                    rt.media.set_offscreen_audio_only(true);
                } else if rt.app.is_playing && !rt.app.paused_for_offscreen {
                    rt.app.paused_for_offscreen = true;
                    rt.media.set_paused(true);
                }
            } else {
                rt.media.set_offscreen_audio_only(false);
                if rt.app.paused_for_offscreen {
                    rt.app.paused_for_offscreen = false;
                    rt.media.set_paused(false);
                }
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_COMMAND => {
            let cmd_id = w_param & 0xFFFF;
            match cmd_id {
                IDM_IMPORT_CLIPBOARD => import_from_clipboard(hwnd, rt),
                IDM_PLAY_PAUSE => {
                    rt.app.is_playing = !rt.app.is_playing;
                    rt.media.set_paused(!rt.app.is_playing);
                }
                IDM_TOGGLE_EPG => rt.app.show_epg = !rt.app.show_epg,
                IDM_TOGGLE_HUD => rt.app.show_hud = !rt.app.show_hud,
                IDM_TOGGLE_MULTIVIEW => rt.app.is_multiview = !rt.app.is_multiview,
                IDM_TOGGLE_FULLSCREEN => rt.app.is_fullscreen = !rt.app.is_fullscreen,
                IDM_CYCLE_DECODE => {
                    let modes = ["auto", "hardware", "software"];
                    let cur = modes
                        .iter()
                        .position(|m| *m == rt.app.decode_mode)
                        .unwrap_or(0);
                    let next_mode = modes[(cur + 1) % modes.len()];
                    rt.app.decode_mode = next_mode.to_string();
                    rt.media.set_decode_mode(next_mode);
                    if let Ok(guard) = rt.app.store.lock() {
                        let _ = guard.set_setting("decode_mode", next_mode);
                    }
                    rt.show_toast(format!(
                        "Video Decode Mode: {} (D3D11VA HW vs Software MFT)",
                        next_mode.to_uppercase()
                    ));
                    rt.restart_current_stream(false);
                }
                IDM_TOGGLE_OFFSCREEN => {
                    rt.app.background_play_offscreen = !rt.app.background_play_offscreen;
                    if let Ok(guard) = rt.app.store.lock() {
                        let _ = guard.set_setting(
                            "background_play_offscreen",
                            if rt.app.background_play_offscreen {
                                "true"
                            } else {
                                "false"
                            },
                        );
                    }
                    sync_menu_checks(hwnd, rt);
                    rt.show_toast(if rt.app.background_play_offscreen {
                        "Off-Screen Play: ON (audio continues when minimized)".to_string()
                    } else {
                        "Off-Screen Play: OFF (pauses when minimized)".to_string()
                    });
                }
                IDM_CYCLE_AUDIO => {
                    let next_idx = (rt.app.hud.audio_track_index + 1) % 8;
                    rt.app.hud.audio_track_index = next_idx;
                    rt.media.select_audio_track(next_idx);
                    rt.show_toast(format!("Requested Audio Track #{}", next_idx + 1));
                }
                IDM_CYCLE_HDR => {
                    let modes = ["auto", "dolby_vision", "hdr10", "hlg", "sdr"];
                    let cur = modes
                        .iter()
                        .position(|m| *m == rt.app.hdr_preference)
                        .unwrap_or(0);
                    let next_mode = modes[(cur + 1) % modes.len()];
                    rt.app.hdr_preference = next_mode.to_string();
                    rt.media.set_hdr_preference(next_mode);
                    if let Ok(guard) = rt.app.store.lock() {
                        let _ = guard.set_setting("hdr_preference", next_mode);
                    }
                    rt.show_toast(format!("HDR Preference: {}", next_mode));
                    rt.restart_current_stream(false);
                }
                IDM_CYCLE_SUBTITLES => cycle_subtitles(rt),
                IDM_CYCLE_SUB_DELAY => {
                    let steps = [0, 250, 500, -500, -250];
                    let pos = steps
                        .iter()
                        .position(|&d| d == rt.app.subtitle_delay_ms)
                        .unwrap_or(0);
                    let next = steps[(pos + 1) % steps.len()];
                    rt.app.subtitle_delay_ms = next;
                    rt.media.set_subtitle_delay_ms(next);
                    if let Ok(guard) = rt.app.store.lock() {
                        let _ = guard.set_setting("subtitle_delay_ms", &next.to_string());
                    }
                    rt.show_toast(format!("Subtitle Timing Offset: {} ms", next));
                }
                IDM_CYCLE_SUB_SCALE => {
                    let scales: [f32; 4] = [0.85, 1.0, 1.25, 1.5];
                    let pos = scales
                        .iter()
                        .position(|&s| (s - rt.app.subtitle_scale).abs() < 0.06)
                        .unwrap_or(1);
                    let next = scales[(pos + 1) % scales.len()];
                    rt.app.subtitle_scale = next;
                    rt.rebuild_subtitle_font();
                    if let Ok(guard) = rt.app.store.lock() {
                        let _ = guard.set_setting("subtitle_scale", &format!("{:.2}", next));
                    }
                    rt.show_toast(format!("Subtitle Font Size: {:.0}%", next * 100.0));
                }
                IDM_CAST_SCAN_AND_CAST => {
                    let ip_mode = IpStackMode::from_code(&rt.app.ip_stack_mode);
                    if rt.app.discovered_cast_devices.is_empty() {
                        rt.app.discovered_cast_devices =
                            rt.app.cast_manager.discover(950, ip_mode);
                        rt.app.cast_cursor = 0;
                    }
                    if rt.app.discovered_cast_devices.is_empty() {
                        rt.show_toast(
                            "No LAN DLNA/AirPlay/Google Cast receivers found (use Cast -> Add Manual)"
                                .to_string(),
                        );
                    } else if let Some(cid) = rt.app.selected_channel_id {
                        if let Some(ch) = rt.app.channels.iter().find(|c| c.id == cid).cloned() {
                            let idx = rt.app.cast_cursor % rt.app.discovered_cast_devices.len();
                            let dev = rt.app.discovered_cast_devices[idx].clone();
                            rt.app.cast_cursor =
                                (rt.app.cast_cursor + 1) % rt.app.discovered_cast_devices.len();
                            let stream_url = rt
                                .app
                                .active_routes
                                .get(rt.app.active_route_idx)
                                .map(|r| r.url.as_str())
                                .unwrap_or(ch.active_url.as_str());
                            match rt.app.cast_manager.cast_stream(
                                &dev.id,
                                stream_url,
                                &ch.name,
                                ch.logo_url.as_deref(),
                            ) {
                                Ok(_) => rt.show_toast(format!(
                                    "Casting '{}' to {} [{}]",
                                    ch.name,
                                    dev.name,
                                    dev.protocol.display_name()
                                )),
                                Err(err) => rt.show_toast(format!("Cast failed: {}", err)),
                            }
                        }
                    } else {
                        rt.show_toast(format!(
                            "Found {} LAN Cast receivers — select a channel first",
                            rt.app.discovered_cast_devices.len()
                        ));
                    }
                }
                IDM_CAST_IMPORT_CLIPBOARD => import_manual_cast_from_clipboard(hwnd, rt),
                IDM_CAST_STOP => {
                    let _ = rt.app.cast_manager.control("stop", None);
                    rt.show_toast("Stopped active remote cast session".to_string());
                }
                IDM_NET_CYCLE_IP_STACK => {
                    let modes = [
                        "auto",
                        "prefer_ipv6",
                        "prefer_ipv4",
                        "ipv4_only",
                        "ipv6_only",
                    ];
                    let pos = modes
                        .iter()
                        .position(|m| *m == rt.app.ip_stack_mode)
                        .unwrap_or(0);
                    let next = modes[(pos + 1) % modes.len()];
                    rt.app.ip_stack_mode = next.to_string();
                    if let Ok(guard) = rt.app.store.lock() {
                        let _ = guard.set_setting("ip_stack_mode", next);
                    }
                    rt.media.set_network_policy(rt.app.network_policy());
                    rt.show_toast(format!("IPv4/IPv6 Stack Mode: {}", next.to_uppercase()));
                    rt.restart_current_stream(true);
                }
                IDM_NET_TOGGLE_SMART_ROUTE => {
                    rt.app.smart_routing_enabled = !rt.app.smart_routing_enabled;
                    if let Ok(guard) = rt.app.store.lock() {
                        let _ = guard.set_setting(
                            "smart_routing_enabled",
                            if rt.app.smart_routing_enabled {
                                "true"
                            } else {
                                "false"
                            },
                        );
                    }
                    rt.media.set_network_policy(rt.app.network_policy());
                    sync_menu_checks(hwnd, rt);
                    rt.show_toast(format!(
                        "Smart Multi-Route Probing: {}",
                        if rt.app.smart_routing_enabled {
                            "ENABLED"
                        } else {
                            "DISABLED"
                        }
                    ));
                }
                IDM_NET_CYCLE_PROXY_MODE => {
                    let modes = ["off", "smart", "all"];
                    let pos = modes
                        .iter()
                        .position(|m| *m == rt.app.proxy_mode)
                        .unwrap_or(0);
                    let next = modes[(pos + 1) % modes.len()];
                    rt.app.proxy_mode = next.to_string();
                    if let Ok(guard) = rt.app.store.lock() {
                        let _ = guard.set_setting("proxy_mode", next);
                    }
                    rt.media.set_network_policy(rt.app.network_policy());
                    rt.show_toast(format!("Proxy Routing Mode: {}", next.to_uppercase()));
                    rt.restart_current_stream(true);
                }
                IDM_NET_IMPORT_PROXY_CLIPBOARD => apply_proxy_from_clipboard(hwnd, rt),
                IDM_MCP_TOGGLE => {
                    rt.app.toggle_mcp_server();
                    if let Some(b) = rt.app.hud.status_banner.clone() {
                        rt.show_toast(b);
                    }
                    sync_menu_checks(hwnd, rt);
                }
                IDM_MCP_ALLOW_LAN => {
                    rt.app.set_mcp_allow_lan(!rt.app.mcp_allow_lan);
                    sync_menu_checks(hwnd, rt);
                }
                _ => {}
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_TIMER => {
            if let Ok(h) = rt.shared_hud.lock() {
                rt.app.hud = h.clone();
                rt.app.active_route_idx = h.active_route_index;
            }
            if let Some((_, ref mut ticks)) = rt.ui_toast {
                if *ticks > 0 {
                    *ticks -= 1;
                }
                if *ticks == 0 {
                    rt.ui_toast = None;
                }
            }
            for eff in rt.app.poll_mcp_effects() {
                match eff {
                    WinMcpEffect::StartRoutes {
                        routes,
                        preferred_idx,
                        smart_probe,
                    } => {
                        rt.media.set_network_policy(rt.app.network_policy());
                        rt.media.start_routes(routes, preferred_idx, smart_probe);
                    }
                    WinMcpEffect::StartStream(route) => {
                        rt.media.set_network_policy(rt.app.network_policy());
                        rt.media.start(route.url, route.user_agent, route.referer);
                    }
                    WinMcpEffect::SetPaused(paused) => {
                        rt.media.set_paused(paused);
                    }
                    WinMcpEffect::StopStream => {
                        rt.media.stop();
                    }
                    WinMcpEffect::SelectAudioTrack(idx) => {
                        rt.media.select_audio_track(idx);
                    }
                    WinMcpEffect::SelectSubtitleTrack(sel) => {
                        rt.media.select_subtitle_track(sel);
                    }
                    WinMcpEffect::SetSubtitleDelayMs(ms) => {
                        rt.media.set_subtitle_delay_ms(ms);
                    }
                    WinMcpEffect::SetHdrPreference(code) => {
                        rt.media.set_hdr_preference(&code);
                    }
                    WinMcpEffect::SetDecodeMode(mode) => {
                        rt.media.set_decode_mode(&mode);
                    }
                    WinMcpEffect::SetNetworkPolicy(pol) => {
                        rt.media.set_network_policy(pol);
                        rt.rebuild_subtitle_font();
                    }
                    WinMcpEffect::ImportM3uUrl { name, url, epg_url } => {
                        import_m3u_url_blocking(rt, &name, &url, epg_url.as_deref());
                    }
                    WinMcpEffect::ImportXtream {
                        name,
                        server_url,
                        username,
                        password,
                    } => {
                        import_xtream_blocking(rt, &name, &server_url, &username, &password);
                    }
                    WinMcpEffect::SyncEpgUrl(url) => {
                        import_m3u_url_blocking(rt, "EPG", &url, None);
                    }
                }
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((w_param >> 16) as i16) as i32;
            if delta < 0 && rt.app.channel_scroll + 1 < rt.app.channels.len() {
                rt.app.channel_scroll =
                    (rt.app.channel_scroll + 3).min(rt.app.channels.len().saturating_sub(1));
            } else if delta > 0 {
                rt.app.channel_scroll = rt.app.channel_scroll.saturating_sub(3);
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let mx = (l_param & 0xFFFF) as i16 as i32;
            let my = ((l_param >> 16) & 0xFFFF) as i16 as i32;

            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let layout = compute_workspace_layout(
                rc.right - rc.left,
                rc.bottom - rc.top,
                rt.app.is_fullscreen,
                rt.app.show_epg,
            );

            if !rt.app.is_fullscreen && rt.add_btn_rect.contains(mx, my) {
                import_from_clipboard(hwnd, rt);
            } else if !rt.app.is_fullscreen && rt.mcp_btn_rect.contains(mx, my) {
                rt.app.toggle_mcp_server();
                if let Some(b) = rt.app.hud.status_banner.clone() {
                    rt.show_toast(b);
                }
                sync_menu_checks(hwnd, rt);
            } else if !rt.app.is_fullscreen && layout.sidebar.contains(mx, my) {
                let rel_y = my - 126;
                if rel_y >= 0 {
                    let row = (rel_y / 30) as usize;
                    match row {
                        0 => rt.app.filter = SidebarFilter::All,
                        1 => rt.app.filter = SidebarFilter::Favorites,
                        _ => {
                            if let Some(g) = rt.app.groups.get(row - 2) {
                                rt.app.filter = SidebarFilter::Group(g.name.clone());
                            }
                        }
                    }
                    rt.app.reload_channels();
                }
            } else if !rt.app.is_fullscreen && layout.channel_list.contains(mx, my) {
                if my < 44 {
                    rt.app.is_searching = true;
                } else {
                    rt.app.is_searching = false;
                    let idx = rt.app.channel_scroll + ((my - 48) / 46).max(0) as usize;
                    if rt.app.select_channel_index(idx).is_some() {
                        rt.media.set_network_policy(rt.app.network_policy());
                        rt.media.start_routes(
                            rt.app.active_routes.clone(),
                            rt.app.active_route_idx,
                            true,
                        );
                    }
                }
            } else {
                rt.app.is_searching = false;
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_CHAR => {
            if rt.app.is_searching {
                let ch = (w_param as u32) as u16;
                if ch == (VK_BACK as u16) {
                    rt.app.search_query.pop();
                    rt.app.reload_channels();
                } else if ch >= 32 {
                    if let Some(c) = char::from_u32(ch as u32) {
                        rt.app.search_query.push(c);
                        rt.app.reload_channels();
                    }
                }
                InvalidateRect(hwnd, ptr::null(), 0);
                return 0;
            }
            DefWindowProcW(hwnd, msg, w_param, l_param)
        }
        WM_KEYDOWN => {
            let ctrl = (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0;
            let shift = (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0;
            if rt.app.is_searching && w_param == VK_ESCAPE {
                rt.app.is_searching = false;
                rt.app.search_query.clear();
                rt.app.reload_channels();
                InvalidateRect(hwnd, ptr::null(), 0);
                return 0;
            }
            if ctrl {
                match w_param as u8 as char {
                    'O' | 'V' => import_from_clipboard(hwnd, rt),
                    'G' => rt.app.show_epg = !rt.app.show_epg,
                    'I' => rt.app.show_hud = !rt.app.show_hud,
                    'M' if shift => {
                        rt.app.toggle_mcp_server();
                        sync_menu_checks(hwnd, rt);
                    }
                    'M' => rt.app.is_multiview = !rt.app.is_multiview,
                    'F' => rt.app.is_searching = true,
                    _ => {}
                }
            } else {
                match w_param {
                    VK_UP => {
                        if rt.app.zap_relative(-1).is_some() {
                            rt.media.set_network_policy(rt.app.network_policy());
                            rt.media.start_routes(
                                rt.app.active_routes.clone(),
                                rt.app.active_route_idx,
                                true,
                            );
                        }
                    }
                    VK_DOWN => {
                        if rt.app.zap_relative(1).is_some() {
                            rt.media.set_network_policy(rt.app.network_policy());
                            rt.media.start_routes(
                                rt.app.active_routes.clone(),
                                rt.app.active_route_idx,
                                true,
                            );
                        }
                    }
                    VK_SPACE => {
                        rt.app.is_playing = !rt.app.is_playing;
                        rt.media.set_paused(!rt.app.is_playing);
                    }
                    VK_F11 | VK_RETURN if w_param == VK_F11 => {
                        rt.app.is_fullscreen = !rt.app.is_fullscreen;
                    }
                    _ if (w_param as u8 as char) == 'F' && !rt.app.is_searching => {
                        rt.app.toggle_selected_favorite();
                    }
                    _ if (w_param as u8 as char) == 'C' && !rt.app.is_searching => {
                        cycle_subtitles(rt);
                    }
                    _ => {}
                }
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);

            let mem_dc = CreateCompatibleDC(hdc);
            let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
            let old_bmp = SelectObject(mem_dc, mem_bmp);
            SetBkMode(mem_dc, TRANSPARENT);

            paint_workspace(mem_dc, rt, w, h);

            BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(mem_bmp);
            DeleteDC(mem_dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_DESTROY => {
            rt.app.set_mcp_enabled(false);
            rt.media.stop();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w_param, l_param),
    }
}

unsafe fn paint_workspace(hdc: HDC, rt: &WinRuntime, w: i32, h: i32) {
    let layout = compute_workspace_layout(w, h, rt.app.is_fullscreen, rt.app.show_epg);

    fill_solid(hdc, RectI32 { x: 0, y: 0, w, h }, rgb(9, 11, 17));

    if !rt.app.is_fullscreen {
        // 1. Sidebar
        fill_solid(hdc, layout.sidebar, rgb(14, 18, 28));
        draw_text_line(
            hdc,
            rt.font_title,
            "Ferrite",
            RectI32 {
                x: 16,
                y: 12,
                w: 180,
                h: 30,
            },
            rgb(248, 250, 252),
        );

        fill_solid(hdc, rt.add_btn_rect, rgb(37, 99, 235));
        draw_text_line(
            hdc,
            rt.font_bold,
            "  + Import Clipboard (Ctrl+O)",
            rt.add_btn_rect,
            rgb(255, 255, 255),
        );

        let mcp_bg = if rt.app.mcp_enabled {
            rgb(22, 101, 52)
        } else {
            rgb(30, 41, 59)
        };
        let mcp_fg = if rt.app.mcp_enabled {
            rgb(187, 247, 208)
        } else {
            rgb(148, 163, 184)
        };
        let mcp_lbl = if rt.app.mcp_enabled {
            format!("  ● MCP ON (:{} /mcp)", rt.app.mcp_port)
        } else {
            "  ○ MCP Server: OFF".to_string()
        };
        fill_solid(hdc, rt.mcp_btn_rect, mcp_bg);
        draw_text_line(hdc, rt.font_mono, &mcp_lbl, rt.mcp_btn_rect, mcp_fg);

        let mut sy = 126;
        if rt.app.filter == SidebarFilter::All {
            fill_solid(
                hdc,
                RectI32 {
                    x: 8,
                    y: sy,
                    w: layout.sidebar.w - 16,
                    h: 28,
                },
                rgb(30, 41, 59),
            );
        }
        draw_text_line(
            hdc,
            rt.font_bold,
            "All Channels",
            RectI32 {
                x: 16,
                y: sy,
                w: 180,
                h: 28,
            },
            rgb(226, 232, 240),
        );
        sy += 30;

        if rt.app.filter == SidebarFilter::Favorites {
            fill_solid(
                hdc,
                RectI32 {
                    x: 8,
                    y: sy,
                    w: layout.sidebar.w - 16,
                    h: 28,
                },
                rgb(30, 41, 59),
            );
        }
        draw_text_line(
            hdc,
            rt.font_bold,
            "★ Favorites",
            RectI32 {
                x: 16,
                y: sy,
                w: 180,
                h: 28,
            },
            rgb(250, 204, 21),
        );
        sy += 34;

        for grp in &rt.app.groups {
            if sy + 28 > h {
                break;
            }
            if rt.app.filter == SidebarFilter::Group(grp.name.clone()) {
                fill_solid(
                    hdc,
                    RectI32 {
                        x: 8,
                        y: sy,
                        w: layout.sidebar.w - 16,
                        h: 28,
                    },
                    rgb(30, 41, 59),
                );
            }
            let label = format!("{} ({})", grp.name, grp.channel_count);
            draw_text_line(
                hdc,
                rt.font_body,
                &label,
                RectI32 {
                    x: 16,
                    y: sy,
                    w: 180,
                    h: 28,
                },
                rgb(148, 163, 184),
            );
            sy += 30;
        }

        // 2. FTS5 Channel List Column
        fill_solid(hdc, layout.channel_list, rgb(18, 23, 35));
        let search_rect = RectI32 {
            x: layout.channel_list.x + 10,
            y: 8,
            w: layout.channel_list.w - 20,
            h: 30,
        };
        fill_solid(
            hdc,
            search_rect,
            if rt.app.is_searching {
                rgb(30, 58, 138)
            } else {
                rgb(28, 35, 52)
            },
        );
        let search_text = if rt.app.search_query.is_empty() {
            "  Search channels & groups (Ctrl+F)…"
        } else {
            &rt.app.search_query
        };
        draw_text_line(
            hdc,
            rt.font_body,
            search_text,
            RectI32 {
                x: search_rect.x + 8,
                y: search_rect.y,
                w: search_rect.w - 16,
                h: search_rect.h,
            },
            rgb(203, 213, 225),
        );

        let now_ts = WinAppState::unix_now();
        let mut cy = 48;
        for ch in rt.app.channels.iter().skip(rt.app.channel_scroll) {
            if cy + 44 > h {
                break;
            }
            let is_cur = rt.app.selected_channel_id == Some(ch.id);
            if is_cur {
                fill_solid(
                    hdc,
                    RectI32 {
                        x: layout.channel_list.x + 6,
                        y: cy,
                        w: layout.channel_list.w - 12,
                        h: 42,
                    },
                    rgb(29, 78, 216),
                );
            }
            let title = format!(
                "{}{}{}",
                ch.name,
                if ch.is_favorite { " ★" } else { "" },
                if ch.has_catchup { " ↺" } else { "" }
            );
            draw_text_line(
                hdc,
                rt.font_bold,
                &title,
                RectI32 {
                    x: layout.channel_list.x + 14,
                    y: cy + 2,
                    w: layout.channel_list.w - 28,
                    h: 20,
                },
                rgb(248, 250, 252),
            );

            let sub = if let Some(np) = rt.app.now_playing.get(&ch.id) {
                let pct = np.progress(now_ts);
                let bar_w = ((layout.channel_list.w - 28) as f64 * pct) as i32;
                fill_solid(
                    hdc,
                    RectI32 {
                        x: layout.channel_list.x + 14,
                        y: cy + 38,
                        w: bar_w.max(2),
                        h: 2,
                    },
                    rgb(56, 189, 248),
                );
                np.title.as_str()
            } else {
                ch.group_name.as_str()
            };
            draw_text_line(
                hdc,
                rt.font_body,
                sub,
                RectI32 {
                    x: layout.channel_list.x + 14,
                    y: cy + 20,
                    w: layout.channel_list.w - 28,
                    h: 17,
                },
                rgb(148, 163, 184),
            );
            cy += 46;
        }
    }

    // 3. Video Stage
    fill_solid(hdc, layout.video_stage, rgb(4, 6, 10));
    if rt.app.selected_channel_id.is_none() {
        draw_text_line(
            hdc,
            rt.font_title,
            "Copy an M3U URL or Xtream URI and press Ctrl+O to watch",
            RectI32 {
                x: layout.video_stage.x + 32,
                y: layout.video_stage.y + layout.video_stage.h / 2 - 16,
                w: layout.video_stage.w - 64,
                h: 32,
            },
            rgb(148, 163, 184),
        );
    }

    // 3a. Live Subtitle Caption Box (CEA-608 / DVB Teletext / WebVTT / SRT)
    if rt.app.subtitles_enabled
        && !rt.app.hud.active_subtitle.is_empty()
        && rt.app.hud.engine_label != "IDLE"
    {
        let sub_lines: Vec<&str> = rt
            .app
            .hud
            .active_subtitle
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if !sub_lines.is_empty() {
            let line_h = (26.0 * rt.app.subtitle_scale.clamp(0.6, 2.2)).round() as i32;
            let box_h = (sub_lines.len() as i32) * line_h + 14;
            let max_chars = sub_lines.iter().map(|l| l.chars().count()).max().unwrap_or(10);
            let char_px = (10.5 * rt.app.subtitle_scale.clamp(0.6, 2.2)).round() as i32;
            let box_w = ((max_chars as i32) * char_px + 44)
                .clamp(180, (layout.video_stage.w - 48).max(180));
            let box_x = layout.video_stage.x + (layout.video_stage.w - box_w) / 2;
            let box_y =
                (layout.video_stage.y + layout.video_stage.h - box_h - 24).max(layout.video_stage.y + 12);

            fill_solid(
                hdc,
                RectI32 {
                    x: box_x,
                    y: box_y,
                    w: box_w,
                    h: box_h,
                },
                rgb(10, 14, 23),
            );
            for (idx, line) in sub_lines.iter().enumerate() {
                draw_text_aligned(
                    hdc,
                    rt.font_subtitle,
                    line,
                    RectI32 {
                        x: box_x + 12,
                        y: box_y + 7 + (idx as i32) * line_h,
                        w: box_w - 24,
                        h: line_h,
                    },
                    rgb(255, 255, 255),
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }
    }

    // 3b. Action / Network / Cast Toast Banner
    let banner_msg = rt
        .ui_toast
        .as_ref()
        .map(|(m, _)| m.as_str())
        .or(rt.app.hud.status_banner.as_deref());
    if let Some(msg) = banner_msg {
        let bw = (layout.video_stage.w - 360).clamp(240, 520);
        let br = RectI32 {
            x: layout.video_stage.x + 14,
            y: layout.video_stage.y + 14,
            w: bw,
            h: 30,
        };
        fill_solid(hdc, br, rgb(23, 37, 84));
        draw_text_line(
            hdc,
            rt.font_bold,
            msg,
            RectI32 {
                x: br.x + 12,
                y: br.y,
                w: br.w - 24,
                h: br.h,
            },
            rgb(224, 242, 254),
        );
    }

    // 4. Control Bar
    fill_solid(hdc, layout.control_bar, rgb(15, 23, 42));
    let cur_name = rt
        .app
        .selected_channel_id
        .and_then(|cid| rt.app.channels.iter().find(|c| c.id == cid))
        .map(|c| c.name.as_str())
        .unwrap_or("No Channel Selected");
    let ctrl_line = format!(
        "{}  {}   ·   ↑/↓ Zap   Space Play   C Subtitles   F Fav   Playback/Cast/Network Menus   F11 Fullscreen",
        if rt.app.is_playing { "❚❚" } else { "▶" },
        cur_name
    );
    draw_text_line(
        hdc,
        rt.font_body,
        &ctrl_line,
        RectI32 {
            x: layout.control_bar.x + 16,
            y: layout.control_bar.y,
            w: layout.control_bar.w - 32,
            h: layout.control_bar.h,
        },
        rgb(226, 232, 240),
    );

    // 5. EPG & Catch-up Panel
    if let Some(epg_r) = layout.epg_panel {
        fill_solid(hdc, epg_r, rgb(14, 18, 28));
        draw_text_line(
            hdc,
            rt.font_bold,
            "Programme Guide & Catch-up",
            RectI32 {
                x: epg_r.x + 14,
                y: 12,
                w: epg_r.w - 28,
                h: 24,
            },
            rgb(248, 250, 252),
        );
        let mut ey = 48;
        for p in &rt.app.schedule {
            if ey + 36 > h {
                break;
            }
            let badge = if p.is_live {
                "[LIVE] "
            } else if p.catchup_url.is_some() {
                "[↺] "
            } else {
                ""
            };
            draw_text_line(
                hdc,
                rt.font_body,
                &format!("{}{}", badge, p.title),
                RectI32 {
                    x: epg_r.x + 14,
                    y: ey,
                    w: epg_r.w - 28,
                    h: 24,
                },
                if p.is_live {
                    rgb(56, 189, 248)
                } else {
                    rgb(203, 213, 225)
                },
            );
            ey += 28;
        }
    }

    // 6. Diagnostics HUD
    if rt.app.show_hud && rt.app.hud.engine_label != "IDLE" {
        fill_solid(hdc, layout.hud_box, rgb(17, 24, 39));
        let zap = rt
            .app
            .hud
            .startup_ms
            .map(|ms| format!(" · Zap {}ms", ms))
            .unwrap_or_default();
        let dec = if rt.app.hud.decode_badge.is_empty() {
            String::new()
        } else {
            format!(" [{}]", rt.app.hud.decode_badge)
        };
        let net_line = if rt.app.hud.network_badge.is_empty() {
            format!(
                "NET   : {} · {}",
                rt.app.ip_stack_mode.to_uppercase(),
                rt.app.proxy_mode.to_uppercase()
            )
        } else {
            format!("NET   : {}", rt.app.hud.network_badge)
        };
        let lines = [
            format!("{}{}{}", rt.app.hud.engine_label, dec, zap),
            format!("VIDEO : {}", rt.app.hud.video_summary),
            format!("AUDIO : {}", rt.app.hud.audio_summary),
            format!(
                "CLOCK : {:.2}x PI · Buf {:.0} ms",
                rt.app.hud.rate, rt.app.hud.buffered_ms
            ),
            format!(
                "STREAM: {:.2} Mbps · {} TS · {} CC",
                rt.app.hud.bitrate_mbps, rt.app.hud.ts_packets, rt.app.hud.cc_errors
            ),
            net_line,
        ];
        for (i, line) in lines.iter().enumerate() {
            draw_text_line(
                hdc,
                rt.font_mono,
                line,
                RectI32 {
                    x: layout.hud_box.x + 10,
                    y: layout.hud_box.y + 6 + (i as i32) * 20,
                    w: layout.hud_box.w - 20,
                    h: 20,
                },
                if i == 0 {
                    rgb(74, 222, 128)
                } else {
                    rgb(226, 232, 240)
                },
            );
        }
    }
}
