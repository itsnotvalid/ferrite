// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Native zero-dependency Win32 Dark-Cinema GUI (`user32.dll`, `gdi32.dll`, `dwmapi.dll`)
// for Ferrite on Windows 10/11 x86_64 & ARM64.

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex};

use ferrite_core::build_xtream_api_urls;

use crate::state::{
    compute_workspace_layout, RectI32, SidebarFilter, WinAppState, WinPlaybackHud,
};
use crate::win32_media::WinHybridMediaController;
use crate::win32_net::http_get_bytes;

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
const WM_TIMER: UINT = 0x0113;
const WM_LBUTTONDOWN: UINT = 0x0201;
const WM_MOUSEWHEEL: UINT = 0x020A;

const VK_BACK: WPARAM = 0x08;
const VK_RETURN: WPARAM = 0x0D;
const VK_ESCAPE: WPARAM = 0x1B;
const VK_SPACE: WPARAM = 0x20;
const VK_UP: WPARAM = 0x26;
const VK_DOWN: WPARAM = 0x28;
const VK_CONTROL: i32 = 0x11;
const VK_F11: WPARAM = 0x7A;

const IDC_ARROW: *const u16 = 32512 as *const u16;
const TRANSPARENT: i32 = 1;
const DT_SINGLELINE: UINT = 0x0020;
const DT_VCENTER: UINT = 0x0004;
const DT_END_ELLIPSIS: UINT = 0x8000;
const DT_NOPREFIX: UINT = 0x0800;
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
    if r.w <= 4 || r.h <= 4 || text.is_empty() {
        return;
    }
    let old_font = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    let utf16: Vec<u16> = text.encode_utf16().collect();
    let mut rc = to_win_rect(r);
    DrawTextW(
        hdc,
        utf16.as_ptr(),
        utf16.len() as i32,
        &mut rc,
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    SelectObject(hdc, old_font);
}

struct WinRuntime {
    app: WinAppState,
    shared_hud: Arc<Mutex<WinPlaybackHud>>,
    media: WinHybridMediaController,
    font_title: HFONT,
    font_body: HFONT,
    font_bold: HFONT,
    font_mono: HFONT,
    add_btn_rect: RectI32,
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

pub fn run_windows_app() -> Result<(), String> {
    let db_path = default_windows_db_path();
    let app = WinAppState::open(db_path.as_deref())?;
    let shared_hud = Arc::new(Mutex::new(app.hud.clone()));
    let media = WinHybridMediaController::new(Arc::clone(&shared_hud));

    unsafe {
        let segoe = wide_nul("Segoe UI");
        let consolas = wide_nul("Consolas");
        let font_title = CreateFontW(-20, 0, 0, 0, FW_BOLD, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr());
        let font_bold = CreateFontW(-14, 0, 0, 0, FW_SEMIBOLD, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr());
        let font_body = CreateFontW(-13, 0, 0, 0, FW_REGULAR, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY, 0, segoe.as_ptr());
        let font_mono = CreateFontW(-12, 0, 0, 0, FW_REGULAR, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY, 0, consolas.as_ptr());

        let boxed = Box::new(WinRuntime {
            app,
            shared_hud,
            media,
            font_title,
            font_body,
            font_bold,
            font_mono,
            add_btn_rect: RectI32 { x: 12, y: 52, w: 186, h: 32 },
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
            1360,
            840,
            ptr::null_mut(),
            ptr::null_mut(),
            h_inst,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowExW failed".to_string());
        }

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

unsafe fn import_from_clipboard(hwnd: HWND, rt: &mut WinRuntime) {
    let Some(clip) = read_clipboard_string(hwnd) else {
        rt.app.hud.status_banner = Some("Clipboard is empty".to_string());
        return;
    };
    let trimmed = clip.trim();
    if trimmed.is_empty() {
        return;
    }

    // Supports:
    // 1. Raw `#EXTM3U` or `#genre#` playlist text
    // 2. `xtream://username:password@host:port` quick URI
    // 3. `http(s)://...` M3U playlist or XMLTV `.xml` / `.xml.gz` EPG URL
    if trimmed.starts_with("#EXTM3U") || trimmed.contains("#EXTINF") || trimmed.contains(",#genre#") {
        if let Ok(sum) = rt.app.store.import_playlist_text(None, "Clipboard Playlist", None, trimmed) {
            if let Some(epg_url) = sum.epg_url.as_deref() {
                if let Ok((_, epg_bytes)) = http_get_bytes(epg_url, None, None, 30_000) {
                    let _ = rt.app.store.import_epg_bytes(&epg_bytes, WinAppState::unix_now() - 7 * 86_400);
                }
            }
            rt.app.reload_all();
        }
    } else if let Some(rest) = trimmed.strip_prefix("xtream://") {
        if let Some((creds, host)) = rest.split_once('@') {
            if let Some((user, pass)) = creds.split_once(':') {
                let server = format!("http://{}", host);
                if let Ok((auth_u, cats_u, streams_u, xmltv_u)) = build_xtream_api_urls(&server, user, pass) {
                    let auth = http_get_bytes(&auth_u, None, None, 20_000)
                        .ok()
                        .map(|(_, b)| String::from_utf8_lossy(&b).into_owned());
                    let cats = http_get_bytes(&cats_u, None, None, 25_000)
                        .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
                        .unwrap_or_else(|_| "[]".to_string());
                    if let Ok((_, s_bytes)) = http_get_bytes(&streams_u, None, None, 35_000) {
                        let streams = String::from_utf8_lossy(&s_bytes);
                        if rt
                            .app
                            .store
                            .import_xtream_json(
                                None,
                                "Xtream IPTV",
                                &server,
                                user,
                                pass,
                                auth.as_deref(),
                                &cats,
                                &streams,
                            )
                            .is_ok()
                        {
                            if let Ok((_, epg_bytes)) = http_get_bytes(&xmltv_u, None, None, 35_000) {
                                let _ = rt.app.store.import_epg_bytes(&epg_bytes, WinAppState::unix_now() - 7 * 86_400);
                            }
                            rt.app.reload_all();
                        }
                    }
                }
            }
        }
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        if let Ok((_, bytes)) = http_get_bytes(trimmed, None, None, 25_000) {
            if trimmed.ends_with(".xml") || trimmed.ends_with(".xml.gz") {
                let _ = rt.app.store.import_epg_bytes(&bytes, WinAppState::unix_now() - 7 * 86_400);
                rt.app.reload_all();
            } else {
                let body = String::from_utf8_lossy(&bytes);
                if let Ok(sum) = rt.app.store.import_playlist_text(None, "Imported URL", Some(trimmed), &body) {
                    if let Some(epg_url) = sum.epg_url.as_deref() {
                        if let Ok((_, epg_bytes)) = http_get_bytes(epg_url, None, None, 30_000) {
                            let _ = rt.app.store.import_epg_bytes(&epg_bytes, WinAppState::unix_now() - 7 * 86_400);
                        }
                    }
                    rt.app.reload_all();
                }
            }
        }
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
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_TIMER => {
            if let Ok(h) = rt.shared_hud.lock() {
                rt.app.hud = h.clone();
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((w_param >> 16) as i16) as i32;
            if delta < 0 && rt.app.channel_scroll + 1 < rt.app.channels.len() {
                rt.app.channel_scroll = (rt.app.channel_scroll + 3).min(rt.app.channels.len().saturating_sub(1));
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
            } else if !rt.app.is_fullscreen && layout.sidebar.contains(mx, my) {
                let rel_y = my - 104;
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
                    if let Some((_, route)) = rt.app.select_channel_index(idx) {
                        rt.media.start(route.url, route.user_agent, route.referer);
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
                    'M' => rt.app.is_multiview = !rt.app.is_multiview,
                    'F' => rt.app.is_searching = true,
                    _ => {}
                }
            } else {
                match w_param {
                    VK_UP => {
                        if let Some((_, route)) = rt.app.zap_relative(-1) {
                            rt.media.start(route.url, route.user_agent, route.referer);
                        }
                    }
                    VK_DOWN => {
                        if let Some((_, route)) = rt.app.zap_relative(1) {
                            rt.media.start(route.url, route.user_agent, route.referer);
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
            rt.media.stop();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w_param, l_param),
    }
}

unsafe fn paint_workspace(hdc: HDC, rt: &WinRuntime, w: i32, h: i32) {
    let layout = compute_workspace_layout(w, h, rt.app.is_fullscreen, rt.app.show_epg);

    // Clear canvas
    fill_solid(hdc, RectI32 { x: 0, y: 0, w, h }, rgb(9, 11, 17));

    if !rt.app.is_fullscreen {
        // 1. Sidebar
        fill_solid(hdc, layout.sidebar, rgb(14, 18, 28));
        draw_text_line(
            hdc,
            rt.font_title,
            "Ferrite",
            RectI32 { x: 16, y: 12, w: 180, h: 30 },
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

        let mut sy = 104;
        let all_sel = rt.app.filter == SidebarFilter::All;
        if all_sel {
            fill_solid(hdc, RectI32 { x: 8, y: sy, w: layout.sidebar.w - 16, h: 28 }, rgb(30, 41, 59));
        }
        draw_text_line(
            hdc,
            rt.font_bold,
            "All Channels",
            RectI32 { x: 16, y: sy, w: 180, h: 28 },
            rgb(226, 232, 240),
        );
        sy += 30;

        let fav_sel = rt.app.filter == SidebarFilter::Favorites;
        if fav_sel {
            fill_solid(hdc, RectI32 { x: 8, y: sy, w: layout.sidebar.w - 16, h: 28 }, rgb(30, 41, 59));
        }
        draw_text_line(
            hdc,
            rt.font_bold,
            "★ Favorites",
            RectI32 { x: 16, y: sy, w: 180, h: 28 },
            rgb(250, 204, 21),
        );
        sy += 34;

        for grp in &rt.app.groups {
            if sy + 28 > h {
                break;
            }
            if rt.app.filter == SidebarFilter::Group(grp.name.clone()) {
                fill_solid(hdc, RectI32 { x: 8, y: sy, w: layout.sidebar.w - 16, h: 28 }, rgb(30, 41, 59));
            }
            let label = format!("{} ({})", grp.name, grp.channel_count);
            draw_text_line(
                hdc,
                rt.font_body,
                &label,
                RectI32 { x: 16, y: sy, w: 180, h: 28 },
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
            if rt.app.is_searching { rgb(30, 58, 138) } else { rgb(28, 35, 52) },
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
            RectI32 { x: search_rect.x + 8, y: search_rect.y, w: search_rect.w - 16, h: search_rect.h },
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

    // 3. Video Stage (Single or 2x2 4-Stream Multi-View)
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

    // 4. Control Bar
    fill_solid(hdc, layout.control_bar, rgb(15, 23, 42));
    let cur_name = rt
        .app
        .selected_channel_id
        .and_then(|cid| rt.app.channels.iter().find(|c| c.id == cid))
        .map(|c| c.name.as_str())
        .unwrap_or("No Channel Selected");
    let ctrl_line = format!(
        "{}  {}   ·   ↑/↓ Zap   Space Play/Pause   F Fav   Ctrl+M MultiView   Ctrl+G Guide   Ctrl+I HUD   F11 Fullscreen",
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
            RectI32 { x: epg_r.x + 14, y: 12, w: epg_r.w - 28, h: 24 },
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
                RectI32 { x: epg_r.x + 14, y: ey, w: epg_r.w - 28, h: 24 },
                if p.is_live { rgb(56, 189, 248) } else { rgb(203, 213, 225) },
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
        let lines = [
            format!("{}{}", rt.app.hud.engine_label, zap),
            format!("VIDEO : {}", rt.app.hud.video_summary),
            format!("AUDIO : {}", rt.app.hud.audio_summary),
            format!("CLOCK : {:.2}x PI · Buf {:.0} ms", rt.app.hud.rate, rt.app.hud.buffered_ms),
            format!(
                "STREAM: {:.2} Mbps · {} TS · {} CC",
                rt.app.hud.bitrate_mbps, rt.app.hud.ts_packets, rt.app.hud.cc_errors
            ),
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
                if i == 0 { rgb(74, 222, 128) } else { rgb(226, 232, 240) },
            );
        }
    }
}
