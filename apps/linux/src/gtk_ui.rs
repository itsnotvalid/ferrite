// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Runtime-bound GTK 4 (`libgtk-4.so.1`) Adwaita-inspired desktop GUI for Linux (Wayland & X11).
// Features:
// - 960x600 minimum window size & user-resizable `GtkPaned` sidebar + list splitters.
// - Dedicated `Video` tab with full VOD controls (timeline scrubber, `-10s`/`+10s`, speed `0.5x–2.0x`,
//   M3U8 resolution control `Auto` default) completely separated from `Live TV`.
// - Width-clamped, centered responsive `Preferences` container (`<= 760px`).
// - Explicit `Full Screen` and `Exit Full Screen` controls decoupled from OS window fullscreen events.
// - Compact, content-hugging, line-wrapping `Playback Statistics` overlay (`Incoming Codec` + `Playback Format`,
//   100% local stream inspection, zero user data collection).
// - M3U8 filters (`All`, `M3U8`, `TS`, `UDP`, `Catch-up`) and per-item + bulk Library deletion.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ferrite_core::{
    build_xtream_api_urls, classify_stream_protocol, discover_ferrite_peers, pull_cloud_sync,
    push_cloud_sync, push_payload_to_tv, scan_local_directory, scan_share_into_store, CastDevice,
    CastManager, CastProtocol, CatalogStore, ChannelProgrammeRecord, ChannelRecord, GroupSummary,
    IpStackMode, McpPlayerSnapshot, McpServer, MediaItemRecord, MediaShareRecord, NetworkPolicy,
    NowPlayingItem, PluginRecord, SendToTvServer, StreamRoute, SystemMetricsSampler,
    TvGuideChannelRow,
};

use crate::curl_net::http_get_bytes_with_policy;
use crate::dl::SharedLib;
use crate::gst_media::{GstApi, LinuxHudMetrics, LinuxHybridPlayer, LinuxSubtitleAppearance};

type GtkWidget = c_void;
type GtkApplication = c_void;

pub const MIN_LINUX_WINDOW_WIDTH: c_int = 960;
pub const MIN_LINUX_WINDOW_HEIGHT: c_int = 600;
pub const CLAMPED_SETTINGS_WIDTH: c_int = 740;
pub const COMPACT_STATS_WRAP_COLS: usize = 44;

const GTK_ORIENTATION_HORIZONTAL: c_int = 0;
const GTK_ORIENTATION_VERTICAL: c_int = 1;
const GTK_ALIGN_START: c_int = 1;
const GTK_ALIGN_END: c_int = 2;
const GTK_ALIGN_CENTER: c_int = 3;
const GTK_STYLE_PROVIDER_PRIORITY_APPLICATION: c_uint = 600;
const PANGO_WRAP_WORD_CHAR: c_int = 2;

pub struct GtkApi {
    _glib: SharedLib,
    _gobj: SharedLib,
    _gio: SharedLib,
    _gtk: SharedLib,
    pub g_timeout_add:
        unsafe extern "C" fn(c_uint, unsafe extern "C" fn(*mut c_void) -> c_int, *mut c_void) -> c_uint,
    pub g_source_remove: unsafe extern "C" fn(c_uint) -> c_int,
    pub g_signal_connect_data: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        *const c_void,
        *mut c_void,
        *const c_void,
        c_int,
    ) -> usize,
    pub g_application_run:
        unsafe extern "C" fn(*mut GtkApplication, c_int, *mut *mut c_char) -> c_int,
    pub g_object_unref: unsafe extern "C" fn(*mut c_void),

    pub gtk_application_new: unsafe extern "C" fn(*const c_char, c_int) -> *mut GtkApplication,
    pub gtk_application_window_new: unsafe extern "C" fn(*mut GtkApplication) -> *mut GtkWidget,
    pub gtk_window_set_title: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    pub gtk_window_set_default_size: unsafe extern "C" fn(*mut GtkWidget, c_int, c_int),
    pub gtk_window_set_child: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),
    pub gtk_window_present: unsafe extern "C" fn(*mut GtkWidget),
    pub gtk_window_fullscreen: unsafe extern "C" fn(*mut GtkWidget),
    pub gtk_window_unfullscreen: unsafe extern "C" fn(*mut GtkWidget),
    pub gtk_event_controller_key_new: Option<unsafe extern "C" fn() -> *mut c_void>,
    pub gtk_widget_add_controller: Option<unsafe extern "C" fn(*mut GtkWidget, *mut c_void)>,

    pub gdk_display_get_default: unsafe extern "C" fn() -> *mut c_void,
    pub gtk_css_provider_new: unsafe extern "C" fn() -> *mut c_void,
    pub gtk_css_provider_load_from_string: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
    pub gtk_css_provider_load_from_data:
        Option<unsafe extern "C" fn(*mut c_void, *const c_char, isize)>,
    pub gtk_style_context_add_provider_for_display:
        unsafe extern "C" fn(*mut c_void, *mut c_void, c_uint),

    pub gtk_box_new: unsafe extern "C" fn(c_int, c_int) -> *mut GtkWidget,
    pub gtk_box_append: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),
    pub gtk_box_remove: Option<unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget)>,
    pub gtk_window_handle_new: Option<unsafe extern "C" fn() -> *mut GtkWidget>,
    pub gtk_window_handle_set_child: Option<unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget)>,
    pub gtk_widget_get_first_child: Option<unsafe extern "C" fn(*mut GtkWidget) -> *mut GtkWidget>,
    pub gtk_widget_get_parent: Option<unsafe extern "C" fn(*mut GtkWidget) -> *mut GtkWidget>,

    pub gtk_paned_new: Option<unsafe extern "C" fn(c_int) -> *mut GtkWidget>,
    pub gtk_paned_set_start_child: Option<unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget)>,
    pub gtk_paned_set_end_child: Option<unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget)>,
    pub gtk_paned_set_position: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
    pub gtk_paned_get_position: Option<unsafe extern "C" fn(*mut GtkWidget) -> c_int>,
    pub gtk_paned_set_shrink_start_child: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
    pub gtk_paned_set_shrink_end_child: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
    pub gtk_paned_set_resize_start_child: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
    pub gtk_paned_set_wide_handle: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,

    pub gtk_scale_new_with_range: Option<unsafe extern "C" fn(c_int, f64, f64, f64) -> *mut GtkWidget>,
    pub gtk_range_get_value: Option<unsafe extern "C" fn(*mut GtkWidget) -> f64>,
    pub gtk_range_set_value: Option<unsafe extern "C" fn(*mut GtkWidget, f64)>,

    pub gtk_overlay_new: unsafe extern "C" fn() -> *mut GtkWidget,
    pub gtk_overlay_set_child: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),
    pub gtk_overlay_add_overlay: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),
    pub gtk_widget_set_hexpand: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_widget_set_vexpand: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_widget_set_halign: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_widget_set_valign: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_widget_set_margin_top: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_widget_set_margin_bottom: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_widget_set_margin_start: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
    pub gtk_widget_set_margin_end: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
    pub gtk_widget_set_visible: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_widget_get_mapped: unsafe extern "C" fn(*mut GtkWidget) -> c_int,
    pub gtk_widget_set_size_request: unsafe extern "C" fn(*mut GtkWidget, c_int, c_int),
    pub gtk_widget_add_css_class: unsafe extern "C" fn(*mut GtkWidget, *const c_char),

    pub gtk_scrolled_window_new: unsafe extern "C" fn() -> *mut GtkWidget,
    pub gtk_scrolled_window_set_child: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),
    pub gtk_scrolled_window_set_policy:
        Option<unsafe extern "C" fn(*mut GtkWidget, c_int, c_int)>,

    pub gtk_list_box_new: unsafe extern "C" fn() -> *mut GtkWidget,
    pub gtk_list_box_append: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),
    pub gtk_list_box_remove_all: unsafe extern "C" fn(*mut GtkWidget),
    pub gtk_list_box_row_get_index: unsafe extern "C" fn(*mut GtkWidget) -> c_int,

    pub gtk_label_new: unsafe extern "C" fn(*const c_char) -> *mut GtkWidget,
    pub gtk_label_set_text: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    pub gtk_label_set_xalign: unsafe extern "C" fn(*mut GtkWidget, f32),
    pub gtk_label_set_ellipsize: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
    pub gtk_label_set_wrap: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
    pub gtk_label_set_wrap_mode: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
    pub gtk_label_set_max_width_chars: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,

    pub gtk_entry_new: unsafe extern "C" fn() -> *mut GtkWidget,
    pub gtk_entry_set_placeholder_text: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    pub gtk_editable_get_text: unsafe extern "C" fn(*mut GtkWidget) -> *const c_char,
    pub gtk_editable_set_text: unsafe extern "C" fn(*mut GtkWidget, *const c_char),

    pub gtk_button_new_with_label: unsafe extern "C" fn(*const c_char) -> *mut GtkWidget,
    pub gtk_button_set_label: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    pub gtk_picture_new: unsafe extern "C" fn() -> *mut GtkWidget,
    pub gtk_picture_set_paintable: unsafe extern "C" fn(*mut GtkWidget, *mut c_void),
    pub gtk_picture_set_can_shrink: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_picture_set_content_fit: Option<unsafe extern "C" fn(*mut GtkWidget, c_int)>,
}

static GTK_API: OnceLock<Result<GtkApi, String>> = OnceLock::new();

impl GtkApi {
    pub fn get() -> Result<&'static Self, String> {
        GTK_API
            .get_or_init(|| unsafe {
                let glib = SharedLib::open_any(&["libglib-2.0.so.0", "libglib-2.0.so"])?;
                let gobj = SharedLib::open_any(&["libgobject-2.0.so.0", "libgobject-2.0.so"])?;
                let gio = SharedLib::open_any(&["libgio-2.0.so.0", "libgio-2.0.so"])?;
                let gtk = SharedLib::open_any(&["libgtk-4.so.1", "libgtk-4.so"])?;

                let load_str: Option<unsafe extern "C" fn(*mut c_void, *const c_char)> =
                    gtk.sym("gtk_css_provider_load_from_string").ok();
                let load_data: Option<unsafe extern "C" fn(*mut c_void, *const c_char, isize)> =
                    gtk.sym("gtk_css_provider_load_from_data").ok();
                if load_str.is_none() && load_data.is_none() {
                    return Err("neither gtk_css_provider_load_from_string nor gtk_css_provider_load_from_data found".to_string());
                }

                Ok(Self {
                    g_timeout_add: glib.sym("g_timeout_add")?,
                    g_source_remove: glib.sym("g_source_remove")?,
                    g_signal_connect_data: gobj.sym("g_signal_connect_data")?,
                    g_application_run: gio.sym("g_application_run")?,
                    g_object_unref: gobj.sym("g_object_unref")?,

                    gtk_application_new: gtk.sym("gtk_application_new")?,
                    gtk_application_window_new: gtk.sym("gtk_application_window_new")?,
                    gtk_window_set_title: gtk.sym("gtk_window_set_title")?,
                    gtk_window_set_default_size: gtk.sym("gtk_window_set_default_size")?,
                    gtk_window_set_child: gtk.sym("gtk_window_set_child")?,
                    gtk_window_present: gtk.sym("gtk_window_present")?,
                    gtk_window_fullscreen: gtk.sym("gtk_window_fullscreen")?,
                    gtk_window_unfullscreen: gtk.sym("gtk_window_unfullscreen")?,
                    gtk_event_controller_key_new: gtk.sym("gtk_event_controller_key_new").ok(),
                    gtk_widget_add_controller: gtk.sym("gtk_widget_add_controller").ok(),

                    gdk_display_get_default: gtk.sym("gdk_display_get_default")?,
                    gtk_css_provider_new: gtk.sym("gtk_css_provider_new")?,
                    gtk_css_provider_load_from_string: load_str,
                    gtk_css_provider_load_from_data: load_data,
                    gtk_style_context_add_provider_for_display: gtk
                        .sym("gtk_style_context_add_provider_for_display")?,

                    gtk_box_new: gtk.sym("gtk_box_new")?,
                    gtk_box_append: gtk.sym("gtk_box_append")?,
                    gtk_box_remove: gtk.sym("gtk_box_remove").ok(),
                    gtk_window_handle_new: gtk.sym("gtk_window_handle_new").ok(),
                    gtk_window_handle_set_child: gtk.sym("gtk_window_handle_set_child").ok(),
                    gtk_widget_get_first_child: gtk.sym("gtk_widget_get_first_child").ok(),
                    gtk_widget_get_parent: gtk.sym("gtk_widget_get_parent").ok(),

                    gtk_paned_new: gtk.sym("gtk_paned_new").ok(),
                    gtk_paned_set_start_child: gtk.sym("gtk_paned_set_start_child").ok(),
                    gtk_paned_set_end_child: gtk.sym("gtk_paned_set_end_child").ok(),
                    gtk_paned_set_position: gtk.sym("gtk_paned_set_position").ok(),
                    gtk_paned_get_position: gtk.sym("gtk_paned_get_position").ok(),
                    gtk_paned_set_shrink_start_child: gtk.sym("gtk_paned_set_shrink_start_child").ok(),
                    gtk_paned_set_shrink_end_child: gtk.sym("gtk_paned_set_shrink_end_child").ok(),
                    gtk_paned_set_resize_start_child: gtk.sym("gtk_paned_set_resize_start_child").ok(),
                    gtk_paned_set_wide_handle: gtk.sym("gtk_paned_set_wide_handle").ok(),

                    gtk_scale_new_with_range: gtk.sym("gtk_scale_new_with_range").ok(),
                    gtk_range_get_value: gtk.sym("gtk_range_get_value").ok(),
                    gtk_range_set_value: gtk.sym("gtk_range_set_value").ok(),

                    gtk_overlay_new: gtk.sym("gtk_overlay_new")?,
                    gtk_overlay_set_child: gtk.sym("gtk_overlay_set_child")?,
                    gtk_overlay_add_overlay: gtk.sym("gtk_overlay_add_overlay")?,
                    gtk_widget_set_hexpand: gtk.sym("gtk_widget_set_hexpand")?,
                    gtk_widget_set_vexpand: gtk.sym("gtk_widget_set_vexpand")?,
                    gtk_widget_set_halign: gtk.sym("gtk_widget_set_halign")?,
                    gtk_widget_set_valign: gtk.sym("gtk_widget_set_valign")?,
                    gtk_widget_set_margin_top: gtk.sym("gtk_widget_set_margin_top")?,
                    gtk_widget_set_margin_bottom: gtk.sym("gtk_widget_set_margin_bottom")?,
                    gtk_widget_set_margin_start: gtk.sym("gtk_widget_set_margin_start").ok(),
                    gtk_widget_set_margin_end: gtk.sym("gtk_widget_set_margin_end").ok(),
                    gtk_widget_set_visible: gtk.sym("gtk_widget_set_visible")?,
                    gtk_widget_get_mapped: gtk.sym("gtk_widget_get_mapped")?,
                    gtk_widget_set_size_request: gtk.sym("gtk_widget_set_size_request")?,
                    gtk_widget_add_css_class: gtk.sym("gtk_widget_add_css_class")?,

                    gtk_scrolled_window_new: gtk.sym("gtk_scrolled_window_new")?,
                    gtk_scrolled_window_set_child: gtk.sym("gtk_scrolled_window_set_child")?,
                    gtk_scrolled_window_set_policy: gtk
                        .sym("gtk_scrolled_window_set_policy")
                        .ok(),

                    gtk_list_box_new: gtk.sym("gtk_list_box_new")?,
                    gtk_list_box_append: gtk.sym("gtk_list_box_append")?,
                    gtk_list_box_remove_all: gtk.sym("gtk_list_box_remove_all")?,
                    gtk_list_box_row_get_index: gtk.sym("gtk_list_box_row_get_index")?,

                    gtk_label_new: gtk.sym("gtk_label_new")?,
                    gtk_label_set_text: gtk.sym("gtk_label_set_text")?,
                    gtk_label_set_xalign: gtk.sym("gtk_label_set_xalign")?,
                    gtk_label_set_ellipsize: gtk.sym("gtk_label_set_ellipsize").ok(),
                    gtk_label_set_wrap: gtk.sym("gtk_label_set_wrap").ok(),
                    gtk_label_set_wrap_mode: gtk.sym("gtk_label_set_wrap_mode").ok(),
                    gtk_label_set_max_width_chars: gtk.sym("gtk_label_set_max_width_chars").ok(),

                    gtk_entry_new: gtk.sym("gtk_entry_new")?,
                    gtk_entry_set_placeholder_text: gtk.sym("gtk_entry_set_placeholder_text")?,
                    gtk_editable_get_text: gtk.sym("gtk_editable_get_text")?,
                    gtk_editable_set_text: gtk.sym("gtk_editable_set_text")?,

                    gtk_button_new_with_label: gtk.sym("gtk_button_new_with_label")?,
                    gtk_button_set_label: gtk.sym("gtk_button_set_label")?,
                    gtk_picture_new: gtk.sym("gtk_picture_new")?,
                    gtk_picture_set_paintable: gtk.sym("gtk_picture_set_paintable")?,
                    gtk_picture_set_can_shrink: gtk.sym("gtk_picture_set_can_shrink")?,
                    gtk_picture_set_content_fit: gtk.sym("gtk_picture_set_content_fit").ok(),

                    _glib: glib,
                    _gobj: gobj,
                    _gio: gio,
                    _gtk: gtk,
                })
            })
            .as_ref()
            .map_err(|e| e.clone())
    }
}

const DARK_CINEMA_CSS: &str = "
window { background-color: #0b0f19; color: #f1f5f9; }
.tabbar { background-color: #0f1626; padding: 8px 12px; border-bottom: 1px solid #1e293b; }
.sidebar { background-color: #111827; padding: 12px; }
.channellist { background-color: #131c2e; padding: 12px; }
.epgpanel { background-color: #111827; padding: 12px; }
.videostage { background-color: #000000; }
.statscard { background-color: rgba(13, 19, 31, 0.88); color: #86efac; font-family: monospace; font-size: 10.5px; padding: 10px 12px; border-radius: 12px; border: 1px solid rgba(148, 163, 184, 0.25); }
.exitfsbtn { background-color: rgba(15, 23, 42, 0.86); color: #f8fafc; border-radius: 999px; padding: 6px 14px; border: 1px solid rgba(255, 255, 255, 0.28); }
.controlbar { background-color: #0f172a; padding: 8px 12px; border-top: 1px solid #1e293b; }
.vodbar { background-color: #131c2e; padding: 8px 12px; border-top: 1px solid #26344d; }
.settingscard { background-color: #131c2e; padding: 18px; border-radius: 16px; border: 1px solid #24324a; }
.deletebtn { color: #fca5a5; padding: 2px 8px; }
";

const AMOLED_BLACK_CSS: &str = "
window { background-color: #000000; color: #f8fafc; }
.tabbar { background-color: #000000; padding: 8px 12px; border-bottom: 1px solid #18181b; }
.sidebar { background-color: #050507; padding: 12px; }
.channellist { background-color: #09090b; padding: 12px; }
.epgpanel { background-color: #050507; padding: 12px; }
.videostage { background-color: #000000; }
.statscard { background-color: rgba(9, 9, 11, 0.90); color: #fbbf24; font-family: monospace; font-size: 10.5px; padding: 10px 12px; border-radius: 12px; border: 1px solid rgba(255, 255, 255, 0.18); }
.exitfsbtn { background-color: rgba(9, 9, 11, 0.88); color: #f8fafc; border-radius: 999px; padding: 6px 14px; border: 1px solid rgba(255, 255, 255, 0.25); }
.controlbar { background-color: #050507; padding: 8px 12px; border-top: 1px solid #18181b; }
.vodbar { background-color: #09090b; padding: 8px 12px; border-top: 1px solid #27272a; }
.settingscard { background-color: #09090b; padding: 18px; border-radius: 16px; border: 1px solid #27272a; }
.deletebtn { color: #fca5a5; padding: 2px 8px; }
";

const LIGHT_THEME_CSS: &str = "
window { background-color: #f8fafc; color: #0f172a; }
.tabbar { background-color: #e2e8f0; padding: 8px 12px; border-bottom: 1px solid #cbd5e1; }
.sidebar { background-color: #f1f5f9; padding: 12px; }
.channellist { background-color: #ffffff; padding: 12px; }
.epgpanel { background-color: #f1f5f9; padding: 12px; }
.videostage { background-color: #000000; }
.statscard { background-color: rgba(15, 23, 42, 0.90); color: #86efac; font-family: monospace; font-size: 10.5px; padding: 10px 12px; border-radius: 12px; border: 1px solid rgba(255, 255, 255, 0.22); }
.exitfsbtn { background-color: rgba(15, 23, 42, 0.86); color: #f8fafc; border-radius: 999px; padding: 6px 14px; }
.controlbar { background-color: #e2e8f0; padding: 8px 12px; border-top: 1px solid #cbd5e1; }
.vodbar { background-color: #f1f5f9; padding: 8px 12px; border-top: 1px solid #cbd5e1; }
.settingscard { background-color: #ffffff; padding: 18px; border-radius: 16px; border: 1px solid #cbd5e1; }
.deletebtn { color: #dc2626; padding: 2px 8px; }
";

/// Wraps a statistics line cleanly at `max_cols` so long codec/format descriptors
/// never stretch the Statistics card across the entire playback screen.
pub fn wrap_linux_stats_line(prefix: &str, body: &str, max_cols: usize) -> Vec<String> {
    let clean_body = body.trim();
    if clean_body.is_empty() {
        return vec![format!("{prefix}—")];
    }
    let cap = max_cols.max(prefix.len() + 12);
    let body_budget = cap.saturating_sub(prefix.len());
    let indent = " ".repeat(prefix.len());
    let mut lines = Vec::new();
    let mut cur = String::new();

    for token in clean_body.split_whitespace() {
        let sep = if cur.is_empty() { 0 } else { 1 };
        if !cur.is_empty() && cur.chars().count() + sep + token.chars().count() > body_budget {
            let hdr = if lines.is_empty() {
                prefix
            } else {
                indent.as_str()
            };
            lines.push(format!("{hdr}{cur}"));
            cur.clear();
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(token);
    }
    if !cur.is_empty() {
        let hdr = if lines.is_empty() {
            prefix
        } else {
            indent.as_str()
        };
        lines.push(format!("{hdr}{cur}"));
    }
    lines
}

pub fn format_compact_linux_stats_lines(
    h: &LinuxHudMetrics,
    cpu_pct: f32,
    ram_mb: f64,
    vram_mb: Option<f64>,
    max_cols: usize,
) -> String {
    let zap = h
        .startup_ms
        .map(|ms| format!(" · {ms}ms"))
        .unwrap_or_default();
    let dec = if !h.decoder_name.is_empty() {
        format!(" [{}]", h.decoder_name)
    } else if !h.decode_badge.is_empty() {
        format!(" [{}]", h.decode_badge)
    } else {
        String::new()
    };
    let incoming = if !h.incoming_codec.is_empty() {
        h.incoming_codec.as_str()
    } else if !h.video_summary.is_empty() {
        h.video_summary.as_str()
    } else {
        "Probing…"
    };
    let play_fmt = if !h.playback_format.is_empty() {
        h.playback_format.as_str()
    } else {
        "GTK4 Paintable Surface · PCM"
    };
    let cap_tag = if h.active_hls_max_height > 0 {
        format!(" · Cap {}p", h.active_hls_max_height)
    } else {
        String::new()
    };
    let stream_part = if h.ts_packets > 0 {
        format!(
            "{:.2} Mbps · {:.2}x · Buf {:.0}ms · {} CC{}",
            h.bitrate_mbps, h.rate, h.buffered_ms, h.cc_errors, cap_tag
        )
    } else {
        format!(
            "{:.2} Mbps · {:.2}x · Buf {:.0}ms · {} drops{}",
            h.bitrate_mbps, h.rate, h.buffered_ms, h.dropped_frames, cap_tag
        )
    };
    let sys_part = match vram_mb {
        Some(vram) if vram > 0.1 => {
            format!("CPU {:.1}% · RAM {:.0}MB · VRAM {:.0}MB", cpu_pct, ram_mb, vram)
        }
        _ => format!("CPU {:.1}% · RAM {:.0}MB", cpu_pct, ram_mb),
    };

    let mut out = Vec::new();
    out.extend(wrap_linux_stats_line(
        "",
        &format!("{}{}{}", h.engine_label, dec, zap),
        max_cols,
    ));
    out.extend(wrap_linux_stats_line("INCOM : ", incoming, max_cols));
    out.extend(wrap_linux_stats_line("FORMAT: ", play_fmt, max_cols));
    if !h.video_summary.is_empty() {
        out.extend(wrap_linux_stats_line("VIDEO : ", &h.video_summary, max_cols));
    }
    if !h.audio_summary.is_empty() && h.audio_summary != "—" {
        out.extend(wrap_linux_stats_line("AUDIO : ", &h.audio_summary, max_cols));
    }
    out.extend(wrap_linux_stats_line("STREAM: ", &stream_part, max_cols));
    out.extend(wrap_linux_stats_line("SYS   : ", &sys_part, max_cols));
    if !h.network_badge.is_empty() {
        out.extend(wrap_linux_stats_line("NET   : ", &h.network_badge, max_cols));
    }
    out.join("\n")
}

pub fn format_duration_clock(ms: u64) -> String {
    let total_sec = ms / 1000;
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn build_theme_and_subtitle_css(ctx: &LinuxGuiContext) -> String {
    let base = match ctx.theme_mode.as_str() {
        "amoled_black" => AMOLED_BLACK_CSS,
        "light" => LIGHT_THEME_CSS,
        _ => DARK_CINEMA_CSS,
    };
    let font_px = (18.0 * ctx.subtitle_scale.clamp(0.6, 2.2)).round() as i32;
    let weight = if ctx.subtitle_bold { "bold" } else { "normal" };
    let font_fam = match ctx.subtitle_font_family.as_str() {
        "serif" => "serif",
        "mono" => "monospace",
        "sans" => "sans-serif",
        _ => "sans-serif",
    };
    let alpha = ctx.subtitle_bg_opacity.clamp(0.0, 1.0);
    let safe_col = ferrite_core::normalize_subtitle_color(&ctx.subtitle_color);
    let (bg_css, shadow_css, pad_css) = match ctx.subtitle_style.as_str() {
        "outline" => (
            "background-color: transparent;".to_string(),
            "text-shadow: -2px 0 #000, 2px 0 #000, 0 -2px #000, 0 2px #000;",
            "padding: 4px 12px; border-radius: 0px;",
        ),
        "shadow" => (
            "background-color: transparent;".to_string(),
            "text-shadow: 2px 2px 4px rgba(0, 0, 0, 0.95);",
            "padding: 4px 12px; border-radius: 0px;",
        ),
        "cinema" => (
            format!("background-color: rgba(0, 0, 0, {:.2});", alpha.max(0.75)),
            "text-shadow: 0 1px 2px rgba(0, 0, 0, 0.9);",
            "padding: 10px 28px; border-radius: 4px;",
        ),
        _ => (
            format!("background-color: rgba(8, 12, 20, {:.2});", alpha),
            "text-shadow: 0 1px 2px rgba(0, 0, 0, 0.85);",
            "padding: 8px 16px; border-radius: 8px;",
        ),
    };
    format!(
        "{base}\n.subtitlelabel {{ {bg_css} color: {safe_col}; font-family: {font_fam}; font-weight: {weight}; font-size: {font_px}px; {shadow_css} {pad_css} }}\n"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceMode {
    Library,
    LiveTv,
    Video,
    TvGuide,
    Shares,
    Plugins,
    Settings,
}

#[derive(Clone, PartialEq, Eq)]
enum GroupFilter {
    All,
    Favorites,
    Named(String),
}

struct LinuxGuiContext {
    store: Arc<Mutex<CatalogStore>>,
    cast_manager: CastManager,
    discovered_cast_devices: Vec<CastDevice>,
    cast_cursor: usize,
    mcp_server: Option<McpServer>,
    mcp_enabled: bool,
    mcp_port: u16,
    mcp_allow_lan: bool,
    mcp_auth_enabled: bool,
    mcp_auth_token: String,
    send_to_tv_server: Option<SendToTvServer>,
    send_to_tv_enabled: bool,
    send_to_tv_port: u16,
    player: LinuxHybridPlayer,
    sys_sampler: SystemMetricsSampler,
    is_playing: bool,
    is_vod_session: bool,
    is_fullscreen: bool,
    sidebar_width: i32,
    hls_max_height: u32,
    background_play_offscreen: bool,
    paused_for_offscreen: bool,
    pip_enabled: bool,
    pip_compact_active: bool,
    preview_enabled: bool,
    theme_mode: String,
    skip_intro_mode: String,
    parental_controls_enabled: bool,
    parental_max_rating: String,
    subtitle_color: String,
    subtitle_style: String,
    subtitle_font_family: String,
    subtitle_bold: bool,
    subtitle_scale: f32,
    subtitle_bg_opacity: f32,
    subtitle_position: String,
    ip_stack_mode: String,
    smart_routing_enabled: bool,
    proxy_mode: String,
    proxy_url: String,
    no_proxy: String,
    workspace_mode: WorkspaceMode,
    live_stream_filter: String,
    library_filter: String,
    groups: Vec<GroupSummary>,
    filter: GroupFilter,
    search_query: String,
    channels: Vec<ChannelRecord>,
    media_items: Vec<MediaItemRecord>,
    tv_guide_rows: Vec<TvGuideChannelRow>,
    shares: Vec<MediaShareRecord>,
    plugins: Vec<PluginRecord>,
    now_playing: HashMap<i64, NowPlayingItem>,
    schedule: Vec<ChannelProgrammeRecord>,
    selected_channel_id: Option<i64>,
    active_media_item_id: Option<i64>,
    active_media_url: Option<String>,
    active_media_title: Option<String>,
    active_route_idx: usize,
    show_stats: bool,
    updating_vod_scale: bool,
    last_progress_save_sec: u64,

    // GTK widgets
    main_window: *mut GtkWidget,
    css_provider: *mut c_void,
    tab_bar_box: *mut GtkWidget,
    workspace_main_container: *mut GtkWidget,
    outer_paned: *mut GtkWidget,
    inner_paned: *mut GtkWidget,
    sidebar_box: *mut GtkWidget,
    chan_col_box: *mut GtkWidget,
    filter_bar_box: *mut GtkWidget,
    stage_col_box: *mut GtkWidget,
    live_ctrl_bar: *mut GtkWidget,
    vod_ctrl_bar: *mut GtkWidget,
    vod_scale: *mut GtkWidget,
    vod_time_label: *mut GtkWidget,
    vod_speed_btn: *mut GtkWidget,
    vod_res_btn: *mut GtkWidget,
    live_res_btn: *mut GtkWidget,
    vod_fullscreen_btn: *mut GtkWidget,
    exit_fs_overlay_btn: *mut GtkWidget,
    epg_box: *mut GtkWidget,
    settings_outer_scroll: *mut GtkWidget,
    settings_listbox: *mut GtkWidget,
    fullscreen_btn: *mut GtkWidget,
    import_entry: *mut GtkWidget,
    search_entry: *mut GtkWidget,
    pane_title_label: *mut GtkWidget,
    groups_listbox: *mut GtkWidget,
    channels_listbox: *mut GtkWidget,
    epg_listbox: *mut GtkWidget,
    video_picture: *mut GtkWidget,
    subtitle_label: *mut GtkWidget,
    stats_label: *mut GtkWidget,
    now_label: *mut GtkWidget,
    ui_tick_source_id: c_uint,
}

impl LinuxGuiContext {
    fn current_network_policy(&self) -> NetworkPolicy {
        NetworkPolicy::from_settings_fields(
            &self.ip_stack_mode,
            self.smart_routing_enabled,
            &self.proxy_mode,
            &self.proxy_url,
            &self.no_proxy,
        )
    }

    fn sync_player_network_policy(&self) {
        self.player
            .set_network_policy(self.current_network_policy());
    }

    fn sync_player_subtitle_appearance(&self) {
        self.player.set_subtitle_appearance(LinuxSubtitleAppearance {
            color: self.subtitle_color.clone(),
            style: self.subtitle_style.clone(),
            font_family: self.subtitle_font_family.clone(),
            bold: self.subtitle_bold,
            scale: self.subtitle_scale,
            bg_opacity: self.subtitle_bg_opacity,
            position: self.subtitle_position.clone(),
        });
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn default_linux_data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let dir = base.join("ferrite");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn default_linux_db_path() -> PathBuf {
    default_linux_data_dir().join("catalog.db")
}

fn default_linux_backup_path() -> PathBuf {
    default_linux_data_dir().join("ferrite-backup.ferritebackup.json")
}

fn default_linux_inbox_dir() -> PathBuf {
    let dir = default_linux_data_dir().join("inbox");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

unsafe fn load_css_into_provider(gtk: &GtkApi, provider: *mut c_void, css: &str) {
    if provider.is_null() {
        return;
    }
    if let Ok(cs) = CString::new(css) {
        if let Some(load_str) = gtk.gtk_css_provider_load_from_string {
            load_str(provider, cs.as_ptr());
        } else if let Some(load_data) = gtk.gtk_css_provider_load_from_data {
            load_data(provider, cs.as_ptr(), -1);
        }
    }
}

unsafe fn apply_linux_theme(gtk: &GtkApi, ctx: &LinuxGuiContext) {
    if !ctx.css_provider.is_null() {
        let css = build_theme_and_subtitle_css(ctx);
        load_css_into_provider(gtk, ctx.css_provider, &css);
    }
    if !ctx.subtitle_label.is_null() {
        let (valign, mtop, mbot) = match ctx.subtitle_position.as_str() {
            "top" => (GTK_ALIGN_START, 24, 0),
            "middle" => (GTK_ALIGN_CENTER, 0, 0),
            _ => (GTK_ALIGN_END, 0, 28),
        };
        (gtk.gtk_widget_set_valign)(ctx.subtitle_label, valign);
        (gtk.gtk_widget_set_margin_top)(ctx.subtitle_label, mtop);
        (gtk.gtk_widget_set_margin_bottom)(ctx.subtitle_label, mbot);
    }
}

fn set_linux_send_to_tv_enabled(ctx: &mut LinuxGuiContext, enabled: bool) {
    if !enabled {
        if let Some(mut srv) = ctx.send_to_tv_server.take() {
            srv.stop();
        }
        ctx.send_to_tv_enabled = false;
        if let Ok(guard) = ctx.store.lock() {
            let _ = guard.set_setting("send_to_tv_enabled", "false");
        }
        return;
    }

    if let Some(mut prev) = ctx.send_to_tv_server.take() {
        prev.stop();
    }
    let host_label = std::env::var("HOSTNAME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Ferrite Linux".to_string());
    match SendToTvServer::start(
        Arc::clone(&ctx.store),
        ctx.send_to_tv_port,
        default_linux_inbox_dir(),
        host_label,
    ) {
        Ok(srv) => {
            ctx.send_to_tv_port = srv.port();
            ctx.send_to_tv_enabled = true;
            ctx.send_to_tv_server = Some(srv);
        }
        Err(_) => {
            ctx.send_to_tv_enabled = false;
        }
    }
}

fn set_linux_mcp_enabled(ctx: &mut LinuxGuiContext, enabled: bool) {
    if !enabled {
        if let Some(mut srv) = ctx.mcp_server.take() {
            srv.stop();
        }
        ctx.mcp_enabled = false;
        if let Ok(guard) = ctx.store.lock() {
            let _ = guard.set_setting("mcp_enabled", "false");
        }
        return;
    }

    if let Some(mut prev) = ctx.mcp_server.take() {
        prev.stop();
    }
    if let Ok(srv) = McpServer::start_with_shared_store_and_cast(
        Arc::clone(&ctx.store),
        ctx.cast_manager.clone(),
        ctx.mcp_port,
        ctx.mcp_allow_lan,
    ) {
        ctx.mcp_port = srv.port();
        if let Some(tok) = srv.auth_token() {
            ctx.mcp_auth_token = tok;
        }
        ctx.mcp_enabled = true;
        ctx.mcp_server = Some(srv);
        if let Ok(guard) = ctx.store.lock() {
            let _ = guard.set_setting("mcp_enabled", "true");
        }
    } else {
        ctx.mcp_enabled = false;
    }
}

pub fn run_linux_desktop_app() -> Result<(), String> {
    let gtk = GtkApi::get()?;
    let _ = GstApi::get();

    let db_path = default_linux_db_path();
    let raw_store = CatalogStore::open(&db_path)
        .or_else(|_| CatalogStore::open_in_memory())
        .map_err(|e| e.to_string())?;
    let settings = raw_store.get_settings().unwrap_or_default();
    if settings.send_to_tv_enabled {
        let _ = raw_store.set_setting("send_to_tv_enabled", "false");
    }
    let store = Arc::new(Mutex::new(raw_store));

    let mut ctx = Box::new(LinuxGuiContext {
        store,
        cast_manager: CastManager::new(),
        discovered_cast_devices: Vec::new(),
        cast_cursor: 0,
        mcp_server: None,
        mcp_enabled: false,
        mcp_port: settings.mcp_port,
        mcp_allow_lan: settings.mcp_allow_lan,
        mcp_auth_enabled: settings.mcp_auth_enabled,
        mcp_auth_token: settings.mcp_auth_token.clone().unwrap_or_default(),
        send_to_tv_server: None,
        send_to_tv_enabled: false,
        send_to_tv_port: settings.send_to_tv_port,
        player: LinuxHybridPlayer::new(),
        sys_sampler: SystemMetricsSampler::new(),
        is_playing: false,
        is_vod_session: false,
        is_fullscreen: false,
        sidebar_width: (settings.sidebar_width as i32).clamp(160, 520),
        hls_max_height: settings.hls_max_height,
        background_play_offscreen: settings.background_play_offscreen,
        paused_for_offscreen: false,
        pip_enabled: settings.pip_enabled,
        pip_compact_active: false,
        preview_enabled: settings.preview_enabled,
        theme_mode: settings.theme_mode.clone(),
        skip_intro_mode: settings.skip_intro_mode.clone(),
        parental_controls_enabled: settings.parental_controls_enabled,
        parental_max_rating: settings.parental_max_rating.clone(),
        subtitle_color: settings.subtitle_color.clone(),
        subtitle_style: settings.subtitle_style.clone(),
        subtitle_font_family: settings.subtitle_font_family.clone(),
        subtitle_bold: settings.subtitle_bold,
        subtitle_scale: settings.subtitle_scale,
        subtitle_bg_opacity: settings.subtitle_bg_opacity,
        subtitle_position: settings.subtitle_position.clone(),
        ip_stack_mode: settings.ip_stack_mode.clone(),
        smart_routing_enabled: settings.smart_routing_enabled,
        proxy_mode: settings.proxy_mode.clone(),
        proxy_url: settings.proxy_url.clone().unwrap_or_default(),
        no_proxy: settings.no_proxy.clone(),
        workspace_mode: WorkspaceMode::LiveTv,
        live_stream_filter: "all".to_string(),
        library_filter: "all".to_string(),
        groups: Vec::new(),
        filter: GroupFilter::All,
        search_query: String::new(),
        channels: Vec::new(),
        media_items: Vec::new(),
        tv_guide_rows: Vec::new(),
        shares: Vec::new(),
        plugins: Vec::new(),
        now_playing: HashMap::new(),
        schedule: Vec::new(),
        selected_channel_id: None,
        active_media_item_id: None,
        active_media_url: None,
        active_media_title: None,
        active_route_idx: 0,
        show_stats: settings.show_diagnostics_hud,
        updating_vod_scale: false,
        last_progress_save_sec: 0,

        main_window: ptr::null_mut(),
        css_provider: ptr::null_mut(),
        tab_bar_box: ptr::null_mut(),
        workspace_main_container: ptr::null_mut(),
        outer_paned: ptr::null_mut(),
        inner_paned: ptr::null_mut(),
        sidebar_box: ptr::null_mut(),
        chan_col_box: ptr::null_mut(),
        filter_bar_box: ptr::null_mut(),
        stage_col_box: ptr::null_mut(),
        live_ctrl_bar: ptr::null_mut(),
        vod_ctrl_bar: ptr::null_mut(),
        vod_scale: ptr::null_mut(),
        vod_time_label: ptr::null_mut(),
        vod_speed_btn: ptr::null_mut(),
        vod_res_btn: ptr::null_mut(),
        live_res_btn: ptr::null_mut(),
        vod_fullscreen_btn: ptr::null_mut(),
        exit_fs_overlay_btn: ptr::null_mut(),
        epg_box: ptr::null_mut(),
        settings_outer_scroll: ptr::null_mut(),
        settings_listbox: ptr::null_mut(),
        fullscreen_btn: ptr::null_mut(),
        import_entry: ptr::null_mut(),
        search_entry: ptr::null_mut(),
        pane_title_label: ptr::null_mut(),
        groups_listbox: ptr::null_mut(),
        channels_listbox: ptr::null_mut(),
        epg_listbox: ptr::null_mut(),
        video_picture: ptr::null_mut(),
        subtitle_label: ptr::null_mut(),
        stats_label: ptr::null_mut(),
        now_label: ptr::null_mut(),
        ui_tick_source_id: 0,
    });
    ctx.player.set_hdr_preference(&settings.hdr_preference);
    ctx.player.set_decode_mode(&settings.decode_mode);
    ctx.player.set_hls_max_height(settings.hls_max_height);
    ctx.player.set_engine_preference(&settings.engine_preference);
    ctx.player.set_audio_output_mode(&settings.audio_output_mode);
    ctx.player.set_upscaling_mode(&settings.upscaling_mode);
    ctx.player.set_subtitles_enabled(settings.subtitles_enabled);
    ctx.player
        .set_subtitle_delay_ms(settings.subtitle_delay_ms as i32);
    ctx.sync_player_subtitle_appearance();
    ctx.sync_player_network_policy();

    if settings.mcp_enabled {
        set_linux_mcp_enabled(&mut ctx, true);
    }

    unsafe {
        let app_id = CString::new("io.ngjames.ferrite").unwrap();
        let app = (gtk.gtk_application_new)(app_id.as_ptr(), 0);
        if app.is_null() {
            return Err("gtk_application_new failed".to_string());
        }

        let activate_sig = CString::new("activate").unwrap();
        (gtk.g_signal_connect_data)(
            app as *mut c_void,
            activate_sig.as_ptr(),
            on_app_activate as *const c_void,
            &mut *ctx as *mut LinuxGuiContext as *mut c_void,
            ptr::null(),
            0,
        );

        (gtk.g_signal_connect_data)(
            app as *mut c_void,
            c"shutdown".as_ptr(),
            on_app_shutdown as *const c_void,
            &mut *ctx as *mut LinuxGuiContext as *mut c_void,
            ptr::null(),
            0,
        );

        let status = (gtk.g_application_run)(app, 0, ptr::null_mut());
        set_linux_send_to_tv_enabled(&mut ctx, false);
        set_linux_mcp_enabled(&mut ctx, false);
        (gtk.g_object_unref)(app as *mut c_void);
        if status != 0 {
            return Err(format!(
                "GTK4 application exited with code {} (ensure Wayland/X11 DISPLAY is set)",
                status
            ));
        }
    }
    Ok(())
}

unsafe fn add_class(gtk: &GtkApi, w: *mut GtkWidget, cls: &str) {
    if w.is_null() {
        return;
    }
    let cs = CString::new(cls).unwrap();
    (gtk.gtk_widget_add_css_class)(w, cs.as_ptr());
}

unsafe fn make_btn(
    gtk: &GtkApi,
    label: &str,
    cb: unsafe extern "C" fn(*mut GtkWidget, *mut c_void),
    user_data: *mut c_void,
) -> *mut GtkWidget {
    let btn = (gtk.gtk_button_new_with_label)(CString::new(label).unwrap().as_ptr());
    (gtk.g_signal_connect_data)(
        btn as *mut c_void,
        CString::new("clicked").unwrap().as_ptr(),
        cb as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    btn
}

unsafe fn clear_box_children(gtk: &GtkApi, box_w: *mut GtkWidget) {
    if box_w.is_null() {
        return;
    }
    if let (Some(first_fn), Some(rem_fn)) = (gtk.gtk_widget_get_first_child, gtk.gtk_box_remove) {
        while {
            let child = first_fn(box_w);
            if !child.is_null() {
                rem_fn(box_w, child);
                true
            } else {
                false
            }
        } {}
    }
}

/// Synchronizes workspace chrome visibility for explicit player Full Screen, PiP, dedicated Video tab,
/// and centered width-clamped Preferences (`Settings`).
/// Never triggered automatically by OS/WM window maximize/fullscreen events.
unsafe fn sync_linux_workspace_chrome(gtk: &GtkApi, ctx: &mut LinuxGuiContext) {
    let in_player_fs = ctx.is_fullscreen;
    let in_pip = ctx.pip_compact_active;
    let in_settings = ctx.workspace_mode == WorkspaceMode::Settings && !in_player_fs && !in_pip;
    let in_video_tab = ctx.workspace_mode == WorkspaceMode::Video;

    if !ctx.tab_bar_box.is_null() {
        (gtk.gtk_widget_set_visible)(ctx.tab_bar_box, if in_player_fs || in_pip { 0 } else { 1 });
    }
    if !ctx.settings_outer_scroll.is_null() {
        (gtk.gtk_widget_set_visible)(ctx.settings_outer_scroll, if in_settings { 1 } else { 0 });
    }
    if !ctx.workspace_main_container.is_null() {
        (gtk.gtk_widget_set_visible)(
            ctx.workspace_main_container,
            if in_settings { 0 } else { 1 },
        );
    }
    if !ctx.sidebar_box.is_null() {
        (gtk.gtk_widget_set_visible)(
            ctx.sidebar_box,
            if in_player_fs || in_pip || in_settings { 0 } else { 1 },
        );
    }
    if !ctx.chan_col_box.is_null() {
        (gtk.gtk_widget_set_visible)(
            ctx.chan_col_box,
            if in_player_fs || in_pip || in_settings || in_video_tab {
                0
            } else {
                1
            },
        );
    }
    if !ctx.epg_box.is_null() {
        (gtk.gtk_widget_set_visible)(
            ctx.epg_box,
            if !in_player_fs
                && !in_pip
                && !in_settings
                && (ctx.workspace_mode == WorkspaceMode::LiveTv
                    || ctx.workspace_mode == WorkspaceMode::TvGuide)
            {
                1
            } else {
                0
            },
        );
    }
    if !ctx.live_ctrl_bar.is_null() {
        (gtk.gtk_widget_set_visible)(
            ctx.live_ctrl_bar,
            if !in_video_tab && !in_pip { 1 } else { 0 },
        );
    }
    if !ctx.vod_ctrl_bar.is_null() {
        (gtk.gtk_widget_set_visible)(
            ctx.vod_ctrl_bar,
            if in_video_tab && !in_pip { 1 } else { 0 },
        );
    }
    if !ctx.exit_fs_overlay_btn.is_null() {
        (gtk.gtk_widget_set_visible)(ctx.exit_fs_overlay_btn, if in_player_fs { 1 } else { 0 });
    }

    let fs_lbl = if in_player_fs {
        "Exit Full Screen"
    } else {
        "Full Screen"
    };
    if let Ok(cs) = CString::new(fs_lbl) {
        if !ctx.fullscreen_btn.is_null() {
            (gtk.gtk_button_set_label)(ctx.fullscreen_btn, cs.as_ptr());
        }
        if !ctx.vod_fullscreen_btn.is_null() {
            (gtk.gtk_button_set_label)(ctx.vod_fullscreen_btn, cs.as_ptr());
        }
    }
    update_resolution_button_labels(gtk, ctx);
}

unsafe fn update_resolution_button_labels(gtk: &GtkApi, ctx: &LinuxGuiContext) {
    let lbl = if ctx.hls_max_height == 0 {
        "Res: Auto".to_string()
    } else {
        format!("Res: {}p", ctx.hls_max_height)
    };
    if let Ok(cs) = CString::new(lbl) {
        if !ctx.vod_res_btn.is_null() {
            (gtk.gtk_button_set_label)(ctx.vod_res_btn, cs.as_ptr());
        }
        if !ctx.live_res_btn.is_null() {
            (gtk.gtk_button_set_label)(ctx.live_res_btn, cs.as_ptr());
        }
    }
}

unsafe extern "C" fn on_window_key_pressed(
    _ctrl: *mut c_void,
    keyval: c_uint,
    _keycode: c_uint,
    _state: c_uint,
    user_data: *mut c_void,
) -> c_int {
    const GDK_KEY_ESCAPE: c_uint = 0xff1b;
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    if keyval == GDK_KEY_ESCAPE {
        if ctx.is_fullscreen {
            on_exit_fullscreen_clicked(ptr::null_mut(), user_data);
            return 1;
        }
        if ctx.pip_compact_active {
            on_pip_toggle_clicked(ptr::null_mut(), user_data);
            return 1;
        }
    }
    0
}

unsafe extern "C" fn on_app_shutdown(_app: *mut GtkApplication, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    if ctx.ui_tick_source_id != 0 {
        (gtk.g_source_remove)(ctx.ui_tick_source_id);
        ctx.ui_tick_source_id = 0;
    }
    // While GTK owns the main context, the sink can only flush its paintable on this thread.
    ctx.player.stop();
}

unsafe extern "C" fn on_app_activate(app: *mut GtkApplication, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    if !ctx.main_window.is_null() {
        (gtk.gtk_window_present)(ctx.main_window);
        return;
    }

    let display = (gtk.gdk_display_get_default)();
    if !display.is_null() {
        let provider = (gtk.gtk_css_provider_new)();
        ctx.css_provider = provider;
        apply_linux_theme(gtk, ctx);
        (gtk.gtk_style_context_add_provider_for_display)(
            display,
            provider,
            GTK_STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let win = (gtk.gtk_application_window_new)(app);
    ctx.main_window = win;
    let title = CString::new("Ferrite — Universal Media & IPTV Player").unwrap();
    (gtk.gtk_window_set_title)(win, title.as_ptr());
    (gtk.gtk_window_set_default_size)(win, 1440, 840);
    // Enforce minimum desktop window size (960x600)
    (gtk.gtk_widget_set_size_request)(win, MIN_LINUX_WINDOW_WIDTH, MIN_LINUX_WINDOW_HEIGHT);

    if let (Some(new_key_ctrl), Some(add_ctrl)) =
        (gtk.gtk_event_controller_key_new, gtk.gtk_widget_add_controller)
    {
        let key_ctrl = new_key_ctrl();
        if !key_ctrl.is_null() {
            (gtk.g_signal_connect_data)(
                key_ctrl,
                CString::new("key-pressed").unwrap().as_ptr(),
                on_window_key_pressed as *const c_void,
                user_data,
                ptr::null(),
                0,
            );
            add_ctrl(win, key_ctrl);
        }
    }

    let root_vbox = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 0);

    // 0. Top Workspace Mode Bar (7 workspaces: Library, Live TV, dedicated Video, TV Guide, Shares, Plugins, Preferences)
    let tab_bar = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 6);
    add_class(gtk, tab_bar, "tabbar");
    (gtk.gtk_box_append)(tab_bar, make_btn(gtk, "Library", on_tab_library_clicked, user_data));
    (gtk.gtk_box_append)(tab_bar, make_btn(gtk, "Live TV", on_tab_livetv_clicked, user_data));
    (gtk.gtk_box_append)(tab_bar, make_btn(gtk, "Video", on_tab_video_clicked, user_data));
    (gtk.gtk_box_append)(tab_bar, make_btn(gtk, "TV Guide", on_tab_guide_clicked, user_data));
    (gtk.gtk_box_append)(tab_bar, make_btn(gtk, "Shares", on_tab_shares_clicked, user_data));
    (gtk.gtk_box_append)(tab_bar, make_btn(gtk, "Plugins", on_tab_plugins_clicked, user_data));
    let spacer = (gtk.gtk_label_new)(CString::new("").unwrap().as_ptr());
    (gtk.gtk_widget_set_hexpand)(spacer, 1);
    (gtk.gtk_box_append)(tab_bar, spacer);
    (gtk.gtk_box_append)(tab_bar, make_btn(gtk, "PiP", on_pip_toggle_clicked, user_data));
    (gtk.gtk_box_append)(tab_bar, make_btn(gtk, "Preferences", on_tab_settings_clicked, user_data));
    if let (Some(handle_new), Some(handle_set_child)) =
        (gtk.gtk_window_handle_new, gtk.gtk_window_handle_set_child)
    {
        let handle = handle_new();
        if !handle.is_null() {
            handle_set_child(handle, tab_bar);
            ctx.tab_bar_box = handle;
            (gtk.gtk_box_append)(root_vbox, handle);
        } else {
            ctx.tab_bar_box = tab_bar;
            (gtk.gtk_box_append)(root_vbox, tab_bar);
        }
    } else {
        ctx.tab_bar_box = tab_bar;
        (gtk.gtk_box_append)(root_vbox, tab_bar);
    }

    // 1. Left Resizable Sidebar (min width 160px, initial persisted `sidebar_width`)
    let sidebar = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 8);
    (gtk.gtk_widget_set_size_request)(sidebar, 160, -1);
    add_class(gtk, sidebar, "sidebar");
    ctx.sidebar_box = sidebar;

    let brand = (gtk.gtk_label_new)(CString::new("Ferrite v0.3").unwrap().as_ptr());
    (gtk.gtk_label_set_xalign)(brand, 0.0);
    (gtk.gtk_box_append)(sidebar, brand);

    let import_entry = (gtk.gtk_entry_new)();
    let ph = CString::new("M3U/M3U8, xtream://, /path, socks5://, or cast://").unwrap();
    (gtk.gtk_entry_set_placeholder_text)(import_entry, ph.as_ptr());
    ctx.import_entry = import_entry;
    (gtk.gtk_box_append)(sidebar, import_entry);

    let import_btn = make_btn(gtk, "+ Add Source / M3U8 / Path", on_import_clicked, user_data);
    (gtk.gtk_box_append)(sidebar, import_btn);

    let groups_scroll = (gtk.gtk_scrolled_window_new)();
    (gtk.gtk_widget_set_vexpand)(groups_scroll, 1);
    let groups_lb = (gtk.gtk_list_box_new)();
    ctx.groups_listbox = groups_lb;
    (gtk.g_signal_connect_data)(
        groups_lb as *mut c_void,
        CString::new("row-activated").unwrap().as_ptr(),
        on_group_row_activated as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    (gtk.gtk_scrolled_window_set_child)(groups_scroll, groups_lb);
    (gtk.gtk_box_append)(sidebar, groups_scroll);

    // 2. Resizable Middle Column: Active Workspace List + M3U8 Filter Chips + Library Delete Controls
    let chan_col = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 8);
    (gtk.gtk_widget_set_size_request)(chan_col, 240, -1);
    add_class(gtk, chan_col, "channellist");
    ctx.chan_col_box = chan_col;

    let pane_hdr = (gtk.gtk_label_new)(CString::new("Live TV Channels").unwrap().as_ptr());
    (gtk.gtk_label_set_xalign)(pane_hdr, 0.0);
    ctx.pane_title_label = pane_hdr;
    (gtk.gtk_box_append)(chan_col, pane_hdr);

    let search_entry = (gtk.gtk_entry_new)();
    (gtk.gtk_entry_set_placeholder_text)(
        search_entry,
        CString::new("Search channels & library (FTS5)…").unwrap().as_ptr(),
    );
    ctx.search_entry = search_entry;
    (gtk.g_signal_connect_data)(
        search_entry as *mut c_void,
        CString::new("changed").unwrap().as_ptr(),
        on_search_changed as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    (gtk.gtk_box_append)(chan_col, search_entry);

    let filter_bar = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 4);
    ctx.filter_bar_box = filter_bar;
    (gtk.gtk_box_append)(chan_col, filter_bar);

    let chan_scroll = (gtk.gtk_scrolled_window_new)();
    (gtk.gtk_widget_set_vexpand)(chan_scroll, 1);
    let chan_lb = (gtk.gtk_list_box_new)();
    ctx.channels_listbox = chan_lb;
    (gtk.g_signal_connect_data)(
        chan_lb as *mut c_void,
        CString::new("row-activated").unwrap().as_ptr(),
        on_channel_row_activated as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    (gtk.gtk_scrolled_window_set_child)(chan_scroll, chan_lb);
    (gtk.gtk_box_append)(chan_col, chan_scroll);

    // 3. Center Video Stage (GtkOverlay with Compact Wrapping Statistics Card, Explicit Exit Full Screen, & Subtitles)
    let stage_col = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 0);
    (gtk.gtk_widget_set_hexpand)(stage_col, 1);
    (gtk.gtk_widget_set_vexpand)(stage_col, 1);
    add_class(gtk, stage_col, "videostage");
    ctx.stage_col_box = stage_col;

    let overlay = (gtk.gtk_overlay_new)();
    (gtk.gtk_widget_set_hexpand)(overlay, 1);
    (gtk.gtk_widget_set_vexpand)(overlay, 1);

    let picture = (gtk.gtk_picture_new)();
    (gtk.gtk_picture_set_can_shrink)(picture, 1);
    if let Some(set_fit) = gtk.gtk_picture_set_content_fit {
        set_fit(picture, 0); // GTK_CONTENT_FIT_CONTAIN
    }
    (gtk.gtk_widget_set_hexpand)(picture, 1);
    (gtk.gtk_widget_set_vexpand)(picture, 1);
    ctx.video_picture = picture;
    (gtk.gtk_overlay_set_child)(overlay, picture);

    // Compact, content-hugging, line-wrapping Playback Statistics overlay (top-right, never 100% width)
    let stats_lbl = (gtk.gtk_label_new)(
        CString::new("Ferrite Linux · Local Stream Statistics")
            .unwrap()
            .as_ptr(),
    );
    (gtk.gtk_label_set_xalign)(stats_lbl, 0.0);
    if let Some(wrap) = gtk.gtk_label_set_wrap {
        wrap(stats_lbl, 1);
    }
    if let Some(wrap_mode) = gtk.gtk_label_set_wrap_mode {
        wrap_mode(stats_lbl, PANGO_WRAP_WORD_CHAR);
    }
    if let Some(max_chars) = gtk.gtk_label_set_max_width_chars {
        max_chars(stats_lbl, 44);
    }
    (gtk.gtk_widget_set_hexpand)(stats_lbl, 0);
    (gtk.gtk_widget_set_halign)(stats_lbl, GTK_ALIGN_END);
    (gtk.gtk_widget_set_valign)(stats_lbl, GTK_ALIGN_START);
    (gtk.gtk_widget_set_margin_top)(stats_lbl, 12);
    if let Some(m_end) = gtk.gtk_widget_set_margin_end {
        m_end(stats_lbl, 12);
    }
    add_class(gtk, stats_lbl, "statscard");
    (gtk.gtk_widget_set_visible)(stats_lbl, 0);
    ctx.stats_label = stats_lbl;
    (gtk.gtk_overlay_add_overlay)(overlay, stats_lbl);

    // Explicit Floating Exit Full Screen Button (top-left of video overlay when in player fullscreen)
    let exit_fs_btn = make_btn(gtk, "Exit Full Screen", on_exit_fullscreen_clicked, user_data);
    add_class(gtk, exit_fs_btn, "exitfsbtn");
    (gtk.gtk_widget_set_halign)(exit_fs_btn, GTK_ALIGN_START);
    (gtk.gtk_widget_set_valign)(exit_fs_btn, GTK_ALIGN_START);
    (gtk.gtk_widget_set_margin_top)(exit_fs_btn, 12);
    if let Some(m_start) = gtk.gtk_widget_set_margin_start {
        m_start(exit_fs_btn, 12);
    }
    (gtk.gtk_widget_set_visible)(exit_fs_btn, 0);
    ctx.exit_fs_overlay_btn = exit_fs_btn;
    (gtk.gtk_overlay_add_overlay)(overlay, exit_fs_btn);

    // Subtitle overlay (bottom/middle/top)
    let sub_lbl = (gtk.gtk_label_new)(CString::new("").unwrap().as_ptr());
    add_class(gtk, sub_lbl, "subtitlelabel");
    if let Some(wrap) = gtk.gtk_label_set_wrap {
        wrap(sub_lbl, 1);
    }
    (gtk.gtk_widget_set_halign)(sub_lbl, GTK_ALIGN_CENTER);
    (gtk.gtk_widget_set_valign)(sub_lbl, GTK_ALIGN_END);
    (gtk.gtk_widget_set_margin_bottom)(sub_lbl, 28);
    (gtk.gtk_widget_set_visible)(sub_lbl, 0);
    ctx.subtitle_label = sub_lbl;
    apply_linux_theme(gtk, ctx);
    (gtk.gtk_overlay_add_overlay)(overlay, sub_lbl);

    (gtk.gtk_box_append)(stage_col, overlay);

    // 3A. Live TV Playback Control Bar
    let ctrl_bar = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 6);
    add_class(gtk, ctrl_bar, "controlbar");
    ctx.live_ctrl_bar = ctrl_bar;

    (gtk.gtk_box_append)(ctrl_bar, make_btn(gtk, "Play/Pause", on_play_pause_clicked, user_data));
    (gtk.gtk_box_append)(ctrl_bar, make_btn(gtk, "↑ Prev", on_prev_clicked, user_data));
    (gtk.gtk_box_append)(ctrl_bar, make_btn(gtk, "↓ Next", on_next_clicked, user_data));
    (gtk.gtk_box_append)(ctrl_bar, make_btn(gtk, "★ Fav", on_fav_clicked, user_data));
    (gtk.gtk_box_append)(ctrl_bar, make_btn(gtk, "Copy Link", on_copy_stream_link_clicked, user_data));
    let live_res = make_btn(gtk, "Res: Auto", on_hls_res_clicked, user_data);
    ctx.live_res_btn = live_res;
    (gtk.gtk_box_append)(ctrl_bar, live_res);
    (gtk.gtk_box_append)(ctrl_bar, make_btn(gtk, "Audio", on_audio_track_clicked, user_data));
    (gtk.gtk_box_append)(ctrl_bar, make_btn(gtk, "Sub", on_subtitle_track_clicked, user_data));
    (gtk.gtk_box_append)(ctrl_bar, make_btn(gtk, "Cast", on_cast_clicked, user_data));
    (gtk.gtk_box_append)(ctrl_bar, make_btn(gtk, "Stats", on_stats_toggle_clicked, user_data));
    let fs_btn = make_btn(gtk, "Full Screen", on_fullscreen_toggle_clicked, user_data);
    ctx.fullscreen_btn = fs_btn;
    (gtk.gtk_box_append)(ctrl_bar, fs_btn);

    let now_lbl = (gtk.gtk_label_new)(
        CString::new("Select a channel or open a video in the Video tab")
            .unwrap()
            .as_ptr(),
    );
    (gtk.gtk_label_set_xalign)(now_lbl, 0.0);
    if let Some(ellipsize) = gtk.gtk_label_set_ellipsize {
        ellipsize(now_lbl, 3); // PANGO_ELLIPSIZE_END
    }
    (gtk.gtk_widget_set_hexpand)(now_lbl, 1);
    ctx.now_label = now_lbl;
    (gtk.gtk_box_append)(ctrl_bar, now_lbl);

    let live_ctrl_scroll = (gtk.gtk_scrolled_window_new)();
    (gtk.gtk_widget_set_hexpand)(live_ctrl_scroll, 1);
    if let Some(set_policy) = gtk.gtk_scrolled_window_set_policy {
        set_policy(live_ctrl_scroll, 1, 2); // AUTOMATIC horiz, NEVER vert
    }
    (gtk.gtk_scrolled_window_set_child)(live_ctrl_scroll, ctrl_bar);
    ctx.live_ctrl_bar = live_ctrl_scroll;
    (gtk.gtk_box_append)(stage_col, live_ctrl_scroll);

    // 3B. Dedicated Video (VOD) Tab Transport Bar (`-10s`, `Play/Pause`, `+10s`, `Stop`, Timeline Scrubber, Speed, M3U8 Resolution, Full Screen)
    let vod_bar = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 6);
    add_class(gtk, vod_bar, "vodbar");

    (gtk.gtk_box_append)(vod_bar, make_btn(gtk, "-10s", on_vod_seek_back_clicked, user_data));
    (gtk.gtk_box_append)(vod_bar, make_btn(gtk, "Play/Pause", on_play_pause_clicked, user_data));
    (gtk.gtk_box_append)(vod_bar, make_btn(gtk, "+10s", on_vod_seek_fwd_clicked, user_data));
    (gtk.gtk_box_append)(vod_bar, make_btn(gtk, "Stop", on_vod_stop_clicked, user_data));

    if let Some(scale_new) = gtk.gtk_scale_new_with_range {
        let scale = scale_new(GTK_ORIENTATION_HORIZONTAL, 0.0, 1000.0, 1.0);
        if !scale.is_null() {
            (gtk.gtk_widget_set_hexpand)(scale, 1);
            (gtk.gtk_widget_set_size_request)(scale, 140, -1);
            (gtk.g_signal_connect_data)(
                scale as *mut c_void,
                CString::new("value-changed").unwrap().as_ptr(),
                on_vod_scale_value_changed as *const c_void,
                user_data,
                ptr::null(),
                0,
            );
            ctx.vod_scale = scale;
            (gtk.gtk_box_append)(vod_bar, scale);
        }
    }

    let vod_time = (gtk.gtk_label_new)(CString::new("00:00 / 00:00").unwrap().as_ptr());
    ctx.vod_time_label = vod_time;
    (gtk.gtk_box_append)(vod_bar, vod_time);

    let spd_btn = make_btn(gtk, "1.0x", on_vod_speed_clicked, user_data);
    ctx.vod_speed_btn = spd_btn;
    (gtk.gtk_box_append)(vod_bar, spd_btn);

    let vod_res = make_btn(gtk, "Res: Auto", on_hls_res_clicked, user_data);
    ctx.vod_res_btn = vod_res;
    (gtk.gtk_box_append)(vod_bar, vod_res);

    (gtk.gtk_box_append)(vod_bar, make_btn(gtk, "Audio", on_audio_track_clicked, user_data));
    (gtk.gtk_box_append)(vod_bar, make_btn(gtk, "Sub", on_subtitle_track_clicked, user_data));
    (gtk.gtk_box_append)(vod_bar, make_btn(gtk, "Stats", on_stats_toggle_clicked, user_data));
    let vod_fs = make_btn(gtk, "Full Screen", on_fullscreen_toggle_clicked, user_data);
    ctx.vod_fullscreen_btn = vod_fs;
    (gtk.gtk_box_append)(vod_bar, vod_fs);

    let vod_ctrl_scroll = (gtk.gtk_scrolled_window_new)();
    (gtk.gtk_widget_set_hexpand)(vod_ctrl_scroll, 1);
    if let Some(set_policy) = gtk.gtk_scrolled_window_set_policy {
        set_policy(vod_ctrl_scroll, 1, 2); // AUTOMATIC horiz, NEVER vert
    }
    (gtk.gtk_scrolled_window_set_child)(vod_ctrl_scroll, vod_bar);
    (gtk.gtk_widget_set_visible)(vod_ctrl_scroll, 0);
    ctx.vod_ctrl_bar = vod_ctrl_scroll;

    (gtk.gtk_box_append)(stage_col, vod_ctrl_scroll);

    // 4. Right Column: EPG Schedule & Click-to-Replay Catch-up (Live TV / TV Guide)
    let epg_col = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 8);
    (gtk.gtk_widget_set_size_request)(epg_col, 260, -1);
    add_class(gtk, epg_col, "epgpanel");
    ctx.epg_box = epg_col;

    let epg_hdr = (gtk.gtk_label_new)(CString::new("Programme Guide & Catch-up").unwrap().as_ptr());
    (gtk.gtk_label_set_xalign)(epg_hdr, 0.0);
    (gtk.gtk_box_append)(epg_col, epg_hdr);

    let epg_scroll = (gtk.gtk_scrolled_window_new)();
    (gtk.gtk_widget_set_vexpand)(epg_scroll, 1);
    let epg_lb = (gtk.gtk_list_box_new)();
    ctx.epg_listbox = epg_lb;
    (gtk.g_signal_connect_data)(
        epg_lb as *mut c_void,
        CString::new("row-activated").unwrap().as_ptr(),
        on_epg_row_activated as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    (gtk.gtk_scrolled_window_set_child)(epg_scroll, epg_lb);
    (gtk.gtk_box_append)(epg_col, epg_scroll);

    // Assemble Resizable `GtkPaned` Workspace (`outer_paned`: sidebar | `inner_paned`: list | stage+epg)
    let stage_and_epg = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 1);
    (gtk.gtk_widget_set_hexpand)(stage_and_epg, 1);
    (gtk.gtk_widget_set_vexpand)(stage_and_epg, 1);
    (gtk.gtk_box_append)(stage_and_epg, stage_col);
    (gtk.gtk_box_append)(stage_and_epg, epg_col);

    if let (Some(paned_new), Some(set_start), Some(set_end), Some(set_pos)) = (
        gtk.gtk_paned_new,
        gtk.gtk_paned_set_start_child,
        gtk.gtk_paned_set_end_child,
        gtk.gtk_paned_set_position,
    ) {
        let inner = paned_new(GTK_ORIENTATION_HORIZONTAL);
        set_start(inner, chan_col);
        set_end(inner, stage_and_epg);
        set_pos(inner, 340);
        if let Some(sh_s) = gtk.gtk_paned_set_shrink_start_child {
            sh_s(inner, 0);
        }
        if let Some(sh_e) = gtk.gtk_paned_set_shrink_end_child {
            sh_e(inner, 0);
        }
        if let Some(rs_s) = gtk.gtk_paned_set_resize_start_child {
            rs_s(inner, 0);
        }
        if let Some(wh) = gtk.gtk_paned_set_wide_handle {
            wh(inner, 1);
        }
        ctx.inner_paned = inner;

        let outer = paned_new(GTK_ORIENTATION_HORIZONTAL);
        (gtk.gtk_widget_set_hexpand)(outer, 1);
        (gtk.gtk_widget_set_vexpand)(outer, 1);
        set_start(outer, sidebar);
        set_end(outer, inner);
        set_pos(outer, ctx.sidebar_width.clamp(160, 520));
        if let Some(sh_s) = gtk.gtk_paned_set_shrink_start_child {
            sh_s(outer, 0);
        }
        if let Some(sh_e) = gtk.gtk_paned_set_shrink_end_child {
            sh_e(outer, 0);
        }
        if let Some(rs_s) = gtk.gtk_paned_set_resize_start_child {
            rs_s(outer, 0);
        }
        if let Some(wh) = gtk.gtk_paned_set_wide_handle {
            wh(outer, 1);
        }
        ctx.outer_paned = outer;
        ctx.workspace_main_container = outer;
        (gtk.gtk_box_append)(root_vbox, outer);
    } else {
        let root_hbox = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 1);
        (gtk.gtk_widget_set_hexpand)(root_hbox, 1);
        (gtk.gtk_widget_set_vexpand)(root_hbox, 1);
        (gtk.gtk_box_append)(root_hbox, sidebar);
        (gtk.gtk_box_append)(root_hbox, chan_col);
        (gtk.gtk_box_append)(root_hbox, stage_and_epg);
        ctx.workspace_main_container = root_hbox;
        (gtk.gtk_box_append)(root_vbox, root_hbox);
    }

    // 5. Centered Width-Clamped Responsive Preferences View (`<= 740px`, never 100% stretched)
    let settings_scroll = (gtk.gtk_scrolled_window_new)();
    (gtk.gtk_widget_set_hexpand)(settings_scroll, 1);
    (gtk.gtk_widget_set_vexpand)(settings_scroll, 1);
    let settings_center_col = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 10);
    (gtk.gtk_widget_set_halign)(settings_center_col, GTK_ALIGN_CENTER);
    (gtk.gtk_widget_set_valign)(settings_center_col, GTK_ALIGN_START);
    (gtk.gtk_widget_set_margin_top)(settings_center_col, 22);
    (gtk.gtk_widget_set_margin_bottom)(settings_center_col, 28);
    (gtk.gtk_widget_set_size_request)(settings_center_col, CLAMPED_SETTINGS_WIDTH, -1);
    add_class(gtk, settings_center_col, "settingscard");

    let settings_hdr = (gtk.gtk_label_new)(
        CString::new("Ferrite Preferences (Click any preference row to adjust)")
            .unwrap()
            .as_ptr(),
    );
    (gtk.gtk_label_set_xalign)(settings_hdr, 0.0);
    (gtk.gtk_box_append)(settings_center_col, settings_hdr);

    let settings_lb = (gtk.gtk_list_box_new)();
    ctx.settings_listbox = settings_lb;
    (gtk.g_signal_connect_data)(
        settings_lb as *mut c_void,
        CString::new("row-activated").unwrap().as_ptr(),
        on_settings_row_activated as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    (gtk.gtk_box_append)(settings_center_col, settings_lb);
    (gtk.gtk_scrolled_window_set_child)(settings_scroll, settings_center_col);
    (gtk.gtk_widget_set_visible)(settings_scroll, 0);
    ctx.settings_outer_scroll = settings_scroll;
    (gtk.gtk_box_append)(root_vbox, settings_scroll);

    (gtk.gtk_window_set_child)(win, root_vbox);
    sync_linux_workspace_chrome(gtk, ctx);
    refresh_all_lists(gtk, ctx);
    (gtk.gtk_window_present)(win);

    if ctx.ui_tick_source_id != 0 {
        (gtk.g_source_remove)(ctx.ui_tick_source_id);
    }
    ctx.ui_tick_source_id = (gtk.g_timeout_add)(250, on_ui_tick, user_data);
}

unsafe fn set_status_label(gtk: &GtkApi, ctx: &LinuxGuiContext, msg: &str) {
    if !ctx.now_label.is_null() {
        if let Ok(cs) = CString::new(msg) {
            (gtk.gtk_label_set_text)(ctx.now_label, cs.as_ptr());
        }
    }
}

unsafe fn set_pane_title(gtk: &GtkApi, ctx: &LinuxGuiContext, title: &str) {
    if !ctx.pane_title_label.is_null() {
        if let Ok(cs) = CString::new(title) {
            (gtk.gtk_label_set_text)(ctx.pane_title_label, cs.as_ptr());
        }
    }
}

unsafe fn append_pane_row_to(gtk: &GtkApi, listbox: *mut GtkWidget, text: &str) {
    if listbox.is_null() {
        return;
    }
    if let Ok(cs) = CString::new(text) {
        let lbl = (gtk.gtk_label_new)(cs.as_ptr());
        (gtk.gtk_label_set_xalign)(lbl, 0.0);
        if let Some(wrap) = gtk.gtk_label_set_wrap {
            wrap(lbl, 1);
        }
        (gtk.gtk_list_box_append)(listbox, lbl);
    }
}

/// Appends a deletable row (with an explicit `✕` delete button on the right) for Library & Shares lists.
unsafe fn append_deletable_pane_row(
    gtk: &GtkApi,
    ctx: &LinuxGuiContext,
    text: &str,
    user_data: *mut c_void,
) {
    if ctx.channels_listbox.is_null() {
        return;
    }
    let row_box = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 6);
    if let Ok(cs) = CString::new(text) {
        let lbl = (gtk.gtk_label_new)(cs.as_ptr());
        (gtk.gtk_label_set_xalign)(lbl, 0.0);
        (gtk.gtk_widget_set_hexpand)(lbl, 1);
        if let Some(ellipsize) = gtk.gtk_label_set_ellipsize {
            ellipsize(lbl, 3);
        }
        (gtk.gtk_box_append)(row_box, lbl);
    }
    let del_btn = make_btn(gtk, "✕", on_delete_row_btn_clicked, user_data);
    add_class(gtk, del_btn, "deletebtn");
    (gtk.gtk_widget_set_halign)(del_btn, GTK_ALIGN_END);
    (gtk.gtk_box_append)(row_box, del_btn);
    (gtk.gtk_list_box_append)(ctx.channels_listbox, row_box);
}

unsafe extern "C" fn on_delete_row_btn_clicked(btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let Some(parent_fn) = gtk.gtk_widget_get_parent else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let row_box = parent_fn(btn);
    if row_box.is_null() {
        return;
    }
    let list_row = parent_fn(row_box);
    if list_row.is_null() {
        return;
    }
    let idx = (gtk.gtk_list_box_row_get_index)(list_row);
    if idx < 0 {
        return;
    }
    let idx = idx as usize;
    match ctx.workspace_mode {
        WorkspaceMode::Library => {
            if let Some(item) = ctx.media_items.get(idx).cloned() {
                if let Ok(g) = ctx.store.lock() {
                    let _ = g.delete_media_item(item.id);
                }
                set_status_label(gtk, ctx, &format!("Deleted '{}' from Library", item.title));
                refresh_channels_list(gtk, ctx);
            }
        }
        WorkspaceMode::Shares => {
            if let Some(share) = ctx.shares.get(idx).cloned() {
                if let Ok(g) = ctx.store.lock() {
                    let _ = g.delete_media_share(share.id);
                }
                set_status_label(gtk, ctx, &format!("Removed share '{}'", share.name));
                refresh_channels_list(gtk, ctx);
            }
        }
        _ => {}
    }
}

unsafe fn rebuild_filter_bar(gtk: &GtkApi, ctx: &mut LinuxGuiContext) {
    if ctx.filter_bar_box.is_null() {
        return;
    }
    clear_box_children(gtk, ctx.filter_bar_box);
    let user_data = ctx as *mut LinuxGuiContext as *mut c_void;

    match ctx.workspace_mode {
        WorkspaceMode::LiveTv => {
            (gtk.gtk_widget_set_visible)(ctx.filter_bar_box, 1);
            let chips: &[(&str, &str, unsafe extern "C" fn(*mut GtkWidget, *mut c_void))] = &[
                ("all", "All", on_live_filter_all),
                ("m3u8", "M3U8", on_live_filter_m3u8),
                ("ts", "TS", on_live_filter_ts),
                ("udp", "UDP", on_live_filter_udp),
                ("catchup", "Catch-up", on_live_filter_catchup),
            ];
            for (code, label, cb) in chips {
                let text = if ctx.live_stream_filter == *code {
                    format!("● {label}")
                } else {
                    (*label).to_string()
                };
                (gtk.gtk_box_append)(ctx.filter_bar_box, make_btn(gtk, &text, *cb, user_data));
            }
        }
        WorkspaceMode::Library => {
            (gtk.gtk_widget_set_visible)(ctx.filter_bar_box, 1);
            let chips: &[(&str, &str, unsafe extern "C" fn(*mut GtkWidget, *mut c_void))] = &[
                ("all", "All", on_lib_filter_all),
                ("m3u8", "M3U8", on_lib_filter_m3u8),
                ("movie", "Movies", on_lib_filter_movie),
                ("episode", "Series", on_lib_filter_episode),
            ];
            for (code, label, cb) in chips {
                let text = if ctx.library_filter == *code {
                    format!("● {label}")
                } else {
                    (*label).to_string()
                };
                (gtk.gtk_box_append)(ctx.filter_bar_box, make_btn(gtk, &text, *cb, user_data));
            }
            let clr_btn = make_btn(gtk, "Clear All", on_library_clear_all_clicked, user_data);
            add_class(gtk, clr_btn, "deletebtn");
            (gtk.gtk_box_append)(ctx.filter_bar_box, clr_btn);
        }
        _ => {
            (gtk.gtk_widget_set_visible)(ctx.filter_bar_box, 0);
        }
    }
}

unsafe extern "C" fn on_live_filter_all(_b: *mut GtkWidget, u: *mut c_void) {
    set_live_filter(u, "all");
}
unsafe extern "C" fn on_live_filter_m3u8(_b: *mut GtkWidget, u: *mut c_void) {
    set_live_filter(u, "m3u8");
}
unsafe extern "C" fn on_live_filter_ts(_b: *mut GtkWidget, u: *mut c_void) {
    set_live_filter(u, "ts");
}
unsafe extern "C" fn on_live_filter_udp(_b: *mut GtkWidget, u: *mut c_void) {
    set_live_filter(u, "udp");
}
unsafe extern "C" fn on_live_filter_catchup(_b: *mut GtkWidget, u: *mut c_void) {
    set_live_filter(u, "catchup");
}

unsafe fn set_live_filter(user_data: *mut c_void, code: &str) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    ctx.live_stream_filter = code.to_string();
    refresh_channels_list(gtk, ctx);
}

unsafe extern "C" fn on_lib_filter_all(_b: *mut GtkWidget, u: *mut c_void) {
    set_lib_filter(u, "all");
}
unsafe extern "C" fn on_lib_filter_m3u8(_b: *mut GtkWidget, u: *mut c_void) {
    set_lib_filter(u, "m3u8");
}
unsafe extern "C" fn on_lib_filter_movie(_b: *mut GtkWidget, u: *mut c_void) {
    set_lib_filter(u, "movie");
}
unsafe extern "C" fn on_lib_filter_episode(_b: *mut GtkWidget, u: *mut c_void) {
    set_lib_filter(u, "episode");
}

unsafe fn set_lib_filter(user_data: *mut c_void, code: &str) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    ctx.library_filter = code.to_string();
    refresh_channels_list(gtk, ctx);
}

unsafe extern "C" fn on_library_clear_all_clicked(_b: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let removed = ctx
        .store
        .lock()
        .ok()
        .and_then(|g| g.clear_media_items(None).ok())
        .unwrap_or(0);
    set_status_label(gtk, ctx, &format!("Cleared {} item(s) from Library", removed));
    refresh_channels_list(gtk, ctx);
}

unsafe fn switch_workspace_mode(gtk: &GtkApi, ctx: &mut LinuxGuiContext, mode: WorkspaceMode) {
    ctx.workspace_mode = mode;
    sync_linux_workspace_chrome(gtk, ctx);
    refresh_channels_list(gtk, ctx);
}

unsafe extern "C" fn on_tab_library_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    if let Ok(gtk) = GtkApi::get() {
        switch_workspace_mode(gtk, &mut *(user_data as *mut LinuxGuiContext), WorkspaceMode::Library);
    }
}

unsafe extern "C" fn on_tab_livetv_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    if let Ok(gtk) = GtkApi::get() {
        switch_workspace_mode(gtk, &mut *(user_data as *mut LinuxGuiContext), WorkspaceMode::LiveTv);
    }
}

unsafe extern "C" fn on_tab_video_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    if let Ok(gtk) = GtkApi::get() {
        switch_workspace_mode(gtk, &mut *(user_data as *mut LinuxGuiContext), WorkspaceMode::Video);
    }
}

unsafe extern "C" fn on_tab_guide_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    if let Ok(gtk) = GtkApi::get() {
        switch_workspace_mode(gtk, &mut *(user_data as *mut LinuxGuiContext), WorkspaceMode::TvGuide);
    }
}

unsafe extern "C" fn on_tab_shares_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    if let Ok(gtk) = GtkApi::get() {
        switch_workspace_mode(gtk, &mut *(user_data as *mut LinuxGuiContext), WorkspaceMode::Shares);
    }
}

unsafe extern "C" fn on_tab_plugins_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    if let Ok(gtk) = GtkApi::get() {
        switch_workspace_mode(gtk, &mut *(user_data as *mut LinuxGuiContext), WorkspaceMode::Plugins);
    }
}

unsafe extern "C" fn on_tab_settings_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    if let Ok(gtk) = GtkApi::get() {
        switch_workspace_mode(gtk, &mut *(user_data as *mut LinuxGuiContext), WorkspaceMode::Settings);
    }
}

unsafe extern "C" fn on_pip_toggle_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    if !ctx.pip_enabled {
        set_status_label(gtk, ctx, "PiP is disabled in Preferences");
        return;
    }
    if ctx.is_fullscreen && !ctx.main_window.is_null() {
        (gtk.gtk_window_unfullscreen)(ctx.main_window);
        ctx.is_fullscreen = false;
    }
    ctx.pip_compact_active = !ctx.pip_compact_active;
    if !ctx.main_window.is_null() {
        if ctx.pip_compact_active {
            (gtk.gtk_widget_set_size_request)(ctx.main_window, 360, 210);
            (gtk.gtk_window_set_default_size)(ctx.main_window, 480, 270);
        } else {
            (gtk.gtk_widget_set_size_request)(
                ctx.main_window,
                MIN_LINUX_WINDOW_WIDTH,
                MIN_LINUX_WINDOW_HEIGHT,
            );
            (gtk.gtk_window_set_default_size)(ctx.main_window, 1440, 840);
        }
    }
    sync_linux_workspace_chrome(gtk, ctx);
    set_status_label(
        gtk,
        ctx,
        if ctx.pip_compact_active {
            "PiP Mini-Player ON (Esc to restore)"
        } else {
            "PiP Mini-Player OFF"
        },
    );
}

unsafe fn refresh_all_lists(gtk: &GtkApi, ctx: &mut LinuxGuiContext) {
    if let Ok(guard) = ctx.store.lock() {
        ctx.groups = guard.list_groups(None).unwrap_or_default();
        ctx.now_playing = guard
            .list_now_playing(None, unix_now())
            .unwrap_or_default()
            .into_iter()
            .map(|item| (item.channel_id, item))
            .collect();
    }

    (gtk.gtk_list_box_remove_all)(ctx.groups_listbox);
    for label in ["All Channels".to_string(), "★ Favorites".to_string()]
        .into_iter()
        .chain(ctx.groups.iter().map(|g| format!("{} ({})", g.name, g.channel_count)))
    {
        if let Ok(cs) = CString::new(label) {
            let lbl = (gtk.gtk_label_new)(cs.as_ptr());
            (gtk.gtk_label_set_xalign)(lbl, 0.0);
            (gtk.gtk_list_box_append)(ctx.groups_listbox, lbl);
        }
    }
    refresh_channels_list(gtk, ctx);
}

fn format_hhmm(ts: i64) -> String {
    let secs = ts.rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, (secs % 3600) / 60)
}

unsafe fn refresh_channels_list(gtk: &GtkApi, ctx: &mut LinuxGuiContext) {
    rebuild_filter_bar(gtk, ctx);
    if !ctx.channels_listbox.is_null() {
        (gtk.gtk_list_box_remove_all)(ctx.channels_listbox);
    }
    if !ctx.settings_listbox.is_null() && ctx.workspace_mode == WorkspaceMode::Settings {
        (gtk.gtk_list_box_remove_all)(ctx.settings_listbox);
    }
    let q = ctx.search_query.trim().to_string();
    let user_data = ctx as *mut LinuxGuiContext as *mut c_void;

    match ctx.workspace_mode {
        WorkspaceMode::LiveTv => {
            set_pane_title(gtk, ctx, "Live TV Channels");
            let (grp_opt, fav_only): (Option<String>, bool) = match &ctx.filter {
                GroupFilter::All => (None, false),
                GroupFilter::Favorites => (None, true),
                GroupFilter::Named(g) => (Some(g.clone()), false),
            };
            let stream_f = if ctx.live_stream_filter == "all" {
                None
            } else {
                Some(ctx.live_stream_filter.as_str())
            };
            let search_f = if q.is_empty() {
                None
            } else {
                Some(q.as_str())
            };
            if let Ok(guard) = ctx.store.lock() {
                ctx.channels = guard
                    .list_channels_filtered(None, grp_opt.as_deref(), fav_only, stream_f, search_f, false)
                    .unwrap_or_default();
            }
            for ch in &ctx.channels {
                let fav = if ch.is_favorite { " ★" } else { "" };
                let cu = if ch.has_catchup { " ↺" } else { "" };
                let proto = classify_stream_protocol(&ch.active_url).to_uppercase();
                let sub = ctx
                    .now_playing
                    .get(&ch.id)
                    .map(|n| n.title.as_str())
                    .unwrap_or(ch.group_name.as_str());
                append_pane_row_to(
                    gtk,
                    ctx.channels_listbox,
                    &format!("{}{}{} [{}] · {}", ch.name, fav, cu, proto, sub),
                );
            }
        }
        WorkspaceMode::Video => {
            // Dedicated Video workspace gives full room to the video stage + VOD timeline bar
        }
        WorkspaceMode::Library => {
            set_pane_title(gtk, ctx, "Media Library (Click to play in Video tab · ✕ to delete)");
            let raw_items = if let Ok(guard) = ctx.store.lock() {
                if !q.is_empty() {
                    guard.search_media_items(&q, 250).unwrap_or_default()
                } else {
                    let kind_filter = match ctx.library_filter.as_str() {
                        "movie" => Some("movie"),
                        "episode" => Some("episode"),
                        _ => None,
                    };
                    guard
                        .list_media_items(kind_filter, None, false, false, 250)
                        .unwrap_or_default()
                }
            } else {
                Vec::new()
            };

            ctx.media_items = raw_items
                .into_iter()
                .filter(|item| {
                    if ctx.library_filter == "m3u8" {
                        let ext = item.container_ext.as_deref().unwrap_or("");
                        classify_stream_protocol(&item.stream_url) == "m3u8"
                            || ext.eq_ignore_ascii_case("m3u8")
                            || ext.eq_ignore_ascii_case("m3u")
                    } else {
                        true
                    }
                })
                .collect();

            if ctx.media_items.is_empty() {
                append_pane_row_to(
                    gtk,
                    ctx.channels_listbox,
                    "No matching items — enter /path/to/video or .m3u8 URL in sidebar",
                );
            } else {
                for item in &ctx.media_items {
                    let yr = item.year.map(|y| format!(" ({})", y)).unwrap_or_default();
                    let ext = item
                        .container_ext
                        .as_deref()
                        .unwrap_or_else(|| classify_stream_protocol(&item.stream_url));
                    let hdr = item
                        .hdr_tag
                        .as_deref()
                        .map(|h| format!(" [{}]", h))
                        .unwrap_or_default();
                    append_deletable_pane_row(
                        gtk,
                        ctx,
                        &format!("{}{}{} · {}", item.title, yr, hdr, ext.to_uppercase()),
                        user_data,
                    );
                }
            }
        }
        WorkspaceMode::TvGuide => {
            let now = unix_now();
            set_pane_title(gtk, ctx, "2D TV Guide (Now → +12h · click to tune)");
            if let Ok(guard) = ctx.store.lock() {
                ctx.tv_guide_rows = guard
                    .list_tv_guide_grid(None, None, now - 3600, now + 12 * 3600, now, 100)
                    .unwrap_or_default();
            }
            if ctx.tv_guide_rows.is_empty() {
                append_pane_row_to(
                    gtk,
                    ctx.channels_listbox,
                    "No TV guide entries — import an M3U/M3U8 + XMLTV EPG",
                );
            } else {
                for row in &ctx.tv_guide_rows {
                    let slots = if row.programmes.is_empty() {
                        "No schedule".to_string()
                    } else {
                        row.programmes
                            .iter()
                            .take(3)
                            .map(|p| {
                                let mark = if p.is_live {
                                    "●"
                                } else if p.catchup_url.is_some() {
                                    "↺"
                                } else {
                                    ""
                                };
                                format!("{}{} {}", mark, format_hhmm(p.start_ts), p.title)
                            })
                            .collect::<Vec<_>>()
                            .join("  |  ")
                    };
                    append_pane_row_to(
                        gtk,
                        ctx.channels_listbox,
                        &format!("{}  —  {}", row.channel.name, slots),
                    );
                }
            }
        }
        WorkspaceMode::Shares => {
            set_pane_title(gtk, ctx, "Files & Shares (Click row to scan · ✕ to remove)");
            if let Ok(guard) = ctx.store.lock() {
                ctx.shares = guard.list_media_shares().unwrap_or_default();
            }
            if ctx.shares.is_empty() {
                append_pane_row_to(
                    gtk,
                    ctx.channels_listbox,
                    "No shares — enter proto|name|url|token in sidebar",
                );
            } else {
                for s in &ctx.shares {
                    append_deletable_pane_row(
                        gtk,
                        ctx,
                        &format!(
                            "[{}] {} · {} items ({})",
                            s.protocol.to_uppercase(),
                            s.name,
                            s.item_count,
                            s.endpoint_url
                        ),
                        user_data,
                    );
                }
            }
        }
        WorkspaceMode::Plugins => {
            set_pane_title(gtk, ctx, "IINA-Style Plugins (click row to toggle)");
            if let Ok(guard) = ctx.store.lock() {
                ctx.plugins = guard.list_plugins().unwrap_or_default();
            }
            for p in &ctx.plugins {
                let bullet = if p.enabled { "●" } else { "○" };
                append_pane_row_to(
                    gtk,
                    ctx.channels_listbox,
                    &format!("{} {} v{} — {}", bullet, p.name, p.version, p.description),
                );
            }
        }
        WorkspaceMode::Settings => {
            let mpv_tag = if LinuxHybridPlayer::mpv_available() {
                "libmpv ready"
            } else {
                "fallback"
            };
            let hls_res_str = if ctx.hls_max_height == 0 {
                "AUTO (Adaptive Best Variant)".to_string()
            } else {
                format!("{}p Max Resolution", ctx.hls_max_height)
            };
            let rows = vec![
                format!("01. M3U8 / HLS Resolution Control : {}", hls_res_str),
                format!(
                    "02. Send to TV Server (:{}, this session) : {}",
                    ctx.send_to_tv_port,
                    if ctx.send_to_tv_enabled { "ON" } else { "OFF" }
                ),
                "03. Send to TV — Discover LAN Peers & Push Active".to_string(),
                format!("04. Backup Export -> {}", default_linux_backup_path().display()),
                format!("05. Backup Restore <- {}", default_linux_backup_path().display()),
                format!(
                    "06. Player Engine : {} ({})",
                    ctx.player.engine_preference().to_uppercase(),
                    mpv_tag
                ),
                format!(
                    "07. Video Decode Mode : {}",
                    ctx.player.decode_mode().to_uppercase()
                ),
                format!(
                    "08. Background / Off-Screen Play : {}",
                    if ctx.background_play_offscreen { "ON" } else { "OFF" }
                ),
                format!(
                    "09. Picture-in-Picture (PiP) : {}",
                    if ctx.pip_enabled { "ON" } else { "OFF" }
                ),
                format!(
                    "10. Audio Output : {}{}",
                    ctx.player.audio_output_mode().to_uppercase(),
                    match ctx.player.audio_output_mode().as_str() {
                        "passthrough" => " (IEC 61937 HDMI)",
                        "surround" => " (5.1/7.1 Bed)",
                        _ => "",
                    }
                ),
                format!(
                    "11. Preview Thumbnails : {}",
                    if ctx.preview_enabled { "ON" } else { "OFF" }
                ),
                format!("12. Theme : {}", ctx.theme_mode.to_uppercase()),
                format!(
                    "13. Video Upscaling : {}",
                    ctx.player.upscaling_mode().to_uppercase()
                ),
                format!(
                    "14. Skip Intros & Credits (IntroDB) : {}",
                    ctx.skip_intro_mode.to_uppercase()
                ),
                format!(
                    "15. HDR Preference : {}",
                    ctx.player.hdr_preference().to_uppercase()
                ),
                format!(
                    "16. Subtitles : {}",
                    if ctx.player.subtitles_enabled() { "ON" } else { "OFF" }
                ),
                format!(
                    "17. Parental Controls : {} (max: {})",
                    if ctx.parental_controls_enabled { "ON" } else { "OFF" },
                    ctx.parental_max_rating.to_uppercase()
                ),
                "18. Cloud Sync (WebDAV) : Push Library Now".to_string(),
                "19. Cloud Sync (WebDAV) : Pull Library Now".to_string(),
                format!("20. Network IP Stack : {}", ctx.ip_stack_mode.to_uppercase()),
                format!(
                    "21. Proxy Routing : {} ({})",
                    ctx.proxy_mode.to_uppercase(),
                    if ctx.proxy_url.is_empty() {
                        "none".to_string()
                    } else {
                        ferrite_core::redact_url_credentials(&ctx.proxy_url)
                    }
                ),
                format!(
                    "22. MCP Server (:{}) : {}",
                    ctx.mcp_port,
                    if ctx.mcp_enabled { "ON" } else { "OFF" }
                ),
                format!(
                    "23. MCP Allow LAN (Auth Required) : {}",
                    if ctx.mcp_allow_lan { "ON" } else { "OFF" }
                ),
                format!(
                    "24. MCP Bearer Auth : {}{}",
                    if ctx.mcp_auth_enabled || ctx.mcp_allow_lan {
                        "ON"
                    } else {
                        "OFF (opt-in)"
                    },
                    if ctx.mcp_allow_lan { " (LAN enforced)" } else { "" }
                ),
                format!(
                    "25. MCP Bearer Token (click to rotate) : {}",
                    if ctx.mcp_auth_token.is_empty() {
                        "(not generated)".to_string()
                    } else {
                        ferrite_core::mask_secret_token(&ctx.mcp_auth_token)
                    }
                ),
                format!(
                    "26. Subtitle Delay Offset : {} ms",
                    ctx.player.subtitle_delay_ms()
                ),
                format!(
                    "27. Resizable Sidebar Width : {} px (drag divider or click to reset)",
                    ctx.sidebar_width
                ),
                format!(
                    "28. Codec Policy : DV P5/P8 (P7->HDR10) · AC-4 Passthrough Only · VVC={} · Patent-HDR={}",
                    if ferrite_media::VVC_ENABLED { "ON" } else { "OFF" },
                    if ferrite_media::PATENT_HDR_ENABLED { "ON" } else { "OFF" }
                ),
                "29. Privacy : 100% Free & Open Source · Zero User Data Collection".to_string(),
                format!("30. Subtitle Color : {}", ctx.subtitle_color),
                format!("31. Subtitle Style : {}", ctx.subtitle_style.to_uppercase()),
                format!("32. Subtitle Font : {}", ctx.subtitle_font_family.to_uppercase()),
                format!(
                    "33. Subtitle Bold : {}",
                    if ctx.subtitle_bold { "ON" } else { "OFF" }
                ),
                format!("34. Subtitle Size : {:.0}%", ctx.subtitle_scale * 100.0),
                format!(
                    "35. Subtitle Position : {}",
                    ctx.subtitle_position.to_uppercase()
                ),
            ];
            for r in rows {
                append_pane_row_to(gtk, ctx.settings_listbox, &r);
            }
        }
    }
}

unsafe fn refresh_epg_list(gtk: &GtkApi, ctx: &mut LinuxGuiContext) {
    (gtk.gtk_list_box_remove_all)(ctx.epg_listbox);
    let Some(cid) = ctx.selected_channel_id else {
        ctx.schedule.clear();
        return;
    };
    let now = unix_now();
    if let Ok(guard) = ctx.store.lock() {
        ctx.schedule = guard
            .list_channel_programmes(cid, now - 3 * 86_400, now + 2 * 86_400, now)
            .unwrap_or_default();
    }
    for p in &ctx.schedule {
        let tag = if p.is_live {
            "[LIVE] "
        } else if p.catchup_url.is_some() {
            "[↺ Catch-up] "
        } else {
            ""
        };
        if let Ok(cs) = CString::new(format!("{}{}", tag, p.title)) {
            let lbl = (gtk.gtk_label_new)(cs.as_ptr());
            (gtk.gtk_label_set_xalign)(lbl, 0.0);
            (gtk.gtk_list_box_append)(ctx.epg_listbox, lbl);
        }
    }
}

unsafe fn play_channel_record(
    gtk: &GtkApi,
    ctx: &mut LinuxGuiContext,
    ch: ChannelRecord,
    route_override: Option<usize>,
) {
    ctx.is_vod_session = false;
    ctx.active_media_item_id = None;
    ctx.active_media_url = None;
    ctx.active_media_title = None;
    ctx.selected_channel_id = Some(ch.id);

    let mut routes = ctx
        .store
        .lock()
        .ok()
        .and_then(|g| g.get_channel_streams(ch.id).ok())
        .unwrap_or_default();
    if routes.is_empty() {
        routes.push(StreamRoute {
            url: ch.active_url.clone(),
            label: None,
            user_agent: ch.active_user_agent.clone(),
            referer: ch.active_referer.clone(),
        });
    }
    let r_idx = route_override
        .unwrap_or(ch.preferred_stream_idx)
        .min(routes.len().saturating_sub(1));
    ctx.active_route_idx = r_idx;
    set_status_label(gtk, ctx, &format!("Live TV: {} ({})", ch.name, ch.group_name));
    ctx.is_playing = true;
    ctx.sync_player_network_policy();
    ctx.player
        .play_routes(routes, r_idx, route_override.is_none());
    refresh_epg_list(gtk, ctx);
}

unsafe fn play_vod_in_video_tab(
    gtk: &GtkApi,
    ctx: &mut LinuxGuiContext,
    title: String,
    url: String,
    media_item_id: Option<i64>,
    start_position_ms: u64,
) {
    ctx.is_vod_session = true;
    ctx.selected_channel_id = None;
    ctx.active_media_item_id = media_item_id;
    ctx.active_media_url = Some(url.clone());
    ctx.active_media_title = Some(title.clone());
    ctx.last_progress_save_sec = 0;

    ctx.workspace_mode = WorkspaceMode::Video;
    sync_linux_workspace_chrome(gtk, ctx);

    set_status_label(gtk, ctx, &format!("Video: {}", title));
    ctx.is_playing = true;
    ctx.sync_player_network_policy();
    ctx.player.play(url, None, None);
    if start_position_ms > 0 {
        ctx.player.seek_to_ms(start_position_ms);
    }
}

unsafe fn play_channel_at(gtk: &GtkApi, ctx: &mut LinuxGuiContext, idx: usize) {
    let Some(ch) = ctx.channels.get(idx).cloned() else { return };
    play_channel_record(gtk, ctx, ch, None);
}

unsafe fn import_source_string(ctx: &mut LinuxGuiContext, name_hint: &str, input: &str) {
    let policy = ctx.current_network_policy();
    if let Some(rest) = input.strip_prefix("xtream://") {
        if let Some((creds, host)) = rest.split_once('@') {
            if let Some((usr, pwd)) = creds.split_once(':') {
                let srv = format!("http://{}", host);
                import_xtream_linux(ctx, name_hint, &srv, usr, pwd);
            }
        }
    } else if input.starts_with("http://") || input.starts_with("https://") {
        if let Ok(bytes) = http_get_bytes_with_policy(
            input,
            None,
            None,
            30_000,
            &policy,
            Some(ctx.player.smart_router()),
        ) {
            if input.ends_with(".xml") || input.ends_with(".xml.gz") {
                if let Ok(mut g) = ctx.store.lock() {
                    let _ = g.import_epg_bytes(&bytes, unix_now() - 7 * 86_400);
                }
            } else {
                let text = String::from_utf8_lossy(&bytes);
                if text.contains("#EXT-X-TARGETDURATION") || text.contains("#EXT-X-STREAM-INF") {
                    // Direct HLS / M3U8 media or master stream URL -> add to Library so it can play in Video tab
                    if let Ok(g) = ctx.store.lock() {
                        let _ = g.import_local_media_path(input, Some(name_hint));
                    }
                } else {
                    let maybe_epg = ctx
                        .store
                        .lock()
                        .ok()
                        .and_then(|mut g| {
                            g.import_playlist_text(None, name_hint, Some(input), &text)
                                .ok()
                        })
                        .and_then(|sum| sum.epg_url);
                    if let Some(epg_u) = maybe_epg {
                        if let Ok(epg_b) = http_get_bytes_with_policy(
                            &epg_u,
                            None,
                            None,
                            35_000,
                            &policy,
                            Some(ctx.player.smart_router()),
                        ) {
                            if let Ok(mut g) = ctx.store.lock() {
                                let _ = g.import_epg_bytes(&epg_b, unix_now() - 7 * 86_400);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn import_xtream_linux(ctx: &mut LinuxGuiContext, name: &str, srv: &str, usr: &str, pwd: &str) {
    let policy = ctx.current_network_policy();
    let rtr = ctx.player.smart_router();
    if let Ok((a_u, c_u, s_u, x_u)) = build_xtream_api_urls(srv, usr, pwd) {
        let auth = http_get_bytes_with_policy(&a_u, None, None, 20_000, &policy, Some(rtr))
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let cats = http_get_bytes_with_policy(&c_u, None, None, 25_000, &policy, Some(rtr))
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_else(|_| "[]".to_string());
        if let Ok(s_bytes) = http_get_bytes_with_policy(&s_u, None, None, 35_000, &policy, Some(rtr))
        {
            let streams = String::from_utf8_lossy(&s_bytes);
            let ok = ctx
                .store
                .lock()
                .map(|mut g| {
                    g.import_xtream_json(None, name, srv, usr, pwd, auth.as_deref(), &cats, &streams)
                        .is_ok()
                })
                .unwrap_or(false);
            if ok {
                if let Ok(epg_b) =
                    http_get_bytes_with_policy(&x_u, None, None, 35_000, &policy, Some(rtr))
                {
                    if let Ok(mut g) = ctx.store.lock() {
                        let _ = g.import_epg_bytes(&epg_b, unix_now() - 7 * 86_400);
                    }
                }
            }
        }
    }
}

unsafe extern "C" fn on_import_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let raw_ptr = (gtk.gtk_editable_get_text)(ctx.import_entry);
    if raw_ptr.is_null() {
        return;
    }
    let input = CStr::from_ptr(raw_ptr).to_string_lossy().trim().to_string();
    if input.is_empty() {
        return;
    }
    if input.contains('|') && !input.starts_with("http://") && !input.starts_with("https://") {
        let parts: Vec<&str> = input.split('|').map(str::trim).collect();
        let proto = parts.first().copied().unwrap_or("webdav");
        let name = parts.get(1).copied().unwrap_or("Share");
        let url = parts.get(2).copied().unwrap_or("");
        let token = parts.get(3).copied().filter(|s| !s.is_empty());
        if !url.is_empty() {
            let share_opt = ctx
                .store
                .lock()
                .ok()
                .and_then(|g| {
                    g.upsert_media_share(None, name, proto, url, None, token, Some("/"), false)
                        .ok()
                });
            if let Some(share) = share_opt {
                if let Ok(g) = ctx.store.lock() {
                    let _ = scan_share_into_store(&g, share.id);
                }
                set_status_label(gtk, ctx, &format!("Added & scanned share '{}'", share.name));
                ctx.workspace_mode = WorkspaceMode::Shares;
                sync_linux_workspace_chrome(gtk, ctx);
            }
        }
    } else if input.starts_with('/') || input.starts_with("file://") {
        let path_str = input.strip_prefix("file://").unwrap_or(&input);
        let p = PathBuf::from(path_str);
        if p.is_dir() {
            if let Ok(g) = ctx.store.lock() {
                let count = scan_local_directory(&g, None, &p, 0).unwrap_or(0);
                set_status_label(gtk, ctx, &format!("Scanned {} items from {}", count, path_str));
            }
            ctx.workspace_mode = WorkspaceMode::Library;
            sync_linux_workspace_chrome(gtk, ctx);
        } else if (path_str.ends_with(".m3u") || path_str.ends_with(".m3u8"))
            && std::fs::read_to_string(&p)
                .map(|t| t.contains("#EXTINF:"))
                .unwrap_or(false)
        {
            if let Ok(raw_m3u) = std::fs::read_to_string(&p) {
                if let Ok(mut g) = ctx.store.lock() {
                    let _ = g.import_playlist_text(None, "Local M3U8", Some(path_str), &raw_m3u);
                }
                set_status_label(gtk, ctx, "Imported local M3U/M3U8 playlist");
                ctx.workspace_mode = WorkspaceMode::LiveTv;
                sync_linux_workspace_chrome(gtk, ctx);
            }
        } else {
            let imported = ctx
                .store
                .lock()
                .ok()
                .and_then(|g| g.import_local_media_path(path_str, None).ok());
            if let Some(item) = imported {
                (gtk.gtk_editable_set_text)(ctx.import_entry, CString::new("").unwrap().as_ptr());
                refresh_all_lists(gtk, ctx);
                play_vod_in_video_tab(
                    gtk,
                    ctx,
                    item.title,
                    item.stream_url,
                    Some(item.id),
                    item.position_ms.max(0) as u64,
                );
                return;
            }
        }
    } else if let Some(rest) = input.strip_prefix("cast://") {
        let (proto_str, endpoint) = rest.split_once('@').unwrap_or(("dlna", rest));
        let proto = CastProtocol::from_code(proto_str);
        match ctx
            .cast_manager
            .add_manual_device("Manual Receiver", proto, endpoint, 0)
        {
            Ok(dev) => {
                ctx.discovered_cast_devices = ctx.cast_manager.list_cached_devices();
                set_status_label(
                    gtk,
                    ctx,
                    &format!("Added Cast Target: {} ({})", dev.name, dev.protocol.display_name()),
                );
            }
            Err(err) => {
                set_status_label(gtk, ctx, &format!("Cast Target Error: {}", err));
            }
        }
    } else if input.starts_with("socks5://") || input.starts_with("socks5h://") {
        ctx.proxy_url = input.clone();
        if ctx.proxy_mode == "off" {
            ctx.proxy_mode = "smart".to_string();
        }
        if let Ok(guard) = ctx.store.lock() {
            let _ = guard.set_setting("proxy_url", &ctx.proxy_url);
            let _ = guard.set_setting("proxy_mode", &ctx.proxy_mode);
        }
        ctx.sync_player_network_policy();
        set_status_label(
            gtk,
            ctx,
            &format!(
                "Proxy saved ({}): {}",
                ctx.proxy_mode.to_uppercase(),
                ferrite_core::redact_url_credentials(&ctx.proxy_url)
            ),
        );
    } else {
        import_source_string(ctx, "Linux Source", &input);
    }
    (gtk.gtk_editable_set_text)(ctx.import_entry, CString::new("").unwrap().as_ptr());
    refresh_all_lists(gtk, ctx);
}

unsafe extern "C" fn on_mcp_toggle_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    set_linux_mcp_enabled(ctx, !ctx.mcp_enabled);
    set_status_label(
        gtk,
        ctx,
        if ctx.mcp_enabled {
            "MCP Server ON"
        } else {
            "MCP Server OFF"
        },
    );
}

unsafe extern "C" fn on_search_changed(entry: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let ptr = (gtk.gtk_editable_get_text)(entry);
    ctx.search_query = if ptr.is_null() {
        String::new()
    } else {
        CStr::from_ptr(ptr).to_string_lossy().into_owned()
    };
    refresh_channels_list(gtk, ctx);
}

unsafe extern "C" fn on_group_row_activated(
    _lb: *mut GtkWidget,
    row: *mut GtkWidget,
    user_data: *mut c_void,
) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let idx = (gtk.gtk_list_box_row_get_index)(row);
    ctx.filter = match idx {
        0 => GroupFilter::All,
        1 => GroupFilter::Favorites,
        n if n >= 2 => ctx
            .groups
            .get((n - 2) as usize)
            .map(|g| GroupFilter::Named(g.name.clone()))
            .unwrap_or(GroupFilter::All),
        _ => GroupFilter::All,
    };
    if ctx.workspace_mode == WorkspaceMode::Video || ctx.workspace_mode == WorkspaceMode::Settings {
        switch_workspace_mode(gtk, ctx, WorkspaceMode::LiveTv);
    } else {
        refresh_channels_list(gtk, ctx);
    }
}

unsafe fn cycle_setting<'a>(opts: &'a [&'a str], current: &str) -> &'a str {
    let pos = opts.iter().position(|o| *o == current).unwrap_or(0);
    opts[(pos + 1) % opts.len()]
}

unsafe fn reload_linux_settings_from_store(gtk: &GtkApi, ctx: &mut LinuxGuiContext) {
    let settings = match ctx.store.lock() {
        Ok(g) => g.get_settings().unwrap_or_default(),
        Err(_) => return,
    };
    ctx.sidebar_width = (settings.sidebar_width as i32).clamp(160, 520);
    ctx.hls_max_height = settings.hls_max_height;
    ctx.background_play_offscreen = settings.background_play_offscreen;
    ctx.pip_enabled = settings.pip_enabled;
    ctx.preview_enabled = settings.preview_enabled;
    ctx.theme_mode = settings.theme_mode;
    ctx.skip_intro_mode = settings.skip_intro_mode;
    ctx.parental_controls_enabled = settings.parental_controls_enabled;
    ctx.parental_max_rating = settings.parental_max_rating;
    ctx.subtitle_color = settings.subtitle_color;
    ctx.subtitle_style = settings.subtitle_style;
    ctx.subtitle_font_family = settings.subtitle_font_family;
    ctx.subtitle_bold = settings.subtitle_bold;
    ctx.subtitle_scale = settings.subtitle_scale;
    ctx.subtitle_bg_opacity = settings.subtitle_bg_opacity;
    ctx.subtitle_position = settings.subtitle_position;
    ctx.ip_stack_mode = settings.ip_stack_mode;
    ctx.smart_routing_enabled = settings.smart_routing_enabled;
    ctx.proxy_mode = settings.proxy_mode;
    ctx.proxy_url = settings.proxy_url.unwrap_or_default();
    ctx.no_proxy = settings.no_proxy;
    ctx.show_stats = settings.show_diagnostics_hud;

    if !ctx.outer_paned.is_null() {
        if let Some(set_pos) = gtk.gtk_paned_set_position {
            set_pos(ctx.outer_paned, ctx.sidebar_width);
        }
    }

    ctx.player.set_hdr_preference(&settings.hdr_preference);
    ctx.player.set_decode_mode(&settings.decode_mode);
    ctx.player.set_hls_max_height(settings.hls_max_height);
    ctx.player.set_engine_preference(&settings.engine_preference);
    ctx.player.set_audio_output_mode(&settings.audio_output_mode);
    ctx.player.set_upscaling_mode(&settings.upscaling_mode);
    ctx.player.set_subtitles_enabled(settings.subtitles_enabled);
    ctx.player
        .set_subtitle_delay_ms(settings.subtitle_delay_ms as i32);
    ctx.sync_player_subtitle_appearance();
    ctx.sync_player_network_policy();
    update_resolution_button_labels(gtk, ctx);
    apply_linux_theme(gtk, ctx);
}

unsafe extern "C" fn on_settings_row_activated(
    _lb: *mut GtkWidget,
    row: *mut GtkWidget,
    user_data: *mut c_void,
) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let idx = (gtk.gtk_list_box_row_get_index)(row);
    if idx >= 0 {
        handle_settings_row_click(gtk, ctx, idx as usize);
    }
}

unsafe fn handle_settings_row_click(gtk: &GtkApi, ctx: &mut LinuxGuiContext, idx: usize) {
    let u = ctx as *mut LinuxGuiContext as *mut c_void;
    match idx {
        0 => on_hls_res_clicked(ptr::null_mut(), u),
        1 => {
            set_linux_send_to_tv_enabled(ctx, !ctx.send_to_tv_enabled);
            set_status_label(
                gtk,
                ctx,
                if ctx.send_to_tv_enabled {
                    "Send to TV Server ON"
                } else {
                    "Send to TV Server OFF"
                },
            );
        }
        2 => {
            let peers = discover_ferrite_peers(600);
            if let Some(peer) = peers.first() {
                let url = ctx
                    .active_media_url
                    .clone()
                    .or_else(|| {
                        ctx.selected_channel_id
                            .and_then(|cid| ctx.channels.iter().find(|c| c.id == cid))
                            .map(|c| c.active_url.clone())
                    })
                    .unwrap_or_default();
                let title = ctx
                    .active_media_title
                    .clone()
                    .or_else(|| {
                        ctx.selected_channel_id
                            .and_then(|cid| ctx.channels.iter().find(|c| c.id == cid))
                            .map(|c| c.name.clone())
                    })
                    .unwrap_or_else(|| "Ferrite Stream".to_string());
                if url.is_empty() {
                    set_status_label(
                        gtk,
                        ctx,
                        &format!("Found {} Ferrite TV peer(s) — play media first", peers.len()),
                    );
                } else {
                    let mut payload = String::from("{\"url\":");
                    ferrite_core::json::push_json_str(&mut payload, &url);
                    payload.push_str(",\"title\":");
                    ferrite_core::json::push_json_str(&mut payload, &title);
                    payload.push_str(",\"positionMs\":0}");
                    let res = ctx
                        .store
                        .lock()
                        .map_err(|e| e.to_string())
                        .and_then(|g| push_payload_to_tv(&g, &peer.endpoint_url, &payload));
                    match res {
                        Ok(_) => set_status_label(gtk, ctx, &format!("Sent '{}' to {}", title, peer.name)),
                        Err(e) => set_status_label(gtk, ctx, &format!("Send to TV error: {}", e)),
                    }
                }
            } else {
                set_status_label(gtk, ctx, "No LAN Ferrite TV peers discovered");
            }
        }
        3 => {
            let path = default_linux_backup_path();
            if let Ok(g) = ctx.store.lock() {
                match g.export_backup_to_file(&path) {
                    Ok(n) => set_status_label(gtk, ctx, &format!("Backup exported ({} bytes)", n)),
                    Err(e) => set_status_label(gtk, ctx, &format!("Backup export error: {}", e)),
                }
            }
        }
        4 => {
            let path = default_linux_backup_path();
            let restored = if let Ok(mut g) = ctx.store.lock() {
                match g.import_backup_from_file(&path, true) {
                    Ok(sum) => {
                        set_status_label(
                            gtk,
                            ctx,
                            &format!(
                                "Restored: {} playlists, {} shares, {} items",
                                sum.playlists_restored, sum.shares_restored, sum.media_items_restored
                            ),
                        );
                        true
                    }
                    Err(e) => {
                        set_status_label(gtk, ctx, &format!("Backup restore error: {}", e));
                        false
                    }
                }
            } else {
                false
            };
            if restored {
                reload_linux_settings_from_store(gtk, ctx);
            }
            refresh_all_lists(gtk, ctx);
        }
        5 => {
            let cur = ctx.player.engine_preference();
            let next = cycle_setting(&["auto", "rust", "native", "mpv"], &cur);
            ctx.player.set_engine_preference(next);
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("engine_preference", next);
            }
            set_status_label(gtk, ctx, &format!("Player Engine: {}", next.to_uppercase()));
        }
        6 => on_decode_mode_clicked(ptr::null_mut(), u),
        7 => on_offscreen_toggle_clicked(ptr::null_mut(), u),
        8 => {
            ctx.pip_enabled = !ctx.pip_enabled;
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("pip_enabled", if ctx.pip_enabled { "true" } else { "false" });
            }
        }
        9 => {
            let cur = ctx.player.audio_output_mode();
            let next = cycle_setting(&["auto", "stereo", "surround", "passthrough", "spatial"], &cur);
            ctx.player.set_audio_output_mode(next);
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("audio_output_mode", next);
            }
        }
        10 => {
            ctx.preview_enabled = !ctx.preview_enabled;
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting(
                    "preview_enabled",
                    if ctx.preview_enabled { "true" } else { "false" },
                );
            }
        }
        11 => {
            let next = cycle_setting(&["dark_cinema", "amoled_black", "light"], &ctx.theme_mode);
            ctx.theme_mode = next.to_string();
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("theme_mode", next);
            }
            apply_linux_theme(gtk, ctx);
        }
        12 => {
            let cur = ctx.player.upscaling_mode();
            let next = cycle_setting(&["off", "lanczos", "ai_cas"], &cur);
            ctx.player.set_upscaling_mode(next);
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("upscaling_mode", next);
            }
        }
        13 => {
            let next = cycle_setting(&["button", "auto", "off"], &ctx.skip_intro_mode);
            ctx.skip_intro_mode = next.to_string();
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("skip_intro_mode", next);
            }
        }
        14 => on_hdr_mode_clicked(ptr::null_mut(), u),
        15 => {
            let next = !ctx.player.subtitles_enabled();
            ctx.player.set_subtitles_enabled(next);
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("subtitles_enabled", if next { "true" } else { "false" });
            }
        }
        16 => {
            if !ctx.parental_controls_enabled {
                ctx.parental_controls_enabled = true;
            } else {
                let next =
                    cycle_setting(&["unrestricted", "R", "PG-13", "PG", "G"], &ctx.parental_max_rating);
                ctx.parental_max_rating = next.to_string();
                if next == "unrestricted" {
                    ctx.parental_controls_enabled = false;
                }
            }
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting(
                    "parental_controls_enabled",
                    if ctx.parental_controls_enabled {
                        "true"
                    } else {
                        "false"
                    },
                );
                let _ = g.set_setting("parental_max_rating", &ctx.parental_max_rating);
            }
        }
        17 => {
            if let Ok(g) = ctx.store.lock() {
                match push_cloud_sync(&g) {
                    Ok(msg) => set_status_label(gtk, ctx, &format!("Cloud Sync Push: {}", msg)),
                    Err(e) => set_status_label(gtk, ctx, &format!("Cloud Sync Push error: {}", e)),
                }
            }
        }
        18 => {
            if let Ok(mut g) = ctx.store.lock() {
                match pull_cloud_sync(&mut g) {
                    Ok(sum) => set_status_label(
                        gtk,
                        ctx,
                        &format!("Cloud Sync Pull: {} items", sum.media_items_restored),
                    ),
                    Err(e) => set_status_label(gtk, ctx, &format!("Cloud Sync Pull error: {}", e)),
                }
            }
        }
        19 => on_ip_stack_clicked(ptr::null_mut(), u),
        20 => on_proxy_mode_clicked(ptr::null_mut(), u),
        21 => on_mcp_toggle_clicked(ptr::null_mut(), u),
        22 => {
            ctx.mcp_allow_lan = !ctx.mcp_allow_lan;
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting(
                    "mcp_allow_lan",
                    if ctx.mcp_allow_lan { "true" } else { "false" },
                );
                if ctx.mcp_allow_lan {
                    if let Ok(tok) = g.ensure_mcp_auth_token() {
                        ctx.mcp_auth_token = tok;
                    }
                }
            }
            if ctx.mcp_enabled {
                set_linux_mcp_enabled(ctx, true);
            }
        }
        23 => {
            if !ctx.mcp_allow_lan {
                ctx.mcp_auth_enabled = !ctx.mcp_auth_enabled;
                if let Ok(g) = ctx.store.lock() {
                    let _ = g.set_setting(
                        "mcp_auth_enabled",
                        if ctx.mcp_auth_enabled { "true" } else { "false" },
                    );
                    if ctx.mcp_auth_enabled {
                        if let Ok(tok) = g.ensure_mcp_auth_token() {
                            ctx.mcp_auth_token = tok;
                        }
                    }
                }
            }
        }
        24 => {
            if let Ok(g) = ctx.store.lock() {
                if let Ok(tok) = g.regenerate_mcp_auth_token() {
                    ctx.mcp_auth_token = tok;
                }
            }
        }
        25 => on_subtitle_delay_clicked(ptr::null_mut(), u),
        26 => {
            ctx.sidebar_width = 240;
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("sidebar_width", "240");
            }
            if !ctx.outer_paned.is_null() {
                if let Some(set_pos) = gtk.gtk_paned_set_position {
                    set_pos(ctx.outer_paned, 240);
                }
            }
        }
        29 => {
            let colors = ["#FFFFFF", "#FFE042", "#66E8FF", "#7DFF8C", "#FFAD42", "#FF85E8"];
            let cur = colors
                .iter()
                .position(|c| *c == ctx.subtitle_color)
                .unwrap_or(0);
            ctx.subtitle_color = colors[(cur + 1) % colors.len()].to_string();
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("subtitle_color", &ctx.subtitle_color);
            }
            apply_linux_theme(gtk, ctx);
            ctx.sync_player_subtitle_appearance();
        }
        30 => {
            let styles = ["boxed", "outline", "shadow", "cinema"];
            let cur = styles
                .iter()
                .position(|s| *s == ctx.subtitle_style)
                .unwrap_or(0);
            ctx.subtitle_style = styles[(cur + 1) % styles.len()].to_string();
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("subtitle_style", &ctx.subtitle_style);
            }
            apply_linux_theme(gtk, ctx);
            ctx.sync_player_subtitle_appearance();
        }
        31 => {
            let fonts = ["system", "sans", "serif", "mono"];
            let cur = fonts
                .iter()
                .position(|f| *f == ctx.subtitle_font_family)
                .unwrap_or(0);
            ctx.subtitle_font_family = fonts[(cur + 1) % fonts.len()].to_string();
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("subtitle_font_family", &ctx.subtitle_font_family);
            }
            apply_linux_theme(gtk, ctx);
            ctx.sync_player_subtitle_appearance();
        }
        32 => {
            ctx.subtitle_bold = !ctx.subtitle_bold;
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting(
                    "subtitle_bold",
                    if ctx.subtitle_bold { "true" } else { "false" },
                );
            }
            apply_linux_theme(gtk, ctx);
            ctx.sync_player_subtitle_appearance();
        }
        33 => {
            let next = if ctx.subtitle_scale < 0.9 {
                1.0
            } else if ctx.subtitle_scale < 1.25 {
                1.35
            } else if ctx.subtitle_scale < 1.6 {
                1.7
            } else {
                0.8
            };
            ctx.subtitle_scale = next;
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("subtitle_scale", &format!("{:.2}", next));
            }
            apply_linux_theme(gtk, ctx);
            ctx.sync_player_subtitle_appearance();
        }
        34 => {
            let positions = ["bottom", "middle", "top"];
            let cur = positions
                .iter()
                .position(|p| *p == ctx.subtitle_position)
                .unwrap_or(0);
            ctx.subtitle_position = positions[(cur + 1) % positions.len()].to_string();
            if let Ok(g) = ctx.store.lock() {
                let _ = g.set_setting("subtitle_position", &ctx.subtitle_position);
            }
            apply_linux_theme(gtk, ctx);
            ctx.sync_player_subtitle_appearance();
        }
        _ => {}
    }
    refresh_channels_list(gtk, ctx);
}

unsafe extern "C" fn on_stats_toggle_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    ctx.show_stats = !ctx.show_stats;
    if !ctx.stats_label.is_null() && !ctx.show_stats {
        (gtk.gtk_widget_set_visible)(ctx.stats_label, 0);
    }
    if let Ok(g) = ctx.store.lock() {
        let _ = g.set_setting(
            "show_diagnostics_hud",
            if ctx.show_stats { "true" } else { "false" },
        );
    }
}

unsafe extern "C" fn on_fullscreen_toggle_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let next_fs = !ctx.is_fullscreen;
    ctx.is_fullscreen = next_fs;
    if next_fs {
        ctx.pip_compact_active = false;
    }
    sync_linux_workspace_chrome(gtk, ctx);
    if !ctx.main_window.is_null() {
        if next_fs {
            (gtk.gtk_window_fullscreen)(ctx.main_window);
        } else {
            (gtk.gtk_window_unfullscreen)(ctx.main_window);
        }
    }
}

unsafe extern "C" fn on_exit_fullscreen_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    if !ctx.is_fullscreen {
        return;
    }
    ctx.is_fullscreen = false;
    sync_linux_workspace_chrome(gtk, ctx);
    if !ctx.main_window.is_null() {
        (gtk.gtk_window_unfullscreen)(ctx.main_window);
    }
}

// MARK: - Dedicated VOD Transport & M3U8 Resolution Callbacks

unsafe extern "C" fn on_vod_seek_back_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    ctx.player.seek_relative_ms(-10_000);
}

unsafe extern "C" fn on_vod_seek_fwd_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    ctx.player.seek_relative_ms(10_000);
}

unsafe extern "C" fn on_vod_stop_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    ctx.is_playing = false;
    ctx.player.stop();
    set_status_label(gtk, ctx, "Stopped");
}

unsafe extern "C" fn on_vod_scale_value_changed(scale: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    if ctx.updating_vod_scale {
        return;
    }
    let Some(get_val) = gtk.gtk_range_get_value else { return };
    let permille = get_val(scale).clamp(0.0, 1000.0);
    let dur_ms = ctx.player.hud.lock().map(|h| h.duration_ms).unwrap_or(0);
    if dur_ms > 0 {
        let target_ms = ((dur_ms as f64) * (permille / 1000.0)) as u64;
        ctx.player.seek_to_ms(target_ms);
    }
}

unsafe extern "C" fn on_vod_speed_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let speeds: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
    let cur = ctx.player.playback_speed();
    let idx = speeds
        .iter()
        .position(|s| (*s - cur).abs() < 0.05)
        .unwrap_or(2);
    let next = speeds[(idx + 1) % speeds.len()];
    ctx.player.set_playback_speed(next);
    if !ctx.vod_speed_btn.is_null() {
        let lbl = if (next - next.round()).abs() < 0.01 {
            format!("{:.1}x", next)
        } else {
            format!("{:.2}x", next)
        };
        if let Ok(cs) = CString::new(lbl) {
            (gtk.gtk_button_set_label)(ctx.vod_speed_btn, cs.as_ptr());
        }
    }
}

unsafe extern "C" fn on_hls_res_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let discovered = ctx
        .player
        .hud
        .lock()
        .map(|h| h.available_hls_heights.clone())
        .unwrap_or_default();

    let mut ladder: Vec<u32> = vec![0];
    let mut heights: Vec<u32> = if discovered.is_empty() {
        vec![2160, 1440, 1080, 720, 480, 360]
    } else {
        discovered
    };
    heights.sort_unstable_by(|a, b| b.cmp(a));
    heights.dedup();
    ladder.extend(heights);

    let pos = ladder
        .iter()
        .position(|&h| h == ctx.hls_max_height)
        .unwrap_or(0);
    let next = ladder[(pos + 1) % ladder.len()];
    ctx.hls_max_height = next;
    ctx.player.set_hls_max_height(next);
    if let Ok(g) = ctx.store.lock() {
        let _ = g.set_setting("hls_max_height", &next.to_string());
    }
    update_resolution_button_labels(gtk, ctx);
    set_status_label(
        gtk,
        ctx,
        if next == 0 {
            "M3U8 Resolution: Auto (Adaptive Best Variant)"
        } else {
            "M3U8 Max Resolution updated"
        },
    );

    if ctx.is_playing {
        if ctx.is_vod_session {
            if let Some(url) = ctx.active_media_url.clone() {
                let saved_pos = ctx.player.hud.lock().map(|h| h.position_ms).unwrap_or(0);
                ctx.player.play(url, None, None);
                if saved_pos > 0 {
                    ctx.player.seek_to_ms(saved_pos);
                }
            }
        } else if let Some(cid) = ctx.selected_channel_id {
            if let Some(ch) = ctx.channels.iter().find(|c| c.id == cid).cloned() {
                play_channel_record(gtk, ctx, ch, Some(ctx.active_route_idx));
            }
        }
    }
}

unsafe extern "C" fn on_channel_row_activated(
    _lb: *mut GtkWidget,
    row: *mut GtkWidget,
    user_data: *mut c_void,
) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let idx = (gtk.gtk_list_box_row_get_index)(row);
    if idx < 0 {
        return;
    }
    let idx = idx as usize;
    match ctx.workspace_mode {
        WorkspaceMode::LiveTv => play_channel_at(gtk, ctx, idx),
        WorkspaceMode::Library => {
            if let Some(item) = ctx.media_items.get(idx).cloned() {
                play_vod_in_video_tab(
                    gtk,
                    ctx,
                    item.title,
                    item.stream_url,
                    Some(item.id),
                    item.position_ms.max(0) as u64,
                );
            }
        }
        WorkspaceMode::TvGuide => {
            if let Some(row) = ctx.tv_guide_rows.get(idx).cloned() {
                switch_workspace_mode(gtk, ctx, WorkspaceMode::LiveTv);
                play_channel_record(gtk, ctx, row.channel, None);
            }
        }
        WorkspaceMode::Shares => {
            if let Some(share) = ctx.shares.get(idx).cloned() {
                if let Ok(g) = ctx.store.lock() {
                    match scan_share_into_store(&g, share.id) {
                        Ok(sum) => set_status_label(
                            gtk,
                            ctx,
                            &format!("Scanned '{}' -> {} items", share.name, sum.items_indexed),
                        ),
                        Err(e) => set_status_label(gtk, ctx, &format!("Share scan error: {}", e)),
                    }
                }
                refresh_channels_list(gtk, ctx);
            }
        }
        WorkspaceMode::Plugins => {
            if let Some(plugin) = ctx.plugins.get(idx).cloned() {
                if let Ok(g) = ctx.store.lock() {
                    let _ = g.set_plugin_enabled(&plugin.identifier, !plugin.enabled);
                }
                set_status_label(
                    gtk,
                    ctx,
                    &format!(
                        "Plugin '{}' -> {}",
                        plugin.name,
                        if !plugin.enabled { "ENABLED" } else { "DISABLED" }
                    ),
                );
                refresh_channels_list(gtk, ctx);
            }
        }
        WorkspaceMode::Video | WorkspaceMode::Settings => {}
    }
}

unsafe extern "C" fn on_epg_row_activated(
    _lb: *mut GtkWidget,
    row: *mut GtkWidget,
    user_data: *mut c_void,
) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let idx = (gtk.gtk_list_box_row_get_index)(row);
    if idx >= 0 {
        if let Some(prog) = ctx.schedule.get(idx as usize).cloned() {
            if let Some(cu_url) = prog.catchup_url {
                play_vod_in_video_tab(
                    gtk,
                    ctx,
                    format!("Catch-up: {}", prog.title),
                    cu_url,
                    None,
                    0,
                );
            }
        }
    }
}

unsafe extern "C" fn on_play_pause_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let paused = ctx.player.toggle_pause();
    ctx.is_playing = !paused;
}

unsafe extern "C" fn on_prev_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    if ctx.channels.is_empty() {
        return;
    }
    let cur = ctx
        .selected_channel_id
        .and_then(|id| ctx.channels.iter().position(|c| c.id == id))
        .unwrap_or(0);
    let prev = (cur + ctx.channels.len() - 1) % ctx.channels.len();
    play_channel_at(gtk, ctx, prev);
}

unsafe extern "C" fn on_next_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    if ctx.channels.is_empty() {
        return;
    }
    let cur = ctx
        .selected_channel_id
        .and_then(|id| ctx.channels.iter().position(|c| c.id == id))
        .unwrap_or(0);
    let next = (cur + 1) % ctx.channels.len();
    play_channel_at(gtk, ctx, next);
}

unsafe extern "C" fn on_fav_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let Some(cid) = ctx.selected_channel_id else { return };
    if let Some(ch) = ctx.channels.iter().find(|c| c.id == cid) {
        if let Ok(guard) = ctx.store.lock() {
            let _ = guard.set_favorite(cid, !ch.is_favorite);
        }
        refresh_channels_list(gtk, ctx);
    }
}

unsafe extern "C" fn on_copy_stream_link_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let Some(cid) = ctx.selected_channel_id else { return };
    let Some(ch) = ctx.channels.iter().find(|c| c.id == cid) else {
        return;
    };
    let url = ch.active_url.clone();
    let copied = copy_text_to_linux_clipboard(&url);
    let msg = if copied {
        format!("Copied stream link: {}", url)
    } else {
        format!("Stream URL: {}", url)
    };
    set_status_label(gtk, ctx, &msg);
}

fn copy_text_to_linux_clipboard(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let candidates: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    for (bin, args) in candidates {
        if let Ok(mut child) = Command::new(bin)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                if stdin.write_all(text.as_bytes()).is_ok() {
                    drop(stdin);
                    if child.wait().map(|s| s.success()).unwrap_or(false) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

unsafe extern "C" fn on_audio_track_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let tracks = ctx.player.audio_tracks();
    if tracks.is_empty() {
        set_status_label(gtk, ctx, "Audio: Default stream track");
        return;
    }
    let cur_idx = ctx
        .player
        .hud
        .lock()
        .map(|h| h.audio_track_index)
        .unwrap_or(0);
    let next_idx = (cur_idx + 1) % tracks.len();
    ctx.player.select_audio_track(next_idx);
    if let Some(tr) = tracks.get(next_idx) {
        let lang = tr.language.as_deref().unwrap_or("UND");
        set_status_label(
            gtk,
            ctx,
            &format!(
                "Audio Track {}/{}: {} · {} (PID {})",
                next_idx + 1,
                tracks.len(),
                lang.to_ascii_uppercase(),
                tr.codec.display_name(),
                tr.pid
            ),
        );
    }
}

unsafe extern "C" fn on_subtitle_track_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let tracks = ctx.player.subtitle_tracks();
    let cur_sel = ctx
        .player
        .hud
        .lock()
        .ok()
        .and_then(|h| h.subtitle_track_index);

    if tracks.is_empty() {
        let next_on = !ctx.player.subtitles_enabled();
        ctx.player.set_subtitles_enabled(next_on);
        if let Ok(guard) = ctx.store.lock() {
            let _ = guard.set_setting("subtitles_enabled", if next_on { "true" } else { "false" });
        }
        set_status_label(
            gtk,
            ctx,
            if next_on {
                "Subtitles: Auto Captions ON (CEA-608 / Teletext / WebVTT)"
            } else {
                "Subtitles: OFF"
            },
        );
        return;
    }

    let next_sel: Option<usize> = match cur_sel {
        None => Some(0),
        Some(idx) if idx + 1 < tracks.len() => Some(idx + 1),
        Some(_) => None,
    };
    ctx.player.select_subtitle_track(next_sel);
    if let Ok(guard) = ctx.store.lock() {
        let _ = guard.set_setting(
            "subtitles_enabled",
            if next_sel.is_some() { "true" } else { "false" },
        );
    }
    match next_sel.and_then(|i| tracks.get(i)) {
        Some(tr) => set_status_label(
            gtk,
            ctx,
            &format!(
                "Subtitle Track {}: {} [{}]",
                tr.index + 1,
                tr.label,
                tr.format.display_name()
            ),
        ),
        None => set_status_label(gtk, ctx, "Subtitles: OFF"),
    }
}

unsafe extern "C" fn on_subtitle_delay_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let steps = [0, 250, 500, -500, -250];
    let cur = ctx.player.subtitle_delay_ms();
    let pos = steps.iter().position(|&d| d == cur).unwrap_or(0);
    let next = steps[(pos + 1) % steps.len()];
    ctx.player.set_subtitle_delay_ms(next);
    if let Ok(guard) = ctx.store.lock() {
        let _ = guard.set_setting("subtitle_delay_ms", &next.to_string());
    }
    set_status_label(gtk, ctx, &format!("Subtitle Sync Offset: {} ms", next));
}

unsafe extern "C" fn on_decode_mode_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let modes = ["auto", "hardware", "software"];
    let cur = ctx.player.decode_mode();
    let pos = modes.iter().position(|m| *m == cur).unwrap_or(0);
    let next = modes[(pos + 1) % modes.len()];
    ctx.player.set_decode_mode(next);
    if let Ok(guard) = ctx.store.lock() {
        let _ = guard.set_setting("decode_mode", next);
    }
    set_status_label(
        gtk,
        ctx,
        &format!("Video Decode Mode: {} (VA-API/NVDEC vs Software)", next.to_uppercase()),
    );
    if let Some(cid) = ctx.selected_channel_id {
        if let Some(ch) = ctx.channels.iter().find(|c| c.id == cid).cloned() {
            play_channel_record(gtk, ctx, ch, Some(ctx.active_route_idx));
        }
    }
}

unsafe extern "C" fn on_hdr_mode_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let modes = ["auto", "dolby_vision", "hdr10", "hlg", "sdr"];
    let cur = ctx.player.hdr_preference();
    let cur_pos = modes.iter().position(|m| *m == cur).unwrap_or(0);
    let next_mode = modes[(cur_pos + 1) % modes.len()];
    ctx.player.set_hdr_preference(next_mode);
    if let Ok(guard) = ctx.store.lock() {
        let _ = guard.set_setting("hdr_preference", next_mode);
    }
    set_status_label(gtk, ctx, &format!("HDR Preference: {}", next_mode));
    if let Some(cid) = ctx.selected_channel_id {
        if let Some(ch) = ctx.channels.iter().find(|c| c.id == cid).cloned() {
            play_channel_record(gtk, ctx, ch, Some(ctx.active_route_idx));
        }
    }
}

unsafe extern "C" fn on_offscreen_toggle_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    ctx.background_play_offscreen = !ctx.background_play_offscreen;
    if let Ok(guard) = ctx.store.lock() {
        let _ = guard.set_setting(
            "background_play_offscreen",
            if ctx.background_play_offscreen {
                "true"
            } else {
                "false"
            },
        );
    }
    set_status_label(
        gtk,
        ctx,
        if ctx.background_play_offscreen {
            "Off-Screen Play: ON (audio continues when minimized)"
        } else {
            "Off-Screen Play: OFF (pauses when window is unmapped)"
        },
    );
}

unsafe extern "C" fn on_ip_stack_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let modes = [
        "auto",
        "prefer_ipv6",
        "prefer_ipv4",
        "ipv4_only",
        "ipv6_only",
    ];
    let pos = modes
        .iter()
        .position(|m| *m == ctx.ip_stack_mode)
        .unwrap_or(0);
    let next = modes[(pos + 1) % modes.len()];
    ctx.ip_stack_mode = next.to_string();
    if let Ok(guard) = ctx.store.lock() {
        let _ = guard.set_setting("ip_stack_mode", next);
    }
    ctx.sync_player_network_policy();
    set_status_label(gtk, ctx, &format!("Network IP Stack: {}", next.to_uppercase()));
}

unsafe extern "C" fn on_proxy_mode_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let modes = ["off", "smart", "all"];
    let pos = modes
        .iter()
        .position(|m| *m == ctx.proxy_mode)
        .unwrap_or(0);
    let next = modes[(pos + 1) % modes.len()];
    ctx.proxy_mode = next.to_string();
    if let Ok(guard) = ctx.store.lock() {
        let _ = guard.set_setting("proxy_mode", next);
    }
    ctx.sync_player_network_policy();
    set_status_label(
        gtk,
        ctx,
        &format!(
            "Proxy Routing: {} · Smart Multi-Route: {}",
            next.to_uppercase(),
            if ctx.smart_routing_enabled { "ON" } else { "OFF" }
        ),
    );
}

unsafe extern "C" fn on_cast_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);

    let session = ctx.cast_manager.session_state();
    if session.active {
        let _ = ctx.cast_manager.control("stop", None);
        set_status_label(
            gtk,
            ctx,
            &format!(
                "Stopped remote cast on {}",
                session.device_name.as_deref().unwrap_or("Receiver")
            ),
        );
        return;
    }

    if ctx.discovered_cast_devices.is_empty() {
        let ip_mode = IpStackMode::from_code(&ctx.ip_stack_mode);
        ctx.discovered_cast_devices = ctx.cast_manager.discover(900, ip_mode);
        ctx.cast_cursor = 0;
    }

    if ctx.discovered_cast_devices.is_empty() {
        set_status_label(
            gtk,
            ctx,
            "No LAN DLNA/AirPlay/Google Cast receivers found (tip: enter cast://dlna@ip:port)",
        );
        return;
    }

    let (target_url, target_title, target_logo): (String, String, Option<String>) =
        if let Some(url) = ctx.active_media_url.clone() {
            (
                url,
                ctx.active_media_title
                    .clone()
                    .unwrap_or_else(|| "Video".to_string()),
                None,
            )
        } else if let Some(ch) = ctx
            .selected_channel_id
            .and_then(|cid| ctx.channels.iter().find(|c| c.id == cid).cloned())
        {
            (ch.active_url, ch.name, ch.logo_url)
        } else {
            set_status_label(
                gtk,
                ctx,
                &format!(
                    "Discovered {} cast receivers — play media and click Cast again",
                    ctx.discovered_cast_devices.len()
                ),
            );
            return;
        };

    let dev = ctx.discovered_cast_devices[ctx.cast_cursor % ctx.discovered_cast_devices.len()].clone();
    ctx.cast_cursor = (ctx.cast_cursor + 1) % ctx.discovered_cast_devices.len();

    match ctx
        .cast_manager
        .cast_stream(&dev.id, &target_url, &target_title, target_logo.as_deref())
    {
        Ok(_) => set_status_label(
            gtk,
            ctx,
            &format!(
                "Casting '{}' to {} [{}]",
                target_title,
                dev.name,
                dev.protocol.display_name()
            ),
        ),
        Err(err) => set_status_label(gtk, ctx, &format!("Cast error: {}", err)),
    }
}

unsafe fn drain_linux_mcp_commands(gtk: &GtkApi, ctx: &mut LinuxGuiContext) {
    let raw_json = match &ctx.mcp_server {
        Some(srv) => srv.poll_commands_json(),
        None => return,
    };

    if raw_json != "[]" {
        if let Ok(parsed) = ferrite_core::json::parse_json(&raw_json) {
            if let Some(arr) = parsed.as_array() {
                for item in arr {
                    let Some(obj) = item.as_object() else { continue };
                    let Some(cmd) = obj.get("cmd").and_then(|v| v.as_str()) else { continue };
                    match cmd {
                        "play_channel" => {
                            if let Some(cid) = obj.get("channelId").and_then(|v| v.as_flexible_i64()) {
                                let r_idx = obj
                                    .get("routeIndex")
                                    .and_then(|v| v.as_flexible_i64())
                                    .map(|i| i.max(0) as usize);
                                let ch_opt = ctx
                                    .channels
                                    .iter()
                                    .find(|c| c.id == cid)
                                    .cloned()
                                    .or_else(|| {
                                        ctx.store
                                            .lock()
                                            .ok()
                                            .and_then(|g| g.get_channel_by_id(cid).ok().flatten())
                                    });
                                if let Some(ch) = ch_opt {
                                    switch_workspace_mode(gtk, ctx, WorkspaceMode::LiveTv);
                                    play_channel_record(gtk, ctx, ch, r_idx);
                                }
                            }
                        }
                        "play_media_item" => {
                            if let Some(mid) = obj.get("itemId").and_then(|v| v.as_flexible_i64()) {
                                let item_opt = ctx
                                    .store
                                    .lock()
                                    .ok()
                                    .and_then(|g| {
                                        g.list_media_items(None, None, false, false, 500).ok()
                                    })
                                    .and_then(|list| list.into_iter().find(|m| m.id == mid));
                                if let Some(m) = item_opt {
                                    play_vod_in_video_tab(
                                        gtk,
                                        ctx,
                                        m.title,
                                        m.stream_url,
                                        Some(m.id),
                                        m.position_ms.max(0) as u64,
                                    );
                                }
                            }
                        }
                        "playback_control" => {
                            match obj.get("action").and_then(|v| v.as_str()) {
                                Some("play") => {
                                    if !ctx.is_playing {
                                        ctx.player.set_paused(false);
                                        ctx.is_playing = true;
                                    }
                                }
                                Some("pause") => {
                                    if ctx.is_playing {
                                        ctx.player.set_paused(true);
                                        ctx.is_playing = false;
                                    }
                                }
                                Some("toggle_play_pause") => {
                                    let paused = ctx.player.toggle_pause();
                                    ctx.is_playing = !paused;
                                }
                                Some("stop") => {
                                    ctx.is_playing = false;
                                    ctx.player.stop();
                                }
                                Some("seek_forward_10s") => {
                                    ctx.player.seek_relative_ms(10_000);
                                }
                                Some("seek_backward_10s") => {
                                    ctx.player.seek_relative_ms(-10_000);
                                }
                                Some("next_channel") => {
                                    on_next_clicked(
                                        ptr::null_mut(),
                                        ctx as *mut LinuxGuiContext as *mut c_void,
                                    );
                                }
                                Some("previous_channel") => {
                                    on_prev_clicked(
                                        ptr::null_mut(),
                                        ctx as *mut LinuxGuiContext as *mut c_void,
                                    );
                                }
                                Some("return_to_live") => {
                                    if let Some(cid) = ctx.selected_channel_id {
                                        if let Some(ch) =
                                            ctx.channels.iter().find(|c| c.id == cid).cloned()
                                        {
                                            play_channel_record(
                                                gtk,
                                                ctx,
                                                ch,
                                                Some(ctx.active_route_idx),
                                            );
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        "seek_ms" => {
                            if let Some(pos) = obj.get("positionMs").and_then(|v| v.as_flexible_i64()) {
                                if pos >= 0 {
                                    ctx.player.seek_to_ms(pos as u64);
                                }
                            }
                        }
                        "set_playback_speed" => {
                            if let Some(spd) = obj.get("speed").and_then(|v| v.as_f64()) {
                                ctx.player.set_playback_speed(spd as f32);
                            }
                        }
                        "set_hls_resolution" => {
                            if let Some(max_h) = obj.get("maxHeight").and_then(|v| v.as_flexible_i64()) {
                                let clean = max_h.max(0) as u32;
                                ctx.hls_max_height = clean;
                                ctx.player.set_hls_max_height(clean);
                                if let Ok(g) = ctx.store.lock() {
                                    let _ = g.set_setting("hls_max_height", &clean.to_string());
                                }
                                update_resolution_button_labels(gtk, ctx);
                            }
                        }
                        "set_options" => {
                            let mut restart_stream = false;
                            if let Some(hud) = obj.get("showDiagnosticsHud").and_then(|v| v.as_bool()) {
                                ctx.show_stats = hud;
                            }
                            if let Some(hdr_p) = obj.get("hdrPreference").and_then(|v| v.as_str()) {
                                ctx.player.set_hdr_preference(hdr_p);
                                if let Ok(guard) = ctx.store.lock() {
                                    let _ = guard.set_setting("hdr_preference", hdr_p);
                                }
                                restart_stream = true;
                            }
                            if let Some(dec_m) = obj.get("decodeMode").and_then(|v| v.as_str()) {
                                ctx.player.set_decode_mode(dec_m);
                                if let Ok(guard) = ctx.store.lock() {
                                    let _ = guard.set_setting("decode_mode", dec_m);
                                }
                                restart_stream = true;
                            }
                            if let Some(max_h) = obj.get("hlsMaxHeight").and_then(|v| v.as_flexible_i64()) {
                                let clean = max_h.max(0) as u32;
                                ctx.hls_max_height = clean;
                                ctx.player.set_hls_max_height(clean);
                                if let Ok(guard) = ctx.store.lock() {
                                    let _ = guard.set_setting("hls_max_height", &clean.to_string());
                                }
                                update_resolution_button_labels(gtk, ctx);
                                restart_stream = true;
                            }
                            if let Some(bg) =
                                obj.get("backgroundPlayOffscreen").and_then(|v| v.as_bool())
                            {
                                ctx.background_play_offscreen = bg;
                                if let Ok(guard) = ctx.store.lock() {
                                    let _ = guard.set_setting(
                                        "background_play_offscreen",
                                        if bg { "true" } else { "false" },
                                    );
                                }
                            }
                            if let Some(sub_on) =
                                obj.get("subtitlesEnabled").and_then(|v| v.as_bool())
                            {
                                ctx.player.set_subtitles_enabled(sub_on);
                            }
                            if let Some(sub_idx) =
                                obj.get("subtitleTrackIndex").and_then(|v| v.as_flexible_i64())
                            {
                                ctx.player.select_subtitle_track(if sub_idx < 0 {
                                    None
                                } else {
                                    Some(sub_idx as usize)
                                });
                            }
                            if let Some(sub_d) =
                                obj.get("subtitleDelayMs").and_then(|v| v.as_flexible_i64())
                            {
                                ctx.player.set_subtitle_delay_ms(sub_d as i32);
                            }
                            if let Some(t_idx) =
                                obj.get("audioTrackIndex").and_then(|v| v.as_flexible_i64())
                            {
                                ctx.player.select_audio_track(t_idx.max(0) as usize);
                            }
                            if let Some(r_idx) =
                                obj.get("routeIndex").and_then(|v| v.as_flexible_i64())
                            {
                                if let Some(cid) = ctx.selected_channel_id {
                                    if let Some(ch) =
                                        ctx.channels.iter().find(|c| c.id == cid).cloned()
                                    {
                                        play_channel_record(
                                            gtk,
                                            ctx,
                                            ch,
                                            Some(r_idx.max(0) as usize),
                                        );
                                    }
                                }
                                restart_stream = false;
                            }
                            if restart_stream {
                                if let Some(cid) = ctx.selected_channel_id {
                                    if let Some(ch) =
                                        ctx.channels.iter().find(|c| c.id == cid).cloned()
                                    {
                                        play_channel_record(
                                            gtk,
                                            ctx,
                                            ch,
                                            Some(ctx.active_route_idx),
                                        );
                                    }
                                }
                            }
                        }
                        "play_catchup" => {
                            if let Some(cu_url) = obj.get("catchupUrl").and_then(|v| v.as_str()) {
                                let title = obj
                                    .get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Catch-up");
                                play_vod_in_video_tab(
                                    gtk,
                                    ctx,
                                    format!("Catch-up: {}", title),
                                    cu_url.to_string(),
                                    None,
                                    0,
                                );
                            }
                        }
                        "import_m3u_url" => {
                            if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
                                let name = obj
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("MCP Playlist");
                                import_source_string(ctx, name, url);
                                if let Some(eu) = obj.get("epgUrl").and_then(|v| v.as_str()) {
                                    import_source_string(ctx, "EPG", eu);
                                }
                                refresh_all_lists(gtk, ctx);
                            }
                        }
                        "import_xtream" => {
                            if let (Some(srv), Some(usr), Some(pwd)) = (
                                obj.get("serverUrl").and_then(|v| v.as_str()),
                                obj.get("username").and_then(|v| v.as_str()),
                                obj.get("password").and_then(|v| v.as_str()),
                            ) {
                                let name = obj
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Xtream IPTV");
                                import_xtream_linux(ctx, name, srv, usr, pwd);
                                refresh_all_lists(gtk, ctx);
                            }
                        }
                        "sync_epg_url" => {
                            if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
                                import_source_string(ctx, "EPG", url);
                                refresh_all_lists(gtk, ctx);
                            }
                        }
                        "reload_catalog" => {
                            refresh_all_lists(gtk, ctx);
                        }
                        "apply_settings" => {
                            reload_linux_settings_from_store(gtk, ctx);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    if let Some(srv) = &ctx.mcp_server {
        let cur_ch = ctx
            .selected_channel_id
            .and_then(|cid| ctx.channels.iter().find(|c| c.id == cid));
        let (eng, br, res, hdr_fmt, aud_codec, aud_idx, route_idx, inc_c, play_f, pos_ms, dur_ms) =
            ctx.player
                .hud
                .lock()
                .map(|h| {
                    (
                        h.engine_label.clone(),
                        h.bitrate_mbps,
                        if h.video_summary.is_empty() {
                            None
                        } else {
                            Some(h.video_summary.clone())
                        },
                        if h.hdr_format.is_empty() {
                            None
                        } else {
                            Some(h.hdr_format.clone())
                        },
                        if h.audio_codec_name.is_empty() {
                            None
                        } else {
                            Some(h.audio_codec_name.clone())
                        },
                        h.audio_track_index,
                        h.active_route_index,
                        if h.incoming_codec.is_empty() {
                            None
                        } else {
                            Some(h.incoming_codec.clone())
                        },
                        if h.playback_format.is_empty() {
                            None
                        } else {
                            Some(h.playback_format.clone())
                        },
                        h.position_ms as i64,
                        h.duration_ms as i64,
                    )
                })
                .unwrap_or_else(|_| {
                    (
                        "IDLE".to_string(),
                        0.0,
                        None,
                        None,
                        None,
                        0,
                        0,
                        None,
                        None,
                        0,
                        0,
                    )
                });

        ctx.active_route_idx = route_idx;
        let ws_name = match ctx.workspace_mode {
            WorkspaceMode::Library => "library",
            WorkspaceMode::LiveTv => "live_tv",
            WorkspaceMode::Video => "video",
            WorkspaceMode::TvGuide => "tv_guide",
            WorkspaceMode::Shares => "shares",
            WorkspaceMode::Plugins => "plugins",
            WorkspaceMode::Settings => "settings",
        };
        let snap = McpPlayerSnapshot {
            is_playing: ctx.is_playing,
            is_muted: false,
            volume: 1.0,
            engine_preference: ctx.player.engine_preference(),
            hdr_preference: ctx.player.hdr_preference(),
            hls_max_height: ctx.hls_max_height,
            playback_speed: ctx.player.playback_speed(),
            active_tab: ws_name.to_string(),
            is_fullscreen: ctx.is_fullscreen,
            current_media_item_id: ctx.active_media_item_id,
            position_ms: pos_ms,
            duration_ms: dur_ms,
            incoming_codec: inc_c,
            playback_format: play_f,
            active_engine: eng,
            is_multiview: false,
            focused_slot: 0,
            show_diagnostics_hud: ctx.show_stats,
            show_epg: true,
            current_channel_id: cur_ch.map(|c| c.id),
            current_channel_name: cur_ch
                .map(|c| c.name.clone())
                .or_else(|| ctx.active_media_title.clone()),
            current_group_name: cur_ch.map(|c| c.group_name.clone()),
            current_stream_url: ctx
                .active_media_url
                .clone()
                .or_else(|| cur_ch.map(|c| c.active_url.clone())),
            active_route_idx: ctx.active_route_idx,
            catchup_title: None,
            bitrate_mbps: br,
            resolution: res,
            hdr_format: hdr_fmt,
            audio_codec: aud_codec,
            audio_track_index: aud_idx,
            ..Default::default()
        };
        let mut status_json = String::new();
        snap.to_json(&mut status_json);
        srv.update_player_status_json(&status_json);
    }
}

unsafe fn drain_linux_send_to_tv_commands(gtk: &GtkApi, ctx: &mut LinuxGuiContext) {
    let cmds = match &ctx.send_to_tv_server {
        Some(srv) => srv.poll_commands(),
        None => return,
    };
    for cmd in cmds {
        match cmd.kind.as_str() {
            "play_url" => {
                if let Some(url) = cmd.url {
                    let lower = url.trim().to_ascii_lowercase();
                    if !(lower.starts_with("http://") || lower.starts_with("https://"))
                        || url.contains(['\r', '\n', '\0'])
                    {
                        set_status_label(gtk, ctx, "Blocked unsupported Send to TV URL scheme");
                        continue;
                    }
                    let title = cmd.title.unwrap_or_else(|| "Send to TV Stream".to_string());
                    play_vod_in_video_tab(gtk, ctx, title, url, None, 0);
                }
            }
            "reload_catalog" | "reload_library" | "restore_backup" => {
                if cmd.kind == "restore_backup" {
                    reload_linux_settings_from_store(gtk, ctx);
                }
                refresh_all_lists(gtk, ctx);
                if let Some(msg) = cmd.message {
                    set_status_label(gtk, ctx, &msg);
                }
            }
            "toast" => {
                if let Some(msg) = cmd.message {
                    set_status_label(gtk, ctx, &msg);
                }
            }
            _ => {}
        }
    }
}

unsafe extern "C" fn on_ui_tick(user_data: *mut c_void) -> c_int {
    let Ok(gtk) = GtkApi::get() else { return 1 };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);

    // Persist dragged `GtkPaned` sidebar width whenever user resizes it
    if !ctx.outer_paned.is_null()
        && !ctx.is_fullscreen
        && !ctx.pip_compact_active
        && ctx.workspace_mode != WorkspaceMode::Settings
    {
        if let Some(get_pos) = gtk.gtk_paned_get_position {
            let cur_w = get_pos(ctx.outer_paned);
            if (160..=520).contains(&cur_w) && (cur_w - ctx.sidebar_width).abs() >= 4 {
                ctx.sidebar_width = cur_w;
                if let Ok(g) = ctx.store.lock() {
                    let _ = g.set_setting("sidebar_width", &cur_w.to_string());
                }
            }
        }
    }

    // Off-screen / unmapped window state transition
    if !ctx.main_window.is_null() {
        let is_mapped = (gtk.gtk_widget_get_mapped)(ctx.main_window) != 0;
        if !is_mapped {
            if ctx.background_play_offscreen {
                ctx.player.set_offscreen_audio_only(true);
            } else if ctx.is_playing && !ctx.paused_for_offscreen {
                ctx.paused_for_offscreen = true;
                ctx.player.set_paused(true);
            }
        } else {
            ctx.player.set_offscreen_audio_only(false);
            if ctx.paused_for_offscreen {
                ctx.paused_for_offscreen = false;
                ctx.player.set_paused(false);
            }
        }
    }

    drain_linux_mcp_commands(gtk, ctx);
    drain_linux_send_to_tv_commands(gtk, ctx);

    ctx.player.apply_pending_video(|paintable| {
        (gtk.gtk_picture_set_paintable)(ctx.video_picture, paintable);
    });

    let sys = ctx.sys_sampler.sample();

    let hud_snap = ctx.player.hud.lock().ok().map(|h| h.clone());
    if let Some(h) = hud_snap {
        // Update VOD timeline scrubber & persist Library watch progress every 5 seconds
        if !ctx.vod_time_label.is_null() {
            let time_str = if h.duration_ms > 0 {
                format!(
                    "{} / {}",
                    format_duration_clock(h.position_ms),
                    format_duration_clock(h.duration_ms)
                )
            } else {
                format!("{} / LIVE", format_duration_clock(h.position_ms))
            };
            if let Ok(cs) = CString::new(time_str) {
                (gtk.gtk_label_set_text)(ctx.vod_time_label, cs.as_ptr());
            }
        }
        if !ctx.vod_scale.is_null() {
            if let Some(set_val) = gtk.gtk_range_set_value {
                let permille = if h.duration_ms > 0 {
                    ((h.position_ms as f64 / h.duration_ms as f64) * 1000.0).clamp(0.0, 1000.0)
                } else {
                    0.0
                };
                ctx.updating_vod_scale = true;
                set_val(ctx.vod_scale, permille);
                ctx.updating_vod_scale = false;
            }
        }
        if ctx.is_vod_session && h.duration_ms > 0 {
            let cur_sec = h.position_ms / 1000;
            if cur_sec >= ctx.last_progress_save_sec + 5 {
                ctx.last_progress_save_sec = cur_sec;
                if let Some(item_id) = ctx.active_media_item_id {
                    if let Ok(g) = ctx.store.lock() {
                        let _ = g.update_media_playback_progress(
                            item_id,
                            h.position_ms as i64,
                            h.duration_ms as i64,
                            None,
                        );
                    }
                }
            }
        }

        if !ctx.subtitle_label.is_null() {
            if ctx.player.subtitles_enabled()
                && !h.active_subtitle.is_empty()
                && h.engine_label != "IDLE"
                && !h.engine_label.starts_with("LIBMPV")
            {
                if let Ok(cs) = CString::new(h.active_subtitle.as_str()) {
                    (gtk.gtk_label_set_text)(ctx.subtitle_label, cs.as_ptr());
                    (gtk.gtk_widget_set_visible)(ctx.subtitle_label, 1);
                }
            } else {
                (gtk.gtk_widget_set_visible)(ctx.subtitle_label, 0);
            }
        }

        let show_card = ctx.show_stats && h.engine_label != "IDLE";
        if !ctx.stats_label.is_null() {
            (gtk.gtk_widget_set_visible)(ctx.stats_label, if show_card { 1 } else { 0 });
        }
        if show_card {
            let compact_text = format_compact_linux_stats_lines(
                &h,
                sys.cpu_percent,
                sys.memory_mb,
                sys.vram_mb,
                COMPACT_STATS_WRAP_COLS,
            );
            if let Ok(cs) = CString::new(compact_text) {
                (gtk.gtk_label_set_text)(ctx.stats_label, cs.as_ptr());
            }
        }
    }
    1 // G_SOURCE_CONTINUE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_window_and_settings_clamp_bounds_match_spec() {
        assert_eq!(MIN_LINUX_WINDOW_WIDTH, 960);
        assert_eq!(MIN_LINUX_WINDOW_HEIGHT, 600);
        assert!(CLAMPED_SETTINGS_WIDTH <= 760);
    }

    #[test]
    fn compact_linux_stats_pane_includes_incoming_codec_playback_format_and_wraps() {
        let metrics = LinuxHudMetrics {
            engine_label: "RUST + VAH265DEC (VA-API/HW)".to_string(),
            incoming_codec: "H.265 (HEVC) Main 10 + Dolby Digital Plus (E-AC-3 Atmos)".to_string(),
            playback_format:
                "VA-API P010 10-bit HDR10 (PQ) BT.2020 · PipeWire Float32 PCM 48.0kHz 5.1"
                    .to_string(),
            video_summary: "H.265 (HEVC) · 3840x2160p · HDR10".to_string(),
            audio_summary: "E-AC-3 · 48 kHz · 6ch".to_string(),
            decode_badge: "HW".to_string(),
            decoder_name: "vah265dec".to_string(),
            rate: 1.0,
            active_hls_max_height: 1080,
            buffered_ms: 550.0,
            bitrate_mbps: 18.4,
            ts_packets: 1200,
            cc_errors: 0,
            startup_ms: Some(140),
            ..Default::default()
        };

        let rendered = format_compact_linux_stats_lines(&metrics, 9.2, 184.0, Some(312.0), 44);
        assert!(rendered.contains("INCOM : H.265"));
        assert!(rendered.contains("FORMAT: VA-API P010"));
        assert!(rendered.contains("Cap 1080p"));
        for line in rendered.lines() {
            assert!(
                line.chars().count() <= 46,
                "Stats line exceeded compact wrap width: '{}' ({})",
                line,
                line.chars().count()
            );
        }
    }

    #[test]
    fn duration_clock_formats_mmss_and_hhmmss() {
        assert_eq!(format_duration_clock(65_000), "01:05");
        assert_eq!(format_duration_clock(3_661_000), "1:01:01");
    }
}
