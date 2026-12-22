// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Automagic media organization, metadata & HD video trailer fetching, OpenSubtitles one-tap
//! search/download, IntroDB / TheIntroDB skip intros & credits, and Trakt.tv scrobbling.

use crate::http_client::{execute_http_request, url_encode_component, HttpRequestSpec};
use crate::json::{parse_json, push_json_opt_str, push_json_str};
use crate::store::CatalogStore;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedMediaFilename {
    pub clean_title: String,
    pub media_kind: String, // "movie" | "episode" | "video"
    pub series_title: Option<String>,
    pub season_num: Option<u32>,
    pub episode_num: Option<u32>,
    pub year: Option<u32>,
    pub resolution_tag: Option<String>,
    pub hdr_tag: Option<String>,
    pub video_codec: Option<String>,
    pub audio_tag: Option<String>,
}

/// Parses movie/TV release filenames such as:
/// - `Dune.Part.Two.2024.2160p.UHD.BluRay.DV.HDR10+.TrueHD.Atmos.mkv`
/// - `Severance.S02E03.Who.Is.Alive.1080p.WEB.H265.mkv`
pub fn parse_media_filename(raw_name: &str) -> ParsedMediaFilename {
    let fname = raw_name.rsplit(['/', '\\']).next().unwrap_or(raw_name);
    let stem = match fname.rsplit_once('.') {
        Some((s, ext)) if ext.len() <= 8 => s,
        _ => fname,
    };

    let mut out = ParsedMediaFilename {
        media_kind: "movie".to_string(),
        ..Default::default()
    };

    let lower = stem.to_ascii_lowercase();
    if lower.contains("2160p") || lower.contains("4k") || lower.contains("uhd") {
        out.resolution_tag = Some("4K UHD".to_string());
    } else if lower.contains("1080p") || lower.contains("1080i") {
        out.resolution_tag = Some("1080p".to_string());
    } else if lower.contains("720p") {
        out.resolution_tag = Some("720p".to_string());
    } else if lower.contains("480p") || lower.contains("576p") {
        out.resolution_tag = Some("SD".to_string());
    }

    if lower.contains("dolby.vision")
        || lower.contains("dolby vision")
        || lower.contains("dovi")
        || has_token(&lower, "dv")
    {
        out.hdr_tag = Some("Dolby Vision".to_string());
    } else if lower.contains("hdr10+") || lower.contains("hdr10plus") {
        out.hdr_tag = Some("HDR10+".to_string());
    } else if lower.contains("hdr10") || has_token(&lower, "hdr") {
        out.hdr_tag = Some("HDR10".to_string());
    } else if has_token(&lower, "hlg") {
        out.hdr_tag = Some("HLG".to_string());
    }

    if lower.contains("vvc") || lower.contains("h266") || lower.contains("h.266") {
        out.video_codec = Some("VVC (H.266)".to_string());
    } else if lower.contains("av1") {
        out.video_codec = Some("AV1".to_string());
    } else if lower.contains("hevc") || lower.contains("h265") || lower.contains("x265") || lower.contains("h.265") {
        out.video_codec = Some("HEVC".to_string());
    } else if lower.contains("h264") || lower.contains("x264") || lower.contains("avc") || lower.contains("h.264") {
        out.video_codec = Some("H.264".to_string());
    } else if lower.contains("vp9") {
        out.video_codec = Some("VP9".to_string());
    } else if lower.contains("vc-1") || lower.contains("vc1") {
        out.video_codec = Some("VC-1".to_string());
    }

    if lower.contains("atmos") {
        out.audio_tag = Some("Dolby Atmos".to_string());
    } else if lower.contains("truehd") {
        out.audio_tag = Some("Dolby TrueHD".to_string());
    } else if lower.contains("dts-hd") || lower.contains("dtshd") || lower.contains("dts.hd") {
        out.audio_tag = Some("DTS-HD MA".to_string());
    } else if has_token(&lower, "dts") {
        out.audio_tag = Some("DTS".to_string());
    } else if lower.contains("eac3") || lower.contains("e-ac3") || lower.contains("ddp") {
        out.audio_tag = Some("Dolby E-AC-3".to_string());
    } else if lower.contains("ac3") || lower.contains("dd5") {
        out.audio_tag = Some("Dolby AC-3".to_string());
    } else if lower.contains("flac") {
        out.audio_tag = Some("FLAC 24-bit".to_string());
    } else if lower.contains("alac") {
        out.audio_tag = Some("ALAC".to_string());
    } else if lower.contains("opus") {
        out.audio_tag = Some("Opus".to_string());
    }

    let tokens: Vec<&str> = stem
        .split(['.', '_', ' ', '-', '[', ']', '(', ')'])
        .filter(|t| !t.is_empty())
        .collect();

    let mut cut_idx = tokens.len();
    for (i, tok) in tokens.iter().enumerate() {
        if let Some((s, e)) = parse_sxxexx(tok) {
            out.media_kind = "episode".to_string();
            out.season_num = Some(s);
            out.episode_num = Some(e);
            cut_idx = cut_idx.min(i);
            break;
        }
        if tok.len() == 4 && tok.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(y) = tok.parse::<u32>() {
                if (1920..=2035).contains(&y) && i > 0 {
                    out.year = Some(y);
                    cut_idx = cut_idx.min(i);
                    break;
                }
            }
        }
        let tl = tok.to_ascii_lowercase();
        if matches!(
            tl.as_str(),
            "2160p" | "1080p" | "1080i" | "720p" | "480p" | "4k" | "uhd" | "bluray" | "bdrip"
                | "remux" | "webrip" | "webdl" | "web" | "hdrip" | "x264" | "x265" | "hevc"
                | "h264" | "h265" | "av1" | "dv" | "hdr" | "hdr10" | "atmos" | "truehd"
        ) && i > 0
        {
            cut_idx = cut_idx.min(i);
            break;
        }
    }

    let title_part = tokens[..cut_idx].join(" ");
    let cleaned = if title_part.trim().is_empty() {
        stem.replace(['.', '_'], " ").trim().to_string()
    } else {
        title_part.trim().to_string()
    };

    if out.media_kind == "episode" {
        out.series_title = Some(cleaned.clone());
        out.clean_title = format!(
            "{} S{:02}E{:02}",
            cleaned,
            out.season_num.unwrap_or(1),
            out.episode_num.unwrap_or(1)
        );
    } else {
        out.clean_title = cleaned;
    }

    out
}

fn has_token(lower: &str, needle: &str) -> bool {
    lower
        .split(['.', '_', ' ', '-', '[', ']', '(', ')'])
        .any(|t| t == needle)
}

fn parse_sxxexx(tok: &str) -> Option<(u32, u32)> {
    let b = tok.as_bytes();
    if b.len() < 4 || !matches!(b[0], b's' | b'S') {
        return None;
    }
    let e_pos = b.iter().position(|&c| c == b'e' || c == b'E')?;
    if e_pos <= 1 || e_pos + 1 >= b.len() {
        return None;
    }
    let s = tok[1..e_pos].parse::<u32>().ok()?;
    let e = tok[e_pos + 1..].parse::<u32>().ok()?;
    Some((s, e))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleDownloadCandidate {
    pub id: String,
    pub language: String,
    pub release: String,
    pub format: String,
    pub download_url: Option<String>,
    pub provider: String,
}

impl SubtitleDownloadCandidate {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"id\":");
        push_json_str(out, &self.id);
        out.push_str(",\"language\":");
        push_json_str(out, &self.language);
        out.push_str(",\"release\":");
        push_json_str(out, &self.release);
        out.push_str(",\"format\":");
        push_json_str(out, &self.format);
        out.push_str(",\"downloadUrl\":");
        push_json_opt_str(out, self.download_url.as_deref());
        out.push_str(",\"provider\":");
        push_json_str(out, &self.provider);
        out.push('}');
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkipSegmentsRecord {
    pub item_id: i64,
    pub intro_start_ms: Option<i64>,
    pub intro_end_ms: Option<i64>,
    pub credits_start_ms: Option<i64>,
    pub credits_end_ms: Option<i64>,
    pub source: String,
}

impl SkipSegmentsRecord {
    pub fn to_json(&self, out: &mut String) {
        let opt_i64 = |v: Option<i64>, o: &mut String| match v {
            Some(x) => o.push_str(&x.to_string()),
            None => o.push_str("null"),
        };
        out.push_str("{\"itemId\":");
        out.push_str(&self.item_id.to_string());
        out.push_str(",\"introStartMs\":");
        opt_i64(self.intro_start_ms, out);
        out.push_str(",\"introEndMs\":");
        opt_i64(self.intro_end_ms, out);
        out.push_str(",\"creditsStartMs\":");
        opt_i64(self.credits_start_ms, out);
        out.push_str(",\"creditsEndMs\":");
        opt_i64(self.credits_end_ms, out);
        out.push_str(",\"source\":");
        push_json_str(out, &self.source);
        out.push('}');
    }
}

/// Enriches a single media item with poster/backdrop artwork, overview, genres, content rating,
/// IMDB/TMDB IDs, and playable HD video trailer URL.
/// Uses TMDB when `settings.tmdb_api_key` is set, and falls back to zero-key **Apple iTunes**
/// (movies + HD `previewUrl` trailers) and **TVMaze** (TV shows).
pub fn enrich_media_item(store: &CatalogStore, item_id: i64) -> Result<String, String> {
    let item = store
        .get_media_item(item_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Media item not found".to_string())?;
    let settings = store.get_settings().map_err(|e| e.to_string())?;
    let policy = settings.network_policy();

    let query = item
        .series_title
        .as_deref()
        .unwrap_or(&item.clean_title)
        .to_string();

    if let Some(ref tmdb_key) = settings.tmdb_api_key.as_deref().filter(|k| !k.trim().is_empty()) {
        if let Ok(json_out) = fetch_tmdb_metadata(store, item_id, &item.media_kind, &query, item.year, tmdb_key.trim(), &policy) {
            return Ok(json_out);
        }
    }

    if item.media_kind == "episode" {
        if let Ok(resp) = execute_http_request(
            &HttpRequestSpec::get(format!(
                "https://api.tvmaze.com/singlesearch/shows?q={}",
                url_encode_component(&query)
            )),
            &policy,
        ) {
            if resp.is_success() {
                if let Ok(val) = parse_json(&resp.text_utf8()) {
                    if let Some(obj) = val.as_object() {
                        let overview = obj
                            .get("summary")
                            .and_then(|v| v.as_str())
                            .map(strip_html_tags);
                        let poster = obj
                            .get("image")
                            .and_then(|i| i.as_object())
                            .and_then(|im| im.get("original").or_else(|| im.get("medium")))
                            .and_then(|u| u.as_str());
                        let imdb = obj
                            .get("externals")
                            .and_then(|e| e.as_object())
                            .and_then(|ex| ex.get("imdb"))
                            .and_then(|v| v.as_str());
                        let genres = obj
                            .get("genres")
                            .and_then(|g| g.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            });
                        let _ = store.update_media_enrichment(
                            item_id,
                            overview.as_deref(),
                            genres.as_deref(),
                            poster,
                            None,
                            None,
                            None,
                            None,
                            imdb,
                        );
                        if let Some(updated) = store.get_media_item(item_id).map_err(|e| e.to_string())? {
                            let mut s = String::new();
                            updated.to_json(&mut s);
                            return Ok(s);
                        }
                    }
                }
            }
        }
    } else {
        // Zero-key Apple iTunes Movie Search API (includes high-res artwork & playable HD trailer!)
        let url = format!(
            "https://itunes.apple.com/search?term={}&media=movie&entity=movie&limit=1",
            url_encode_component(&query)
        );
        if let Ok(resp) = execute_http_request(&HttpRequestSpec::get(url), &policy) {
            if resp.is_success() {
                if let Ok(val) = parse_json(&resp.text_utf8()) {
                    if let Some(first) = val
                        .as_object()
                        .and_then(|o| o.get("results"))
                        .and_then(|r| r.as_array())
                        .and_then(|a| a.first())
                        .and_then(|x| x.as_object())
                    {
                        let poster = first
                            .get("artworkUrl100")
                            .and_then(|v| v.as_str())
                            .map(|u| u.replace("100x100bb", "1000x1500bb"));
                        let trailer = first.get("previewUrl").and_then(|v| v.as_str());
                        let overview = first
                            .get("longDescription")
                            .or_else(|| first.get("shortDescription"))
                            .and_then(|v| v.as_str());
                        let genre = first.get("primaryGenreName").and_then(|v| v.as_str());
                        let rating = first.get("contentAdvisoryRating").and_then(|v| v.as_str());
                        let _ = store.update_media_enrichment(
                            item_id,
                            overview,
                            genre,
                            poster.as_deref(),
                            None,
                            trailer,
                            rating,
                            None,
                            None,
                        );
                        if let Some(updated) = store.get_media_item(item_id).map_err(|e| e.to_string())? {
                            let mut s = String::new();
                            updated.to_json(&mut s);
                            return Ok(s);
                        }
                    }
                }
            }
        }
    }

    let mut out = String::new();
    item.to_json(&mut out);
    Ok(out)
}

fn fetch_tmdb_metadata(
    store: &CatalogStore,
    item_id: i64,
    media_kind: &str,
    query: &str,
    year: Option<u32>,
    api_key: &str,
    policy: &crate::network::NetworkPolicy,
) -> Result<String, String> {
    let endpoint = if media_kind == "episode" { "tv" } else { "movie" };
    let mut url = format!(
        "https://api.themoviedb.org/3/search/{}?api_key={}&query={}&append_to_response=videos",
        endpoint,
        url_encode_component(api_key),
        url_encode_component(query)
    );
    if let Some(y) = year {
        url.push_str(&format!("&year={}", y));
    }
    let resp = execute_http_request(&HttpRequestSpec::get(url), policy)?;
    if !resp.is_success() {
        return Err(format!("TMDB HTTP {}", resp.status));
    }
    let val = parse_json(&resp.text_utf8())?;
    let first = val
        .as_object()
        .and_then(|o| o.get("results"))
        .and_then(|r| r.as_array())
        .and_then(|a| a.first())
        .and_then(|x| x.as_object())
        .ok_or_else(|| "No TMDB match".to_string())?;

    let tmdb_id = first.get("id").and_then(|v| v.as_flexible_i64()).map(|n| n.to_string());
    let overview = first.get("overview").and_then(|v| v.as_str());
    let poster = first
        .get("poster_path")
        .and_then(|v| v.as_str())
        .map(|p| format!("https://image.tmdb.org/t/p/w780{}", p));
    let backdrop = first
        .get("backdrop_path")
        .and_then(|v| v.as_str())
        .map(|p| format!("https://image.tmdb.org/t/p/w1280{}", p));

    let mut trailer_url: Option<String> = None;
    if let Some(ref tid) = tmdb_id {
        let v_url = format!(
            "https://api.themoviedb.org/3/{}/{}/videos?api_key={}",
            endpoint,
            tid,
            url_encode_component(api_key)
        );
        if let Ok(vr) = execute_http_request(&HttpRequestSpec::get(v_url), policy) {
            if vr.is_success() {
                if let Ok(vv) = parse_json(&vr.text_utf8()) {
                    if let Some(arr) = vv.as_object().and_then(|o| o.get("results")).and_then(|r| r.as_array()) {
                        for vid in arr {
                            if let Some(vo) = vid.as_object() {
                                let site = vo.get("site").and_then(|v| v.as_str()).unwrap_or("");
                                let vtype = vo.get("type").and_then(|v| v.as_str()).unwrap_or("");
                                if site.eq_ignore_ascii_case("YouTube")
                                    && vtype.eq_ignore_ascii_case("Trailer")
                                {
                                    if let Some(key) = vo.get("key").and_then(|v| v.as_str()) {
                                        trailer_url = Some(format!("https://www.youtube.com/watch?v={}", key));
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let _ = store.update_media_enrichment(
        item_id,
        overview,
        None,
        poster.as_deref(),
        backdrop.as_deref(),
        trailer_url.as_deref(),
        None,
        tmdb_id.as_deref(),
        None,
    );
    let updated = store
        .get_media_item(item_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Item missing".to_string())?;
    let mut s = String::new();
    updated.to_json(&mut s);
    Ok(s)
}

/// Searches OpenSubtitles REST API v1 (with optional `opensubtitles_api_key`).
pub fn search_opensubtitles(
    store: &CatalogStore,
    query: &str,
    imdb_id: Option<&str>,
    language: &str,
) -> Result<Vec<SubtitleDownloadCandidate>, String> {
    let settings = store.get_settings().map_err(|e| e.to_string())?;
    let policy = settings.network_policy();
    let lang = if language.trim().is_empty() {
        "en"
    } else {
        language.trim()
    };

    let mut url = format!(
        "https://api.opensubtitles.com/api/v1/subtitles?query={}&languages={}",
        url_encode_component(query),
        url_encode_component(lang)
    );
    if let Some(imdb) = imdb_id.filter(|s| !s.trim().is_empty()) {
        let digits: String = imdb.chars().filter(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            url.push_str(&format!("&imdb_id={}", digits));
        }
    }

    let mut req = HttpRequestSpec::get(url)
        .with_header("User-Agent", "FerritePlayer v0.3")
        .with_header("Accept", "application/json");
    if let Some(key) = settings.opensubtitles_api_key.as_deref().filter(|s| !s.trim().is_empty()) {
        req = req.with_header("Api-Key", key.trim());
    }

    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!(
            "OpenSubtitles returned HTTP {}. Configure an OpenSubtitles API key in Settings for full quota.",
            resp.status
        ));
    }

    let val = parse_json(&resp.text_utf8())?;
    let mut out = Vec::new();
    if let Some(arr) = val.as_object().and_then(|o| o.get("data")).and_then(|d| d.as_array()) {
        for item in arr.iter().take(15) {
            if let Some(attrs) = item.as_object().and_then(|o| o.get("attributes")).and_then(|a| a.as_object()) {
                let release = attrs
                    .get("release")
                    .and_then(|v| v.as_str())
                    .unwrap_or(query)
                    .to_string();
                let language = attrs
                    .get("language")
                    .and_then(|v| v.as_str())
                    .unwrap_or(lang)
                    .to_string();
                let file_id = attrs
                    .get("files")
                    .and_then(|f| f.as_array())
                    .and_then(|a| a.first())
                    .and_then(|fo| fo.as_object())
                    .and_then(|m| m.get("file_id"))
                    .and_then(|v| v.as_flexible_i64())
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                if !file_id.is_empty() {
                    out.push(SubtitleDownloadCandidate {
                        id: file_id,
                        language,
                        release,
                        format: "srt".to_string(),
                        download_url: None,
                        provider: "OpenSubtitles".to_string(),
                    });
                }
            }
        }
    }
    Ok(out)
}

pub fn download_opensubtitles_content(
    store: &CatalogStore,
    id_or_url: &str,
) -> Result<String, String> {
    let settings = store.get_settings().map_err(|e| e.to_string())?;
    let policy = settings.network_policy();

    if id_or_url.starts_with("http://") || id_or_url.starts_with("https://") {
        if !id_or_url.starts_with("https://") {
            return Err("Direct subtitle download URLs must use https://".to_string());
        }
        let resp = execute_http_request(&HttpRequestSpec::get(id_or_url), &policy)?;
        if !resp.is_success() {
            return Err(format!("Subtitle download HTTP {}", resp.status));
        }
        return Ok(resp.text_utf8());
    }

    let api_key = settings
        .opensubtitles_api_key
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Set your free OpenSubtitles API key in Settings to download subtitles".to_string())?;

    let trimmed_id = id_or_url.trim();
    if trimmed_id.is_empty() || !trimmed_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Invalid OpenSubtitles file_id: expected positive integer".to_string());
    }
    let body = format!("{{\"file_id\":{}}}", trimmed_id);
    let req = HttpRequestSpec {
        method: "POST".to_string(),
        url: "https://api.opensubtitles.com/api/v1/download".to_string(),
        headers: vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Accept".to_string(), "application/json".to_string()),
            ("User-Agent".to_string(), "FerritePlayer v0.3".to_string()),
            ("Api-Key".to_string(), api_key.trim().to_string()),
        ],
        body: body.into_bytes(),
        timeout_ms: 12_000,
    };
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("OpenSubtitles download API HTTP {}", resp.status));
    }
    let val = parse_json(&resp.text_utf8())?;
    let link = val
        .as_object()
        .and_then(|o| o.get("link"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing download link from OpenSubtitles".to_string())?;
    let sub_resp = execute_http_request(&HttpRequestSpec::get(link), &policy)?;
    if !sub_resp.is_success() {
        return Err(format!("Failed downloading subtitle file HTTP {}", sub_resp.status));
    }
    Ok(sub_resp.text_utf8())
}

/// Resolves Intro & Credits skip timestamps using cached DB chapters first,
/// then querying **TheIntroDB.org** / **IntroDB.app** APIs.
pub fn resolve_skip_segments(store: &CatalogStore, item_id: i64) -> Result<SkipSegmentsRecord, String> {
    let item = store
        .get_media_item(item_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Media item not found".to_string())?;

    if item.intro_start_ms.is_some() || item.credits_start_ms.is_some() {
        return Ok(SkipSegmentsRecord {
            item_id,
            intro_start_ms: item.intro_start_ms,
            intro_end_ms: item.intro_end_ms,
            credits_start_ms: item.credits_start_ms,
            credits_end_ms: item.credits_end_ms,
            source: "chapters".to_string(),
        });
    }

    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();

    // Try TheIntroDB.org API (`https://api.theintrodb.org/v1/media`)
    let mut query_parts = Vec::new();
    if let Some(ref tid) = item.tmdb_id.as_deref().filter(|s| !s.is_empty()) {
        query_parts.push(format!("tmdb_id={}", url_encode_component(tid)));
    } else if let Some(ref iid) = item.imdb_id.as_deref().filter(|s| !s.is_empty()) {
        query_parts.push(format!("imdb_id={}", url_encode_component(iid)));
    }
    if let Some(s) = item.season_num {
        query_parts.push(format!("season={}", s));
    }
    if let Some(e) = item.episode_num {
        query_parts.push(format!("episode={}", e));
    }

    if !query_parts.is_empty() {
        let url = format!("https://api.theintrodb.org/v1/media?{}", query_parts.join("&"));
        if let Ok(resp) = execute_http_request(&HttpRequestSpec::get(url).with_timeout_ms(5_000), &policy) {
            if resp.is_success() {
                if let Ok(val) = parse_json(&resp.text_utf8()) {
                    let intro = val
                        .as_object()
                        .and_then(|o| o.get("intro"))
                        .and_then(|i| i.as_array())
                        .and_then(|a| a.first())
                        .and_then(|x| x.as_object());
                    let credits = val
                        .as_object()
                        .and_then(|o| o.get("credits"))
                        .and_then(|i| i.as_array())
                        .and_then(|a| a.first())
                        .and_then(|x| x.as_object());
                    let is_ms = intro.and_then(|o| o.get("start_ms")).and_then(|v| v.as_flexible_i64());
                    let ie_ms = intro.and_then(|o| o.get("end_ms")).and_then(|v| v.as_flexible_i64());
                    let cs_ms = credits.and_then(|o| o.get("start_ms")).and_then(|v| v.as_flexible_i64());
                    let ce_ms = credits.and_then(|o| o.get("end_ms")).and_then(|v| v.as_flexible_i64());
                    if is_ms.is_some() || cs_ms.is_some() {
                        let _ = store.update_media_skip_segments(item_id, is_ms, ie_ms, cs_ms, ce_ms);
                        return Ok(SkipSegmentsRecord {
                            item_id,
                            intro_start_ms: is_ms,
                            intro_end_ms: ie_ms,
                            credits_start_ms: cs_ms,
                            credits_end_ms: ce_ms,
                            source: "theintrodb".to_string(),
                        });
                    }
                }
            }
        }
    }

    // Fallback: IntroDB.app (`https://api.introdb.app/segments?imdb_id=...`)
    if let (Some(iid), Some(s), Some(e)) = (
        item.imdb_id.as_deref().filter(|s| !s.is_empty()),
        item.season_num,
        item.episode_num,
    ) {
        let url = format!(
            "https://api.introdb.app/segments?imdb_id={}&season={}&episode={}",
            url_encode_component(iid),
            s,
            e
        );
        if let Ok(resp) = execute_http_request(&HttpRequestSpec::get(url).with_timeout_ms(5_000), &policy) {
            if resp.is_success() {
                if let Ok(val) = parse_json(&resp.text_utf8()) {
                    if let Some(obj) = val.as_object() {
                        let is_ms = obj.get("start_sec").and_then(|v| v.as_f64()).map(|x| (x * 1000.0) as i64);
                        let ie_ms = obj.get("end_sec").and_then(|v| v.as_f64()).map(|x| (x * 1000.0) as i64);
                        if is_ms.is_some() && ie_ms.is_some() {
                            let _ = store.update_media_skip_segments(item_id, is_ms, ie_ms, None, None);
                            return Ok(SkipSegmentsRecord {
                                item_id,
                                intro_start_ms: is_ms,
                                intro_end_ms: ie_ms,
                                credits_start_ms: None,
                                credits_end_ms: None,
                                source: "introdb".to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    Ok(SkipSegmentsRecord {
        item_id,
        intro_start_ms: None,
        intro_end_ms: None,
        credits_start_ms: None,
        credits_end_ms: None,
        source: "none".to_string(),
    })
}

/// Posts a playback scrobble (`"start"`, `"pause"`, or `"stop"`) to Trakt.tv.
pub fn trakt_scrobble(
    store: &CatalogStore,
    item_id: i64,
    action: &str,
    progress_pct: f32,
) -> Result<String, String> {
    let settings = store.get_settings().map_err(|e| e.to_string())?;
    let client_id = settings
        .trakt_client_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Configure Trakt Client ID in Settings".to_string())?;
    let token = settings
        .trakt_access_token
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Configure Trakt Access Token in Settings".to_string())?;
    let item = store
        .get_media_item(item_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Media item not found".to_string())?;

    let act = match action.trim().to_ascii_lowercase().as_str() {
        "pause" => "pause",
        "stop" => "stop",
        _ => "start",
    };

    let mut body = String::from("{");
    if item.media_kind == "episode" {
        body.push_str("\"episode\":{\"title\":");
        push_json_str(&mut body, &item.clean_title);
        body.push_str(",\"season\":");
        body.push_str(&item.season_num.unwrap_or(1).to_string());
        body.push_str(",\"number\":");
        body.push_str(&item.episode_num.unwrap_or(1).to_string());
        body.push_str("},\"show\":{\"title\":");
        push_json_str(&mut body, item.series_title.as_deref().unwrap_or(&item.clean_title));
        body.push('}');
    } else {
        body.push_str("\"movie\":{\"title\":");
        push_json_str(&mut body, &item.clean_title);
        if let Some(y) = item.year {
            body.push_str(",\"year\":");
            body.push_str(&y.to_string());
        }
        body.push('}');
    }
    body.push_str(&format!(",\"progress\":{:.1}}}", progress_pct.clamp(0.0, 100.0)));

    let req = HttpRequestSpec {
        method: "POST".to_string(),
        url: format!("https://api.trakt.tv/scrobble/{}", act),
        headers: vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("trakt-api-version".to_string(), "2".to_string()),
            ("trakt-api-key".to_string(), client_id.trim().to_string()),
            ("Authorization".to_string(), format!("Bearer {}", token.trim())),
        ],
        body: body.into_bytes(),
        timeout_ms: 8_000,
    };
    let resp = execute_http_request(&req, &settings.network_policy())?;
    if !resp.is_success() {
        return Err(format!("Trakt scrobble HTTP {}", resp.status));
    }
    Ok(resp.text_utf8())
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
}
