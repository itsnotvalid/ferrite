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
    pub rate: f32,
    pub buffered_ms: f64,
    pub bitrate_mbps: f64,
    pub ts_packets: u64,
    pub cc_errors: u64,
    pub startup_ms: Option<u64>,
    pub status_banner: Option<String>,
}

pub struct WinAppState {
    pub store: CatalogStore,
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

impl WinAppState {
    pub fn open(db_path: Option<&Path>) -> Result<Self, String> {
        let store = match db_path {
            Some(p) => CatalogStore::open(p).map_err(|e| e.to_string())?,
            None => CatalogStore::open_in_memory().map_err(|e| e.to_string())?,
        };
        let mut s = Self {
            store,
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
            show_hud: true,
            hud: WinPlaybackHud {
                engine_label: "IDLE".to_string(),
                rate: 1.0,
                ..Default::default()
            },
        };
        s.reload_all();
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

    pub fn reload_all(&mut self) {
        self.playlists = self.store.list_playlists().unwrap_or_default();
        self.groups = self
            .store
            .list_groups(self.selected_playlist_id)
            .unwrap_or_default();
        self.reload_channels();
        self.reload_now_playing();
        self.reload_schedule();
    }

    pub fn reload_channels(&mut self) {
        let trimmed = self.search_query.trim();
        self.channels = if !trimmed.is_empty() {
            self.store.search_channels(trimmed, 300).unwrap_or_default()
        } else {
            match &self.filter {
                SidebarFilter::All => self
                    .store
                    .list_channels(self.selected_playlist_id, None, false)
                    .unwrap_or_default(),
                SidebarFilter::Favorites => self
                    .store
                    .list_channels(self.selected_playlist_id, None, true)
                    .unwrap_or_default(),
                SidebarFilter::Group(grp) => self
                    .store
                    .list_channels(self.selected_playlist_id, Some(grp.as_str()), false)
                    .unwrap_or_default(),
            }
        };
        if self.channel_scroll >= self.channels.len() {
            self.channel_scroll = 0;
        }
    }

    pub fn reload_now_playing(&mut self) {
        let now = Self::unix_now();
        if let Ok(entries) = self.store.list_now_playing(self.selected_playlist_id, now) {
            self.now_playing.clear();
            for e in entries {
                self.now_playing.insert(e.channel_id, e);
            }
        }
    }

    pub fn reload_schedule(&mut self) {
        let Some(cid) = self.selected_channel_id else {
            self.schedule.clear();
            return;
        };
        let now = Self::unix_now();
        self.schedule = self
            .store
            .list_channel_programmes(cid, now - 3 * 86_400, now + 2 * 86_400, now)
            .unwrap_or_default();
    }

    pub fn select_channel_index(&mut self, idx: usize) -> Option<(ChannelRecord, StreamRoute)> {
        let ch = self.channels.get(idx)?.clone();
        self.selected_channel_id = Some(ch.id);
        self.active_routes = self.store.get_channel_streams(ch.id).unwrap_or_default();
        let r_idx = ch
            .preferred_stream_idx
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
            let _ = self.store.set_favorite(cid, next);
            ch.is_favorite = next;
        }
        if self.filter == SidebarFilter::Favorites {
            self.reload_channels();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_layout_and_annex_b_conversion_and_channel_zapping_work() {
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
    }
}
