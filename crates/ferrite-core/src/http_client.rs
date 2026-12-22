// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Zero-dependency HTTP/HTTPS client respecting Ferrite's dual-stack IPv4/IPv6 & proxy policy.
//! - For `http://` (and LAN servers like Plex, Jellyfin, Emby, WebDAV, OpenList, DLNA, Send-to-TV):
//!   uses pure-Rust HTTP/1.1 over `connect_stream_with_policy` supporting arbitrary verbs (`PROPFIND`,
//!   `GET`, `POST`, `PUT`, `DELETE`, `HEAD`), redirects, chunked transfer-encoding, and gzip decoding.
//! - For `https://`: uses an optional platform HTTPS transport callback (when provided) or invokes
//!   the OS `curl` / `curl.exe` binary with `-4`/`-6` and `-x <proxy>` flags.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::gzip::stream_maybe_gzip;
use crate::network::{connect_stream_with_policy, IpStackMode, NetworkPolicy, ParsedHttpUrl};

#[derive(Debug, Clone)]
pub struct HttpRequestSpec {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub timeout_ms: u32,
}

impl HttpRequestSpec {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: "GET".to_string(),
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
            timeout_ms: 12_000,
        }
    }

    pub fn with_header(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((key.into(), value.into()));
        self
    }

    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    pub fn with_timeout_ms(mut self, ms: u32) -> Self {
        self.timeout_ms = ms.max(500);
        self
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponseData {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponseData {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn text_utf8(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

type TransportHook = Box<dyn Fn(&HttpRequestSpec, &NetworkPolicy) -> Result<HttpResponseData, String> + Send + Sync>;

static CUSTOM_TRANSPORT: OnceLock<Mutex<Option<TransportHook>>> = OnceLock::new();

pub fn set_custom_http_transport(hook: Option<TransportHook>) {
    let lock = CUSTOM_TRANSPORT.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = lock.lock() {
        *g = hook;
    }
}

pub fn execute_http_request(
    req: &HttpRequestSpec,
    policy: &NetworkPolicy,
) -> Result<HttpResponseData, String> {
    if let Some(lock) = CUSTOM_TRANSPORT.get() {
        if let Ok(g) = lock.lock() {
            if let Some(ref f) = *g {
                return f(req, policy);
            }
        }
    }

    let lower = req.url.trim().to_ascii_lowercase();
    if lower.starts_with("http://") {
        return execute_plain_http(req, policy, 0);
    }
    if lower.starts_with("https://") {
        return execute_via_system_curl(req, policy);
    }
    Err(format!("Unsupported HTTP scheme in URL: {}", req.url))
}

fn execute_plain_http(
    req: &HttpRequestSpec,
    policy: &NetworkPolicy,
    redirects: u8,
) -> Result<HttpResponseData, String> {
    if redirects > 5 {
        return Err("Too many HTTP redirects".to_string());
    }
    let parsed = ParsedHttpUrl::parse(&req.url)?;
    if parsed.is_https {
        return execute_via_system_curl(req, policy);
    }

    let timeout = Duration::from_millis(req.timeout_ms as u64);
    let (mut stream, _info) = connect_stream_with_policy(&parsed.host, parsed.port, policy, None, timeout)
        .map_err(|e| format!("HTTP connect failed: {}", e))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let host_hdr = if (parsed.port == 80 && !parsed.is_https) || (parsed.port == 443 && parsed.is_https) {
        if parsed.host.contains(':') && !parsed.host.starts_with('[') {
            format!("[{}]", parsed.host)
        } else {
            parsed.host.clone()
        }
    } else if parsed.host.contains(':') && !parsed.host.starts_with('[') {
        format!("[{}]:{}", parsed.host, parsed.port)
    } else {
        format!("{}:{}", parsed.host, parsed.port)
    };

    if req.method.contains(['\r', '\n', '\0', ' ', '\t']) {
        return Err("Invalid HTTP method".to_string());
    }
    let mut wire = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: Ferrite/0.3\r\n",
        req.method, parsed.path_and_query, host_hdr
    );
    let mut has_content_len = false;
    for (k, v) in &req.headers {
        if k.contains(['\r', '\n', '\0', ':']) || v.contains(['\r', '\n', '\0']) {
            return Err("Invalid HTTP header containing control characters".to_string());
        }
        if k.eq_ignore_ascii_case("content-length") {
            has_content_len = true;
        }
        wire.push_str(&format!("{}: {}\r\n", k, v));
    }
    if !req.body.is_empty() && !has_content_len {
        wire.push_str(&format!("Content-Length: {}\r\n", req.body.len()));
    }
    wire.push_str("\r\n");

    stream
        .write_all(wire.as_bytes())
        .map_err(|e| format!("HTTP write failed: {}", e))?;
    if !req.body.is_empty() {
        stream
            .write_all(&req.body)
            .map_err(|e| format!("HTTP body write failed: {}", e))?;
    }
    let _ = stream.flush();

    const MAX_HTTP_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;
    let mut raw = Vec::new();
    stream
        .take(MAX_HTTP_RESPONSE_BYTES)
        .read_to_end(&mut raw)
        .map_err(|e| format!("HTTP read failed: {}", e))?;

    let resp = parse_http_response_bytes(&raw)?;
    if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
        if let Some(loc) = resp.header("location") {
            let next_url = resolve_redirect_url(&req.url, loc);
            let mut next_req = req.clone();
            if let Ok(next_parsed) = ParsedHttpUrl::parse(&next_url) {
                let same_origin = next_parsed.is_https == parsed.is_https
                    && next_parsed.host.eq_ignore_ascii_case(&parsed.host)
                    && next_parsed.port == parsed.port;
                if !same_origin {
                    next_req.headers.retain(|(k, _)| {
                        !k.eq_ignore_ascii_case("authorization")
                            && !k.eq_ignore_ascii_case("cookie")
                            && !k.eq_ignore_ascii_case("x-emby-token")
                            && !k.eq_ignore_ascii_case("x-plex-token")
                            && !k.eq_ignore_ascii_case("api-key")
                            && !k.eq_ignore_ascii_case("proxy-authorization")
                    });
                }
            }
            next_req.url = next_url;
            if resp.status == 303 {
                next_req.method = "GET".to_string();
                next_req.body.clear();
            }
            return execute_plain_http(&next_req, policy, redirects + 1);
        }
    }
    Ok(resp)
}

fn execute_via_system_curl(
    req: &HttpRequestSpec,
    policy: &NetworkPolicy,
) -> Result<HttpResponseData, String> {
    let trimmed_url = req.url.trim();
    if !(trimmed_url.starts_with("http://") || trimmed_url.starts_with("https://"))
        || trimmed_url.contains(['\r', '\n', '\0'])
    {
        return Err("Unsupported or invalid HTTP(S) URL".to_string());
    }
    if req.method.contains(['\r', '\n', '\0', ' ', '\t']) {
        return Err("Invalid HTTP method".to_string());
    }
    for (k, v) in &req.headers {
        if k.contains(['\r', '\n', '\0', ':']) || v.contains(['\r', '\n', '\0']) {
            return Err("Invalid HTTP header containing control characters".to_string());
        }
    }

    let curl_bin = if cfg!(windows) { "curl.exe" } else { "curl" };
    let secs = ((req.timeout_ms as f64) / 1000.0).ceil().max(2.0) as u32;
    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "-L",
        "-i",
        "--http1.1",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "--max-filesize",
        "33554432",
        "--max-time",
        &secs.to_string(),
        "-X",
        &req.method,
    ]);
    match policy.ip_stack {
        IpStackMode::Ipv4Only => {
            cmd.arg("-4");
        }
        IpStackMode::Ipv6Only => {
            cmd.arg("-6");
        }
        _ => {}
    }
    if let Some(proxy_cfg) = policy.effective_proxy_for_url(trimmed_url, None) {
        cmd.args(["-x", &proxy_cfg.to_url_string()]);
    }
    for (k, v) in &req.headers {
        cmd.args(["-H", &format!("{}: {}", k, v)]);
    }
    if !req.body.is_empty() {
        cmd.args(["--data-binary", "@-"]);
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.arg("--");
    cmd.arg(trimmed_url);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to invoke {}: {}", curl_bin, e))?;
    let body_writer = if !req.body.is_empty() {
        if let Some(mut stdin) = child.stdin.take() {
            let body_clone = req.body.clone();
            Some(std::thread::spawn(move || {
                let _ = stdin.write_all(&body_clone);
            }))
        } else {
            None
        }
    } else {
        None
    };
    let output = child
        .wait_with_output()
        .map_err(|e| format!("curl execution failed: {}", e))?;
    if let Some(handle) = body_writer {
        let _ = handle.join();
    }
    if !output.status.success() && output.stdout.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "HTTPS request failed".to_string()
        } else {
            err
        });
    }

    // With `-L -i`, curl emits one header block per redirect; take the final HTTP response block.
    parse_final_http_response(&output.stdout)
}

fn parse_final_http_response(raw: &[u8]) -> Result<HttpResponseData, String> {
    let mut start = 0usize;
    while let Some(sep) = find_header_end(&raw[start..]) {
        let block_end = start + sep;
        let hdr_str = String::from_utf8_lossy(&raw[start..block_end]);
        let body_start = block_end + 4;
        let status = parse_status_line(&hdr_str);
        if matches!(status, 301 | 302 | 303 | 307 | 308 | 100)
            && raw[body_start..].starts_with(b"HTTP/")
        {
            start = body_start;
            continue;
        }
        return parse_http_response_bytes(&raw[start..]);
    }
    parse_http_response_bytes(raw)
}

fn parse_http_response_bytes(raw: &[u8]) -> Result<HttpResponseData, String> {
    let Some(sep) = find_header_end(raw) else {
        return Err("Malformed HTTP response (missing header terminator)".to_string());
    };
    let hdr_block = String::from_utf8_lossy(&raw[..sep]);
    let mut body = raw[sep + 4..].to_vec();
    let status = parse_status_line(&hdr_block);
    let mut headers = Vec::new();
    let mut is_chunked = false;
    let mut is_gzip = false;

    for line in hdr_block.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().to_string();
            if key.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
            if key.eq_ignore_ascii_case("content-encoding")
                && val.to_ascii_lowercase().contains("gzip")
            {
                is_gzip = true;
            }
            headers.push((key, val));
        }
    }

    if is_chunked {
        body = decode_chunked_body(&body);
    }
    if is_gzip {
        let mut decoded = Vec::new();
        if stream_maybe_gzip(&body, 32 * 1024 * 1024, |chunk| {
            decoded.extend_from_slice(chunk);
            Ok(())
        })
        .is_ok()
        {
            body = decoded;
        }
    }

    Ok(HttpResponseData {
        status,
        headers,
        body,
    })
}

fn parse_status_line(hdr_block: &str) -> u16 {
    hdr_block
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0)
}

fn find_header_end(raw: &[u8]) -> Option<usize> {
    raw.windows(4).position(|w| w == b"\r\n\r\n")
}

fn decode_chunked_body(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < raw.len() {
        let Some(crlf_rel) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let len_line = String::from_utf8_lossy(&raw[pos..pos + crlf_rel]);
        let hex = len_line.split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(hex, 16) else {
            break;
        };
        if chunk_len == 0 {
            break;
        }
        let data_start = pos + crlf_rel + 2;
        let data_end = data_start.saturating_add(chunk_len).min(raw.len());
        out.extend_from_slice(&raw[data_start..data_end]);
        pos = data_end.saturating_add(2);
    }
    out
}

fn resolve_redirect_url(base: &str, location: &str) -> String {
    let loc = location.trim();
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return loc.to_string();
    }
    if let Some((scheme, rest)) = base.split_once("://") {
        let authority = rest.split('/').next().unwrap_or(rest);
        if loc.starts_with('/') {
            return format!("{}://{}{}", scheme, authority, loc);
        }
        let base_dir = base.rsplit_once('/').map(|(d, _)| d).unwrap_or(base);
        return format!("{}/{}", base_dir, loc);
    }
    loc.to_string()
}

pub fn url_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for &b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}
