// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! C-ABI entry points for Ferrite v0.3 Universal Media Player features:
//! 2D TV Guide grid, Backup & Restore, Cloud Sync, Media Shares/Servers/Cloud VFS,
//! Media Library & Collections (Shuffle/Loop), Metadata/Trailers, OpenSubtitles,
//! IntroDB Skip Intros & Credits, Trakt Scrobbling, Parental PIN, Send-to-TV Server,
//! IINA-style Plugins, and runtime `libmpv` detection.

use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;

use ferrite_core::json::{parse_json, push_json_str};
use ferrite_core::{
    discover_ferrite_peers, download_opensubtitles_content, enrich_media_item,
    parse_plugin_manifest, pull_cloud_sync, push_cloud_sync, push_payload_to_tv,
    resolve_skip_segments, scan_share_into_store, search_opensubtitles, trakt_scrobble,
    trigger_plugin_action, SendToTvServer,
};
use ferrite_media::MpvRuntimeEngine;

use crate::FerriteStoreHandle;

pub struct FerriteSendToTvHandle {
    pub server: SendToTvServer,
}

fn cstr<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(p).to_str().ok() }
}

fn into_c(s: String) -> *mut c_char {
    CString::new(s)
        .unwrap_or_else(|_| CString::new("{\"error\":\"interior_nul\"}").unwrap())
        .into_raw()
}

fn err_c(msg: &str) -> *mut c_char {
    let mut out = String::from("{\"error\":");
    push_json_str(&mut out, msg);
    out.push('}');
    into_c(out)
}

// ---------------------------------------------------------------------------
// 2D TV Guide Grid
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn ferrite_store_tv_guide_grid_json(
    store: *mut FerriteStoreHandle,
    playlist_id: i64,
    group_name: *const c_char,
    from_ts: i64,
    to_ts: i64,
    now_ts: i64,
    max_channels: usize,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        let pid = if playlist_id > 0 { Some(playlist_id) } else { None };
        let grp = cstr(group_name).filter(|s| !s.is_empty());
        match guard.list_tv_guide_grid(pid, grp, from_ts, to_ts, now_ts, max_channels) {
            Ok(rows) => {
                let mut out = String::from("[");
                for (i, r) in rows.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    r.to_json(&mut out);
                }
                out.push(']');
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_tv_guide_grid"))
}

// ---------------------------------------------------------------------------
// Backup & Restore + Cloud Sync
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn ferrite_store_export_backup_json(
    store: *mut FerriteStoreHandle,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        match guard.export_backup_json() {
            Ok(json) => into_c(json),
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_export_backup"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_store_import_backup_json(
    store: *mut FerriteStoreHandle,
    raw_json: *const c_char,
    merge: bool,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = cstr(raw_json) else {
            return err_c("empty_backup_json");
        };
        let Ok(mut guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        match guard.import_backup_json(raw, merge) {
            Ok(sum) => {
                let mut out = String::new();
                sum.to_json(&mut out);
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_import_backup"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_cloud_sync_push_json(
    store: *mut FerriteStoreHandle,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        match push_cloud_sync(&guard) {
            Ok(msg) => {
                let mut out = String::from("{\"ok\":true,\"message\":");
                push_json_str(&mut out, &msg);
                out.push('}');
                into_c(out)
            }
            Err(e) => err_c(&e),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_cloud_sync_push"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_cloud_sync_pull_json(
    store: *mut FerriteStoreHandle,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(mut guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        match pull_cloud_sync(&mut guard) {
            Ok(sum) => {
                let mut out = String::new();
                sum.to_json(&mut out);
                into_c(out)
            }
            Err(e) => err_c(&e),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_cloud_sync_pull"))
}

// ---------------------------------------------------------------------------
// Media Shares, VFS Scanning & Media Library
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn ferrite_library_upsert_share_json(
    store: *mut FerriteStoreHandle,
    share_json: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = cstr(share_json) else {
            return err_c("invalid_share_json");
        };
        let Ok(val) = parse_json(raw) else {
            return err_c("malformed_share_json");
        };
        let Some(obj) = val.as_object() else {
            return err_c("expected_object");
        };
        let id = obj.get("id").and_then(|v| v.as_flexible_i64()).filter(|&x| x > 0);
        let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("Media Share");
        let protocol = obj.get("protocol").and_then(|v| v.as_str()).unwrap_or("webdav");
        let endpoint = obj
            .get("endpointUrl")
            .or_else(|| obj.get("endpoint_url"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let username = obj.get("username").and_then(|v| v.as_str());
        let secret = obj
            .get("secretToken")
            .or_else(|| obj.get("secret_token"))
            .or_else(|| obj.get("password"))
            .and_then(|v| v.as_str());
        let root_path = obj
            .get("rootPath")
            .or_else(|| obj.get("root_path"))
            .and_then(|v| v.as_str());
        let is_locked = obj
            .get("isLocked")
            .or_else(|| obj.get("is_locked"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let Ok(guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        match guard.upsert_media_share(id, name, protocol, endpoint, username, secret, root_path, is_locked) {
            Ok(rec) => {
                let mut out = String::new();
                rec.to_json(&mut out);
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_upsert_share"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_list_shares_json(
    store: *mut FerriteStoreHandle,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        match guard.list_media_shares() {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, s) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    s.to_json(&mut out);
                }
                out.push(']');
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_list_shares"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_delete_share(
    store: *mut FerriteStoreHandle,
    share_id: i64,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return -2;
        };
        if guard.delete_media_share(share_id).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_scan_share_json(
    store: *mut FerriteStoreHandle,
    share_id: i64,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        match scan_share_into_store(&guard, share_id) {
            Ok(sum) => {
                let mut out = String::new();
                sum.to_json(&mut out);
                into_c(out)
            }
            Err(e) => err_c(&e),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_scan_share"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_import_local_path_json(
    store: *mut FerriteStoreHandle,
    path_or_url: *const c_char,
    title_hint: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(p) = cstr(path_or_url).filter(|s| !s.trim().is_empty()) else {
            return err_c("empty_path");
        };
        let hint = cstr(title_hint).filter(|s| !s.trim().is_empty());
        let Ok(guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        match guard.import_local_media_path(p, hint) {
            Ok(item) => {
                let mut out = String::new();
                item.to_json(&mut out);
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_import_local_path"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_list_items_json(
    store: *mut FerriteStoreHandle,
    media_kind: *const c_char,
    share_id: i64,
    continue_watching: bool,
    favorites_only: bool,
    limit: usize,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        let kind = cstr(media_kind).filter(|s| !s.is_empty());
        let sid = if share_id > 0 { Some(share_id) } else { None };
        match guard.list_media_items(kind, sid, continue_watching, favorites_only, limit.max(1)) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, m) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    m.to_json(&mut out);
                }
                out.push(']');
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_list_items"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_search_items_json(
    store: *mut FerriteStoreHandle,
    query: *const c_char,
    limit: usize,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let q = cstr(query).unwrap_or("");
        let Ok(guard) = (*store).store.lock() else {
            return err_c("store_poisoned");
        };
        match guard.search_media_items(q, limit.max(1)) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, m) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    m.to_json(&mut out);
                }
                out.push(']');
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_search_items"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_update_progress(
    store: *mut FerriteStoreHandle,
    item_id: i64,
    position_ms: i64,
    duration_ms: i64,
    mark_watched: i32, // -1 = auto, 0 = false, 1 = true
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else {
            return -2;
        };
        let mw = match mark_watched {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        if guard.update_media_playback_progress(item_id, position_ms, duration_ms, mw).is_ok() {
            let watched = mw.unwrap_or(duration_ms > 0 && (position_ms as f64 / duration_ms as f64) >= 0.9);
            ferrite_core::sync_progress_to_media_server(&guard, item_id, position_ms, watched);
            0
        } else {
            -1
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_set_favorite(
    store: *mut FerriteStoreHandle,
    item_id: i64,
    is_favorite: bool,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return -2; };
        if guard.set_media_favorite(item_id, is_favorite).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_set_rating(
    store: *mut FerriteStoreHandle,
    item_id: i64,
    rating: i32,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return -2; };
        if guard.set_media_rating(item_id, rating).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_delete_item(
    store: *mut FerriteStoreHandle,
    item_id: i64,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return -2; };
        match guard.delete_media_item(item_id) {
            Ok(true) => 0,
            Ok(false) => -1,
            Err(_) => -2,
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_clear_items(
    store: *mut FerriteStoreHandle,
    share_id: i64,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return -2; };
        let sid = if share_id > 0 { Some(share_id) } else { None };
        match guard.clear_media_items(sid) {
            Ok(count) => count.min(i32::MAX as usize) as i32,
            Err(_) => -2,
        }
    }))
    .unwrap_or(-2)
}

// ---------------------------------------------------------------------------
// Collections & Playlists (Shuffle / Loop)
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn ferrite_collections_list_json(
    store: *mut FerriteStoreHandle,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match guard.list_collections() {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, c) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    c.to_json(&mut out);
                }
                out.push(']');
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_collections_list"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_collections_upsert_json(
    store: *mut FerriteStoreHandle,
    collection_json: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = cstr(collection_json) else { return err_c("invalid_json"); };
        let Ok(val) = parse_json(raw) else { return err_c("malformed_json"); };
        let Some(obj) = val.as_object() else { return err_c("expected_object"); };
        let id = obj.get("id").and_then(|v| v.as_flexible_i64()).filter(|&x| x > 0);
        let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("Playlist");
        let kind = obj.get("kind").and_then(|v| v.as_str()).unwrap_or("playlist");
        let desc = obj.get("description").and_then(|v| v.as_str());
        let shuf = obj.get("shuffleEnabled").and_then(|v| v.as_bool()).unwrap_or(false);
        let lm = obj.get("loopMode").and_then(|v| v.as_str()).unwrap_or("off");
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match guard.upsert_collection(id, name, kind, desc, shuf, lm) {
            Ok(col) => {
                let mut out = String::new();
                col.to_json(&mut out);
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_collections_upsert"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_collections_add_item(
    store: *mut FerriteStoreHandle,
    collection_id: i64,
    item_kind: *const c_char,
    target_id: i64,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let kind = cstr(item_kind).unwrap_or("media");
        let Ok(guard) = (*store).store.lock() else { return -2; };
        if guard.add_collection_item(collection_id, kind, target_id).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_collections_remove_item(
    store: *mut FerriteStoreHandle,
    collection_id: i64,
    item_kind: *const c_char,
    target_id: i64,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let kind = cstr(item_kind).unwrap_or("media");
        let Ok(guard) = (*store).store.lock() else { return -2; };
        match guard.remove_collection_item(collection_id, kind, target_id) {
            Ok(true) => 0,
            Ok(false) => -1,
            Err(_) => -2,
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_collections_list_items_json(
    store: *mut FerriteStoreHandle,
    collection_id: i64,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match guard.list_collection_items_json(collection_id) {
            Ok(j) => into_c(j),
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_collections_items"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_collections_delete(
    store: *mut FerriteStoreHandle,
    collection_id: i64,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return -2; };
        if guard.delete_collection(collection_id).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

// ---------------------------------------------------------------------------
// Enrichment (Metadata/Trailers), OpenSubtitles, IntroDB Skip & Trakt
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn ferrite_library_enrich_item_json(
    store: *mut FerriteStoreHandle,
    item_id: i64,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match enrich_media_item(&guard, item_id) {
            Ok(j) => into_c(j),
            Err(e) => err_c(&e),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_enrich_item"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_subtitles_search_opensubtitles_json(
    store: *mut FerriteStoreHandle,
    query: *const c_char,
    imdb_id: *const c_char,
    language: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let q = cstr(query).unwrap_or("");
        let imdb = cstr(imdb_id).filter(|s| !s.is_empty());
        let lang = cstr(language).unwrap_or("en");
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match search_opensubtitles(&guard, q, imdb, lang) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, c) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    c.to_json(&mut out);
                }
                out.push(']');
                into_c(out)
            }
            Err(e) => err_c(&e),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_opensubtitles_search"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_subtitles_download_opensubtitles_text(
    store: *mut FerriteStoreHandle,
    id_or_url: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let target = cstr(id_or_url)?;
        let guard = (*store).store.lock().ok()?;
        download_opensubtitles_content(&guard, target).ok().map(into_c)
    }))
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_library_resolve_skip_segments_json(
    store: *mut FerriteStoreHandle,
    item_id: i64,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match resolve_skip_segments(&guard, item_id) {
            Ok(seg) => {
                let mut out = String::new();
                seg.to_json(&mut out);
                into_c(out)
            }
            Err(e) => err_c(&e),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_skip_segments"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_trakt_scrobble_json(
    store: *mut FerriteStoreHandle,
    item_id: i64,
    action: *const c_char,
    progress_pct: f32,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let act = cstr(action).unwrap_or("start");
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match trakt_scrobble(&guard, item_id, act, progress_pct) {
            Ok(j) => into_c(j),
            Err(e) => err_c(&e),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_trakt_scrobble"))
}

// ---------------------------------------------------------------------------
// Parental Controls PIN
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn ferrite_parental_set_pin(
    store: *mut FerriteStoreHandle,
    pin: *const c_char,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let p = cstr(pin).unwrap_or("");
        let Ok(guard) = (*store).store.lock() else { return -2; };
        if guard.set_parental_pin(p).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_parental_verify_pin(
    store: *mut FerriteStoreHandle,
    pin: *const c_char,
) -> bool {
    if store.is_null() {
        return false;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let p = cstr(pin).unwrap_or("");
        let Ok(guard) = (*store).store.lock() else { return false; };
        guard.verify_parental_pin(p).unwrap_or(false)
    }))
    .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Send to TV & Drag-and-Drop Web Transfer Server
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn ferrite_send_to_tv_start(
    store: *mut FerriteStoreHandle,
    port: u16,
    inbox_dir: *const c_char,
    device_name: *const c_char,
) -> *mut FerriteSendToTvHandle {
    if store.is_null() {
        return ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let shared = Arc::clone(&(*store).store);
        let dir = cstr(inbox_dir)
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("ferrite_inbox"));
        let dname = cstr(device_name).unwrap_or("Ferrite").to_string();
        let server = SendToTvServer::start(shared, port, dir, dname).ok()?;
        Some(Box::into_raw(Box::new(FerriteSendToTvHandle { server })))
    }))
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_send_to_tv_stop(handle: *mut FerriteSendToTvHandle) {
    if !handle.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let mut boxed = Box::from_raw(handle);
            boxed.server.stop();
        }));
    }
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_send_to_tv_port(handle: *const FerriteSendToTvHandle) -> u16 {
    if handle.is_null() { return 0; }
    catch_unwind(AssertUnwindSafe(|| (*handle).server.port())).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_send_to_tv_poll_commands_json(
    handle: *mut FerriteSendToTvHandle,
) -> *mut c_char {
    if handle.is_null() {
        return into_c("[]".to_string());
    }
    catch_unwind(AssertUnwindSafe(|| {
        let cmds = (*handle).server.poll_commands();
        let mut out = String::from("[");
        for (i, c) in cmds.iter().enumerate() {
            if i > 0 { out.push(','); }
            c.to_json(&mut out);
        }
        out.push(']');
        into_c(out)
    }))
    .unwrap_or_else(|_| into_c("[]".to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_send_to_tv_discover_peers_json(
    timeout_ms: u32,
) -> *mut c_char {
    catch_unwind(|| {
        let peers = discover_ferrite_peers(timeout_ms);
        let mut out = String::from("[");
        for (i, p) in peers.iter().enumerate() {
            if i > 0 { out.push(','); }
            p.to_json(&mut out);
        }
        out.push(']');
        into_c(out)
    })
    .unwrap_or_else(|_| into_c("[]".to_string()))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_send_to_tv_push_json(
    store: *mut FerriteStoreHandle,
    target_endpoint: *const c_char,
    payload_json: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(ep) = cstr(target_endpoint) else { return err_c("missing_endpoint"); };
        let Some(body) = cstr(payload_json) else { return err_c("missing_payload"); };
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match push_payload_to_tv(&guard, ep, body) {
            Ok(j) => into_c(j),
            Err(e) => err_c(&e),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_send_to_tv_push"))
}

// ---------------------------------------------------------------------------
// IINA-Style Plugins & Optional Runtime `libmpv` Availability
// ---------------------------------------------------------------------------
#[no_mangle]
pub unsafe extern "C" fn ferrite_plugins_list_json(
    store: *mut FerriteStoreHandle,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match guard.list_plugins() {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, p) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    p.to_json(&mut out);
                }
                out.push(']');
                into_c(out)
            }
            Err(e) => err_c(&e.to_string()),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_plugins_list"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_plugins_install_json(
    store: *mut FerriteStoreHandle,
    manifest_json: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = cstr(manifest_json) else { return err_c("empty_manifest"); };
        let rec = match parse_plugin_manifest(raw, false) {
            Ok(r) => r,
            Err(e) => return err_c(&e),
        };
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        if let Err(e) = guard.upsert_plugin(&rec, raw) {
            return err_c(&e.to_string());
        }
        let mut out = String::new();
        rec.to_json(&mut out);
        into_c(out)
    }))
    .unwrap_or_else(|_| err_c("panic_in_plugins_install"))
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_plugins_set_enabled(
    store: *mut FerriteStoreHandle,
    identifier: *const c_char,
    enabled: bool,
) -> i32 {
    if store.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(id) = cstr(identifier) else { return -1; };
        let Ok(guard) = (*store).store.lock() else { return -2; };
        if guard.set_plugin_enabled(id, enabled).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn ferrite_plugins_trigger_json(
    store: *mut FerriteStoreHandle,
    identifier: *const c_char,
    action_id: *const c_char,
    payload_json: *const c_char,
) -> *mut c_char {
    if store.is_null() {
        return err_c("null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(id) = cstr(identifier) else { return err_c("missing_identifier"); };
        let act = cstr(action_id).unwrap_or("");
        let payload = cstr(payload_json).unwrap_or("{}");
        let Ok(guard) = (*store).store.lock() else { return err_c("store_poisoned"); };
        match trigger_plugin_action(&guard, id, act, payload) {
            Ok(eff) => {
                let mut out = String::new();
                eff.to_json(&mut out);
                into_c(out)
            }
            Err(e) => err_c(&e),
        }
    }))
    .unwrap_or_else(|_| err_c("panic_in_plugins_trigger"))
}

#[no_mangle]
pub extern "C" fn ferrite_mpv_is_available() -> bool {
    catch_unwind(MpvRuntimeEngine::is_library_available).unwrap_or(false)
}

#[no_mangle]
pub extern "C" fn ferrite_engine_capabilities_json() -> *mut c_char {
    catch_unwind(|| into_c(ferrite_media::engine_capabilities_json()))
        .unwrap_or_else(|_| err_c("panic_in_engine_capabilities"))
}
