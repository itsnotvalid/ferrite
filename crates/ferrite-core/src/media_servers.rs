// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Native **Jellyfin**, **Emby**, and **Plex** media server clients with library indexing,
//! artwork/backdrop/trailer URLs, Intro/Credits markers, and two-way watched/resume sync.

use crate::http_client::{execute_http_request, url_encode_component, HttpRequestSpec};
use crate::json::parse_json;
use crate::store::CatalogStore;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemUpsertInput {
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
}

/// Scans a **Jellyfin** or **Emby** server into `media_items`.
pub fn scan_jellyfin_or_emby(
    store: &CatalogStore,
    share_id: i64,
    base_url: &str,
    token: &str,
    is_emby: bool,
) -> Result<usize, String> {
    let base = base_url.trim().trim_end_matches('/');
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let api_prefix = if is_emby { "/emby" } else { "" };

    let url = format!(
        "{}{}/Items?Recursive=true&IncludeItemTypes=Movie,Episode&Fields=Overview,Genres,OfficialRating,MediaSources,Chapters,ProviderIds,RemoteTrailers&Limit=1000",
        base, api_prefix
    );
    let mut req = HttpRequestSpec::get(url).with_header("Accept", "application/json");
    if !token.trim().is_empty() {
        req = req.with_header("X-Emby-Token", token.trim());
    }
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("Media server HTTP {}", resp.status));
    }

    let val = parse_json(&resp.text_utf8())?;
    let items = val
        .as_object()
        .and_then(|o| o.get("Items"))
        .and_then(|i| i.as_array())
        .ok_or_else(|| "Invalid Jellyfin/Emby Items payload".to_string())?;

    let mut count = 0usize;
    let tok_qs = if token.trim().is_empty() {
        String::new()
    } else {
        format!("&api_key={}", url_encode_component(token.trim()))
    };

    for entry in items {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(id) = obj.get("Id").and_then(|v| v.as_str()) else {
            continue;
        };
        let title = obj
            .get("Name")
            .and_then(|v| v.as_str())
            .unwrap_or("Untitled")
            .to_string();
        let kind_raw = obj.get("Type").and_then(|v| v.as_str()).unwrap_or("Movie");
        let media_kind = if kind_raw.eq_ignore_ascii_case("Episode") {
            "episode"
        } else {
            "movie"
        }
        .to_string();
        let series_title = obj.get("SeriesName").and_then(|v| v.as_str()).map(str::to_string);
        let season_num = obj.get("ParentIndexNumber").and_then(|v| v.as_flexible_i64()).map(|n| n.max(0) as u32);
        let episode_num = obj.get("IndexNumber").and_then(|v| v.as_flexible_i64()).map(|n| n.max(0) as u32);
        let year = obj.get("ProductionYear").and_then(|v| v.as_flexible_i64()).map(|n| n.max(0) as u32);
        let duration_ticks = obj.get("RunTimeTicks").and_then(|v| v.as_flexible_i64()).unwrap_or(0);
        let duration_ms = duration_ticks / 10_000;

        let user_data = obj.get("UserData").and_then(|u| u.as_object());
        let pos_ms = user_data
            .and_then(|u| u.get("PlaybackPositionTicks"))
            .and_then(|v| v.as_flexible_i64())
            .unwrap_or(0)
            / 10_000;
        let is_watched = user_data
            .and_then(|u| u.get("Played"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let is_fav = user_data
            .and_then(|u| u.get("IsFavorite"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let overview = obj.get("Overview").and_then(|v| v.as_str()).map(str::to_string);
        let rating = obj.get("OfficialRating").and_then(|v| v.as_str()).map(str::to_string);
        let genres = obj.get("Genres").and_then(|g| g.as_array()).map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        });
        let provider_ids = obj.get("ProviderIds").and_then(|p| p.as_object());
        let tmdb_id = provider_ids.and_then(|p| p.get("Tmdb")).and_then(|v| v.as_str()).map(str::to_string);
        let imdb_id = provider_ids.and_then(|p| p.get("Imdb")).and_then(|v| v.as_str()).map(str::to_string);
        let trailer_url = obj
            .get("RemoteTrailers")
            .and_then(|t| t.as_array())
            .and_then(|a| a.first())
            .and_then(|x| x.as_object())
            .and_then(|m| m.get("Url"))
            .and_then(|v| v.as_str())
            .map(str::to_string);

        let (mut intro_s, mut intro_e, mut cred_s, mut cred_e) = (None, None, None, None);
        if let Some(chapters) = obj.get("Chapters").and_then(|c| c.as_array()) {
            for (ci, ch) in chapters.iter().enumerate() {
                if let Some(co) = ch.as_object() {
                    let cname = co
                        .get("Name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let st_ms = co
                        .get("StartPositionTicks")
                        .and_then(|v| v.as_flexible_i64())
                        .unwrap_or(0)
                        / 10_000;
                    let next_ms = chapters
                        .get(ci + 1)
                        .and_then(|n| n.as_object())
                        .and_then(|no| no.get("StartPositionTicks"))
                        .and_then(|v| v.as_flexible_i64())
                        .map(|t| t / 10_000);
                    if cname.contains("intro") || cname.contains("opening") || cname == "op" {
                        intro_s = Some(st_ms);
                        intro_e = next_ms.or(Some(st_ms + 90_000));
                    } else if cname.contains("credits") || cname.contains("ending") || cname == "ed" {
                        cred_s = Some(st_ms);
                        cred_e = next_ms.or(if duration_ms > st_ms { Some(duration_ms) } else { None });
                    }
                }
            }
        }

        let poster_url = Some(format!(
            "{}{}/Items/{}/Images/Primary?maxWidth=600{}",
            base, api_prefix, id, tok_qs
        ));
        let backdrop_url = Some(format!(
            "{}{}/Items/{}/Images/Backdrop/0?maxWidth=1280{}",
            base, api_prefix, id, tok_qs
        ));
        let stream_url = format!(
            "{}{}/Videos/{}/stream?static=true{}",
            base, api_prefix, id, tok_qs
        );

        let container_ext = obj
            .get("Container")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        let input = MediaItemUpsertInput {
            share_id: Some(share_id),
            remote_id: Some(id.to_string()),
            media_kind,
            clean_title: title.clone(),
            title,
            series_title,
            season_num,
            episode_num,
            year,
            duration_ms,
            position_ms: pos_ms,
            is_watched,
            is_favorite: is_fav,
            user_rating: 0,
            content_rating: rating,
            overview,
            genres,
            poster_url,
            backdrop_url,
            trailer_url,
            stream_url,
            subtitle_url: None,
            container_ext,
            video_codec: None,
            hdr_tag: None,
            audio_tag: None,
            resolution_tag: None,
            tmdb_id,
            imdb_id,
            intro_start_ms: intro_s,
            intro_end_ms: intro_e,
            credits_start_ms: cred_s,
            credits_end_ms: cred_e,
        };
        store.upsert_media_item(&input).map_err(|e| e.to_string())?;
        count += 1;
    }

    Ok(count)
}

/// Scans a **Plex** Media Server into `media_items`.
pub fn scan_plex(
    store: &CatalogStore,
    share_id: i64,
    base_url: &str,
    plex_token: &str,
) -> Result<usize, String> {
    let base = base_url.trim().trim_end_matches('/');
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let tok_qs = if plex_token.trim().is_empty() {
        String::new()
    } else {
        format!("?X-Plex-Token={}", url_encode_component(plex_token.trim()))
    };

    let sec_req = HttpRequestSpec::get(format!("{}/library/sections{}", base, tok_qs))
        .with_header("Accept", "application/json");
    let sec_resp = execute_http_request(&sec_req, &policy)?;
    if !sec_resp.is_success() {
        return Err(format!("Plex HTTP {}", sec_resp.status));
    }

    let sec_val = parse_json(&sec_resp.text_utf8())?;
    let dirs = sec_val
        .as_object()
        .and_then(|o| o.get("MediaContainer"))
        .and_then(|mc| mc.as_object())
        .and_then(|mc| mc.get("Directory"))
        .and_then(|d| d.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();

    let mut total = 0usize;
    for dir in dirs {
        let Some(do_) = dir.as_object() else {
            continue;
        };
        let dtype = do_.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if dtype != "movie" && dtype != "show" {
            continue;
        }
        let Some(key) = do_.get("key").and_then(|v| v.as_str()) else {
            continue;
        };
        let list_url = if dtype == "show" {
            format!(
                "{}/library/sections/{}/all?type=4{}",
                base,
                key,
                if tok_qs.is_empty() {
                    String::new()
                } else {
                    format!("&{}", &tok_qs[1..])
                }
            )
        } else {
            format!("{}/library/sections/{}/all{}", base, key, tok_qs)
        };
        let resp = execute_http_request(
            &HttpRequestSpec::get(list_url).with_header("Accept", "application/json"),
            &policy,
        )?;
        if !resp.is_success() {
            continue;
        }
        let val = parse_json(&resp.text_utf8())?;
        let metas = val
            .as_object()
            .and_then(|o| o.get("MediaContainer"))
            .and_then(|mc| mc.as_object())
            .and_then(|mc| mc.get("Metadata"))
            .and_then(|m| m.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default();

        for meta in metas {
            let Some(mo) = meta.as_object() else {
                continue;
            };
            let Some(rkey) = mo.get("ratingKey").and_then(|v| v.as_str()) else {
                continue;
            };
            let title = mo
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Untitled")
                .to_string();
            let media_kind = if dtype == "show" { "episode" } else { "movie" }.to_string();
            let series_title = mo.get("grandparentTitle").and_then(|v| v.as_str()).map(str::to_string);
            let season_num = mo.get("parentIndex").and_then(|v| v.as_flexible_i64()).map(|n| n.max(0) as u32);
            let episode_num = mo.get("index").and_then(|v| v.as_flexible_i64()).map(|n| n.max(0) as u32);
            let year = mo.get("year").and_then(|v| v.as_flexible_i64()).map(|n| n.max(0) as u32);
            let duration_ms = mo.get("duration").and_then(|v| v.as_flexible_i64()).unwrap_or(0);
            let pos_ms = mo.get("viewOffset").and_then(|v| v.as_flexible_i64()).unwrap_or(0);
            let is_watched = mo.get("viewCount").and_then(|v| v.as_flexible_i64()).unwrap_or(0) > 0;
            let overview = mo.get("summary").and_then(|v| v.as_str()).map(str::to_string);
            let rating = mo.get("contentRating").and_then(|v| v.as_str()).map(str::to_string);

            let thumb = mo.get("thumb").and_then(|v| v.as_str()).map(|t| format!("{}{}{}", base, t, tok_qs));
            let art = mo.get("art").and_then(|v| v.as_str()).map(|t| format!("{}{}{}", base, t, tok_qs));

            let media_obj = mo
                .get("Media")
                .and_then(|m| m.as_array())
                .and_then(|a| a.first())
                .and_then(|x| x.as_object());
            let part_key = media_obj
                .and_then(|m| m.get("Part"))
                .and_then(|p| p.as_array())
                .and_then(|a| a.first())
                .and_then(|x| x.as_object())
                .and_then(|po| po.get("key"))
                .and_then(|v| v.as_str());
            let Some(pk) = part_key else {
                continue;
            };
            let stream_url = format!("{}{}{}", base, pk, tok_qs);
            let video_codec = media_obj
                .and_then(|m| m.get("videoCodec"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_ascii_uppercase());
            let audio_codec = media_obj
                .and_then(|m| m.get("audioCodec"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_ascii_uppercase());
            let container = media_obj
                .and_then(|m| m.get("container"))
                .and_then(|v| v.as_str())
                .map(str::to_string);

            let (mut intro_s, mut intro_e, mut cred_s, mut cred_e) = (None, None, None, None);
            if let Some(markers) = mo.get("Marker").and_then(|m| m.as_array()) {
                for mk in markers {
                    if let Some(mko) = mk.as_object() {
                        let mtype = mko.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        let so = mko.get("startTimeOffset").and_then(|v| v.as_flexible_i64());
                        let eo = mko.get("endTimeOffset").and_then(|v| v.as_flexible_i64());
                        if mtype == "intro" {
                            intro_s = so;
                            intro_e = eo;
                        } else if mtype == "credits" {
                            cred_s = so;
                            cred_e = eo;
                        }
                    }
                }
            }

            let input = MediaItemUpsertInput {
                share_id: Some(share_id),
                remote_id: Some(rkey.to_string()),
                media_kind,
                clean_title: title.clone(),
                title,
                series_title,
                season_num,
                episode_num,
                year,
                duration_ms,
                position_ms: pos_ms,
                is_watched,
                is_favorite: false,
                user_rating: 0,
                content_rating: rating,
                overview,
                genres: None,
                poster_url: thumb,
                backdrop_url: art,
                trailer_url: None,
                stream_url,
                subtitle_url: None,
                container_ext: container,
                video_codec,
                hdr_tag: None,
                audio_tag: audio_codec,
                resolution_tag: None,
                tmdb_id: None,
                imdb_id: None,
                intro_start_ms: intro_s,
                intro_end_ms: intro_e,
                credits_start_ms: cred_s,
                credits_end_ms: cred_e,
            };
            store.upsert_media_item(&input).map_err(|e| e.to_string())?;
            total += 1;
        }
    }

    Ok(total)
}

/// Best-effort two-way playback progress sync back to Plex, Jellyfin, or Emby.
pub fn sync_progress_to_media_server(
    store: &CatalogStore,
    item_id: i64,
    position_ms: i64,
    is_watched: bool,
) {
    let Ok(Some(item)) = store.get_media_item(item_id) else {
        return;
    };
    let (Some(share_id), Some(remote_id)) = (item.share_id, item.remote_id.as_deref()) else {
        return;
    };
    let Ok(Some(share)) = store.get_media_share(share_id) else {
        return;
    };
    let Ok(settings) = store.get_settings() else {
        return;
    };
    let policy = settings.network_policy();
    let base = share.endpoint_url.trim().trim_end_matches('/');
    let token = share.secret_token.as_deref().unwrap_or("").trim();

    match share.protocol.as_str() {
        "plex" => {
            let path = if is_watched {
                format!(
                    "{}/:/scrobble?identifier=com.plexapp.plugins.library&key={}&X-Plex-Token={}",
                    base,
                    url_encode_component(remote_id),
                    url_encode_component(token)
                )
            } else {
                format!(
                    "{}/:/timeline?ratingKey={}&identifier=com.plexapp.plugins.library&state=paused&time={}&duration={}&X-Plex-Token={}",
                    base,
                    url_encode_component(remote_id),
                    position_ms,
                    item.duration_ms.max(1),
                    url_encode_component(token)
                )
            };
            let _ = execute_http_request(&HttpRequestSpec::get(path).with_timeout_ms(3_000), &policy);
        }
        "jellyfin" | "emby" => {
            let prefix = if share.protocol == "emby" { "/emby" } else { "" };
            let url = format!("{}{}/Sessions/Playing/Progress", base, prefix);
            let mut body = String::from("{\"ItemId\":");
            crate::json::push_json_str(&mut body, remote_id);
            body.push_str(&format!(
                ",\"PositionTicks\":{},\"IsPaused\":true}}",
                position_ms.saturating_mul(10_000)
            ));
            let mut req = HttpRequestSpec {
                method: "POST".to_string(),
                url,
                headers: vec![("Content-Type".to_string(), "application/json".to_string())],
                body: body.into_bytes(),
                timeout_ms: 3_000,
            };
            if !token.is_empty() {
                req.headers.push(("X-Emby-Token".to_string(), token.to_string()));
            }
            let _ = execute_http_request(&req, &policy);
        }
        _ => {}
    }
}
