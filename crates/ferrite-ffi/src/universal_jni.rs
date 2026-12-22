// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Android JNI entry points (`io.ngjames.ferrite.NativeBridge`) for Ferrite v0.3
//! Universal Media Player features: 2D TV Guide grid, Backup/Restore, Cloud Sync,
//! Media Shares & VFS/Plex/Jellyfin/Emby/Cloud, Library & Collections, Metadata/Trailers,
//! OpenSubtitles, IntroDB Skip, Trakt, Parental PIN, Send-to-TV, and IINA-style Plugins.

use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};

use ferrite_core::json::{parse_json, push_json_str};
use ferrite_core::{
    discover_ferrite_peers, download_opensubtitles_content, enrich_media_item,
    parse_plugin_manifest, pull_cloud_sync, push_cloud_sync, push_payload_to_tv,
    resolve_skip_segments, scan_share_into_store, search_opensubtitles, trakt_scrobble,
    trigger_plugin_action,
};

use crate::jni_bridge::JniStoreBox;

type JNIEnv = *mut *const *const c_void;
type JClass = *mut c_void;
type JString = *mut c_void;
type JLong = i64;
type JInt = i32;
type JFloat = f32;
type JBoolean = u8;

type FnGetStringLength = unsafe extern "C" fn(JNIEnv, JString) -> JInt;
type FnGetStringChars = unsafe extern "C" fn(JNIEnv, JString, *mut JBoolean) -> *const u16;
type FnReleaseStringChars = unsafe extern "C" fn(JNIEnv, JString, *const u16);
type FnNewString = unsafe extern "C" fn(JNIEnv, *const u16, JInt) -> JString;

const IDX_NEW_STRING: usize = 163;
const IDX_GET_STRING_LENGTH: usize = 164;
const IDX_GET_STRING_CHARS: usize = 165;
const IDX_RELEASE_STRING_CHARS: usize = 166;

unsafe fn jni_get_str(env: JNIEnv, jstr: JString) -> Option<String> {
    if env.is_null() || jstr.is_null() {
        return None;
    }
    let table = *env;
    let len_fn: FnGetStringLength = std::mem::transmute(*table.add(IDX_GET_STRING_LENGTH));
    let get_fn: FnGetStringChars = std::mem::transmute(*table.add(IDX_GET_STRING_CHARS));
    let rel_fn: FnReleaseStringChars = std::mem::transmute(*table.add(IDX_RELEASE_STRING_CHARS));
    let len = len_fn(env, jstr);
    if len <= 0 {
        return Some(String::new());
    }
    let ptr = get_fn(env, jstr, std::ptr::null_mut());
    if ptr.is_null() {
        return None;
    }
    struct StringCharsGuard {
        env: JNIEnv,
        jstr: JString,
        ptr: *const u16,
        rel_fn: FnReleaseStringChars,
    }
    impl Drop for StringCharsGuard {
        fn drop(&mut self) {
            unsafe { (self.rel_fn)(self.env, self.jstr, self.ptr) };
        }
    }
    let _guard = StringCharsGuard { env, jstr, ptr, rel_fn };
    let units = std::slice::from_raw_parts(ptr, len as usize);
    Some(String::from_utf16_lossy(units))
}

unsafe fn jni_new_str(env: JNIEnv, s: &str) -> JString {
    if env.is_null() {
        return std::ptr::null_mut();
    }
    let table = *env;
    let new_fn: FnNewString = std::mem::transmute(*table.add(IDX_NEW_STRING));
    let utf16: Vec<u16> = s.encode_utf16().collect();
    let Ok(jsize) = JInt::try_from(utf16.len()) else {
        return std::ptr::null_mut();
    };
    let ptr = if utf16.is_empty() {
        [].as_ptr()
    } else {
        utf16.as_ptr()
    };
    new_fn(env, ptr, jsize)
}

unsafe fn jni_err(env: JNIEnv, msg: &str) -> JString {
    let mut out = String::from("{\"error\":");
    push_json_str(&mut out, msg);
    out.push('}');
    jni_new_str(env, &out)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreTvGuideGridJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    playlist_id: JLong,
    group_name: JString,
    from_ts: JLong,
    to_ts: JLong,
    now_ts: JLong,
    max_channels: JInt,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        let pid = if playlist_id > 0 { Some(playlist_id) } else { None };
        let grp = jni_get_str(env, group_name).filter(|s| !s.is_empty());
        match store.list_tv_guide_grid(pid, grp.as_deref(), from_ts, to_ts, now_ts, max_channels.max(1) as usize) {
            Ok(rows) => {
                let mut out = String::from("[");
                for (i, r) in rows.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    r.to_json(&mut out);
                }
                out.push(']');
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_tv_guide_grid"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreExportBackupJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.export_backup_json() {
            Ok(j) => jni_new_str(env, &j),
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_export_backup"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreImportBackupJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    raw_json: JString,
    merge: JBoolean,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = jni_get_str(env, raw_json) else { return jni_err(env, "empty_backup"); };
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(mut store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.import_backup_json(&raw, merge != 0) {
            Ok(sum) => {
                let mut out = String::new();
                sum.to_json(&mut out);
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_import_backup"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCloudSyncPushJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match push_cloud_sync(&store) {
            Ok(msg) => {
                let mut out = String::from("{\"ok\":true,\"message\":");
                push_json_str(&mut out, &msg);
                out.push('}');
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_cloud_push"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCloudSyncPullJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(mut store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match pull_cloud_sync(&mut store) {
            Ok(sum) => {
                let mut out = String::new();
                sum.to_json(&mut out);
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_cloud_pull"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryUpsertShareJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    share_json: JString,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = jni_get_str(env, share_json) else { return jni_err(env, "empty_share"); };
        let Ok(val) = parse_json(&raw) else { return jni_err(env, "bad_json"); };
        let Some(obj) = val.as_object() else { return jni_err(env, "expected_object"); };
        let id = obj.get("id").and_then(|v| v.as_flexible_i64()).filter(|&x| x > 0);
        let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("Share");
        let protocol = obj.get("protocol").and_then(|v| v.as_str()).unwrap_or("webdav");
        let ep = obj.get("endpointUrl").and_then(|v| v.as_str()).unwrap_or("");
        let user = obj.get("username").and_then(|v| v.as_str());
        let token = obj.get("secretToken").or_else(|| obj.get("password")).and_then(|v| v.as_str());
        let root = obj.get("rootPath").and_then(|v| v.as_str());
        let locked = obj.get("isLocked").and_then(|v| v.as_bool()).unwrap_or(false);
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.upsert_media_share(id, name, protocol, ep, user, token, root, locked) {
            Ok(s) => {
                let mut out = String::new();
                s.to_json(&mut out);
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_upsert_share"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryListSharesJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.list_media_shares() {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, s) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    s.to_json(&mut out);
                }
                out.push(']');
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_list_shares"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryDeleteShare(
    _env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    share_id: JLong,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        if store.delete_media_share(share_id).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryScanShareJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    share_id: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match scan_share_into_store(&store, share_id) {
            Ok(sum) => {
                let mut out = String::new();
                sum.to_json(&mut out);
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_scan_share"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryImportLocalPathJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    path_or_url: JString,
    title_hint: JString,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(p) = jni_get_str(env, path_or_url).filter(|s| !s.trim().is_empty()) else {
            return jni_err(env, "empty_path");
        };
        let hint = jni_get_str(env, title_hint).filter(|s| !s.trim().is_empty());
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.import_local_media_path(&p, hint.as_deref()) {
            Ok(item) => {
                let mut out = String::new();
                item.to_json(&mut out);
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_import_local"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryListItemsJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    media_kind: JString,
    share_id: JLong,
    continue_watching: JBoolean,
    favorites_only: JBoolean,
    limit: JInt,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        let kind = jni_get_str(env, media_kind).filter(|s| !s.is_empty());
        let sid = if share_id > 0 { Some(share_id) } else { None };
        match store.list_media_items(kind.as_deref(), sid, continue_watching != 0, favorites_only != 0, limit.max(1) as usize) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, m) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    m.to_json(&mut out);
                }
                out.push(']');
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_list_items"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryUpdateProgress(
    _env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    item_id: JLong,
    position_ms: JLong,
    duration_ms: JLong,
    mark_watched: JInt,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        let mw = match mark_watched { 0 => Some(false), 1 => Some(true), _ => None };
        if store.update_media_playback_progress(item_id, position_ms, duration_ms, mw).is_ok() {
            let watched = mw.unwrap_or(duration_ms > 0 && (position_ms as f64 / duration_ms as f64) >= 0.9);
            ferrite_core::sync_progress_to_media_server(&store, item_id, position_ms, watched);
            0
        } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibrarySearchItemsJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    query: JString,
    limit: JInt,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let q = jni_get_str(env, query).unwrap_or_default();
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.search_media_items(&q, limit.max(1) as usize) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, m) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    m.to_json(&mut out);
                }
                out.push(']');
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_search_items"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibrarySetFavorite(
    _env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    item_id: JLong,
    is_favorite: JBoolean,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        if store.set_media_favorite(item_id, is_favorite != 0).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryDeleteItem(
    _env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    item_id: JLong,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        match store.delete_media_item(item_id) {
            Ok(true) => 0,
            Ok(false) => -1,
            Err(_) => -2,
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryClearItems(
    _env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    share_id: JLong,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        let sid = if share_id > 0 { Some(share_id) } else { None };
        match store.clear_media_items(sid) {
            Ok(c) => c.min(JInt::MAX as usize) as JInt,
            Err(_) => -2,
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryEnrichItemJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    item_id: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match enrich_media_item(&store, item_id) {
            Ok(j) => jni_new_str(env, &j),
            Err(e) => jni_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_enrich"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSubtitlesSearchOpenSubtitlesJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    query: JString,
    imdb_id: JString,
    language: JString,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let q = jni_get_str(env, query).unwrap_or_default();
        let imdb = jni_get_str(env, imdb_id).filter(|s| !s.is_empty());
        let lang = jni_get_str(env, language).unwrap_or_else(|| "en".to_string());
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match search_opensubtitles(&store, &q, imdb.as_deref(), &lang) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, c) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    c.to_json(&mut out);
                }
                out.push(']');
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_opensubtitles_search"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSubtitlesDownloadOpenSubtitlesText(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    id_or_url: JString,
) -> JString {
    if store_handle == 0 { return std::ptr::null_mut(); }
    catch_unwind(AssertUnwindSafe(|| {
        let target = jni_get_str(env, id_or_url)?;
        let boxed = &*(store_handle as *const JniStoreBox);
        let store = boxed.store.lock().ok()?;
        let text = download_opensubtitles_content(&store, &target).ok()?;
        Some(jni_new_str(env, &text))
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeLibraryResolveSkipSegmentsJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    item_id: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match resolve_skip_segments(&store, item_id) {
            Ok(seg) => {
                let mut out = String::new();
                seg.to_json(&mut out);
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_skip_segments"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeTraktScrobbleJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    item_id: JLong,
    action: JString,
    progress_pct: JFloat,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let act = jni_get_str(env, action).unwrap_or_else(|| "start".to_string());
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match trakt_scrobble(&store, item_id, &act, progress_pct) {
            Ok(j) => jni_new_str(env, &j),
            Err(e) => jni_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_trakt"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCollectionsListJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.list_collections() {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, c) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    c.to_json(&mut out);
                }
                out.push(']');
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_collections"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCollectionsUpsertJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    collection_json: JString,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = jni_get_str(env, collection_json) else { return jni_err(env, "empty_json"); };
        let Ok(val) = parse_json(&raw) else { return jni_err(env, "bad_json"); };
        let Some(obj) = val.as_object() else { return jni_err(env, "expected_object"); };
        let id = obj.get("id").and_then(|v| v.as_flexible_i64()).filter(|&x| x > 0);
        let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("Playlist");
        let kind = obj.get("kind").and_then(|v| v.as_str()).unwrap_or("playlist");
        let desc = obj.get("description").and_then(|v| v.as_str());
        let shuf = obj.get("shuffleEnabled").and_then(|v| v.as_bool()).unwrap_or(false);
        let lm = obj.get("loopMode").and_then(|v| v.as_str()).unwrap_or("off");
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.upsert_collection(id, name, kind, desc, shuf, lm) {
            Ok(col) => {
                let mut out = String::new();
                col.to_json(&mut out);
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_collections_upsert"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCollectionsAddItem(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    collection_id: JLong,
    item_kind: JString,
    target_id: JLong,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let kind = jni_get_str(env, item_kind).unwrap_or_else(|| "media".to_string());
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        if store.add_collection_item(collection_id, &kind, target_id).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCollectionsRemoveItem(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    collection_id: JLong,
    item_kind: JString,
    target_id: JLong,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let kind = jni_get_str(env, item_kind).unwrap_or_else(|| "media".to_string());
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        match store.remove_collection_item(collection_id, &kind, target_id) {
            Ok(true) => 0,
            Ok(false) => -1,
            Err(_) => -2,
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCollectionsListItemsJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    collection_id: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.list_collection_items_json(collection_id) {
            Ok(j) => jni_new_str(env, &j),
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_collections_items"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCollectionsDelete(
    _env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    collection_id: JLong,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        if store.delete_collection(collection_id).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeParentalSetPin(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    pin: JString,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let p = jni_get_str(env, pin).unwrap_or_default();
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        if store.set_parental_pin(&p).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeParentalVerifyPin(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    pin: JString,
) -> JBoolean {
    if store_handle == 0 { return 0; }
    catch_unwind(AssertUnwindSafe(|| {
        let p = jni_get_str(env, pin).unwrap_or_default();
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return 0; };
        if store.verify_parental_pin(&p).unwrap_or(false) { 1 } else { 0 }
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSendToTvDiscoverPeersJson(
    env: JNIEnv,
    _cls: JClass,
    timeout_ms: JInt,
) -> JString {
    catch_unwind(AssertUnwindSafe(|| {
        let peers = discover_ferrite_peers(timeout_ms.max(200) as u32);
        let mut out = String::from("[");
        for (i, p) in peers.iter().enumerate() {
            if i > 0 { out.push(','); }
            p.to_json(&mut out);
        }
        out.push(']');
        jni_new_str(env, &out)
    }))
    .unwrap_or_else(|_| jni_new_str(env, "[]"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSendToTvPushJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    target_endpoint: JString,
    payload_json: JString,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(ep) = jni_get_str(env, target_endpoint) else { return jni_err(env, "missing_endpoint"); };
        let Some(body) = jni_get_str(env, payload_json) else { return jni_err(env, "missing_payload"); };
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match push_payload_to_tv(&store, &ep, &body) {
            Ok(j) => jni_new_str(env, &j),
            Err(e) => jni_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_send_to_tv_push"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativePluginsListJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match store.list_plugins() {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, p) in list.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    p.to_json(&mut out);
                }
                out.push(']');
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_plugins_list"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativePluginsInstallJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    manifest_json: JString,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = jni_get_str(env, manifest_json) else { return jni_err(env, "empty_manifest"); };
        let rec = match parse_plugin_manifest(&raw, false) {
            Ok(r) => r,
            Err(e) => return jni_err(env, &e),
        };
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        if let Err(e) = store.upsert_plugin(&rec, &raw) {
            return jni_err(env, &e.to_string());
        }
        let mut out = String::new();
        rec.to_json(&mut out);
        jni_new_str(env, &out)
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_plugins_install"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativePluginsSetEnabled(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    identifier: JString,
    enabled: JBoolean,
) -> JInt {
    if store_handle == 0 { return -1; }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(id) = jni_get_str(env, identifier) else { return -1; };
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return -2; };
        if store.set_plugin_enabled(&id, enabled != 0).is_ok() { 0 } else { -1 }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativePluginsTriggerJson(
    env: JNIEnv,
    _cls: JClass,
    store_handle: JLong,
    identifier: JString,
    action_id: JString,
    payload_json: JString,
) -> JString {
    if store_handle == 0 { return jni_err(env, "null_store"); }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(id) = jni_get_str(env, identifier) else { return jni_err(env, "missing_id"); };
        let act = jni_get_str(env, action_id).unwrap_or_default();
        let payload = jni_get_str(env, payload_json).unwrap_or_else(|| "{}".to_string());
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else { return jni_err(env, "store_poisoned"); };
        match trigger_plugin_action(&store, &id, &act, &payload) {
            Ok(eff) => {
                let mut out = String::new();
                eff.to_json(&mut out);
                jni_new_str(env, &out)
            }
            Err(e) => jni_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_plugins_trigger"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeEngineCapabilitiesJson(
    env: JNIEnv,
    _cls: JClass,
) -> JString {
    catch_unwind(AssertUnwindSafe(|| {
        jni_new_str(env, &ferrite_media::engine_capabilities_json())
    }))
    .unwrap_or_else(|_| jni_err(env, "panic_in_engine_capabilities"))
}
