// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Runtime-bound GTK 4 (`libgtk-4.so.1`) dark-cinema desktop GUI for Linux (Wayland & X11).

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ferrite_core::{
    build_xtream_api_urls, CatalogStore, ChannelProgrammeRecord, ChannelRecord, GroupSummary,
    McpPlayerSnapshot, McpServer, NowPlayingItem,
};

use crate::curl_net::http_get_bytes;
use crate::dl::SharedLib;
use crate::gst_media::{GstApi, LinuxHybridPlayer};

type GtkWidget = c_void;
type GtkApplication = c_void;

const GTK_ORIENTATION_HORIZONTAL: c_int = 0;
const GTK_ORIENTATION_VERTICAL: c_int = 1;
const GTK_STYLE_PROVIDER_PRIORITY_APPLICATION: c_uint = 600;

pub struct GtkApi {
    _glib: SharedLib,
    _gobj: SharedLib,
    _gio: SharedLib,
    _gtk: SharedLib,
    pub g_timeout_add: unsafe extern "C" fn(c_uint, unsafe extern "C" fn(*mut c_void) -> c_int, *mut c_void) -> c_uint,
    pub g_signal_connect_data: unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        *const c_void,
        *mut c_void,
        *const c_void,
        c_int,
    ) -> usize,
    pub g_application_run: unsafe extern "C" fn(*mut GtkApplication, c_int, *mut *mut c_char) -> c_int,
    pub g_object_unref: unsafe extern "C" fn(*mut c_void),

    pub gtk_application_new: unsafe extern "C" fn(*const c_char, c_int) -> *mut GtkApplication,
    pub gtk_application_window_new: unsafe extern "C" fn(*mut GtkApplication) -> *mut GtkWidget,
    pub gtk_window_set_title: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    pub gtk_window_set_default_size: unsafe extern "C" fn(*mut GtkWidget, c_int, c_int),
    pub gtk_window_set_child: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),
    pub gtk_window_present: unsafe extern "C" fn(*mut GtkWidget),

    pub gdk_display_get_default: unsafe extern "C" fn() -> *mut c_void,
    pub gtk_css_provider_new: unsafe extern "C" fn() -> *mut c_void,
    pub gtk_css_provider_load_from_string: unsafe extern "C" fn(*mut c_void, *const c_char),
    pub gtk_style_context_add_provider_for_display:
        unsafe extern "C" fn(*mut c_void, *mut c_void, c_uint),

    pub gtk_box_new: unsafe extern "C" fn(c_int, c_int) -> *mut GtkWidget,
    pub gtk_box_append: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),
    pub gtk_widget_set_hexpand: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_widget_set_vexpand: unsafe extern "C" fn(*mut GtkWidget, c_int),
    pub gtk_widget_set_size_request: unsafe extern "C" fn(*mut GtkWidget, c_int, c_int),
    pub gtk_widget_add_css_class: unsafe extern "C" fn(*mut GtkWidget, *const c_char),

    pub gtk_scrolled_window_new: unsafe extern "C" fn() -> *mut GtkWidget,
    pub gtk_scrolled_window_set_child: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),

    pub gtk_list_box_new: unsafe extern "C" fn() -> *mut GtkWidget,
    pub gtk_list_box_append: unsafe extern "C" fn(*mut GtkWidget, *mut GtkWidget),
    pub gtk_list_box_remove_all: unsafe extern "C" fn(*mut GtkWidget),
    pub gtk_list_box_row_get_index: unsafe extern "C" fn(*mut GtkWidget) -> c_int,

    pub gtk_label_new: unsafe extern "C" fn(*const c_char) -> *mut GtkWidget,
    pub gtk_label_set_text: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    pub gtk_label_set_xalign: unsafe extern "C" fn(*mut GtkWidget, f32),

    pub gtk_entry_new: unsafe extern "C" fn() -> *mut GtkWidget,
    pub gtk_entry_set_placeholder_text: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    pub gtk_editable_get_text: unsafe extern "C" fn(*mut GtkWidget) -> *const c_char,
    pub gtk_editable_set_text: unsafe extern "C" fn(*mut GtkWidget, *const c_char),

    pub gtk_button_new_with_label: unsafe extern "C" fn(*const c_char) -> *mut GtkWidget,
    pub gtk_button_set_label: unsafe extern "C" fn(*mut GtkWidget, *const c_char),
    pub gtk_picture_new: unsafe extern "C" fn() -> *mut GtkWidget,
    pub gtk_picture_set_paintable: unsafe extern "C" fn(*mut GtkWidget, *mut c_void),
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

                Ok(Self {
                    g_timeout_add: glib.sym("g_timeout_add")?,
                    g_signal_connect_data: gobj.sym("g_signal_connect_data")?,
                    g_application_run: gio.sym("g_application_run")?,
                    g_object_unref: gobj.sym("g_object_unref")?,

                    gtk_application_new: gtk.sym("gtk_application_new")?,
                    gtk_application_window_new: gtk.sym("gtk_application_window_new")?,
                    gtk_window_set_title: gtk.sym("gtk_window_set_title")?,
                    gtk_window_set_default_size: gtk.sym("gtk_window_set_default_size")?,
                    gtk_window_set_child: gtk.sym("gtk_window_set_child")?,
                    gtk_window_present: gtk.sym("gtk_window_present")?,

                    gdk_display_get_default: gtk.sym("gdk_display_get_default")?,
                    gtk_css_provider_new: gtk.sym("gtk_css_provider_new")?,
                    gtk_css_provider_load_from_string: gtk.sym("gtk_css_provider_load_from_string")?,
                    gtk_style_context_add_provider_for_display: gtk
                        .sym("gtk_style_context_add_provider_for_display")?,

                    gtk_box_new: gtk.sym("gtk_box_new")?,
                    gtk_box_append: gtk.sym("gtk_box_append")?,
                    gtk_widget_set_hexpand: gtk.sym("gtk_widget_set_hexpand")?,
                    gtk_widget_set_vexpand: gtk.sym("gtk_widget_set_vexpand")?,
                    gtk_widget_set_size_request: gtk.sym("gtk_widget_set_size_request")?,
                    gtk_widget_add_css_class: gtk.sym("gtk_widget_add_css_class")?,

                    gtk_scrolled_window_new: gtk.sym("gtk_scrolled_window_new")?,
                    gtk_scrolled_window_set_child: gtk.sym("gtk_scrolled_window_set_child")?,

                    gtk_list_box_new: gtk.sym("gtk_list_box_new")?,
                    gtk_list_box_append: gtk.sym("gtk_list_box_append")?,
                    gtk_list_box_remove_all: gtk.sym("gtk_list_box_remove_all")?,
                    gtk_list_box_row_get_index: gtk.sym("gtk_list_box_row_get_index")?,

                    gtk_label_new: gtk.sym("gtk_label_new")?,
                    gtk_label_set_text: gtk.sym("gtk_label_set_text")?,
                    gtk_label_set_xalign: gtk.sym("gtk_label_set_xalign")?,

                    gtk_entry_new: gtk.sym("gtk_entry_new")?,
                    gtk_entry_set_placeholder_text: gtk.sym("gtk_entry_set_placeholder_text")?,
                    gtk_editable_get_text: gtk.sym("gtk_editable_get_text")?,
                    gtk_editable_set_text: gtk.sym("gtk_editable_set_text")?,

                    gtk_button_new_with_label: gtk.sym("gtk_button_new_with_label")?,
                    gtk_button_set_label: gtk.sym("gtk_button_set_label")?,
                    gtk_picture_new: gtk.sym("gtk_picture_new")?,
                    gtk_picture_set_paintable: gtk.sym("gtk_picture_set_paintable")?,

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
window { background-color: #090b11; color: #f1f5f9; }
.sidebar { background-color: #0f172a; padding: 12px; }
.channellist { background-color: #111827; padding: 10px; }
.epgpanel { background-color: #0f172a; padding: 12px; }
.videostage { background-color: #000000; }
.hudlabel { background-color: #111827; color: #86efac; font-family: monospace; font-size: 11px; padding: 8px 12px; border-radius: 8px; }
.controlbar { background-color: #0f172a; padding: 10px 14px; }
";

#[derive(Clone, PartialEq, Eq)]
enum GroupFilter {
    All,
    Favorites,
    Named(String),
}

struct LinuxGuiContext {
    store: Arc<Mutex<CatalogStore>>,
    mcp_server: Option<McpServer>,
    mcp_enabled: bool,
    mcp_port: u16,
    mcp_allow_lan: bool,
    player: LinuxHybridPlayer,
    is_playing: bool,
    groups: Vec<GroupSummary>,
    filter: GroupFilter,
    search_query: String,
    channels: Vec<ChannelRecord>,
    now_playing: HashMap<i64, NowPlayingItem>,
    schedule: Vec<ChannelProgrammeRecord>,
    selected_channel_id: Option<i64>,
    active_route_idx: usize,
    show_hud: bool,

    // GTK widgets
    import_entry: *mut GtkWidget,
    mcp_button: *mut GtkWidget,
    search_entry: *mut GtkWidget,
    groups_listbox: *mut GtkWidget,
    channels_listbox: *mut GtkWidget,
    epg_listbox: *mut GtkWidget,
    video_picture: *mut GtkWidget,
    hud_label: *mut GtkWidget,
    now_label: *mut GtkWidget,
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn default_linux_db_path() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let dir = base.join("ferrite");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("catalog.db")
}

fn mcp_button_text(ctx: &LinuxGuiContext) -> String {
    if ctx.mcp_enabled {
        format!("● MCP Server: ON (:{} /mcp)", ctx.mcp_port)
    } else {
        "○ MCP Server: OFF".to_string()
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
    if let Ok(srv) = McpServer::start_with_shared_store(
        Arc::clone(&ctx.store),
        ctx.mcp_port,
        ctx.mcp_allow_lan,
    ) {
        ctx.mcp_port = srv.port();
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
    let store = Arc::new(Mutex::new(raw_store));

    let mut ctx = Box::new(LinuxGuiContext {
        store,
        mcp_server: None,
        mcp_enabled: false,
        mcp_port: settings.mcp_port,
        mcp_allow_lan: settings.mcp_allow_lan,
        player: LinuxHybridPlayer::new(),
        is_playing: false,
        groups: Vec::new(),
        filter: GroupFilter::All,
        search_query: String::new(),
        channels: Vec::new(),
        now_playing: HashMap::new(),
        schedule: Vec::new(),
        selected_channel_id: None,
        active_route_idx: 0,
        show_hud: settings.show_diagnostics_hud,
        import_entry: ptr::null_mut(),
        mcp_button: ptr::null_mut(),
        search_entry: ptr::null_mut(),
        groups_listbox: ptr::null_mut(),
        channels_listbox: ptr::null_mut(),
        epg_listbox: ptr::null_mut(),
        video_picture: ptr::null_mut(),
        hud_label: ptr::null_mut(),
        now_label: ptr::null_mut(),
    });
    ctx.player.set_hdr_preference(&settings.hdr_preference);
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

        let status = (gtk.g_application_run)(app, 0, ptr::null_mut());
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
    let cs = CString::new(cls).unwrap();
    (gtk.gtk_widget_add_css_class)(w, cs.as_ptr());
}

unsafe extern "C" fn on_app_activate(app: *mut GtkApplication, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);

    // Load dark cinema CSS
    let display = (gtk.gdk_display_get_default)();
    if !display.is_null() {
        let provider = (gtk.gtk_css_provider_new)();
        let css_c = CString::new(DARK_CINEMA_CSS).unwrap();
        (gtk.gtk_css_provider_load_from_string)(provider, css_c.as_ptr());
        (gtk.gtk_style_context_add_provider_for_display)(
            display,
            provider,
            GTK_STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let win = (gtk.gtk_application_window_new)(app);
    let title = CString::new("Ferrite — IPTV Player").unwrap();
    (gtk.gtk_window_set_title)(win, title.as_ptr());
    (gtk.gtk_window_set_default_size)(win, 1380, 820);

    let root_hbox = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 1);

    // 1. Left Sidebar (Import URL/Xtream + MCP Server Menu Toggle + Groups)
    let sidebar = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 8);
    (gtk.gtk_widget_set_size_request)(sidebar, 230, -1);
    add_class(gtk, sidebar, "sidebar");

    let brand = (gtk.gtk_label_new)(CString::new("Ferrite").unwrap().as_ptr());
    (gtk.gtk_label_set_xalign)(brand, 0.0);
    (gtk.gtk_box_append)(sidebar, brand);

    let import_entry = (gtk.gtk_entry_new)();
    let ph = CString::new("M3U URL or xtream://user:pass@host:port").unwrap();
    (gtk.gtk_entry_set_placeholder_text)(import_entry, ph.as_ptr());
    ctx.import_entry = import_entry;
    (gtk.gtk_box_append)(sidebar, import_entry);

    let import_btn = (gtk.gtk_button_new_with_label)(CString::new("+ Add Source / EPG").unwrap().as_ptr());
    (gtk.g_signal_connect_data)(
        import_btn as *mut c_void,
        CString::new("clicked").unwrap().as_ptr(),
        on_import_clicked as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    (gtk.gtk_box_append)(sidebar, import_btn);

    let mcp_lbl = CString::new(mcp_button_text(ctx)).unwrap();
    let mcp_btn = (gtk.gtk_button_new_with_label)(mcp_lbl.as_ptr());
    ctx.mcp_button = mcp_btn;
    (gtk.g_signal_connect_data)(
        mcp_btn as *mut c_void,
        CString::new("clicked").unwrap().as_ptr(),
        on_mcp_toggle_clicked as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    (gtk.gtk_box_append)(sidebar, mcp_btn);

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

    // 2. Middle Column: FTS5 Search + Channel List
    let chan_col = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 8);
    (gtk.gtk_widget_set_size_request)(chan_col, 310, -1);
    add_class(gtk, chan_col, "channellist");

    let search_entry = (gtk.gtk_entry_new)();
    (gtk.gtk_entry_set_placeholder_text)(
        search_entry,
        CString::new("Search channels & groups (FTS5)…").unwrap().as_ptr(),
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

    // 3. Center Hardware Video Stage + Diagnostics HUD + Control Bar
    let stage_col = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 0);
    (gtk.gtk_widget_set_hexpand)(stage_col, 1);
    (gtk.gtk_widget_set_vexpand)(stage_col, 1);
    add_class(gtk, stage_col, "videostage");

    let hud_lbl = (gtk.gtk_label_new)(
        CString::new("Ferrite Linux · VA-API Hardware + GStreamer Hybrid Engine")
            .unwrap()
            .as_ptr(),
    );
    (gtk.gtk_label_set_xalign)(hud_lbl, 0.0);
    add_class(gtk, hud_lbl, "hudlabel");
    ctx.hud_label = hud_lbl;
    (gtk.gtk_box_append)(stage_col, hud_lbl);

    let picture = (gtk.gtk_picture_new)();
    (gtk.gtk_widget_set_hexpand)(picture, 1);
    (gtk.gtk_widget_set_vexpand)(picture, 1);
    ctx.video_picture = picture;
    (gtk.gtk_box_append)(stage_col, picture);

    let ctrl_bar = (gtk.gtk_box_new)(GTK_ORIENTATION_HORIZONTAL, 8);
    add_class(gtk, ctrl_bar, "controlbar");

    let btn_play = (gtk.gtk_button_new_with_label)(CString::new("Play / Pause").unwrap().as_ptr());
    (gtk.g_signal_connect_data)(
        btn_play as *mut c_void,
        CString::new("clicked").unwrap().as_ptr(),
        on_play_pause_clicked as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    let btn_prev = (gtk.gtk_button_new_with_label)(CString::new("↑ Prev").unwrap().as_ptr());
    (gtk.g_signal_connect_data)(
        btn_prev as *mut c_void,
        CString::new("clicked").unwrap().as_ptr(),
        on_prev_clicked as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    let btn_next = (gtk.gtk_button_new_with_label)(CString::new("↓ Next").unwrap().as_ptr());
    (gtk.g_signal_connect_data)(
        btn_next as *mut c_void,
        CString::new("clicked").unwrap().as_ptr(),
        on_next_clicked as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    let btn_fav = (gtk.gtk_button_new_with_label)(CString::new("★ Fav").unwrap().as_ptr());
    (gtk.g_signal_connect_data)(
        btn_fav as *mut c_void,
        CString::new("clicked").unwrap().as_ptr(),
        on_fav_clicked as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    let btn_audio = (gtk.gtk_button_new_with_label)(CString::new("Audio").unwrap().as_ptr());
    (gtk.g_signal_connect_data)(
        btn_audio as *mut c_void,
        CString::new("clicked").unwrap().as_ptr(),
        on_audio_track_clicked as *const c_void,
        user_data,
        ptr::null(),
        0,
    );
    let btn_hdr = (gtk.gtk_button_new_with_label)(CString::new("HDR").unwrap().as_ptr());
    (gtk.g_signal_connect_data)(
        btn_hdr as *mut c_void,
        CString::new("clicked").unwrap().as_ptr(),
        on_hdr_mode_clicked as *const c_void,
        user_data,
        ptr::null(),
        0,
    );

    let now_lbl = (gtk.gtk_label_new)(CString::new("Select a channel to start watching").unwrap().as_ptr());
    (gtk.gtk_label_set_xalign)(now_lbl, 0.0);
    (gtk.gtk_widget_set_hexpand)(now_lbl, 1);
    ctx.now_label = now_lbl;

    (gtk.gtk_box_append)(ctrl_bar, btn_play);
    (gtk.gtk_box_append)(ctrl_bar, btn_prev);
    (gtk.gtk_box_append)(ctrl_bar, btn_next);
    (gtk.gtk_box_append)(ctrl_bar, btn_fav);
    (gtk.gtk_box_append)(ctrl_bar, btn_audio);
    (gtk.gtk_box_append)(ctrl_bar, btn_hdr);
    (gtk.gtk_box_append)(ctrl_bar, now_lbl);
    (gtk.gtk_box_append)(stage_col, ctrl_bar);

    // 4. Right Column: EPG Schedule & Click-to-Replay Catch-up
    let epg_col = (gtk.gtk_box_new)(GTK_ORIENTATION_VERTICAL, 8);
    (gtk.gtk_widget_set_size_request)(epg_col, 290, -1);
    add_class(gtk, epg_col, "epgpanel");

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

    (gtk.gtk_box_append)(root_hbox, sidebar);
    (gtk.gtk_box_append)(root_hbox, chan_col);
    (gtk.gtk_box_append)(root_hbox, stage_col);
    (gtk.gtk_box_append)(root_hbox, epg_col);

    (gtk.gtk_window_set_child)(win, root_hbox);
    refresh_all_lists(gtk, ctx);
    (gtk.gtk_window_present)(win);

    // 250 ms telemetry, MCP command execution & gtk4paintablesink binding tick
    (gtk.g_timeout_add)(250, on_ui_tick, user_data);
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

unsafe fn refresh_channels_list(gtk: &GtkApi, ctx: &mut LinuxGuiContext) {
    let q = ctx.search_query.trim();
    if let Ok(guard) = ctx.store.lock() {
        ctx.channels = if !q.is_empty() {
            guard.search_channels(q, 250).unwrap_or_default()
        } else {
            match &ctx.filter {
                GroupFilter::All => guard.list_channels(None, None, false).unwrap_or_default(),
                GroupFilter::Favorites => guard.list_channels(None, None, true).unwrap_or_default(),
                GroupFilter::Named(g) => guard
                    .list_channels(None, Some(g.as_str()), false)
                    .unwrap_or_default(),
            }
        };
    }

    (gtk.gtk_list_box_remove_all)(ctx.channels_listbox);
    for ch in &ctx.channels {
        let fav = if ch.is_favorite { " ★" } else { "" };
        let cu = if ch.has_catchup { " ↺" } else { "" };
        let sub = ctx
            .now_playing
            .get(&ch.id)
            .map(|n| n.title.as_str())
            .unwrap_or(ch.group_name.as_str());
        let line = format!("{}{}{} · {}", ch.name, fav, cu, sub);
        if let Ok(cs) = CString::new(line) {
            let lbl = (gtk.gtk_label_new)(cs.as_ptr());
            (gtk.gtk_label_set_xalign)(lbl, 0.0);
            (gtk.gtk_list_box_append)(ctx.channels_listbox, lbl);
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
    ctx.selected_channel_id = Some(ch.id);
    let routes = ctx
        .store
        .lock()
        .ok()
        .and_then(|g| g.get_channel_streams(ch.id).ok())
        .unwrap_or_default();
    let r_idx = route_override
        .unwrap_or(ch.preferred_stream_idx)
        .min(routes.len().saturating_sub(1));
    ctx.active_route_idx = r_idx;
    let (url, ua, rf) = if let Some(r) = routes.get(r_idx) {
        (r.url.clone(), r.user_agent.clone(), r.referer.clone())
    } else {
        (
            ch.active_url.clone(),
            ch.active_user_agent.clone(),
            ch.active_referer.clone(),
        )
    };
    if let Ok(cs) = CString::new(format!("Playing: {} ({})", ch.name, ch.group_name)) {
        (gtk.gtk_label_set_text)(ctx.now_label, cs.as_ptr());
    }
    ctx.is_playing = true;
    ctx.player.play(url, ua, rf);
    refresh_epg_list(gtk, ctx);
}

unsafe fn play_channel_at(gtk: &GtkApi, ctx: &mut LinuxGuiContext, idx: usize) {
    let Some(ch) = ctx.channels.get(idx).cloned() else { return };
    play_channel_record(gtk, ctx, ch, None);
}

unsafe fn import_source_string(ctx: &mut LinuxGuiContext, name_hint: &str, input: &str) {
    if let Some(rest) = input.strip_prefix("xtream://") {
        if let Some((creds, host)) = rest.split_once('@') {
            if let Some((usr, pwd)) = creds.split_once(':') {
                let srv = format!("http://{}", host);
                import_xtream_linux(ctx, name_hint, &srv, usr, pwd);
            }
        }
    } else if input.starts_with("http://") || input.starts_with("https://") {
        if let Ok(bytes) = http_get_bytes(input, None, None, 30_000) {
            if input.ends_with(".xml") || input.ends_with(".xml.gz") {
                if let Ok(mut g) = ctx.store.lock() {
                    let _ = g.import_epg_bytes(&bytes, unix_now() - 7 * 86_400);
                }
            } else {
                let text = String::from_utf8_lossy(&bytes);
                let maybe_epg = ctx
                    .store
                    .lock()
                    .ok()
                    .and_then(|mut g| g.import_playlist_text(None, name_hint, Some(input), &text).ok())
                    .and_then(|sum| sum.epg_url);
                if let Some(epg_u) = maybe_epg {
                    if let Ok(epg_b) = http_get_bytes(&epg_u, None, None, 35_000) {
                        if let Ok(mut g) = ctx.store.lock() {
                            let _ = g.import_epg_bytes(&epg_b, unix_now() - 7 * 86_400);
                        }
                    }
                }
            }
        }
    }
}

fn import_xtream_linux(ctx: &mut LinuxGuiContext, name: &str, srv: &str, usr: &str, pwd: &str) {
    if let Ok((a_u, c_u, s_u, x_u)) = build_xtream_api_urls(srv, usr, pwd) {
        let auth = http_get_bytes(&a_u, None, None, 20_000)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let cats = http_get_bytes(&c_u, None, None, 25_000)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_else(|_| "[]".to_string());
        if let Ok(s_bytes) = http_get_bytes(&s_u, None, None, 35_000) {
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
                if let Ok(epg_b) = http_get_bytes(&x_u, None, None, 35_000) {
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
    import_source_string(ctx, "Linux Playlist", &input);
    (gtk.gtk_editable_set_text)(ctx.import_entry, CString::new("").unwrap().as_ptr());
    refresh_all_lists(gtk, ctx);
}

unsafe extern "C" fn on_mcp_toggle_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    set_linux_mcp_enabled(ctx, !ctx.mcp_enabled);
    if !ctx.mcp_button.is_null() {
        if let Ok(cs) = CString::new(mcp_button_text(ctx)) {
            (gtk.gtk_button_set_label)(ctx.mcp_button, cs.as_ptr());
        }
    }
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
    refresh_channels_list(gtk, ctx);
}

unsafe extern "C" fn on_channel_row_activated(
    _lb: *mut GtkWidget,
    row: *mut GtkWidget,
    user_data: *mut c_void,
) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let idx = (gtk.gtk_list_box_row_get_index)(row);
    if idx >= 0 {
        play_channel_at(gtk, ctx, idx as usize);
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
                if let Ok(cs) = CString::new(format!("Catch-up Replay: {}", prog.title)) {
                    (gtk.gtk_label_set_text)(ctx.now_label, cs.as_ptr());
                }
                ctx.is_playing = true;
                ctx.player.play(cu_url, None, None);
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

unsafe extern "C" fn on_audio_track_clicked(_btn: *mut GtkWidget, user_data: *mut c_void) {
    let Ok(gtk) = GtkApi::get() else { return };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);
    let tracks = ctx.player.audio_tracks();
    if tracks.is_empty() {
        if let Ok(cs) = CString::new("Audio: Default stream track") {
            (gtk.gtk_label_set_text)(ctx.now_label, cs.as_ptr());
        }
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
        let msg = format!(
            "Audio Track {}/{}: {} · {} (PID {})",
            next_idx + 1,
            tracks.len(),
            lang.to_ascii_uppercase(),
            tr.codec.display_name(),
            tr.pid
        );
        if let Ok(cs) = CString::new(msg) {
            (gtk.gtk_label_set_text)(ctx.now_label, cs.as_ptr());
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
    if let Ok(cs) = CString::new(format!("HDR Preference: {}", next_mode)) {
        (gtk.gtk_label_set_text)(ctx.now_label, cs.as_ptr());
    }
    if let Some(cid) = ctx.selected_channel_id {
        if let Some(ch) = ctx.channels.iter().find(|c| c.id == cid).cloned() {
            play_channel_record(gtk, ctx, ch, Some(ctx.active_route_idx));
        }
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
                                    play_channel_record(gtk, ctx, ch, r_idx);
                                }
                            }
                        }
                        "playback_control" => {
                            match obj.get("action").and_then(|v| v.as_str()) {
                                Some("play") => {
                                    if !ctx.is_playing {
                                        let paused = ctx.player.toggle_pause();
                                        ctx.is_playing = !paused;
                                    }
                                }
                                Some("pause") => {
                                    if ctx.is_playing {
                                        let paused = ctx.player.toggle_pause();
                                        ctx.is_playing = !paused;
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
                                Some("next_channel") => {
                                    on_next_clicked(ptr::null_mut(), ctx as *mut LinuxGuiContext as *mut c_void);
                                }
                                Some("previous_channel") => {
                                    on_prev_clicked(ptr::null_mut(), ctx as *mut LinuxGuiContext as *mut c_void);
                                }
                                Some("return_to_live") => {
                                    if let Some(cid) = ctx.selected_channel_id {
                                        if let Some(ch) = ctx.channels.iter().find(|c| c.id == cid).cloned() {
                                            play_channel_record(gtk, ctx, ch, Some(ctx.active_route_idx));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        "set_options" => {
                            if let Some(hud) = obj.get("showDiagnosticsHud").and_then(|v| v.as_bool()) {
                                ctx.show_hud = hud;
                            }
                            if let Some(hdr_p) = obj.get("hdrPreference").and_then(|v| v.as_str()) {
                                ctx.player.set_hdr_preference(hdr_p);
                                if let Ok(guard) = ctx.store.lock() {
                                    let _ = guard.set_setting("hdr_preference", hdr_p);
                                }
                            }
                            if let Some(t_idx) = obj.get("audioTrackIndex").and_then(|v| v.as_flexible_i64()) {
                                ctx.player.select_audio_track(t_idx.max(0) as usize);
                            }
                            if let Some(r_idx) = obj.get("routeIndex").and_then(|v| v.as_flexible_i64()) {
                                if let Some(cid) = ctx.selected_channel_id {
                                    if let Some(ch) = ctx.channels.iter().find(|c| c.id == cid).cloned() {
                                        play_channel_record(gtk, ctx, ch, Some(r_idx.max(0) as usize));
                                    }
                                }
                            }
                        }
                        "play_catchup" => {
                            if let Some(cu_url) = obj.get("catchupUrl").and_then(|v| v.as_str()) {
                                let title = obj.get("title").and_then(|v| v.as_str()).unwrap_or("Catch-up");
                                if let Ok(cs) = CString::new(format!("Catch-up Replay: {}", title)) {
                                    (gtk.gtk_label_set_text)(ctx.now_label, cs.as_ptr());
                                }
                                ctx.is_playing = true;
                                ctx.player.play(cu_url.to_string(), None, None);
                            }
                        }
                        "import_m3u_url" => {
                            if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
                                let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("MCP Playlist");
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
                                let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("Xtream IPTV");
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
                            if let Some(st) = obj.get("settings").and_then(|v| v.as_object()) {
                                if let Some(hud) = st.get("showDiagnosticsHud").and_then(|v| v.as_bool()) {
                                    ctx.show_hud = hud;
                                }
                                if let Some(hdr_p) = st.get("hdrPreference").and_then(|v| v.as_str()) {
                                    ctx.player.set_hdr_preference(hdr_p);
                                }
                            }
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
        let (eng, br, res, hdr_fmt, aud_codec, aud_idx) = ctx
            .player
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
                )
            })
            .unwrap_or_else(|_| ("IDLE".to_string(), 0.0, None, None, None, 0));

        let snap = McpPlayerSnapshot {
            is_playing: ctx.is_playing,
            is_muted: false,
            volume: 1.0,
            engine_preference: "auto".to_string(),
            hdr_preference: ctx.player.hdr_preference(),
            active_engine: eng,
            is_multiview: false,
            focused_slot: 0,
            show_diagnostics_hud: ctx.show_hud,
            show_epg: true,
            current_channel_id: cur_ch.map(|c| c.id),
            current_channel_name: cur_ch.map(|c| c.name.clone()),
            current_group_name: cur_ch.map(|c| c.group_name.clone()),
            current_stream_url: cur_ch.map(|c| c.active_url.clone()),
            active_route_idx: ctx.active_route_idx,
            catchup_title: None,
            bitrate_mbps: br,
            resolution: res,
            hdr_format: hdr_fmt,
            audio_codec: aud_codec,
            audio_track_index: aud_idx,
        };
        let mut status_json = String::new();
        snap.to_json(&mut status_json);
        srv.update_player_status_json(&status_json);
    }
}

unsafe extern "C" fn on_ui_tick(user_data: *mut c_void) -> c_int {
    let Ok(gtk) = GtkApi::get() else { return 1 };
    let ctx = &mut *(user_data as *mut LinuxGuiContext);

    drain_linux_mcp_commands(gtk, ctx);

    if let Ok(mut slot) = ctx.player.pending_paintable.lock() {
        if let Some(raw_ptr) = slot.take() {
            let paintable = raw_ptr as *mut c_void;
            (gtk.gtk_picture_set_paintable)(ctx.video_picture, paintable);
            if let Ok(gst) = GstApi::get() {
                (gst.g_object_unref)(paintable);
            }
        }
    }

    if ctx.show_hud {
        if let Ok(h) = ctx.player.hud.lock() {
            if h.engine_label != "IDLE" {
                let zap = h
                    .startup_ms
                    .map(|ms| format!(" · Zap {}ms", ms))
                    .unwrap_or_default();
                let line = format!(
                    "{}{}   |   {}   |   {}   |   {:.2}x PI   |   {:.2} Mbps · {} TS · {} CC",
                    h.engine_label,
                    zap,
                    h.video_summary,
                    h.audio_summary,
                    h.rate,
                    h.bitrate_mbps,
                    h.ts_packets,
                    h.cc_errors
                );
                if let Ok(cs) = CString::new(line) {
                    (gtk.gtk_label_set_text)(ctx.hud_label, cs.as_ptr());
                }
            }
        }
    }
    1 // G_SOURCE_CONTINUE
}
