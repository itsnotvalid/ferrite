// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ferrite_core::{
    CatalogStore, ChannelProgrammeRecord, ChannelRecord, GroupSummary, NowPlayingItem,
    PlaylistSummary, StreamRoute,
};
use ferrite_media::{probe_stream, EngineRoute};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    let w = client_w.max(640);
    let h = client_h.max(420);

    if fullscreen {
        return WorkspaceLayout {
            sidebar: RectI32 { x: 0, y: 0, w: 0, h: 0 },
            channel_list: RectI32 { x: 0, y: 0, w: 0, h: 0 },
            video_stage: RectI32 { x: 0, y: 0, w, h },
            control_bar: RectI32 {
                x: 24,
                y: h - 68,
                w: (w - 48).max(200),
                h: 52,
            },
            epg_panel: None,
            hud_box: RectI32 {
                x: (w - 336).max(16),
                y: 16,
                w: 320,
                h: 118,
            },
        };
    }

    let sidebar_w = 210;
    let channels_w = 310;
    let epg_w = if show_epg && w >= 1180 { 320 } else { 0 };
    let control_h = 56;
    let stage_x = sidebar_w + channels_w;
    let stage_w = (w - stage_x - epg_w).max(240);
    let stage_h = (h - control_h).max(180);

    WorkspaceLayout {
        sidebar: RectI32 {
            x: 0,
            y: 0,
            w: sidebar_w,
            h,
        },
        channel_list: RectI32 {
            x: sidebar_w,
            y: 0,
            w: channels_w,
            h,
        },
        video_stage: RectI32 {
            x: stage_x,
            y: 0,
            w: stage_w,
            h: stage_h,
        },
        control_bar: RectI32 {
            x: stage_x,
            y: stage_h,
            w: stage_w,
            h: control_h,
        },
        epg_panel: if epg_w > 0 {
            Some(RectI32 {
                x: stage_x + stage_w,
                y: 0,
                w: epg_w,
                h,
            })
        } else {
            None
        },
        hud_box: RectI32 {
            x: stage_x + (stage_w - 326).max(12),
            y: 12,
            w: 314,
            h: 114,
        },
    }
}

/// Converts 4-byte big-endian AVCC/HVCC length-prefixed NAL units emitted by `ferrite-media`
/// into Annex-B (`00 00 00 01`) access units expected by Windows Media Foundation hardware MFTs.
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
    pub audio_codec_name: String,
    pub audio_track_index: usize,
    pub rate: f32,
    pub buffered_ms: f64,
    pub bitrate_mbps: f64,
    pub ts_packets: u64,
    pub cc_errors: u64,
    pub startup_ms: Option<u64>,
    pub status_banner: Option<String>,
}

pub struct WinAppState {
    pub store: std::sync::Arc<std::sync::Mutex<CatalogStore>>,
    pub mcp_server: Option<ferrite_core::McpServer>,
    pub mcp_enabled: bool,
    pub mcp_allow_lan: bool,
    pub mcp_port: u16,
    pub mcp_endpoint: String,
    pub hdr_preference: String,

    pub playlists: Vec<PlaylistSummary>,
    pub selected_playlist_id: Option<i64>,
    pub groups: Vec<GroupSummary>,
    pub filter: SidebarFilter,
    pub search_query: String,
    pub is_searching: bool,
    pub channels: Vec<ChannelRecord>,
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
    StartStream(StreamRoute),
    SetPaused(bool),
    StopStream,
    SelectAudioTrack(usize),
    SetHdrPreference(String),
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
        let store = std::sync::Arc::new(std::sync::Mutex::new(raw_store));

        let mut s = Self {
            store,
            mcp_server: None,
            mcp_enabled: false,
            mcp_allow_lan: settings.mcp_allow_lan,
            mcp_port: settings.mcp_port,
            mcp_endpoint: format!("http://127.0.0.1:{}/mcp", settings.mcp_port),
            hdr_preference: settings.hdr_preference,
            playlists: Vec::new(),
            selected_playlist_id: None,
            groups: Vec::new(),
            filter: SidebarFilter::All,
            search_query: String::new(),
            is_searching: false,
            channels: Vec::new(),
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
        match ferrite_core::McpServer::start_with_shared_store(
            std::sync::Arc::clone(&self.store),
            self.mcp_port,
            self.mcp_allow_lan,
        ) {
            Ok(srv) => {
                self.mcp_port = srv.port();
                self.mcp_endpoint = srv.endpoint_url();
                self.mcp_enabled = true;
                self.mcp_server = Some(srv);
                if let Ok(guard) = self.store.lock() {
                    let _ = guard.set_setting("mcp_enabled", "true");
                }
                self.hud.status_banner = Some(format!("MCP Server active at {}", self.mcp_endpoint));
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
        }
        if self.mcp_enabled {
            self.set_mcp_enabled(true);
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
        let r_idx = route_override
            .unwrap_or(ch.preferred_stream_idx)
            .min(self.active_routes.len().saturating_sub(1));
        self.active_route_idx = r_idx;
        self.is_playing = true;
        self.reload_schedule();

        let route = self.active_routes.get(r_idx).cloned().unwrap_or(StreamRoute {
            url: ch.active_url.clone(),
            label: None,
            user_agent: ch.active_user_agent.clone(),
            referer: ch.active_referer.clone(),
        });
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
                                    if let Some((_, route)) = self.select_channel_by_id(cid, r_idx)
                                    {
                                        effects.push(WinMcpEffect::StartStream(route));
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
                                        if let Some((_, route)) = self.zap_relative(1) {
                                            effects.push(WinMcpEffect::StartStream(route));
                                        }
                                    }
                                    Some("previous_channel") => {
                                        if let Some((_, route)) = self.zap_relative(-1) {
                                            effects.push(WinMcpEffect::StartStream(route));
                                        }
                                    }
                                    Some("return_to_live") => {
                                        if let Some(cid) = self.selected_channel_id {
                                            if let Some((_, route)) =
                                                self.select_channel_by_id(cid, Some(self.active_route_idx))
                                            {
                                                effects.push(WinMcpEffect::StartStream(route));
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            "set_options" => {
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
                                        if let Some((_, route)) =
                                            self.select_channel_by_id(cid, Some(r_idx.max(0) as usize))
                                        {
                                            effects.push(WinMcpEffect::StartStream(route));
                                        }
                                    }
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
                                    if let Some(hdr_p) =
                                        st.get("hdrPreference").and_then(|v| v.as_str())
                                    {
                                        self.hdr_preference = hdr_p.to_string();
                                        effects.push(WinMcpEffect::SetHdrPreference(
                                            hdr_p.to_string(),
                                        ));
                                    }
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
                engine_preference: "auto".to_string(),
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
        let pps = vec![0x68, 0xEB, 0xE3, 0xCB];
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

        // Verify MCP toggle on WinAppState
        app.mcp_port = 0; // ephemeral port for test
        app.set_mcp_enabled(true);
        assert!(app.mcp_enabled);
        assert!(app.mcp_port > 0);
        app.set_mcp_enabled(false);
        assert!(!app.mcp_enabled);
    }
}
