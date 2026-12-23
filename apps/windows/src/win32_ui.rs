// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Native WinUI 3 / Fluent 2 Desktop GUI (`user32.dll`, `gdi32.dll`, `dwmapi.dll`, `comdlg32.dll`)
// for Ferrite on Windows 10/11 x86_64 & ARM64.
// Implements DWM Mica backdrop, rounded window corners, NavigationView accent indicators,
// resizable sidebar & pane splitters, dedicated Video VOD tab with timeline scrubber/speed/M3U8
// resolution selector, clamped responsive Settings cards, minimum window size (960x600),
// explicit Full Screen / Exit Full Screen buttons, M3U8 filters, Library item deletion,
// and compact line-wrapping local playback Statistics (Incoming Codec + Playback Format).

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex};

use ferrite_core::{
    build_xtream_api_urls, scan_local_directory, scan_share_into_store, CastProtocol, IpStackMode,
    SystemMetricsSampler,
};

use crate::state::{
    compute_compact_stats_size, compute_workspace_layout_for_mode, format_duration_mmss,
    format_hls_height_label, theme_palette, RectI32, SidebarFilter, WinAppState, WinMcpEffect,
    WinPlaybackHud, WinThemePalette, WorkspaceLayout, WorkspaceMode, MIN_WINDOW_HEIGHT,
    MIN_WINDOW_WIDTH,
};
use crate::win32_media::{WinHybridMediaController, WinSubtitleAppearance};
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
type HMONITOR = *mut c_void;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type UINT = u32;
type DWORD = u32;
type BOOL = i32;

const WS_OVERLAPPEDWINDOW: DWORD = 0x00CF_0000;
const WS_POPUP: DWORD = 0x8000_0000;
const WS_CLIPCHILDREN: DWORD = 0x0200_0000;
const WS_CHILD: DWORD = 0x4000_0000;
const WS_DISABLED: DWORD = 0x0800_0000;
const WS_VISIBLE: DWORD = 0x1000_0000;
const CW_USEDEFAULT: i32 = -2147483648i32;
const GWL_STYLE: i32 = -16;
const MONITOR_DEFAULTTONEAREST: DWORD = 2;

const HWND_TOP: HWND = 0 as HWND;
const HWND_TOPMOST: HWND = -1isize as HWND;
const HWND_NOTOPMOST: HWND = -2isize as HWND;
const SWP_FRAMECHANGED: UINT = 0x0020;
const SWP_SHOWWINDOW: UINT = 0x0040;
const SWP_NOOWNERZORDER: UINT = 0x0200;

const WM_CREATE: UINT = 0x0001;
const WM_DESTROY: UINT = 0x0002;
const WM_SIZE: UINT = 0x0005;
const WM_PAINT: UINT = 0x000F;
const WM_ERASEBKGND: UINT = 0x0014;
const WM_SETCURSOR: UINT = 0x0020;
const WM_GETMINMAXINFO: UINT = 0x0024;
const WM_NCLBUTTONDOWN: UINT = 0x00A1;
const WM_KEYDOWN: UINT = 0x0100;
const WM_CHAR: UINT = 0x0102;
const WM_COMMAND: UINT = 0x0111;
const WM_TIMER: UINT = 0x0113;
const WM_MOUSEMOVE: UINT = 0x0200;
const WM_LBUTTONDOWN: UINT = 0x0201;
const WM_LBUTTONUP: UINT = 0x0202;
const WM_RBUTTONDOWN: UINT = 0x0204;
const WM_MOUSEWHEEL: UINT = 0x020A;
const SIZE_MINIMIZED: WPARAM = 1;
const HTCLIENT: usize = 1;
const HTCAPTION: WPARAM = 2;

const MF_STRING: UINT = 0x0000;
const MF_CHECKED: UINT = 0x0008;
const MF_UNCHECKED: UINT = 0x0000;
const MF_POPUP: UINT = 0x0010;
const MF_BYCOMMAND: UINT = 0x0000;

const IDM_OPEN_FILE_DIALOG: usize = 1000;
const IDM_IMPORT_CLIPBOARD: usize = 1001;
const IDM_BACKUP_EXPORT: usize = 1002;
const IDM_BACKUP_RESTORE: usize = 1003;

const IDM_PLAY_PAUSE: usize = 2001;
const IDM_TOGGLE_EPG: usize = 2002;
const IDM_TOGGLE_HUD: usize = 2003;
const IDM_TOGGLE_MULTIVIEW: usize = 2004;
const IDM_ENTER_FULLSCREEN: usize = 2005;
const IDM_CYCLE_AUDIO: usize = 2006;
const IDM_CYCLE_HDR: usize = 2007;
const IDM_CYCLE_DECODE: usize = 2008;
const IDM_TOGGLE_OFFSCREEN: usize = 2009;
const IDM_CYCLE_SUBTITLES: usize = 2010;
const IDM_CYCLE_SUB_DELAY: usize = 2011;
const IDM_CYCLE_SUB_SCALE: usize = 2012;
const IDM_TOGGLE_PIP: usize = 2013;
const IDM_CYCLE_ENGINE: usize = 2014;
const IDM_CYCLE_THEME: usize = 2015;
const IDM_EXIT_FULLSCREEN: usize = 2016;
const IDM_CYCLE_HLS_RESOLUTION: usize = 2017;
const IDM_CYCLE_SPEED: usize = 2018;

const IDM_MCP_TOGGLE: usize = 3001;
const IDM_MCP_ALLOW_LAN: usize = 3002;
const IDM_MCP_AUTH_TOGGLE: usize = 3003;
const IDM_MCP_ROTATE_TOKEN: usize = 3004;

const IDM_CAST_SCAN_AND_CAST: usize = 4001;
const IDM_CAST_IMPORT_CLIPBOARD: usize = 4002;
const IDM_CAST_STOP: usize = 4003;

const IDM_NET_CYCLE_IP_STACK: usize = 5001;
const IDM_NET_TOGGLE_SMART_ROUTE: usize = 5002;
const IDM_NET_CYCLE_PROXY_MODE: usize = 5003;
const IDM_NET_IMPORT_PROXY_CLIPBOARD: usize = 5004;

const IDM_MODE_LIBRARY: usize = 6001;
const IDM_MODE_LIVETV: usize = 6002;
const IDM_MODE_GUIDE: usize = 6003;
const IDM_MODE_SHARES: usize = 6004;
const IDM_MODE_PLUGINS: usize = 6005;
const IDM_MODE_SETTINGS: usize = 6006;
const IDM_MODE_VIDEO: usize = 6007;

const VK_BACK: WPARAM = 0x08;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_ESCAPE: WPARAM = 0x1B;
const VK_SPACE: WPARAM = 0x20;
const VK_LEFT: WPARAM = 0x25;
const VK_UP: WPARAM = 0x26;
const VK_RIGHT: WPARAM = 0x27;
const VK_DOWN: WPARAM = 0x28;
const VK_DELETE: WPARAM = 0x2E;
const VK_F11: WPARAM = 0x7A;

const IDC_ARROW: *const u16 = 32512 as *const u16;
const IDC_SIZEWE: *const u16 = 32644 as *const u16;
const TRANSPARENT: i32 = 1;
const PS_SOLID: i32 = 0;
const NULL_PEN: i32 = 8;
const DT_CENTER: UINT = 0x0001;
const DT_RIGHT: UINT = 0x0002;
const DT_VCENTER: UINT = 0x0004;
const DT_SINGLELINE: UINT = 0x0020;
const DT_NOPREFIX: UINT = 0x0800;
const DT_END_ELLIPSIS: UINT = 0x8000;
const CLEARTYPE_QUALITY: DWORD = 5;
const FW_REGULAR: i32 = 400;
const FW_SEMIBOLD: i32 = 600;
const FW_BOLD: i32 = 700;
const CF_UNICODETEXT: UINT = 13;

// Windows 11 DWM Fluent 2 / WinUI 3 backdrop & corner attributes
const DWMWA_USE_IMMERSIVE_DARK_MODE: DWORD = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: DWORD = 33;
const DWMWA_SYSTEMBACKDROP_TYPE: DWORD = 38;
const DWMWCP_ROUND: DWORD = 2;
const DWMSBT_MAINWINDOW: DWORD = 2; // Mica backdrop

const OFN_PATHMUSTEXIST: DWORD = 0x0000_0800;
const OFN_FILEMUSTEXIST: DWORD = 0x0000_1000;
const OFN_NOCHANGEDIR: DWORD = 0x0000_0008;
const OFN_EXPLORER: DWORD = 0x0008_0000;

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
#[derive(Clone, Copy, Default)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MINMAXINFO {
    pt_reserved: POINT,
    pt_max_size: POINT,
    pt_max_position: POINT,
    pt_min_track_size: POINT,
    pt_max_track_size: POINT,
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

#[repr(C)]
struct OPENFILENAMEW {
    l_struct_size: DWORD,
    hwnd_owner: HWND,
    h_instance: HINSTANCE,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: DWORD,
    n_filter_index: DWORD,
    lpstr_file: *mut u16,
    n_max_file: DWORD,
    lpstr_file_title: *mut u16,
    n_max_file_title: DWORD,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: DWORD,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: LPARAM,
    lpfn_hook: *const c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut c_void,
    dw_reserved: DWORD,
    flags_ex: DWORD,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> HINSTANCE;
    fn GlobalLock(h_mem: *mut c_void) -> *const u16;
    fn GlobalUnlock(h_mem: *mut c_void) -> BOOL;
    fn GlobalSize(h_mem: *mut c_void) -> usize;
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

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(lpofn: *mut OPENFILENAMEW) -> BOOL;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MONITORINFO {
    cb_size: DWORD,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: DWORD,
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
    fn GetMessageW(
        lp_msg: *mut MSG,
        h_wnd: HWND,
        w_msg_filter_min: UINT,
        w_msg_filter_max: UINT,
    ) -> BOOL;
    fn TranslateMessage(lp_msg: *const MSG) -> BOOL;
    fn DispatchMessageW(lp_msg: *const MSG) -> LRESULT;
    fn PostQuitMessage(n_exit_code: i32);
    fn BeginPaint(h_wnd: HWND, lp_paint: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(h_wnd: HWND, lp_paint: *const PAINTSTRUCT) -> BOOL;
    fn GetClientRect(h_wnd: HWND, lp_rect: *mut RECT) -> BOOL;
    fn GetWindowRect(h_wnd: HWND, lp_rect: *mut RECT) -> BOOL;
    fn GetWindowLongW(h_wnd: HWND, n_index: i32) -> i32;
    fn SetWindowLongW(h_wnd: HWND, n_index: i32, dw_new_long: i32) -> i32;
    fn MonitorFromWindow(h_wnd: HWND, dw_flags: DWORD) -> HMONITOR;
    fn GetMonitorInfoW(h_monitor: HMONITOR, lpmi: *mut MONITORINFO) -> BOOL;
    fn InvalidateRect(h_wnd: HWND, lp_rect: *const RECT, b_erase: BOOL) -> BOOL;
    fn FillRect(h_dc: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
    fn DrawTextW(
        h_dc: HDC,
        lpch_text: *const u16,
        cch_text: i32,
        lprc: *mut RECT,
        format: UINT,
    ) -> i32;
    fn LoadCursorW(h_instance: HINSTANCE, lp_cursor_name: *const u16) -> HCURSOR;
    fn SetCursor(h_cursor: HCURSOR) -> HCURSOR;
    fn SetCapture(h_wnd: HWND) -> HWND;
    fn ReleaseCapture() -> BOOL;
    fn SendMessageW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
    fn LoadIconW(h_instance: HINSTANCE, lp_icon_name: *const u16) -> HICON;
    fn SetTimer(
        h_wnd: HWND,
        n_id_event: usize,
        u_elapse: UINT,
        lp_timer_func: *const c_void,
    ) -> usize;
    fn KillTimer(h_wnd: HWND, u_id_event: usize) -> BOOL;
    fn GetKeyState(n_virt_key: i32) -> i16;
    fn OpenClipboard(h_wnd_new_owner: HWND) -> BOOL;
    fn CloseClipboard() -> BOOL;
    fn GetClipboardData(u_format: UINT) -> *mut c_void;
    fn CreateMenu() -> HMENU;
    fn CreatePopupMenu() -> HMENU;
    fn DestroyMenu(h_menu: HMENU) -> BOOL;
    fn AppendMenuW(
        h_menu: HMENU,
        u_flags: UINT,
        u_id_new_item: usize,
        lp_new_item: *const u16,
    ) -> BOOL;
    fn SetMenu(h_wnd: HWND, h_menu: HMENU) -> BOOL;
    fn CheckMenuItem(h_menu: HMENU, u_id_check_item: UINT, u_check: UINT) -> DWORD;
    fn DrawMenuBar(h_wnd: HWND) -> BOOL;
    fn SetWindowPos(
        h_wnd: HWND,
        h_wnd_insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        u_flags: UINT,
    ) -> BOOL;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: HDC) -> HDC;
    fn CreateCompatibleBitmap(hdc: HDC, cx: i32, cy: i32) -> HBITMAP;
    fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
    fn DeleteObject(ho: HGDIOBJ) -> BOOL;
    fn DeleteDC(hdc: HDC) -> BOOL;
    fn GetStockObject(i: i32) -> HGDIOBJ;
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
    fn CreatePen(i_style: i32, c_width: i32, color: DWORD) -> HGDIOBJ;
    fn RoundRect(
        hdc: HDC,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> BOOL;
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

const TABS: [(WorkspaceMode, &str); 7] = [
    (WorkspaceMode::LiveTv, "Live TV"),
    (WorkspaceMode::Video, "Video"),
    (WorkspaceMode::Library, "Library"),
    (WorkspaceMode::TvGuide, "TV Guide"),
    (WorkspaceMode::Shares, "Shares"),
    (WorkspaceMode::Plugins, "Plugins"),
    (WorkspaceMode::Settings, "Settings"),
];

const LIVETV_STREAM_CHIPS: [(&str, &str); 5] = [
    ("all", "All"),
    ("m3u8", "M3U8"),
    ("ts", "TS"),
    ("udp", "UDP"),
    ("catchup", "Catch-up"),
];

const LIBRARY_FILTER_CHIPS: [(&str, &str); 4] = [
    ("all", "All"),
    ("m3u8", "M3U8"),
    ("video", "Video"),
    ("favorites", "★ Fav"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragTarget {
    None,
    SidebarSplitter,
    ListSplitter,
    VodScrubber,
}

#[inline]
const fn rgb(r: u8, g: u8, b: u8) -> DWORD {
    (r as DWORD) | ((g as DWORD) << 8) | ((b as DWORD) << 16)
}

fn parse_hex_colorref(raw: &str) -> DWORD {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&hex[0..2], 16),
            u8::from_str_radix(&hex[2..4], 16),
            u8::from_str_radix(&hex[4..6], 16),
        ) {
            return rgb(r, g, b);
        }
    }
    rgb(255, 255, 255)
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

unsafe fn fill_round_rect(
    hdc: HDC,
    r: RectI32,
    radius: i32,
    fill_color: DWORD,
    border_color: Option<DWORD>,
) {
    if r.w <= 0 || r.h <= 0 {
        return;
    }
    let brush = CreateSolidBrush(fill_color);
    let (pen, custom_pen) = match border_color {
        Some(bc) => (CreatePen(PS_SOLID, 1, bc), true),
        None => (GetStockObject(NULL_PEN), false),
    };
    let old_br = SelectObject(hdc, brush);
    let old_pen = SelectObject(hdc, pen);
    let diam = (radius * 2).clamp(2, r.h.min(r.w));
    RoundRect(hdc, r.x, r.y, r.x + r.w, r.y + r.h, diam, diam);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(brush);
    if custom_pen {
        DeleteObject(pen);
    }
}

unsafe fn draw_fluent_toggle_switch(hdc: HDC, r: RectI32, is_on: bool, pal: &WinThemePalette) {
    let sw_w = 40.min(r.w);
    let sw_h = 20.min(r.h);
    let sx = r.x + r.w - sw_w;
    let sy = r.y + (r.h - sw_h) / 2;
    let track = RectI32 {
        x: sx,
        y: sy,
        w: sw_w,
        h: sw_h,
    };
    if is_on {
        fill_round_rect(hdc, track, 10, pal.accent, None);
        let knob = RectI32 {
            x: sx + sw_w - 17,
            y: sy + 3,
            w: 14,
            h: 14,
        };
        fill_round_rect(hdc, knob, 7, rgb(255, 255, 255), None);
    } else {
        fill_round_rect(hdc, track, 10, pal.list_bg, Some(pal.text_secondary));
        let knob = RectI32 {
            x: sx + 3,
            y: sy + 3,
            w: 14,
            h: 14,
        };
        fill_round_rect(hdc, knob, 7, pal.text_secondary, None);
    }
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

#[derive(Clone, Copy, Default)]
struct ControlBarButtons {
    scrubber: RectI32,
    time_label: RectI32,
    play: RectI32,
    stop: RectI32,
    skip_back: RectI32,
    skip_fwd: RectI32,
    prev: RectI32,
    next: RectI32,
    speed: RectI32,
    resolution: RectI32,
    audio: RectI32,
    cc: RectI32,
    hud: RectI32,
    pip: RectI32,
    fullscreen: RectI32,
}

fn compute_control_bar_buttons(bar: RectI32, is_vod: bool) -> ControlBarButtons {
    let compact = bar.w < 620;
    let pad = if compact { 8 } else { 14 };
    let gap = if compact { 4 } else { 6 };

    if is_vod {
        let top_y = bar.y + 10;
        let time_w = if compact { 96 } else { 126 };
        let scrubber_w = (bar.w - pad * 2 - time_w - 10).max(80);
        let scrubber = RectI32 {
            x: bar.x + pad,
            y: top_y,
            w: scrubber_w,
            h: 22,
        };
        let time_label = RectI32 {
            x: scrubber.x + scrubber.w + 8,
            y: top_y,
            w: time_w,
            h: 22,
        };

        let bh = 30;
        let by = (bar.y + bar.h - bh - 10).max(bar.y + 36);
        let play_w = if compact { 34 } else { 40 };
        let stop_w = if compact { 30 } else { 34 };
        let skip_w = if compact { 38 } else { 46 };
        let speed_w = if compact { 44 } else { 54 };

        let play = RectI32 {
            x: bar.x + pad,
            y: by,
            w: play_w,
            h: bh,
        };
        let stop = RectI32 {
            x: play.x + play.w + gap,
            y: by,
            w: stop_w,
            h: bh,
        };
        let skip_back = RectI32 {
            x: stop.x + stop.w + gap,
            y: by,
            w: skip_w,
            h: bh,
        };
        let skip_fwd = RectI32 {
            x: skip_back.x + skip_back.w + gap,
            y: by,
            w: skip_w,
            h: bh,
        };
        let speed = RectI32 {
            x: skip_fwd.x + skip_fwd.w + gap,
            y: by,
            w: speed_w,
            h: bh,
        };

        let fs_w = if compact { 82 } else { 112 };
        let pip_w = if compact { 34 } else { 42 };
        let hud_w = if compact { 42 } else { 52 };
        let cc_w = if compact { 32 } else { 40 };
        let aud_w = if compact { 0 } else { 46 };
        let res_w = if compact { 58 } else { 78 };
        let right = bar.x + bar.w - pad;
        let fullscreen = RectI32 {
            x: right - fs_w,
            y: by,
            w: fs_w,
            h: bh,
        };
        let pip = RectI32 {
            x: fullscreen.x - gap - pip_w,
            y: by,
            w: pip_w,
            h: bh,
        };
        let hud = RectI32 {
            x: pip.x - gap - hud_w,
            y: by,
            w: hud_w,
            h: bh,
        };
        let cc = RectI32 {
            x: hud.x - gap - cc_w,
            y: by,
            w: cc_w,
            h: bh,
        };
        let audio = if aud_w > 0 {
            RectI32 {
                x: cc.x - gap - aud_w,
                y: by,
                w: aud_w,
                h: bh,
            }
        } else {
            RectI32::default()
        };
        let anchor_left_of_right = if audio.w > 0 { audio.x } else { cc.x };
        let resolution = RectI32 {
            x: anchor_left_of_right - gap - res_w,
            y: by,
            w: res_w,
            h: bh,
        };

        ControlBarButtons {
            scrubber,
            time_label,
            play,
            stop,
            skip_back,
            skip_fwd,
            prev: RectI32::default(),
            next: RectI32::default(),
            speed,
            resolution,
            audio,
            cc,
            hud,
            pip,
            fullscreen,
        }
    } else {
        let bh = (bar.h - 16).clamp(26, 32);
        let by = bar.y + (bar.h - bh) / 2;
        let ultra = bar.w < 340;

        let play_w = if compact { 32 } else { 40 };
        let nav_w = if ultra { 0 } else if compact { 28 } else { 34 };
        let play = RectI32 {
            x: bar.x + pad,
            y: by,
            w: play_w,
            h: bh,
        };
        let prev = if nav_w > 0 {
            RectI32 {
                x: play.x + play.w + gap,
                y: by,
                w: nav_w,
                h: bh,
            }
        } else {
            RectI32::default()
        };
        let next = if nav_w > 0 {
            RectI32 {
                x: prev.x + prev.w + gap,
                y: by,
                w: nav_w,
                h: bh,
            }
        } else {
            RectI32::default()
        };

        let fs_w = if compact { 78 } else { 110 };
        let pip_w = if compact { 34 } else { 42 };
        let hud_w = if compact { 40 } else { 52 };
        let cc_w = if compact { 32 } else { 40 };
        let res_w = if ultra { 0 } else if compact { 56 } else { 76 };
        let right = bar.x + bar.w - pad;
        let fullscreen = RectI32 {
            x: right - fs_w,
            y: by,
            w: fs_w,
            h: bh,
        };
        let pip = RectI32 {
            x: fullscreen.x - gap - pip_w,
            y: by,
            w: pip_w,
            h: bh,
        };
        let hud = RectI32 {
            x: pip.x - gap - hud_w,
            y: by,
            w: hud_w,
            h: bh,
        };
        let cc = RectI32 {
            x: hud.x - gap - cc_w,
            y: by,
            w: cc_w,
            h: bh,
        };
        let resolution = if res_w > 0 {
            RectI32 {
                x: cc.x - gap - res_w,
                y: by,
                w: res_w,
                h: bh,
            }
        } else {
            RectI32::default()
        };

        ControlBarButtons {
            play,
            prev,
            next,
            resolution,
            cc,
            hud,
            pip,
            fullscreen,
            ..Default::default()
        }
    }
}

struct HeaderActionRects {
    open_file: RectI32,
    clipboard: RectI32,
    pip: RectI32,
}

fn compute_header_actions(tab_bar: RectI32) -> HeaderActionRects {
    let pip = RectI32 {
        x: tab_bar.w - 64,
        y: 6,
        w: 54,
        h: 28,
    };
    let clipboard = RectI32 {
        x: pip.x - 94,
        y: 6,
        w: 88,
        h: 28,
    };
    let open_file = RectI32 {
        x: clipboard.x - 96,
        y: 6,
        w: 90,
        h: 28,
    };
    HeaderActionRects {
        open_file,
        clipboard,
        pip,
    }
}

struct WinRuntime {
    video_window: HWND,
    video_rect: Option<RectI32>,
    saved_window_rect: Option<RECT>,
    saved_pip_rect: Option<RECT>,
    saved_window_style: DWORD,
    sys_sampler: SystemMetricsSampler,
    app: WinAppState,
    shared_hud: Arc<Mutex<WinPlaybackHud>>,
    media: WinHybridMediaController,
    menu_bar: HMENU,
    cursor_arrow: HCURSOR,
    cursor_sizewe: HCURSOR,
    font_title: HFONT,
    font_subtitle: HFONT,
    font_section: HFONT,
    font_body: HFONT,
    font_bold: HFONT,
    font_caption: HFONT,
    font_mono: HFONT,
    hover_pt: POINT,
    drag_target: DragTarget,
    last_pointer_activity: std::time::Instant,
    hud_auto_hidden: bool,
    settings_card_rects: Vec<(usize, RectI32)>,
    ui_toast: Option<(String, u8)>,
}

impl WinRuntime {
    fn show_toast(&mut self, msg: String) {
        self.ui_toast = Some((msg, 18));
    }

    fn current_stats_lines_and_size(&self) -> (Vec<String>, (i32, i32)) {
        if !self.app.show_hud || self.app.hud.engine_label == "IDLE" {
            return (Vec::new(), (236, 68));
        }
        let lines = self.app.hud.compact_wrapped_lines(
            &self.app.audio_output_mode,
            &self.app.ip_stack_mode,
            &self.app.proxy_mode,
        );
        let sz = compute_compact_stats_size(&lines);
        (lines, sz)
    }

    fn compute_layout(&self, client_w: i32, client_h: i32) -> WorkspaceLayout {
        let hide_chrome = self.app.is_fullscreen || self.app.is_pip_mini;
        let (_, stats_sz) = self.current_stats_lines_and_size();
        compute_workspace_layout_for_mode(
            client_w,
            client_h,
            self.app.workspace_mode,
            hide_chrome,
            self.app.show_epg,
            self.app.sidebar_width,
            self.app.channel_pane_width,
            stats_sz,
        )
    }

    unsafe fn rebuild_subtitle_font(&mut self) {
        if !self.font_subtitle.is_null() {
            DeleteObject(self.font_subtitle);
        }
        let face = match self.app.subtitle_font_family.as_str() {
            "sans" => "Arial",
            "serif" => "Georgia",
            "mono" => "Consolas",
            _ => "Segoe UI",
        };
        let face_w = wide_nul(face);
        let px = (-18.0 * self.app.subtitle_scale.clamp(0.6, 2.2)).round() as i32;
        let weight = if self.app.subtitle_bold {
            FW_BOLD
        } else {
            FW_REGULAR
        };
        self.font_subtitle = CreateFontW(
            px,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            face_w.as_ptr(),
        );
    }

    fn restart_current_stream(&mut self, smart_probe: bool) {
        if (self.media.play_requested() || self.app.is_playing) && !self.app.active_routes.is_empty()
        {
            self.media.set_network_policy(self.app.network_policy());
            self.media.set_hls_max_height(self.app.hls_max_height);
            self.media.start_routes(
                self.app.active_routes.clone(),
                self.app.active_route_idx,
                smart_probe,
            );
        }
    }
}

static mut GLOBAL_RUNTIME: *mut WinRuntime = ptr::null_mut();

fn default_windows_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("Ferrite");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn default_windows_db_path() -> Option<PathBuf> {
    Some(default_windows_data_dir().join("catalog.db"))
}

fn default_windows_backup_path() -> PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let docs = PathBuf::from(profile).join("Documents");
        if docs.is_dir() {
            return docs.join("ferrite-backup.ferritebackup.json");
        }
    }
    default_windows_data_dir().join("ferrite-backup.ferritebackup.json")
}

fn default_windows_inbox_dir() -> PathBuf {
    let dir = default_windows_data_dir().join("inbox");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn sync_media_preferences(rt: &WinRuntime) {
    rt.media.set_engine_preference(&rt.app.engine_preference);
    rt.media.set_decode_mode(&rt.app.decode_mode);
    rt.media.set_hdr_preference(&rt.app.hdr_preference);
    rt.media.set_hls_max_height(rt.app.hls_max_height);
    rt.media.set_playback_speed(rt.app.playback_speed);
    rt.media.set_audio_output_mode(&rt.app.audio_output_mode);
    rt.media.set_upscaling_mode(&rt.app.upscaling_mode);
    rt.media.set_subtitle_delay_ms(rt.app.subtitle_delay_ms);
    rt.media.set_subtitle_appearance(WinSubtitleAppearance {
        color: rt.app.subtitle_color.clone(),
        style: rt.app.subtitle_style.clone(),
        font_family: rt.app.subtitle_font_family.clone(),
        bold: rt.app.subtitle_bold,
        scale: rt.app.subtitle_scale,
        bg_opacity: rt.app.subtitle_bg_opacity,
        position: rt.app.subtitle_position.clone(),
    });
    rt.media
        .select_subtitle_track(if rt.app.subtitles_enabled {
            Some(0)
        } else {
            None
        });
    rt.media.set_network_policy(rt.app.network_policy());
}

unsafe fn sync_video_window_rect(hwnd: HWND, rt: &mut WinRuntime) {
    if rt.video_window.is_null() {
        return;
    }
    let mut rc = RECT::default();
    GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);
    let layout = rt.compute_layout(w, h);

    if rt.app.workspace_mode != WorkspaceMode::Settings
        && layout.video_stage.w > 0
        && rt.app.hud.has_video_output()
    {
        let mut stage = layout.video_stage;
        let mut bottom = layout.control_bar.y.min(h);
        if rt.app.show_hud && layout.hud_box.h > 0 {
            // Keep child HWND clear of the compact top-right Statistics card only when stage is narrow;
            // otherwise reserve just the top strip if toast is visible so the video stays full-width.
            if stage.w < layout.hud_box.w + 140 {
                stage.y = (layout.hud_box.y + layout.hud_box.h + 4).min(bottom.saturating_sub(20));
            }
        }
        if rt.ui_toast.is_some() || rt.app.hud.status_banner.is_some() {
            stage.y = stage.y.max(layout.video_stage.y + 46).min(bottom.saturating_sub(20));
        }
        let gdi_sub_active = rt.app.subtitles_enabled
            && !rt.app.hud.active_subtitle.is_empty()
            && !rt.app.hud.engine_label.starts_with("LIBMPV");
        if gdi_sub_active {
            let sub_reserve = (48.0 * rt.app.subtitle_scale.clamp(0.6, 2.2)).round() as i32;
            if rt.app.subtitle_position == "top" {
                stage.y = (stage.y + sub_reserve).min(bottom.saturating_sub(20));
            } else {
                bottom = (bottom - sub_reserve).max(stage.y + 20);
            }
        }
        stage.h = (bottom - stage.y).max(1);
        stage.w = stage.w.min(w - stage.x).max(1);
        if rt.video_rect != Some(stage) {
            rt.video_rect = Some(stage);
            SetWindowPos(
                rt.video_window,
                ptr::null_mut(),
                stage.x,
                stage.y,
                stage.w,
                stage.h,
                SWP_SHOWWINDOW,
            );
        }
    } else if rt.video_rect.take().is_some() {
        ShowWindow(rt.video_window, 0);
    }
}

/// Explicit Full Screen / Exit Full Screen transition (never triggered automatically by OS maximize).
unsafe fn set_fullscreen_mode(hwnd: HWND, rt: &mut WinRuntime, enable: bool) {
    if rt.app.is_fullscreen == enable {
        return;
    }
    if enable && rt.app.is_pip_mini {
        rt.app.is_pip_mini = false;
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, 0x0001 | 0x0002);
    }
    rt.app.is_fullscreen = enable;
    if enable {
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc) != 0 {
            rt.saved_window_rect = Some(rc);
        }
        rt.saved_window_style = GetWindowLongW(hwnd, GWL_STYLE) as DWORD;
        SetMenu(hwnd, ptr::null_mut());
        let new_style = (rt.saved_window_style & !WS_OVERLAPPEDWINDOW) | WS_POPUP;
        SetWindowLongW(hwnd, GWL_STYLE, new_style as i32);
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cb_size: std::mem::size_of::<MONITORINFO>() as DWORD,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            SetWindowPos(
                hwnd,
                HWND_TOP,
                mi.rc_monitor.left,
                mi.rc_monitor.top,
                mi.rc_monitor.right - mi.rc_monitor.left,
                mi.rc_monitor.bottom - mi.rc_monitor.top,
                SWP_NOOWNERZORDER | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
        }
        rt.show_toast("Full Screen ON — click Exit Full Screen or press Esc".to_string());
    } else {
        let restore_style = if rt.saved_window_style != 0 {
            rt.saved_window_style
        } else {
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE
        };
        SetWindowLongW(hwnd, GWL_STYLE, restore_style as i32);
        SetMenu(hwnd, rt.menu_bar);
        let rc = rt.saved_window_rect.unwrap_or(RECT {
            left: 80,
            top: 60,
            right: 1460,
            bottom: 900,
        });
        SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            rc.left,
            rc.top,
            (rc.right - rc.left).max(MIN_WINDOW_WIDTH),
            (rc.bottom - rc.top).max(MIN_WINDOW_HEIGHT),
            SWP_NOOWNERZORDER | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
        DrawMenuBar(hwnd);
        rt.show_toast("Exited Full Screen".to_string());
    }
    sync_video_window_rect(hwnd, rt);
}

unsafe fn sync_dwm_fluent_chrome(hwnd: HWND, theme_mode: &str) {
    let dark_on: BOOL = if theme_palette(theme_mode).is_light {
        0
    } else {
        1
    };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark_on as *const _ as *const c_void,
        std::mem::size_of::<BOOL>() as DWORD,
    );
    let corner_pref: DWORD = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &corner_pref as *const _ as *const c_void,
        std::mem::size_of::<DWORD>() as DWORD,
    );
    if theme_mode != "amoled_black" {
        let backdrop: DWORD = DWMSBT_MAINWINDOW;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const c_void,
            std::mem::size_of::<DWORD>() as DWORD,
        );
    }
}

unsafe fn toggle_pip_mini(hwnd: HWND, rt: &mut WinRuntime) {
    if !rt.app.pip_enabled {
        rt.show_toast("PiP is disabled in Settings".to_string());
        return;
    }
    if rt.app.is_fullscreen {
        set_fullscreen_mode(hwnd, rt, false);
    }
    rt.app.is_pip_mini = !rt.app.is_pip_mini;
    if rt.app.is_pip_mini {
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc) != 0 {
            rt.saved_pip_rect = Some(rc);
        }
        SetWindowPos(hwnd, HWND_TOPMOST, 40, 40, 480, 270, SWP_SHOWWINDOW);
        rt.show_toast("PiP Mini-Window ON (Topmost 480×270)".to_string());
    } else {
        let rc = rt.saved_pip_rect.unwrap_or(RECT {
            left: 60,
            top: 60,
            right: 1440,
            bottom: 900,
        });
        SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            rc.left,
            rc.top,
            (rc.right - rc.left).max(MIN_WINDOW_WIDTH),
            (rc.bottom - rc.top).max(MIN_WINDOW_HEIGHT),
            SWP_SHOWWINDOW,
        );
        rt.show_toast("PiP Mini-Window OFF".to_string());
    }
    sync_video_window_rect(hwnd, rt);
}

fn format_hhmm(ts: i64) -> String {
    let secs = ts.rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, (secs % 3600) / 60)
}

unsafe fn build_main_menu_bar() -> HMENU {
    let bar = CreateMenu();

    let sources_menu = CreatePopupMenu();
    AppendMenuW(
        sources_menu,
        MF_STRING,
        IDM_OPEN_FILE_DIALOG,
        wide_nul("Open Video or M3U8 File…\tCtrl+Shift+O").as_ptr(),
    );
    AppendMenuW(
        sources_menu,
        MF_STRING,
        IDM_IMPORT_CLIPBOARD,
        wide_nul("Import Source / Share / Path / Proxy from Clipboard\tCtrl+O").as_ptr(),
    );
    AppendMenuW(
        sources_menu,
        MF_STRING,
        IDM_BACKUP_EXPORT,
        wide_nul("Export Backup (.ferritebackup.json)").as_ptr(),
    );
    AppendMenuW(
        sources_menu,
        MF_STRING,
        IDM_BACKUP_RESTORE,
        wide_nul("Restore Backup (.ferritebackup.json)").as_ptr(),
    );
    AppendMenuW(
        bar,
        MF_POPUP,
        sources_menu as usize,
        wide_nul("&Sources").as_ptr(),
    );

    let view_menu = CreatePopupMenu();
    AppendMenuW(
        view_menu,
        MF_STRING,
        IDM_MODE_LIVETV,
        wide_nul("Live TV").as_ptr(),
    );
    AppendMenuW(
        view_menu,
        MF_STRING,
        IDM_MODE_VIDEO,
        wide_nul("Video Player").as_ptr(),
    );
    AppendMenuW(
        view_menu,
        MF_STRING,
        IDM_MODE_LIBRARY,
        wide_nul("Media Library").as_ptr(),
    );
    AppendMenuW(
        view_menu,
        MF_STRING,
        IDM_MODE_GUIDE,
        wide_nul("2D TV Guide").as_ptr(),
    );
    AppendMenuW(
        view_menu,
        MF_STRING,
        IDM_MODE_SHARES,
        wide_nul("Files & Shares").as_ptr(),
    );
    AppendMenuW(
        view_menu,
        MF_STRING,
        IDM_MODE_PLUGINS,
        wide_nul("Plugins (IINA-style)").as_ptr(),
    );
    AppendMenuW(
        bar,
        MF_POPUP,
        view_menu as usize,
        wide_nul("&Workspace").as_ptr(),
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
        IDM_CYCLE_HLS_RESOLUTION,
        wide_nul("Cycle M3U8 Resolution (Default: Auto)").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_CYCLE_SPEED,
        wide_nul("Cycle Video Playback Speed (0.5x – 2.0x)").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_ENTER_FULLSCREEN,
        wide_nul("Enter Full Screen\tF11").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_EXIT_FULLSCREEN,
        wide_nul("Exit Full Screen\tEsc").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_TOGGLE_PIP,
        wide_nul("Toggle Picture-in-Picture (PiP)\tCtrl+P").as_ptr(),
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
        wide_nul("Toggle Playback Statistics\tCtrl+I").as_ptr(),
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
        IDM_CYCLE_AUDIO,
        wide_nul("Cycle Audio Track").as_ptr(),
    );
    AppendMenuW(
        playback_menu,
        MF_STRING,
        IDM_CYCLE_SUBTITLES,
        wide_nul("Cycle Subtitle Track / Captions\tC").as_ptr(),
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
        wide_nul("Scan LAN & Cast Current Stream (DLNA / AirPlay / Google Cast)").as_ptr(),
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

    let prefs_menu = CreatePopupMenu();
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_MODE_SETTINGS,
        wide_nul("Open Settings Workspace…").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_CYCLE_THEME,
        wide_nul("Theme (WinUI 3 Dark / AMOLED / Light)").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_CYCLE_ENGINE,
        wide_nul("Player Engine (Auto / Rust / MF / libmpv)").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_CYCLE_DECODE,
        wide_nul("Video Decode Mode (Auto / D3D11VA HW / Software MFT)").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_CYCLE_HDR,
        wide_nul("HDR Output Preference").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_TOGGLE_OFFSCREEN,
        wide_nul("Off-Screen Background Audio Playback").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_CYCLE_SUB_DELAY,
        wide_nul("Subtitle Sync Offset (±250 ms)").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_CYCLE_SUB_SCALE,
        wide_nul("Subtitle Font Size").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_NET_CYCLE_IP_STACK,
        wide_nul("Network: IPv4 / IPv6 Stack").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_NET_TOGGLE_SMART_ROUTE,
        wide_nul("Network: Smart Multi-Route Probing & Auto-Failover").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_NET_CYCLE_PROXY_MODE,
        wide_nul("Network: Proxy Mode (Off / Smart / All)").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_NET_IMPORT_PROXY_CLIPBOARD,
        wide_nul("Network: Set HTTP / SOCKS5 Proxy URL from Clipboard").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_MCP_TOGGLE,
        wide_nul("MCP Server: Enable (:9876)\tCtrl+Shift+M").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_MCP_AUTH_TOGGLE,
        wide_nul("MCP Server: Require Bearer Auth Token").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_MCP_ALLOW_LAN,
        wide_nul("MCP Server: Allow LAN Connections (Auth Required)").as_ptr(),
    );
    AppendMenuW(
        prefs_menu,
        MF_STRING,
        IDM_MCP_ROTATE_TOKEN,
        wide_nul("MCP Server: Rotate Bearer Auth Token").as_ptr(),
    );
    AppendMenuW(
        bar,
        MF_POPUP,
        prefs_menu as usize,
        wide_nul("&Settings").as_ptr(),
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
    let auth_flag = if rt.app.mcp_auth_enabled || rt.app.mcp_allow_lan {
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
    CheckMenuItem(
        rt.menu_bar,
        IDM_MCP_AUTH_TOGGLE as UINT,
        MF_BYCOMMAND | auth_flag,
    );
    let _ = DrawMenuBar(hwnd);
}

pub fn run_windows_app() -> Result<(), String> {
    let db_path = default_windows_db_path();
    let app = WinAppState::open(db_path.as_deref())?;
    let shared_hud = Arc::new(Mutex::new(app.hud.clone()));
    let media = WinHybridMediaController::new(Arc::clone(&shared_hud), app.smart_router.clone());
    media.set_engine_preference(&app.engine_preference);
    media.set_hdr_preference(&app.hdr_preference);
    media.set_decode_mode(&app.decode_mode);
    media.set_hls_max_height(app.hls_max_height);
    media.set_playback_speed(app.playback_speed);
    media.set_audio_output_mode(&app.audio_output_mode);
    media.set_upscaling_mode(&app.upscaling_mode);
    media.select_subtitle_track(if app.subtitles_enabled {
        Some(0)
    } else {
        None
    });
    media.set_subtitle_delay_ms(app.subtitle_delay_ms);
    media.set_subtitle_appearance(WinSubtitleAppearance {
        color: app.subtitle_color.clone(),
        style: app.subtitle_style.clone(),
        font_family: app.subtitle_font_family.clone(),
        bold: app.subtitle_bold,
        scale: app.subtitle_scale,
        bg_opacity: app.subtitle_bg_opacity,
        position: app.subtitle_position.clone(),
    });
    media.set_network_policy(app.network_policy());

    unsafe {
        let segoe = wide_nul("Segoe UI");
        let consolas = wide_nul("Consolas");
        let font_title = CreateFontW(
            -20,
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
        let font_section = CreateFontW(
            -15,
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
        let sub_face = wide_nul(match app.subtitle_font_family.as_str() {
            "sans" => "Arial",
            "serif" => "Georgia",
            "mono" => "Consolas",
            _ => "Segoe UI",
        });
        let sub_px = (-18.0 * app.subtitle_scale.clamp(0.6, 2.2)).round() as i32;
        let sub_weight = if app.subtitle_bold {
            FW_BOLD
        } else {
            FW_REGULAR
        };
        let font_subtitle = CreateFontW(
            sub_px,
            0,
            0,
            0,
            sub_weight,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY,
            0,
            sub_face.as_ptr(),
        );
        let font_bold = CreateFontW(
            -13,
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
        let font_caption = CreateFontW(
            -11,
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
        let cursor_arrow = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        let cursor_sizewe = LoadCursorW(ptr::null_mut(), IDC_SIZEWE);

        let boxed = Box::new(WinRuntime {
            video_window: ptr::null_mut(),
            video_rect: None,
            saved_window_rect: None,
            saved_pip_rect: None,
            saved_window_style: WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE,
            sys_sampler: SystemMetricsSampler::new(),
            app,
            shared_hud,
            media,
            menu_bar,
            cursor_arrow,
            cursor_sizewe,
            font_title,
            font_subtitle,
            font_section,
            font_body,
            font_bold,
            font_caption,
            font_mono,
            hover_pt: POINT { x: -1, y: -1 },
            drag_target: DragTarget::None,
            last_pointer_activity: std::time::Instant::now(),
            hud_auto_hidden: false,
            settings_card_rects: Vec::with_capacity(36),
            ui_toast: None,
        });
        GLOBAL_RUNTIME = Box::into_raw(boxed);

        let h_inst = GetModuleHandleW(ptr::null());
        let class_name = wide_nul("FerriteWin32MainWindow");
        let window_title = wide_nul("Ferrite — Universal Media & IPTV Player");

        let app_icon = LoadIconW(h_inst, 1 as *const u16);
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as UINT,
            style: 0x0003,
            lpfn_wnd_proc: wnd_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: h_inst,
            h_icon: app_icon,
            h_cursor: cursor_arrow,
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
            let rt = Box::from_raw(GLOBAL_RUNTIME);
            GLOBAL_RUNTIME = ptr::null_mut();
            if !rt.menu_bar.is_null() {
                DestroyMenu(rt.menu_bar);
            }
            DeleteObject(rt.font_title);
            DeleteObject(rt.font_section);
            DeleteObject(rt.font_subtitle);
            DeleteObject(rt.font_bold);
            DeleteObject(rt.font_body);
            DeleteObject(rt.font_caption);
            DeleteObject(rt.font_mono);
            return Err("CreateWindowExW failed".to_string());
        }
        let video = CreateWindowExW(
            0,
            wide_nul("STATIC").as_ptr(),
            ptr::null(),
            WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN,
            0,
            0,
            320,
            180,
            hwnd,
            ptr::null_mut(),
            h_inst,
            ptr::null_mut(),
        );
        if !video.is_null() {
            (*GLOBAL_RUNTIME).video_window = video;
            (*GLOBAL_RUNTIME).media.set_target_hwnd(video as u64);
        }
        let _ = SetMenu(hwnd, menu_bar);
        sync_menu_checks(hwnd, &*GLOBAL_RUNTIME);
        sync_dwm_fluent_chrome(hwnd, &(*GLOBAL_RUNTIME).app.theme_mode);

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
        if rt.app.is_fullscreen && !rt.menu_bar.is_null() {
            DestroyMenu(rt.menu_bar);
        }
        DeleteObject(rt.font_title);
        DeleteObject(rt.font_section);
        DeleteObject(rt.font_subtitle);
        DeleteObject(rt.font_bold);
        DeleteObject(rt.font_body);
        DeleteObject(rt.font_caption);
        DeleteObject(rt.font_mono);
    }
    Ok(())
}

unsafe fn open_file_dialog_and_ingest(hwnd: HWND, rt: &mut WinRuntime) {
    // Multi-NULL separated Win32 filter string including M3U8 / HLS & all video/audio containers
    let filter_raw = concat!(
        "Media & M3U8 Playlists (*.m3u8;*.m3u;*.mp4;*.mkv;*.ts;*.mov;*.webm;*.avi;*.flac;*.mp3)\0",
        "*.m3u8;*.m3u;*.mp4;*.mkv;*.ts;*.mov;*.webm;*.avi;*.flac;*.mp3\0",
        "M3U8 / HLS Streams & Playlists (*.m3u8;*.m3u)\0*.m3u8;*.m3u\0",
        "Video Files (*.mp4;*.mkv;*.ts;*.mov;*.webm;*.avi;*.m4v)\0*.mp4;*.mkv;*.ts;*.mov;*.webm;*.avi;*.m4v\0",
        "All Files (*.*)\0*.*\0\0"
    );
    let filter_utf16: Vec<u16> = filter_raw.encode_utf16().collect();
    let title_utf16 = wide_nul("Open Video or M3U8 Stream");
    let mut file_buf = vec![0u16; 1024];

    let mut ofn = OPENFILENAMEW {
        l_struct_size: std::mem::size_of::<OPENFILENAMEW>() as DWORD,
        hwnd_owner: hwnd,
        h_instance: ptr::null_mut(),
        lpstr_filter: filter_utf16.as_ptr(),
        lpstr_custom_filter: ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as DWORD,
        lpstr_file_title: ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: ptr::null(),
        lpstr_title: title_utf16.as_ptr(),
        flags: OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: ptr::null(),
        l_cust_data: 0,
        lpfn_hook: ptr::null(),
        lp_template_name: ptr::null(),
        pv_reserved: ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };

    if GetOpenFileNameW(&mut ofn) == 0 {
        return;
    }
    let end = file_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(file_buf.len());
    if end == 0 {
        return;
    }
    let selected = String::from_utf16_lossy(&file_buf[..end]);
    ingest_local_path_or_playlist(rt, &selected);
}

fn ingest_local_path_or_playlist(rt: &mut WinRuntime, p_str: &str) {
    let p = PathBuf::from(p_str);
    if p.is_dir() {
        let toast = rt.app.store.lock().ok().map(|g| {
            let count = scan_local_directory(&g, None, &p, 0).unwrap_or(0);
            format!("Scanned {} media item(s)", count)
        });
        if let Some(msg) = toast {
            rt.show_toast(msg);
        }
        rt.app.workspace_mode = WorkspaceMode::Library;
        rt.app.reload_universal_lists();
        return;
    }

    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "m3u" || ext == "m3u8" {
        if let Ok(body) = std::fs::read_to_string(&p) {
            // Distinguish HLS VOD/stream manifest (#EXT-X-STREAM-INF / #EXT-X-TARGETDURATION) vs IPTV channel lineup (#EXTINF)
            let is_hls_stream = body.contains("#EXT-X-STREAM-INF")
                || body.contains("#EXT-X-TARGETDURATION")
                || body.contains("#EXT-X-MEDIA-SEQUENCE");
            if !is_hls_stream && (body.contains("#EXTINF") || body.contains(",#genre#")) {
                let name = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Local M3U8 Playlist");
                if let Ok(mut g) = rt.app.store.lock() {
                    let _ = g.import_playlist_text(None, name, Some(p_str), &body);
                }
                rt.app.workspace_mode = WorkspaceMode::LiveTv;
                rt.app.reload_all();
                rt.show_toast(format!("Imported M3U8 channel list '{}'", name));
                return;
            }
        }
    }

    let imported = rt
        .app
        .store
        .lock()
        .ok()
        .and_then(|g| g.import_local_media_path(p_str, None).ok());
    rt.app.reload_universal_lists();
    let (title, url, id_opt) = match imported {
        Some(item) => (item.title, item.stream_url, Some(item.id)),
        None => (
            p.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Video")
                .to_string(),
            p_str.to_string(),
            None,
        ),
    };
    let route = rt.app.open_video_playback(title.clone(), url, id_opt);
    sync_media_preferences(rt);
    rt.media
        .start(route.url, route.user_agent, route.referer);
    rt.show_toast(format!("Playing in Video Tab: {}", title));
}

unsafe fn read_clipboard_string(hwnd: HWND) -> Option<String> {
    if OpenClipboard(hwnd) == 0 {
        return None;
    }
    let handle = GetClipboardData(CF_UNICODETEXT);
    let out = if !handle.is_null() {
        let max_units = (GlobalSize(handle) / 2).min(4 * 1024 * 1024);
        let ptr = GlobalLock(handle);
        if !ptr.is_null() && max_units > 0 {
            let mut len = 0usize;
            while len < max_units && *ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            GlobalUnlock(handle);
            Some(s)
        } else {
            if !ptr.is_null() {
                GlobalUnlock(handle);
            }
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
                        let _ =
                            g.import_epg_bytes(&epg_bytes, WinAppState::unix_now() - 7 * 86_400);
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
            let is_hls_stream = body.contains("#EXT-X-STREAM-INF")
                || body.contains("#EXT-X-TARGETDURATION")
                || body.contains("#EXT-X-MEDIA-SEQUENCE");
            if is_hls_stream && !body.contains("#EXTINF:-1") {
                let route = rt
                    .app
                    .open_video_playback(name.to_string(), url.to_string(), None);
                sync_media_preferences(rt);
                rt.media.start(route.url, None, None);
                rt.show_toast(format!("Opened M3U8 Stream in Video Tab: {}", name));
                return;
            }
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
                        let _ =
                            g.import_epg_bytes(&epg_bytes, WinAppState::unix_now() - 7 * 86_400);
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
        ferrite_core::redact_url_credentials(&rt.app.proxy_url),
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
            .and_then(|mut g| {
                g.import_playlist_text(None, "Clipboard Playlist", None, trimmed)
                    .ok()
            })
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
        let lower = trimmed.to_ascii_lowercase();
        let path_only = lower.split('?').next().unwrap_or(&lower);
        let is_direct_video = [".mp4", ".mkv", ".mov", ".webm", ".avi", ".m4v", ".flac", ".mp3"]
            .iter()
            .any(|ext| path_only.ends_with(ext));
        if is_direct_video {
            let route = rt
                .app
                .open_video_playback("Remote Video".to_string(), trimmed.to_string(), None);
            sync_media_preferences(rt);
            rt.media.start(route.url, None, None);
            rt.show_toast("Playing Video Stream in Video Tab".to_string());
        } else {
            import_m3u_url_blocking(rt, "Imported URL", trimmed, None);
        }
    } else if trimmed.contains('|') && !trimmed.contains('\n') {
        let parts: Vec<&str> = trimmed.split('|').map(str::trim).collect();
        let proto = parts.first().copied().unwrap_or("webdav");
        let name = parts.get(1).copied().unwrap_or("Share");
        let url = parts.get(2).copied().unwrap_or("");
        let token = parts.get(3).copied().filter(|s| !s.is_empty());
        if !url.is_empty() {
            let share_opt = rt.app.store.lock().ok().and_then(|g| {
                g.upsert_media_share(None, name, proto, url, None, token, Some("/"), false)
                    .ok()
            });
            if let Some(share) = share_opt {
                if let Ok(g) = rt.app.store.lock() {
                    let _ = scan_share_into_store(&g, share.id);
                }
                rt.app.workspace_mode = WorkspaceMode::Shares;
                rt.app.reload_universal_lists();
                rt.show_toast(format!("Added & scanned share '{}'", share.name));
            }
        }
    } else if trimmed.starts_with("file://")
        || trimmed.as_bytes().get(1) == Some(&b':')
        || trimmed.starts_with("\\\\")
    {
        let p_str = trimmed.strip_prefix("file:///").unwrap_or(trimmed);
        ingest_local_path_or_playlist(rt, p_str);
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

fn seek_from_scrubber_x(rt: &mut WinRuntime, scrubber: RectI32, mx: i32) {
    let dur = rt.app.hud.duration_ms;
    if dur == 0 || scrubber.w <= 4 {
        return;
    }
    let ratio = ((mx - scrubber.x) as f64 / scrubber.w as f64).clamp(0.0, 1.0);
    let target_ms = (dur as f64 * ratio).round() as u64;
    rt.app.hud.position_ms = target_ms;
    rt.media.seek_to_ms(target_ms);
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
        WM_GETMINMAXINFO => {
            if !rt.app.is_pip_mini && l_param != 0 {
                let mmi = &mut *(l_param as *mut MINMAXINFO);
                mmi.pt_min_track_size.x = MIN_WINDOW_WIDTH;
                mmi.pt_min_track_size.y = MIN_WINDOW_HEIGHT;
            }
            0
        }
        WM_SETCURSOR => {
            if (l_param & 0xFFFF) as usize == HTCLIENT {
                let mut rc = RECT::default();
                GetClientRect(hwnd, &mut rc);
                let layout = rt.compute_layout(rc.right - rc.left, rc.bottom - rc.top);
                let on_splitter = matches!(
                    rt.drag_target,
                    DragTarget::SidebarSplitter | DragTarget::ListSplitter
                ) || layout
                    .sidebar_splitter
                    .contains(rt.hover_pt.x, rt.hover_pt.y)
                    || layout.list_splitter.contains(rt.hover_pt.x, rt.hover_pt.y);
                SetCursor(if on_splitter {
                    rt.cursor_sizewe
                } else {
                    rt.cursor_arrow
                });
                return 1;
            }
            DefWindowProcW(hwnd, msg, w_param, l_param)
        }
        WM_SIZE => {
            // Note: OS Maximize (SIZE_MAXIMIZED) intentionally keeps window chrome & tabs visible;
            // only explicit Full Screen / Exit Full Screen buttons toggle chromeless video fullscreen.
            if w_param == SIZE_MINIMIZED {
                if rt.app.background_play_offscreen {
                    rt.media.set_offscreen_audio_only(true);
                } else if rt.media.play_requested() && !rt.app.paused_for_offscreen {
                    rt.app.paused_for_offscreen = true;
                    rt.media.set_paused(true);
                }
            } else {
                rt.media.set_offscreen_audio_only(false);
                if rt.app.paused_for_offscreen {
                    rt.app.paused_for_offscreen = false;
                    rt.media.set_paused(false);
                }
                sync_video_window_rect(hwnd, rt);
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let mx = (l_param & 0xFFFF) as i16 as i32;
            let my = ((l_param >> 16) & 0xFFFF) as i16 as i32;
            let moved = mx != rt.hover_pt.x || my != rt.hover_pt.y;
            rt.hover_pt = POINT { x: mx, y: my };
            if moved {
                rt.last_pointer_activity = std::time::Instant::now();
                if rt.hud_auto_hidden {
                    rt.hud_auto_hidden = false;
                    sync_video_window_rect(hwnd, rt);
                }
            }

            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);

            match rt.drag_target {
                DragTarget::SidebarSplitter => {
                    rt.app.set_sidebar_width(mx, false);
                    sync_video_window_rect(hwnd, rt);
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                DragTarget::ListSplitter => {
                    let new_list_w = mx - rt.app.sidebar_width;
                    rt.app.set_channel_pane_width(new_list_w);
                    sync_video_window_rect(hwnd, rt);
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                DragTarget::VodScrubber => {
                    let layout = rt.compute_layout(w, h);
                    let btns = compute_control_bar_buttons(
                        layout.control_bar,
                        rt.app.workspace_mode == WorkspaceMode::Video,
                    );
                    seek_from_scrubber_x(rt, btns.scrubber, mx);
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                DragTarget::None => {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if rt.drag_target != DragTarget::None {
                if rt.drag_target == DragTarget::SidebarSplitter {
                    rt.app.set_sidebar_width(rt.app.sidebar_width, true);
                }
                rt.drag_target = DragTarget::None;
                ReleaseCapture();
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_COMMAND => {
            let cmd_id = w_param & 0xFFFF;
            match cmd_id {
                IDM_OPEN_FILE_DIALOG => open_file_dialog_and_ingest(hwnd, rt),
                IDM_IMPORT_CLIPBOARD => import_from_clipboard(hwnd, rt),
                IDM_BACKUP_EXPORT => {
                    let bp = default_windows_backup_path();
                    let inbox = default_windows_inbox_dir();
                    if let Some(m) = rt.app.activate_settings_row(2, &bp, &inbox) {
                        rt.show_toast(m);
                    }
                }
                IDM_BACKUP_RESTORE => {
                    let bp = default_windows_backup_path();
                    let inbox = default_windows_inbox_dir();
                    if let Some(m) = rt.app.activate_settings_row(3, &bp, &inbox) {
                        rt.show_toast(m);
                    }
                    rt.rebuild_subtitle_font();
                    sync_media_preferences(rt);
                    sync_dwm_fluent_chrome(hwnd, &rt.app.theme_mode);
                    sync_menu_checks(hwnd, rt);
                }
                IDM_MODE_LIVETV => {
                    rt.app.workspace_mode = WorkspaceMode::LiveTv;
                    rt.app.channel_scroll = 0;
                    rt.app.reload_channels();
                    sync_video_window_rect(hwnd, rt);
                }
                IDM_MODE_VIDEO => {
                    rt.app.workspace_mode = WorkspaceMode::Video;
                    rt.app.channel_scroll = 0;
                    sync_video_window_rect(hwnd, rt);
                }
                IDM_MODE_LIBRARY => {
                    rt.app.workspace_mode = WorkspaceMode::Library;
                    rt.app.channel_scroll = 0;
                    rt.app.reload_universal_lists();
                    sync_video_window_rect(hwnd, rt);
                }
                IDM_MODE_GUIDE => {
                    rt.app.workspace_mode = WorkspaceMode::TvGuide;
                    rt.app.channel_scroll = 0;
                    rt.app.reload_universal_lists();
                    sync_video_window_rect(hwnd, rt);
                }
                IDM_MODE_SHARES => {
                    rt.app.workspace_mode = WorkspaceMode::Shares;
                    rt.app.channel_scroll = 0;
                    rt.app.reload_universal_lists();
                    sync_video_window_rect(hwnd, rt);
                }
                IDM_MODE_PLUGINS => {
                    rt.app.workspace_mode = WorkspaceMode::Plugins;
                    rt.app.channel_scroll = 0;
                    rt.app.reload_universal_lists();
                    sync_video_window_rect(hwnd, rt);
                }
                IDM_MODE_SETTINGS => {
                    rt.app.workspace_mode = WorkspaceMode::Settings;
                    rt.app.channel_scroll = 0;
                    sync_video_window_rect(hwnd, rt);
                }
                IDM_TOGGLE_PIP => toggle_pip_mini(hwnd, rt),
                IDM_CYCLE_ENGINE => {
                    let bp = default_windows_backup_path();
                    let inbox = default_windows_inbox_dir();
                    if let Some(m) = rt.app.activate_settings_row(4, &bp, &inbox) {
                        rt.show_toast(m);
                    }
                    rt.media.set_engine_preference(&rt.app.engine_preference);
                    rt.restart_current_stream(false);
                }
                IDM_CYCLE_THEME => {
                    let bp = default_windows_backup_path();
                    let inbox = default_windows_inbox_dir();
                    if let Some(m) = rt.app.activate_settings_row(10, &bp, &inbox) {
                        rt.show_toast(m);
                    }
                    sync_dwm_fluent_chrome(hwnd, &rt.app.theme_mode);
                }
                IDM_PLAY_PAUSE => {
                    rt.media.set_paused(rt.media.play_requested());
                }
                IDM_CYCLE_HLS_RESOLUTION => {
                    let next_h = rt.app.cycle_hls_max_height();
                    rt.media.set_hls_max_height(next_h);
                    rt.show_toast(format!(
                        "M3U8 Resolution: {}",
                        format_hls_height_label(next_h)
                    ));
                    rt.restart_current_stream(false);
                }
                IDM_CYCLE_SPEED => {
                    let next_sp = rt.app.cycle_playback_speed();
                    rt.media.set_playback_speed(next_sp);
                    rt.show_toast(format!("Playback Speed: {:.2}x", next_sp));
                }
                IDM_TOGGLE_EPG => {
                    rt.app.show_epg = !rt.app.show_epg;
                    sync_video_window_rect(hwnd, rt);
                }
                IDM_TOGGLE_HUD => {
                    rt.app.show_hud = !rt.app.show_hud;
                    sync_video_window_rect(hwnd, rt);
                }
                IDM_TOGGLE_MULTIVIEW => rt.app.is_multiview = !rt.app.is_multiview,
                IDM_ENTER_FULLSCREEN => set_fullscreen_mode(hwnd, rt, true),
                IDM_EXIT_FULLSCREEN => set_fullscreen_mode(hwnd, rt, false),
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
                    sync_media_preferences(rt);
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
                    } else if let Some(stream_url) = rt
                        .app
                        .active_routes
                        .get(rt.app.active_route_idx)
                        .map(|r| r.url.clone())
                    {
                        let title = rt
                            .app
                            .active_media_title
                            .clone()
                            .or_else(|| {
                                rt.app
                                    .selected_channel_id
                                    .and_then(|cid| rt.app.channels.iter().find(|c| c.id == cid))
                                    .map(|c| c.name.clone())
                            })
                            .unwrap_or_else(|| "Ferrite Stream".to_string());
                        let idx = rt.app.cast_cursor % rt.app.discovered_cast_devices.len();
                        let dev = rt.app.discovered_cast_devices[idx].clone();
                        rt.app.cast_cursor =
                            (rt.app.cast_cursor + 1) % rt.app.discovered_cast_devices.len();
                        match rt
                            .app
                            .cast_manager
                            .cast_stream(&dev.id, &stream_url, &title, None)
                        {
                            Ok(_) => rt.show_toast(format!(
                                "Casting '{}' to {} [{}]",
                                title,
                                dev.name,
                                dev.protocol.display_name()
                            )),
                            Err(err) => rt.show_toast(format!("Cast failed: {}", err)),
                        }
                    } else {
                        rt.show_toast(format!(
                            "Found {} LAN Cast receivers — play a stream first",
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
                    if rt.app.mcp_allow_lan {
                        rt.show_toast(format!(
                            "MCP LAN ON (Bearer Auth required): {}",
                            ferrite_core::mask_secret_token(&rt.app.mcp_auth_token)
                        ));
                    } else {
                        rt.show_toast("MCP LAN OFF (loopback only)".to_string());
                    }
                    sync_menu_checks(hwnd, rt);
                }
                IDM_MCP_AUTH_TOGGLE => {
                    if rt.app.mcp_allow_lan {
                        rt.show_toast(
                            "MCP Bearer Auth is required while LAN access is enabled".to_string(),
                        );
                    } else {
                        rt.app.set_mcp_auth_enabled(!rt.app.mcp_auth_enabled);
                        rt.show_toast(if rt.app.mcp_auth_enabled {
                            format!(
                                "MCP Bearer Auth ON: {}",
                                ferrite_core::mask_secret_token(&rt.app.mcp_auth_token)
                            )
                        } else {
                            "MCP Bearer Auth OFF (loopback only)".to_string()
                        });
                    }
                    sync_menu_checks(hwnd, rt);
                }
                IDM_MCP_ROTATE_TOKEN => {
                    let tok = rt.app.regenerate_mcp_auth_token();
                    rt.show_toast(format!(
                        "Rotated MCP Bearer Token: {}",
                        ferrite_core::mask_secret_token(&tok)
                    ));
                }
                _ => {}
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_TIMER => {
            if rt.app.is_fullscreen
                && rt.app.is_playing
                && rt.drag_target == DragTarget::None
                && !rt.hud_auto_hidden
                && rt.last_pointer_activity.elapsed() >= std::time::Duration::from_secs(3)
            {
                rt.hud_auto_hidden = true;
                sync_video_window_rect(hwnd, rt);
                InvalidateRect(hwnd, ptr::null(), 0);
            } else if (!rt.app.is_fullscreen || !rt.app.is_playing) && rt.hud_auto_hidden {
                rt.hud_auto_hidden = false;
                sync_video_window_rect(hwnd, rt);
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            if let Some((_, ref mut ticks)) = rt.ui_toast {
                if *ticks > 0 {
                    *ticks -= 1;
                }
                if *ticks == 0 {
                    rt.ui_toast = None;
                }
            }
            for cmd in rt.app.poll_send_to_tv_commands() {
                match cmd.kind.as_str() {
                    "play_url" => {
                        if let Some(url) = cmd.url {
                            let lower = url.trim().to_ascii_lowercase();
                            if !(lower.starts_with("http://") || lower.starts_with("https://"))
                                || url.contains(['\r', '\n', '\0'])
                            {
                                rt.show_toast(
                                    "Blocked unsupported Send to TV URL scheme".to_string(),
                                );
                                continue;
                            }
                            let title = cmd.title.unwrap_or_else(|| "Send to TV".to_string());
                            let route = rt.app.open_video_playback(title.clone(), url, None);
                            sync_media_preferences(rt);
                            rt.media.start(route.url, None, None);
                            rt.show_toast(format!("Send to TV (Video Tab): {}", title));
                        }
                    }
                    "reload_catalog" | "reload_library" | "restore_backup" => {
                        if cmd.kind == "restore_backup" {
                            rt.app.reload_settings_from_store();
                            rt.rebuild_subtitle_font();
                            sync_media_preferences(rt);
                            sync_dwm_fluent_chrome(hwnd, &rt.app.theme_mode);
                            sync_menu_checks(hwnd, rt);
                        }
                        rt.app.reload_all();
                        if let Some(msg) = cmd.message {
                            rt.show_toast(msg);
                        }
                    }
                    "toast" => {
                        if let Some(msg) = cmd.message {
                            rt.show_toast(msg);
                        }
                    }
                    _ => {}
                }
            }
            if let Ok(h) = rt.shared_hud.lock() {
                rt.app.hud = h.clone();
                rt.app.active_route_idx = h.active_route_index;
                rt.app.is_playing = rt.media.play_requested() && h.startup_ms.is_some();
            }
            let sys = rt.sys_sampler.sample();
            rt.app.hud.cpu_percent = sys.cpu_percent;
            rt.app.hud.memory_mb = sys.memory_mb;
            rt.app.hud.vram_mb = sys.vram_mb;
            for eff in rt.app.poll_mcp_effects() {
                match eff {
                    WinMcpEffect::StartRoutes {
                        routes,
                        preferred_idx,
                        smart_probe,
                    } => {
                        sync_media_preferences(rt);
                        rt.media.start_routes(routes, preferred_idx, smart_probe);
                    }
                    WinMcpEffect::StartStream(route) => {
                        sync_media_preferences(rt);
                        rt.media
                            .start(route.url, route.user_agent, route.referer);
                    }
                    WinMcpEffect::SetPaused(paused) => {
                        rt.media.set_paused(paused);
                    }
                    WinMcpEffect::StopStream => {
                        rt.media.stop();
                    }
                    WinMcpEffect::SeekToMs(ms) => {
                        rt.media.seek_to_ms(ms);
                    }
                    WinMcpEffect::SeekRelativeMs(delta_ms) => {
                        rt.media.seek_relative_ms(delta_ms);
                    }
                    WinMcpEffect::SetPlaybackSpeed(sp) => {
                        rt.media.set_playback_speed(sp);
                    }
                    WinMcpEffect::SetFullscreen(enable) => {
                        set_fullscreen_mode(hwnd, rt, enable);
                    }
                    WinMcpEffect::SetHlsMaxHeight(max_h) => {
                        rt.media.set_hls_max_height(max_h);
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
                    WinMcpEffect::SetEnginePreference(eng) => {
                        rt.media.set_engine_preference(&eng);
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
                        sync_media_preferences(rt);
                        sync_dwm_fluent_chrome(hwnd, &rt.app.theme_mode);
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
            let count = match rt.app.workspace_mode {
                WorkspaceMode::LiveTv => rt.app.channels.len(),
                WorkspaceMode::Video => 0,
                WorkspaceMode::Library => rt.app.media_items.len(),
                WorkspaceMode::TvGuide => rt.app.tv_guide_rows.len(),
                WorkspaceMode::Shares => rt.app.shares.len(),
                WorkspaceMode::Plugins => rt.app.plugins.len(),
                WorkspaceMode::Settings => 34,
            };
            if count > 0 {
                if delta < 0 && rt.app.channel_scroll + 1 < count {
                    rt.app.channel_scroll =
                        (rt.app.channel_scroll + 2).min(count.saturating_sub(1));
                } else if delta > 0 {
                    rt.app.channel_scroll = rt.app.channel_scroll.saturating_sub(2);
                }
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_RBUTTONDOWN => {
            let mx = (l_param & 0xFFFF) as i16 as i32;
            let my = ((l_param >> 16) & 0xFFFF) as i16 as i32;
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let layout = rt.compute_layout(rc.right - rc.left, rc.bottom - rc.top);
            if layout.channel_list.contains(mx, my) {
                let list_top_offset =
                    if matches!(rt.app.workspace_mode, WorkspaceMode::LiveTv | WorkspaceMode::Library)
                    {
                        76
                    } else {
                        48
                    };
                let local_y = my - layout.channel_list.y;
                if local_y >= list_top_offset {
                    let idx =
                        rt.app.channel_scroll + ((local_y - list_top_offset) / 48).max(0) as usize;
                    if rt.app.workspace_mode == WorkspaceMode::Library {
                        if let Some(item) = rt.app.media_items.get(idx).cloned() {
                            if let Ok(true) = rt.app.delete_library_item(item.id) {
                                if !rt.app.is_playing {
                                    rt.media.stop();
                                }
                                rt.show_toast(format!("Deleted '{}' from Library", item.title));
                                InvalidateRect(hwnd, ptr::null(), 0);
                            }
                        }
                    } else if rt.app.workspace_mode == WorkspaceMode::Shares {
                        if let Some(sh) = rt.app.shares.get(idx).cloned() {
                            if let Ok(true) = rt.app.delete_share(sh.id) {
                                rt.show_toast(format!("Removed share '{}'", sh.name));
                                InvalidateRect(hwnd, ptr::null(), 0);
                            }
                        }
                    }
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            let mx = (l_param & 0xFFFF) as i16 as i32;
            let my = ((l_param >> 16) & 0xFFFF) as i16 as i32;

            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);
            let hide_chrome = rt.app.is_fullscreen || rt.app.is_pip_mini;
            let layout = rt.compute_layout(w, h);

            // 1. Check resizable splitters first
            if !hide_chrome && layout.sidebar_splitter.contains(mx, my) {
                rt.drag_target = DragTarget::SidebarSplitter;
                SetCapture(hwnd);
                SetCursor(rt.cursor_sizewe);
                return 0;
            }
            if !hide_chrome && layout.list_splitter.contains(mx, my) {
                rt.drag_target = DragTarget::ListSplitter;
                SetCapture(hwnd);
                SetCursor(rt.cursor_sizewe);
                return 0;
            }

            // 2. Top WinUI 3 Navigation Bar (buttons switch tabs/actions; empty glass bar drags the window)
            if !hide_chrome && layout.tab_bar.contains(mx, my) {
                let hdr = compute_header_actions(layout.tab_bar);
                let mut handled_tab_bar_hit = false;
                if hdr.pip.contains(mx, my) {
                    toggle_pip_mini(hwnd, rt);
                    handled_tab_bar_hit = true;
                } else if hdr.clipboard.contains(mx, my) {
                    import_from_clipboard(hwnd, rt);
                    handled_tab_bar_hit = true;
                } else if hdr.open_file.contains(mx, my) {
                    open_file_dialog_and_ingest(hwnd, rt);
                    handled_tab_bar_hit = true;
                } else if mx >= 10 && mx < hdr.open_file.x - 6 {
                    let tab_w = 92;
                    let rel_x = mx - 10;
                    if rel_x % tab_w < (tab_w - 4) {
                        let tab_idx = (rel_x / tab_w) as usize;
                        if let Some((m, _)) = TABS.get(tab_idx) {
                            rt.app.workspace_mode = *m;
                            rt.app.channel_scroll = 0;
                            rt.app.is_searching = false;
                            if *m == WorkspaceMode::LiveTv {
                                rt.app.reload_channels();
                            } else {
                                rt.app.reload_universal_lists();
                            }
                            sync_video_window_rect(hwnd, rt);
                            handled_tab_bar_hit = true;
                        }
                    }
                }
                if !handled_tab_bar_hit {
                    ReleaseCapture();
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION, 0);
                    return 0;
                }
            } else if !hide_chrome && layout.sidebar.contains(mx, my) {
                let open_btn = RectI32 {
                    x: 12,
                    y: layout.sidebar.y + 46,
                    w: (layout.sidebar.w - 24).max(120),
                    h: 30,
                };
                let mcp_btn = RectI32 {
                    x: 12,
                    y: layout.sidebar.y + 82,
                    w: (layout.sidebar.w - 24).max(120),
                    h: 28,
                };
                if open_btn.contains(mx, my) {
                    open_file_dialog_and_ingest(hwnd, rt);
                } else if mcp_btn.contains(mx, my) {
                    rt.app.toggle_mcp_server();
                    if let Some(b) = rt.app.hud.status_banner.clone() {
                        rt.show_toast(b);
                    }
                    sync_menu_checks(hwnd, rt);
                } else {
                    let rel_y = my - (layout.sidebar.y + 122);
                    if rel_y >= 0 {
                        if rel_y < 32 {
                            rt.app.filter = SidebarFilter::All;
                        } else if rel_y < 66 {
                            rt.app.filter = SidebarFilter::Favorites;
                        } else {
                            let g_idx = ((rel_y - 66) / 30) as usize;
                            if let Some(g) = rt.app.groups.get(g_idx) {
                                rt.app.filter = SidebarFilter::Group(g.name.clone());
                            }
                        }
                        rt.app.workspace_mode = WorkspaceMode::LiveTv;
                        rt.app.reload_channels();
                        sync_video_window_rect(hwnd, rt);
                    }
                }
            } else if !hide_chrome && rt.app.workspace_mode == WorkspaceMode::Settings {
                // Centered, clamped WinUI 3 Settings card grid hit-testing
                rt.app.is_searching = false;
                let clicked = rt
                    .settings_card_rects
                    .iter()
                    .find(|(_, r)| r.contains(mx, my))
                    .map(|(idx, _)| *idx);
                if let Some(idx) = clicked {
                    let bp = default_windows_backup_path();
                    let inbox = default_windows_inbox_dir();
                    if let Some(msg) = rt.app.activate_settings_row(idx, &bp, &inbox) {
                        rt.show_toast(msg);
                    }
                    rt.rebuild_subtitle_font();
                    sync_media_preferences(rt);
                    sync_dwm_fluent_chrome(hwnd, &rt.app.theme_mode);
                    sync_menu_checks(hwnd, rt);
                    if matches!(idx, 4 | 5 | 8 | 13 | 18 | 19 | 32) {
                        rt.restart_current_stream(false);
                    }
                }
            } else if !hide_chrome && layout.channel_list.contains(mx, my) {
                let local_y = my - layout.channel_list.y;
                if local_y < 42 {
                    rt.app.is_searching = true;
                } else if rt.app.workspace_mode == WorkspaceMode::LiveTv && local_y < 74 {
                    rt.app.is_searching = false;
                    let mut cx = layout.channel_list.x + 10;
                    for (code, lbl) in &LIVETV_STREAM_CHIPS {
                        let cw = (lbl.chars().count() as i32 * 7 + 18).max(42);
                        let chip_r = RectI32 {
                            x: cx,
                            y: layout.channel_list.y + 44,
                            w: cw,
                            h: 24,
                        };
                        if chip_r.contains(mx, my) {
                            rt.app.set_stream_filter(code);
                            break;
                        }
                        cx += cw + 5;
                    }
                } else if rt.app.workspace_mode == WorkspaceMode::Library && local_y < 74 {
                    rt.app.is_searching = false;
                    let clear_r = RectI32 {
                        x: layout.channel_list.x + layout.channel_list.w - 64,
                        y: layout.channel_list.y + 44,
                        w: 54,
                        h: 24,
                    };
                    if clear_r.contains(mx, my) {
                        if let Ok(n) = rt.app.clear_library_items(None) {
                            if !rt.app.is_playing {
                                rt.media.stop();
                            }
                            rt.show_toast(format!("Cleared {} Library item(s)", n));
                        }
                    } else {
                        let mut cx = layout.channel_list.x + 10;
                        for (code, lbl) in &LIBRARY_FILTER_CHIPS {
                            let cw = (lbl.chars().count() as i32 * 7 + 18).max(42);
                            let chip_r = RectI32 {
                                x: cx,
                                y: layout.channel_list.y + 44,
                                w: cw,
                                h: 24,
                            };
                            if chip_r.contains(mx, my) {
                                rt.app.set_library_filter(code);
                                break;
                            }
                            cx += cw + 5;
                        }
                    }
                } else {
                    rt.app.is_searching = false;
                    let top_off = if matches!(
                        rt.app.workspace_mode,
                        WorkspaceMode::LiveTv | WorkspaceMode::Library
                    ) {
                        76
                    } else {
                        48
                    };
                    let row_idx = ((local_y - top_off) / 48).max(0) as usize;
                    let idx = rt.app.channel_scroll + row_idx;
                    let row_y = layout.channel_list.y + top_off + (row_idx as i32) * 48;
                    let del_rect = RectI32 {
                        x: layout.channel_list.x + layout.channel_list.w - 38,
                        y: row_y + 9,
                        w: 26,
                        h: 26,
                    };
                    match rt.app.workspace_mode {
                        WorkspaceMode::LiveTv => {
                            if rt.app.select_channel_index(idx).is_some() {
                                sync_media_preferences(rt);
                                rt.media.start_routes(
                                    rt.app.active_routes.clone(),
                                    rt.app.active_route_idx,
                                    true,
                                );
                            }
                        }
                        WorkspaceMode::Library => {
                            if del_rect.contains(mx, my) {
                                if let Some(item) = rt.app.media_items.get(idx).cloned() {
                                    if let Ok(true) = rt.app.delete_library_item(item.id) {
                                        if !rt.app.is_playing {
                                            rt.media.stop();
                                        }
                                        rt.show_toast(format!(
                                            "Deleted '{}' from Library",
                                            item.title
                                        ));
                                    }
                                }
                            } else if let Some((item, route)) = rt.app.play_library_item_index(idx)
                            {
                                sync_media_preferences(rt);
                                rt.media.start(route.url, None, None);
                                sync_video_window_rect(hwnd, rt);
                                rt.show_toast(format!("Playing in Video Tab: {}", item.title));
                            }
                        }
                        WorkspaceMode::TvGuide => {
                            if let Some(row) = rt.app.tv_guide_rows.get(idx).cloned() {
                                if rt.app.select_channel_by_id(row.channel.id, None).is_some() {
                                    sync_media_preferences(rt);
                                    rt.media.start_routes(
                                        rt.app.active_routes.clone(),
                                        rt.app.active_route_idx,
                                        true,
                                    );
                                }
                            }
                        }
                        WorkspaceMode::Shares => {
                            if del_rect.contains(mx, my) {
                                if let Some(share) = rt.app.shares.get(idx).cloned() {
                                    if let Ok(true) = rt.app.delete_share(share.id) {
                                        rt.show_toast(format!("Removed share '{}'", share.name));
                                    }
                                }
                            } else if let Some(share) = rt.app.shares.get(idx).cloned() {
                                let toast = rt.app.store.lock().ok().map(|g| {
                                    match scan_share_into_store(&g, share.id) {
                                        Ok(sum) => format!(
                                            "Scanned '{}' -> {} items",
                                            share.name, sum.items_indexed
                                        ),
                                        Err(e) => format!("Share scan error: {}", e),
                                    }
                                });
                                if let Some(msg) = toast {
                                    rt.show_toast(msg);
                                }
                                rt.app.reload_universal_lists();
                            }
                        }
                        WorkspaceMode::Plugins => {
                            if let Some(p) = rt.app.plugins.get(idx).cloned() {
                                if let Ok(g) = rt.app.store.lock() {
                                    let _ = g.set_plugin_enabled(&p.identifier, !p.enabled);
                                }
                                rt.app.reload_universal_lists();
                                rt.show_toast(format!(
                                    "Plugin '{}' -> {}",
                                    p.name,
                                    if !p.enabled { "ON" } else { "OFF" }
                                ));
                            }
                        }
                        WorkspaceMode::Video | WorkspaceMode::Settings => {}
                    }
                }
            } else if layout.control_bar.contains(mx, my) {
                let is_vod = rt.app.workspace_mode == WorkspaceMode::Video;
                let btns = compute_control_bar_buttons(layout.control_bar, is_vod);
                if btns.scrubber.contains(mx, my) {
                    rt.drag_target = DragTarget::VodScrubber;
                    SetCapture(hwnd);
                    seek_from_scrubber_x(rt, btns.scrubber, mx);
                } else if btns.play.contains(mx, my) {
                    rt.media.set_paused(rt.media.play_requested());
                } else if btns.stop.contains(mx, my) {
                    rt.app.is_playing = false;
                    rt.media.stop();
                    rt.show_toast("Stopped playback".to_string());
                } else if btns.skip_back.contains(mx, my) {
                    rt.media.seek_relative_ms(-10_000);
                    rt.show_toast("Rewound 10s".to_string());
                } else if btns.skip_fwd.contains(mx, my) {
                    rt.media.seek_relative_ms(10_000);
                    rt.show_toast("Skipped +10s".to_string());
                } else if btns.speed.contains(mx, my) {
                    let sp = rt.app.cycle_playback_speed();
                    rt.media.set_playback_speed(sp);
                    rt.show_toast(format!("Playback Speed: {:.2}x", sp));
                } else if btns.prev.contains(mx, my) {
                    if rt.app.zap_relative(-1).is_some() {
                        sync_media_preferences(rt);
                        rt.media.start_routes(
                            rt.app.active_routes.clone(),
                            rt.app.active_route_idx,
                            true,
                        );
                    }
                } else if btns.next.contains(mx, my) {
                    if rt.app.zap_relative(1).is_some() {
                        sync_media_preferences(rt);
                        rt.media.start_routes(
                            rt.app.active_routes.clone(),
                            rt.app.active_route_idx,
                            true,
                        );
                    }
                } else if btns.resolution.contains(mx, my) {
                    let next_h = rt.app.cycle_hls_max_height();
                    rt.media.set_hls_max_height(next_h);
                    rt.show_toast(format!(
                        "M3U8 Resolution: {}",
                        format_hls_height_label(next_h)
                    ));
                    rt.restart_current_stream(false);
                } else if btns.audio.contains(mx, my) {
                    let next_idx = (rt.app.hud.audio_track_index + 1) % 8;
                    rt.app.hud.audio_track_index = next_idx;
                    rt.media.select_audio_track(next_idx);
                    rt.show_toast(format!("Audio Track #{}", next_idx + 1));
                } else if btns.cc.contains(mx, my) {
                    cycle_subtitles(rt);
                } else if btns.hud.contains(mx, my) {
                    rt.app.show_hud = !rt.app.show_hud;
                    sync_video_window_rect(hwnd, rt);
                } else if btns.pip.contains(mx, my) {
                    toggle_pip_mini(hwnd, rt);
                } else if btns.fullscreen.contains(mx, my) {
                    let target = !rt.app.is_fullscreen;
                    set_fullscreen_mode(hwnd, rt, target);
                }
                rt.app.is_searching = false;
            } else if !hide_chrome {
                if let Some(epg_r) = layout.epg_panel {
                    if epg_r.contains(mx, my) {
                        let ey = my - (epg_r.y + 48);
                        if ey >= 0 {
                            let idx = (ey / 28) as usize;
                            if let Some(prog) = rt.app.schedule.get(idx).cloned() {
                                if let Some(cu_url) = prog.catchup_url {
                                    let route =
                                        rt.app.open_video_playback(prog.title.clone(), cu_url, None);
                                    sync_media_preferences(rt);
                                    rt.media.start(route.url, None, None);
                                    sync_video_window_rect(hwnd, rt);
                                    rt.show_toast(format!("Catch-up (Video Tab): {}", prog.title));
                                }
                            }
                        }
                    }
                }
                rt.app.is_searching = false;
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
                    if rt.app.workspace_mode == WorkspaceMode::Library {
                        rt.app.reload_universal_lists();
                    } else {
                        rt.app.reload_channels();
                    }
                } else if ch >= 32 {
                    if let Some(c) = char::from_u32(ch as u32) {
                        rt.app.search_query.push(c);
                        if rt.app.workspace_mode == WorkspaceMode::Library {
                            rt.app.reload_universal_lists();
                        } else {
                            rt.app.reload_channels();
                        }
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
                rt.app.reload_universal_lists();
                InvalidateRect(hwnd, ptr::null(), 0);
                return 0;
            }
            if !rt.app.is_searching && w_param == VK_ESCAPE {
                if rt.app.is_fullscreen {
                    set_fullscreen_mode(hwnd, rt, false);
                    InvalidateRect(hwnd, ptr::null(), 0);
                    return 0;
                }
                if rt.app.is_pip_mini {
                    toggle_pip_mini(hwnd, rt);
                    InvalidateRect(hwnd, ptr::null(), 0);
                    return 0;
                }
            }
            if ctrl {
                match w_param as u8 as char {
                    'O' if shift => open_file_dialog_and_ingest(hwnd, rt),
                    'O' | 'V' => import_from_clipboard(hwnd, rt),
                    'G' => {
                        rt.app.show_epg = !rt.app.show_epg;
                        sync_video_window_rect(hwnd, rt);
                    }
                    'I' => {
                        rt.app.show_hud = !rt.app.show_hud;
                        sync_video_window_rect(hwnd, rt);
                    }
                    'P' => toggle_pip_mini(hwnd, rt),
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
                    VK_LEFT if rt.app.workspace_mode == WorkspaceMode::Video => {
                        rt.media.seek_relative_ms(-10_000);
                        rt.show_toast("Rewound 10s".to_string());
                    }
                    VK_RIGHT if rt.app.workspace_mode == WorkspaceMode::Video => {
                        rt.media.seek_relative_ms(10_000);
                        rt.show_toast("Skipped +10s".to_string());
                    }
                    VK_DELETE if rt.app.workspace_mode == WorkspaceMode::Library => {
                        if let Some(item) = rt
                            .app
                            .media_items
                            .get(rt.app.channel_scroll)
                            .cloned()
                        {
                            if let Ok(true) = rt.app.delete_library_item(item.id) {
                                if !rt.app.is_playing {
                                    rt.media.stop();
                                }
                                rt.show_toast(format!("Deleted '{}' from Library", item.title));
                            }
                        }
                    }
                    VK_UP if rt.app.workspace_mode == WorkspaceMode::LiveTv => {
                        if rt.app.zap_relative(-1).is_some() {
                            sync_media_preferences(rt);
                            rt.media.start_routes(
                                rt.app.active_routes.clone(),
                                rt.app.active_route_idx,
                                true,
                            );
                        }
                    }
                    VK_DOWN if rt.app.workspace_mode == WorkspaceMode::LiveTv => {
                        if rt.app.zap_relative(1).is_some() {
                            sync_media_preferences(rt);
                            rt.media.start_routes(
                                rt.app.active_routes.clone(),
                                rt.app.active_route_idx,
                                true,
                            );
                        }
                    }
                    VK_SPACE => {
                        rt.media.set_paused(rt.media.play_requested());
                    }
                    VK_F11 => {
                        let target = !rt.app.is_fullscreen;
                        set_fullscreen_mode(hwnd, rt, target);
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
            sync_video_window_rect(hwnd, rt);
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
            KillTimer(hwnd, 1);
            rt.app
                .set_send_to_tv_enabled(false, default_windows_inbox_dir());
            rt.app.set_mcp_enabled(false);
            rt.media.stop();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w_param, l_param),
    }
}

unsafe fn paint_workspace(hdc: HDC, rt: &mut WinRuntime, w: i32, h: i32) {
    let hide_chrome = rt.app.is_fullscreen || rt.app.is_pip_mini;
    let (stats_lines, stats_sz) = rt.current_stats_lines_and_size();
    let layout = compute_workspace_layout_for_mode(
        w,
        h,
        rt.app.workspace_mode,
        hide_chrome,
        rt.app.show_epg,
        rt.app.sidebar_width,
        rt.app.channel_pane_width,
        stats_sz,
    );
    let pal = theme_palette(&rt.app.theme_mode);
    let hx = rt.hover_pt.x;
    let hy = rt.hover_pt.y;

    fill_solid(hdc, RectI32 { x: 0, y: 0, w, h }, pal.window_bg);

    if !hide_chrome {
        // 0. WinUI 3 Top Navigation Bar with Fluent 3px Accent Pill Indicator
        fill_solid(hdc, layout.tab_bar, pal.tabbar_bg);
        fill_solid(
            hdc,
            RectI32 {
                x: 0,
                y: layout.tab_bar.h - 1,
                w: layout.tab_bar.w,
                h: 1,
            },
            pal.divider,
        );

        for (i, (mode, label)) in TABS.iter().enumerate() {
            let r = RectI32 {
                x: 10 + (i as i32) * 92,
                y: 5,
                w: 88,
                h: 30,
            };
            let is_active = rt.app.workspace_mode == *mode;
            let is_hover = r.contains(hx, hy);
            if is_active {
                fill_round_rect(hdc, r, 6, pal.card_sel_bg, Some(pal.card_border));
                let pill = RectI32 {
                    x: r.x + 22,
                    y: r.y + r.h - 3,
                    w: r.w - 44,
                    h: 3,
                };
                fill_round_rect(hdc, pill, 2, pal.accent_pill, None);
            } else if is_hover {
                fill_round_rect(hdc, r, 6, pal.card_hover_bg, None);
            }
            let badge_label = if *mode == WorkspaceMode::Video && rt.app.active_media_title.is_some()
            {
                "● Video"
            } else {
                *label
            };
            draw_text_aligned(
                hdc,
                if is_active { rt.font_bold } else { rt.font_body },
                badge_label,
                r,
                if is_active {
                    pal.text_primary
                } else {
                    pal.text_secondary
                },
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
            );
        }

        let hdr = compute_header_actions(layout.tab_bar);
        let draw_hdr_btn = |r: RectI32, txt: &str, primary: bool| {
            let hovered = r.contains(hx, hy);
            let bg = if primary {
                pal.accent
            } else if hovered {
                pal.card_hover_bg
            } else {
                pal.card_bg
            };
            fill_round_rect(
                hdc,
                r,
                6,
                bg,
                if primary { None } else { Some(pal.card_border) },
            );
            draw_text_aligned(
                hdc,
                rt.font_bold,
                txt,
                r,
                if primary {
                    rgb(255, 255, 255)
                } else {
                    pal.text_primary
                },
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
            );
        };
        draw_hdr_btn(hdr.open_file, "+ Open File", true);
        draw_hdr_btn(hdr.clipboard, "Clipboard", false);
        draw_hdr_btn(hdr.pip, "PiP", false);

        // 1. WinUI 3 Resizable NavigationView Sidebar
        fill_solid(hdc, layout.sidebar, pal.sidebar_bg);
        let sy0 = layout.sidebar.y;
        let sb_inner_w = (layout.sidebar.w - 24).max(80);
        draw_text_line(
            hdc,
            rt.font_title,
            "Ferrite",
            RectI32 {
                x: 16,
                y: sy0 + 10,
                w: sb_inner_w,
                h: 28,
            },
            pal.text_primary,
        );
        draw_text_aligned(
            hdc,
            rt.font_caption,
            "WinUI 3",
            RectI32 {
                x: 16,
                y: sy0 + 14,
                w: sb_inner_w,
                h: 20,
            },
            pal.text_secondary,
            DT_SINGLELINE | DT_RIGHT | DT_VCENTER | DT_NOPREFIX,
        );

        let open_btn = RectI32 {
            x: 12,
            y: sy0 + 46,
            w: sb_inner_w,
            h: 30,
        };
        fill_round_rect(hdc, open_btn, 6, pal.accent, None);
        draw_text_aligned(
            hdc,
            rt.font_bold,
            "+ Open Video / M3U8",
            open_btn,
            rgb(255, 255, 255),
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        let mcp_btn = RectI32 {
            x: 12,
            y: sy0 + 82,
            w: sb_inner_w,
            h: 28,
        };
        let mcp_bg = if rt.app.mcp_enabled {
            rgb(20, 83, 45)
        } else if mcp_btn.contains(hx, hy) {
            pal.card_hover_bg
        } else {
            pal.card_bg
        };
        let mcp_fg = if rt.app.mcp_enabled {
            rgb(187, 247, 208)
        } else {
            pal.text_secondary
        };
        let mcp_lbl = if rt.app.mcp_enabled {
            format!("● MCP ON (:{} /mcp)", rt.app.mcp_port)
        } else {
            "○ MCP Server: OFF".to_string()
        };
        fill_round_rect(hdc, mcp_btn, 6, mcp_bg, Some(pal.card_border));
        draw_text_aligned(
            hdc,
            rt.font_mono,
            &mcp_lbl,
            mcp_btn,
            mcp_fg,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        let draw_nav_item = |y: i32, text: &str, selected: bool, tint: Option<DWORD>| {
            let item_r = RectI32 {
                x: 8,
                y,
                w: (layout.sidebar.w - 16).max(60),
                h: 28,
            };
            if selected {
                fill_round_rect(hdc, item_r, 6, pal.card_sel_bg, None);
                fill_round_rect(
                    hdc,
                    RectI32 {
                        x: item_r.x + 2,
                        y: item_r.y + 6,
                        w: 3,
                        h: 16,
                    },
                    2,
                    pal.accent_pill,
                    None,
                );
            } else if item_r.contains(hx, hy) {
                fill_round_rect(hdc, item_r, 6, pal.card_hover_bg, None);
            }
            draw_text_line(
                hdc,
                if selected { rt.font_bold } else { rt.font_body },
                text,
                RectI32 {
                    x: 20,
                    y,
                    w: (layout.sidebar.w - 28).max(40),
                    h: 28,
                },
                tint.unwrap_or(if selected {
                    pal.text_primary
                } else {
                    pal.text_secondary
                }),
            );
        };

        let mut sy = sy0 + 122;
        draw_nav_item(
            sy,
            "All Channels",
            rt.app.filter == SidebarFilter::All,
            None,
        );
        sy += 32;
        draw_nav_item(
            sy,
            "★ Favorites",
            rt.app.filter == SidebarFilter::Favorites,
            Some(rgb(250, 204, 21)),
        );
        sy += 34;

        for grp in &rt.app.groups {
            if sy + 28 > h {
                break;
            }
            let selected = rt.app.filter == SidebarFilter::Group(grp.name.clone());
            let label = format!("{} ({})", grp.name, grp.channel_count);
            draw_nav_item(sy, &label, selected, None);
            sy += 30;
        }

        // Sidebar Resizable Splitter Divider + Fluent Hover Grabber
        let sb_split_active = rt.drag_target == DragTarget::SidebarSplitter
            || layout.sidebar_splitter.contains(hx, hy);
        fill_solid(
            hdc,
            RectI32 {
                x: layout.sidebar.w - 1,
                y: sy0,
                w: if sb_split_active { 2 } else { 1 },
                h: layout.sidebar.h,
            },
            if sb_split_active {
                pal.accent_pill
            } else {
                pal.divider
            },
        );

        // 2. Centered & Clamped WinUI 3 Settings Workspace OR List Pane
        if rt.app.workspace_mode == WorkspaceMode::Settings {
            paint_clamped_settings_workspace(hdc, rt, &layout, &pal);
            return;
        } else if layout.channel_list.w > 0 {
            paint_list_pane(hdc, rt, &layout, &pal, h);
        }
    }

    // 3. Video Stage (Live TV or Dedicated Video VOD Tab)
    fill_solid(hdc, layout.video_stage, pal.stage_bg);
    if !rt.app.hud.has_video_output() {
        let empty_heading = if rt.app.workspace_mode == WorkspaceMode::Video {
            rt.app
                .active_media_title
                .as_deref()
                .unwrap_or("Video Player Ready")
        } else if rt.app.selected_channel_id.is_none() {
            "Select a Live TV channel or click + Open File (.m3u8 / Video)"
        } else {
            "Connecting to broadcast stream…"
        };
        draw_text_aligned(
            hdc,
            rt.font_title,
            empty_heading,
            RectI32 {
                x: layout.video_stage.x + 24,
                y: layout.video_stage.y + layout.video_stage.h / 2 - 24,
                w: layout.video_stage.w - 48,
                h: 28,
            },
            pal.text_primary,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        let hint = if rt.app.workspace_mode == WorkspaceMode::Video {
            "Play any Library video, open a local video / .m3u8 stream, or scrub timeline below"
        } else {
            "Videos open in the dedicated Video tab · Drag sidebar border to resize"
        };
        draw_text_aligned(
            hdc,
            rt.font_body,
            hint,
            RectI32 {
                x: layout.video_stage.x + 24,
                y: layout.video_stage.y + layout.video_stage.h / 2 + 8,
                w: layout.video_stage.w - 48,
                h: 22,
            },
            rgb(148, 163, 184),
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }

    // 3a. Live Subtitle Caption Box
    if rt.app.subtitles_enabled
        && !rt.app.hud.active_subtitle.is_empty()
        && rt.app.hud.engine_label != "IDLE"
        && !rt.app.hud.engine_label.starts_with("LIBMPV")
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
            let max_chars = sub_lines
                .iter()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(10);
            let char_px = (10.5 * rt.app.subtitle_scale.clamp(0.6, 2.2)).round() as i32;
            let box_w = if rt.app.subtitle_style == "cinema" {
                (layout.video_stage.w - 32).max(200)
            } else {
                ((max_chars as i32) * char_px + 44)
                    .clamp(180, (layout.video_stage.w - 48).max(180))
            };
            let box_x = layout.video_stage.x + (layout.video_stage.w - box_w) / 2;
            let box_y = match rt.app.subtitle_position.as_str() {
                "top" => {
                    let top_min = if rt.app.show_hud {
                        layout.hud_box.y + layout.hud_box.h + 8
                    } else {
                        layout.video_stage.y + 12
                    };
                    top_min.min(layout.control_bar.y - box_h - 8)
                }
                "middle" if !rt.app.hud.has_video_output() => {
                    layout.video_stage.y + (layout.video_stage.h - box_h) / 2
                }
                _ => (layout.control_bar.y - box_h - 8).max(layout.video_stage.y + 12),
            };
            let text_col = parse_hex_colorref(&rt.app.subtitle_color);

            if rt.app.subtitle_style == "boxed" || rt.app.subtitle_style == "cinema" {
                fill_round_rect(
                    hdc,
                    RectI32 {
                        x: box_x,
                        y: box_y,
                        w: box_w,
                        h: box_h,
                    },
                    8,
                    rgb(10, 14, 22),
                    Some(rgb(45, 55, 72)),
                );
            }
            for (idx, line) in sub_lines.iter().enumerate() {
                let r = RectI32 {
                    x: box_x + 12,
                    y: box_y + 7 + (idx as i32) * line_h,
                    w: box_w - 24,
                    h: line_h,
                };
                let flags = DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
                if rt.app.subtitle_style == "outline" {
                    for (dx, dy) in [(-2, 0), (2, 0), (0, -2), (0, 2), (-1, -1), (1, 1)] {
                        draw_text_aligned(
                            hdc,
                            rt.font_subtitle,
                            line,
                            RectI32 {
                                x: r.x + dx,
                                y: r.y + dy,
                                w: r.w,
                                h: r.h,
                            },
                            rgb(0, 0, 0),
                            flags,
                        );
                    }
                } else if rt.app.subtitle_style == "shadow" {
                    draw_text_aligned(
                        hdc,
                        rt.font_subtitle,
                        line,
                        RectI32 {
                            x: r.x + 2,
                            y: r.y + 2,
                            w: r.w,
                            h: r.h,
                        },
                        rgb(0, 0, 0),
                        flags,
                    );
                }
                draw_text_aligned(hdc, rt.font_subtitle, line, r, text_col, flags);
            }
        }
    }

    // 3b. WinUI 3 InfoBar Toast Banner
    let banner_msg = rt
        .ui_toast
        .as_ref()
        .map(|(m, _)| m.as_str())
        .or(rt.app.hud.status_banner.as_deref());
    if let Some(msg) = banner_msg {
        let max_bw = (layout.video_stage.w - layout.hud_box.w - 36).max(200);
        let bw = max_bw.clamp(200, 460);
        let br = RectI32 {
            x: layout.video_stage.x + 12,
            y: layout.video_stage.y + 12,
            w: bw,
            h: 30,
        };
        fill_round_rect(hdc, br, 6, rgb(22, 34, 62), Some(pal.accent));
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

    // 4. WinUI 3 Interactive Transport Control Bar (auto-hides in fullscreen after 3s mouse idle)
    if !(rt.app.is_fullscreen && rt.hud_auto_hidden) {
        paint_transport_bar(hdc, rt, &layout, &pal);
    }

    // 5. EPG & Catch-up Panel (Live TV)
    if let Some(epg_r) = layout.epg_panel {
        fill_solid(hdc, epg_r, pal.sidebar_bg);
        fill_solid(
            hdc,
            RectI32 {
                x: epg_r.x,
                y: epg_r.y,
                w: 1,
                h: epg_r.h,
            },
            pal.divider,
        );
        draw_text_line(
            hdc,
            rt.font_section,
            "Programme Guide & Catch-up",
            RectI32 {
                x: epg_r.x + 14,
                y: epg_r.y + 12,
                w: epg_r.w - 28,
                h: 24,
            },
            pal.text_primary,
        );
        let mut ey = epg_r.y + 48;
        for p in &rt.app.schedule {
            if ey + 30 > h {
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
                    pal.accent_pill
                } else {
                    pal.text_secondary
                },
            );
            ey += 28;
        }
    }

    // 6. Compact, Content-Hugging, Line-Wrapping Local Statistics Pane (Zero Telemetry)
    if rt.app.show_hud && rt.app.hud.engine_label != "IDLE" && !stats_lines.is_empty() {
        fill_round_rect(
            hdc,
            layout.hud_box,
            8,
            pal.hud_bg,
            Some(rgb(64, 72, 88)),
        );
        for (i, line) in stats_lines.iter().enumerate() {
            let ly = layout.hud_box.y + 8 + (i as i32) * 17;
            if ly + 16 > layout.hud_box.y + layout.hud_box.h {
                break;
            }
            let col = if i == 0 {
                rgb(74, 222, 128)
            } else if line.starts_with("INCOM") || line.starts_with("FORMAT") {
                rgb(125, 211, 252)
            } else {
                rgb(226, 232, 240)
            };
            draw_text_line(
                hdc,
                rt.font_mono,
                line,
                RectI32 {
                    x: layout.hud_box.x + 10,
                    y: ly,
                    w: layout.hud_box.w - 20,
                    h: 16,
                },
                col,
            );
        }
    }
}

unsafe fn paint_list_pane(
    hdc: HDC,
    rt: &mut WinRuntime,
    layout: &WorkspaceLayout,
    pal: &WinThemePalette,
    h: i32,
) {
    let hx = rt.hover_pt.x;
    let hy = rt.hover_pt.y;
    fill_solid(hdc, layout.channel_list, pal.list_bg);

    let ly0 = layout.channel_list.y;
    let search_rect = RectI32 {
        x: layout.channel_list.x + 10,
        y: ly0 + 8,
        w: layout.channel_list.w - 20,
        h: 30,
    };
    fill_round_rect(
        hdc,
        search_rect,
        6,
        pal.card_bg,
        Some(if rt.app.is_searching {
            pal.accent_pill
        } else {
            pal.card_border
        }),
    );
    let placeholder = match rt.app.workspace_mode {
        WorkspaceMode::LiveTv => "Search Live TV channels (Ctrl+F)…",
        WorkspaceMode::Library => "Search Video & M3U8 Library (Ctrl+F)…",
        WorkspaceMode::TvGuide => "2D TV Guide (click row to tune)",
        WorkspaceMode::Shares => "Files & Shares (click to scan, ✕ to remove)",
        WorkspaceMode::Plugins => "Plugins (click card to toggle)",
        _ => "",
    };
    let search_text = if rt.app.search_query.is_empty() {
        placeholder
    } else {
        &rt.app.search_query
    };
    draw_text_line(
        hdc,
        rt.font_body,
        search_text,
        RectI32 {
            x: search_rect.x + 10,
            y: search_rect.y,
            w: search_rect.w - 20,
            h: search_rect.h,
        },
        if rt.app.search_query.is_empty() {
            pal.text_secondary
        } else {
            pal.text_primary
        },
    );

    // Filter chip bar for M3U8 / protocol / Library filtering + Clear All
    let mut cy = ly0 + 48;
    if rt.app.workspace_mode == WorkspaceMode::LiveTv {
        let mut cx = layout.channel_list.x + 10;
        for (code, lbl) in &LIVETV_STREAM_CHIPS {
            let cw = (lbl.chars().count() as i32 * 7 + 18).max(42);
            if cx + cw > layout.channel_list.x + layout.channel_list.w - 8 {
                break;
            }
            let chip_r = RectI32 {
                x: cx,
                y: ly0 + 44,
                w: cw,
                h: 24,
            };
            let active = rt.app.stream_filter == *code;
            fill_round_rect(
                hdc,
                chip_r,
                12,
                if active {
                    pal.accent
                } else if chip_r.contains(hx, hy) {
                    pal.card_hover_bg
                } else {
                    pal.card_bg
                },
                if active { None } else { Some(pal.card_border) },
            );
            draw_text_aligned(
                hdc,
                if active { rt.font_bold } else { rt.font_caption },
                lbl,
                chip_r,
                if active {
                    rgb(255, 255, 255)
                } else {
                    pal.text_secondary
                },
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
            );
            cx += cw + 5;
        }
        cy = ly0 + 76;
    } else if rt.app.workspace_mode == WorkspaceMode::Library {
        let clear_r = RectI32 {
            x: layout.channel_list.x + layout.channel_list.w - 64,
            y: ly0 + 44,
            w: 54,
            h: 24,
        };
        let mut cx = layout.channel_list.x + 10;
        for (code, lbl) in &LIBRARY_FILTER_CHIPS {
            let cw = (lbl.chars().count() as i32 * 7 + 18).max(42);
            if cx + cw > clear_r.x - 4 {
                break;
            }
            let chip_r = RectI32 {
                x: cx,
                y: ly0 + 44,
                w: cw,
                h: 24,
            };
            let active = rt.app.library_filter == *code;
            fill_round_rect(
                hdc,
                chip_r,
                12,
                if active {
                    pal.accent
                } else if chip_r.contains(hx, hy) {
                    pal.card_hover_bg
                } else {
                    pal.card_bg
                },
                if active { None } else { Some(pal.card_border) },
            );
            draw_text_aligned(
                hdc,
                if active { rt.font_bold } else { rt.font_caption },
                lbl,
                chip_r,
                if active {
                    rgb(255, 255, 255)
                } else {
                    pal.text_secondary
                },
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
            );
            cx += cw + 5;
        }
        if !rt.app.media_items.is_empty() {
            fill_round_rect(
                hdc,
                clear_r,
                6,
                if clear_r.contains(hx, hy) {
                    pal.danger
                } else {
                    pal.card_bg
                },
                Some(pal.danger),
            );
            draw_text_aligned(
                hdc,
                rt.font_caption,
                "Clear",
                clear_r,
                if clear_r.contains(hx, hy) {
                    rgb(255, 255, 255)
                } else {
                    pal.danger
                },
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
            );
        }
        cy = ly0 + 76;
    }

    let now_ts = WinAppState::unix_now();
    match rt.app.workspace_mode {
        WorkspaceMode::LiveTv => {
            for ch in rt.app.channels.iter().skip(rt.app.channel_scroll) {
                if cy + 44 > h {
                    break;
                }
                let card_r = RectI32 {
                    x: layout.channel_list.x + 8,
                    y: cy,
                    w: layout.channel_list.w - 16,
                    h: 44,
                };
                let is_cur = rt.app.selected_channel_id == Some(ch.id);
                if is_cur {
                    fill_round_rect(hdc, card_r, 6, pal.card_sel_bg, Some(pal.accent));
                    fill_round_rect(
                        hdc,
                        RectI32 {
                            x: card_r.x + 2,
                            y: card_r.y + 10,
                            w: 3,
                            h: 24,
                        },
                        2,
                        pal.accent_pill,
                        None,
                    );
                } else if card_r.contains(hx, hy) {
                    fill_round_rect(hdc, card_r, 6, pal.card_hover_bg, None);
                }
                let proto = ferrite_core::classify_stream_protocol(&ch.active_url).to_uppercase();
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
                        x: card_r.x + 12,
                        y: cy + 3,
                        w: card_r.w - 62,
                        h: 20,
                    },
                    pal.text_primary,
                );
                draw_text_aligned(
                    hdc,
                    rt.font_caption,
                    &proto,
                    RectI32 {
                        x: card_r.x + card_r.w - 50,
                        y: cy + 4,
                        w: 42,
                        h: 18,
                    },
                    pal.accent_pill,
                    DT_SINGLELINE | DT_RIGHT | DT_VCENTER | DT_NOPREFIX,
                );
                let sub = if let Some(np) = rt.app.now_playing.get(&ch.id) {
                    let pct = np.progress(now_ts);
                    let bar_w = ((card_r.w - 24) as f64 * pct) as i32;
                    fill_solid(
                        hdc,
                        RectI32 {
                            x: card_r.x + 12,
                            y: cy + 40,
                            w: bar_w.max(2),
                            h: 2,
                        },
                        pal.accent_pill,
                    );
                    np.title.as_str()
                } else {
                    ch.group_name.as_str()
                };
                draw_text_line(
                    hdc,
                    rt.font_caption,
                    sub,
                    RectI32 {
                        x: card_r.x + 12,
                        y: cy + 22,
                        w: card_r.w - 24,
                        h: 16,
                    },
                    pal.text_secondary,
                );
                cy += 48;
            }
        }
        WorkspaceMode::Library => {
            for item in rt.app.media_items.iter().skip(rt.app.channel_scroll) {
                if cy + 44 > h {
                    break;
                }
                let card_r = RectI32 {
                    x: layout.channel_list.x + 8,
                    y: cy,
                    w: layout.channel_list.w - 16,
                    h: 44,
                };
                let is_cur = rt.app.active_media_item_id == Some(item.id);
                fill_round_rect(
                    hdc,
                    card_r,
                    6,
                    if is_cur {
                        pal.card_sel_bg
                    } else if card_r.contains(hx, hy) {
                        pal.card_hover_bg
                    } else {
                        pal.card_bg
                    },
                    Some(if is_cur { pal.accent } else { pal.card_border }),
                );
                let yr = item.year.map(|y| format!(" ({})", y)).unwrap_or_default();
                let ext = item
                    .container_ext
                    .as_deref()
                    .unwrap_or("VIDEO")
                    .to_uppercase();
                let hdr = item.hdr_tag.as_deref().unwrap_or("");
                draw_text_line(
                    hdc,
                    rt.font_bold,
                    &format!("▶ {}{}", item.title, yr),
                    RectI32 {
                        x: card_r.x + 10,
                        y: cy + 3,
                        w: card_r.w - 48,
                        h: 20,
                    },
                    pal.text_primary,
                );
                draw_text_line(
                    hdc,
                    rt.font_caption,
                    &format!("{}  {} · Opens in Video Tab", ext, hdr),
                    RectI32 {
                        x: card_r.x + 10,
                        y: cy + 22,
                        w: card_r.w - 48,
                        h: 16,
                    },
                    pal.text_secondary,
                );
                // Explicit per-item Delete button
                let del_r = RectI32 {
                    x: layout.channel_list.x + layout.channel_list.w - 38,
                    y: cy + 9,
                    w: 26,
                    h: 26,
                };
                let del_hov = del_r.contains(hx, hy);
                fill_round_rect(
                    hdc,
                    del_r,
                    6,
                    if del_hov { pal.danger } else { pal.list_bg },
                    Some(if del_hov { pal.danger } else { pal.card_border }),
                );
                draw_text_aligned(
                    hdc,
                    rt.font_bold,
                    "✕",
                    del_r,
                    if del_hov {
                        rgb(255, 255, 255)
                    } else {
                        pal.danger
                    },
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
                );
                cy += 48;
            }
        }
        WorkspaceMode::TvGuide => {
            for row in rt.app.tv_guide_rows.iter().skip(rt.app.channel_scroll) {
                if cy + 44 > h {
                    break;
                }
                let card_r = RectI32 {
                    x: layout.channel_list.x + 8,
                    y: cy,
                    w: layout.channel_list.w - 16,
                    h: 44,
                };
                fill_round_rect(
                    hdc,
                    card_r,
                    6,
                    if card_r.contains(hx, hy) {
                        pal.card_hover_bg
                    } else {
                        pal.card_bg
                    },
                    Some(pal.card_border),
                );
                draw_text_line(
                    hdc,
                    rt.font_bold,
                    &row.channel.name,
                    RectI32 {
                        x: card_r.x + 10,
                        y: cy + 3,
                        w: card_r.w - 20,
                        h: 20,
                    },
                    pal.text_primary,
                );
                let slots = if row.programmes.is_empty() {
                    "No schedule".to_string()
                } else {
                    row.programmes
                        .iter()
                        .take(2)
                        .map(|p| format!("{} {}", format_hhmm(p.start_ts), p.title))
                        .collect::<Vec<_>>()
                        .join(" · ")
                };
                draw_text_line(
                    hdc,
                    rt.font_caption,
                    &slots,
                    RectI32 {
                        x: card_r.x + 10,
                        y: cy + 22,
                        w: card_r.w - 20,
                        h: 16,
                    },
                    pal.text_secondary,
                );
                cy += 48;
            }
        }
        WorkspaceMode::Shares => {
            for s in rt.app.shares.iter().skip(rt.app.channel_scroll) {
                if cy + 44 > h {
                    break;
                }
                let card_r = RectI32 {
                    x: layout.channel_list.x + 8,
                    y: cy,
                    w: layout.channel_list.w - 16,
                    h: 44,
                };
                fill_round_rect(
                    hdc,
                    card_r,
                    6,
                    if card_r.contains(hx, hy) {
                        pal.card_hover_bg
                    } else {
                        pal.card_bg
                    },
                    Some(pal.card_border),
                );
                draw_text_line(
                    hdc,
                    rt.font_bold,
                    &format!("[{}] {}", s.protocol.to_uppercase(), s.name),
                    RectI32 {
                        x: card_r.x + 10,
                        y: cy + 3,
                        w: card_r.w - 46,
                        h: 20,
                    },
                    pal.text_primary,
                );
                draw_text_line(
                    hdc,
                    rt.font_caption,
                    &format!("{} items · {}", s.item_count, s.endpoint_url),
                    RectI32 {
                        x: card_r.x + 10,
                        y: cy + 22,
                        w: card_r.w - 46,
                        h: 16,
                    },
                    pal.text_secondary,
                );
                let del_r = RectI32 {
                    x: layout.channel_list.x + layout.channel_list.w - 38,
                    y: cy + 9,
                    w: 26,
                    h: 26,
                };
                let del_hov = del_r.contains(hx, hy);
                fill_round_rect(
                    hdc,
                    del_r,
                    6,
                    if del_hov { pal.danger } else { pal.list_bg },
                    Some(if del_hov { pal.danger } else { pal.card_border }),
                );
                draw_text_aligned(
                    hdc,
                    rt.font_bold,
                    "✕",
                    del_r,
                    if del_hov {
                        rgb(255, 255, 255)
                    } else {
                        pal.danger
                    },
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
                );
                cy += 48;
            }
        }
        WorkspaceMode::Plugins => {
            for p in rt.app.plugins.iter().skip(rt.app.channel_scroll) {
                if cy + 44 > h {
                    break;
                }
                let card_r = RectI32 {
                    x: layout.channel_list.x + 8,
                    y: cy,
                    w: layout.channel_list.w - 16,
                    h: 44,
                };
                fill_round_rect(
                    hdc,
                    card_r,
                    6,
                    if card_r.contains(hx, hy) {
                        pal.card_hover_bg
                    } else {
                        pal.card_bg
                    },
                    Some(pal.card_border),
                );
                draw_text_line(
                    hdc,
                    rt.font_bold,
                    &format!("{} v{}", p.name, p.version),
                    RectI32 {
                        x: card_r.x + 10,
                        y: cy + 3,
                        w: card_r.w - 60,
                        h: 20,
                    },
                    pal.text_primary,
                );
                draw_text_line(
                    hdc,
                    rt.font_caption,
                    &p.description,
                    RectI32 {
                        x: card_r.x + 10,
                        y: cy + 22,
                        w: card_r.w - 60,
                        h: 16,
                    },
                    pal.text_secondary,
                );
                draw_fluent_toggle_switch(
                    hdc,
                    RectI32 {
                        x: card_r.x + card_r.w - 50,
                        y: cy + 10,
                        w: 40,
                        h: 24,
                    },
                    p.enabled,
                    pal,
                );
                cy += 48;
            }
        }
        WorkspaceMode::Video | WorkspaceMode::Settings => {}
    }

    // List Splitter Divider
    let list_split_active =
        rt.drag_target == DragTarget::ListSplitter || layout.list_splitter.contains(hx, hy);
    fill_solid(
        hdc,
        RectI32 {
            x: layout.channel_list.x + layout.channel_list.w - 1,
            y: ly0,
            w: if list_split_active { 2 } else { 1 },
            h: layout.channel_list.h,
        },
        if list_split_active {
            pal.accent_pill
        } else {
            pal.divider
        },
    );
}

unsafe fn paint_clamped_settings_workspace(
    hdc: HDC,
    rt: &mut WinRuntime,
    layout: &WorkspaceLayout,
    pal: &WinThemePalette,
) {
    let hx = rt.hover_pt.x;
    let hy = rt.hover_pt.y;
    fill_solid(hdc, layout.channel_list, pal.window_bg);

    let box_r = layout.settings_container;
    draw_text_line(
        hdc,
        rt.font_title,
        "Settings",
        RectI32 {
            x: box_r.x,
            y: box_r.y,
            w: box_r.w,
            h: 28,
        },
        pal.text_primary,
    );
    draw_text_line(
        hdc,
        rt.font_caption,
        "WinUI 3 Responsive Preferences · Clamped readable width · Scroll with mouse wheel",
        RectI32 {
            x: box_r.x,
            y: box_r.y + 28,
            w: box_r.w,
            h: 18,
        },
        pal.text_secondary,
    );

    let bp = default_windows_backup_path();
    let bp_disp = bp.to_string_lossy();
    let rows = rt
        .app
        .settings_rows(WinHybridMediaController::mpv_available(), &bp_disp);

    rt.settings_card_rects.clear();
    let two_cols = box_r.w >= 660;
    let col_gap = 12;
    let col_w = if two_cols {
        (box_r.w - col_gap) / 2
    } else {
        box_r.w
    };
    let card_h = 50;
    let row_gap = 8;
    let start_y = box_r.y + 54;
    let max_y = box_r.y + box_r.h;

    let start_idx = if two_cols {
        (rt.app.channel_scroll / 2) * 2
    } else {
        rt.app.channel_scroll
    };

    for (vis_i, (row_idx, raw_line)) in rows.iter().enumerate().skip(start_idx).enumerate() {
        let grid_row = if two_cols { vis_i / 2 } else { vis_i };
        let grid_col = if two_cols { vis_i % 2 } else { 0 };
        let cy = start_y + (grid_row as i32) * (card_h + row_gap);
        if cy + card_h > max_y {
            break;
        }
        let cx = box_r.x + (grid_col as i32) * (col_w + col_gap);
        let card_r = RectI32 {
            x: cx,
            y: cy,
            w: col_w,
            h: card_h,
        };
        rt.settings_card_rects.push((row_idx, card_r));

        let hovered = card_r.contains(hx, hy);
        fill_round_rect(
            hdc,
            card_r,
            8,
            if hovered {
                pal.card_hover_bg
            } else {
                pal.card_bg
            },
            Some(pal.card_border),
        );

        let trimmed = raw_line
            .split_once(". ")
            .map(|(_, rest)| rest)
            .unwrap_or(raw_line.as_str());
        let (title_str, val_str) = trimmed
            .split_once(" : ")
            .map(|(k, v)| (k.trim(), v.trim()))
            .unwrap_or((trimmed, ""));

        let is_bool_on = val_str == "ON" || val_str.starts_with("ON ");
        let is_bool_off = val_str == "OFF" || val_str.starts_with("OFF ");

        draw_text_line(
            hdc,
            rt.font_bold,
            title_str,
            RectI32 {
                x: card_r.x + 14,
                y: card_r.y + 7,
                w: card_r.w - 110,
                h: 20,
            },
            pal.text_primary,
        );
        draw_text_line(
            hdc,
            rt.font_caption,
            if val_str.is_empty() {
                "Click to run action"
            } else {
                val_str
            },
            RectI32 {
                x: card_r.x + 14,
                y: card_r.y + 27,
                w: card_r.w - 92,
                h: 16,
            },
            pal.text_secondary,
        );

        if is_bool_on || is_bool_off {
            draw_fluent_toggle_switch(
                hdc,
                RectI32 {
                    x: card_r.x + card_r.w - 54,
                    y: card_r.y + 13,
                    w: 40,
                    h: 24,
                },
                is_bool_on,
                pal,
            );
        } else if !val_str.is_empty() && row_idx != 23 && row_idx != 24 && row_idx != 25 {
            let badge_txt = val_str.split_whitespace().next().unwrap_or(val_str);
            let badge_r = RectI32 {
                x: card_r.x + card_r.w - 86,
                y: card_r.y + 13,
                w: 74,
                h: 24,
            };
            fill_round_rect(hdc, badge_r, 6, pal.list_bg, Some(pal.card_border));
            draw_text_aligned(
                hdc,
                rt.font_caption,
                badge_txt,
                badge_r,
                pal.accent_pill,
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
    }
}

unsafe fn paint_transport_bar(
    hdc: HDC,
    rt: &WinRuntime,
    layout: &WorkspaceLayout,
    pal: &WinThemePalette,
) {
    let hx = rt.hover_pt.x;
    let hy = rt.hover_pt.y;
    let is_vod = rt.app.workspace_mode == WorkspaceMode::Video;

    fill_solid(hdc, layout.control_bar, pal.control_bg);
    fill_solid(
        hdc,
        RectI32 {
            x: layout.control_bar.x,
            y: layout.control_bar.y,
            w: layout.control_bar.w,
            h: 1,
        },
        pal.divider,
    );

    let btns = compute_control_bar_buttons(layout.control_bar, is_vod);

    if is_vod && btns.scrubber.w > 0 {
        let track = RectI32 {
            x: btns.scrubber.x,
            y: btns.scrubber.y + 8,
            w: btns.scrubber.w,
            h: 6,
        };
        fill_round_rect(hdc, track, 3, pal.card_bg, Some(pal.card_border));
        let dur = rt.app.hud.duration_ms;
        let pos = rt.app.hud.position_ms;
        let ratio = if dur > 0 {
            (pos as f64 / dur as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fill_w = ((track.w as f64) * ratio).round() as i32;
        if fill_w > 0 {
            fill_round_rect(
                hdc,
                RectI32 {
                    x: track.x,
                    y: track.y,
                    w: fill_w.max(6),
                    h: track.h,
                },
                3,
                pal.accent_pill,
                None,
            );
        }
        let knob_x = (track.x + fill_w - 6).clamp(track.x, track.x + track.w - 12);
        fill_round_rect(
            hdc,
            RectI32 {
                x: knob_x,
                y: track.y - 4,
                w: 14,
                h: 14,
            },
            7,
            rgb(255, 255, 255),
            Some(pal.accent),
        );

        let time_txt = if dur > 0 {
            format!(
                "{} / {}",
                format_duration_mmss(pos),
                format_duration_mmss(dur)
            )
        } else if rt.app.is_playing {
            format!("{} / STREAM", format_duration_mmss(pos))
        } else {
            "00:00 / 00:00".to_string()
        };
        draw_text_aligned(
            hdc,
            rt.font_mono,
            &time_txt,
            btns.time_label,
            pal.text_secondary,
            DT_SINGLELINE | DT_RIGHT | DT_VCENTER | DT_NOPREFIX,
        );
    }

    let draw_btn = |r: RectI32, label: &str, active: bool| {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let hov = r.contains(hx, hy);
        let bg = if active {
            pal.accent
        } else if hov {
            pal.card_hover_bg
        } else {
            pal.card_bg
        };
        fill_round_rect(
            hdc,
            r,
            6,
            bg,
            if active { None } else { Some(pal.card_border) },
        );
        draw_text_aligned(
            hdc,
            rt.font_bold,
            label,
            r,
            if active {
                rgb(255, 255, 255)
            } else {
                pal.text_primary
            },
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    };

    draw_btn(
        btns.play,
        if rt.app.is_playing && rt.app.hud.startup_ms.is_some() {
            "❚❚"
        } else {
            "▶"
        },
        rt.app.is_playing,
    );
    draw_btn(btns.stop, "■", false);
    draw_btn(btns.skip_back, "-10s", false);
    draw_btn(btns.skip_fwd, "+10s", false);
    draw_btn(
        btns.speed,
        &format!("{:.2}x", rt.app.playback_speed).replace(".00x", ".0x"),
        (rt.app.playback_speed - 1.0).abs() > 0.05,
    );
    draw_btn(btns.prev, "↑", false);
    draw_btn(btns.next, "↓", false);
    draw_btn(
        btns.resolution,
        &format!("Res: {}", format_hls_height_label(rt.app.hls_max_height)),
        rt.app.hls_max_height > 0,
    );
    draw_btn(btns.audio, "Audio", false);
    draw_btn(btns.cc, "CC", rt.app.subtitles_enabled);
    draw_btn(btns.hud, "Stats", rt.app.show_hud);
    draw_btn(btns.pip, "PiP", rt.app.is_pip_mini);
    draw_btn(
        btns.fullscreen,
        if rt.app.is_fullscreen {
            "Exit Full Screen"
        } else {
            "Full Screen"
        },
        rt.app.is_fullscreen,
    );

    let cur_name = if is_vod {
        rt.app
            .active_media_title
            .as_deref()
            .unwrap_or("No Video Loaded")
    } else {
        rt.app
            .selected_channel_id
            .and_then(|cid| rt.app.channels.iter().find(|c| c.id == cid))
            .map(|c| c.name.as_str())
            .unwrap_or("No Channel Selected")
    };
    let left_edge = if is_vod {
        btns.speed.x + btns.speed.w
    } else if btns.next.w > 0 {
        btns.next.x + btns.next.w
    } else {
        btns.play.x + btns.play.w
    };
    let right_anchor = if btns.resolution.w > 0 {
        btns.resolution.x
    } else {
        btns.cc.x
    };
    let title_x = left_edge + 12;
    let title_w = right_anchor - title_x - 10;
    if title_w >= 48 {
        let title_y = if is_vod {
            btns.play.y
        } else {
            layout.control_bar.y
        };
        let title_h = if is_vod {
            btns.play.h
        } else {
            layout.control_bar.h
        };
        draw_text_line(
            hdc,
            rt.font_bold,
            cur_name,
            RectI32 {
                x: title_x,
                y: title_y,
                w: title_w,
                h: title_h,
            },
            pal.text_primary,
        );
    }
}
