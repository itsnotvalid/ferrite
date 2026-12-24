// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Runtime-bound `libcurl.so.4` HTTP/HTTPS streaming client for Linux desktop (`ferrite-linux`).
// Supports TLS 1.3, redirects, custom IPTV `User-Agent` & `Referer`, Dual-Stack IPv4/IPv6
// (`CURLOPT_IPRESOLVE`), HTTP/HTTPS/SOCKS5/SOCKS5h proxies (`CURLOPT_PROXY` + `CURLOPT_NOPROXY`),
// Smart Geo-Block Split-Proxy failover, one-shot playlist/EPG downloads, and live stream pushing.

#![cfg(target_os = "linux")]

use std::ffi::{c_char, c_int, c_long, c_void, CStr, CString};
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use ferrite_core::{NetworkPolicy, ParsedHttpUrl, ProxyConfig, ProxyRoutingMode, SmartRouter};

use crate::dl::SharedLib;

type CURL = *mut c_void;
#[repr(C)]
struct curl_slist {
    _priv: [u8; 0],
}

const CURLE_OK: c_int = 0;
const CURLE_WRITE_ERROR: c_int = 23;
const CURLE_ABORTED_BY_CALLBACK: c_int = 42;

const CURLOPT_URL: c_int = 10002;
const CURLOPT_WRITEDATA: c_int = 10001;
const CURLOPT_PROXY: c_int = 10004;
const CURLOPT_USERAGENT: c_int = 10018;
const CURLOPT_REFERER: c_int = 10016;
const CURLOPT_HTTPHEADER: c_int = 10023;
const CURLOPT_NOPROXY: c_int = 10177;
const CURLOPT_WRITEFUNCTION: c_int = 20011;
const CURLOPT_NOPROGRESS: c_int = 43;
const CURLOPT_XFERINFODATA: c_int = 10057;
const CURLOPT_XFERINFOFUNCTION: c_int = 20219;
const CURLOPT_FOLLOWLOCATION: c_int = 52;
const CURLOPT_SSL_VERIFYPEER: c_int = 64;
const CURLOPT_MAXREDIRS: c_int = 68;
const CURLOPT_SSL_VERIFYHOST: c_int = 81;
const MAX_HTTP_GET_BYTES: usize = 32 * 1024 * 1024;
const CURLOPT_NOSIGNAL: c_int = 99;
const CURLOPT_IPRESOLVE: c_int = 113;
const CURLOPT_TIMEOUT_MS: c_int = 155;
const CURLOPT_CONNECTTIMEOUT_MS: c_int = 156;
const CURLOPT_PROTOCOLS: c_int = 181;
const CURLOPT_REDIR_PROTOCOLS: c_int = 182;
const CURLPROTO_HTTP: c_long = 1 << 0;
const CURLPROTO_HTTPS: c_long = 1 << 1;
const CURLINFO_RESPONSE_CODE: c_int = 0x200000 + 2;

pub const DEFAULT_LINUX_UA: &str = "Ferrite/0.2 (X11; Linux x86_64)";

const CURL_GLOBAL_DEFAULT: c_long = 3;
const CURLOPT_FAILONERROR: c_int = 45;

pub struct CurlApi {
    _lib: SharedLib,
    curl_version: unsafe extern "C" fn() -> *const c_char,
    curl_easy_init: unsafe extern "C" fn() -> CURL,
    curl_easy_cleanup: unsafe extern "C" fn(CURL),
    curl_easy_perform: unsafe extern "C" fn(CURL) -> c_int,
    curl_easy_setopt: unsafe extern "C" fn(CURL, c_int, ...) -> c_int,
    curl_easy_getinfo: unsafe extern "C" fn(CURL, c_int, ...) -> c_int,
    _curl_slist_append: unsafe extern "C" fn(*mut curl_slist, *const c_char) -> *mut curl_slist,
    _curl_slist_free_all: unsafe extern "C" fn(*mut curl_slist),
}

static CURL_API: OnceLock<Result<CurlApi, String>> = OnceLock::new();

impl CurlApi {
    pub fn get() -> Result<&'static Self, String> {
        CURL_API
            .get_or_init(|| unsafe {
                let lib = SharedLib::open_any(&["libcurl.so.4", "libcurl-gnutls.so.4", "libcurl.so"])?;
                if let Ok(global_init) = lib.sym::<unsafe extern "C" fn(c_long) -> c_int>("curl_global_init") {
                    let _ = global_init(CURL_GLOBAL_DEFAULT);
                }
                Ok(Self {
                    curl_version: lib.sym("curl_version")?,
                    curl_easy_init: lib.sym("curl_easy_init")?,
                    curl_easy_cleanup: lib.sym("curl_easy_cleanup")?,
                    curl_easy_perform: lib.sym("curl_easy_perform")?,
                    curl_easy_setopt: lib.sym("curl_easy_setopt")?,
                    curl_easy_getinfo: lib.sym("curl_easy_getinfo")?,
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
    bytes_delivered: usize,
    on_chunk: &'a mut dyn FnMut(&[u8]) -> bool,
}

// A stalled live stream may never deliver another write callback.
unsafe extern "C" fn cancel_if_stopped(
    userdata: *mut c_void,
    _: i64,
    _: i64,
    _: i64,
    _: i64,
) -> c_int {
    let stop = unsafe { &*userdata.cast::<AtomicBool>() };
    stop.load(Ordering::Relaxed) as c_int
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
    ctx.bytes_delivered = ctx.bytes_delivered.saturating_add(total);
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
    http_get_bytes_with_policy(
        url,
        user_agent,
        referer,
        timeout_ms,
        &NetworkPolicy::default(),
        None,
    )
}

pub fn http_get_bytes_with_policy(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i64,
    policy: &NetworkPolicy,
    router: Option<&SmartRouter>,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut exceeded = false;
    let stop = AtomicBool::new(false);
    http_stream_chunks_with_policy(
        url,
        user_agent,
        referer,
        timeout_ms,
        policy,
        router,
        &stop,
        |chunk| {
            if out.len().saturating_add(chunk.len()) > MAX_HTTP_GET_BYTES {
                exceeded = true;
                return false;
            }
            out.extend_from_slice(chunk);
            true
        },
    )?;
    if exceeded {
        return Err(format!("HTTP response exceeded {} byte limit", MAX_HTTP_GET_BYTES));
    }
    Ok(out)
}

pub fn http_stream_chunks<F>(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i64,
    stop_flag: &AtomicBool,
    on_chunk: F,
) -> Result<(), String>
where
    F: FnMut(&[u8]) -> bool,
{
    http_stream_chunks_with_policy(
        url,
        user_agent,
        referer,
        timeout_ms,
        &NetworkPolicy::default(),
        None,
        stop_flag,
        on_chunk,
    )
}

pub fn http_stream_chunks_with_policy<F>(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i64,
    policy: &NetworkPolicy,
    router: Option<&SmartRouter>,
    stop_flag: &AtomicBool,
    mut on_chunk: F,
) -> Result<(), String>
where
    F: FnMut(&[u8]) -> bool,
{
    let effective_proxy = policy.effective_proxy_for_url(url, router);
    let first_attempt = perform_curl_transfer(
        url,
        user_agent,
        referer,
        timeout_ms,
        policy,
        effective_proxy.as_ref(),
        stop_flag,
        &mut on_chunk,
    );

    match first_attempt {
        Ok(()) => Ok(()),
        Err((err_msg, http_code, delivered)) => {
            // Smart Split-Proxy automatic geo-block (401/403/451) or unreachable direct failover
            let can_retry_via_proxy = effective_proxy.is_none()
                && delivered == 0
                && !stop_flag.load(Ordering::Relaxed)
                && policy.proxy_mode == ProxyRoutingMode::Smart
                && policy.proxy.is_some()
                && ParsedHttpUrl::parse(url)
                    .map(|u| !policy.should_bypass_proxy(&u.host))
                    .unwrap_or(false)
                && (http_code == 0 || matches!(http_code, 401 | 403 | 451));

            if can_retry_via_proxy {
                if let Some(rtr) = router {
                    rtr.record_route_result(url, false, 2_500, false, policy.ip_stack.as_code());
                }
                perform_curl_transfer(
                    url,
                    user_agent,
                    referer,
                    timeout_ms,
                    policy,
                    policy.proxy.as_ref(),
                    stop_flag,
                    &mut on_chunk,
                )
                .map_err(|(e, _, _)| e)
            } else {
                Err(err_msg)
            }
        }
    }
}

fn perform_curl_transfer<F>(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i64,
    policy: &NetworkPolicy,
    proxy_override: Option<&ProxyConfig>,
    stop_flag: &AtomicBool,
    on_chunk: &mut F,
) -> Result<(), (String, c_long, usize)>
where
    F: FnMut(&[u8]) -> bool,
{
    let api = CurlApi::get().map_err(|e| (e, 0, 0))?;
    ParsedHttpUrl::parse(url).map_err(|e| (e, 0, 0))?;
    let url_c = CString::new(url.trim()).map_err(|_| ("Invalid URL".to_string(), 0, 0))?;
    let ua_str = user_agent
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_LINUX_UA);
    if ua_str.contains(['\r', '\n', '\0']) {
        return Err(("Invalid User-Agent header".to_string(), 0, 0));
    }
    let ua_c = CString::new(ua_str).map_err(|_| ("Invalid User-Agent".to_string(), 0, 0))?;
    let ref_c = match referer.filter(|s| !s.trim().is_empty()) {
        Some(r) if !r.contains(['\r', '\n', '\0']) => CString::new(r).ok(),
        Some(_) => return Err(("Invalid Referer header".to_string(), 0, 0)),
        None => None,
    };
    let proxy_c = proxy_override.and_then(|p| CString::new(p.to_url_string()).ok());
    let empty_c = CString::new("").unwrap();
    let noproxy_c = if !policy.no_proxy_list.is_empty() {
        CString::new(policy.no_proxy_list.join(",")).ok()
    } else {
        None
    };

    unsafe {
        let easy = (api.curl_easy_init)();
        if easy.is_null() {
            return Err(("curl_easy_init failed".to_string(), 0, 0));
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

        (api.curl_easy_setopt)(easy, CURLOPT_URL, url_c.as_ptr());
        (api.curl_easy_setopt)(easy, CURLOPT_USERAGENT, ua_c.as_ptr());
        (api.curl_easy_setopt)(easy, CURLOPT_PROTOCOLS, CURLPROTO_HTTP | CURLPROTO_HTTPS);
        (api.curl_easy_setopt)(
            easy,
            CURLOPT_REDIR_PROTOCOLS,
            CURLPROTO_HTTP | CURLPROTO_HTTPS,
        );
        if let Some(rc) = &ref_c {
            (api.curl_easy_setopt)(easy, CURLOPT_REFERER, rc.as_ptr());
        }
        if let Some(pc) = &proxy_c {
            (api.curl_easy_setopt)(easy, CURLOPT_PROXY, pc.as_ptr());
        } else {
            (api.curl_easy_setopt)(easy, CURLOPT_PROXY, empty_c.as_ptr());
        }
        if let Some(npc) = &noproxy_c {
            (api.curl_easy_setopt)(easy, CURLOPT_NOPROXY, npc.as_ptr());
        }
        let _ = CURLOPT_HTTPHEADER;
        (api.curl_easy_setopt)(
            easy,
            CURLOPT_IPRESOLVE,
            policy.ip_stack.curl_ipresolve_value() as c_long,
        );
        (api.curl_easy_setopt)(easy, CURLOPT_SSL_VERIFYPEER, 1 as c_long);
        (api.curl_easy_setopt)(easy, CURLOPT_SSL_VERIFYHOST, 2 as c_long);
        (api.curl_easy_setopt)(easy, CURLOPT_FAILONERROR, 1 as c_long);
        (api.curl_easy_setopt)(easy, CURLOPT_FOLLOWLOCATION, 1 as c_long);
        (api.curl_easy_setopt)(easy, CURLOPT_MAXREDIRS, 5 as c_long);
        (api.curl_easy_setopt)(easy, CURLOPT_NOSIGNAL, 1 as c_long);
        (api.curl_easy_setopt)(easy, CURLOPT_CONNECTTIMEOUT_MS, 10_000 as c_long);
        if timeout_ms > 0 {
            (api.curl_easy_setopt)(easy, CURLOPT_TIMEOUT_MS, timeout_ms as c_long);
        }

        let mut ctx = WriteCallbackCtx {
            stop_flag,
            aborted_by_caller: false,
            bytes_delivered: 0,
            on_chunk,
        };
        (api.curl_easy_setopt)(
            easy,
            CURLOPT_WRITEFUNCTION,
            curl_write_trampoline as *const c_void,
        );
        (api.curl_easy_setopt)(
            easy,
            CURLOPT_WRITEDATA,
            &mut ctx as *mut _ as *mut c_void,
        );
        if (api.curl_easy_setopt)(
            easy,
            CURLOPT_XFERINFODATA,
            stop_flag as *const AtomicBool as *const c_void,
        ) != CURLE_OK
            || (api.curl_easy_setopt)(
                easy,
                CURLOPT_XFERINFOFUNCTION,
                cancel_if_stopped as *const c_void,
            ) != CURLE_OK
            || (api.curl_easy_setopt)(easy, CURLOPT_NOPROGRESS, 0 as c_long) != CURLE_OK
        {
            return Err(("libcurl cancellation setup failed".to_string(), 0, 0));
        }

        let rc = (api.curl_easy_perform)(easy);
        let mut http_code: c_long = 0;
        (api.curl_easy_getinfo)(easy, CURLINFO_RESPONSE_CODE, &mut http_code as *mut c_long);

        let cancelled = (rc == CURLE_WRITE_ERROR && ctx.aborted_by_caller)
            || (rc == CURLE_ABORTED_BY_CALLBACK && stop_flag.load(Ordering::Relaxed));
        if rc != CURLE_OK && !cancelled {
            return Err((
                format!("libcurl error code {}", rc),
                http_code,
                ctx.bytes_delivered,
            ));
        }

        if http_code >= 400 {
            return Err((format!("HTTP {}", http_code), http_code, ctx.bytes_delivered));
        }
        let _ = ptr::null::<c_void>();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    #[test]
    fn stop_closes_a_stalled_stream_without_waiting_for_more_data() {
        CurlApi::get().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/live.ts", listener.local_addr().unwrap());
        let stop = AtomicBool::new(false);
        let (sent, first_chunk) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let transfer = scope.spawn(|| {
                let mut received = Vec::new();
                http_stream_chunks(&url, None, None, 8_000, &stop, |chunk| {
                    received.extend_from_slice(chunk);
                    let _ = sent.send(());
                    true
                })
                .unwrap();
                received
            });
            let limit = Duration::from_secs(4);
            let deadline = Instant::now() + limit;
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("expected a stream request: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(limit)).unwrap();
            for line in BufReader::new(&socket).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nx")
                .unwrap();
            first_chunk.recv_timeout(limit).unwrap();
            stop.store(true, Ordering::Relaxed);
            assert_eq!(socket.read(&mut [0]).unwrap(), 0);
            assert_eq!(transfer.join().unwrap(), b"x");
        });
    }
}
