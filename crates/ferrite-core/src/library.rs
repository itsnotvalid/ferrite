// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Universal Media Library data models, Collections/Playlists (Shuffle & Loop),
//! 2D Multi-Channel TV Guide grid, Backup & Restore (.ferritebackup.json),
//! Parental Controls PIN & rating filters, and Plugin persistence.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::json::{parse_json, push_json_opt_str, push_json_str};
use crate::media_servers::MediaItemUpsertInput;
use crate::plugins::{builtin_plugin_manifests, parse_plugin_manifest, PluginRecord};
use crate::sha256::hash_parental_pin;
use crate::sqlite::{Result, SqliteError};
use crate::store::{CatalogStore, ChannelProgrammeRecord, ChannelRecord};
use crate::vfs::build_item_from_path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaShareRecord {
    pub id: i64,
    pub name: String,
    pub protocol: String,
    pub endpoint_url: String,
    pub username: Option<String>,
    pub secret_token: Option<String>,
    pub root_path: String,
    pub is_locked: bool,
    pub item_count: usize,
    pub updated_at: i64,
}

impl MediaShareRecord {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"id\":");
        out.push_str(&self.id.to_string());
        out.push_str(",\"name\":");
        push_json_str(out, &self.name);
        out.push_str(",\"protocol\":");
        push_json_str(out, &self.protocol);
        out.push_str(",\"endpointUrl\":");
        push_json_str(out, &self.endpoint_url);
        out.push_str(",\"username\":");
        push_json_opt_str(out, self.username.as_deref());
        out.push_str(",\"hasToken\":");
        out.push_str(if self.secret_token.as_deref().map_or(false, |s| !s.is_empty()) {
            "true"
        } else {
            "false"
        });
        out.push_str(",\"rootPath\":");
        push_json_str(out, &self.root_path);
        out.push_str(",\"isLocked\":");
        out.push_str(if self.is_locked { "true" } else { "false" });
        out.push_str(",\"itemCount\":");
        out.push_str(&self.item_count.to_string());
        out.push_str(",\"updatedAt\":");
        out.push_str(&self.updated_at.to_string());
        out.push('}');
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemRecord {
    pub id: i64,
    pub share_id: Option<i64>,
    pub remote_id: Option<String>,
    pub media_kind: String,
    pub title: String,
    pub clean_title: String,
    pub series_title: Option<String>,
    pub season_num: Option<u32>,
    pub episode_num: Option<u32>,
    pub year: Option<u32>,
    pub duration_ms: i64,
    pub position_ms: i64,
    pub is_watched: bool,
    pub is_favorite: bool,
    pub user_rating: i32,
    pub content_rating: Option<String>,
    pub overview: Option<String>,
    pub genres: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub trailer_url: Option<String>,
    pub stream_url: String,
    pub subtitle_url: Option<String>,
    pub container_ext: Option<String>,
    pub video_codec: Option<String>,
    pub hdr_tag: Option<String>,
    pub audio_tag: Option<String>,
    pub resolution_tag: Option<String>,
    pub tmdb_id: Option<String>,
    pub imdb_id: Option<String>,
    pub intro_start_ms: Option<i64>,
    pub intro_end_ms: Option<i64>,
    pub credits_start_ms: Option<i64>,
    pub credits_end_ms: Option<i64>,
    pub last_played_at: i64,
    pub updated_at: i64,
}

impl MediaItemRecord {
    pub fn to_json(&self, out: &mut String) {
        let opt_i64 = |v: Option<i64>, o: &mut String| match v {
            Some(x) => o.push_str(&x.to_string()),
            None => o.push_str("null"),
        };
        let opt_u32 = |v: Option<u32>, o: &mut String| match v {
            Some(x) => o.push_str(&x.to_string()),
            None => o.push_str("null"),
        };
        out.push_str("{\"id\":");
        out.push_str(&self.id.to_string());
        out.push_str(",\"shareId\":");
        opt_i64(self.share_id, out);
        out.push_str(",\"remoteId\":");
        push_json_opt_str(out, self.remote_id.as_deref());
        out.push_str(",\"mediaKind\":");
        push_json_str(out, &self.media_kind);
        out.push_str(",\"title\":");
        push_json_str(out, &self.title);
        out.push_str(",\"cleanTitle\":");
        push_json_str(out, &self.clean_title);
        out.push_str(",\"seriesTitle\":");
        push_json_opt_str(out, self.series_title.as_deref());
        out.push_str(",\"seasonNum\":");
        opt_u32(self.season_num, out);
        out.push_str(",\"episodeNum\":");
        opt_u32(self.episode_num, out);
        out.push_str(",\"year\":");
        opt_u32(self.year, out);
        out.push_str(",\"durationMs\":");
        out.push_str(&self.duration_ms.to_string());
        out.push_str(",\"positionMs\":");
        out.push_str(&self.position_ms.to_string());
        out.push_str(",\"isWatched\":");
        out.push_str(if self.is_watched { "true" } else { "false" });
        out.push_str(",\"isFavorite\":");
        out.push_str(if self.is_favorite { "true" } else { "false" });
        out.push_str(",\"userRating\":");
        out.push_str(&self.user_rating.to_string());
        out.push_str(",\"contentRating\":");
        push_json_opt_str(out, self.content_rating.as_deref());
        out.push_str(",\"overview\":");
        push_json_opt_str(out, self.overview.as_deref());
        out.push_str(",\"genres\":");
        push_json_opt_str(out, self.genres.as_deref());
        out.push_str(",\"posterUrl\":");
        push_json_opt_str(out, self.poster_url.as_deref());
        out.push_str(",\"backdropUrl\":");
        push_json_opt_str(out, self.backdrop_url.as_deref());
        out.push_str(",\"trailerUrl\":");
        push_json_opt_str(out, self.trailer_url.as_deref());
        out.push_str(",\"streamUrl\":");
        push_json_str(out, &self.stream_url);
        out.push_str(",\"subtitleUrl\":");
        push_json_opt_str(out, self.subtitle_url.as_deref());
        out.push_str(",\"containerExt\":");
        push_json_opt_str(out, self.container_ext.as_deref());
        out.push_str(",\"videoCodec\":");
        push_json_opt_str(out, self.video_codec.as_deref());
        out.push_str(",\"hdrTag\":");
        push_json_opt_str(out, self.hdr_tag.as_deref());
        out.push_str(",\"audioTag\":");
        push_json_opt_str(out, self.audio_tag.as_deref());
        out.push_str(",\"resolutionTag\":");
        push_json_opt_str(out, self.resolution_tag.as_deref());
        out.push_str(",\"tmdbId\":");
        push_json_opt_str(out, self.tmdb_id.as_deref());
        out.push_str(",\"imdbId\":");
        push_json_opt_str(out, self.imdb_id.as_deref());
        out.push_str(",\"introStartMs\":");
        opt_i64(self.intro_start_ms, out);
        out.push_str(",\"introEndMs\":");
        opt_i64(self.intro_end_ms, out);
        out.push_str(",\"creditsStartMs\":");
        opt_i64(self.credits_start_ms, out);
        out.push_str(",\"creditsEndMs\":");
        opt_i64(self.credits_end_ms, out);
        out.push_str(",\"lastPlayedAt\":");
        out.push_str(&self.last_played_at.to_string());
        out.push_str(",\"updatedAt\":");
        out.push_str(&self.updated_at.to_string());
        out.push('}');
    }

    pub fn to_json_redacted(&self, out: &mut String) {
        let mut redacted = self.clone();
        redacted.stream_url = redact_url_query_secrets(&self.stream_url);
        redacted.poster_url = self.poster_url.as_deref().map(redact_url_query_secrets);
        redacted.backdrop_url = self.backdrop_url.as_deref().map(redact_url_query_secrets);
        redacted.trailer_url = self.trailer_url.as_deref().map(redact_url_query_secrets);
        redacted.subtitle_url = self.subtitle_url.as_deref().map(redact_url_query_secrets);
        redacted.to_json(out);
    }
}

/// Redacts credentials embedded in URL userinfo or sensitive query parameters
/// (`api_key`, `X-Plex-Token`, `token`, `access_token`, `password`, `apikey`, `auth`).
pub fn redact_url_query_secrets(raw: &str) -> String {
    let mut url = raw.to_string();
    // Strip userinfo if present in http(s)://user:pass@host
    if let Some(scheme_pos) = url.find("://") {
        let rest_start = scheme_pos + 3;
        let auth_end = url[rest_start..]
            .find(['/', '?', '#'])
            .map(|i| rest_start + i)
            .unwrap_or(url.len());
        if let Some(at_rel) = url[rest_start..auth_end].rfind('@') {
            url.replace_range(rest_start..rest_start + at_rel + 1, "[redacted]@");
        }
    }
    let Some(q_idx) = url.find('?') else {
        return url;
    };
    let (base, query_and_frag) = url.split_at(q_idx);
    let query_body = &query_and_frag[1..];
    let (query, frag) = match query_body.find('#') {
        Some(f_idx) => (&query_body[..f_idx], Some(&query_body[f_idx..])),
        None => (query_body, None),
    };
    let mut out = String::with_capacity(url.len());
    out.push_str(base);
    out.push('?');
    for (i, pair) in query.split('&').enumerate() {
        if i > 0 {
            out.push('&');
        }
        if let Some((k, _v)) = pair.split_once('=') {
            let kl = k.to_ascii_lowercase();
            if matches!(
                kl.as_str(),
                "api_key"
                    | "apikey"
                    | "x-plex-token"
                    | "token"
                    | "access_token"
                    | "auth"
                    | "auth_token"
                    | "password"
                    | "pass"
                    | "secret"
            ) {
                out.push_str(k);
                out.push_str("=[redacted]");
                continue;
            }
        }
        out.push_str(pair);
    }
    if let Some(f) = frag {
        out.push_str(f);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionRecord {
    pub id: i64,
    pub name: String,
    pub kind: String, // "collection" | "playlist"
    pub description: Option<String>,
    pub shuffle_enabled: bool,
    pub loop_mode: String, // "off" | "one" | "all"
    pub item_count: usize,
    pub updated_at: i64,
}

impl CollectionRecord {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"id\":");
        out.push_str(&self.id.to_string());
        out.push_str(",\"name\":");
        push_json_str(out, &self.name);
        out.push_str(",\"kind\":");
        push_json_str(out, &self.kind);
        out.push_str(",\"description\":");
        push_json_opt_str(out, self.description.as_deref());
        out.push_str(",\"shuffleEnabled\":");
        out.push_str(if self.shuffle_enabled { "true" } else { "false" });
        out.push_str(",\"loopMode\":");
        push_json_str(out, &self.loop_mode);
        out.push_str(",\"itemCount\":");
        out.push_str(&self.item_count.to_string());
        out.push_str(",\"updatedAt\":");
        out.push_str(&self.updated_at.to_string());
        out.push('}');
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TvGuideChannelRow {
    pub channel: ChannelRecord,
    pub programmes: Vec<ChannelProgrammeRecord>,
}

impl TvGuideChannelRow {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"channel\":");
        self.channel.to_json(out);
        out.push_str(",\"programmes\":[");
        for (i, p) in self.programmes.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            p.to_json(out);
        }
        out.push_str("]}");
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BackupRestoreSummary {
    pub settings_restored: bool,
    pub playlists_restored: usize,
    pub shares_restored: usize,
    pub media_items_restored: usize,
    pub collections_restored: usize,
    pub plugins_restored: usize,
}

impl BackupRestoreSummary {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"settingsRestored\":");
        out.push_str(if self.settings_restored { "true" } else { "false" });
        out.push_str(",\"playlistsRestored\":");
        out.push_str(&self.playlists_restored.to_string());
        out.push_str(",\"sharesRestored\":");
        out.push_str(&self.shares_restored.to_string());
        out.push_str(",\"mediaItemsRestored\":");
        out.push_str(&self.media_items_restored.to_string());
        out.push_str(",\"collectionsRestored\":");
        out.push_str(&self.collections_restored.to_string());
        out.push_str(",\"pluginsRestored\":");
        out.push_str(&self.plugins_restored.to_string());
        out.push('}');
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn rating_rank(raw: &str) -> u8 {
    match raw.trim().to_ascii_uppercase().as_str() {
        "G" | "TV-Y" | "TV-G" | "ALL" => 1,
        "PG" | "TV-Y7" | "TV-PG" => 2,
        "PG-13" | "TV-14" | "12+" | "13+" => 3,
        "R" | "TV-MA" | "NC-17" | "18+" => 4,
        _ => 0,
    }
}

pub fn is_rating_allowed(content_rating: Option<&str>, max_rating: &str) -> bool {
    let max_norm = max_rating.trim();
    if max_norm.is_empty() || max_norm.eq_ignore_ascii_case("unrestricted") {
        return true;
    }
    let Some(cr) = content_rating.filter(|s| !s.trim().is_empty()) else {
        return true;
    };
    let item_r = rating_rank(cr);
    let max_r = rating_rank(max_norm);
    if item_r == 0 || max_r == 0 {
        return true;
    }
    item_r <= max_r
}

impl CatalogStore {
    pub(crate) fn init_universal_schema(&self) -> Result<()> {
        self.conn_ref().execute_batch(
            "CREATE TABLE IF NOT EXISTS media_shares (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                protocol TEXT NOT NULL,
                endpoint_url TEXT NOT NULL,
                username TEXT,
                secret_token TEXT,
                root_path TEXT NOT NULL DEFAULT '/',
                is_locked INTEGER NOT NULL DEFAULT 0,
                item_count INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS media_items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                share_id INTEGER,
                remote_id TEXT,
                media_kind TEXT NOT NULL DEFAULT 'movie',
                title TEXT NOT NULL,
                clean_title TEXT NOT NULL,
                series_title TEXT,
                season_num INTEGER,
                episode_num INTEGER,
                year INTEGER,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                position_ms INTEGER NOT NULL DEFAULT 0,
                is_watched INTEGER NOT NULL DEFAULT 0,
                is_favorite INTEGER NOT NULL DEFAULT 0,
                user_rating INTEGER NOT NULL DEFAULT 0,
                content_rating TEXT,
                overview TEXT,
                genres TEXT,
                poster_url TEXT,
                backdrop_url TEXT,
                trailer_url TEXT,
                stream_url TEXT NOT NULL,
                subtitle_url TEXT,
                container_ext TEXT,
                video_codec TEXT,
                hdr_tag TEXT,
                audio_tag TEXT,
                resolution_tag TEXT,
                tmdb_id TEXT,
                imdb_id TEXT,
                intro_start_ms INTEGER,
                intro_end_ms INTEGER,
                credits_start_ms INTEGER,
                credits_end_ms INTEGER,
                last_played_at INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL,
                UNIQUE(stream_url)
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS media_items_fts USING fts5(
                title,
                series_title,
                overview,
                genres,
                tokenize = 'unicode61 remove_diacritics 2'
            );

            CREATE TABLE IF NOT EXISTS collections (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'playlist',
                description TEXT,
                shuffle_enabled INTEGER NOT NULL DEFAULT 0,
                loop_mode TEXT NOT NULL DEFAULT 'off',
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS collection_items (
                collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
                item_kind TEXT NOT NULL,
                target_id INTEGER NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(collection_id, item_kind, target_id)
            );

            CREATE TABLE IF NOT EXISTS installed_plugins (
                identifier TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                version TEXT NOT NULL,
                author TEXT NOT NULL,
                description TEXT NOT NULL,
                permissions_json TEXT NOT NULL,
                manifest_json TEXT NOT NULL,
                config_json TEXT NOT NULL DEFAULT '{}',
                enabled INTEGER NOT NULL DEFAULT 1,
                is_builtin INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL
            );",
        )?;

        // Seed built-in IINA-style open-source plugins (all free & unlocked)
        for manifest in builtin_plugin_manifests() {
            if let Ok(rec) = parse_plugin_manifest(manifest, true) {
                let mut check = self
                    .conn_ref()
                    .prepare("SELECT 1 FROM installed_plugins WHERE identifier = ?1;")?;
                check.bind_text(1, &rec.identifier)?;
                if !check.step()? {
                    let _ = self.upsert_plugin(&rec, manifest);
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------------
    // 2D Multi-Channel TV Guide Grid
    // ------------------------------------------------------------------------
    pub fn list_tv_guide_grid(
        &self,
        playlist_id: Option<i64>,
        group_name: Option<&str>,
        from_ts: i64,
        to_ts: i64,
        now_ts: i64,
        max_channels: usize,
    ) -> Result<Vec<TvGuideChannelRow>> {
        let mut channels = self.list_channels(playlist_id, group_name, false)?;
        let cap = max_channels.clamp(1, 200);
        if channels.len() > cap {
            channels.truncate(cap);
        }
        let mut rows = Vec::with_capacity(channels.len());
        for ch in channels {
            let programmes = self
                .list_channel_programmes(ch.id, from_ts, to_ts, now_ts)
                .unwrap_or_default();
            rows.push(TvGuideChannelRow {
                channel: ch,
                programmes,
            });
        }
        Ok(rows)
    }

    // ------------------------------------------------------------------------
    // Media Shares (Local / SMB / NFS / WebDAV / Plex / Jellyfin / Emby / Cloud)
    // ------------------------------------------------------------------------
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_media_share(
        &self,
        id: Option<i64>,
        name: &str,
        protocol: &str,
        endpoint_url: &str,
        username: Option<&str>,
        secret_token: Option<&str>,
        root_path: Option<&str>,
        is_locked: bool,
    ) -> Result<MediaShareRecord> {
        let now = now_secs();
        let proto = protocol.trim().to_ascii_lowercase();
        let rp = root_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("/");
        let share_id = if let Some(existing_id) = id.filter(|&x| x > 0) {
            let mut st = self.conn_ref().prepare(
                "UPDATE media_shares
                 SET name = ?1, protocol = ?2, endpoint_url = ?3, username = ?4,
                     secret_token = COALESCE(?5, secret_token), root_path = ?6,
                     is_locked = ?7, updated_at = ?8
                 WHERE id = ?9;",
            )?;
            st.bind_text(1, name.trim())?;
            st.bind_text(2, &proto)?;
            st.bind_text(3, endpoint_url.trim())?;
            st.bind_opt_text(4, username.filter(|s| !s.trim().is_empty()))?;
            st.bind_opt_text(5, secret_token.filter(|s| !s.trim().is_empty()))?;
            st.bind_text(6, rp)?;
            st.bind_int64(7, if is_locked { 1 } else { 0 })?;
            st.bind_int64(8, now)?;
            st.bind_int64(9, existing_id)?;
            st.step()?;
            existing_id
        } else {
            let mut st = self.conn_ref().prepare(
                "INSERT INTO media_shares (name, protocol, endpoint_url, username, secret_token, root_path, is_locked, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8);",
            )?;
            st.bind_text(1, name.trim())?;
            st.bind_text(2, &proto)?;
            st.bind_text(3, endpoint_url.trim())?;
            st.bind_opt_text(4, username.filter(|s| !s.trim().is_empty()))?;
            st.bind_opt_text(5, secret_token.filter(|s| !s.trim().is_empty()))?;
            st.bind_text(6, rp)?;
            st.bind_int64(7, if is_locked { 1 } else { 0 })?;
            st.bind_int64(8, now)?;
            st.step()?;
            self.conn_ref().last_insert_rowid()
        };

        self.get_media_share(share_id)?.ok_or_else(|| SqliteError {
            code: -1,
            message: "Failed reloading media share".to_string(),
        })
    }

    pub fn get_media_share(&self, share_id: i64) -> Result<Option<MediaShareRecord>> {
        let mut st = self.conn_ref().prepare(
            "SELECT id, name, protocol, endpoint_url, username, secret_token, root_path, is_locked, item_count, updated_at
             FROM media_shares WHERE id = ?1;",
        )?;
        st.bind_int64(1, share_id)?;
        if st.step()? {
            Ok(Some(row_to_share(&mut st)))
        } else {
            Ok(None)
        }
    }

    pub fn list_media_shares(&self) -> Result<Vec<MediaShareRecord>> {
        let mut st = self.conn_ref().prepare(
            "SELECT id, name, protocol, endpoint_url, username, secret_token, root_path, is_locked, item_count, updated_at
             FROM media_shares ORDER BY id ASC;",
        )?;
        let mut out = Vec::new();
        while st.step()? {
            out.push(row_to_share(&mut st));
        }
        Ok(out)
    }

    pub fn update_media_share_count(&self, share_id: i64, count: usize) -> Result<()> {
        let mut st = self
            .conn_ref()
            .prepare("UPDATE media_shares SET item_count = ?1, updated_at = ?2 WHERE id = ?3;")?;
        st.bind_int64(1, count as i64)?;
        st.bind_int64(2, now_secs())?;
        st.bind_int64(3, share_id)?;
        st.step()?;
        Ok(())
    }

    pub fn delete_media_share(&self, share_id: i64) -> Result<bool> {
        {
            let mut del_fts = self.conn_ref().prepare(
                "DELETE FROM media_items_fts WHERE rowid IN (SELECT id FROM media_items WHERE share_id = ?1);",
            )?;
            del_fts.bind_int64(1, share_id)?;
            del_fts.step()?;
        }
        {
            let mut del_col = self.conn_ref().prepare(
                "DELETE FROM collection_items WHERE item_kind = 'media' AND target_id IN (SELECT id FROM media_items WHERE share_id = ?1);",
            )?;
            del_col.bind_int64(1, share_id)?;
            del_col.step()?;
        }
        let mut del_items = self
            .conn_ref()
            .prepare("DELETE FROM media_items WHERE share_id = ?1;")?;
        del_items.bind_int64(1, share_id)?;
        del_items.step()?;
        let mut del_s = self
            .conn_ref()
            .prepare("DELETE FROM media_shares WHERE id = ?1;")?;
        del_s.bind_int64(1, share_id)?;
        del_s.step()?;
        Ok(true)
    }

    /// Deletes a single media item from the Library, removing its FTS5 row, collection links,
    /// and updating any parent `media_shares.item_count`.
    pub fn delete_media_item(&self, item_id: i64) -> Result<bool> {
        let existing_share_id = {
            let mut q = self
                .conn_ref()
                .prepare("SELECT share_id FROM media_items WHERE id = ?1;")?;
            q.bind_int64(1, item_id)?;
            if !q.step()? {
                return Ok(false);
            }
            if q.column_is_null(0) {
                None
            } else {
                Some(q.column_int64(0))
            }
        };

        if let Ok(mut del_fts) = self
            .conn_ref()
            .prepare("DELETE FROM media_items_fts WHERE rowid = ?1;")
        {
            let _ = del_fts.bind_int64(1, item_id);
            let _ = del_fts.step();
        }
        if let Ok(mut del_col) = self.conn_ref().prepare(
            "DELETE FROM collection_items WHERE item_kind = 'media' AND target_id = ?1;",
        ) {
            let _ = del_col.bind_int64(1, item_id);
            let _ = del_col.step();
        }
        let mut del = self
            .conn_ref()
            .prepare("DELETE FROM media_items WHERE id = ?1;")?;
        del.bind_int64(1, item_id)?;
        del.step()?;

        if let Some(sid) = existing_share_id.filter(|&s| s > 0) {
            let mut cnt_st = self
                .conn_ref()
                .prepare("SELECT COUNT(*) FROM media_items WHERE share_id = ?1;")?;
            cnt_st.bind_int64(1, sid)?;
            let remaining = if cnt_st.step()? {
                cnt_st.column_int64(0).max(0) as usize
            } else {
                0
            };
            drop(cnt_st);
            let _ = self.update_media_share_count(sid, remaining);
        }
        Ok(true)
    }

    /// Bulk-deletes media items (either all items when `share_id` is `None`, or only items under `share_id`),
    /// returning the number of deleted records while keeping FTS5, collections, and share counts consistent.
    pub fn clear_media_items(&self, share_id: Option<i64>) -> Result<usize> {
        let sid_filter = share_id.filter(|&s| s > 0);
        let count = {
            let mut cnt_st = if sid_filter.is_some() {
                self.conn_ref()
                    .prepare("SELECT COUNT(*) FROM media_items WHERE share_id = ?1;")?
            } else {
                self.conn_ref()
                    .prepare("SELECT COUNT(*) FROM media_items;")?
            };
            if let Some(sid) = sid_filter {
                cnt_st.bind_int64(1, sid)?;
            }
            if cnt_st.step()? {
                cnt_st.column_int64(0).max(0) as usize
            } else {
                0
            }
        };
        if count == 0 {
            return Ok(0);
        }

        if let Some(sid) = sid_filter {
            let mut del_fts = self.conn_ref().prepare(
                "DELETE FROM media_items_fts WHERE rowid IN (SELECT id FROM media_items WHERE share_id = ?1);",
            )?;
            del_fts.bind_int64(1, sid)?;
            del_fts.step()?;

            let mut del_col = self.conn_ref().prepare(
                "DELETE FROM collection_items WHERE item_kind = 'media' AND target_id IN (SELECT id FROM media_items WHERE share_id = ?1);",
            )?;
            del_col.bind_int64(1, sid)?;
            del_col.step()?;

            let mut del_items = self
                .conn_ref()
                .prepare("DELETE FROM media_items WHERE share_id = ?1;")?;
            del_items.bind_int64(1, sid)?;
            del_items.step()?;
            let _ = self.update_media_share_count(sid, 0);
        } else {
            self.conn_ref().execute_batch(
                "DELETE FROM media_items_fts;
                 DELETE FROM collection_items WHERE item_kind = 'media';
                 DELETE FROM media_items;
                 UPDATE media_shares SET item_count = 0;",
            )?;
        }
        Ok(count)
    }

    /// Removes an individual item from a custom collection/playlist.
    pub fn remove_collection_item(
        &self,
        collection_id: i64,
        item_kind: &str,
        target_id: i64,
    ) -> Result<bool> {
        let mut st = self.conn_ref().prepare(
            "DELETE FROM collection_items WHERE collection_id = ?1 AND item_kind = ?2 AND target_id = ?3;",
        )?;
        st.bind_int64(1, collection_id)?;
        st.bind_text(2, item_kind.trim())?;
        st.bind_int64(3, target_id)?;
        st.step()?;
        Ok(self.conn_ref().changes() > 0)
    }

    // ------------------------------------------------------------------------
    // Media Library Items
    // ------------------------------------------------------------------------
    pub fn import_local_media_path(
        &self,
        path_or_url: &str,
        title_hint: Option<&str>,
    ) -> Result<MediaItemRecord> {
        let input = build_item_from_path(None, path_or_url, title_hint);
        self.upsert_media_item(&input)
    }

    pub fn upsert_media_item(&self, item: &MediaItemUpsertInput) -> Result<MediaItemRecord> {
        let now = now_secs();
        let mut st = self.conn_ref().prepare(
            "INSERT INTO media_items (
                share_id, remote_id, media_kind, title, clean_title, series_title, season_num, episode_num,
                year, duration_ms, position_ms, is_watched, is_favorite, user_rating, content_rating,
                overview, genres, poster_url, backdrop_url, trailer_url, stream_url, subtitle_url,
                container_ext, video_codec, hdr_tag, audio_tag, resolution_tag, tmdb_id, imdb_id,
                intro_start_ms, intro_end_ms, credits_start_ms, credits_end_ms, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                ?16, ?17, ?18, ?19, ?20, ?21, ?22,
                ?23, ?24, ?25, ?26, ?27, ?28, ?29,
                ?30, ?31, ?32, ?33, ?34
            )
            ON CONFLICT(stream_url) DO UPDATE SET
                title = excluded.title,
                clean_title = excluded.clean_title,
                series_title = COALESCE(excluded.series_title, media_items.series_title),
                season_num = COALESCE(excluded.season_num, media_items.season_num),
                episode_num = COALESCE(excluded.episode_num, media_items.episode_num),
                year = COALESCE(excluded.year, media_items.year),
                duration_ms = CASE WHEN excluded.duration_ms > 0 THEN excluded.duration_ms ELSE media_items.duration_ms END,
                content_rating = COALESCE(excluded.content_rating, media_items.content_rating),
                overview = COALESCE(excluded.overview, media_items.overview),
                genres = COALESCE(excluded.genres, media_items.genres),
                poster_url = COALESCE(excluded.poster_url, media_items.poster_url),
                backdrop_url = COALESCE(excluded.backdrop_url, media_items.backdrop_url),
                trailer_url = COALESCE(excluded.trailer_url, media_items.trailer_url),
                subtitle_url = COALESCE(excluded.subtitle_url, media_items.subtitle_url),
                video_codec = COALESCE(excluded.video_codec, media_items.video_codec),
                hdr_tag = COALESCE(excluded.hdr_tag, media_items.hdr_tag),
                audio_tag = COALESCE(excluded.audio_tag, media_items.audio_tag),
                resolution_tag = COALESCE(excluded.resolution_tag, media_items.resolution_tag),
                intro_start_ms = COALESCE(excluded.intro_start_ms, media_items.intro_start_ms),
                intro_end_ms = COALESCE(excluded.intro_end_ms, media_items.intro_end_ms),
                credits_start_ms = COALESCE(excluded.credits_start_ms, media_items.credits_start_ms),
                credits_end_ms = COALESCE(excluded.credits_end_ms, media_items.credits_end_ms),
                updated_at = excluded.updated_at;",
        )?;

        if let Some(sid) = item.share_id {
            st.bind_int64(1, sid)?;
        }
        st.bind_opt_text(2, item.remote_id.as_deref())?;
        st.bind_text(3, &item.media_kind)?;
        st.bind_text(4, &item.title)?;
        st.bind_text(5, &item.clean_title)?;
        st.bind_opt_text(6, item.series_title.as_deref())?;
        if let Some(s) = item.season_num {
            st.bind_int64(7, s as i64)?;
        }
        if let Some(e) = item.episode_num {
            st.bind_int64(8, e as i64)?;
        }
        if let Some(y) = item.year {
            st.bind_int64(9, y as i64)?;
        }
        st.bind_int64(10, item.duration_ms)?;
        st.bind_int64(11, item.position_ms)?;
        st.bind_int64(12, if item.is_watched { 1 } else { 0 })?;
        st.bind_int64(13, if item.is_favorite { 1 } else { 0 })?;
        st.bind_int64(14, item.user_rating as i64)?;
        st.bind_opt_text(15, item.content_rating.as_deref())?;
        st.bind_opt_text(16, item.overview.as_deref())?;
        st.bind_opt_text(17, item.genres.as_deref())?;
        st.bind_opt_text(18, item.poster_url.as_deref())?;
        st.bind_opt_text(19, item.backdrop_url.as_deref())?;
        st.bind_opt_text(20, item.trailer_url.as_deref())?;
        st.bind_text(21, &item.stream_url)?;
        st.bind_opt_text(22, item.subtitle_url.as_deref())?;
        st.bind_opt_text(23, item.container_ext.as_deref())?;
        st.bind_opt_text(24, item.video_codec.as_deref())?;
        st.bind_opt_text(25, item.hdr_tag.as_deref())?;
        st.bind_opt_text(26, item.audio_tag.as_deref())?;
        st.bind_opt_text(27, item.resolution_tag.as_deref())?;
        st.bind_opt_text(28, item.tmdb_id.as_deref())?;
        st.bind_opt_text(29, item.imdb_id.as_deref())?;
        if let Some(v) = item.intro_start_ms {
            st.bind_int64(30, v)?;
        }
        if let Some(v) = item.intro_end_ms {
            st.bind_int64(31, v)?;
        }
        if let Some(v) = item.credits_start_ms {
            st.bind_int64(32, v)?;
        }
        if let Some(v) = item.credits_end_ms {
            st.bind_int64(33, v)?;
        }
        st.bind_int64(34, now)?;
        st.step()?;

        let mut lookup = self
            .conn_ref()
            .prepare("SELECT id FROM media_items WHERE stream_url = ?1;")?;
        lookup.bind_text(1, &item.stream_url)?;
        if !lookup.step()? {
            return Err(SqliteError {
                code: -1,
                message: "Failed looking up upserted media item".to_string(),
            });
        }
        let mid = lookup.column_int64(0);
        let _ = self.conn_ref().prepare("DELETE FROM media_items_fts WHERE rowid = ?1;").and_then(|mut s| {
            s.bind_int64(1, mid)?;
            s.step()
        });
        let _ = self.conn_ref().prepare(
            "INSERT INTO media_items_fts (rowid, title, series_title, overview, genres) VALUES (?1, ?2, ?3, ?4, ?5);",
        ).and_then(|mut s| {
            s.bind_int64(1, mid)?;
            s.bind_text(2, &item.title)?;
            s.bind_text(3, item.series_title.as_deref().unwrap_or(""))?;
            s.bind_text(4, item.overview.as_deref().unwrap_or(""))?;
            s.bind_text(5, item.genres.as_deref().unwrap_or(""))?;
            s.step()
        });

        self.get_media_item(mid)?.ok_or_else(|| SqliteError {
            code: -1,
            message: "Failed loading media item".to_string(),
        })
    }

    pub fn get_media_item(&self, item_id: i64) -> Result<Option<MediaItemRecord>> {
        let mut st = self.conn_ref().prepare(&format!(
            "SELECT {} FROM media_items WHERE id = ?1;",
            MEDIA_ITEM_COLS
        ))?;
        st.bind_int64(1, item_id)?;
        if st.step()? {
            Ok(Some(row_to_media_item(&mut st)))
        } else {
            Ok(None)
        }
    }

    pub fn list_media_items(
        &self,
        media_kind: Option<&str>,
        share_id: Option<i64>,
        continue_watching_only: bool,
        favorites_only: bool,
        limit: usize,
    ) -> Result<Vec<MediaItemRecord>> {
        self.list_media_items_page(
            media_kind,
            share_id,
            continue_watching_only,
            favorites_only,
            limit,
            0,
        )
        .map(|(items, _)| items)
    }

    /// Offset and page size refer to rows before parental filtering, even on empty pages.
    pub fn list_media_items_page(
        &self,
        media_kind: Option<&str>,
        share_id: Option<i64>,
        continue_watching_only: bool,
        favorites_only: bool,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<MediaItemRecord>, bool)> {
        let settings = self.get_settings()?;
        let locked_shares: Vec<i64> = if settings.parental_controls_enabled {
            self.list_media_shares()?
                .into_iter()
                .filter(|s| s.is_locked)
                .map(|s| s.id)
                .collect()
        } else {
            Vec::new()
        };

        let mut st = self.conn_ref().prepare(&format!(
            "SELECT {} FROM media_items
             WHERE (?1 IS NULL OR media_kind = ?1)
               AND (?2 IS NULL OR share_id = ?2)
               AND (?3 = 0 OR (position_ms > 1000 AND is_watched = 0))
               AND (?4 = 0 OR is_favorite = 1)
             ORDER BY CASE WHEN ?3 = 1 THEN last_played_at ELSE updated_at END DESC, id DESC
             LIMIT ?5 OFFSET ?6;",
            MEDIA_ITEM_COLS
        ))?;
        st.bind_opt_text(1, media_kind.filter(|s| !s.is_empty() && *s != "all"))?;
        if let Some(sid) = share_id.filter(|&x| x > 0) {
            st.bind_int64(2, sid)?;
        }
        st.bind_int64(3, if continue_watching_only { 1 } else { 0 })?;
        st.bind_int64(4, if favorites_only { 1 } else { 0 })?;
        let limit = limit.clamp(1, 1000);
        st.bind_int64(5, (limit + 1) as i64)?;
        st.bind_int64(6, offset.min(i64::MAX as usize) as i64)?;
        let mut scanned = 0;

        let mut out = Vec::new();
        while st.step()? {
            if scanned == limit {
                return Ok((out, true));
            }
            scanned += 1;
            let item = row_to_media_item(&mut st);
            if settings.parental_controls_enabled {
                if let Some(sid) = item.share_id {
                    if locked_shares.contains(&sid) {
                        continue;
                    }
                }
                if !is_rating_allowed(item.content_rating.as_deref(), &settings.parental_max_rating) {
                    continue;
                }
            }
            out.push(item);
        }
        Ok((out, false))
    }

    pub fn search_media_items(&self, query: &str, limit: usize) -> Result<Vec<MediaItemRecord>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return self.list_media_items(None, None, false, false, limit);
        }
        let settings = self.get_settings().unwrap_or_default();
        let locked_shares: Vec<i64> = if settings.parental_controls_enabled {
            self.list_media_shares()
                .unwrap_or_default()
                .into_iter()
                .filter(|s| s.is_locked)
                .map(|s| s.id)
                .collect()
        } else {
            Vec::new()
        };
        let escaped = trimmed
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("%{}%", escaped);
        let max_rows = limit.clamp(1, 200);
        let fetch_limit = if settings.parental_controls_enabled {
            (max_rows * 4).min(800)
        } else {
            max_rows
        };
        let mut st = self.conn_ref().prepare(&format!(
            "SELECT {} FROM media_items
             WHERE title LIKE ?1 ESCAPE '\\' OR series_title LIKE ?1 ESCAPE '\\'
                OR overview LIKE ?1 ESCAPE '\\' OR genres LIKE ?1 ESCAPE '\\'
             ORDER BY updated_at DESC LIMIT ?2;",
            MEDIA_ITEM_COLS
        ))?;
        st.bind_text(1, &pattern)?;
        st.bind_int64(2, fetch_limit as i64)?;
        let mut out = Vec::new();
        while st.step()? {
            let item = row_to_media_item(&mut st);
            if settings.parental_controls_enabled {
                if let Some(sid) = item.share_id {
                    if locked_shares.contains(&sid) {
                        continue;
                    }
                }
                if !is_rating_allowed(item.content_rating.as_deref(), &settings.parental_max_rating) {
                    continue;
                }
            }
            out.push(item);
            if out.len() >= max_rows {
                break;
            }
        }
        Ok(out)
    }

    pub fn update_media_playback_progress(
        &self,
        item_id: i64,
        position_ms: i64,
        duration_ms: i64,
        mark_watched: Option<bool>,
    ) -> Result<()> {
        let watched = mark_watched.unwrap_or_else(|| {
            duration_ms > 0 && (position_ms as f64 / duration_ms as f64) >= 0.90
        });
        let mut st = self.conn_ref().prepare(
            "UPDATE media_items
             SET position_ms = ?1,
                 duration_ms = CASE WHEN ?2 > 0 THEN ?2 ELSE duration_ms END,
                 is_watched = ?3,
                 last_played_at = ?4,
                 updated_at = ?4
             WHERE id = ?5;",
        )?;
        st.bind_int64(1, position_ms.max(0))?;
        st.bind_int64(2, duration_ms.max(0))?;
        st.bind_int64(3, if watched { 1 } else { 0 })?;
        st.bind_int64(4, now_secs())?;
        st.bind_int64(5, item_id)?;
        st.step()?;
        Ok(())
    }

    pub fn set_media_favorite(&self, item_id: i64, fav: bool) -> Result<()> {
        let mut st = self
            .conn_ref()
            .prepare("UPDATE media_items SET is_favorite = ?1 WHERE id = ?2;")?;
        st.bind_int64(1, if fav { 1 } else { 0 })?;
        st.bind_int64(2, item_id)?;
        st.step()?;
        Ok(())
    }

    pub fn set_media_rating(&self, item_id: i64, rating: i32) -> Result<()> {
        let mut st = self
            .conn_ref()
            .prepare("UPDATE media_items SET user_rating = ?1 WHERE id = ?2;")?;
        st.bind_int64(1, rating.clamp(0, 10) as i64)?;
        st.bind_int64(2, item_id)?;
        st.step()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_media_enrichment(
        &self,
        item_id: i64,
        overview: Option<&str>,
        genres: Option<&str>,
        poster_url: Option<&str>,
        backdrop_url: Option<&str>,
        trailer_url: Option<&str>,
        content_rating: Option<&str>,
        tmdb_id: Option<&str>,
        imdb_id: Option<&str>,
    ) -> Result<()> {
        let mut st = self.conn_ref().prepare(
            "UPDATE media_items SET
                overview = COALESCE(?1, overview),
                genres = COALESCE(?2, genres),
                poster_url = COALESCE(?3, poster_url),
                backdrop_url = COALESCE(?4, backdrop_url),
                trailer_url = COALESCE(?5, trailer_url),
                content_rating = COALESCE(?6, content_rating),
                tmdb_id = COALESCE(?7, tmdb_id),
                imdb_id = COALESCE(?8, imdb_id),
                updated_at = ?9
             WHERE id = ?10;",
        )?;
        st.bind_opt_text(1, overview)?;
        st.bind_opt_text(2, genres)?;
        st.bind_opt_text(3, poster_url)?;
        st.bind_opt_text(4, backdrop_url)?;
        st.bind_opt_text(5, trailer_url)?;
        st.bind_opt_text(6, content_rating)?;
        st.bind_opt_text(7, tmdb_id)?;
        st.bind_opt_text(8, imdb_id)?;
        st.bind_int64(9, now_secs())?;
        st.bind_int64(10, item_id)?;
        st.step()?;
        Ok(())
    }

    pub fn update_media_skip_segments(
        &self,
        item_id: i64,
        intro_start_ms: Option<i64>,
        intro_end_ms: Option<i64>,
        credits_start_ms: Option<i64>,
        credits_end_ms: Option<i64>,
    ) -> Result<()> {
        let mut st = self.conn_ref().prepare(
            "UPDATE media_items SET
                intro_start_ms = COALESCE(?1, intro_start_ms),
                intro_end_ms = COALESCE(?2, intro_end_ms),
                credits_start_ms = COALESCE(?3, credits_start_ms),
                credits_end_ms = COALESCE(?4, credits_end_ms)
             WHERE id = ?5;",
        )?;
        if let Some(v) = intro_start_ms { st.bind_int64(1, v)?; }
        if let Some(v) = intro_end_ms { st.bind_int64(2, v)?; }
        if let Some(v) = credits_start_ms { st.bind_int64(3, v)?; }
        if let Some(v) = credits_end_ms { st.bind_int64(4, v)?; }
        st.bind_int64(5, item_id)?;
        st.step()?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Collections & Playlists (with Shuffle & Loop)
    // ------------------------------------------------------------------------
    pub fn upsert_collection(
        &self,
        id: Option<i64>,
        name: &str,
        kind: &str,
        description: Option<&str>,
        shuffle_enabled: bool,
        loop_mode: &str,
    ) -> Result<CollectionRecord> {
        let now = now_secs();
        let lm = match loop_mode.trim().to_ascii_lowercase().as_str() {
            "one" => "one",
            "all" => "all",
            _ => "off",
        };
        let k = if kind.eq_ignore_ascii_case("collection") {
            "collection"
        } else {
            "playlist"
        };
        let cid = if let Some(eid) = id.filter(|&x| x > 0) {
            let mut st = self.conn_ref().prepare(
                "UPDATE collections
                 SET name = ?1, kind = ?2, description = ?3, shuffle_enabled = ?4, loop_mode = ?5, updated_at = ?6
                 WHERE id = ?7;",
            )?;
            st.bind_text(1, name.trim())?;
            st.bind_text(2, k)?;
            st.bind_opt_text(3, description)?;
            st.bind_int64(4, if shuffle_enabled { 1 } else { 0 })?;
            st.bind_text(5, lm)?;
            st.bind_int64(6, now)?;
            st.bind_int64(7, eid)?;
            st.step()?;
            eid
        } else {
            let mut st = self.conn_ref().prepare(
                "INSERT INTO collections (name, kind, description, shuffle_enabled, loop_mode, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6);",
            )?;
            st.bind_text(1, name.trim())?;
            st.bind_text(2, k)?;
            st.bind_opt_text(3, description)?;
            st.bind_int64(4, if shuffle_enabled { 1 } else { 0 })?;
            st.bind_text(5, lm)?;
            st.bind_int64(6, now)?;
            st.step()?;
            self.conn_ref().last_insert_rowid()
        };

        self.list_collections()?
            .into_iter()
            .find(|c| c.id == cid)
            .ok_or_else(|| SqliteError {
                code: -1,
                message: "Collection not found after upsert".to_string(),
            })
    }

    pub fn list_collections(&self) -> Result<Vec<CollectionRecord>> {
        let mut st = self.conn_ref().prepare(
            "SELECT c.id, c.name, c.kind, c.description, c.shuffle_enabled, c.loop_mode,
                    (SELECT COUNT(*) FROM collection_items ci WHERE ci.collection_id = c.id),
                    c.updated_at
             FROM collections c ORDER BY c.id ASC;",
        )?;
        let mut out = Vec::new();
        while st.step()? {
            out.push(CollectionRecord {
                id: st.column_int64(0),
                name: st.column_text(1),
                kind: st.column_text(2),
                description: st.column_opt_text(3),
                shuffle_enabled: st.column_int64(4) != 0,
                loop_mode: st.column_text(5),
                item_count: st.column_int64(6).max(0) as usize,
                updated_at: st.column_int64(7),
            });
        }
        Ok(out)
    }

    pub fn add_collection_item(
        &self,
        collection_id: i64,
        item_kind: &str,
        target_id: i64,
    ) -> Result<()> {
        let next_ord = {
            let mut q = self.conn_ref().prepare(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM collection_items WHERE collection_id = ?1;",
            )?;
            q.bind_int64(1, collection_id)?;
            if q.step()? { q.column_int64(0) } else { 0 }
        };
        let mut st = self.conn_ref().prepare(
            "INSERT OR IGNORE INTO collection_items (collection_id, item_kind, target_id, sort_order)
             VALUES (?1, ?2, ?3, ?4);",
        )?;
        st.bind_int64(1, collection_id)?;
        st.bind_text(2, item_kind)?;
        st.bind_int64(3, target_id)?;
        st.bind_int64(4, next_ord)?;
        st.step()?;
        Ok(())
    }

    pub fn list_collection_items_json(&self, collection_id: i64) -> Result<String> {
        let mut st = self.conn_ref().prepare(
            "SELECT item_kind, target_id, sort_order FROM collection_items
             WHERE collection_id = ?1 ORDER BY sort_order ASC;",
        )?;
        st.bind_int64(1, collection_id)?;
        let mut out = String::from("[");
        let mut first = true;
        while st.step()? {
            if !first {
                out.push(',');
            }
            first = false;
            let ik = st.column_text(0);
            let tid = st.column_int64(1);
            out.push_str("{\"itemKind\":");
            push_json_str(&mut out, &ik);
            out.push_str(",\"targetId\":");
            out.push_str(&tid.to_string());
            if ik == "media" {
                if let Ok(Some(m)) = self.get_media_item(tid) {
                    out.push_str(",\"media\":");
                    m.to_json(&mut out);
                }
            } else if let Ok(Some(ch)) = self.get_channel_by_id(tid) {
                out.push_str(",\"channel\":");
                ch.to_json(&mut out);
            }
            out.push('}');
        }
        out.push(']');
        Ok(out)
    }

    pub fn delete_collection(&self, collection_id: i64) -> Result<()> {
        let mut st = self
            .conn_ref()
            .prepare("DELETE FROM collections WHERE id = ?1;")?;
        st.bind_int64(1, collection_id)?;
        st.step()?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // IINA-Style Plugins Persistence
    // ------------------------------------------------------------------------
    pub fn upsert_plugin(&self, plugin: &PluginRecord, manifest_json: &str) -> Result<()> {
        let mut perms_json = String::from("[");
        for (i, p) in plugin.permissions.iter().enumerate() {
            if i > 0 {
                perms_json.push(',');
            }
            push_json_str(&mut perms_json, p);
        }
        perms_json.push(']');

        let mut st = self.conn_ref().prepare(
            "INSERT INTO installed_plugins (
                identifier, name, version, author, description, permissions_json,
                manifest_json, config_json, enabled, is_builtin, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(identifier) DO UPDATE SET
                name = excluded.name,
                version = excluded.version,
                author = excluded.author,
                description = excluded.description,
                permissions_json = excluded.permissions_json,
                manifest_json = excluded.manifest_json,
                updated_at = excluded.updated_at;",
        )?;
        st.bind_text(1, &plugin.identifier)?;
        st.bind_text(2, &plugin.name)?;
        st.bind_text(3, &plugin.version)?;
        st.bind_text(4, &plugin.author)?;
        st.bind_text(5, &plugin.description)?;
        st.bind_text(6, &perms_json)?;
        st.bind_text(7, manifest_json)?;
        st.bind_text(8, &plugin.config_json)?;
        st.bind_int64(9, if plugin.enabled { 1 } else { 0 })?;
        st.bind_int64(10, if plugin.is_builtin { 1 } else { 0 })?;
        st.bind_int64(11, now_secs())?;
        st.step()?;
        Ok(())
    }

    pub fn list_plugins(&self) -> Result<Vec<PluginRecord>> {
        let mut st = self.conn_ref().prepare(
            "SELECT manifest_json, config_json, enabled, is_builtin
             FROM installed_plugins ORDER BY is_builtin DESC, name ASC;",
        )?;
        let mut out = Vec::new();
        while st.step()? {
            let mjson = st.column_text(0);
            let cfg = st.column_text(1);
            let enabled = st.column_int64(2) != 0;
            let builtin = st.column_int64(3) != 0;
            if let Ok(mut rec) = parse_plugin_manifest(&mjson, builtin) {
                rec.config_json = cfg;
                rec.enabled = enabled;
                out.push(rec);
            }
        }
        Ok(out)
    }

    pub fn set_plugin_enabled(&self, identifier: &str, enabled: bool) -> Result<()> {
        let mut st = self
            .conn_ref()
            .prepare("UPDATE installed_plugins SET enabled = ?1, updated_at = ?2 WHERE identifier = ?3;")?;
        st.bind_int64(1, if enabled { 1 } else { 0 })?;
        st.bind_int64(2, now_secs())?;
        st.bind_text(3, identifier)?;
        st.step()?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Parental Controls PIN (PBKDF2-HMAC-SHA256 with Lockout & Legacy Rehash)
    // ------------------------------------------------------------------------
    pub fn set_parental_pin(&self, pin: &str) -> Result<()> {
        let trimmed = pin.trim();
        self.set_setting("parental_pin_failed_attempts", "0")?;
        self.set_setting("parental_pin_lockout_until", "0")?;
        if trimmed.is_empty() {
            self.set_setting("parental_pin_sha256", "")
        } else {
            let hashed = hash_parental_pin(trimmed);
            self.set_setting("parental_pin_sha256", &hashed)
        }
    }

    pub fn has_parental_pin(&self) -> bool {
        self.get_setting_raw("parental_pin_sha256")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
    }

    /// Returns remaining seconds before another parental PIN attempt is allowed (0 if not locked out).
    pub fn parental_pin_lockout_remaining_secs(&self) -> u64 {
        let until = self
            .get_setting_raw("parental_pin_lockout_until")
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or(0);
        let now = now_secs();
        if until > now {
            (until - now) as u64
        } else {
            0
        }
    }

    pub fn verify_parental_pin(&self, pin: &str) -> Result<bool> {
        let Some(stored) = self.get_setting_raw("parental_pin_sha256") else {
            return Ok(true);
        };
        if stored.trim().is_empty() {
            return Ok(true);
        }
        if self.parental_pin_lockout_remaining_secs() > 0 {
            return Ok(false);
        }
        if crate::sha256::verify_parental_pin_hash(pin, &stored) {
            let _ = self.set_setting("parental_pin_failed_attempts", "0");
            let _ = self.set_setting("parental_pin_lockout_until", "0");
            if crate::sha256::is_legacy_parental_pin_hash(&stored) {
                let upgraded = hash_parental_pin(pin.trim());
                let _ = self.set_setting("parental_pin_sha256", &upgraded);
            }
            return Ok(true);
        }

        const MAX_FREE_ATTEMPTS: u32 = 5;
        let attempts = self
            .get_setting_raw("parental_pin_failed_attempts")
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(0)
            .saturating_add(1);
        let _ = self.set_setting("parental_pin_failed_attempts", &attempts.to_string());
        if attempts >= MAX_FREE_ATTEMPTS {
            let exp = (attempts - MAX_FREE_ATTEMPTS).min(5);
            let cooldown_secs = 30i64.saturating_mul(1i64 << exp);
            let _ = self.set_setting(
                "parental_pin_lockout_until",
                &(now_secs().saturating_add(cooldown_secs)).to_string(),
            );
        }
        Ok(false)
    }

    fn get_setting_raw(&self, key: &str) -> Option<String> {
        let mut st = self
            .conn_ref()
            .prepare("SELECT value FROM app_settings WHERE key = ?1;")
            .ok()?;
        st.bind_text(1, key).ok()?;
        if st.step().ok()? {
            Some(st.column_text(0))
        } else {
            None
        }
    }

    // ------------------------------------------------------------------------
    // Local File Backup & Restore + Cross-Device Cloud Sync Bundle
    // ------------------------------------------------------------------------
    pub fn export_backup_json(&self) -> Result<String> {
        self.export_backup_json_inner(false)
    }

    /// Exports the backup bundle with all sensitive credentials/API keys redacted in `settings`.
    pub fn export_backup_json_redacted(&self) -> Result<String> {
        self.export_backup_json_inner(true)
    }

    fn export_backup_json_inner(&self, redact_secrets: bool) -> Result<String> {
        let settings = self.get_settings()?;
        let playlists = self.list_playlists()?;
        let shares = self.list_media_shares()?;
        let items = self.list_media_items(None, None, false, false, 1000)?;
        let collections = self.list_collections()?;
        let plugins = self.list_plugins()?;

        let mut out = String::with_capacity(4096);
        out.push_str("{\"formatVersion\":3,\"app\":\"Ferrite\",\"exportedAt\":");
        out.push_str(&now_secs().to_string());
        out.push_str(",\"settings\":");
        if redact_secrets {
            settings.to_json_redacted(&mut out);
        } else {
            settings.to_json(&mut out);
        }

        out.push_str(",\"playlists\":[");
        for (i, p) in playlists.iter().enumerate() {
            if i > 0 { out.push(','); }
            p.to_json(&mut out);
        }
        out.push_str("],\"mediaShares\":[");
        for (i, s) in shares.iter().enumerate() {
            if i > 0 { out.push(','); }
            s.to_json(&mut out);
        }
        out.push_str("],\"mediaItems\":[");
        for (i, m) in items.iter().enumerate() {
            if i > 0 { out.push(','); }
            if redact_secrets {
                m.to_json_redacted(&mut out);
            } else {
                m.to_json(&mut out);
            }
        }
        out.push_str("],\"collections\":[");
        for (i, c) in collections.iter().enumerate() {
            if i > 0 { out.push(','); }
            c.to_json(&mut out);
        }
        out.push_str("],\"plugins\":[");
        for (i, pl) in plugins.iter().enumerate() {
            if i > 0 { out.push(','); }
            pl.to_json(&mut out);
        }
        out.push_str("]}");
        Ok(out)
    }

    pub fn import_backup_json(
        &mut self,
        raw_json: &str,
        _merge: bool,
    ) -> Result<BackupRestoreSummary> {
        let val = parse_json(raw_json).map_err(|msg| SqliteError { code: -1, message: msg })?;
        let obj = val.as_object().ok_or_else(|| SqliteError {
            code: -1,
            message: "Backup file must be a JSON object".to_string(),
        })?;
        let mut sum = BackupRestoreSummary::default();

        if let Some(settings_val) = obj.get("settings") {
            if let Some(so) = settings_val.as_object() {
                let mut patch = String::from("{");
                let mut first = true;
                for (k, v) in so {
                    // Never allow an imported backup file to silently alter security/auth,
                    // network listener, proxy, cloud-sync credential, API key, or parental settings.
                    if matches!(
                        k.as_str(),
                        "sendToTvEnabled"
                            | "send_to_tv_enabled"
                            | "sendToTvPort"
                            | "send_to_tv_port"
                            | "mcpEnabled"
                            | "mcp_enabled"
                            | "mcpPort"
                            | "mcp_port"
                            | "mcpAllowLan"
                            | "mcp_allow_lan"
                            | "mcpAuthEnabled"
                            | "mcp_auth_enabled"
                            | "mcpAuthToken"
                            | "mcp_auth_token"
                            | "regenerateMcpAuthToken"
                            | "regenerate_mcp_auth_token"
                            | "proxyMode"
                            | "proxy_mode"
                            | "proxyUrl"
                            | "proxy_url"
                            | "noProxy"
                            | "no_proxy"
                            | "cloudSyncMode"
                            | "cloud_sync_mode"
                            | "cloudSyncUrl"
                            | "cloud_sync_url"
                            | "cloudSyncUsername"
                            | "cloud_sync_username"
                            | "cloudSyncPassword"
                            | "cloud_sync_password"
                            | "parentalControlsEnabled"
                            | "parental_controls_enabled"
                            | "parentalMaxRating"
                            | "parental_max_rating"
                            | "parentalPinSha256"
                            | "parental_pin_sha256"
                            | "parental_pin_failed_attempts"
                            | "parental_pin_lockout_until"
                            | "customUserAgent"
                            | "custom_user_agent"
                            | "tmdbApiKey"
                            | "tmdb_api_key"
                            | "opensubtitlesApiKey"
                            | "opensubtitles_api_key"
                            | "traktClientId"
                            | "trakt_client_id"
                            | "traktAccessToken"
                            | "trakt_access_token"
                    ) {
                        continue;
                    }
                    if !first { patch.push(','); }
                    first = false;
                    push_json_str(&mut patch, k);
                    patch.push(':');
                    match v {
                        crate::json::JsonValue::Bool(b) => patch.push_str(if *b { "true" } else { "false" }),
                        crate::json::JsonValue::Int(i) => patch.push_str(&i.to_string()),
                        crate::json::JsonValue::UInt(u) => patch.push_str(&u.to_string()),
                        crate::json::JsonValue::Number(n) => {
                            if n.is_finite() {
                                patch.push_str(&n.to_string());
                            } else {
                                patch.push_str("null");
                            }
                        }
                        crate::json::JsonValue::Str(s) => push_json_str(&mut patch, s),
                        crate::json::JsonValue::Null => patch.push_str("null"),
                        _ => patch.push_str("null"),
                    }
                }
                patch.push('}');
                let _ = self.update_settings_json(&patch);
                sum.settings_restored = true;
            }
        }

        if let Some(shares) = obj.get("mediaShares").and_then(|v| v.as_array()) {
            for sv in shares {
                if let Some(so) = sv.as_object() {
                    let name = so.get("name").and_then(|v| v.as_str()).unwrap_or("Share");
                    let proto = so.get("protocol").and_then(|v| v.as_str()).unwrap_or("webdav");
                    let ep = so.get("endpointUrl").and_then(|v| v.as_str()).unwrap_or("");
                    if !ep.is_empty() {
                        let user = so.get("username").and_then(|v| v.as_str());
                        let root = so.get("rootPath").and_then(|v| v.as_str());
                        let locked = so.get("isLocked").and_then(|v| v.as_bool()).unwrap_or(false);
                        let _ = self.upsert_media_share(None, name, proto, ep, user, None, root, locked);
                        sum.shares_restored += 1;
                    }
                }
            }
        }

        if let Some(items) = obj.get("mediaItems").and_then(|v| v.as_array()) {
            for mv in items {
                if let Some(mo) = mv.as_object() {
                    let stream_url = mo.get("streamUrl").and_then(|v| v.as_str()).unwrap_or("");
                    if stream_url.is_empty() {
                        continue;
                    }
                    let title = mo.get("title").and_then(|v| v.as_str()).unwrap_or("Media");
                    let mut input = build_item_from_path(None, stream_url, Some(title));
                    input.title = title.to_string();
                    if let Some(k) = mo.get("mediaKind").and_then(|v| v.as_str()) {
                        input.media_kind = k.to_string();
                    }
                    input.duration_ms = mo.get("durationMs").and_then(|v| v.as_flexible_i64()).unwrap_or(0);
                    input.position_ms = mo.get("positionMs").and_then(|v| v.as_flexible_i64()).unwrap_or(0);
                    input.is_watched = mo.get("isWatched").and_then(|v| v.as_bool()).unwrap_or(false);
                    input.is_favorite = mo.get("isFavorite").and_then(|v| v.as_bool()).unwrap_or(false);
                    input.user_rating = mo.get("userRating").and_then(|v| v.as_flexible_i64()).unwrap_or(0) as i32;
                    input.poster_url = mo.get("posterUrl").and_then(|v| v.as_str()).map(str::to_string);
                    input.trailer_url = mo.get("trailerUrl").and_then(|v| v.as_str()).map(str::to_string);
                    input.overview = mo.get("overview").and_then(|v| v.as_str()).map(str::to_string);
                    if self.upsert_media_item(&input).is_ok() {
                        sum.media_items_restored += 1;
                    }
                }
            }
        }

        if let Some(cols) = obj.get("collections").and_then(|v| v.as_array()) {
            for cv in cols {
                if let Some(co) = cv.as_object() {
                    let name = co.get("name").and_then(|v| v.as_str()).unwrap_or("Collection");
                    let kind = co.get("kind").and_then(|v| v.as_str()).unwrap_or("playlist");
                    let desc = co.get("description").and_then(|v| v.as_str());
                    let shuf = co.get("shuffleEnabled").and_then(|v| v.as_bool()).unwrap_or(false);
                    let lm = co.get("loopMode").and_then(|v| v.as_str()).unwrap_or("off");
                    if self.upsert_collection(None, name, kind, desc, shuf, lm).is_ok() {
                        sum.collections_restored += 1;
                    }
                }
            }
        }

        if let Some(pls) = obj.get("plugins").and_then(|v| v.as_array()) {
            for pv in pls {
                if let Some(po) = pv.as_object() {
                    if let Some(id) = po.get("identifier").and_then(|v| v.as_str()) {
                        let en = po.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                        let _ = self.set_plugin_enabled(id, en);
                        sum.plugins_restored += 1;
                    }
                }
            }
        }

        if let Some(pl_arr) = obj.get("playlists").and_then(|v| v.as_array()) {
            sum.playlists_restored = pl_arr.len();
        }

        Ok(sum)
    }

    pub fn export_backup_to_file(&self, file_path: &Path) -> Result<usize> {
        let json = self.export_backup_json()?;
        let len = json.len();
        std::fs::write(file_path, json.as_bytes()).map_err(|e| SqliteError {
            code: -1,
            message: format!("Backup write failed: {}", e),
        })?;
        Ok(len)
    }

    pub fn import_backup_from_file(
        &mut self,
        file_path: &Path,
        merge: bool,
    ) -> Result<BackupRestoreSummary> {
        let raw = std::fs::read_to_string(file_path).map_err(|e| SqliteError {
            code: -1,
            message: format!("Backup read failed: {}", e),
        })?;
        self.import_backup_json(&raw, merge)
    }
}

const MEDIA_ITEM_COLS: &str = "id, share_id, remote_id, media_kind, title, clean_title, series_title, season_num, episode_num, year, duration_ms, position_ms, is_watched, is_favorite, user_rating, content_rating, overview, genres, poster_url, backdrop_url, trailer_url, stream_url, subtitle_url, container_ext, video_codec, hdr_tag, audio_tag, resolution_tag, tmdb_id, imdb_id, intro_start_ms, intro_end_ms, credits_start_ms, credits_end_ms, last_played_at, updated_at";

fn row_to_share(st: &mut crate::sqlite::Statement<'_>) -> MediaShareRecord {
    MediaShareRecord {
        id: st.column_int64(0),
        name: st.column_text(1),
        protocol: st.column_text(2),
        endpoint_url: st.column_text(3),
        username: st.column_opt_text(4),
        secret_token: st.column_opt_text(5),
        root_path: st.column_text(6),
        is_locked: st.column_int64(7) != 0,
        item_count: st.column_int64(8).max(0) as usize,
        updated_at: st.column_int64(9),
    }
}

fn row_to_media_item(st: &mut crate::sqlite::Statement<'_>) -> MediaItemRecord {
    MediaItemRecord {
        id: st.column_int64(0),
        share_id: if st.column_int64(1) > 0 { Some(st.column_int64(1)) } else { None },
        remote_id: st.column_opt_text(2),
        media_kind: st.column_text(3),
        title: st.column_text(4),
        clean_title: st.column_text(5),
        series_title: st.column_opt_text(6),
        season_num: if st.column_int64(7) > 0 { Some(st.column_int64(7) as u32) } else { None },
        episode_num: if st.column_int64(8) > 0 { Some(st.column_int64(8) as u32) } else { None },
        year: if st.column_int64(9) > 0 { Some(st.column_int64(9) as u32) } else { None },
        duration_ms: st.column_int64(10),
        position_ms: st.column_int64(11),
        is_watched: st.column_int64(12) != 0,
        is_favorite: st.column_int64(13) != 0,
        user_rating: st.column_int64(14) as i32,
        content_rating: st.column_opt_text(15),
        overview: st.column_opt_text(16),
        genres: st.column_opt_text(17),
        poster_url: st.column_opt_text(18),
        backdrop_url: st.column_opt_text(19),
        trailer_url: st.column_opt_text(20),
        stream_url: st.column_text(21),
        subtitle_url: st.column_opt_text(22),
        container_ext: st.column_opt_text(23),
        video_codec: st.column_opt_text(24),
        hdr_tag: st.column_opt_text(25),
        audio_tag: st.column_opt_text(26),
        resolution_tag: st.column_opt_text(27),
        tmdb_id: st.column_opt_text(28),
        imdb_id: st.column_opt_text(29),
        intro_start_ms: if st.column_int64(30) > 0 { Some(st.column_int64(30)) } else { None },
        intro_end_ms: if st.column_int64(31) > 0 { Some(st.column_int64(31)) } else { None },
        credits_start_ms: if st.column_int64(32) > 0 { Some(st.column_int64(32)) } else { None },
        credits_end_ms: if st.column_int64(33) > 0 { Some(st.column_int64(33)) } else { None },
        last_played_at: st.column_int64(34),
        updated_at: st.column_int64(35),
    }
}
