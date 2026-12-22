// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ferrite_core::{
    discover_ferrite_peers, pull_cloud_sync, push_cloud_sync, push_payload_to_tv,
    CastDevice, CastManager, CatalogStore, ChannelProgrammeRecord, ChannelRecord, GroupSummary,
    MediaItemRecord, MediaShareRecord, NetworkPolicy, NowPlayingItem, PlaylistSummary,
    PluginRecord, SendToTvCommand, SendToTvServer, SmartRouter, StreamRoute, TvGuideChannelRow,
};
use ferrite_media::{probe_stream, EngineRoute};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceMode {
    LiveTv,
    Library,
    TvGuide,
    Shares,
    Plugins,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinThemePalette {
    pub window_bg: u32,
    pub tabbar_bg: u32,
    pub sidebar_bg: u32,
    pub list_bg: u32,
    pub stage_bg: u32,
    pub control_bg: u32,
    pub hud_bg: u32,
    pub card_sel_bg: u32,
    pub text_primary: u32,
    pub text_secondary: u32,
    pub accent: u32,
    pub is_light: bool,
}

#[inline]
const fn colorref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

pub fn theme_palette(theme_mode: &str) -> WinThemePalette {
    match theme_mode {
        "amoled_black" => WinThemePalette {
            window_bg: colorref(0, 0, 0),
            tabbar_bg: colorref(5, 5, 7),
            sidebar_bg: colorref(5, 5, 7),
            list_bg: colorref(9, 9, 11),
            stage_bg: colorref(0, 0, 0),
            control_bg: colorref(5, 5, 7),
            hud_bg: colorref(12, 12, 14),
            card_sel_bg: colorref(39, 39, 42),
            text_primary: colorref(248, 250, 252),
            text_secondary: colorref(161, 161, 170),
            accent: colorref(245, 158, 11),
            is_light: false,
        },
        "light" => WinThemePalette {
            window_bg: colorref(248, 250, 252),
            tabbar_bg: colorref(226, 232, 240),
            sidebar_bg: colorref(241, 245, 249),
            list_bg: colorref(255, 255, 255),
            stage_bg: colorref(4, 6, 10),
            control_bg: colorref(226, 232, 240),
            hud_bg: colorref(17, 24, 39),
            card_sel_bg: colorref(37, 99, 235),
            text_primary: colorref(15, 23, 42),
            text_secondary: colorref(71, 85, 105),
            accent: colorref(37, 99, 235),
            is_light: true,
        },
        _ => WinThemePalette {
            window_bg: colorref(9, 11, 17),
            tabbar_bg: colorref(12, 18, 32),
            sidebar_bg: colorref(14, 18, 28),
            list_bg: colorref(18, 23, 35),
            stage_bg: colorref(4, 6, 10),
            control_bg: colorref(15, 23, 42),
            hud_bg: colorref(17, 24, 39),
            card_sel_bg: colorref(29, 78, 216),
            text_primary: colorref(248, 250, 252),
            text_secondary: colorref(148, 163, 184),
            accent: colorref(37, 99, 235),
            is_light: false,
        },
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RectI32 {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl RectI32 {
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < (self.x + self.w) && py >= self.y && py < (self.y + self.h)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct WorkspaceLayout {
    pub tab_bar: RectI32,
    pub sidebar: RectI32,
    pub channel_list: RectI32,
    pub video_stage: RectI32,
    pub control_bar: RectI32,
    pub epg_panel: Option<RectI32>,
    pub hud_box: RectI32,
}

pub fn compute_workspace_layout(
    client_w: i32,
    client_h: i32,
    fullscreen: bool,
    show_epg: bool,
) -> WorkspaceLayout {
    if fullscreen {
        let w = client_w.max(240);
        let h = client_h.max(160);
        let bar_h = if h < 320 { 42 } else { 52 };
        let bar_pad_x = if w < 560 { 8 } else { 24 };
        let bar_pad_b = if h < 320 { 6 } else { 16 };
        let hud_w = (w - 32).clamp(200, 356);
        let hud_h = (h - bar_h - 32).clamp(80, 158);
        return WorkspaceLayout {
            tab_bar: RectI32 { x: 0, y: 0, w: 0, h: 0 },
            sidebar: RectI32 { x: 0, y: 0, w: 0, h: 0 },
            channel_list: RectI32 { x: 0, y: 0, w: 0, h: 0 },
            video_stage: RectI32 { x: 0, y: 0, w, h },
            control_bar: RectI32 {
                x: bar_pad_x,
                y: (h - bar_h - bar_pad_b).max(0),
                w: (w - bar_pad_x * 2).max(200),
                h: bar_h,
            },
            epg_panel: None,
            hud_box: RectI32 {
                x: (w - hud_w - 16).max(8),
                y: 12,
                w: hud_w,
                h: hud_h,
            },
        };
    }

    let w = client_w.max(640);
    let h = client_h.max(420);

    let tab_h = 36;
    let body_h = (h - tab_h).max(240);
    let sidebar_w = 210;
    let channels_w = 310;
    let epg_w = if show_epg && w >= 1180 { 320 } else { 0 };
    let control_h = 56;
    let stage_x = sidebar_w + channels_w;
    let stage_w = (w - stage_x - epg_w).max(240);
    let stage_h = (body_h - control_h).max(180);

    WorkspaceLayout {
        tab_bar: RectI32 {
            x: 0,
            y: 0,
            w,
            h: tab_h,
        },
        sidebar: RectI32 {
            x: 0,
            y: tab_h,
            w: sidebar_w,
            h: body_h,
        },
        channel_list: RectI32 {
            x: sidebar_w,
            y: tab_h,
            w: channels_w,
            h: body_h,
        },
        video_stage: RectI32 {
            x: stage_x,
            y: tab_h,
            w: stage_w,
            h: stage_h,
        },
        control_bar: RectI32 {
            x: stage_x,
            y: tab_h + stage_h,
            w: stage_w,
            h: control_h,
        },
        epg_panel: if epg_w > 0 {
            Some(RectI32 {
                x: stage_x + stage_w,
                y: tab_h,
                w: epg_w,
                h: body_h,
            })
        } else {
            None
        },
        hud_box: RectI32 {
            x: stage_x + (stage_w - 368).max(12),
            y: tab_h + 10,
            w: 356,
            h: 158,
        },
    }
}

/// Converts 4-byte big-endian AVCC/HVCC length-prefixed NAL units emitted by `ferrite-media`
/// into Annex-B (`00 00 00 01`) access units expected by Windows Media Foundation MFTs.
#[allow(dead_code)]
pub fn avcc_to_annex_b(parameter_sets: &[Vec<u8>], avcc_hvcc: &[u8], prepend_ps: bool) -> Vec<u8> {
    let ps_bytes: usize = if prepend_ps {
        parameter_sets.iter().map(|p| 4 + p.len()).sum()
    } else {
        0
    };
    let mut out = Vec::with_capacity(ps_bytes + avcc_hvcc.len());
    if prepend_ps {
        for ps in parameter_sets {
            out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
            out.extend_from_slice(ps);
        }
    }
    let mut pos = 0usize;
    while pos + 4 <= avcc_hvcc.len() {
        let len = u32::from_be_bytes([
            avcc_hvcc[pos],
            avcc_hvcc[pos + 1],
            avcc_hvcc[pos + 2],
            avcc_hvcc[pos + 3],
        ]) as usize;
        pos += 4;
        if len == 0 || pos + len > avcc_hvcc.len() {
            break;
        }
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        out.extend_from_slice(&avcc_hvcc[pos..pos + len]);
        pos += len;
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarFilter {
    All,
    Favorites,
    Group(String),
}

#[derive(Debug, Clone, Default)]
pub struct WinPlaybackHud {
    pub engine_label: String,
    pub video_summary: String,
    pub audio_summary: String,
    pub hdr_format: String,
    pub decode_badge: String,
    pub decoder_name: String,
    pub network_badge: String,
    pub active_subtitle: String,
    pub subtitle_track_index: Option<usize>,
    pub subtitle_tracks_count: usize,
    pub active_route_index: usize,
    pub audio_codec_name: String,
    pub audio_channels: String,
    pub audio_sample_rate: u32,
    pub audio_track_index: usize,
    pub fps: f64,
    pub bit_depth: u8,
    pub rate: f32,
    pub buffered_ms: f64,
    pub bitrate_mbps: f64,
    pub ts_packets: u64,
    pub cc_errors: u64,
    pub dropped_frames: u64,
    pub cpu_percent: f32,
    pub memory_mb: f64,
    pub vram_mb: Option<f64>,
    pub startup_ms: Option<u64>,
    pub status_banner: Option<String>,
}

pub struct WinAppState {
    pub store: std::sync::Arc<std::sync::Mutex<CatalogStore>>,
    pub cast_manager: CastManager,
    pub discovered_cast_devices: Vec<CastDevice>,
    pub cast_cursor: usize,
    pub smart_router: SmartRouter,
    pub mcp_server: Option<ferrite_core::McpServer>,
    pub mcp_enabled: bool,
    pub mcp_allow_lan: bool,
    pub mcp_auth_enabled: bool,
    pub mcp_auth_token: String,
    pub mcp_port: u16,
    pub mcp_endpoint: String,
    pub send_to_tv_server: Option<SendToTvServer>,
    pub send_to_tv_enabled: bool,
    pub send_to_tv_port: u16,
    pub workspace_mode: WorkspaceMode,
    pub engine_preference: String,
    pub hdr_preference: String,
    pub decode_mode: String,
    pub audio_output_mode: String,
    pub upscaling_mode: String,
    pub theme_mode: String,
    pub pip_enabled: bool,
    pub is_pip_mini: bool,
    pub preview_enabled: bool,
    pub skip_intro_mode: String,
    pub parental_controls_enabled: bool,
    pub parental_max_rating: String,
    pub background_play_offscreen: bool,
    pub paused_for_offscreen: bool,
    pub subtitles_enabled: bool,
    pub subtitle_delay_ms: i32,
    pub subtitle_scale: f32,
    pub subtitle_bg_opacity: f32,
    pub subtitle_color: String,
    pub subtitle_style: String,
    pub subtitle_font_family: String,
    pub subtitle_bold: bool,
    pub subtitle_position: String,
    pub ip_stack_mode: String,
    pub smart_routing_enabled: bool,
    pub proxy_mode: String,
    pub proxy_url: String,
    pub no_proxy: String,

    pub playlists: Vec<PlaylistSummary>,
    pub selected_playlist_id: Option<i64>,
    pub groups: Vec<GroupSummary>,
    pub filter: SidebarFilter,
    pub search_query: String,
    pub is_searching: bool,
    pub channels: Vec<ChannelRecord>,
    pub media_items: Vec<MediaItemRecord>,
    pub tv_guide_rows: Vec<TvGuideChannelRow>,
    pub shares: Vec<MediaShareRecord>,
    pub plugins: Vec<PluginRecord>,
    pub active_media_title: Option<String>,
    pub channel_scroll: usize,
    pub selected_channel_id: Option<i64>,
    pub active_routes: Vec<StreamRoute>,
    pub active_route_idx: usize,
    pub now_playing: HashMap<i64, NowPlayingItem>,
    pub schedule: Vec<ChannelProgrammeRecord>,

    pub is_playing: bool,
    pub is_fullscreen: bool,
    pub is_multiview: bool,
    pub focused_slot: usize,
    pub show_epg: bool,
    pub show_hud: bool,
    pub hud: WinPlaybackHud,
}

#[derive(Debug, Clone)]
pub enum WinMcpEffect {
    StartRoutes {
        routes: Vec<StreamRoute>,
        preferred_idx: usize,
        smart_probe: bool,
    },
    StartStream(StreamRoute),
    SetPaused(bool),
    StopStream,
    SelectAudioTrack(usize),
    SelectSubtitleTrack(Option<usize>),
    SetSubtitleDelayMs(i32),
    SetEnginePreference(String),
    SetHdrPreference(String),
    SetDecodeMode(String),
    SetNetworkPolicy(NetworkPolicy),
    ImportM3uUrl {
        name: String,
        url: String,
        epg_url: Option<String>,
    },
    ImportXtream {
        name: String,
        server_url: String,
        username: String,
        password: String,
    },
    SyncEpgUrl(String),
}

impl WinAppState {
    pub fn open(db_path: Option<&Path>) -> Result<Self, String> {
        let raw_store = match db_path {
            Some(p) => CatalogStore::open(p).map_err(|e| e.to_string())?,
            None => CatalogStore::open_in_memory().map_err(|e| e.to_string())?,
        };
        let settings = raw_store.get_settings().unwrap_or_default();
        // Older versions persisted the default as enabled. Only a local toggle may start reception.
        if settings.send_to_tv_enabled
            && raw_store.set_setting("send_to_tv_enabled", "false").is_err()
        {
            eprintln!("Send to TV is off. Could not save this setting.");
        }
        let store = std::sync::Arc::new(std::sync::Mutex::new(raw_store));

        let mut s = Self {
            store,
            cast_manager: CastManager::new(),
            discovered_cast_devices: Vec::new(),
            cast_cursor: 0,
            smart_router: SmartRouter::new(),
            mcp_server: None,
            mcp_enabled: false,
            mcp_allow_lan: settings.mcp_allow_lan,
            mcp_auth_enabled: settings.mcp_auth_enabled,
            mcp_auth_token: settings.mcp_auth_token.unwrap_or_default(),
            mcp_port: settings.mcp_port,
            mcp_endpoint: format!("http://127.0.0.1:{}/mcp", settings.mcp_port),
            send_to_tv_server: None,
            send_to_tv_enabled: false,
            send_to_tv_port: settings.send_to_tv_port,
            workspace_mode: WorkspaceMode::LiveTv,
            engine_preference: settings.engine_preference,
            hdr_preference: settings.hdr_preference,
            decode_mode: settings.decode_mode,
            audio_output_mode: settings.audio_output_mode,
            upscaling_mode: settings.upscaling_mode,
            theme_mode: settings.theme_mode,
            pip_enabled: settings.pip_enabled,
            is_pip_mini: false,
            preview_enabled: settings.preview_enabled,
            skip_intro_mode: settings.skip_intro_mode,
            parental_controls_enabled: settings.parental_controls_enabled,
            parental_max_rating: settings.parental_max_rating,
            background_play_offscreen: settings.background_play_offscreen,
            paused_for_offscreen: false,
            subtitles_enabled: settings.subtitles_enabled,
            subtitle_delay_ms: settings.subtitle_delay_ms as i32,
            subtitle_scale: settings.subtitle_scale,
            subtitle_bg_opacity: settings.subtitle_bg_opacity,
            subtitle_color: settings.subtitle_color,
            subtitle_style: settings.subtitle_style,
            subtitle_font_family: settings.subtitle_font_family,
            subtitle_bold: settings.subtitle_bold,
            subtitle_position: settings.subtitle_position,
            ip_stack_mode: settings.ip_stack_mode,
            smart_routing_enabled: settings.smart_routing_enabled,
            proxy_mode: settings.proxy_mode,
            proxy_url: settings.proxy_url.unwrap_or_default(),
            no_proxy: settings.no_proxy,
            playlists: Vec::new(),
            selected_playlist_id: None,
            groups: Vec::new(),
            filter: SidebarFilter::All,
            search_query: String::new(),
            is_searching: false,
            channels: Vec::new(),
            media_items: Vec::new(),
            tv_guide_rows: Vec::new(),
            shares: Vec::new(),
            plugins: Vec::new(),
            active_media_title: None,
            channel_scroll: 0,
            selected_channel_id: None,
            active_routes: Vec::new(),
            active_route_idx: 0,
            now_playing: HashMap::new(),
            schedule: Vec::new(),
            is_playing: false,
            is_fullscreen: false,
            is_multiview: false,
            focused_slot: 0,
            show_epg: true,
            show_hud: settings.show_diagnostics_hud,
            hud: WinPlaybackHud {
                engine_label: "IDLE".to_string(),
                rate: 1.0,
                ..Default::default()
            },
        };
        s.reload_all();
        if settings.mcp_enabled {
            s.set_mcp_enabled(true);
        }
        Ok(s)
    }

    pub fn network_policy(&self) -> NetworkPolicy {
        NetworkPolicy::from_settings_fields(
            &self.ip_stack_mode,
            self.smart_routing_enabled,
            &self.proxy_mode,
            &self.proxy_url,
            &self.no_proxy,
        )
    }

    pub fn unix_now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    pub fn probe_url(url: &str) -> EngineRoute {
        probe_stream(url, None, &[])
    }

    pub fn toggle_mcp_server(&mut self) {
        self.set_mcp_enabled(!self.mcp_enabled);
    }

    pub fn set_mcp_enabled(&mut self, enabled: bool) {
        if !enabled {
            if let Some(mut srv) = self.mcp_server.take() {
                srv.stop();
            }
            self.mcp_enabled = false;
            if let Ok(guard) = self.store.lock() {
                let _ = guard.set_setting("mcp_enabled", "false");
            }
            self.hud.status_banner = Some("MCP Server stopped".to_string());
            return;
        }

        if let Some(mut prev) = self.mcp_server.take() {
            prev.stop();
        }
        match ferrite_core::McpServer::start_with_shared_store_and_cast(
            std::sync::Arc::clone(&self.store),
            self.cast_manager.clone(),
            self.mcp_port,
            self.mcp_allow_lan,
        ) {
            Ok(srv) => {
                self.mcp_port = srv.port();
                self.mcp_endpoint = srv.endpoint_url();
                if let Some(tok) = srv.auth_token() {
                    self.mcp_auth_token = tok;
                }
                self.mcp_enabled = true;
                self.mcp_server = Some(srv);
                if let Ok(guard) = self.store.lock() {
                    let _ = guard.set_setting("mcp_enabled", "true");
                }
                self.hud.status_banner =
                    Some(format!("MCP Server active at {}", self.mcp_endpoint));
            }
            Err(err) => {
                self.mcp_enabled = false;
                self.hud.status_banner = Some(err);
            }
        }
    }

    pub fn set_mcp_allow_lan(&mut self, allow_lan: bool) {
        if self.mcp_allow_lan == allow_lan {
            return;
        }
        self.mcp_allow_lan = allow_lan;
        if let Ok(guard) = self.store.lock() {
            let _ = guard.set_setting("mcp_allow_lan", if allow_lan { "true" } else { "false" });
            if allow_lan {
                if let Ok(tok) = guard.ensure_mcp_auth_token() {
                    self.mcp_auth_token = tok;
                }
            }
        }
        if self.mcp_enabled {
            self.set_mcp_enabled(true);
        }
    }

    pub fn set_mcp_auth_enabled(&mut self, enabled: bool) {
        self.mcp_auth_enabled = enabled;
        if let Ok(guard) = self.store.lock() {
            let _ = guard.set_setting("mcp_auth_enabled", if enabled { "true" } else { "false" });
            if enabled {
                if let Ok(tok) = guard.ensure_mcp_auth_token() {
                    self.mcp_auth_token = tok;
                }
            }
        }
    }

    pub fn regenerate_mcp_auth_token(&mut self) -> String {
        if let Ok(guard) = self.store.lock() {
            if let Ok(tok) = guard.regenerate_mcp_auth_token() {
                self.mcp_auth_token = tok.clone();
                return tok;
            }
        }
        self.mcp_auth_token.clone()
    }

    pub fn set_send_to_tv_enabled(&mut self, enabled: bool, inbox_dir: std::path::PathBuf) {
        if !enabled {
            if let Some(mut srv) = self.send_to_tv_server.take() {
                srv.stop();
            }
            self.send_to_tv_enabled = false;
            if let Ok(guard) = self.store.lock() {
                let _ = guard.set_setting("send_to_tv_enabled", "false");
            }
            self.hud.status_banner = Some("Send to TV Server stopped".to_string());
            return;
        }
        if let Some(mut prev) = self.send_to_tv_server.take() {
            prev.stop();
        }
        match SendToTvServer::start(
            std::sync::Arc::clone(&self.store),
            self.send_to_tv_port,
            inbox_dir,
            "Ferrite Windows".to_string(),
        ) {
            Ok(srv) => {
                self.send_to_tv_port = srv.port();
                self.send_to_tv_enabled = true;
                self.send_to_tv_server = Some(srv);
                if let Ok(guard) = self.store.lock() {
                    let _ = guard.set_setting("send_to_tv_enabled", "true");
                }
                self.hud.status_banner = Some(format!(
                    "Send to TV active on :{}",
                    self.send_to_tv_port
                ));
            }
            Err(err) => {
                self.send_to_tv_enabled = false;
                self.hud.status_banner = Some(err);
            }
        }
    }

    pub fn poll_send_to_tv_commands(&mut self) -> Vec<SendToTvCommand> {
        match &self.send_to_tv_server {
            Some(srv) => srv.poll_commands(),
            None => Vec::new(),
        }
    }

    pub fn reload_all(&mut self) {
        if let Ok(guard) = self.store.lock() {
            self.playlists = guard.list_playlists().unwrap_or_default();
            self.groups = guard
                .list_groups(self.selected_playlist_id)
                .unwrap_or_default();
        }
        self.reload_channels();
        self.reload_now_playing();
        self.reload_schedule();
        self.reload_universal_lists();
    }

    pub fn reload_universal_lists(&mut self) {
        let now = Self::unix_now();
        let trimmed = self.search_query.trim();
        if let Ok(guard) = self.store.lock() {
            self.media_items = if !trimmed.is_empty() && self.workspace_mode == WorkspaceMode::Library {
                guard.search_media_items(trimmed, 250).unwrap_or_default()
            } else {
                guard
                    .list_media_items(None, None, false, false, 250)
                    .unwrap_or_default()
            };
            self.tv_guide_rows = guard
                .list_tv_guide_grid(
                    self.selected_playlist_id,
                    None,
                    now - 3600,
                    now + 12 * 3600,
                    now,
                    100,
                )
                .unwrap_or_default();
            self.shares = guard.list_media_shares().unwrap_or_default();
            self.plugins = guard.list_plugins().unwrap_or_default();
        }
    }

    fn cycle_str<'a>(opts: &'a [&'a str], cur: &str) -> &'a str {
        let pos = opts.iter().position(|o| *o == cur).unwrap_or(0);
        opts[(pos + 1) % opts.len()]
    }

    pub fn settings_rows(&self, mpv_ready: bool, backup_path_display: &str) -> Vec<String> {
        let mpv_tag = if mpv_ready { "libmpv ready" } else { "fallback" };
        vec![
            format!(
                "01. Send to TV Server (:{}, this session) : {}",
                self.send_to_tv_port,
                if self.send_to_tv_enabled { "ON" } else { "OFF" }
            ),
            "02. Send to TV — Discover LAN Peers & Push".to_string(),
            format!("03. Backup Export -> {}", backup_path_display),
            format!("04. Backup Restore <- {}", backup_path_display),
            format!(
                "05. Player Engine : {} ({})",
                self.engine_preference.to_uppercase(),
                mpv_tag
            ),
            format!("06. Video Decode : {}", self.decode_mode.to_uppercase()),
            format!(
                "07. Background / Off-Screen Play : {}",
                if self.background_play_offscreen { "ON" } else { "OFF" }
            ),
            format!(
                "08. Picture-in-Picture (PiP) : {}",
                if self.pip_enabled { "ON" } else { "OFF" }
            ),
            format!(
                "09. Audio Output : {}{}",
                self.audio_output_mode.to_uppercase(),
                match self.audio_output_mode.as_str() {
                    "passthrough" => " (IEC 61937 HDMI)",
                    "surround" => " (5.1/7.1 Bed)",
                    _ => "",
                }
            ),
            format!(
                "10. Preview Thumbnails : {}",
                if self.preview_enabled { "ON" } else { "OFF" }
            ),
            format!("11. Theme : {}", self.theme_mode.to_uppercase()),
            format!(
                "12. Video Upscaling : {}",
                self.upscaling_mode.to_uppercase()
            ),
            format!(
                "13. Skip Intros (IntroDB) : {}",
                self.skip_intro_mode.to_uppercase()
            ),
            format!("14. HDR Preference : {}", self.hdr_preference.to_uppercase()),
            format!(
                "15. Subtitles : {}",
                if self.subtitles_enabled { "ON" } else { "OFF" }
            ),
            format!(
                "16. Parental Controls : {} ({})",
                if self.parental_controls_enabled { "ON" } else { "OFF" },
                self.parental_max_rating.to_uppercase()
            ),
            "17. Cloud Sync (WebDAV) : Push Library".to_string(),
            "18. Cloud Sync (WebDAV) : Pull Library".to_string(),
            format!("19. Network IP Stack : {}", self.ip_stack_mode.to_uppercase()),
            format!("20. Proxy Routing : {}", self.proxy_mode.to_uppercase()),
            format!(
                "21. MCP Server (:{}) : {}",
                self.mcp_port,
                if self.mcp_enabled { "ON" } else { "OFF" }
            ),
            format!(
                "22. MCP Bearer Auth : {}{}",
                if self.mcp_auth_enabled || self.mcp_allow_lan {
                    "ON"
                } else {
                    "OFF (opt-in)"
                },
                if self.mcp_allow_lan { " (LAN enforced)" } else { "" }
            ),
            format!(
                "23. MCP Bearer Token (click to rotate) : {}",
                if self.mcp_auth_token.is_empty() {
                    "(not generated)".to_string()
                } else {
                    ferrite_core::mask_secret_token(&self.mcp_auth_token)
                }
            ),
            format!(
                "24. Codec Policy : DV P5/P8 (P7->HDR10) · AC-4 Passthrough · VVC={} · Patent-HDR={}",
                if ferrite_media::VVC_ENABLED { "ON" } else { "OFF" },
                if ferrite_media::PATENT_HDR_ENABLED { "ON" } else { "OFF" }
            ),
            "25. Engine Core : Rust SIMD (memchr/Symphonia/quick-xml/flate2/serde_json) + libmpv-2.dll".to_string(),
            "26. Privacy : Free & Open Source · Zero Telemetry".to_string(),
            format!("27. Subtitle Color : {}", self.subtitle_color),
            format!("28. Subtitle Style : {}", self.subtitle_style.to_uppercase()),
            format!("29. Subtitle Font : {}", self.subtitle_font_family.to_uppercase()),
            format!(
                "30. Subtitle Bold : {}",
                if self.subtitle_bold { "ON" } else { "OFF" }
            ),
            format!(
                "31. Subtitle Size : {:.0}%",
                self.subtitle_scale * 100.0
            ),
            format!(
                "32. Subtitle Position : {}",
                self.subtitle_position.to_uppercase()
            ),
        ]
    }

    pub fn reload_settings_from_store(&mut self) {
        let Ok(settings) = self.store.lock().and_then(|g| g.get_settings().map_err(|_| std::sync::PoisonError::new(g))) else {
            return;
        };
        self.engine_preference = settings.engine_preference;
        self.hdr_preference = settings.hdr_preference;
        self.decode_mode = settings.decode_mode;
        self.audio_output_mode = settings.audio_output_mode;
        self.upscaling_mode = settings.upscaling_mode;
        self.theme_mode = settings.theme_mode;
        self.pip_enabled = settings.pip_enabled;
        self.preview_enabled = settings.preview_enabled;
        self.skip_intro_mode = settings.skip_intro_mode;
        self.parental_controls_enabled = settings.parental_controls_enabled;
        self.parental_max_rating = settings.parental_max_rating;
        self.background_play_offscreen = settings.background_play_offscreen;
        self.subtitles_enabled = settings.subtitles_enabled;
        self.subtitle_delay_ms = settings.subtitle_delay_ms as i32;
        self.subtitle_scale = settings.subtitle_scale;
        self.subtitle_bg_opacity = settings.subtitle_bg_opacity;
        self.subtitle_color = settings.subtitle_color;
        self.subtitle_style = settings.subtitle_style;
        self.subtitle_font_family = settings.subtitle_font_family;
        self.subtitle_bold = settings.subtitle_bold;
        self.subtitle_position = settings.subtitle_position;
        self.ip_stack_mode = settings.ip_stack_mode;
        self.smart_routing_enabled = settings.smart_routing_enabled;
        self.proxy_mode = settings.proxy_mode;
        self.proxy_url = settings.proxy_url.unwrap_or_default();
        self.no_proxy = settings.no_proxy;
        self.show_hud = settings.show_diagnostics_hud;
    }

    pub fn activate_settings_row(
        &mut self,
        idx: usize,
        backup_path: &Path,
        inbox_dir: &Path,
    ) -> Option<String> {
        let msg = match idx {
            0 => {
                self.set_send_to_tv_enabled(!self.send_to_tv_enabled, inbox_dir.to_path_buf());
                if self.send_to_tv_enabled {
                    format!("Send to TV Server ON (:{})", self.send_to_tv_port)
                } else {
                    "Send to TV Server OFF".to_string()
                }
            }
            1 => {
                let peers = discover_ferrite_peers(500);
                if let Some(peer) = peers.first() {
                    let url = self
                        .active_routes
                        .get(self.active_route_idx)
                        .map(|r| r.url.clone())
                        .unwrap_or_default();
                    let title = self
                        .active_media_title
                        .clone()
                        .or_else(|| {
                            self.selected_channel_id
                                .and_then(|cid| self.channels.iter().find(|c| c.id == cid))
                                .map(|c| c.name.clone())
                        })
                        .unwrap_or_else(|| "Ferrite Stream".to_string());
                    if url.is_empty() {
                        format!("Found {} TV peer(s) — play media first", peers.len())
                    } else {
                        let mut payload = String::from("{\"url\":");
                        ferrite_core::json::push_json_str(&mut payload, &url);
                        payload.push_str(",\"title\":");
                        ferrite_core::json::push_json_str(&mut payload, &title);
                        payload.push_str(",\"positionMs\":0}");
                        let res = self
                            .store
                            .lock()
                            .map_err(|e| e.to_string())
                            .and_then(|g| push_payload_to_tv(&g, &peer.endpoint_url, &payload));
                        match res {
                            Ok(_) => format!("Sent '{}' to {}", title, peer.name),
                            Err(e) => format!("Send to TV error: {}", e),
                        }
                    }
                } else {
                    "No LAN Ferrite TV peers discovered".to_string()
                }
            }
            2 => match self.store.lock() {
                Ok(g) => match g.export_backup_to_file(backup_path) {
                    Ok(n) => format!("Backup exported ({} bytes)", n),
                    Err(e) => format!("Backup export error: {}", e),
                },
                Err(e) => format!("Store lock error: {}", e),
            },
            3 => {
                let res = self
                    .store
                    .lock()
                    .map_err(|e| e.to_string())
                    .and_then(|mut g| g.import_backup_from_file(backup_path, true).map_err(|e| e.to_string()));
                match res {
                    Ok(sum) => {
                        self.reload_settings_from_store();
                        self.reload_all();
                        format!(
                            "Restored {} playlists, {} shares, {} items",
                            sum.playlists_restored, sum.shares_restored, sum.media_items_restored
                        )
                    }
                    Err(e) => format!("Backup restore error: {}", e),
                }
            }
            4 => {
                let next = Self::cycle_str(&["auto", "rust", "native", "mpv"], &self.engine_preference);
                self.engine_preference = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("engine_preference", next);
                }
                format!("Player Engine: {}", next.to_uppercase())
            }
            5 => {
                let next = Self::cycle_str(&["auto", "hardware", "software"], &self.decode_mode);
                self.decode_mode = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("decode_mode", next);
                }
                format!("Video Decode: {}", next.to_uppercase())
            }
            6 => {
                self.background_play_offscreen = !self.background_play_offscreen;
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting(
                        "background_play_offscreen",
                        if self.background_play_offscreen { "true" } else { "false" },
                    );
                }
                format!(
                    "Background Play: {}",
                    if self.background_play_offscreen { "ON" } else { "OFF" }
                )
            }
            7 => {
                self.pip_enabled = !self.pip_enabled;
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("pip_enabled", if self.pip_enabled { "true" } else { "false" });
                }
                format!("PiP: {}", if self.pip_enabled { "ON" } else { "OFF" })
            }
            8 => {
                let next = Self::cycle_str(
                    &["auto", "stereo", "surround", "passthrough", "spatial"],
                    &self.audio_output_mode,
                );
                self.audio_output_mode = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("audio_output_mode", next);
                }
                format!("Audio Output: {}", next.to_uppercase())
            }
            9 => {
                self.preview_enabled = !self.preview_enabled;
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting(
                        "preview_enabled",
                        if self.preview_enabled { "true" } else { "false" },
                    );
                }
                format!("Preview: {}", if self.preview_enabled { "ON" } else { "OFF" })
            }
            10 => {
                let next = Self::cycle_str(&["dark_cinema", "amoled_black", "light"], &self.theme_mode);
                self.theme_mode = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("theme_mode", next);
                }
                format!("Theme: {}", next.to_uppercase())
            }
            11 => {
                let next = Self::cycle_str(&["off", "lanczos", "ai_cas"], &self.upscaling_mode);
                self.upscaling_mode = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("upscaling_mode", next);
                }
                format!("Video Upscaling: {}", next.to_uppercase())
            }
            12 => {
                let next = Self::cycle_str(&["button", "auto", "off"], &self.skip_intro_mode);
                self.skip_intro_mode = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("skip_intro_mode", next);
                }
                format!("Skip Intros: {}", next.to_uppercase())
            }
            13 => {
                let next = Self::cycle_str(
                    &["auto", "dolby_vision", "hdr10", "hlg", "sdr"],
                    &self.hdr_preference,
                );
                self.hdr_preference = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("hdr_preference", next);
                }
                format!("HDR Preference: {}", next.to_uppercase())
            }
            14 => {
                self.subtitles_enabled = !self.subtitles_enabled;
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting(
                        "subtitles_enabled",
                        if self.subtitles_enabled { "true" } else { "false" },
                    );
                }
                format!("Subtitles: {}", if self.subtitles_enabled { "ON" } else { "OFF" })
            }
            15 => {
                if !self.parental_controls_enabled {
                    self.parental_controls_enabled = true;
                } else {
                    let next = Self::cycle_str(
                        &["unrestricted", "R", "PG-13", "PG", "G"],
                        &self.parental_max_rating,
                    );
                    self.parental_max_rating = next.to_string();
                    if next == "unrestricted" {
                        self.parental_controls_enabled = false;
                    }
                }
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting(
                        "parental_controls_enabled",
                        if self.parental_controls_enabled { "true" } else { "false" },
                    );
                    let _ = g.set_setting("parental_max_rating", &self.parental_max_rating);
                }
                format!(
                    "Parental Controls: {} ({})",
                    if self.parental_controls_enabled { "ON" } else { "OFF" },
                    self.parental_max_rating.to_uppercase()
                )
            }
            16 => match self.store.lock() {
                Ok(g) => match push_cloud_sync(&g) {
                    Ok(m) => format!("Cloud Sync Push: {}", m),
                    Err(e) => format!("Cloud Sync Push error: {}", e),
                },
                Err(e) => format!("Store lock error: {}", e),
            },
            17 => match self.store.lock() {
                Ok(mut g) => match pull_cloud_sync(&mut g) {
                    Ok(sum) => format!("Cloud Sync Pull: {} items", sum.media_items_restored),
                    Err(e) => format!("Cloud Sync Pull error: {}", e),
                },
                Err(e) => format!("Store lock error: {}", e),
            },
            18 => {
                let next = Self::cycle_str(
                    &["auto", "prefer_ipv6", "prefer_ipv4", "ipv4_only", "ipv6_only"],
                    &self.ip_stack_mode,
                );
                self.ip_stack_mode = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("ip_stack_mode", next);
                }
                format!("IP Stack: {}", next.to_uppercase())
            }
            19 => {
                let next = Self::cycle_str(&["off", "smart", "all"], &self.proxy_mode);
                self.proxy_mode = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("proxy_mode", next);
                }
                format!("Proxy Mode: {}", next.to_uppercase())
            }
            20 => {
                self.toggle_mcp_server();
                format!("MCP Server: {}", if self.mcp_enabled { "ON" } else { "OFF" })
            }
            21 => {
                if self.mcp_allow_lan {
                    "MCP Bearer Auth stays ON while LAN access is enabled".to_string()
                } else {
                    self.set_mcp_auth_enabled(!self.mcp_auth_enabled);
                    format!(
                        "MCP Bearer Auth: {}",
                        if self.mcp_auth_enabled { "ON" } else { "OFF" }
                    )
                }
            }
            22 => {
                let tok = self.regenerate_mcp_auth_token();
                format!(
                    "Rotated MCP Bearer token: {}",
                    ferrite_core::mask_secret_token(&tok)
                )
            }
            26 => {
                let next = Self::cycle_str(
                    &["#FFFFFF", "#FFE042", "#66E8FF", "#7DFF8C", "#FFAD42", "#FF85E8"],
                    &self.subtitle_color,
                );
                self.subtitle_color = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("subtitle_color", next);
                }
                format!("Subtitle Color: {}", next)
            }
            27 => {
                let next = Self::cycle_str(
                    &["boxed", "outline", "shadow", "cinema"],
                    &self.subtitle_style,
                );
                self.subtitle_style = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("subtitle_style", next);
                }
                format!("Subtitle Style: {}", next.to_uppercase())
            }
            28 => {
                let next = Self::cycle_str(
                    &["system", "sans", "serif", "mono"],
                    &self.subtitle_font_family,
                );
                self.subtitle_font_family = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("subtitle_font_family", next);
                }
                format!("Subtitle Font: {}", next.to_uppercase())
            }
            29 => {
                self.subtitle_bold = !self.subtitle_bold;
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting(
                        "subtitle_bold",
                        if self.subtitle_bold { "true" } else { "false" },
                    );
                }
                format!(
                    "Subtitle Bold: {}",
                    if self.subtitle_bold { "ON" } else { "OFF" }
                )
            }
            30 => {
                let next = if self.subtitle_scale < 0.9 {
                    1.0
                } else if self.subtitle_scale < 1.25 {
                    1.35
                } else if self.subtitle_scale < 1.6 {
                    1.7
                } else {
                    0.8
                };
                self.subtitle_scale = next;
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("subtitle_scale", &format!("{:.2}", next));
                }
                format!("Subtitle Size: {:.0}%", next * 100.0)
            }
            31 => {
                let next = Self::cycle_str(&["bottom", "middle", "top"], &self.subtitle_position);
                self.subtitle_position = next.to_string();
                if let Ok(g) = self.store.lock() {
                    let _ = g.set_setting("subtitle_position", next);
                }
                format!("Subtitle Position: {}", next.to_uppercase())
            }
            _ => return None,
        };
        Some(msg)
    }

    pub fn reload_channels(&mut self) {
        let trimmed = self.search_query.trim();
        if let Ok(guard) = self.store.lock() {
            self.channels = if !trimmed.is_empty() {
                guard.search_channels(trimmed, 300).unwrap_or_default()
            } else {
                match &self.filter {
                    SidebarFilter::All => guard
                        .list_channels(self.selected_playlist_id, None, false)
                        .unwrap_or_default(),
                    SidebarFilter::Favorites => guard
                        .list_channels(self.selected_playlist_id, None, true)
                        .unwrap_or_default(),
                    SidebarFilter::Group(grp) => guard
                        .list_channels(self.selected_playlist_id, Some(grp.as_str()), false)
                        .unwrap_or_default(),
                }
            };
        }
        if self.channel_scroll >= self.channels.len() {
            self.channel_scroll = 0;
        }
    }

    pub fn reload_now_playing(&mut self) {
        let now = Self::unix_now();
        if let Ok(guard) = self.store.lock() {
            if let Ok(entries) = guard.list_now_playing(self.selected_playlist_id, now) {
                self.now_playing.clear();
                for e in entries {
                    self.now_playing.insert(e.channel_id, e);
                }
            }
        }
    }

    pub fn reload_schedule(&mut self) {
        let Some(cid) = self.selected_channel_id else {
            self.schedule.clear();
            return;
        };
        let now = Self::unix_now();
        if let Ok(guard) = self.store.lock() {
            self.schedule = guard
                .list_channel_programmes(cid, now - 3 * 86_400, now + 2 * 86_400, now)
                .unwrap_or_default();
        }
    }

    pub fn select_channel_index(&mut self, idx: usize) -> Option<(ChannelRecord, StreamRoute)> {
        let ch = self.channels.get(idx)?.clone();
        self.activate_channel_record(ch, None)
    }

    pub fn select_channel_by_id(
        &mut self,
        cid: i64,
        route_override: Option<usize>,
    ) -> Option<(ChannelRecord, StreamRoute)> {
        let found = self
            .channels
            .iter()
            .find(|c| c.id == cid)
            .cloned()
            .or_else(|| {
                self.store
                    .lock()
                    .ok()
                    .and_then(|g| g.get_channel_by_id(cid).ok().flatten())
            })?;
        self.activate_channel_record(found, route_override)
    }

    fn activate_channel_record(
        &mut self,
        ch: ChannelRecord,
        route_override: Option<usize>,
    ) -> Option<(ChannelRecord, StreamRoute)> {
        self.selected_channel_id = Some(ch.id);
        self.active_routes = self
            .store
            .lock()
            .ok()
            .and_then(|g| g.get_channel_streams(ch.id).ok())
            .unwrap_or_default();
        if self.active_routes.is_empty() {
            self.active_routes.push(StreamRoute {
                url: ch.active_url.clone(),
                label: None,
                user_agent: ch.active_user_agent.clone(),
                referer: ch.active_referer.clone(),
            });
        }
        let r_idx = route_override
            .unwrap_or(ch.preferred_stream_idx)
            .min(self.active_routes.len().saturating_sub(1));
        self.active_route_idx = r_idx;
        self.is_playing = true;
        self.reload_schedule();

        let route = self.active_routes[r_idx].clone();
        Some((ch, route))
    }

    pub fn zap_relative(&mut self, delta: isize) -> Option<(ChannelRecord, StreamRoute)> {
        if self.channels.is_empty() {
            return None;
        }
        let cur_idx = self
            .selected_channel_id
            .and_then(|cid| self.channels.iter().position(|c| c.id == cid));
        let next_idx = match cur_idx {
            Some(i) => {
                let len = self.channels.len() as isize;
                (((i as isize + delta) % len + len) % len) as usize
            }
            None => 0,
        };
        self.select_channel_index(next_idx)
    }

    pub fn toggle_selected_favorite(&mut self) {
        let Some(cid) = self.selected_channel_id else {
            return;
        };
        if let Some(ch) = self.channels.iter_mut().find(|c| c.id == cid) {
            let next = !ch.is_favorite;
            if let Ok(guard) = self.store.lock() {
                let _ = guard.set_favorite(cid, next);
            }
            ch.is_favorite = next;
        }
        if self.filter == SidebarFilter::Favorites {
            self.reload_channels();
        }
    }

    pub fn poll_mcp_effects(&mut self) -> Vec<WinMcpEffect> {
        let raw_json = match &self.mcp_server {
            Some(srv) => srv.poll_commands_json(),
            None => return Vec::new(),
        };

        let mut effects = Vec::new();
        if raw_json != "[]" {
            if let Ok(parsed) = ferrite_core::json::parse_json(&raw_json) {
                if let Some(arr) = parsed.as_array() {
                    for item in arr {
                        let Some(obj) = item.as_object() else {
                            continue;
                        };
                        let Some(cmd) = obj.get("cmd").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        match cmd {
                            "play_channel" => {
                                if let Some(cid) =
                                    obj.get("channelId").and_then(|v| v.as_flexible_i64())
                                {
                                    let r_idx = obj
                                        .get("routeIndex")
                                        .and_then(|v| v.as_flexible_i64())
                                        .map(|i| i.max(0) as usize);
                                    if self.select_channel_by_id(cid, r_idx).is_some() {
                                        effects.push(WinMcpEffect::StartRoutes {
                                            routes: self.active_routes.clone(),
                                            preferred_idx: self.active_route_idx,
                                            smart_probe: r_idx.is_none(),
                                        });
                                    }
                                }
                            }
                            "playback_control" => {
                                match obj.get("action").and_then(|v| v.as_str()) {
                                    Some("play") => {
                                        self.is_playing = true;
                                        effects.push(WinMcpEffect::SetPaused(false));
                                    }
                                    Some("pause") => {
                                        self.is_playing = false;
                                        effects.push(WinMcpEffect::SetPaused(true));
                                    }
                                    Some("toggle_play_pause") => {
                                        self.is_playing = !self.is_playing;
                                        effects.push(WinMcpEffect::SetPaused(!self.is_playing));
                                    }
                                    Some("stop") => {
                                        self.is_playing = false;
                                        effects.push(WinMcpEffect::StopStream);
                                    }
                                    Some("next_channel") => {
                                        if self.zap_relative(1).is_some() {
                                            effects.push(WinMcpEffect::StartRoutes {
                                                routes: self.active_routes.clone(),
                                                preferred_idx: self.active_route_idx,
                                                smart_probe: true,
                                            });
                                        }
                                    }
                                    Some("previous_channel") => {
                                        if self.zap_relative(-1).is_some() {
                                            effects.push(WinMcpEffect::StartRoutes {
                                                routes: self.active_routes.clone(),
                                                preferred_idx: self.active_route_idx,
                                                smart_probe: true,
                                            });
                                        }
                                    }
                                    Some("return_to_live") => {
                                        if let Some(cid) = self.selected_channel_id {
                                            if self
                                                .select_channel_by_id(cid, Some(self.active_route_idx))
                                                .is_some()
                                            {
                                                effects.push(WinMcpEffect::StartRoutes {
                                                    routes: self.active_routes.clone(),
                                                    preferred_idx: self.active_route_idx,
                                                    smart_probe: false,
                                                });
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            "set_options" => {
                                let mut restart_needed = false;
                                if let Some(mv) =
                                    obj.get("multiViewEnabled").and_then(|v| v.as_bool())
                                {
                                    self.is_multiview = mv;
                                }
                                if let Some(slot) =
                                    obj.get("focusedSlot").and_then(|v| v.as_flexible_i64())
                                {
                                    self.focused_slot = slot.clamp(0, 3) as usize;
                                }
                                if let Some(hud) =
                                    obj.get("showDiagnosticsHud").and_then(|v| v.as_bool())
                                {
                                    self.show_hud = hud;
                                }
                                if let Some(epg) = obj.get("showEpg").and_then(|v| v.as_bool()) {
                                    self.show_epg = epg;
                                }
                                if let Some(eng_p) =
                                    obj.get("enginePreference").and_then(|v| v.as_str())
                                {
                                    self.engine_preference = eng_p.to_ascii_lowercase();
                                    if let Ok(guard) = self.store.lock() {
                                        let _ = guard.set_setting(
                                            "engine_preference",
                                            &self.engine_preference,
                                        );
                                    }
                                    effects.push(WinMcpEffect::SetEnginePreference(
                                        self.engine_preference.clone(),
                                    ));
                                    restart_needed = true;
                                }
                                if let Some(hdr_p) =
                                    obj.get("hdrPreference").and_then(|v| v.as_str())
                                {
                                    self.hdr_preference = hdr_p.to_string();
                                    if let Ok(guard) = self.store.lock() {
                                        let _ = guard.set_setting("hdr_preference", hdr_p);
                                    }
                                    effects.push(WinMcpEffect::SetHdrPreference(
                                        hdr_p.to_string(),
                                    ));
                                    restart_needed = true;
                                }
                                if let Some(dec_m) =
                                    obj.get("decodeMode").and_then(|v| v.as_str())
                                {
                                    self.decode_mode = dec_m.to_ascii_lowercase();
                                    if let Ok(guard) = self.store.lock() {
                                        let _ = guard.set_setting("decode_mode", &self.decode_mode);
                                    }
                                    effects.push(WinMcpEffect::SetDecodeMode(
                                        self.decode_mode.clone(),
                                    ));
                                    restart_needed = true;
                                }
                                if let Some(bg) = obj
                                    .get("backgroundPlayOffscreen")
                                    .and_then(|v| v.as_bool())
                                {
                                    self.background_play_offscreen = bg;
                                    if let Ok(guard) = self.store.lock() {
                                        let _ = guard.set_setting(
                                            "background_play_offscreen",
                                            if bg { "true" } else { "false" },
                                        );
                                    }
                                }
                                if let Some(sub_on) =
                                    obj.get("subtitlesEnabled").and_then(|v| v.as_bool())
                                {
                                    self.subtitles_enabled = sub_on;
                                    effects.push(WinMcpEffect::SelectSubtitleTrack(if sub_on {
                                        Some(0)
                                    } else {
                                        None
                                    }));
                                }
                                if let Some(sub_idx) = obj
                                    .get("subtitleTrackIndex")
                                    .and_then(|v| v.as_flexible_i64())
                                {
                                    let sel = if sub_idx < 0 {
                                        None
                                    } else {
                                        Some(sub_idx as usize)
                                    };
                                    self.subtitles_enabled = sel.is_some();
                                    effects.push(WinMcpEffect::SelectSubtitleTrack(sel));
                                }
                                if let Some(sub_d) =
                                    obj.get("subtitleDelayMs").and_then(|v| v.as_flexible_i64())
                                {
                                    self.subtitle_delay_ms = sub_d as i32;
                                    effects.push(WinMcpEffect::SetSubtitleDelayMs(
                                        self.subtitle_delay_ms,
                                    ));
                                }
                                if let Some(t_idx) =
                                    obj.get("audioTrackIndex").and_then(|v| v.as_flexible_i64())
                                {
                                    let idx = t_idx.max(0) as usize;
                                    self.hud.audio_track_index = idx;
                                    effects.push(WinMcpEffect::SelectAudioTrack(idx));
                                }
                                if let Some(r_idx) =
                                    obj.get("routeIndex").and_then(|v| v.as_flexible_i64())
                                {
                                    if let Some(cid) = self.selected_channel_id {
                                        if self
                                            .select_channel_by_id(cid, Some(r_idx.max(0) as usize))
                                            .is_some()
                                        {
                                            effects.push(WinMcpEffect::StartRoutes {
                                                routes: self.active_routes.clone(),
                                                preferred_idx: self.active_route_idx,
                                                smart_probe: false,
                                            });
                                        }
                                    }
                                    restart_needed = false;
                                }
                                if restart_needed && self.is_playing && !self.active_routes.is_empty()
                                {
                                    effects.push(WinMcpEffect::StartRoutes {
                                        routes: self.active_routes.clone(),
                                        preferred_idx: self.active_route_idx,
                                        smart_probe: false,
                                    });
                                }
                            }
                            "play_catchup" => {
                                if let Some(cu_url) =
                                    obj.get("catchupUrl").and_then(|v| v.as_str())
                                {
                                    self.is_playing = true;
                                    effects.push(WinMcpEffect::StartStream(StreamRoute {
                                        url: cu_url.to_string(),
                                        label: obj
                                            .get("title")
                                            .and_then(|v| v.as_str())
                                            .map(String::from),
                                        user_agent: None,
                                        referer: None,
                                    }));
                                }
                            }
                            "import_m3u_url" => {
                                if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
                                    let name = obj
                                        .get("name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("MCP Playlist")
                                        .to_string();
                                    let epg_url = obj
                                        .get("epgUrl")
                                        .and_then(|v| v.as_str())
                                        .map(String::from);
                                    effects.push(WinMcpEffect::ImportM3uUrl {
                                        name,
                                        url: url.to_string(),
                                        epg_url,
                                    });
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
                                        .unwrap_or("Xtream IPTV")
                                        .to_string();
                                    effects.push(WinMcpEffect::ImportXtream {
                                        name,
                                        server_url: srv.to_string(),
                                        username: usr.to_string(),
                                        password: pwd.to_string(),
                                    });
                                }
                            }
                            "sync_epg_url" => {
                                if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
                                    effects.push(WinMcpEffect::SyncEpgUrl(url.to_string()));
                                }
                            }
                            "reload_catalog" => {
                                self.reload_all();
                            }
                            "apply_settings" => {
                                if let Some(st) = obj.get("settings").and_then(|v| v.as_object()) {
                                    if let Some(hud) =
                                        st.get("showDiagnosticsHud").and_then(|v| v.as_bool())
                                    {
                                        self.show_hud = hud;
                                    }
                                    if let Some(eng_p) =
                                        st.get("enginePreference").and_then(|v| v.as_str())
                                    {
                                        self.engine_preference = eng_p.to_ascii_lowercase();
                                        effects.push(WinMcpEffect::SetEnginePreference(
                                            self.engine_preference.clone(),
                                        ));
                                    }
                                    if let Some(hdr_p) =
                                        st.get("hdrPreference").and_then(|v| v.as_str())
                                    {
                                        self.hdr_preference = hdr_p.to_string();
                                        effects.push(WinMcpEffect::SetHdrPreference(
                                            hdr_p.to_string(),
                                        ));
                                    }
                                    if let Some(dec_m) =
                                        st.get("decodeMode").and_then(|v| v.as_str())
                                    {
                                        self.decode_mode = dec_m.to_ascii_lowercase();
                                        effects.push(WinMcpEffect::SetDecodeMode(
                                            self.decode_mode.clone(),
                                        ));
                                    }
                                    if let Some(bg) = st
                                        .get("backgroundPlayOffscreen")
                                        .and_then(|v| v.as_bool())
                                    {
                                        self.background_play_offscreen = bg;
                                    }
                                    if let Some(sub_on) =
                                        st.get("subtitlesEnabled").and_then(|v| v.as_bool())
                                    {
                                        self.subtitles_enabled = sub_on;
                                        effects.push(WinMcpEffect::SelectSubtitleTrack(if sub_on {
                                            Some(0)
                                        } else {
                                            None
                                        }));
                                    }
                                    if let Some(sub_d) = st
                                        .get("subtitleDelayMs")
                                        .and_then(|v| v.as_flexible_i64())
                                    {
                                        self.subtitle_delay_ms = sub_d as i32;
                                        effects.push(WinMcpEffect::SetSubtitleDelayMs(
                                            self.subtitle_delay_ms,
                                        ));
                                    }
                                    if let Some(sub_sc) =
                                        st.get("subtitleScale").and_then(|v| v.as_f64())
                                    {
                                        self.subtitle_scale = (sub_sc as f32).clamp(0.6, 2.2);
                                    }
                                    if let Some(sub_op) =
                                        st.get("subtitleBgOpacity").and_then(|v| v.as_f64())
                                    {
                                        self.subtitle_bg_opacity = (sub_op as f32).clamp(0.0, 1.0);
                                    }
                                    if let Some(sub_col) =
                                        st.get("subtitleColor").and_then(|v| v.as_str())
                                    {
                                        self.subtitle_color = ferrite_core::normalize_subtitle_color(sub_col);
                                    }
                                    if let Some(sub_st) =
                                        st.get("subtitleStyle").and_then(|v| v.as_str())
                                    {
                                        self.subtitle_style = sub_st.to_ascii_lowercase();
                                    }
                                    if let Some(sub_ff) =
                                        st.get("subtitleFontFamily").and_then(|v| v.as_str())
                                    {
                                        self.subtitle_font_family = sub_ff.to_ascii_lowercase();
                                    }
                                    if let Some(sub_b) =
                                        st.get("subtitleBold").and_then(|v| v.as_bool())
                                    {
                                        self.subtitle_bold = sub_b;
                                    }
                                    if let Some(sub_pos) =
                                        st.get("subtitlePosition").and_then(|v| v.as_str())
                                    {
                                        self.subtitle_position = sub_pos.to_ascii_lowercase();
                                    }
                                    if let Some(tm) = st.get("themeMode").and_then(|v| v.as_str()) {
                                        self.theme_mode = tm.to_ascii_lowercase();
                                    }
                                    if let Some(ao) =
                                        st.get("audioOutputMode").and_then(|v| v.as_str())
                                    {
                                        self.audio_output_mode = ao.to_ascii_lowercase();
                                    }
                                    if let Some(um) =
                                        st.get("upscalingMode").and_then(|v| v.as_str())
                                    {
                                        self.upscaling_mode = um.to_ascii_lowercase();
                                    }
                                    if let Some(ip_m) =
                                        st.get("ipStackMode").and_then(|v| v.as_str())
                                    {
                                        self.ip_stack_mode = ip_m.to_string();
                                    }
                                    if let Some(sr) =
                                        st.get("smartRoutingEnabled").and_then(|v| v.as_bool())
                                    {
                                        self.smart_routing_enabled = sr;
                                    }
                                    if let Some(pm) = st.get("proxyMode").and_then(|v| v.as_str()) {
                                        self.proxy_mode = pm.to_string();
                                    }
                                    if let Some(pu) = st.get("proxyUrl").and_then(|v| v.as_str()) {
                                        self.proxy_url = pu.to_string();
                                    }
                                    if let Some(np) = st.get("noProxy").and_then(|v| v.as_str()) {
                                        self.no_proxy = np.to_string();
                                    }
                                    effects.push(WinMcpEffect::SetNetworkPolicy(
                                        self.network_policy(),
                                    ));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        // Push live telemetry snapshot back to MCP server
        if let Some(srv) = &self.mcp_server {
            let cur_ch = self
                .selected_channel_id
                .and_then(|cid| self.channels.iter().find(|c| c.id == cid));
            let mut snap = ferrite_core::McpPlayerSnapshot {
                is_playing: self.is_playing,
                is_muted: false,
                volume: 1.0,
                engine_preference: self.engine_preference.clone(),
                hdr_preference: self.hdr_preference.clone(),
                active_engine: self.hud.engine_label.clone(),
                is_multiview: self.is_multiview,
                focused_slot: self.focused_slot,
                show_diagnostics_hud: self.show_hud,
                show_epg: self.show_epg,
                current_channel_id: cur_ch.map(|c| c.id),
                current_channel_name: cur_ch.map(|c| c.name.clone()),
                current_group_name: cur_ch.map(|c| c.group_name.clone()),
                current_stream_url: self
                    .active_routes
                    .get(self.active_route_idx)
                    .map(|r| r.url.clone())
                    .or_else(|| cur_ch.map(|c| c.active_url.clone())),
                active_route_idx: self.active_route_idx,
                catchup_title: None,
                bitrate_mbps: self.hud.bitrate_mbps,
                resolution: if self.hud.video_summary.is_empty() {
                    None
                } else {
                    Some(self.hud.video_summary.clone())
                },
                hdr_format: if self.hud.hdr_format.is_empty() {
                    None
                } else {
                    Some(self.hud.hdr_format.clone())
                },
                audio_codec: if self.hud.audio_codec_name.is_empty() {
                    None
                } else {
                    Some(self.hud.audio_codec_name.clone())
                },
                audio_track_index: self.hud.audio_track_index,
            };
            let mut json = String::new();
            snap.to_json(&mut json);
            let _ = &mut snap;
            srv.update_player_status_json(&json);
        }

        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_layout_and_annex_b_conversion_and_channel_zapping_and_mcp_work() {
        let layout = compute_workspace_layout(1440, 900, false, true);
        assert_eq!(layout.sidebar.w, 210);
        assert_eq!(layout.channel_list.w, 310);
        assert!(layout.epg_panel.is_some());
        assert!(layout.video_stage.contains(700, 300));

        let fs_layout = compute_workspace_layout(1920, 1080, true, true);
        assert_eq!(fs_layout.video_stage.w, 1920);
        assert!(fs_layout.epg_panel.is_none());

        // AVCC -> Annex-B conversion for Media Foundation MFTs
        let sps = vec![0x67, 0x64, 0x00, 0x1F];
        let pps = vec![0x68, 0xEB, 0xE3, CB_TEST];
        let avcc = [0x00, 0x00, 0x00, 0x03, 0x65, 0x88, 0x84];
        let annex_b = avcc_to_annex_b(&[sps, pps], &avcc, true);
        assert_eq!(
            annex_b,
            vec![
                0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1F,
                0, 0, 0, 1, 0x68, 0xEB, 0xE3, 0xCB,
                0, 0, 0, 1, 0x65, 0x88, 0x84,
            ]
        );

        let mut app = WinAppState::open(None).expect("in-memory WinAppState");
        assert_eq!(app.decode_mode, "auto");
        assert!(!app.background_play_offscreen);
        assert!(!app.subtitles_enabled);
        assert_eq!(app.ip_stack_mode, "auto");
        assert!(app.smart_routing_enabled);

        app.proxy_mode = "smart".to_string();
        app.proxy_url = "socks5h://127.0.0.1:1080".to_string();
        let pol = app.network_policy();
        assert_eq!(pol.proxy_mode.as_code(), "smart");
        assert!(pol.proxy.is_some());

        app.store
            .lock()
            .unwrap()
            .import_playlist_text(
                None,
                "WinTest",
                None,
                "#EXTM3U\n#EXTINF:-1 group-title=\"News\",Channel A\nhttp://x.test/a.ts\n#EXTINF:-1 group-title=\"Sports\",Channel B\nhttp://x.test/b.ts\n",
            )
            .unwrap();
        app.reload_all();
        assert_eq!(app.channels.len(), 2);

        let (c0, r0) = app.zap_relative(1).unwrap();
        assert_eq!(c0.name, "Channel A");
        assert_eq!(r0.url, "http://x.test/a.ts");

        let (c1, _) = app.zap_relative(1).unwrap();
        assert_eq!(c1.name, "Channel B");

        let (c_wrap, _) = app.zap_relative(1).unwrap();
        assert_eq!(c_wrap.name, "Channel A");

        // Verify MCP toggle + shared CastManager on WinAppState
        app.mcp_port = 0; // ephemeral port for test
        app.set_mcp_enabled(true);
        assert!(app.mcp_enabled);
        assert!(app.mcp_port > 0);
        let added = app
            .cast_manager
            .add_manual_device(
                "Living Room TV",
                ferrite_core::CastProtocol::Dlna,
                "192.168.1.44:1400",
                1400,
            )
            .unwrap();
        assert_eq!(added.port, 1400);
        app.set_mcp_enabled(false);
        assert!(!app.mcp_enabled);
    }

    #[test]
    fn disk_catalog_never_starts_the_lan_receiver_on_open() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ferrite-startup-{nonce}"));
        std::fs::create_dir(&dir).unwrap();
        let db = dir.join("catalog.db");
        for saved in [None, Some("true"), Some("false")] {
            if let Some(value) = saved {
                CatalogStore::open(&db)
                    .unwrap()
                    .set_setting("send_to_tv_enabled", value)
                    .unwrap();
            }
            let app = WinAppState::open(Some(&db)).unwrap();
            assert!(!app.send_to_tv_enabled);
            assert!(app.send_to_tv_server.is_none());
            let settings = app.store.lock().unwrap().get_settings().unwrap();
            assert!(!settings.send_to_tv_enabled);
            assert!(!dir.join("inbox").exists());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn universal_settings_themes_backup_library_and_guide_work() {
        let layout = compute_workspace_layout(1440, 900, false, true);
        assert_eq!(layout.tab_bar.h, 36);
        assert_eq!(layout.sidebar.y, 36);
        assert_eq!(layout.channel_list.y, 36);

        let p_dark = theme_palette("dark_cinema");
        let p_amoled = theme_palette("amoled_black");
        let p_light = theme_palette("light");
        assert!(!p_dark.is_light);
        assert_eq!(p_amoled.window_bg, 0);
        assert!(p_light.is_light);

        let mut app = WinAppState::open(None).expect("in-memory WinAppState");
        assert_eq!(app.workspace_mode, WorkspaceMode::LiveTv);
        assert!(!app.send_to_tv_enabled);
        assert_eq!(app.settings_rows(false, "backup.json").len(), 32);

        // Subtitle customization rows (26..31)
        app.activate_settings_row(26, Path::new("b.json"), Path::new("in"));
        assert_eq!(app.subtitle_color, "#FFE042");
        app.activate_settings_row(27, Path::new("b.json"), Path::new("in"));
        assert_eq!(app.subtitle_style, "outline");
        app.activate_settings_row(31, Path::new("b.json"), Path::new("in"));
        assert_eq!(app.subtitle_position, "middle");

        // Default-on MCP Bearer Auth toggle & token rotation
        assert!(app.mcp_auth_enabled);
        app.activate_settings_row(21, Path::new("b.json"), Path::new("in"));
        assert!(!app.mcp_auth_enabled);
        app.activate_settings_row(21, Path::new("b.json"), Path::new("in"));
        assert!(app.mcp_auth_enabled);
        let first_tok = app.mcp_auth_token.clone();
        assert!(first_tok.starts_with("frt_"));
        app.activate_settings_row(22, Path::new("b.json"), Path::new("in"));
        assert_ne!(app.mcp_auth_token, first_tok);

        let tmp_dir = std::env::temp_dir().join("ferrite_win_state_test");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let backup_path = tmp_dir.join("test.ferritebackup.json");
        let inbox_dir = tmp_dir.join("inbox");

        // Import library item & channel, check 2D TV Guide
        {
            let mut g = app.store.lock().unwrap();
            let _ = g.import_local_media_path("/movies/Interstellar.2014.4K.HDR.mkv", None).unwrap();
            let _ = g.import_playlist_text(
                None,
                "GuideTest",
                None,
                "#EXTM3U\n#EXTINF:-1 tvg-id=\"ch1\",News 1\nhttp://x.test/news.ts\n",
            ).unwrap();
        }
        app.reload_all();
        assert_eq!(app.media_items.len(), 1);
        assert_eq!(app.tv_guide_rows.len(), 1);

        // Cycle engine -> rust -> native -> mpv
        assert_eq!(app.engine_preference, "auto");
        app.activate_settings_row(4, &backup_path, &inbox_dir);
        assert_eq!(app.engine_preference, "rust");
        app.activate_settings_row(4, &backup_path, &inbox_dir);
        assert_eq!(app.engine_preference, "native");
        app.activate_settings_row(4, &backup_path, &inbox_dir);
        assert_eq!(app.engine_preference, "mpv");

        // Cycle theme -> amoled_black -> light
        app.activate_settings_row(10, &backup_path, &inbox_dir);
        assert_eq!(app.theme_mode, "amoled_black");
        app.activate_settings_row(10, &backup_path, &inbox_dir);
        assert_eq!(app.theme_mode, "light");

        // Export & restore backup round-trip
        let exp_msg = app.activate_settings_row(2, &backup_path, &inbox_dir).unwrap();
        assert!(exp_msg.contains("Backup exported"));
        let res_msg = app.activate_settings_row(3, &backup_path, &inbox_dir).unwrap();
        assert!(res_msg.contains("Restored"));
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    const CB_TEST: u8 = 0xCB;
}
