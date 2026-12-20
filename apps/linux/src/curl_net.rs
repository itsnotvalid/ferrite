// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Runtime-bound `libcurl.so.4` HTTP/HTTPS streaming client for Linux desktop (`ferrite-linux`).
// Supports TLS 1.3, redirects, custom IPTV `User-Agent` & `Referer`, one-shot playlist/EPG downloads,
// and continuous low-latency live HTTP-TS / HLS-TS / HTTP-FLV push streaming.

#![cfg(target_os = "linux")]

use std::ffi::{c_char, c_int, c_long, c_void, CStr, CString};
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use crate::dl::SharedLib;

type CURL = *mut c_void;
#[repr(C)]
struct curl_slist {
    _priv: [u8; 0],
}

const CURLE_OK: c_int = 0;
const CURLE_WRITE_ERROR: c_int = 23;

const CURLOPT_URL: c_int = 10002;
const CURLOPT_WRITEDATA: c_int = 10001;
const CURLOPT_USERAGENT: c_int = 10018;
const CURLOPT_REFERER: c_int = 10016;
const CURLOPT_HTTPHEADER: c_int = 10023;
const CURLOPT_WRITEFUNCTION: c_int = 20011;
const CURLOPT_FOLLOWLOCATION: c_int = 52;
const CURLOPT_CONNECTTIMEOUT_MS: c_int = 156;
const CURLOPT_TIMEOUT_MS: c_int = 155;
const CURLOPT_NOSIGNAL: c_int = 99;
const CURLINFO_RESPONSE_CODE: c_int = 0x200000 + 2;

pub const DEFAULT_LINUX_UA: &str = "Ferrite/0.2 (X11; Linux x86_64)";

pub struct CurlApi {
    _lib: SharedLib,
    curl_version: unsafe extern "C" fn() -> *const c_char,
    curl_easy_init: unsafe extern "C" fn() -> CURL,
    curl_easy_cleanup: unsafe extern "C" fn(CURL),
    curl_easy_perform: unsafe extern "C" fn(CURL) -> c_int,
    curl_easy_setopt_ptr: unsafe extern "C" fn(CURL, c_int, *const c_void) -> c_int,
    curl_easy_setopt_long: unsafe extern "C" fn(CURL, c_int, c_long) -> c_int,
    curl_easy_getinfo_long: unsafe extern "C" fn(CURL, c_int, *mut c_long) -> c_int,
    _curl_slist_append: unsafe extern "C" fn(*mut curl_slist, *const c_char) -> *mut curl_slist,
    _curl_slist_free_all: unsafe extern "C" fn(*mut curl_slist),
}

static CURL_API: OnceLock<Result<CurlApi, String>> = OnceLock::new();

impl CurlApi {
    pub fn get() -> Result<&'static Self, String> {
        CURL_API
            .get_or_init(|| unsafe {
                let lib = SharedLib::open_any(&["libcurl.so.4", "libcurl-gnutls.so.4", "libcurl.so"])?;
                Ok(Self {
                    curl_version: lib.sym("curl_version")?,
                    curl_easy_init: lib.sym("curl_easy_init")?,
                    curl_easy_cleanup: lib.sym("curl_easy_cleanup")?,
                    curl_easy_perform: lib.sym("curl_easy_perform")?,
                    curl_easy_setopt_ptr: lib.sym("curl_easy_setopt")?,
                    curl_easy_setopt_long: lib.sym("curl_easy_setopt")?,
                    curl_easy_getinfo_long: lib.sym("curl_easy_getinfo")?,
                    _curl_slist_append: lib.sym("curl_slist_append")?,
                    _curl_slist_free_all: lib.sym("curl_slist_free_all")?,
                    _lib: lib,
                })
            })
            .as_ref()
            .map_err(|e| e.clone())
    }

    pub fn version_string(&self) -> String {
        unsafe {
            let p = (self.curl_version)();
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }
}

struct WriteCallbackCtx<'a> {
    stop_flag: &'a AtomicBool,
    aborted_by_caller: bool,
    on_chunk: &'a mut dyn FnMut(&[u8]) -> bool,
}

unsafe extern "C" fn curl_write_trampoline(
    ptr: *const c_char,
    size: usize,
    nmemb: usize,
    userdata: *mut c_void,
) -> usize {
    let total = size.saturating_mul(nmemb);
    if userdata.is_null() || total == 0 {
        return total;
    }
    let ctx = &mut *(userdata as *mut WriteCallbackCtx<'_>);
    if ctx.stop_flag.load(Ordering::Relaxed) {
        ctx.aborted_by_caller = true;
        return 0;
    }
    let slice = slice::from_raw_parts(ptr as *const u8, total);
    if !(ctx.on_chunk)(slice) {
        ctx.aborted_by_caller = true;
        return 0;
    }
    total
}

pub fn http_get_bytes(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i64,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let stop = AtomicBool::new(false);
    http_stream_chunks(url, user_agent, referer, timeout_ms, &stop, |chunk| {
        out.extend_from_slice(chunk);
        true
    })?;
    Ok(out)
}

pub fn http_stream_chunks<F>(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i64,
    stop_flag: &AtomicBool,
    mut on_chunk: F,
) -> Result<(), String>
where
    F: FnMut(&[u8]) -> bool,
{
    let api = CurlApi::get()?;
    let url_c = CString::new(url.trim()).map_err(|_| "Invalid URL".to_string())?;
    let ua_c = CString::new(
        user_agent
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_LINUX_UA),
    )
    .unwrap();
    let ref_c = referer
        .filter(|s| !s.trim().is_empty())
        .and_then(|r| CString::new(r).ok());

    unsafe {
        let easy = (api.curl_easy_init)();
        if easy.is_null() {
            return Err("curl_easy_init failed".to_string());
        }
        struct EasyGuard<'a>(&'a CurlApi, CURL);
        impl Drop for EasyGuard<'_> {
            fn drop(&mut self) {
                unsafe {
                    (self.0.curl_easy_cleanup)(self.1);
                }
            }
        }
        let _guard = EasyGuard(api, easy);

        (api.curl_easy_setopt_ptr)(easy, CURLOPT_URL, url_c.as_ptr() as *const c_void);
        (api.curl_easy_setopt_ptr)(easy, CURLOPT_USERAGENT, ua_c.as_ptr() as *const c_void);
        if let Some(rc) = &ref_c {
            (api.curl_easy_setopt_ptr)(easy, CURLOPT_REFERER, rc.as_ptr() as *const c_void);
        }
        let _ = CURLOPT_HTTPHEADER;
        (api.curl_easy_setopt_long)(easy, CURLOPT_FOLLOWLOCATION, 1);
        (api.curl_easy_setopt_long)(easy, CURLOPT_NOSIGNAL, 1);
        (api.curl_easy_setopt_long)(easy, CURLOPT_CONNECTTIMEOUT_MS, 10_000);
        if timeout_ms > 0 {
            (api.curl_easy_setopt_long)(easy, CURLOPT_TIMEOUT_MS, timeout_ms as c_long);
        }

        let mut ctx = WriteCallbackCtx {
            stop_flag,
            aborted_by_caller: false,
            on_chunk: &mut on_chunk,
        };
        (api.curl_easy_setopt_ptr)(
            easy,
            CURLOPT_WRITEFUNCTION,
            curl_write_trampoline as *const c_void,
        );
        (api.curl_easy_setopt_ptr)(
            easy,
            CURLOPT_WRITEDATA,
            &mut ctx as *mut _ as *mut c_void,
        );

        let rc = (api.curl_easy_perform)(easy);
        if rc != CURLE_OK && !(rc == CURLE_WRITE_ERROR && ctx.aborted_by_caller) {
            return Err(format!("libcurl error code {}", rc));
        }

        let mut http_code: c_long = 0;
        (api.curl_easy_getinfo_long)(easy, CURLINFO_RESPONSE_CODE, &mut http_code);
        if http_code >= 400 {
            return Err(format!("HTTP {}", http_code));
        }
        let _ = ptr::null::<c_void>();
    }
    Ok(())
}
