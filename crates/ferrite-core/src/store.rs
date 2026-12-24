// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use crate::catchup::build_catchup_url;
use crate::epg::{canonicalize_channel_keys, parse_xmltv_streaming};
use crate::json::{parse_json, push_json_opt_str, push_json_str};
use crate::playlist::{matches_stream_protocol_filter, parse_playlist, ParsedPlaylist, StreamRoute};
use crate::sqlite::{Connection, Result, SqliteError};
use crate::xtream::parse_xtream_live_bundle;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub use crate::library::BackupRestoreSummary;

#[derive(Debug, Clone, PartialEq)]
pub struct AppSettings {
    pub mcp_enabled: bool,
    pub mcp_port: u16,
    pub mcp_allow_lan: bool,
    pub mcp_auth_enabled: bool,
    pub mcp_auth_token: Option<String>,
    pub engine_preference: String,
    pub decode_mode: String,
    pub hdr_preference: String,
    pub preferred_audio_language: Option<String>,
    pub background_play_offscreen: bool,
    pub subtitles_enabled: bool,
    pub preferred_subtitle_language: Option<String>,
    pub subtitle_delay_ms: i64,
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
    pub proxy_url: Option<String>,
    pub no_proxy: String,
    pub default_volume: f32,
    pub live_snapshots_enabled: bool,
    pub show_diagnostics_hud: bool,
    pub target_buffer_ms: u32,
    pub custom_user_agent: Option<String>,
    // v0.3 Universal Media Player settings
    pub theme_mode: String,
    pub accent_color: String,
    pub pip_enabled: bool,
    pub auto_pip_on_background: bool,
    pub audio_output_mode: String,
    pub audio_output_device: String,
    pub preview_enabled: bool,
    pub upscaling_mode: String,
    pub upscaling_sharpness: f32,
    pub skip_intro_mode: String,
    pub skip_credits_mode: String,
    pub metadata_auto_fetch: bool,
    pub tmdb_api_key: Option<String>,
    pub opensubtitles_api_key: Option<String>,
    pub trakt_client_id: Option<String>,
    pub trakt_access_token: Option<String>,
    pub cloud_sync_mode: String,
    pub cloud_sync_url: Option<String>,
    pub cloud_sync_username: Option<String>,
    pub cloud_sync_password: Option<String>,
    pub parental_controls_enabled: bool,
    pub parental_max_rating: String,
    pub send_to_tv_enabled: bool,
    pub send_to_tv_port: u16,
    pub hls_max_height: u32,
    pub sidebar_width: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            mcp_enabled: false,
            mcp_port: 9876,
            mcp_allow_lan: false,
            mcp_auth_enabled: true,
            mcp_auth_token: None,
            engine_preference: "auto".to_string(),
            decode_mode: "auto".to_string(),
            hdr_preference: "auto".to_string(),
            preferred_audio_language: None,
            background_play_offscreen: false,
            subtitles_enabled: false,
            preferred_subtitle_language: None,
            subtitle_delay_ms: 0,
            subtitle_scale: 1.0,
            subtitle_bg_opacity: 0.75,
            subtitle_color: "#FFFFFF".to_string(),
            subtitle_style: "boxed".to_string(),
            subtitle_font_family: "system".to_string(),
            subtitle_bold: true,
            subtitle_position: "bottom".to_string(),
            ip_stack_mode: "auto".to_string(),
            smart_routing_enabled: true,
            proxy_mode: "off".to_string(),
            proxy_url: None,
            no_proxy: "localhost,127.0.0.1,::1,.local,.lan".to_string(),
            default_volume: 1.0,
            live_snapshots_enabled: false,
            show_diagnostics_hud: true,
            target_buffer_ms: 550,
            custom_user_agent: None,
            theme_mode: "dark_cinema".to_string(),
            accent_color: "amber".to_string(),
            pip_enabled: true,
            auto_pip_on_background: false,
            audio_output_mode: "auto".to_string(),
            audio_output_device: "system_default".to_string(),
            preview_enabled: true,
            upscaling_mode: "off".to_string(),
            upscaling_sharpness: 0.65,
            skip_intro_mode: "button".to_string(),
            skip_credits_mode: "button".to_string(),
            metadata_auto_fetch: true,
            tmdb_api_key: None,
            opensubtitles_api_key: None,
            trakt_client_id: None,
            trakt_access_token: None,
            cloud_sync_mode: "off".to_string(),
            cloud_sync_url: None,
            cloud_sync_username: None,
            cloud_sync_password: None,
            parental_controls_enabled: false,
            parental_max_rating: "unrestricted".to_string(),
            send_to_tv_enabled: false,
            send_to_tv_port: 8765,
            hls_max_height: 0,
            sidebar_width: 240,
        }
    }
}

impl AppSettings {
    pub fn network_policy(&self) -> crate::network::NetworkPolicy {
        crate::network::NetworkPolicy::from_settings_fields(
            &self.ip_stack_mode,
            self.smart_routing_enabled,
            &self.proxy_mode,
            self.proxy_url.as_deref().unwrap_or(""),
            &self.no_proxy,
        )
    }

    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"mcpEnabled\":");
        out.push_str(if self.mcp_enabled { "true" } else { "false" });
        out.push_str(",\"mcpPort\":");
        out.push_str(&self.mcp_port.to_string());
        out.push_str(",\"mcpAllowLan\":");
        out.push_str(if self.mcp_allow_lan { "true" } else { "false" });
        out.push_str(",\"mcpAuthEnabled\":");
        out.push_str(if self.mcp_auth_enabled { "true" } else { "false" });
        out.push_str(",\"mcpAuthToken\":");
        push_json_opt_str(out, self.mcp_auth_token.as_deref());
        out.push_str(",\"enginePreference\":");
        push_json_str(out, &self.engine_preference);
        out.push_str(",\"decodeMode\":");
        push_json_str(out, &self.decode_mode);
        out.push_str(",\"hdrPreference\":");
        push_json_str(out, &self.hdr_preference);
        out.push_str(",\"preferredAudioLanguage\":");
        push_json_opt_str(out, self.preferred_audio_language.as_deref());
        out.push_str(",\"backgroundPlayOffscreen\":");
        out.push_str(if self.background_play_offscreen { "true" } else { "false" });
        out.push_str(",\"subtitlesEnabled\":");
        out.push_str(if self.subtitles_enabled { "true" } else { "false" });
        out.push_str(",\"preferredSubtitleLanguage\":");
        push_json_opt_str(out, self.preferred_subtitle_language.as_deref());
        out.push_str(",\"subtitleDelayMs\":");
        out.push_str(&self.subtitle_delay_ms.to_string());
        out.push_str(",\"subtitleScale\":");
        out.push_str(&format!("{:.2}", self.subtitle_scale.clamp(0.5, 2.5)));
        out.push_str(",\"subtitleBgOpacity\":");
        out.push_str(&format!("{:.2}", self.subtitle_bg_opacity.clamp(0.0, 1.0)));
        out.push_str(",\"subtitleColor\":");
        push_json_str(out, &self.subtitle_color);
        out.push_str(",\"subtitleStyle\":");
        push_json_str(out, &self.subtitle_style);
        out.push_str(",\"subtitleFontFamily\":");
        push_json_str(out, &self.subtitle_font_family);
        out.push_str(",\"subtitleBold\":");
        out.push_str(if self.subtitle_bold { "true" } else { "false" });
        out.push_str(",\"subtitlePosition\":");
        push_json_str(out, &self.subtitle_position);
        out.push_str(",\"ipStackMode\":");
        push_json_str(out, &self.ip_stack_mode);
        out.push_str(",\"smartRoutingEnabled\":");
        out.push_str(if self.smart_routing_enabled { "true" } else { "false" });
        out.push_str(",\"proxyMode\":");
        push_json_str(out, &self.proxy_mode);
        out.push_str(",\"proxyUrl\":");
        push_json_opt_str(out, self.proxy_url.as_deref());
        out.push_str(",\"noProxy\":");
        push_json_str(out, &self.no_proxy);
        out.push_str(",\"defaultVolume\":");
        out.push_str(&format!("{:.3}", self.default_volume.clamp(0.0, 1.0)));
        out.push_str(",\"liveSnapshotsEnabled\":");
        out.push_str(if self.live_snapshots_enabled { "true" } else { "false" });
        out.push_str(",\"showDiagnosticsHud\":");
        out.push_str(if self.show_diagnostics_hud { "true" } else { "false" });
        out.push_str(",\"targetBufferMs\":");
        out.push_str(&self.target_buffer_ms.to_string());
        out.push_str(",\"customUserAgent\":");
        push_json_opt_str(out, self.custom_user_agent.as_deref());
        out.push_str(",\"themeMode\":");
        push_json_str(out, &self.theme_mode);
        out.push_str(",\"accentColor\":");
        push_json_str(out, &self.accent_color);
        out.push_str(",\"pipEnabled\":");
        out.push_str(if self.pip_enabled { "true" } else { "false" });
        out.push_str(",\"autoPipOnBackground\":");
        out.push_str(if self.auto_pip_on_background { "true" } else { "false" });
        out.push_str(",\"audioOutputMode\":");
        push_json_str(out, &self.audio_output_mode);
        out.push_str(",\"audioOutputDevice\":");
        push_json_str(out, &self.audio_output_device);
        out.push_str(",\"previewEnabled\":");
        out.push_str(if self.preview_enabled { "true" } else { "false" });
        out.push_str(",\"upscalingMode\":");
        push_json_str(out, &self.upscaling_mode);
        out.push_str(",\"upscalingSharpness\":");
        out.push_str(&format!("{:.2}", self.upscaling_sharpness.clamp(0.0, 1.0)));
        out.push_str(",\"skipIntroMode\":");
        push_json_str(out, &self.skip_intro_mode);
        out.push_str(",\"skipCreditsMode\":");
        push_json_str(out, &self.skip_credits_mode);
        out.push_str(",\"metadataAutoFetch\":");
        out.push_str(if self.metadata_auto_fetch { "true" } else { "false" });
        out.push_str(",\"tmdbApiKey\":");
        push_json_opt_str(out, self.tmdb_api_key.as_deref());
        out.push_str(",\"opensubtitlesApiKey\":");
        push_json_opt_str(out, self.opensubtitles_api_key.as_deref());
        out.push_str(",\"traktClientId\":");
        push_json_opt_str(out, self.trakt_client_id.as_deref());
        out.push_str(",\"traktAccessToken\":");
        push_json_opt_str(out, self.trakt_access_token.as_deref());
        out.push_str(",\"cloudSyncMode\":");
        push_json_str(out, &self.cloud_sync_mode);
        out.push_str(",\"cloudSyncUrl\":");
        push_json_opt_str(out, self.cloud_sync_url.as_deref());
        out.push_str(",\"cloudSyncUsername\":");
        push_json_opt_str(out, self.cloud_sync_username.as_deref());
        out.push_str(",\"cloudSyncPassword\":");
        push_json_opt_str(out, self.cloud_sync_password.as_deref());
        out.push_str(",\"parentalControlsEnabled\":");
        out.push_str(if self.parental_controls_enabled { "true" } else { "false" });
        out.push_str(",\"parentalMaxRating\":");
        push_json_str(out, &self.parental_max_rating);
        out.push_str(",\"sendToTvEnabled\":");
        out.push_str(if self.send_to_tv_enabled { "true" } else { "false" });
        out.push_str(",\"sendToTvPort\":");
        out.push_str(&self.send_to_tv_port.to_string());
        out.push_str(",\"hlsMaxHeight\":");
        out.push_str(&self.hls_max_height.to_string());
        out.push_str(",\"sidebarWidth\":");
        out.push_str(&self.sidebar_width.to_string());
        out.push('}');
    }

    /// Serializes settings for untrusted/remote consumers (MCP tools/resources) with secrets redacted.
    pub fn to_json_redacted(&self, out: &mut String) {
        let mut copy = self.clone();
        copy.mcp_auth_token = copy.mcp_auth_token.as_deref().map(mask_secret_token);
        copy.proxy_url = copy.proxy_url.as_deref().map(redact_url_credentials);
        copy.tmdb_api_key = copy.tmdb_api_key.as_deref().map(|_| "[REDACTED]".to_string());
        copy.opensubtitles_api_key = copy
            .opensubtitles_api_key
            .as_deref()
            .map(|_| "[REDACTED]".to_string());
        copy.trakt_client_id = copy
            .trakt_client_id
            .as_deref()
            .map(|_| "[REDACTED]".to_string());
        copy.trakt_access_token = copy
            .trakt_access_token
            .as_deref()
            .map(|_| "[REDACTED]".to_string());
        copy.cloud_sync_password = copy
            .cloud_sync_password
            .as_deref()
            .map(|_| "[REDACTED]".to_string());
        copy.to_json(out);
    }
}

/// Masks a bearer token or secret for display/logging, keeping only a short non-sensitive prefix/suffix.
pub fn mask_secret_token(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{}••••{}", prefix, suffix)
}

/// Strips embedded `user:pass@` credentials from a URL (e.g. proxy URL) for safe UI/status display.
pub fn redact_url_credentials(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some(scheme_idx) = trimmed.find("://") else {
        return trimmed.to_string();
    };
    let after_scheme = &trimmed[scheme_idx + 3..];
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let Some(at_idx) = authority.rfind('@') else {
        return trimmed.to_string();
    };
    format!(
        "{}://••••@{}",
        &trimmed[..scheme_idx],
        &after_scheme[at_idx + 1..]
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistSummary {
    pub id: i64,
    pub name: String,
    pub source_kind: String,
    pub source_url: Option<String>,
    pub epg_url: Option<String>,
    pub max_connections: u32,
    pub channel_count: usize,
    pub updated_at: i64,
}

impl PlaylistSummary {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"id\":");
        out.push_str(&self.id.to_string());
        out.push_str(",\"name\":");
        push_json_str(out, &self.name);
        out.push_str(",\"sourceKind\":");
        push_json_str(out, &self.source_kind);
        out.push_str(",\"sourceUrl\":");
        push_json_opt_str(out, self.source_url.as_deref());
        out.push_str(",\"epgUrl\":");
        push_json_opt_str(out, self.epg_url.as_deref());
        out.push_str(",\"maxConnections\":");
        out.push_str(&self.max_connections.to_string());
        out.push_str(",\"channelCount\":");
        out.push_str(&self.channel_count.to_string());
        out.push_str(",\"updatedAt\":");
        out.push_str(&self.updated_at.to_string());
        out.push('}');
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSummary {
    pub name: String,
    pub channel_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRecord {
    pub id: i64,
    pub playlist_id: i64,
    pub name: String,
    pub group_name: String,
    pub tvg_id: Option<String>,
    pub matched_epg_id: Option<String>,
    pub logo_url: Option<String>,
    pub has_catchup: bool,
    pub catchup_days: u32,
    pub is_favorite: bool,
    pub preferred_stream_idx: usize,
    pub active_url: String,
    pub active_user_agent: Option<String>,
    pub active_referer: Option<String>,
    pub stream_count: usize,
}

impl ChannelRecord {
    pub fn to_json(&self, out: &mut String) {
        out.push('{');
        out.push_str("\"id\":");
        out.push_str(&self.id.to_string());
        out.push_str(",\"playlistId\":");
        out.push_str(&self.playlist_id.to_string());
        out.push_str(",\"name\":");
        push_json_str(out, &self.name);
        out.push_str(",\"groupName\":");
        push_json_str(out, &self.group_name);
        out.push_str(",\"tvgId\":");
        push_json_opt_str(out, self.tvg_id.as_deref());
        out.push_str(",\"matchedEpgId\":");
        push_json_opt_str(out, self.matched_epg_id.as_deref());
        out.push_str(",\"logoUrl\":");
        push_json_opt_str(out, self.logo_url.as_deref());
        out.push_str(",\"hasCatchup\":");
        out.push_str(if self.has_catchup { "true" } else { "false" });
        out.push_str(",\"catchupDays\":");
        out.push_str(&self.catchup_days.to_string());
        out.push_str(",\"isFavorite\":");
        out.push_str(if self.is_favorite { "true" } else { "false" });
        out.push_str(",\"preferredStreamIdx\":");
        out.push_str(&self.preferred_stream_idx.to_string());
        out.push_str(",\"activeUrl\":");
        push_json_str(out, &self.active_url);
        out.push_str(",\"activeUserAgent\":");
        push_json_opt_str(out, self.active_user_agent.as_deref());
        out.push_str(",\"activeReferer\":");
        push_json_opt_str(out, self.active_referer.as_deref());
        out.push_str(",\"streamCount\":");
        out.push_str(&self.stream_count.to_string());
        out.push('}');
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpgImportSummary {
    pub channels_parsed: usize,
    pub programmes_imported: usize,
    pub matched_channels: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowPlayingItem {
    pub channel_id: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub start_ts: i64,
    pub stop_ts: i64,
    pub next_title: Option<String>,
    pub next_start_ts: Option<i64>,
}

impl NowPlayingItem {
    pub fn progress(&self, now_ts: i64) -> f64 {
        let span = (self.stop_ts - self.start_ts) as f64;
        if span <= 0.0 {
            0.0
        } else {
            ((now_ts - self.start_ts) as f64 / span).clamp(0.0, 1.0)
        }
    }

    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"channelId\":");
        out.push_str(&self.channel_id.to_string());
        out.push_str(",\"title\":");
        push_json_str(out, &self.title);
        out.push_str(",\"subtitle\":");
        push_json_opt_str(out, self.subtitle.as_deref());
        out.push_str(",\"startTs\":");
        out.push_str(&self.start_ts.to_string());
        out.push_str(",\"stopTs\":");
        out.push_str(&self.stop_ts.to_string());
        out.push_str(",\"nextTitle\":");
        push_json_opt_str(out, self.next_title.as_deref());
        out.push_str(",\"nextStartTs\":");
        match self.next_start_ts {
            Some(ts) => out.push_str(&ts.to_string()),
            None => out.push_str("null"),
        }
        out.push('}');
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelProgrammeRecord {
    pub id: i64,
    pub start_ts: i64,
    pub stop_ts: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub is_live: bool,
    pub catchup_url: Option<String>,
}

impl ChannelProgrammeRecord {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"id\":");
        out.push_str(&self.id.to_string());
        out.push_str(",\"startTs\":");
        out.push_str(&self.start_ts.to_string());
        out.push_str(",\"stopTs\":");
        out.push_str(&self.stop_ts.to_string());
        out.push_str(",\"title\":");
        push_json_str(out, &self.title);
        out.push_str(",\"subtitle\":");
        push_json_opt_str(out, self.subtitle.as_deref());
        out.push_str(",\"description\":");
        push_json_opt_str(out, self.description.as_deref());
        out.push_str(",\"category\":");
        push_json_opt_str(out, self.category.as_deref());
        out.push_str(",\"isLive\":");
        out.push_str(if self.is_live { "true" } else { "false" });
        out.push_str(",\"catchupUrl\":");
        push_json_opt_str(out, self.catchup_url.as_deref());
        out.push('}');
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgrammeSearchHit {
    pub programme_id: i64,
    pub channel_id: i64,
    pub channel_name: String,
    pub group_name: String,
    pub start_ts: i64,
    pub stop_ts: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub category: Option<String>,
    pub is_live: bool,
    pub catchup_url: Option<String>,
}

impl ProgrammeSearchHit {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"programmeId\":");
        out.push_str(&self.programme_id.to_string());
        out.push_str(",\"channelId\":");
        out.push_str(&self.channel_id.to_string());
        out.push_str(",\"channelName\":");
        push_json_str(out, &self.channel_name);
        out.push_str(",\"groupName\":");
        push_json_str(out, &self.group_name);
        out.push_str(",\"startTs\":");
        out.push_str(&self.start_ts.to_string());
        out.push_str(",\"stopTs\":");
        out.push_str(&self.stop_ts.to_string());
        out.push_str(",\"title\":");
        push_json_str(out, &self.title);
        out.push_str(",\"subtitle\":");
        push_json_opt_str(out, self.subtitle.as_deref());
        out.push_str(",\"category\":");
        push_json_opt_str(out, self.category.as_deref());
        out.push_str(",\"isLive\":");
        out.push_str(if self.is_live { "true" } else { "false" });
        out.push_str(",\"catchupUrl\":");
        push_json_opt_str(out, self.catchup_url.as_deref());
        out.push('}');
    }
}

pub struct CatalogStore {
    conn: Connection,
    db_path: Option<PathBuf>,
}

impl CatalogStore {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        let store = Self {
            conn,
            db_path: Some(path.to_path_buf()),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn,
            db_path: None,
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn db_path(&self) -> Option<&Path> {
        self.db_path.as_deref()
    }

    pub(crate) fn conn_ref(&self) -> &Connection {
        &self.conn
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS playlists (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                source_kind TEXT NOT NULL DEFAULT 'm3u',
                source_url TEXT,
                epg_url TEXT,
                max_connections INTEGER NOT NULL DEFAULT 1,
                etag TEXT,
                content_hash TEXT,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS channels (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                group_name TEXT NOT NULL,
                name TEXT NOT NULL,
                tvg_id TEXT,
                tvg_name TEXT,
                matched_epg_id TEXT,
                logo_url TEXT,
                catchup_mode TEXT,
                catchup_source TEXT,
                catchup_days INTEGER,
                is_favorite INTEGER NOT NULL DEFAULT 0,
                is_hidden INTEGER NOT NULL DEFAULT 0,
                preferred_stream_idx INTEGER NOT NULL DEFAULT 0,
                sort_order INTEGER NOT NULL DEFAULT 0
            );

            CREATE INDEX IF NOT EXISTS idx_channels_playlist_group
                ON channels(playlist_id, group_name, sort_order);
            CREATE INDEX IF NOT EXISTS idx_channels_favorite
                ON channels(is_favorite) WHERE is_favorite = 1;

            CREATE TABLE IF NOT EXISTS channel_streams (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
                stream_idx INTEGER NOT NULL,
                label TEXT,
                url TEXT NOT NULL,
                user_agent TEXT,
                referer TEXT,
                UNIQUE(channel_id, stream_idx)
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS channels_fts USING fts5(
                name,
                group_name,
                tvg_name,
                tokenize = 'unicode61 remove_diacritics 2'
            );

            CREATE TABLE IF NOT EXISTS epg_channels (
                id TEXT PRIMARY KEY,
                icon_url TEXT
            );

            CREATE TABLE IF NOT EXISTS epg_aliases (
                alias_key TEXT NOT NULL,
                tier INTEGER NOT NULL,
                epg_channel_id TEXT NOT NULL,
                PRIMARY KEY(alias_key, tier)
            );

            CREATE TABLE IF NOT EXISTS epg_programmes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                epg_channel_id TEXT NOT NULL,
                start_ts INTEGER NOT NULL,
                stop_ts INTEGER NOT NULL,
                title TEXT NOT NULL,
                subtitle TEXT,
                description TEXT,
                category TEXT,
                UNIQUE(epg_channel_id, start_ts)
            );

            CREATE INDEX IF NOT EXISTS idx_epg_prog_chan_time
                ON epg_programmes(epg_channel_id, stop_ts, start_ts);

            CREATE VIRTUAL TABLE IF NOT EXISTS epg_programmes_fts USING fts5(
                title,
                subtitle,
                category,
                tokenize = 'unicode61 remove_diacritics 2'
            );",
        )?;

        // Idempotent column migrations for Phase 1 -> Phase 2 upgrades
        let _ = self.conn.execute_batch(
            "ALTER TABLE playlists ADD COLUMN source_kind TEXT NOT NULL DEFAULT 'm3u';",
        );
        let _ = self.conn.execute_batch(
            "ALTER TABLE playlists ADD COLUMN max_connections INTEGER NOT NULL DEFAULT 1;",
        );
        let _ = self
            .conn
            .execute_batch("ALTER TABLE channels ADD COLUMN matched_epg_id TEXT;");
        let _ = self.conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_channels_matched_epg ON channels(matched_epg_id);",
        );
        self.init_universal_schema()?;
        self.migrate_mcp_auth_default()?;
        Ok(())
    }

    /// One-time migration for pre-hardening installs that persisted `mcp_auth_enabled = false`.
    /// Turns MCP authentication on and ensures a Bearer token exists, while recording a marker
    /// so any subsequent explicit user opt-out in Preferences is respected.
    fn migrate_mcp_auth_default(&self) -> Result<()> {
        let mut chk = self
            .conn
            .prepare("SELECT value FROM app_settings WHERE key = 'migration_mcp_auth_enabled_v1';")?;
        if chk.step()? {
            return Ok(());
        }
        drop(chk);

        self.set_setting("mcp_auth_enabled", "true")?;
        let _ = self.ensure_mcp_auth_token()?;
        self.set_setting("migration_mcp_auth_enabled_v1", "1")?;
        Ok(())
    }

    pub fn import_playlist_text(
        &mut self,
        existing_playlist_id: Option<i64>,
        name: &str,
        source_url: Option<&str>,
        raw_text: &str,
    ) -> Result<PlaylistSummary> {
        let parsed = parse_playlist(raw_text);
        self.import_parsed_playlist(existing_playlist_id, name, "m3u", source_url, 1, &parsed)
    }

    pub fn import_xtream_json(
        &mut self,
        existing_playlist_id: Option<i64>,
        name: &str,
        server_url: &str,
        username: &str,
        password: &str,
        auth_json: Option<&str>,
        categories_json: &str,
        live_streams_json: &str,
    ) -> Result<PlaylistSummary> {
        let bundle = parse_xtream_live_bundle(
            server_url,
            username,
            password,
            auth_json,
            categories_json,
            live_streams_json,
        )
        .map_err(|msg| SqliteError {
            code: -1,
            message: msg,
        })?;

        self.import_parsed_playlist(
            existing_playlist_id,
            name,
            "xtream",
            Some(&bundle.account.base_url),
            bundle.account.max_connections,
            &bundle.playlist,
        )
    }

    fn import_parsed_playlist(
        &mut self,
        existing_playlist_id: Option<i64>,
        name: &str,
        source_kind: &str,
        source_url: Option<&str>,
        max_connections: u32,
        parsed: &ParsedPlaylist,
    ) -> Result<PlaylistSummary> {
        let now = unix_now();
        let epg_joined = if parsed.epg_urls.is_empty() {
            None
        } else {
            Some(parsed.epg_urls.join(","))
        };

        let mut preserved_state = HashMap::<(String, String), (bool, usize)>::new();
        if let Some(pid) = existing_playlist_id {
            let mut stmt = self.conn.prepare(
                "SELECT group_name, name, is_favorite, preferred_stream_idx
                 FROM channels WHERE playlist_id = ?1;",
            )?;
            stmt.bind_int64(1, pid)?;
            while stmt.step()? {
                let g = stmt.column_text(0).to_lowercase();
                let n = stmt.column_text(1).to_lowercase();
                let fav = stmt.column_int64(2) != 0;
                let pref = stmt.column_int64(3).max(0) as usize;
                if fav || pref > 0 {
                    preserved_state.insert((g, n), (fav, pref));
                }
            }
        }

        let tx = self.conn.transaction()?;
        let c = tx.conn();

        let playlist_id = if let Some(pid) = existing_playlist_id {
            {
                let mut del_fts = c.prepare(
                    "DELETE FROM channels_fts WHERE rowid IN (SELECT id FROM channels WHERE playlist_id = ?1);",
                )?;
                del_fts.bind_int64(1, pid)?;
                del_fts.step()?;
            }
            {
                let mut del_ch = c.prepare("DELETE FROM channels WHERE playlist_id = ?1;")?;
                del_ch.bind_int64(1, pid)?;
                del_ch.step()?;
            }
            {
                let mut upd = c.prepare(
                    "UPDATE playlists
                     SET name = ?1, source_kind = ?2, source_url = ?3,
                         epg_url = COALESCE(?4, epg_url), max_connections = ?5, updated_at = ?6
                     WHERE id = ?7;",
                )?;
                upd.bind_text(1, name)?;
                upd.bind_text(2, source_kind)?;
                upd.bind_opt_text(3, source_url)?;
                upd.bind_opt_text(4, epg_joined.as_deref())?;
                upd.bind_int64(5, i64::from(max_connections.max(1)))?;
                upd.bind_int64(6, now)?;
                upd.bind_int64(7, pid)?;
                upd.step()?;
            }
            pid
        } else {
            let mut ins_pl = c.prepare(
                "INSERT INTO playlists (name, source_kind, source_url, epg_url, max_connections, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6);",
            )?;
            ins_pl.bind_text(1, name)?;
            ins_pl.bind_text(2, source_kind)?;
            ins_pl.bind_opt_text(3, source_url)?;
            ins_pl.bind_opt_text(4, epg_joined.as_deref())?;
            ins_pl.bind_int64(5, i64::from(max_connections.max(1)))?;
            ins_pl.bind_int64(6, now)?;
            ins_pl.step()?;
            c.last_insert_rowid()
        };

        let mut ins_ch = c.prepare(
            "INSERT INTO channels (
                playlist_id, group_name, name, tvg_id, tvg_name, logo_url,
                catchup_mode, catchup_source, catchup_days,
                is_favorite, preferred_stream_idx, sort_order
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12);",
        )?;
        let mut ins_stream = c.prepare(
            "INSERT INTO channel_streams (channel_id, stream_idx, label, url, user_agent, referer)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6);",
        )?;
        let mut ins_fts = c.prepare(
            "INSERT INTO channels_fts (rowid, name, group_name, tvg_name)
             VALUES (?1, ?2, ?3, ?4);",
        )?;

        for (order_idx, ch) in parsed.channels.iter().enumerate() {
            let key = (ch.group_name.to_lowercase(), ch.name.to_lowercase());
            let (is_fav, saved_pref) = preserved_state.get(&key).copied().unwrap_or((false, 0));
            let clamped_pref = if ch.streams.is_empty() {
                0
            } else {
                saved_pref.min(ch.streams.len() - 1)
            };

            ins_ch.reset()?;
            ins_ch.bind_int64(1, playlist_id)?;
            ins_ch.bind_text(2, &ch.group_name)?;
            ins_ch.bind_text(3, &ch.name)?;
            ins_ch.bind_opt_text(4, ch.tvg_id.as_deref())?;
            ins_ch.bind_opt_text(5, ch.tvg_name.as_deref())?;
            ins_ch.bind_opt_text(6, ch.logo_url.as_deref())?;
            ins_ch.bind_opt_text(7, ch.catchup_mode.as_deref())?;
            ins_ch.bind_opt_text(8, ch.catchup_source.as_deref())?;
            if let Some(days) = ch.catchup_days {
                ins_ch.bind_int64(9, i64::from(days))?;
            } else {
                ins_ch.bind_opt_text(9, None)?;
            }
            ins_ch.bind_int64(10, if is_fav { 1 } else { 0 })?;
            ins_ch.bind_int64(11, clamped_pref as i64)?;
            ins_ch.bind_int64(12, order_idx as i64)?;
            ins_ch.step()?;

            let channel_id = c.last_insert_rowid();

            for (s_idx, route) in ch.streams.iter().enumerate() {
                ins_stream.reset()?;
                ins_stream.bind_int64(1, channel_id)?;
                ins_stream.bind_int64(2, s_idx as i64)?;
                ins_stream.bind_opt_text(3, route.label.as_deref())?;
                ins_stream.bind_text(4, &route.url)?;
                ins_stream.bind_opt_text(5, route.user_agent.as_deref())?;
                ins_stream.bind_opt_text(6, route.referer.as_deref())?;
                ins_stream.step()?;
            }

            ins_fts.reset()?;
            ins_fts.bind_int64(1, channel_id)?;
            ins_fts.bind_text(2, &ch.name)?;
            ins_fts.bind_text(3, &ch.group_name)?;
            ins_fts.bind_text(4, ch.tvg_name.as_deref().unwrap_or(""))?;
            ins_fts.step()?;
        }

        let _ = Self::relink_channels_to_epg_in_conn(c)?;
        let count = parsed.channels.len();
        tx.commit()?;

        Ok(PlaylistSummary {
            id: playlist_id,
            name: name.to_string(),
            source_kind: source_kind.to_string(),
            source_url: source_url.map(str::to_string),
            epg_url: epg_joined,
            max_connections: max_connections.max(1),
            channel_count: count,
            updated_at: now,
        })
    }

    /// Streams raw `.xml` or `.xml.gz` XMLTV EPG data directly into SQLite + FTS5,
    /// pruning expired programmes (`stop_ts < retain_from_ts`) and auto-matching channels across 3 tiers.
    pub fn import_epg_bytes(
        &mut self,
        raw_or_gz: &[u8],
        retain_from_ts: i64,
    ) -> Result<EpgImportSummary> {
        let tx = self.conn.transaction()?;
        let c = tx.conn();

        if retain_from_ts > 0 {
            let mut prune_fts = c.prepare(
                "DELETE FROM epg_programmes_fts
                 WHERE rowid IN (SELECT id FROM epg_programmes WHERE stop_ts < ?1);",
            )?;
            prune_fts.bind_int64(1, retain_from_ts)?;
            prune_fts.step()?;

            let mut prune_prog =
                c.prepare("DELETE FROM epg_programmes WHERE stop_ts < ?1;")?;
            prune_prog.bind_int64(1, retain_from_ts)?;
            prune_prog.step()?;
        }

        let mut ins_chan = c.prepare(
            "INSERT INTO epg_channels (id, icon_url) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET icon_url = COALESCE(excluded.icon_url, epg_channels.icon_url);",
        )?;
        let mut ins_alias = c.prepare(
            "INSERT OR REPLACE INTO epg_aliases (alias_key, tier, epg_channel_id)
             VALUES (?1, ?2, ?3);",
        )?;
        let mut del_existing_fts = c.prepare(
            "DELETE FROM epg_programmes_fts
             WHERE rowid IN (SELECT id FROM epg_programmes WHERE epg_channel_id = ?1 AND start_ts = ?2);",
        )?;
        let mut ins_prog = c.prepare(
            "INSERT OR REPLACE INTO epg_programmes (
                epg_channel_id, start_ts, stop_ts, title, subtitle, description, category
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7);",
        )?;
        let mut ins_prog_fts = c.prepare(
            "INSERT INTO epg_programmes_fts (rowid, title, subtitle, category)
             VALUES (?1, ?2, ?3, ?4);",
        )?;

        let mut channels_parsed = 0usize;
        let mut programmes_imported = 0usize;

        let parse_res = parse_xmltv_streaming(
            raw_or_gz,
            |ch_def| {
                channels_parsed += 1;
                ins_chan
                    .reset()
                    .and_then(|_| ins_chan.bind_text(1, &ch_def.id))
                    .and_then(|_| ins_chan.bind_opt_text(2, ch_def.icon_url.as_deref()))
                    .and_then(|_| ins_chan.step())
                    .map_err(|e| e.to_string())?;

                let id_key = ch_def.id.trim().to_lowercase();
                if !id_key.is_empty() {
                    ins_alias
                        .reset()
                        .and_then(|_| ins_alias.bind_text(1, &id_key))
                        .and_then(|_| ins_alias.bind_int64(2, 1))
                        .and_then(|_| ins_alias.bind_text(3, &ch_def.id))
                        .and_then(|_| ins_alias.step())
                        .map_err(|e| e.to_string())?;
                }

                for disp in &ch_def.display_names {
                    let (exact, short_opt) = canonicalize_channel_keys(disp);
                    if !exact.is_empty() {
                        ins_alias
                            .reset()
                            .and_then(|_| ins_alias.bind_text(1, &exact))
                            .and_then(|_| ins_alias.bind_int64(2, 2))
                            .and_then(|_| ins_alias.bind_text(3, &ch_def.id))
                            .and_then(|_| ins_alias.step())
                            .map_err(|e| e.to_string())?;
                    }
                    if let Some(short) = short_opt {
                        ins_alias
                            .reset()
                            .and_then(|_| ins_alias.bind_text(1, &short))
                            .and_then(|_| ins_alias.bind_int64(2, 3))
                            .and_then(|_| ins_alias.bind_text(3, &ch_def.id))
                            .and_then(|_| ins_alias.step())
                            .map_err(|e| e.to_string())?;
                    }
                }
                Ok(())
            },
            |prog| {
                if retain_from_ts > 0 && prog.stop_ts < retain_from_ts {
                    return Ok(());
                }
                del_existing_fts
                    .reset()
                    .and_then(|_| del_existing_fts.bind_text(1, &prog.channel_id))
                    .and_then(|_| del_existing_fts.bind_int64(2, prog.start_ts))
                    .and_then(|_| del_existing_fts.step())
                    .map_err(|e| e.to_string())?;

                ins_prog
                    .reset()
                    .and_then(|_| ins_prog.bind_text(1, &prog.channel_id))
                    .and_then(|_| ins_prog.bind_int64(2, prog.start_ts))
                    .and_then(|_| ins_prog.bind_int64(3, prog.stop_ts))
                    .and_then(|_| ins_prog.bind_text(4, &prog.title))
                    .and_then(|_| ins_prog.bind_opt_text(5, prog.subtitle.as_deref()))
                    .and_then(|_| ins_prog.bind_opt_text(6, prog.description.as_deref()))
                    .and_then(|_| ins_prog.bind_opt_text(7, prog.category.as_deref()))
                    .and_then(|_| ins_prog.step())
                    .map_err(|e| e.to_string())?;

                let rowid = c.last_insert_rowid();
                ins_prog_fts
                    .reset()
                    .and_then(|_| ins_prog_fts.bind_int64(1, rowid))
                    .and_then(|_| ins_prog_fts.bind_text(2, &prog.title))
                    .and_then(|_| {
                        ins_prog_fts.bind_text(3, prog.subtitle.as_deref().unwrap_or(""))
                    })
                    .and_then(|_| {
                        ins_prog_fts.bind_text(4, prog.category.as_deref().unwrap_or(""))
                    })
                    .and_then(|_| ins_prog_fts.step())
                    .map_err(|e| e.to_string())?;

                programmes_imported += 1;
                Ok(())
            },
        );

        drop(ins_chan);
        drop(ins_alias);
        drop(del_existing_fts);
        drop(ins_prog);
        drop(ins_prog_fts);

        if let Err(msg) = parse_res {
            return Err(SqliteError {
                code: -1,
                message: msg,
            });
        }

        let matched_channels = Self::relink_channels_to_epg_in_conn(c)?;
        tx.commit()?;

        Ok(EpgImportSummary {
            channels_parsed,
            programmes_imported,
            matched_channels,
        })
    }

    fn relink_channels_to_epg_in_conn(c: &Connection) -> Result<usize> {
        // Load alias maps by tier into memory for fast O(1) resolution across tens of thousands of channels
        let mut tier1: HashMap<String, String> = HashMap::new();
        let mut tier2: HashMap<String, String> = HashMap::new();
        let mut tier3: HashMap<String, String> = HashMap::new();

        {
            let mut a_stmt =
                c.prepare("SELECT alias_key, tier, epg_channel_id FROM epg_aliases;")?;
            while a_stmt.step()? {
                let key = a_stmt.column_text(0);
                let tier = a_stmt.column_int64(1);
                let eid = a_stmt.column_text(2);
                match tier {
                    1 => {
                        tier1.insert(key, eid);
                    }
                    2 => {
                        tier2.insert(key, eid);
                    }
                    _ => {
                        tier3.insert(key, eid);
                    }
                }
            }
        }

        if tier1.is_empty() && tier2.is_empty() && tier3.is_empty() {
            return Ok(0);
        }

        let mut icons: HashMap<String, String> = HashMap::new();
        {
            let mut ic_stmt =
                c.prepare("SELECT id, icon_url FROM epg_channels WHERE icon_url IS NOT NULL;")?;
            while ic_stmt.step()? {
                if let Some(url) = ic_stmt.column_opt_text(1) {
                    icons.insert(ic_stmt.column_text(0), url);
                }
            }
        }

        let mut rows = Vec::new();
        {
            let mut ch_stmt =
                c.prepare("SELECT id, name, tvg_id, tvg_name, logo_url FROM channels;")?;
            while ch_stmt.step()? {
                rows.push((
                    ch_stmt.column_int64(0),
                    ch_stmt.column_text(1),
                    ch_stmt.column_opt_text(2),
                    ch_stmt.column_opt_text(3),
                    ch_stmt.column_opt_text(4),
                ));
            }
        }

        let mut upd = c.prepare(
            "UPDATE channels
             SET matched_epg_id = ?1,
                 logo_url = COALESCE(logo_url, ?2)
             WHERE id = ?3;",
        )?;

        let mut matched_count = 0usize;
        for (cid, name, tvg_id, tvg_name, existing_logo) in rows {
            let mut matched: Option<&String> = None;

            if let Some(ref tid) = tvg_id {
                let k = tid.trim().to_lowercase();
                if !k.is_empty() {
                    matched = tier1.get(&k).or_else(|| tier2.get(&k));
                }
            }

            if matched.is_none() {
                if let Some(ref tname) = tvg_name {
                    let (exact, short) = canonicalize_channel_keys(tname);
                    if !exact.is_empty() {
                        matched = tier2.get(&exact).or_else(|| tier1.get(&exact));
                    }
                    if matched.is_none() {
                        if let Some(ref s) = short {
                            matched = tier3.get(s);
                        }
                    }
                }
            }

            if matched.is_none() {
                let (exact, short) = canonicalize_channel_keys(&name);
                if !exact.is_empty() {
                    matched = tier2.get(&exact).or_else(|| tier1.get(&exact));
                }
                if matched.is_none() {
                    if let Some(ref s) = short {
                        matched = tier3.get(s);
                    }
                }
            }

            if let Some(epg_id) = matched {
                matched_count += 1;
                let backfill_logo = if existing_logo.is_none() {
                    icons.get(epg_id).map(String::as_str)
                } else {
                    None
                };
                upd.reset()?;
                upd.bind_text(1, epg_id)?;
                upd.bind_opt_text(2, backfill_logo)?;
                upd.bind_int64(3, cid)?;
                upd.step()?;
            }
        }

        Ok(matched_count)
    }

    pub fn list_playlists(&self) -> Result<Vec<PlaylistSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.name, p.source_kind, p.source_url, p.epg_url, p.max_connections, p.updated_at,
                    (SELECT COUNT(*) FROM channels c WHERE c.playlist_id = p.id AND c.is_hidden = 0)
             FROM playlists p
             ORDER BY p.id ASC;",
        )?;
        let mut out = Vec::new();
        while stmt.step()? {
            out.push(PlaylistSummary {
                id: stmt.column_int64(0),
                name: stmt.column_text(1),
                source_kind: stmt.column_text(2),
                source_url: stmt.column_opt_text(3),
                epg_url: stmt.column_opt_text(4),
                max_connections: stmt.column_int64(5).max(1) as u32,
                updated_at: stmt.column_int64(6),
                channel_count: stmt.column_int64(7).max(0) as usize,
            });
        }
        Ok(out)
    }

    pub fn list_groups(&self, playlist_id: Option<i64>) -> Result<Vec<GroupSummary>> {
        let sql = if playlist_id.is_some() {
            "SELECT group_name, COUNT(*) FROM channels
             WHERE is_hidden = 0 AND playlist_id = ?1
             GROUP BY group_name
             ORDER BY MIN(sort_order) ASC;"
        } else {
            "SELECT group_name, COUNT(*) FROM channels
             WHERE is_hidden = 0
             GROUP BY group_name
             ORDER BY MIN(sort_order) ASC;"
        };
        let mut stmt = self.conn.prepare(sql)?;
        if let Some(pid) = playlist_id {
            stmt.bind_int64(1, pid)?;
        }
        let mut out = Vec::new();
        while stmt.step()? {
            out.push(GroupSummary {
                name: stmt.column_text(0),
                channel_count: stmt.column_int64(1).max(0) as usize,
            });
        }
        Ok(out)
    }

    pub fn list_channels(
        &self,
        playlist_id: Option<i64>,
        group_name: Option<&str>,
        favorites_only: bool,
    ) -> Result<Vec<ChannelRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.playlist_id, c.name, c.group_name, c.tvg_id, c.matched_epg_id, c.logo_url,
                    c.catchup_mode, c.catchup_source, COALESCE(c.catchup_days, 0),
                    c.is_favorite, c.preferred_stream_idx,
                    COALESCE(s.url, ''), s.user_agent, s.referer,
                    (SELECT COUNT(*) FROM channel_streams cs WHERE cs.channel_id = c.id)
             FROM channels c
             LEFT JOIN channel_streams s
               ON s.channel_id = c.id AND s.stream_idx = c.preferred_stream_idx
             WHERE c.is_hidden = 0
               AND (?1 IS NULL OR c.playlist_id = ?1)
               AND (?2 IS NULL OR c.group_name = ?2)
               AND (?3 = 0 OR c.is_favorite = 1)
             ORDER BY c.playlist_id ASC, c.sort_order ASC;",
        )?;
        if let Some(pid) = playlist_id {
            stmt.bind_int64(1, pid)?;
        }
        stmt.bind_opt_text(2, group_name)?;
        stmt.bind_int64(3, if favorites_only { 1 } else { 0 })?;
        Self::collect_channel_rows(&mut stmt)
    }

    pub fn search_channels(&self, raw_query: &str, limit: usize) -> Result<Vec<ChannelRecord>> {
        let Some(fts_expr) = build_fts5_prefix_query(raw_query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.playlist_id, c.name, c.group_name, c.tvg_id, c.matched_epg_id, c.logo_url,
                    c.catchup_mode, c.catchup_source, COALESCE(c.catchup_days, 0),
                    c.is_favorite, c.preferred_stream_idx,
                    COALESCE(s.url, ''), s.user_agent, s.referer,
                    (SELECT COUNT(*) FROM channel_streams cs WHERE cs.channel_id = c.id)
             FROM channels_fts f
             JOIN channels c ON c.id = f.rowid
             LEFT JOIN channel_streams s
               ON s.channel_id = c.id AND s.stream_idx = c.preferred_stream_idx
             WHERE channels_fts MATCH ?1
               AND c.is_hidden = 0
             ORDER BY rank, c.sort_order ASC
             LIMIT ?2;",
        )?;
        stmt.bind_text(1, &fts_expr)?;
        stmt.bind_int64(2, limit.max(1) as i64)?;
        Self::collect_channel_rows(&mut stmt)
    }

    /// Batch query returning the active ("Now Playing") and immediate ("Up Next") programme
    /// for all matched channels in a single pass.
    pub fn list_now_playing(
        &self,
        playlist_id: Option<i64>,
        now_ts: i64,
    ) -> Result<Vec<NowPlayingItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, p.title, p.subtitle, p.start_ts, p.stop_ts,
                    nxt.title, nxt.start_ts
             FROM channels c
             JOIN epg_programmes p
               ON p.epg_channel_id = c.matched_epg_id
              AND p.start_ts <= ?1
              AND p.stop_ts > ?1
             LEFT JOIN epg_programmes nxt
               ON nxt.epg_channel_id = c.matched_epg_id
              AND nxt.start_ts = (
                  SELECT MIN(p2.start_ts)
                  FROM epg_programmes p2
                  WHERE p2.epg_channel_id = c.matched_epg_id
                    AND p2.start_ts >= p.stop_ts
              )
             WHERE c.is_hidden = 0
               AND (?2 IS NULL OR c.playlist_id = ?2)
             ORDER BY c.sort_order ASC;",
        )?;
        stmt.bind_int64(1, now_ts)?;
        if let Some(pid) = playlist_id {
            stmt.bind_int64(2, pid)?;
        }

        let mut items = Vec::new();
        while stmt.step()? {
            items.push(NowPlayingItem {
                channel_id: stmt.column_int64(0),
                title: stmt.column_text(1),
                subtitle: stmt.column_opt_text(2),
                start_ts: stmt.column_int64(3),
                stop_ts: stmt.column_int64(4),
                next_title: stmt.column_opt_text(5),
                next_start_ts: if stmt.column_opt_text(5).is_some() {
                    Some(stmt.column_int64(6))
                } else {
                    None
                },
            });
        }
        Ok(items)
    }

    /// Lists EPG programmes for `channel_id` overlapping `[from_ts, to_ts]`,
    /// automatically resolving `catchup_url` for archived past/in-progress programmes.
    pub fn list_channel_programmes(
        &self,
        channel_id: i64,
        from_ts: i64,
        to_ts: i64,
        now_ts: i64,
    ) -> Result<Vec<ChannelProgrammeRecord>> {
        let mut ch_stmt = self.conn.prepare(
            "SELECT c.matched_epg_id, c.catchup_mode, c.catchup_source, COALESCE(c.catchup_days, 7),
                    COALESCE(s.url, '')
             FROM channels c
             LEFT JOIN channel_streams s
               ON s.channel_id = c.id AND s.stream_idx = c.preferred_stream_idx
             WHERE c.id = ?1;",
        )?;
        ch_stmt.bind_int64(1, channel_id)?;
        if !ch_stmt.step()? {
            return Ok(Vec::new());
        }
        let Some(epg_id) = ch_stmt.column_opt_text(0) else {
            return Ok(Vec::new());
        };
        let catchup_mode = ch_stmt.column_opt_text(1);
        let catchup_source = ch_stmt.column_opt_text(2);
        let catchup_days = ch_stmt.column_int64(3).max(1);
        let live_url = ch_stmt.column_text(4);
        drop(ch_stmt);

        let min_archive_ts = now_ts - catchup_days * 86_400;

        let mut stmt = self.conn.prepare(
            "SELECT id, start_ts, stop_ts, title, subtitle, description, category
             FROM epg_programmes
             WHERE epg_channel_id = ?1
               AND stop_ts > ?2
               AND start_ts < ?3
             ORDER BY start_ts ASC;",
        )?;
        stmt.bind_text(1, &epg_id)?;
        stmt.bind_int64(2, from_ts)?;
        stmt.bind_int64(3, to_ts)?;

        let mut list = Vec::new();
        while stmt.step()? {
            let start_ts = stmt.column_int64(1);
            let stop_ts = stmt.column_int64(2);
            let is_live = start_ts <= now_ts && now_ts < stop_ts;

            // Catch-up is available for past programmes (or start-over of current live programme)
            // within the channel's archive retention window.
            let catchup_url = if start_ts < now_ts && stop_ts >= min_archive_ts {
                let effective_stop = stop_ts.min(now_ts);
                build_catchup_url(
                    &live_url,
                    catchup_mode.as_deref(),
                    catchup_source.as_deref(),
                    start_ts,
                    effective_stop.max(start_ts + 60),
                    now_ts,
                )
            } else {
                None
            };

            list.push(ChannelProgrammeRecord {
                id: stmt.column_int64(0),
                start_ts,
                stop_ts,
                title: stmt.column_text(3),
                subtitle: stmt.column_opt_text(4),
                description: stmt.column_opt_text(5),
                category: stmt.column_opt_text(6),
                is_live,
                catchup_url,
            });
        }
        Ok(list)
    }

    /// Global FTS5 search across all EPG programmes mapped to playable channels
    /// (powers "What's On" live match / show discovery).
    pub fn search_programmes(
        &self,
        raw_query: &str,
        now_ts: i64,
        limit: usize,
    ) -> Result<Vec<ProgrammeSearchHit>> {
        let Some(fts_expr) = build_fts5_prefix_query(raw_query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            "SELECT p.id, c.id, c.name, c.group_name,
                    p.start_ts, p.stop_ts, p.title, p.subtitle, p.category,
                    c.catchup_mode, c.catchup_source, COALESCE(c.catchup_days, 7),
                    COALESCE(s.url, '')
             FROM epg_programmes_fts f
             JOIN epg_programmes p ON p.id = f.rowid
             JOIN channels c ON c.matched_epg_id = p.epg_channel_id AND c.is_hidden = 0
             LEFT JOIN channel_streams s
               ON s.channel_id = c.id AND s.stream_idx = c.preferred_stream_idx
             WHERE epg_programmes_fts MATCH ?1
             ORDER BY
               CASE WHEN p.start_ts <= ?2 AND p.stop_ts > ?2 THEN 0
                    WHEN p.start_ts > ?2 THEN 1
                    ELSE 2 END ASC,
               ABS(p.start_ts - ?2) ASC
             LIMIT ?3;",
        )?;
        stmt.bind_text(1, &fts_expr)?;
        stmt.bind_int64(2, now_ts)?;
        stmt.bind_int64(3, limit.max(1) as i64)?;

        let mut hits = Vec::new();
        while stmt.step()? {
            let start_ts = stmt.column_int64(4);
            let stop_ts = stmt.column_int64(5);
            let is_live = start_ts <= now_ts && now_ts < stop_ts;
            let catchup_mode = stmt.column_opt_text(9);
            let catchup_source = stmt.column_opt_text(10);
            let catchup_days = stmt.column_int64(11).max(1);
            let live_url = stmt.column_text(12);

            let min_archive_ts = now_ts - catchup_days * 86_400;
            let catchup_url = if start_ts < now_ts && stop_ts >= min_archive_ts {
                build_catchup_url(
                    &live_url,
                    catchup_mode.as_deref(),
                    catchup_source.as_deref(),
                    start_ts,
                    stop_ts.min(now_ts).max(start_ts + 60),
                    now_ts,
                )
            } else {
                None
            };

            hits.push(ProgrammeSearchHit {
                programme_id: stmt.column_int64(0),
                channel_id: stmt.column_int64(1),
                channel_name: stmt.column_text(2),
                group_name: stmt.column_text(3),
                start_ts,
                stop_ts,
                title: stmt.column_text(6),
                subtitle: stmt.column_opt_text(7),
                category: stmt.column_opt_text(8),
                is_live,
                catchup_url,
            });
        }
        Ok(hits)
    }

    pub fn resolve_channel_catchup_url(
        &self,
        channel_id: i64,
        start_ts: i64,
        stop_ts: i64,
        now_ts: i64,
    ) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.catchup_mode, c.catchup_source, COALESCE(s.url, '')
             FROM channels c
             LEFT JOIN channel_streams s
               ON s.channel_id = c.id AND s.stream_idx = c.preferred_stream_idx
             WHERE c.id = ?1;",
        )?;
        stmt.bind_int64(1, channel_id)?;
        if !stmt.step()? {
            return Ok(None);
        }
        let mode = stmt.column_opt_text(0);
        let src = stmt.column_opt_text(1);
        let live_url = stmt.column_text(2);
        Ok(build_catchup_url(
            &live_url,
            mode.as_deref(),
            src.as_deref(),
            start_ts,
            stop_ts,
            now_ts,
        ))
    }

    pub fn get_channel_streams(&self, channel_id: i64) -> Result<Vec<StreamRoute>> {
        let mut stmt = self.conn.prepare(
            "SELECT url, label, user_agent, referer
             FROM channel_streams
             WHERE channel_id = ?1
             ORDER BY stream_idx ASC;",
        )?;
        stmt.bind_int64(1, channel_id)?;
        let mut routes = Vec::new();
        while stmt.step()? {
            routes.push(StreamRoute {
                url: stmt.column_text(0),
                label: stmt.column_opt_text(1),
                user_agent: stmt.column_opt_text(2),
                referer: stmt.column_opt_text(3),
            });
        }
        Ok(routes)
    }

    pub fn set_favorite(&self, channel_id: i64, is_favorite: bool) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare("UPDATE channels SET is_favorite = ?1 WHERE id = ?2;")?;
        stmt.bind_int64(1, if is_favorite { 1 } else { 0 })?;
        stmt.bind_int64(2, channel_id)?;
        stmt.step()?;
        Ok(())
    }

    pub fn set_preferred_stream(&self, channel_id: i64, stream_idx: usize) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "UPDATE channels
             SET preferred_stream_idx = ?1
             WHERE id = ?2
               AND EXISTS (
                   SELECT 1 FROM channel_streams cs
                   WHERE cs.channel_id = ?2 AND cs.stream_idx = ?1
               );",
        )?;
        stmt.bind_int64(1, stream_idx as i64)?;
        stmt.bind_int64(2, channel_id)?;
        stmt.step()?;
        Ok(())
    }

    pub fn delete_playlist(&mut self, playlist_id: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let c = tx.conn();
        {
            let mut del_fts = c.prepare(
                "DELETE FROM channels_fts WHERE rowid IN (SELECT id FROM channels WHERE playlist_id = ?1);",
            )?;
            del_fts.bind_int64(1, playlist_id)?;
            del_fts.step()?;
        }
        {
            let mut del_pl = c.prepare("DELETE FROM playlists WHERE id = ?1;")?;
            del_pl.bind_int64(1, playlist_id)?;
            del_pl.step()?;
        }
        tx.commit()
    }

    // MARK: - Persistent App & MCP Settings CRUD

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
        )?;
        stmt.bind_text(1, key)?;
        stmt.bind_text(2, value)?;
        stmt.step()?;
        Ok(())
    }

    pub fn ensure_mcp_auth_token(&self) -> Result<String> {
        let mut stmt = self
            .conn
            .prepare("SELECT value FROM app_settings WHERE key = 'mcp_auth_token';")?;
        if stmt.step()? {
            let existing = stmt.column_text(0);
            let trimmed = existing.trim();
            if trimmed.len() >= 16 {
                return Ok(trimmed.to_string());
            }
        }
        drop(stmt);
        self.regenerate_mcp_auth_token()
    }

    pub fn regenerate_mcp_auth_token(&self) -> Result<String> {
        let token = generate_secure_token();
        self.set_setting("mcp_auth_token", &token)?;
        Ok(token)
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        let mut out = AppSettings::default();
        let mut stmt = self.conn.prepare("SELECT key, value FROM app_settings;")?;
        while stmt.step()? {
            let k = stmt.column_text(0);
            let v = stmt.column_text(1);
            match k.as_str() {
                "mcp_enabled" => out.mcp_enabled = matches!(v.as_str(), "1" | "true" | "TRUE"),
                "mcp_port" => {
                    if let Ok(p) = v.parse::<u16>() {
                        if p > 0 {
                            out.mcp_port = p;
                        }
                    }
                }
                "mcp_allow_lan" => out.mcp_allow_lan = matches!(v.as_str(), "1" | "true" | "TRUE"),
                "mcp_auth_enabled" => {
                    out.mcp_auth_enabled = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "mcp_auth_token" => {
                    out.mcp_auth_token = if v.trim().is_empty() { None } else { Some(v) };
                }
                "engine_preference" => out.engine_preference = v,
                "decode_mode" => out.decode_mode = v,
                "hdr_preference" => out.hdr_preference = v,
                "preferred_audio_language" => {
                    out.preferred_audio_language =
                        if v.trim().is_empty() { None } else { Some(v) };
                }
                "background_play_offscreen" => {
                    out.background_play_offscreen = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "subtitles_enabled" => {
                    out.subtitles_enabled = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "preferred_subtitle_language" => {
                    out.preferred_subtitle_language =
                        if v.trim().is_empty() { None } else { Some(v) };
                }
                "subtitle_delay_ms" => {
                    if let Ok(d) = v.parse::<i64>() {
                        out.subtitle_delay_ms = d.clamp(-15_000, 15_000);
                    }
                }
                "subtitle_scale" => {
                    if let Ok(sc) = v.parse::<f32>() {
                        out.subtitle_scale = sc.clamp(0.5, 2.5);
                    }
                }
                "subtitle_bg_opacity" => {
                    if let Ok(op) = v.parse::<f32>() {
                        out.subtitle_bg_opacity = op.clamp(0.0, 1.0);
                    }
                }
                "subtitle_color" => {
                    out.subtitle_color = crate::sys_metrics::normalize_subtitle_color(&v);
                }
                "subtitle_style" => {
                    out.subtitle_style = match v.trim().to_ascii_lowercase().as_str() {
                        "outline" => "outline".to_string(),
                        "shadow" => "shadow".to_string(),
                        "cinema" => "cinema".to_string(),
                        _ => "boxed".to_string(),
                    };
                }
                "subtitle_font_family" => {
                    out.subtitle_font_family = match v.trim().to_ascii_lowercase().as_str() {
                        "sans" => "sans".to_string(),
                        "serif" => "serif".to_string(),
                        "mono" => "mono".to_string(),
                        _ => "system".to_string(),
                    };
                }
                "subtitle_bold" => {
                    out.subtitle_bold = matches!(v.as_str(), "1" | "true" | "TRUE");
                }
                "subtitle_position" => {
                    out.subtitle_position = match v.trim().to_ascii_lowercase().as_str() {
                        "top" => "top".to_string(),
                        "middle" => "middle".to_string(),
                        _ => "bottom".to_string(),
                    };
                }
                "ip_stack_mode" => out.ip_stack_mode = v,
                "smart_routing_enabled" => {
                    out.smart_routing_enabled = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "proxy_mode" => out.proxy_mode = v,
                "proxy_url" => {
                    out.proxy_url = if v.trim().is_empty() { None } else { Some(v) };
                }
                "no_proxy" => {
                    if !v.trim().is_empty() {
                        out.no_proxy = v;
                    }
                }
                "default_volume" => {
                    if let Ok(vol) = v.parse::<f32>() {
                        out.default_volume = vol.clamp(0.0, 1.0);
                    }
                }
                "live_snapshots_enabled" => {
                    out.live_snapshots_enabled = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "show_diagnostics_hud" => {
                    out.show_diagnostics_hud = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "target_buffer_ms" => {
                    if let Ok(ms) = v.parse::<u32>() {
                        out.target_buffer_ms = ms.clamp(150, 10_000);
                    }
                }
                "custom_user_agent" => {
                    out.custom_user_agent = if v.trim().is_empty() { None } else { Some(v) };
                }
                "theme_mode" => out.theme_mode = v,
                "accent_color" => out.accent_color = v,
                "pip_enabled" => out.pip_enabled = matches!(v.as_str(), "1" | "true" | "TRUE"),
                "auto_pip_on_background" => {
                    out.auto_pip_on_background = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "audio_output_mode" => out.audio_output_mode = v,
                "audio_output_device" => out.audio_output_device = v,
                "preview_enabled" => out.preview_enabled = matches!(v.as_str(), "1" | "true" | "TRUE"),
                "upscaling_mode" => out.upscaling_mode = v,
                "upscaling_sharpness" => {
                    if let Ok(sh) = v.parse::<f32>() {
                        out.upscaling_sharpness = sh.clamp(0.0, 1.0);
                    }
                }
                "skip_intro_mode" => out.skip_intro_mode = v,
                "skip_credits_mode" => out.skip_credits_mode = v,
                "metadata_auto_fetch" => {
                    out.metadata_auto_fetch = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "tmdb_api_key" => {
                    out.tmdb_api_key = if v.trim().is_empty() { None } else { Some(v) };
                }
                "opensubtitles_api_key" => {
                    out.opensubtitles_api_key = if v.trim().is_empty() { None } else { Some(v) };
                }
                "trakt_client_id" => {
                    out.trakt_client_id = if v.trim().is_empty() { None } else { Some(v) };
                }
                "trakt_access_token" => {
                    out.trakt_access_token = if v.trim().is_empty() { None } else { Some(v) };
                }
                "cloud_sync_mode" => out.cloud_sync_mode = v,
                "cloud_sync_url" => {
                    out.cloud_sync_url = if v.trim().is_empty() { None } else { Some(v) };
                }
                "cloud_sync_username" => {
                    out.cloud_sync_username = if v.trim().is_empty() { None } else { Some(v) };
                }
                "cloud_sync_password" => {
                    out.cloud_sync_password = if v.trim().is_empty() { None } else { Some(v) };
                }
                "parental_controls_enabled" => {
                    out.parental_controls_enabled = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "parental_max_rating" => out.parental_max_rating = v,
                "send_to_tv_enabled" => {
                    out.send_to_tv_enabled = matches!(v.as_str(), "1" | "true" | "TRUE")
                }
                "send_to_tv_port" => {
                    if let Ok(p) = v.parse::<u16>() {
                        if p >= 1024 {
                            out.send_to_tv_port = p;
                        }
                    }
                }
                "hls_max_height" => {
                    if let Ok(h) = v.parse::<u32>() {
                        out.hls_max_height = if h == 0 { 0 } else { h.clamp(144, 8640) };
                    }
                }
                "sidebar_width" => {
                    if let Ok(w) = v.parse::<u32>() {
                        out.sidebar_width = w.clamp(160, 520);
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    pub fn update_settings_json(&self, patch_json: &str) -> Result<AppSettings> {
        let parsed = parse_json(patch_json).map_err(|msg| SqliteError {
            code: -1,
            message: msg,
        })?;
        let Some(obj) = parsed.as_object() else {
            return Err(SqliteError {
                code: -1,
                message: "Expected JSON object for settings update".to_string(),
            });
        };

        for (raw_k, val) in obj {
            match raw_k.as_str() {
                "mcpEnabled" | "mcp_enabled" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("mcp_enabled", if b { "true" } else { "false" })?;
                    }
                }
                "mcpPort" | "mcp_port" => {
                    if let Some(p) = val.as_flexible_i64() {
                        if (1024..=65535).contains(&p) {
                            self.set_setting("mcp_port", &p.to_string())?;
                        }
                    }
                }
                "mcpAllowLan" | "mcp_allow_lan" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("mcp_allow_lan", if b { "true" } else { "false" })?;
                        if b {
                            let _ = self.ensure_mcp_auth_token()?;
                        }
                    }
                }
                "mcpAuthEnabled" | "mcp_auth_enabled" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("mcp_auth_enabled", if b { "true" } else { "false" })?;
                        if b {
                            let _ = self.ensure_mcp_auth_token()?;
                        }
                    }
                }
                "mcpAuthToken" | "mcp_auth_token" => {
                    let clean = val.as_str().unwrap_or("").trim();
                    self.set_setting("mcp_auth_token", clean)?;
                }
                "regenerateMcpAuthToken" | "regenerate_mcp_auth_token" => {
                    if val.as_bool() == Some(true) {
                        let _ = self.regenerate_mcp_auth_token()?;
                    }
                }
                "enginePreference" | "engine_preference" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "rust" | "force_rust" => "rust",
                            "mpv" | "libmpv" => "mpv",
                            "native_fallback" | "avplayer" | "exoplayer" | "fallback" => {
                                "native_fallback"
                            }
                            _ => "auto",
                        };
                        self.set_setting("engine_preference", norm)?;
                    }
                }
                "decodeMode" | "decode_mode" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "hardware" | "hw" => "hardware",
                            "software" | "sw" | "cpu" => "software",
                            _ => "auto",
                        };
                        self.set_setting("decode_mode", norm)?;
                    }
                }
                "hdrPreference" | "hdr_preference" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "dolby_vision" | "dv" | "dovi" => "dolby_vision",
                            "hdr10" | "hdr10+" | "pq" => "hdr10",
                            "hlg" => "hlg",
                            "sdr" | "force_sdr" => "sdr",
                            _ => "auto",
                        };
                        self.set_setting("hdr_preference", norm)?;
                    }
                }
                "preferredAudioLanguage" | "preferred_audio_language" => {
                    let s = val.as_str().unwrap_or("").trim().to_ascii_lowercase();
                    self.set_setting("preferred_audio_language", &s)?;
                }
                "backgroundPlayOffscreen" | "background_play_offscreen" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting(
                            "background_play_offscreen",
                            if b { "true" } else { "false" },
                        )?;
                    }
                }
                "subtitlesEnabled" | "subtitles_enabled" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("subtitles_enabled", if b { "true" } else { "false" })?;
                    }
                }
                "preferredSubtitleLanguage" | "preferred_subtitle_language" => {
                    let s = val.as_str().unwrap_or("").trim().to_ascii_lowercase();
                    self.set_setting("preferred_subtitle_language", &s)?;
                }
                "subtitleDelayMs" | "subtitle_delay_ms" => {
                    if let Some(d) = val.as_flexible_i64() {
                        self.set_setting(
                            "subtitle_delay_ms",
                            &d.clamp(-15_000, 15_000).to_string(),
                        )?;
                    }
                }
                "subtitleScale" | "subtitle_scale" => {
                    if let Some(f) = val.as_f64() {
                        self.set_setting(
                            "subtitle_scale",
                            &format!("{:.2}", (f as f32).clamp(0.5, 2.5)),
                        )?;
                    }
                }
                "subtitleBgOpacity" | "subtitle_bg_opacity" => {
                    if let Some(f) = val.as_f64() {
                        self.set_setting(
                            "subtitle_bg_opacity",
                            &format!("{:.2}", (f as f32).clamp(0.0, 1.0)),
                        )?;
                    }
                }
                "subtitleColor" | "subtitle_color" => {
                    if let Some(s) = val.as_str() {
                        let norm = crate::sys_metrics::normalize_subtitle_color(s);
                        self.set_setting("subtitle_color", &norm)?;
                    }
                }
                "subtitleStyle" | "subtitle_style" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "outline" => "outline",
                            "shadow" => "shadow",
                            "cinema" => "cinema",
                            _ => "boxed",
                        };
                        self.set_setting("subtitle_style", norm)?;
                    }
                }
                "subtitleFontFamily" | "subtitle_font_family" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "sans" => "sans",
                            "serif" => "serif",
                            "mono" => "mono",
                            _ => "system",
                        };
                        self.set_setting("subtitle_font_family", norm)?;
                    }
                }
                "subtitleBold" | "subtitle_bold" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("subtitle_bold", if b { "true" } else { "false" })?;
                    }
                }
                "subtitlePosition" | "subtitle_position" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "top" => "top",
                            "middle" => "middle",
                            _ => "bottom",
                        };
                        self.set_setting("subtitle_position", norm)?;
                    }
                }
                "ipStackMode" | "ip_stack_mode" => {
                    if let Some(s) = val.as_str() {
                        let norm = crate::network::IpStackMode::from_code(s).as_code();
                        self.set_setting("ip_stack_mode", norm)?;
                    }
                }
                "smartRoutingEnabled" | "smart_routing_enabled" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting(
                            "smart_routing_enabled",
                            if b { "true" } else { "false" },
                        )?;
                    }
                }
                "proxyMode" | "proxy_mode" => {
                    if let Some(s) = val.as_str() {
                        let norm = crate::network::ProxyRoutingMode::from_code(s).as_code();
                        self.set_setting("proxy_mode", norm)?;
                    }
                }
                "proxyUrl" | "proxy_url" => {
                    let s = val.as_str().unwrap_or("").trim();
                    self.set_setting("proxy_url", s)?;
                }
                "noProxy" | "no_proxy" => {
                    if let Some(s) = val.as_str() {
                        let clean = s.trim();
                        if !clean.is_empty() {
                            self.set_setting("no_proxy", clean)?;
                        }
                    }
                }
                "defaultVolume" | "default_volume" => {
                    if let Some(f) = val.as_f64() {
                        self.set_setting(
                            "default_volume",
                            &format!("{:.3}", (f as f32).clamp(0.0, 1.0)),
                        )?;
                    }
                }
                "liveSnapshotsEnabled" | "live_snapshots_enabled" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting(
                            "live_snapshots_enabled",
                            if b { "true" } else { "false" },
                        )?;
                    }
                }
                "showDiagnosticsHud" | "show_diagnostics_hud" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting(
                            "show_diagnostics_hud",
                            if b { "true" } else { "false" },
                        )?;
                    }
                }
                "targetBufferMs" | "target_buffer_ms" => {
                    if let Some(ms) = val.as_flexible_i64() {
                        self.set_setting("target_buffer_ms", &ms.clamp(150, 10_000).to_string())?;
                    }
                }
                "customUserAgent" | "custom_user_agent" => {
                    let s = val.as_str().unwrap_or("");
                    self.set_setting("custom_user_agent", s)?;
                }
                "themeMode" | "theme_mode" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "system" => "system",
                            "amoled" | "amoled_black" | "black" => "amoled_black",
                            "light" => "light",
                            _ => "dark_cinema",
                        };
                        self.set_setting("theme_mode", norm)?;
                    }
                }
                "accentColor" | "accent_color" => {
                    if let Some(s) = val.as_str() {
                        let clean = s.trim().to_ascii_lowercase();
                        if !clean.is_empty() {
                            self.set_setting("accent_color", &clean)?;
                        }
                    }
                }
                "pipEnabled" | "pip_enabled" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("pip_enabled", if b { "true" } else { "false" })?;
                    }
                }
                "autoPipOnBackground" | "auto_pip_on_background" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("auto_pip_on_background", if b { "true" } else { "false" })?;
                    }
                }
                "audioOutputMode" | "audio_output_mode" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "stereo" => "stereo",
                            "surround" => "surround",
                            "passthrough" | "hdmi_passthrough" => "passthrough",
                            "spatial" => "spatial",
                            _ => "auto",
                        };
                        self.set_setting("audio_output_mode", norm)?;
                    }
                }
                "audioOutputDevice" | "audio_output_device" => {
                    if let Some(s) = val.as_str() {
                        self.set_setting("audio_output_device", s.trim())?;
                    }
                }
                "previewEnabled" | "preview_enabled" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("preview_enabled", if b { "true" } else { "false" })?;
                    }
                }
                "upscalingMode" | "upscaling_mode" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "lanczos" => "lanczos",
                            "ai_cas" | "ai" | "cas" | "spatial" => "ai_cas",
                            _ => "off",
                        };
                        self.set_setting("upscaling_mode", norm)?;
                    }
                }
                "upscalingSharpness" | "upscaling_sharpness" => {
                    if let Some(f) = val.as_f64() {
                        self.set_setting(
                            "upscaling_sharpness",
                            &format!("{:.2}", (f as f32).clamp(0.0, 1.0)),
                        )?;
                    }
                }
                "skipIntroMode" | "skip_intro_mode" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "off" => "off",
                            "auto" => "auto",
                            _ => "button",
                        };
                        self.set_setting("skip_intro_mode", norm)?;
                    }
                }
                "skipCreditsMode" | "skip_credits_mode" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "off" => "off",
                            "auto" => "auto",
                            _ => "button",
                        };
                        self.set_setting("skip_credits_mode", norm)?;
                    }
                }
                "metadataAutoFetch" | "metadata_auto_fetch" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("metadata_auto_fetch", if b { "true" } else { "false" })?;
                    }
                }
                "tmdbApiKey" | "tmdb_api_key" => {
                    self.set_setting("tmdb_api_key", val.as_str().unwrap_or("").trim())?;
                }
                "opensubtitlesApiKey" | "opensubtitles_api_key" => {
                    self.set_setting("opensubtitles_api_key", val.as_str().unwrap_or("").trim())?;
                }
                "traktClientId" | "trakt_client_id" => {
                    self.set_setting("trakt_client_id", val.as_str().unwrap_or("").trim())?;
                }
                "traktAccessToken" | "trakt_access_token" => {
                    self.set_setting("trakt_access_token", val.as_str().unwrap_or("").trim())?;
                }
                "cloudSyncMode" | "cloud_sync_mode" => {
                    if let Some(s) = val.as_str() {
                        let norm = match s.trim().to_ascii_lowercase().as_str() {
                            "icloud" => "icloud",
                            "webdav" => "webdav",
                            _ => "off",
                        };
                        self.set_setting("cloud_sync_mode", norm)?;
                    }
                }
                "cloudSyncUrl" | "cloud_sync_url" => {
                    self.set_setting("cloud_sync_url", val.as_str().unwrap_or("").trim())?;
                }
                "cloudSyncUsername" | "cloud_sync_username" => {
                    self.set_setting("cloud_sync_username", val.as_str().unwrap_or("").trim())?;
                }
                "cloudSyncPassword" | "cloud_sync_password" => {
                    self.set_setting("cloud_sync_password", val.as_str().unwrap_or("").trim())?;
                }
                "parentalControlsEnabled" | "parental_controls_enabled" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("parental_controls_enabled", if b { "true" } else { "false" })?;
                    }
                }
                "parentalMaxRating" | "parental_max_rating" => {
                    if let Some(s) = val.as_str() {
                        let clean = s.trim();
                        self.set_setting(
                            "parental_max_rating",
                            if clean.is_empty() { "unrestricted" } else { clean },
                        )?;
                    }
                }
                "sendToTvEnabled" | "send_to_tv_enabled" => {
                    if let Some(b) = val.as_bool() {
                        self.set_setting("send_to_tv_enabled", if b { "true" } else { "false" })?;
                    }
                }
                "sendToTvPort" | "send_to_tv_port" => {
                    if let Some(p) = val.as_flexible_i64() {
                        if (1024..=65535).contains(&p) {
                            self.set_setting("send_to_tv_port", &p.to_string())?;
                        }
                    }
                }
                "hlsMaxHeight" | "hls_max_height" => {
                    let parsed_h = if let Some(h) = val.as_flexible_i64() {
                        Some(if h <= 0 { 0u32 } else { (h as u32).clamp(144, 8640) })
                    } else if let Some(s) = val.as_str() {
                        let clean = s.trim().trim_end_matches(['p', 'P']);
                        if clean.is_empty() || clean.eq_ignore_ascii_case("auto") {
                            Some(0u32)
                        } else {
                            clean.parse::<u32>().ok().map(|h| if h == 0 { 0 } else { h.clamp(144, 8640) })
                        }
                    } else {
                        None
                    };
                    if let Some(h) = parsed_h {
                        self.set_setting("hls_max_height", &h.to_string())?;
                    }
                }
                "sidebarWidth" | "sidebar_width" => {
                    if let Some(w) = val.as_flexible_i64() {
                        let clamped = w.clamp(160, 520);
                        self.set_setting("sidebar_width", &clamped.to_string())?;
                    }
                }
                _ => {}
            }
        }
        self.get_settings()
    }

    // MARK: - Extended Source (Playlist) & Channel CRUD for MCP and Editor UI

    pub fn get_playlist(&self, playlist_id: i64) -> Result<Option<PlaylistSummary>> {
        Ok(self
            .list_playlists()?
            .into_iter()
            .find(|p| p.id == playlist_id))
    }

    pub fn create_empty_playlist(
        &self,
        name: &str,
        source_url: Option<&str>,
        epg_url: Option<&str>,
        max_connections: u32,
    ) -> Result<PlaylistSummary> {
        let now = unix_now();
        let clean_name = if name.trim().is_empty() {
            "Custom Channels"
        } else {
            name.trim()
        };
        let mut stmt = self.conn.prepare(
            "INSERT INTO playlists (name, source_kind, source_url, epg_url, max_connections, updated_at)
             VALUES (?1, 'custom', ?2, ?3, ?4, ?5);",
        )?;
        stmt.bind_text(1, clean_name)?;
        stmt.bind_opt_text(2, source_url)?;
        stmt.bind_opt_text(3, epg_url)?;
        stmt.bind_int64(4, max_connections.max(1) as i64)?;
        stmt.bind_int64(5, now)?;
        stmt.step()?;
        let pid = self.conn.last_insert_rowid();
        Ok(PlaylistSummary {
            id: pid,
            name: clean_name.to_string(),
            source_kind: "custom".to_string(),
            source_url: source_url.map(String::from),
            epg_url: epg_url.map(String::from),
            max_connections: max_connections.max(1),
            channel_count: 0,
            updated_at: now,
        })
    }

    pub fn update_playlist(
        &self,
        playlist_id: i64,
        name: Option<&str>,
        source_url: Option<&str>,
        epg_url: Option<&str>,
        max_connections: Option<u32>,
    ) -> Result<Option<PlaylistSummary>> {
        let Some(existing) = self.get_playlist(playlist_id)? else {
            return Ok(None);
        };
        let new_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&existing.name);
        let new_src = match source_url {
            Some("") => None,
            Some(s) => Some(s),
            None => existing.source_url.as_deref(),
        };
        let new_epg = match epg_url {
            Some("") => None,
            Some(s) => Some(s),
            None => existing.epg_url.as_deref(),
        };
        let new_max = max_connections.unwrap_or(existing.max_connections).max(1);
        let now = unix_now();

        let mut stmt = self.conn.prepare(
            "UPDATE playlists
             SET name = ?1, source_url = ?2, epg_url = ?3, max_connections = ?4, updated_at = ?5
             WHERE id = ?6;",
        )?;
        stmt.bind_text(1, new_name)?;
        stmt.bind_opt_text(2, new_src)?;
        stmt.bind_opt_text(3, new_epg)?;
        stmt.bind_int64(4, new_max as i64)?;
        stmt.bind_int64(5, now)?;
        stmt.bind_int64(6, playlist_id)?;
        stmt.step()?;
        self.get_playlist(playlist_id)
    }

    pub fn get_channel_by_id(&self, channel_id: i64) -> Result<Option<ChannelRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.playlist_id, c.name, c.group_name, c.tvg_id, c.matched_epg_id, c.logo_url,
                    c.catchup_mode, c.catchup_source, COALESCE(c.catchup_days, 0),
                    c.is_favorite, c.preferred_stream_idx,
                    COALESCE(s.url, ''), s.user_agent, s.referer,
                    (SELECT COUNT(*) FROM channel_streams cs WHERE cs.channel_id = c.id)
             FROM channels c
             LEFT JOIN channel_streams s
               ON s.channel_id = c.id AND s.stream_idx = c.preferred_stream_idx
             WHERE c.id = ?1;",
        )?;
        stmt.bind_int64(1, channel_id)?;
        Ok(Self::collect_channel_rows(&mut stmt)?.into_iter().next())
    }

    pub fn list_channels_with_visibility(
        &self,
        playlist_id: Option<i64>,
        group_name: Option<&str>,
        favorites_only: bool,
        include_hidden: bool,
    ) -> Result<Vec<ChannelRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.playlist_id, c.name, c.group_name, c.tvg_id, c.matched_epg_id, c.logo_url,
                    c.catchup_mode, c.catchup_source, COALESCE(c.catchup_days, 0),
                    c.is_favorite, c.preferred_stream_idx,
                    COALESCE(s.url, ''), s.user_agent, s.referer,
                    (SELECT COUNT(*) FROM channel_streams cs WHERE cs.channel_id = c.id)
             FROM channels c
             LEFT JOIN channel_streams s
               ON s.channel_id = c.id AND s.stream_idx = c.preferred_stream_idx
             WHERE (?4 = 1 OR c.is_hidden = 0)
               AND (?1 IS NULL OR c.playlist_id = ?1)
               AND (?2 IS NULL OR c.group_name = ?2)
               AND (?3 = 0 OR c.is_favorite = 1)
             ORDER BY c.playlist_id ASC, c.sort_order ASC;",
        )?;
        if let Some(pid) = playlist_id {
            stmt.bind_int64(1, pid)?;
        }
        stmt.bind_opt_text(2, group_name)?;
        stmt.bind_int64(3, if favorites_only { 1 } else { 0 })?;
        stmt.bind_int64(4, if include_hidden { 1 } else { 0 })?;
        Self::collect_channel_rows(&mut stmt)
    }

    /// Lists or searches channels while enforcing `playlist_id`, `group_name`, `favorites_only`,
    /// and transport/protocol filters (`"all"`, `"m3u8"`, `"ts"`, `"udp_rtp"`, `"flv"`, `"catchup"`, `"multi_route"`, `"favorites"`).
    pub fn list_channels_filtered(
        &self,
        playlist_id: Option<i64>,
        group_name: Option<&str>,
        favorites_only: bool,
        stream_filter: Option<&str>,
        search_query: Option<&str>,
        include_hidden: bool,
    ) -> Result<Vec<ChannelRecord>> {
        let filter_norm = stream_filter
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let eff_fav = favorites_only || filter_norm == "favorites";
        let grp = group_name.map(str::trim).filter(|s| !s.is_empty());
        let query_trimmed = search_query.map(str::trim).filter(|s| !s.is_empty());

        let base_rows = if let Some(q) = query_trimmed {
            if let Some(fts_expr) = build_fts5_prefix_query(q) {
                let mut stmt = self.conn.prepare(
                    "SELECT c.id, c.playlist_id, c.name, c.group_name, c.tvg_id, c.matched_epg_id, c.logo_url,
                            c.catchup_mode, c.catchup_source, COALESCE(c.catchup_days, 0),
                            c.is_favorite, c.preferred_stream_idx,
                            COALESCE(s.url, ''), s.user_agent, s.referer,
                            (SELECT COUNT(*) FROM channel_streams cs WHERE cs.channel_id = c.id)
                     FROM channels_fts f
                     JOIN channels c ON c.id = f.rowid
                     LEFT JOIN channel_streams s
                       ON s.channel_id = c.id AND s.stream_idx = c.preferred_stream_idx
                     WHERE channels_fts MATCH ?1
                       AND (?2 = 1 OR c.is_hidden = 0)
                       AND (?3 IS NULL OR c.playlist_id = ?3)
                       AND (?4 IS NULL OR c.group_name = ?4)
                       AND (?5 = 0 OR c.is_favorite = 1)
                     ORDER BY rank, c.sort_order ASC;",
                )?;
                stmt.bind_text(1, &fts_expr)?;
                stmt.bind_int64(2, if include_hidden { 1 } else { 0 })?;
                if let Some(pid) = playlist_id.filter(|&id| id > 0) {
                    stmt.bind_int64(3, pid)?;
                }
                stmt.bind_opt_text(4, grp)?;
                stmt.bind_int64(5, if eff_fav { 1 } else { 0 })?;
                let hits = Self::collect_channel_rows(&mut stmt)?;
                if !hits.is_empty() {
                    hits
                } else {
                    let ql = q.to_lowercase();
                    self.list_channels_with_visibility(
                        playlist_id.filter(|&id| id > 0),
                        grp,
                        eff_fav,
                        include_hidden,
                    )?
                    .into_iter()
                    .filter(|c| {
                        c.name.to_lowercase().contains(&ql)
                            || c.group_name.to_lowercase().contains(&ql)
                    })
                    .collect()
                }
            } else {
                let ql = q.to_lowercase();
                self.list_channels_with_visibility(
                    playlist_id.filter(|&id| id > 0),
                    grp,
                    eff_fav,
                    include_hidden,
                )?
                .into_iter()
                .filter(|c| {
                    c.name.to_lowercase().contains(&ql)
                        || c.group_name.to_lowercase().contains(&ql)
                })
                .collect()
            }
        } else {
            self.list_channels_with_visibility(
                playlist_id.filter(|&id| id > 0),
                grp,
                eff_fav,
                include_hidden,
            )?
        };

        if filter_norm.is_empty() || filter_norm == "all" || filter_norm == "favorites" {
            return Ok(base_rows);
        }

        let mut filtered = Vec::with_capacity(base_rows.len());
        for ch in base_rows {
            if matches_stream_protocol_filter(
                &ch.active_url,
                &[],
                ch.has_catchup,
                ch.stream_count,
                &filter_norm,
            ) {
                filtered.push(ch);
                continue;
            }
            if ch.stream_count > 1 {
                if let Ok(routes) = self.get_channel_streams(ch.id) {
                    let refs: Vec<&str> = routes.iter().map(|r| r.url.as_str()).collect();
                    if matches_stream_protocol_filter(
                        &ch.active_url,
                        &refs,
                        ch.has_catchup,
                        ch.stream_count,
                        &filter_norm,
                    ) {
                        filtered.push(ch);
                    }
                }
            }
        }
        Ok(filtered)
    }

    pub fn add_channel(
        &mut self,
        playlist_id: Option<i64>,
        name: &str,
        group_name: &str,
        stream_url: &str,
        logo_url: Option<&str>,
        tvg_id: Option<&str>,
        user_agent: Option<&str>,
        referer: Option<&str>,
    ) -> Result<ChannelRecord> {
        let target_pid = match playlist_id.filter(|&id| id > 0) {
            Some(pid) if self.get_playlist(pid)?.is_some() => pid,
            _ => {
                if let Some(custom) = self
                    .list_playlists()?
                    .into_iter()
                    .find(|p| p.source_kind == "custom" || p.name == "Custom Channels")
                {
                    custom.id
                } else {
                    self.create_empty_playlist("Custom Channels", None, None, 4)?
                        .id
                }
            }
        };

        let clean_name = if name.trim().is_empty() {
            "Unnamed Channel"
        } else {
            name.trim()
        };
        let clean_group = if group_name.trim().is_empty() {
            "Custom"
        } else {
            group_name.trim()
        };

        let tx = self.conn.transaction()?;
        let c = tx.conn();
        let next_order = {
            let mut st = c.prepare(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM channels WHERE playlist_id = ?1;",
            )?;
            st.bind_int64(1, target_pid)?;
            if st.step()? {
                st.column_int64(0)
            } else {
                0
            }
        };

        let ch_id = {
            let mut ins = c.prepare(
                "INSERT INTO channels (
                    playlist_id, group_name, name, tvg_id, tvg_name, logo_url, sort_order
                 ) VALUES (?1, ?2, ?3, ?4, ?3, ?5, ?6);",
            )?;
            ins.bind_int64(1, target_pid)?;
            ins.bind_text(2, clean_group)?;
            ins.bind_text(3, clean_name)?;
            ins.bind_opt_text(4, tvg_id)?;
            ins.bind_opt_text(5, logo_url)?;
            ins.bind_int64(6, next_order)?;
            ins.step()?;
            c.last_insert_rowid()
        };

        {
            let mut ins_s = c.prepare(
                "INSERT INTO channel_streams (channel_id, stream_idx, label, url, user_agent, referer)
                 VALUES (?1, 0, 'Primary', ?2, ?3, ?4);",
            )?;
            ins_s.bind_int64(1, ch_id)?;
            ins_s.bind_text(2, stream_url.trim())?;
            ins_s.bind_opt_text(3, user_agent)?;
            ins_s.bind_opt_text(4, referer)?;
            ins_s.step()?;
        }

        {
            let mut ins_fts = c.prepare(
                "INSERT INTO channels_fts (rowid, name, group_name, tvg_name)
                 VALUES (?1, ?2, ?3, ?2);",
            )?;
            ins_fts.bind_int64(1, ch_id)?;
            ins_fts.bind_text(2, clean_name)?;
            ins_fts.bind_text(3, clean_group)?;
            ins_fts.step()?;
        }
        tx.commit()?;

        self.get_channel_by_id(ch_id)?.ok_or_else(|| SqliteError {
            code: -1,
            message: "Failed to load newly inserted channel".to_string(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_channel(
        &mut self,
        channel_id: i64,
        name: Option<&str>,
        group_name: Option<&str>,
        stream_url: Option<&str>,
        logo_url: Option<&str>,
        tvg_id: Option<&str>,
        is_favorite: Option<bool>,
        is_hidden: Option<bool>,
        preferred_stream_idx: Option<usize>,
    ) -> Result<Option<ChannelRecord>> {
        let Some(existing) = self.get_channel_by_id(channel_id)? else {
            return Ok(None);
        };

        let new_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&existing.name);
        let new_group = group_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&existing.group_name);
        let new_logo = match logo_url {
            Some("") => None,
            Some(s) => Some(s),
            None => existing.logo_url.as_deref(),
        };
        let new_tvg = match tvg_id {
            Some("") => None,
            Some(s) => Some(s),
            None => existing.tvg_id.as_deref(),
        };
        let new_fav = is_favorite.unwrap_or(existing.is_favorite);
        let new_pref = preferred_stream_idx.unwrap_or(existing.preferred_stream_idx);

        let tx = self.conn.transaction()?;
        let c = tx.conn();
        {
            let mut up = c.prepare(
                "UPDATE channels
                 SET name = ?1,
                     group_name = ?2,
                     logo_url = ?3,
                     tvg_id = ?4,
                     is_favorite = ?5,
                     preferred_stream_idx = ?6,
                     is_hidden = COALESCE(?7, is_hidden)
                 WHERE id = ?8;",
            )?;
            up.bind_text(1, new_name)?;
            up.bind_text(2, new_group)?;
            up.bind_opt_text(3, new_logo)?;
            up.bind_opt_text(4, new_tvg)?;
            up.bind_int64(5, if new_fav { 1 } else { 0 })?;
            up.bind_int64(6, new_pref as i64)?;
            if let Some(hid) = is_hidden {
                up.bind_int64(7, if hid { 1 } else { 0 })?;
            }
            up.bind_int64(8, channel_id)?;
            up.step()?;
        }

        if let Some(url_str) = stream_url.map(str::trim).filter(|s| !s.is_empty()) {
            let mut up_s = c.prepare(
                "INSERT INTO channel_streams (channel_id, stream_idx, label, url)
                 VALUES (?1, ?2, 'Primary', ?3)
                 ON CONFLICT(channel_id, stream_idx) DO UPDATE SET url = excluded.url;",
            )?;
            up_s.bind_int64(1, channel_id)?;
            up_s.bind_int64(2, new_pref as i64)?;
            up_s.bind_text(3, url_str)?;
            up_s.step()?;
        }

        {
            let mut del_fts = c.prepare("DELETE FROM channels_fts WHERE rowid = ?1;")?;
            del_fts.bind_int64(1, channel_id)?;
            del_fts.step()?;

            let mut ins_fts = c.prepare(
                "INSERT INTO channels_fts (rowid, name, group_name, tvg_name)
                 VALUES (?1, ?2, ?3, ?2);",
            )?;
            ins_fts.bind_int64(1, channel_id)?;
            ins_fts.bind_text(2, new_name)?;
            ins_fts.bind_text(3, new_group)?;
            ins_fts.step()?;
        }
        tx.commit()?;

        self.get_channel_by_id(channel_id)
    }

    pub fn delete_channel(&mut self, channel_id: i64) -> Result<bool> {
        if self.get_channel_by_id(channel_id)?.is_none() {
            return Ok(false);
        }
        let tx = self.conn.transaction()?;
        let c = tx.conn();
        {
            let mut del_fts = c.prepare("DELETE FROM channels_fts WHERE rowid = ?1;")?;
            del_fts.bind_int64(1, channel_id)?;
            del_fts.step()?;
        }
        {
            let mut del_s = c.prepare("DELETE FROM channel_streams WHERE channel_id = ?1;")?;
            del_s.bind_int64(1, channel_id)?;
            del_s.step()?;
        }
        {
            let mut del_c = c.prepare("DELETE FROM channels WHERE id = ?1;")?;
            del_c.bind_int64(1, channel_id)?;
            del_c.step()?;
        }
        tx.commit()?;
        Ok(true)
    }

    fn collect_channel_rows(stmt: &mut crate::sqlite::Statement<'_>) -> Result<Vec<ChannelRecord>> {
        let mut out = Vec::new();
        while stmt.step()? {
            let cmode = stmt.column_opt_text(7);
            let csrc = stmt.column_opt_text(8);
            let cdays = stmt.column_int64(9).max(0) as u32;
            let has_catchup = cmode
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
                .is_some()
                || csrc.as_deref().map_or(false, |s| !s.trim().is_empty());

            out.push(ChannelRecord {
                id: stmt.column_int64(0),
                playlist_id: stmt.column_int64(1),
                name: stmt.column_text(2),
                group_name: stmt.column_text(3),
                tvg_id: stmt.column_opt_text(4),
                matched_epg_id: stmt.column_opt_text(5),
                logo_url: stmt.column_opt_text(6),
                has_catchup,
                catchup_days: if has_catchup && cdays == 0 { 7 } else { cdays },
                is_favorite: stmt.column_int64(10) != 0,
                preferred_stream_idx: stmt.column_int64(11).max(0) as usize,
                active_url: stmt.column_text(12),
                active_user_agent: stmt.column_opt_text(13),
                active_referer: stmt.column_opt_text(14),
                stream_count: stmt.column_int64(15).max(0) as usize,
            });
        }
        Ok(out)
    }
}

fn build_fts5_prefix_query(raw: &str) -> Option<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            parts.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    if parts.is_empty() {
        return None;
    }
    let expr = parts
        .into_iter()
        .map(|tok| format!("\"{}\"*", tok))
        .collect::<Vec<_>>()
        .join(" AND ");
    Some(expr)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn generate_secure_token() -> String {
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let mut hasher = Sha256::new();

    #[cfg(unix)]
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;

        let mut buf = [0u8; 32];
        if f.read_exact(&mut buf).is_ok() {
            hasher.update(buf);
        }
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    hasher.update(nanos.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    hasher.update(seq.to_le_bytes());
    let stack_anchor: u8 = 0;
    hasher.update((&stack_anchor as *const u8 as usize).to_le_bytes());
    // Mix thread id debug representation + RandomState entropy (uses OS getrandom/BCryptGenRandom under the hood)
    let rs = std::collections::hash_map::RandomState::new();
    let h1 = std::hash::BuildHasher::hash_one(&rs, nanos ^ (seq as u128));
    let h2 = std::hash::BuildHasher::hash_one(&rs, seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    hasher.update(h1.to_le_bytes());
    hasher.update(h2.to_le_bytes());

    let digest = hasher.finalize();
    let mut out = String::with_capacity(48);
    out.push_str("frt_");
    for byte in &digest[..22] {
        out.push_str(&format!("{:02x}", byte));
    }
    out
}
