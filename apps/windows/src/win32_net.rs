// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Zero-dependency native Windows HTTP/HTTPS streaming client built directly on `winhttp.dll`.
// Supports TLS 1.2/1.3, HTTP redirects, custom IPTV `User-Agent` / `Referer` headers,
// one-shot playlist/EPG downloads, and continuous low-latency live HTTP-TS / HTTP-FLV push streaming.

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

type HINTERNET = *mut c_void;
type BOOL = i32;
type DWORD = u32;
type WORD = u16;
type LPCWSTR = *const u16;

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: DWORD = 0;
const WINHTTP_FLAG_SECURE: DWORD = 0x0080_0000;
const WINHTTP_ADDREQ_FLAG_ADD: DWORD = 0x2000_0000;
const WINHTTP_ADDREQ_FLAG_REPLACE: DWORD = 0x8000_0000;
const WINHTTP_QUERY_STATUS_CODE: DWORD = 19;
const WINHTTP_QUERY_CONTENT_TYPE: DWORD = 1;
const WINHTTP_QUERY_FLAG_NUMBER: DWORD = 0x2000_0000;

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

fn split_http_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let trimmed = url.trim();
    let (is_https, rest, default_port) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r, 443u16)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r, 80u16)
    } else {
        return Err(format!("Unsupported HTTP URL scheme: {}", trimmed));
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };

    let (host, port) = if let Some(colon) = authority.rfind(':') {
        if authority.ends_with(']') {
            (authority.to_string(), default_port)
        } else {
            let p = authority[colon + 1..]
                .parse::<u16>()
                .unwrap_or(default_port);
            (authority[..colon].to_string(), p)
        }
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() {
        return Err("Empty HTTP hostname".to_string());
    }
    Ok((is_https, host, port, path.to_string()))
}

pub fn http_get_bytes(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i32,
) -> Result<(String, Vec<u8>), String> {
    let mut out = Vec::new();
    let mut ct_captured = String::new();
    let stop = AtomicBool::new(false);
    http_stream_chunks(
        url,
        user_agent,
        referer,
        timeout_ms,
        &stop,
        |content_type| {
            ct_captured = content_type.to_string();
        },
        |chunk| {
            out.extend_from_slice(chunk);
            true
        },
    )?;
    Ok((ct_captured, out))
}

pub fn http_stream_chunks<FHeader, FChunk>(
    url: &str,
    user_agent: Option<&str>,
    referer: Option<&str>,
    timeout_ms: i32,
    stop_flag: &AtomicBool,
    mut on_content_type: FHeader,
    mut on_chunk: FChunk,
) -> Result<(), String>
where
    FHeader: FnMut(&str),
    FChunk: FnMut(&[u8]) -> bool,
{
    let (is_https, host, port, path) = split_http_url(url)?;
    let ua = user_agent
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_WINDOWS_UA);

    unsafe {
        let ua_w = to_wide_nul(ua);
        let session = WinHttpGuard(WinHttpOpen(
            ua_w.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let host_w = to_wide_nul(&host);
        let connect = WinHttpGuard(WinHttpConnect(session.0, host_w.as_ptr(), port, 0));
        if connect.0.is_null() {
            return Err(format!("WinHttpConnect failed for {}:{}", host, port));
        }

        let verb_w = to_wide_nul("GET");
        let path_w = to_wide_nul(&path);
        let flags = if is_https { WINHTTP_FLAG_SECURE } else { 0 };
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
            return Err("WinHttpOpenRequest failed".to_string());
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

        if WinHttpSendRequest(
            request.0,
            ptr::null(),
            0,
            ptr::null(),
            0,
            0,
            0,
        ) == 0
        {
            return Err("WinHttpSendRequest failed".to_string());
        }
        if WinHttpReceiveResponse(request.0, ptr::null_mut()) == 0 {
            return Err("WinHttpReceiveResponse failed".to_string());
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
            return Err(format!("HTTP {}", status_code));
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
                return Err("WinHttpReadData interrupted".to_string());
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
