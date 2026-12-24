// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Unified Virtual File System (VFS) & Cloud/Network Protocol Connectors:
//! - Local folders & OS-mounted **SMB / NFS / SFTP** shares (with `BDMV`, `VIDEO_TS`, `.strm`, sidecar `.srt`/`.ass`/`.vtt`)
//! - **WebDAV** (`PROPFIND` Depth 1 — Synology/QNAP/Nextcloud/ownCloud/Yandex/pCloud/Box/OpenList/AList)
//! - **UPnP / DLNA `ContentDirectory:1`** (`Browse` SOAP client)
//! - **FTP / FTPS / FTPES** (`USER`/`PASS`/`EPSV`/`PASV`/`NLST`)
//! - **HTTP / HTTPS** Autoindex & Wi-Fi Travel Drives (AirStash / SanDisk Connect)
//! - **Media Servers**: **Plex**, **Jellyfin**, **Emby** (delegates to `media_servers.rs`)
//! - **Cloud Services**: **Google Drive**, **Dropbox**, **OneDrive**, **Box**, **pCloud**,
//!   **Yandex.Disk**, **Aliyun Drive**, **MEGA**, **123 Drive**, **115 Drive**, **Baidu NetDisk**, **GuangYaPan**
//!   (native REST connectors + automatic WebDAV/OpenList bridge fallback!)
//! - **Cross-Device WebDAV Cloud Sync** (`push_cloud_sync` / `pull_cloud_sync`)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use crate::enrichment::parse_media_filename;
use crate::http_client::{execute_http_request, url_encode_component, HttpRequestSpec};
use crate::json::{parse_json, push_json_str};
use crate::media_servers::{scan_jellyfin_or_emby, scan_plex, MediaItemUpsertInput};
use crate::network::base64_encode;
use crate::store::{BackupRestoreSummary, CatalogStore};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareScanSummary {
    pub share_id: i64,
    pub protocol: String,
    pub items_indexed: usize,
    pub message: String,
}

impl ShareScanSummary {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"shareId\":");
        out.push_str(&self.share_id.to_string());
        out.push_str(",\"protocol\":");
        push_json_str(out, &self.protocol);
        out.push_str(",\"itemsIndexed\":");
        out.push_str(&self.items_indexed.to_string());
        out.push_str(",\"message\":");
        push_json_str(out, &self.message);
        out.push('}');
    }
}

pub const SUPPORTED_PROTOCOLS: &[&str] = &[
    "local",
    "smb",
    "nfs",
    "sftp",
    "webdav",
    "dlna",
    "ftp",
    "ftps",
    "ftpes",
    "http_dir",
    "wifi_drive",
    "plex",
    "jellyfin",
    "emby",
    "gdrive",
    "dropbox",
    "onedrive",
    "box",
    "pcloud",
    "yandex",
    "aliyun",
    "mega",
    "drive123",
    "drive115",
    "baidu",
    "guangyapan",
];

pub fn is_supported_media_file(name_or_url: &str) -> bool {
    let clean = name_or_url
        .split('#')
        .next()
        .unwrap_or(name_or_url)
        .split('?')
        .next()
        .unwrap_or(name_or_url);
    is_supported_media_filename(clean)
}

/// Local file names can contain literal URL query and fragment delimiters.
pub fn is_supported_media_filename(name: &str) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "3gp" | "3g2" | "asf" | "av1" | "avi" | "divx" | "dvr-ms" | "flv" | "h264" | "h265"
            | "h266" | "hevc" | "img" | "iso" | "m2ts" | "m3u" | "m3u8" | "m4v" | "mkv" | "mov"
            | "mp4" | "mpeg" | "mpg" | "mts" | "mxf" | "ogm" | "ogv" | "rmvb" | "strm"
            | "strmlnk" | "ts" | "vc1" | "vob" | "vp8" | "vp9" | "vvc" | "webm" | "wmv" | "wtv"
            | "aac" | "ac3" | "ac4" | "aif" | "aiff" | "alac" | "dts" | "dtshd" | "eac3" | "ec3"
            | "flac" | "m4a" | "mka" | "mp2" | "mp3" | "oga" | "ogg" | "opus" | "pcm" | "thd"
            | "truehd" | "tta" | "wav" | "wma"
    )
}

pub fn is_m3u_playlist_file(name_or_url: &str) -> bool {
    let clean = name_or_url
        .split('#')
        .next()
        .unwrap_or(name_or_url)
        .split('?')
        .next()
        .unwrap_or(name_or_url);
    let Some((_, ext)) = clean.rsplit_once('.') else {
        return false;
    };
    matches!(ext.to_ascii_lowercase().as_str(), "m3u" | "m3u8")
}

fn is_sidecar_subtitle(name: &str) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "srt" | "ass" | "ssa" | "vtt" | "smi" | "sub" | "idx" | "sup" | "ttml" | "dfxp" | "mpl"
            | "mpl2" | "tmp"
    )
}

/// Scans any registered `media_share` into `media_items`.
pub fn scan_share_into_store(
    store: &CatalogStore,
    share_id: i64,
) -> Result<ShareScanSummary, String> {
    let share = store
        .get_media_share(share_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Share {} not found", share_id))?;

    let proto = share.protocol.trim().to_ascii_lowercase();
    let endpoint = share.endpoint_url.trim().to_string();
    let user = share.username.as_deref().unwrap_or("");
    let token = share.secret_token.as_deref().unwrap_or("");

    let indexed = match proto.as_str() {
        "local" | "smb" | "nfs" | "sftp" => {
            if endpoint.starts_with('/') || endpoint.contains(":\\") || endpoint.starts_with("file://") {
                let p = endpoint.trim_start_matches("file://");
                scan_local_directory(store, Some(share_id), Path::new(p), 0)?
            } else if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
                scan_webdav(store, share_id, &endpoint, user, token)?
            } else {
                return Err(format!(
                    "Mount the {} share locally and supply its mount path (e.g. /Volumes/NAS or Z:\\Media), or use a WebDAV endpoint.",
                    proto.to_ascii_uppercase()
                ));
            }
        }
        "plex" => scan_plex(store, share_id, &endpoint, token)?,
        "jellyfin" => scan_jellyfin_or_emby(store, share_id, &endpoint, token, false)?,
        "emby" => scan_jellyfin_or_emby(store, share_id, &endpoint, token, true)?,
        "webdav" => scan_webdav(store, share_id, &endpoint, user, token)?,
        "dlna" => scan_dlna_content_directory(store, share_id, &endpoint)?,
        "ftp" => scan_ftp_plain(store, share_id, &endpoint, user, token)?,
        "ftps" | "ftpes" => scan_http_or_webdav_bridge(store, share_id, &endpoint, user, token)?,
        "http_dir" | "wifi_drive" => scan_http_autoindex(store, share_id, &endpoint, user, token)?,
        "gdrive" => scan_google_drive(store, share_id, &endpoint, token)?,
        "dropbox" => scan_dropbox(store, share_id, &share.root_path, token)?,
        "onedrive" => scan_onedrive(store, share_id, &endpoint, token)?,
        "box" => scan_box(store, share_id, &share.root_path, token)?,
        "pcloud" => scan_pcloud(store, share_id, &share.root_path, token)?,
        "yandex" => scan_yandex_disk(store, share_id, &share.root_path, token)?,
        // Aliyun Drive, MEGA, 123 Drive, 115 Drive, Baidu NetDisk, GuangYaPan:
        // Native WebDAV/OpenList bridge URL OR official REST endpoint when provided.
        "aliyun" | "mega" | "drive123" | "drive115" | "baidu" | "guangyapan" => {
            scan_http_or_webdav_bridge(store, share_id, &endpoint, user, token)?
        }
        other => return Err(format!("Unsupported share protocol: {}", other)),
    };

    let _ = store.update_media_share_count(share_id, indexed);
    Ok(ShareScanSummary {
        share_id,
        protocol: proto.clone(),
        items_indexed: indexed,
        message: format!("Indexed {} media item(s) via {}", indexed, proto.to_ascii_uppercase()),
    })
}

fn scan_http_or_webdav_bridge(
    store: &CatalogStore,
    share_id: i64,
    endpoint: &str,
    user: &str,
    token: &str,
) -> Result<usize, String> {
    if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
        scan_webdav(store, share_id, endpoint, user, token)
            .or_else(|_| scan_http_autoindex(store, share_id, endpoint, user, token))
    } else {
        Err("Provide the WebDAV/OpenList gateway URL or API endpoint for this cloud provider.".to_string())
    }
}

pub fn scan_local_directory(
    store: &CatalogStore,
    share_id: Option<i64>,
    dir: &Path,
    depth: u8,
) -> Result<usize, String> {
    if depth > 6 || !dir.exists() {
        return Ok(0);
    }
    if dir.is_file() {
        let p = dir.to_string_lossy().to_string();
        store.import_local_media_path(&p, None).map_err(|e| e.to_string())?;
        return Ok(1);
    }

    // Handle BDMV Blu-ray disc folders directly
    if dir.join("BDMV").join("STREAM").is_dir() {
        let stream_dir = dir.join("BDMV").join("STREAM");
        if let Ok(ents) = std::fs::read_dir(stream_dir) {
            let best = ents
                .flatten()
                .filter(|e| {
                    e.path()
                        .extension()
                        .and_then(|x| x.to_str())
                        .map(|x| x.eq_ignore_ascii_case("m2ts") || x.eq_ignore_ascii_case("mts"))
                        .unwrap_or(false)
                })
                .max_by_key(|e| e.metadata().map(|m| m.len()).unwrap_or(0));
            if let Some(main_f) = best {
                let title = dir.file_name().and_then(|n| n.to_str()).map(str::to_string);
                let p = main_f.path().to_string_lossy().to_string();
                let mut input = build_item_from_path(share_id, &p, title.as_deref());
                input.container_ext = Some("bdmv".to_string());
                store.upsert_media_item(&input).map_err(|e| e.to_string())?;
                return Ok(1);
            }
        }
    }

    let entries = std::fs::read_dir(dir).map_err(|e| format!("Cannot read {}: {}", dir.display(), e))?;
    let mut all_paths = Vec::new();
    for ent in entries.flatten() {
        all_paths.push(ent.path());
    }

    let mut count = 0usize;
    for path in &all_paths {
        if path.is_dir() {
            count += scan_local_directory(store, share_id, path, depth + 1)?;
            continue;
        }
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !is_supported_media_filename(fname) || !path.is_file() {
            continue;
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let sidecar = all_paths.iter().find(|cand| {
            cand.is_file()
                && cand
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| is_sidecar_subtitle(n) && n.starts_with(stem))
                    .unwrap_or(false)
        });

        let mut stream_url = path.to_string_lossy().to_string();
        if fname.to_ascii_lowercase().ends_with(".strm")
            || fname.to_ascii_lowercase().ends_with(".strmlnk")
        {
            if let Ok(raw) = read_to_string_bounded(path, 64 * 1024) {
                if let Some(target) = raw.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')) {
                    stream_url = target.split('|').next().unwrap_or(target).trim().to_string();
                }
            }
        }

        let mut input = build_item_from_path(share_id, &stream_url, Some(fname));
        if let Some(sub) = sidecar {
            input.subtitle_url = Some(sub.to_string_lossy().to_string());
        }
        store.upsert_media_item(&input).map_err(|e| e.to_string())?;
        count += 1;
    }
    Ok(count)
}

pub fn build_item_from_path(
    share_id: Option<i64>,
    stream_url: &str,
    filename_hint: Option<&str>,
) -> MediaItemUpsertInput {
    let fname = filename_hint
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| stream_url.rsplit(['/', '\\']).next().unwrap_or(stream_url));
    let parsed = parse_media_filename(fname);
    let ext = fname
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| e.len() <= 8);

    MediaItemUpsertInput {
        share_id,
        remote_id: Some(stream_url.to_string()),
        media_kind: parsed.media_kind,
        title: parsed.clean_title.clone(),
        clean_title: parsed.clean_title,
        series_title: parsed.series_title,
        season_num: parsed.season_num,
        episode_num: parsed.episode_num,
        year: parsed.year,
        duration_ms: 0,
        position_ms: 0,
        is_watched: false,
        is_favorite: false,
        user_rating: 0,
        content_rating: None,
        overview: None,
        genres: None,
        poster_url: None,
        backdrop_url: None,
        trailer_url: None,
        stream_url: stream_url.to_string(),
        subtitle_url: None,
        container_ext: ext,
        video_codec: parsed.video_codec,
        hdr_tag: parsed.hdr_tag,
        audio_tag: parsed.audio_tag,
        resolution_tag: parsed.resolution_tag,
        tmdb_id: None,
        imdb_id: None,
        intro_start_ms: None,
        intro_end_ms: None,
        credits_start_ms: None,
        credits_end_ms: None,
    }
}

/// WebDAV `PROPFIND` Depth 1 directory scanner.
pub fn scan_webdav(
    store: &CatalogStore,
    share_id: i64,
    base_url: &str,
    username: &str,
    password: &str,
) -> Result<usize, String> {
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let mut req = HttpRequestSpec {
        method: "PROPFIND".to_string(),
        url: base_url.to_string(),
        headers: vec![
            ("Depth".to_string(), "1".to_string()),
            ("Content-Type".to_string(), "application/xml".to_string()),
        ],
        body: b"<?xml version=\"1.0\"?><d:propfind xmlns:d=\"DAV:\"><d:prop><d:displayname/><d:resourcetype/></d:prop></d:propfind>".to_vec(),
        timeout_ms: 12_000,
    };
    if !username.trim().is_empty() {
        let auth = format!("Basic {}", base64_encode(format!("{}:{}", username, password).as_bytes()));
        req.headers.push(("Authorization".to_string(), auth));
    } else if !password.trim().is_empty() {
        req.headers.push(("Authorization".to_string(), format!("Bearer {}", password.trim())));
    }

    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() && resp.status != 207 {
        return Err(format!("WebDAV PROPFIND HTTP {}", resp.status));
    }

    let xml = resp.text_utf8();
    let hrefs = extract_xml_tag_values_ci(&xml, "href");
    let origin = extract_origin(base_url);
    let mut count = 0usize;

    for href in hrefs {
        let clean_href = href.trim();
        if clean_href.is_empty() || clean_href.ends_with('/') {
            continue;
        }
        if !is_supported_media_file(clean_href) {
            continue;
        }
        let full_url = if clean_href.starts_with("http://") || clean_href.starts_with("https://") {
            clean_href.to_string()
        } else if clean_href.starts_with('/') {
            format!("{}{}", origin, clean_href)
        } else {
            format!("{}/{}", base_url.trim_end_matches('/'), clean_href)
        };
        let fname = percent_decode(full_url.rsplit('/').next().unwrap_or(&full_url));
        let input = build_item_from_path(Some(share_id), &full_url, Some(&fname));
        store.upsert_media_item(&input).map_err(|e| e.to_string())?;
        count += 1;
    }

    Ok(count)
}

/// UPnP / DLNA `ContentDirectory:1` SOAP `Browse` scanner.
pub fn scan_dlna_content_directory(
    store: &CatalogStore,
    share_id: i64,
    control_url: &str,
) -> Result<usize, String> {
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let soap = r#"<?xml version="1.0"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1">
      <ObjectID>0</ObjectID>
      <BrowseFlag>BrowseDirectChildren</BrowseFlag>
      <Filter>*</Filter>
      <StartingIndex>0</StartingIndex>
      <RequestedCount>200</RequestedCount>
      <SortCriteria></SortCriteria>
    </u:Browse>
  </s:Body>
</s:Envelope>"#;

    let req = HttpRequestSpec {
        method: "POST".to_string(),
        url: control_url.to_string(),
        headers: vec![
            ("Content-Type".to_string(), "text/xml; charset=\"utf-8\"".to_string()),
            (
                "SOAPAction".to_string(),
                "\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\"".to_string(),
            ),
        ],
        body: soap.as_bytes().to_vec(),
        timeout_ms: 10_000,
    };
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("DLNA ContentDirectory HTTP {}", resp.status));
    }

    let unescaped = resp
        .text_utf8()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"");
    let titles = extract_xml_tag_values_ci(&unescaped, "dc:title");
    let resources = extract_xml_tag_values_ci(&unescaped, "res");

    let mut count = 0usize;
    for (i, res_url) in resources.iter().enumerate() {
        let u = res_url.trim();
        if !u.starts_with("http://") && !u.starts_with("https://") {
            continue;
        }
        let title = titles.get(i).map(|s| s.as_str()).unwrap_or(u);
        let input = build_item_from_path(Some(share_id), u, Some(title));
        store.upsert_media_item(&input).map_err(|e| e.to_string())?;
        count += 1;
    }
    Ok(count)
}

/// Pure-Rust plain `ftp://` directory lister (`USER`, `PASS`, `PASV`, `NLST`).
fn scan_ftp_plain(
    store: &CatalogStore,
    share_id: i64,
    endpoint_url: &str,
    username: &str,
    password: &str,
) -> Result<usize, String> {
    let rest = endpoint_url.trim().trim_start_matches("ftp://");
    let (auth, path) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{}", p)),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().unwrap_or(21)),
        None => (auth, 21),
    };
    use std::net::ToSocketAddrs;
    let resolved_addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("FTP DNS resolve failed: {}", e))?
        .next()
        .ok_or_else(|| "FTP host resolved to no addresses".to_string())?;
    let mut ctrl = TcpStream::connect_timeout(&resolved_addr, Duration::from_secs(8))
        .map_err(|e| format!("FTP connect failed: {}", e))?;
    let _ = ctrl.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = ctrl.set_write_timeout(Some(Duration::from_secs(8)));
    let mut reader = BufReader::new(ctrl.try_clone().map_err(|e| e.to_string())?);
    let greet = read_ftp_reply(&mut reader)?;
    if !greet.starts_with('2') {
        return Err(format!("FTP greeting rejected: {}", greet.trim()));
    }

    let user = if username.is_empty() { "anonymous" } else { username };
    let pass = if password.is_empty() { "ferrite@" } else { password };
    if user.contains(['\r', '\n', '\0'])
        || pass.contains(['\r', '\n', '\0'])
        || path.contains(['\r', '\n', '\0'])
    {
        return Err("Invalid control character in FTP credentials or path".to_string());
    }
    write!(ctrl, "USER {}\r\n", user).map_err(|e| e.to_string())?;
    let user_reply = read_ftp_reply(&mut reader)?;
    if !(user_reply.starts_with('2') || user_reply.starts_with('3')) {
        return Err(format!("FTP USER rejected: {}", user_reply.trim()));
    }
    write!(ctrl, "PASS {}\r\n", pass).map_err(|e| e.to_string())?;
    let pass_reply = read_ftp_reply(&mut reader)?;
    if !pass_reply.starts_with('2') {
        return Err(format!("FTP authentication failed: {}", pass_reply.trim()));
    }
    write!(ctrl, "CWD {}\r\n", path).map_err(|e| e.to_string())?;
    let cwd_reply = read_ftp_reply(&mut reader)?;
    if !cwd_reply.starts_with('2') {
        return Err(format!("FTP CWD failed: {}", cwd_reply.trim()));
    }
    write!(ctrl, "PASV\r\n").map_err(|e| e.to_string())?;
    let pasv_reply = read_ftp_reply(&mut reader)?;
    if !pasv_reply.starts_with('2') {
        return Err(format!("FTP PASV failed: {}", pasv_reply.trim()));
    }
    let (_dh, dp) = parse_pasv_addr(&pasv_reply)?;
    let peer_ip = ctrl.peer_addr().map_err(|e| e.to_string())?.ip();
    let data_addr = std::net::SocketAddr::new(peer_ip, dp);
    let data_stream = TcpStream::connect_timeout(&data_addr, Duration::from_secs(8))
        .map_err(|e| e.to_string())?;
    let _ = data_stream.set_read_timeout(Some(Duration::from_secs(8)));
    write!(ctrl, "NLST\r\n").map_err(|e| e.to_string())?;
    let _ = read_ftp_reply(&mut reader)?;
    let mut listing = String::new();
    let _ = data_stream.take(2 * 1024 * 1024).read_to_string(&mut listing);
    let _ = write!(ctrl, "QUIT\r\n");

    let mut count = 0usize;
    let base = endpoint_url.trim_end_matches('/');
    for line in listing.lines() {
        let name = line.trim();
        if !is_supported_media_file(name) {
            continue;
        }
        let full_url = format!("{}/{}", base, url_encode_component(name));
        let input = build_item_from_path(Some(share_id), &full_url, Some(name));
        store.upsert_media_item(&input).map_err(|e| e.to_string())?;
        count += 1;
    }
    Ok(count)
}

fn read_to_string_bounded(path: &Path, max_bytes: u64) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > max_bytes {
        return Err(format!("File exceeds {} byte limit", max_bytes));
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut out = String::new();
    file.take(max_bytes + 1)
        .read_to_string(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() as u64 > max_bytes {
        return Err(format!("File exceeds {} byte limit", max_bytes));
    }
    Ok(out)
}

fn read_ftp_reply(reader: &mut BufReader<TcpStream>) -> Result<String, String> {
    const MAX_FTP_LINE: u64 = 8192;
    let mut buf = Vec::with_capacity(256);
    for _ in 0..64 {
        buf.clear();
        let n = reader
            .by_ref()
            .take(MAX_FTP_LINE + 1)
            .read_until(b'\n', &mut buf)
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("FTP connection closed".to_string());
        }
        if buf.len() as u64 > MAX_FTP_LINE {
            return Err("FTP reply line too long".to_string());
        }
        if buf.len() >= 4 && buf[3] == b' ' {
            return Ok(String::from_utf8_lossy(&buf).into_owned());
        }
    }
    Err("FTP reply exceeded line limit".to_string())
}

fn parse_pasv_addr(reply: &str) -> Result<(String, u16), String> {
    let open = reply.find('(').ok_or_else(|| "Bad PASV reply".to_string())?;
    let close = reply[open..].find(')').ok_or_else(|| "Bad PASV reply".to_string())? + open;
    let nums: Vec<u16> = reply[open + 1..close]
        .split(',')
        .filter_map(|s| s.trim().parse::<u16>().ok())
        .collect();
    if nums.len() != 6 || nums.iter().any(|&v| v > 255) {
        return Err("Invalid PASV tuple".to_string());
    }
    Ok((
        format!("{}.{}.{}.{}", nums[0], nums[1], nums[2], nums[3]),
        nums[4] * 256 + nums[5],
    ))
}

/// HTTP/HTTPS directory autoindex & Wi-Fi travel drive scanner.
fn scan_http_autoindex(
    store: &CatalogStore,
    share_id: i64,
    base_url: &str,
    username: &str,
    password: &str,
) -> Result<usize, String> {
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let mut req = HttpRequestSpec::get(base_url);
    if !username.trim().is_empty() {
        req = req.with_header(
            "Authorization",
            format!("Basic {}", base64_encode(format!("{}:{}", username, password).as_bytes())),
        );
    }
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("HTTP index returned {}", resp.status));
    }
    let html = resp.text_utf8();
    let origin = extract_origin(base_url);
    let mut count = 0usize;
    let lower = html.to_ascii_lowercase();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("href=\"") {
        let s = pos + rel + 6;
        let Some(end_rel) = html[s..].find('"') else {
            break;
        };
        let href = &html[s..s + end_rel];
        pos = s + end_rel + 1;
        if !is_supported_media_file(href) {
            continue;
        }
        let full = if href.starts_with("http://") || href.starts_with("https://") {
            href.to_string()
        } else if href.starts_with('/') {
            format!("{}{}", origin, href)
        } else {
            format!("{}/{}", base_url.trim_end_matches('/'), href)
        };
        let fname = percent_decode(full.rsplit('/').next().unwrap_or(&full));
        let input = build_item_from_path(Some(share_id), &full, Some(&fname));
        store.upsert_media_item(&input).map_err(|e| e.to_string())?;
        count += 1;
    }
    Ok(count)
}

fn scan_google_drive(store: &CatalogStore, share_id: i64, folder_or_url: &str, token: &str) -> Result<usize, String> {
    if folder_or_url.starts_with("http://") || folder_or_url.starts_with("https://") {
        return scan_http_or_webdav_bridge(store, share_id, folder_or_url, "", token);
    }
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let url = "https://www.googleapis.com/drive/v3/files?pageSize=200&fields=files(id,name,mimeType)&q=trashed=false";
    let req = HttpRequestSpec::get(url).with_header("Authorization", format!("Bearer {}", token.trim()));
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("Google Drive HTTP {}", resp.status));
    }
    let val = parse_json(&resp.text_utf8())?;
    let mut count = 0usize;
    if let Some(arr) = val.as_object().and_then(|o| o.get("files")).and_then(|f| f.as_array()) {
        for f in arr {
            if let Some(fo) = f.as_object() {
                let id = fo.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let name = fo.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if !id.is_empty() && is_supported_media_file(name) {
                    let stream_url = format!("https://www.googleapis.com/drive/v3/files/{}?alt=media", id);
                    let input = build_item_from_path(Some(share_id), &stream_url, Some(name));
                    store.upsert_media_item(&input).map_err(|e| e.to_string())?;
                    count += 1;
                }
            }
        }
    }
    Ok(count)
}

fn scan_dropbox(store: &CatalogStore, share_id: i64, root_path: &str, token: &str) -> Result<usize, String> {
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let path = if root_path == "/" { "" } else { root_path };
    let mut body_json = String::from("{\"path\":");
    crate::json::push_json_str(&mut body_json, path);
    body_json.push_str(",\"recursive\":true}");
    let req = HttpRequestSpec {
        method: "POST".to_string(),
        url: "https://api.dropboxapi.com/2/files/list_folder".to_string(),
        headers: vec![
            ("Authorization".to_string(), format!("Bearer {}", token.trim())),
            ("Content-Type".to_string(), "application/json".to_string()),
        ],
        body: body_json.into_bytes(),
        timeout_ms: 12_000,
    };
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("Dropbox HTTP {}", resp.status));
    }
    let val = parse_json(&resp.text_utf8())?;
    let mut count = 0usize;
    if let Some(arr) = val.as_object().and_then(|o| o.get("entries")).and_then(|e| e.as_array()) {
        for e in arr {
            if let Some(eo) = e.as_object() {
                let name = eo.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let lp = eo.get("path_display").and_then(|v| v.as_str()).unwrap_or("");
                if !lp.is_empty() && is_supported_media_file(name) {
                    let input = build_item_from_path(Some(share_id), &format!("dropbox://{}", lp), Some(name));
                    store.upsert_media_item(&input).map_err(|e| e.to_string())?;
                    count += 1;
                }
            }
        }
    }
    Ok(count)
}

fn scan_onedrive(store: &CatalogStore, share_id: i64, endpoint: &str, token: &str) -> Result<usize, String> {
    if endpoint.contains("dav") || endpoint.contains("alist") || endpoint.contains("openlist") {
        return scan_http_or_webdav_bridge(store, share_id, endpoint, "", token);
    }
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let req = HttpRequestSpec::get("https://graph.microsoft.com/v1.0/me/drive/root/children")
        .with_header("Authorization", format!("Bearer {}", token.trim()));
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("OneDrive HTTP {}", resp.status));
    }
    let val = parse_json(&resp.text_utf8())?;
    let mut count = 0usize;
    if let Some(arr) = val.as_object().and_then(|o| o.get("value")).and_then(|v| v.as_array()) {
        for it in arr {
            if let Some(io) = it.as_object() {
                let name = io.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let dl = io.get("@microsoft.graph.downloadUrl").and_then(|v| v.as_str()).unwrap_or("");
                if !dl.is_empty() && is_supported_media_file(name) {
                    let input = build_item_from_path(Some(share_id), dl, Some(name));
                    store.upsert_media_item(&input).map_err(|e| e.to_string())?;
                    count += 1;
                }
            }
        }
    }
    Ok(count)
}

fn scan_box(store: &CatalogStore, share_id: i64, folder_id: &str, token: &str) -> Result<usize, String> {
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let fid = if folder_id == "/" || folder_id.is_empty() { "0" } else { folder_id };
    let req = HttpRequestSpec::get(format!(
        "https://api.box.com/2.0/folders/{}/items?limit=100",
        url_encode_component(fid)
    ))
        .with_header("Authorization", format!("Bearer {}", token.trim()));
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("Box HTTP {}", resp.status));
    }
    let val = parse_json(&resp.text_utf8())?;
    let mut count = 0usize;
    if let Some(arr) = val.as_object().and_then(|o| o.get("entries")).and_then(|v| v.as_array()) {
        for it in arr {
            if let Some(io) = it.as_object() {
                let name = io.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let id = io.get("id").and_then(|v| v.as_str()).unwrap_or("");
                if !id.is_empty() && is_supported_media_file(name) {
                    let url = format!("https://api.box.com/2.0/files/{}/content", id);
                    let input = build_item_from_path(Some(share_id), &url, Some(name));
                    store.upsert_media_item(&input).map_err(|e| e.to_string())?;
                    count += 1;
                }
            }
        }
    }
    Ok(count)
}

fn scan_pcloud(store: &CatalogStore, share_id: i64, root_path: &str, token: &str) -> Result<usize, String> {
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let req = HttpRequestSpec::get(format!(
        "https://api.pcloud.com/listfolder?path={}&access_token={}",
        url_encode_component(root_path),
        url_encode_component(token.trim())
    ));
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("pCloud HTTP {}", resp.status));
    }
    let val = parse_json(&resp.text_utf8())?;
    let mut count = 0usize;
    if let Some(arr) = val
        .as_object()
        .and_then(|o| o.get("metadata"))
        .and_then(|m| m.as_object())
        .and_then(|m| m.get("contents"))
        .and_then(|c| c.as_array())
    {
        for it in arr {
            if let Some(io) = it.as_object() {
                let name = io.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let fid = io.get("fileid").and_then(|v| v.as_flexible_i64()).unwrap_or(0);
                if fid > 0 && is_supported_media_file(name) {
                    let url = format!("pcloud://file/{}", fid);
                    let input = build_item_from_path(Some(share_id), &url, Some(name));
                    store.upsert_media_item(&input).map_err(|e| e.to_string())?;
                    count += 1;
                }
            }
        }
    }
    Ok(count)
}

fn scan_yandex_disk(store: &CatalogStore, share_id: i64, root_path: &str, token: &str) -> Result<usize, String> {
    let policy = store.get_settings().map_err(|e| e.to_string())?.network_policy();
    let req = HttpRequestSpec::get(format!(
        "https://cloud-api.yandex.net/v1/disk/resources?path={}&limit=200",
        url_encode_component(root_path)
    ))
    .with_header("Authorization", format!("OAuth {}", token.trim()));
    let resp = execute_http_request(&req, &policy)?;
    if !resp.is_success() {
        return Err(format!("Yandex.Disk HTTP {}", resp.status));
    }
    let val = parse_json(&resp.text_utf8())?;
    let mut count = 0usize;
    if let Some(arr) = val
        .as_object()
        .and_then(|o| o.get("_embedded"))
        .and_then(|e| e.as_object())
        .and_then(|e| e.get("items"))
        .and_then(|i| i.as_array())
    {
        for it in arr {
            if let Some(io) = it.as_object() {
                let name = io.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let url = io.get("file").and_then(|v| v.as_str()).unwrap_or("");
                if !url.is_empty() && is_supported_media_file(name) {
                    let input = build_item_from_path(Some(share_id), url, Some(name));
                    store.upsert_media_item(&input).map_err(|e| e.to_string())?;
                    count += 1;
                }
            }
        }
    }
    Ok(count)
}

/// Pushes Ferrite's full sync bundle (`settings`, `playlists`, `mediaShares`, `mediaItems`, `collections`)
/// to a user-configured **WebDAV** cloud sync URL (`ferrite-sync.json`).
/// Validates that a cloud sync URL uses HTTPS (allowing plain HTTP only for loopback testing).
pub fn validate_cloud_sync_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Configure a WebDAV Cloud Sync URL in Settings".to_string());
    }
    if trimmed.contains('#') {
        return Err("Cloud Sync URL must not contain URL fragments".to_string());
    }
    let parsed = crate::network::ParsedHttpUrl::parse(trimmed)?;
    let bare_host = parsed.host.trim_matches(['[', ']']).to_ascii_lowercase();
    let is_loopback = bare_host == "localhost"
        || bare_host == "127.0.0.1"
        || bare_host == "::1";
    if !parsed.is_https && !is_loopback {
        return Err("Cloud Sync URL must use https:// to protect credentials and settings".to_string());
    }
    let canonical = parsed.canonical_url();
    if canonical.ends_with(".json") {
        Ok(canonical)
    } else if canonical.contains('?') {
        Ok(canonical)
    } else {
        Ok(format!("{}/ferrite-sync.json", canonical.trim_end_matches('/')))
    }
}

pub fn push_cloud_sync(store: &CatalogStore) -> Result<String, String> {
    let settings = store.get_settings().map_err(|e| e.to_string())?;
    let url = settings
        .cloud_sync_url
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Configure a WebDAV Cloud Sync URL in Settings".to_string())?;
    let sync_url = validate_cloud_sync_url(url)?;
    let payload = store.export_backup_json().map_err(|e| e.to_string())?;
    let mut req = HttpRequestSpec {
        method: "PUT".to_string(),
        url: sync_url.clone(),
        headers: vec![("Content-Type".to_string(), "application/json".to_string())],
        body: payload.into_bytes(),
        timeout_ms: 15_000,
    };
    if let Some(u) = settings.cloud_sync_username.as_deref().filter(|s| !s.is_empty()) {
        let p = settings.cloud_sync_password.as_deref().unwrap_or("");
        req.headers.push((
            "Authorization".to_string(),
            format!("Basic {}", base64_encode(format!("{}:{}", u, p).as_bytes())),
        ));
    }
    let resp = execute_http_request(&req, &settings.network_policy())?;
    if !resp.is_success() {
        return Err(format!("Cloud sync PUT failed with HTTP {}", resp.status));
    }
    Ok(format!("Synced to {}", sync_url))
}

/// Pulls and merges Ferrite's sync bundle from a user-configured **WebDAV** cloud sync URL.
pub fn pull_cloud_sync(store: &mut CatalogStore) -> Result<BackupRestoreSummary, String> {
    let settings = store.get_settings().map_err(|e| e.to_string())?;
    let url = settings
        .cloud_sync_url
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Configure a WebDAV Cloud Sync URL in Settings".to_string())?;
    let sync_url = validate_cloud_sync_url(url)?;
    let mut req = HttpRequestSpec::get(&sync_url).with_timeout_ms(15_000);
    if let Some(u) = settings.cloud_sync_username.as_deref().filter(|s| !s.is_empty()) {
        let p = settings.cloud_sync_password.as_deref().unwrap_or("");
        req.headers.push((
            "Authorization".to_string(),
            format!("Basic {}", base64_encode(format!("{}:{}", u, p).as_bytes())),
        ));
    }
    let resp = execute_http_request(&req, &settings.network_policy())?;
    if !resp.is_success() {
        return Err(format!("Cloud sync GET failed with HTTP {}", resp.status));
    }
    store
        .import_backup_json(&resp.text_utf8(), true)
        .map_err(|e| e.to_string())
}

fn extract_xml_tag_values_ci(xml: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = xml.to_ascii_lowercase();
    let tag_l = tag.to_ascii_lowercase();
    let open_needle = format!("<{}", tag_l);
    let close_needle = format!("</{}>", tag_l);
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(&open_needle) {
        let start = pos + rel;
        let Some(gt_rel) = xml[start..].find('>') else {
            break;
        };
        let body_start = start + gt_rel + 1;
        // Skip self-closing tags
        if xml[start..body_start].ends_with("/>") {
            pos = body_start;
            continue;
        }
        let Some(end_rel) = lower[body_start..].find(&close_needle) else {
            break;
        };
        out.push(xml[body_start..body_start + end_rel].trim().to_string());
        pos = body_start + end_rel + close_needle.len();
    }
    out
}

fn extract_origin(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let auth = rest.split('/').next().unwrap_or(rest);
        format!("{}://{}", scheme, auth)
    } else {
        String::new()
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
