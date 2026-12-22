// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Zero-dependency native Windows HTTP/HTTPS & SOCKS5 streaming client (`winhttp.dll` + pure-Rust
// dual-stack Happy Eyeballs & RFC 1928/1929 SOCKS5/SOCKS5h connector).
// Supports TLS 1.2/1.3, HTTP redirects, custom IPTV `User-Agent` / `Referer` headers,
// Dual-Stack IPv4/IPv6 family enforcement, HTTP/HTTPS/SOCKS5/SOCKS5h proxies, and Smart Split-Proxy failover.

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::io::{BufRead, BufReader, Read, Write};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ferrite_core::{
    build_redirect_request, connect_stream_with_policy, HttpRequestSpec, IpStackMode,
    NetworkPolicy, ParsedHttpUrl, ProxyConfig, ProxyRoutingMode, ProxyScheme, SmartRouter,
};

type HINTERNET = *mut c_void;
type BOOL = i32;
type DWORD = u32;
type WORD = u16;
type LPCWSTR = *const u16;

const WINHTTP_ACCESS_TYPE_NO_PROXY: DWORD = 1;
const WINHTTP_ACCESS_TYPE_NAMED_PROXY: DWORD = 3;
const WINHTTP_FLAG_SECURE: DWORD = 0x0080_0000;
const WINHTTP_ADDREQ_FLAG_ADD: DWORD = 0x2000_0000;
const WINHTTP_ADDREQ_FLAG_REPLACE: DWORD = 0x8000_0000;
const WINHTTP_QUERY_STATUS_CODE: DWORD = 19;
const WINHTTP_QUERY_CONTENT_TYPE: DWORD = 1;
const WINHTTP_QUERY_FLAG_NUMBER: DWORD = 0x2000_0000;
const WINHTTP_AUTH_TARGET_PROXY: DWORD = 0x0000_0001;
const WINHTTP_AUTH_SCHEME_BASIC: DWORD = 0x0000_0001;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        psz_agent_w: LPCWSTR,
        dw_access_type: DWORD,
        psz_proxy_w: LPCWSTR,
        psz_proxy_bypass_w: LPCWSTR,
        dw_flags: DWORD,
    ) -> HINTERNET;
    fn WinHttpSetTimeouts(
        h_internet: HINTERNET,
        n_resolve_timeout: i32,
        n_connect_timeout: i32,
        n_send_timeout: i32,
        n_receive_timeout: i32,
    ) -> BOOL;
    fn WinHttpConnect(
        h_session: HINTERNET,
        pswz_server_name: LPCWSTR,
        n_server_port: WORD,
        dw_reserved: DWORD,
    ) -> HINTERNET;
    fn WinHttpOpenRequest(
        h_connect: HINTERNET,
        pwsz_verb: LPCWSTR,
        pwsz_object_name: LPCWSTR,
        pwsz_version: LPCWSTR,
        pwsz_referrer: LPCWSTR,
        ppwsz_accept_types: *const LPCWSTR,
        dw_flags: DWORD,
    ) -> HINTERNET;
    fn WinHttpSetCredentials(
        h_request: HINTERNET,
        auth_targets: DWORD,
        auth_scheme: DWORD,
        pwsz_user_name: LPCWSTR,
        pwsz_password: LPCWSTR,
        p_auth_params: *mut c_void,
    ) -> BOOL;
    fn WinHttpAddRequestHeaders(
        h_request: HINTERNET,
        lpsz_headers: LPCWSTR,
        dw_headers_length: DWORD,
        dw_modifiers: DWORD,
    ) -> BOOL;
    fn WinHttpSendRequest(
        h_request: HINTERNET,
        lpsz_headers: LPCWSTR,
        dw_headers_length: DWORD,
        lp_optional: *const c_void,
        dw_optional_length: DWORD,
        dw_total_length: DWORD,
        dw_context: usize,
    ) -> BOOL;
    fn WinHttpReceiveResponse(h_request: HINTERNET, lp_reserved: *mut c_void) -> BOOL;
    fn WinHttpQueryHeaders(
        h_request: HINTERNET,
        dw_info_level: DWORD,
        pwsz_name: LPCWSTR,
        lp_buffer: *mut c_void,
        lpdw_buffer_length: *mut DWORD,
        lpdw_index: *mut DWORD,
    ) -> BOOL;
    fn WinHttpReadData(
        h_request: HINTERNET,
        lp_buffer: *mut c_void,
        dw_number_of_bytes_to_read: DWORD,
        lpdw_number_of_bytes_read: *mut DWORD,
    ) -> BOOL;
    fn WinHttpCloseHandle(h_internet: HINTERNET) -> BOOL;
}

pub const DEFAULT_WINDOWS_UA: &str = "Ferrite/0.2 (Windows NT 10.0; Win64; x64)";

fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct WinHttpGuard(HINTERNET);
impl Drop for WinHttpGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

pub fn http_get_bytes(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i32,
) -> Result<(String, Vec<u8>), String> {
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
    timeout_ms: i32,
    policy: &NetworkPolicy,
    router: Option<&SmartRouter>,
) -> Result<(String, Vec<u8>), String> {
    const MAX_HTTP_GET_BYTES: usize = 32 * 1024 * 1024;
    let mut out = Vec::new();
    let mut exceeded = false;
    let mut ct_captured = String::new();
    let stop = AtomicBool::new(false);
    http_stream_chunks_with_policy(
        url,
        user_agent,
        referer,
        timeout_ms,
        policy,
        router,
        &stop,
        |content_type| {
            ct_captured = content_type.to_string();
        },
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
    Ok((ct_captured, out))
}

pub fn http_stream_chunks<FHeader, FChunk>(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i32,
    stop_flag: &AtomicBool,
    on_content_type: FHeader,
    on_chunk: FChunk,
) -> Result<(), String>
where
    FHeader: FnMut(&str),
    FChunk: FnMut(&[u8]) -> bool,
{
    http_stream_chunks_with_policy(
        url,
        user_agent,
        referer,
        timeout_ms,
        &NetworkPolicy::default(),
        None,
        stop_flag,
        on_content_type,
        on_chunk,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn http_stream_chunks_with_policy<FHeader, FChunk>(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i32,
    policy: &NetworkPolicy,
    router: Option<&SmartRouter>,
    stop_flag: &AtomicBool,
    mut on_content_type: FHeader,
    mut on_chunk: FChunk,
) -> Result<(), String>
where
    FHeader: FnMut(&str),
    FChunk: FnMut(&[u8]) -> bool,
{
    let effective_proxy = policy.effective_proxy_for_url(url, router);
    let mut delivered = 0usize;

    let first = execute_single_transfer(
        url,
        user_agent,
        referer,
        timeout_ms,
        policy,
        effective_proxy.as_ref(),
        router,
        stop_flag,
        &mut on_content_type,
        &mut |chunk| {
            delivered = delivered.saturating_add(chunk.len());
            on_chunk(chunk)
        },
    );

    match first {
        Ok(()) => Ok(()),
        Err((msg, status_code)) => {
            let can_retry_smart_proxy = effective_proxy.is_none()
                && delivered == 0
                && !stop_flag.load(Ordering::Relaxed)
                && policy.proxy_mode == ProxyRoutingMode::Smart
                && policy.proxy.is_some()
                && ParsedHttpUrl::parse(url)
                    .map(|u| !policy.should_bypass_proxy(&u.host))
                    .unwrap_or(false)
                && (status_code == 0 || matches!(status_code, 401 | 403 | 451));

            if can_retry_smart_proxy {
                if let Some(rtr) = router {
                    rtr.record_route_result(url, false, 2_500, false, policy.ip_stack.as_code());
                }
                execute_single_transfer(
                    url,
                    user_agent,
                    referer,
                    timeout_ms,
                    policy,
                    policy.proxy.as_ref(),
                    router,
                    stop_flag,
                    &mut on_content_type,
                    &mut on_chunk,
                )
                .map_err(|(e, _)| e)
            } else {
                Err(msg)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_single_transfer<FHeader, FChunk>(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i32,
    policy: &NetworkPolicy,
    proxy_opt: Option<&ProxyConfig>,
    router: Option<&SmartRouter>,
    stop_flag: &AtomicBool,
    on_content_type: &mut FHeader,
    on_chunk: &mut FChunk,
) -> Result<(), (String, u32)>
where
    FHeader: FnMut(&str),
    FChunk: FnMut(&[u8]) -> bool,
{
    let parsed = ParsedHttpUrl::parse(url).map_err(|e| (e, 0))?;
    if let Some(ua_raw) = user_agent {
        if ua_raw.contains(['\r', '\n', '\0']) {
            return Err(("Invalid User-Agent header".to_string(), 0));
        }
    }
    if let Some(ref_raw) = referer {
        if ref_raw.contains(['\r', '\n', '\0']) {
            return Err(("Invalid Referer header".to_string(), 0));
        }
    }

    // For plain `http://` when SOCKS5/SOCKS5h (including RFC 1929 auth) or explicit IPv4/IPv6 stack policy
    // is active, use `ferrite-core`'s pure-Rust Happy Eyeballs + SOCKS5/HTTP socket connector directly!
    let use_raw_socket_http = !parsed.is_https
        && (policy.ip_stack != IpStackMode::Auto
            || matches!(
                proxy_opt.map(|p| p.scheme),
                Some(ProxyScheme::Socks5 | ProxyScheme::Socks5RemoteDns)
            ));

    if use_raw_socket_http {
        return stream_plain_http_over_policy_socket(
            url,
            user_agent,
            referer,
            timeout_ms,
            policy,
            proxy_opt,
            router,
            stop_flag,
            on_content_type,
            on_chunk,
        );
    }

    // WinHTTP cannot enforce SOCKS5 proxies or strict IPv4/IPv6 family pinning on HTTPS.
    // Fail closed rather than silently bypassing the configured transport policy.
    if parsed.is_https {
        if matches!(
            proxy_opt.map(|p| p.scheme),
            Some(ProxyScheme::Socks5 | ProxyScheme::Socks5RemoteDns)
        ) {
            return Err((
                "WinHTTP does not support SOCKS5 proxies for HTTPS; use HTTP proxy or libmpv"
                    .to_string(),
                0,
            ));
        }
        if matches!(policy.ip_stack, IpStackMode::Ipv4Only | IpStackMode::Ipv6Only) {
            return Err((
                "WinHTTP cannot enforce strict IPv4-only/IPv6-only pinning on HTTPS".to_string(),
                0,
            ));
        }
    }

    let ua = user_agent
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_WINDOWS_UA);

    unsafe {
        let ua_w = to_wide_nul(ua);
        let (access_type, proxy_w_opt, bypass_w_opt) = if let Some(p) = proxy_opt {
            // Bare `host:port` applies to both HTTP and HTTPS in WinHTTP (unlike `http=host:port` which bypasses HTTPS!).
            let proxy_spec = format!("{}:{}", p.host, p.port);
            let mut bypass_entries = vec!["<local>".to_string()];
            for entry in &policy.no_proxy_list {
                let clean = entry.trim();
                if !clean.is_empty() && !clean.contains(['\r', '\n', '\0']) {
                    bypass_entries.push(clean.to_string());
                }
            }
            let bypass = bypass_entries.join(";");
            (
                WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                Some(to_wide_nul(&proxy_spec)),
                Some(to_wide_nul(&bypass)),
            )
        } else {
            (WINHTTP_ACCESS_TYPE_NO_PROXY, None, None)
        };

        let session = WinHttpGuard(WinHttpOpen(
            ua_w.as_ptr(),
            access_type,
            proxy_w_opt.as_ref().map_or(ptr::null(), |v| v.as_ptr()),
            bypass_w_opt.as_ref().map_or(ptr::null(), |v| v.as_ptr()),
            0,
        ));
        if session.0.is_null() {
            return Err(("WinHttpOpen failed".to_string(), 0));
        }
        WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let host_for_winhttp = if parsed.host.contains(':') && !parsed.host.starts_with('[') {
            format!("[{}]", parsed.host)
        } else {
            parsed.host.clone()
        };
        let host_w = to_wide_nul(&host_for_winhttp);
        let connect = WinHttpGuard(WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0));
        if connect.0.is_null() {
            return Err((
                format!("WinHttpConnect failed for {}:{}", parsed.host, parsed.port),
                0,
            ));
        }

        let verb_w = to_wide_nul("GET");
        let path_w = to_wide_nul(&parsed.path_and_query);
        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let request = WinHttpGuard(WinHttpOpenRequest(
            connect.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        ));
        if request.0.is_null() {
            return Err(("WinHttpOpenRequest failed".to_string(), 0));
        }

        if let Some(ref_str) = referer.filter(|s| !s.trim().is_empty()) {
            let hdr_w = to_wide_nul(&format!("Referer: {}\r\n", ref_str));
            WinHttpAddRequestHeaders(
                request.0,
                hdr_w.as_ptr(),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }

        // Supply proxy credentials strictly to WINHTTP_AUTH_TARGET_PROXY so they are never leaked to the origin.
        if let Some(p) = proxy_opt {
            if let Some(ref user) = p.username {
                let user_w = to_wide_nul(user);
                let pass_w = to_wide_nul(p.password.as_deref().unwrap_or(""));
                WinHttpSetCredentials(
                    request.0,
                    WINHTTP_AUTH_TARGET_PROXY,
                    WINHTTP_AUTH_SCHEME_BASIC,
                    user_w.as_ptr(),
                    pass_w.as_ptr(),
                    ptr::null_mut(),
                );
            }
        }

        if WinHttpSendRequest(request.0, ptr::null(), 0, ptr::null(), 0, 0, 0) == 0 {
            return Err(("WinHttpSendRequest failed".to_string(), 0));
        }
        if WinHttpReceiveResponse(request.0, ptr::null_mut()) == 0 {
            return Err(("WinHttpReceiveResponse failed".to_string(), 0));
        }

        let mut status_code: DWORD = 0;
        let mut status_len = std::mem::size_of::<DWORD>() as DWORD;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            &mut status_code as *mut _ as *mut c_void,
            &mut status_len,
            ptr::null_mut(),
        ) != 0
            && !(200..300).contains(&status_code)
        {
            return Err((format!("HTTP {}", status_code), status_code));
        }

        let mut ct_buf = [0u16; 256];
        let mut ct_bytes = (ct_buf.len() * 2) as DWORD;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_TYPE,
            ptr::null(),
            ct_buf.as_mut_ptr() as *mut c_void,
            &mut ct_bytes,
            ptr::null_mut(),
        ) != 0
        {
            let u16_len = (ct_bytes as usize / 2).min(ct_buf.len());
            let ct = String::from_utf16_lossy(&ct_buf[..u16_len])
                .trim_matches('\0')
                .to_string();
            on_content_type(&ct);
        }

        let mut buf = [0u8; 32_768];
        while !stop_flag.load(Ordering::Relaxed) {
            let mut n_read: DWORD = 0;
            if WinHttpReadData(
                request.0,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as DWORD,
                &mut n_read,
            ) == 0
            {
                return Err(("WinHttpReadData interrupted".to_string(), status_code));
            }
            if n_read == 0 {
                break;
            }
            if !on_chunk(&buf[..n_read as usize]) {
                break;
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn stream_plain_http_over_policy_socket<FHeader, FChunk>(
    initial_url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i32,
    policy: &NetworkPolicy,
    proxy_opt: Option<&ProxyConfig>,
    router: Option<&SmartRouter>,
    stop_flag: &AtomicBool,
    on_content_type: &mut FHeader,
    on_chunk: &mut FChunk,
) -> Result<(), (String, u32)>
where
    FHeader: FnMut(&str),
    FChunk: FnMut(&[u8]) -> bool,
{
    let mut current_url = initial_url.to_string();
    let mut current_referer = referer
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let timeout = Duration::from_millis(timeout_ms.max(2_000) as u64);
    let ua = user_agent
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_WINDOWS_UA);

    let mut effective_policy = policy.clone();
    if let Some(p) = proxy_opt {
        effective_policy.proxy = Some(p.clone());
        effective_policy.proxy_mode = ProxyRoutingMode::All;
    }

    for _hop in 0..5 {
        let parsed = ParsedHttpUrl::parse(&current_url).map_err(|e| (e, 0))?;
        if parsed.is_https {
            return execute_single_transfer(
                &current_url,
                user_agent,
                current_referer.as_deref(),
                timeout_ms,
                &effective_policy,
                proxy_opt,
                router,
                stop_flag,
                on_content_type,
                on_chunk,
            );
        }

        let (mut sock, _) = connect_stream_with_policy(
            &parsed.host,
            parsed.port,
            &effective_policy,
            router,
            timeout,
        )
        .map_err(|e| (e.to_string(), 0))?;

        let _ = sock.set_read_timeout(Some(timeout));
        let _ = sock.set_write_timeout(Some(timeout));

        let host_hdr = if parsed.host.contains(':') {
            format!("[{}]:{}", parsed.host, parsed.port)
        } else if parsed.port != 80 {
            format!("{}:{}", parsed.host, parsed.port)
        } else {
            parsed.host.clone()
        };

        let mut req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nConnection: close\r\n",
            parsed.path_and_query, host_hdr, ua
        );
        if let Some(ref r) = current_referer {
            req.push_str(&format!("Referer: {}\r\n", r));
        }
        req.push_str("\r\n");

        sock.write_all(req.as_bytes())
            .map_err(|e| (e.to_string(), 0))?;

        const MAX_HTTP_LINE_BYTES: usize = 8 * 1024;
        const MAX_HTTP_HEADERS: usize = 128;
        let read_bounded_line = |r: &mut BufReader<std::net::TcpStream>, code: u32| -> Result<Option<String>, (String, u32)> {
            let mut buf = Vec::with_capacity(256);
            let n = r
                .by_ref()
                .take((MAX_HTTP_LINE_BYTES + 1) as u64)
                .read_until(b'\n', &mut buf)
                .map_err(|e| (e.to_string(), code))?;
            if n == 0 {
                return Ok(None);
            }
            if buf.len() > MAX_HTTP_LINE_BYTES {
                return Err(("HTTP header/status line exceeded 8 KiB limit".to_string(), code));
            }
            Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
        };

        let mut reader = BufReader::with_capacity(32_768, sock);
        let status_line = read_bounded_line(&mut reader, 0)?.unwrap_or_default();
        let status_code = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse::<u32>().ok())
            .unwrap_or(0);

        let mut location: Option<String> = None;
        let mut is_chunked = false;
        let mut header_count = 0usize;
        loop {
            let Some(line) = read_bounded_line(&mut reader, status_code)? else {
                break;
            };
            if line == "\r\n" || line == "\n" {
                break;
            }
            header_count += 1;
            if header_count > MAX_HTTP_HEADERS {
                return Err(("HTTP response exceeded maximum header count".to_string(), status_code));
            }
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim();
                if key == "content-type" {
                    on_content_type(val);
                } else if key == "location" {
                    location = Some(val.to_string());
                } else if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked")
                {
                    is_chunked = true;
                }
            }
        }

        if matches!(status_code, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = location {
                let mut probe = HttpRequestSpec::get(&current_url).with_header("User-Agent", ua);
                if let Some(ref r) = current_referer {
                    probe = probe.with_header("Referer", r);
                }
                let next_req =
                    build_redirect_request(&probe, &parsed, status_code as u16, &loc)
                        .map_err(|e| (e, status_code))?;
                current_url = next_req.url;
                current_referer = next_req
                    .headers
                    .into_iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("referer"))
                    .map(|(_, v)| v);
                continue;
            }
        }

        if !(200..300).contains(&status_code) {
            return Err((format!("HTTP {}", status_code), status_code));
        }

        if is_chunked {
            while !stop_flag.load(Ordering::Relaxed) {
                let Some(sz_line) = read_bounded_line(&mut reader, status_code)? else {
                    break;
                };
                let hex = sz_line.trim().split(';').next().unwrap_or("0");
                let Ok(chunk_len) = usize::from_str_radix(hex, 16) else {
                    break;
                };
                if chunk_len == 0 {
                    break;
                }
                let mut rem = chunk_len;
                let mut buf = [0u8; 32_768];
                while rem > 0 && !stop_flag.load(Ordering::Relaxed) {
                    let to_read = rem.min(buf.len());
                    let n = reader
                        .read(&mut buf[..to_read])
                        .map_err(|e| (e.to_string(), status_code))?;
                    if n == 0 {
                        break;
                    }
                    rem -= n;
                    if !on_chunk(&buf[..n]) {
                        return Ok(());
                    }
                }
                let mut crlf = [0u8; 2];
                let _ = reader.read_exact(&mut crlf);
            }
        } else {
            let mut buf = [0u8; 32_768];
            while !stop_flag.load(Ordering::Relaxed) {
                let n = reader
                    .read(&mut buf)
                    .map_err(|e| (e.to_string(), status_code))?;
                if n == 0 {
                    break;
                }
                if !on_chunk(&buf[..n]) {
                    break;
                }
            }
        }
        return Ok(());
    }

    Err(("Too many HTTP redirects".to_string(), 310))
}
