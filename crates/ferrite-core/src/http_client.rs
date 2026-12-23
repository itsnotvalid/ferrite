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

#[derive(Debug, Clone)]
pub struct HttpExecutionOptions {
    /// Whether to follow HTTP 3xx redirects automatically (default: `true`).
    pub follow_redirects: bool,
    /// Optional pre-validated socket addresses to pin connections to, preventing DNS rebinding.
    pub pinned_addrs: Vec<std::net::SocketAddr>,
}

impl Default for HttpExecutionOptions {
    fn default() -> Self {
        Self {
            follow_redirects: true,
            pinned_addrs: Vec::new(),
        }
    }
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
    execute_http_request_with_options(req, policy, &HttpExecutionOptions::default())
}

pub fn execute_http_request_with_options(
    req: &HttpRequestSpec,
    policy: &NetworkPolicy,
    opts: &HttpExecutionOptions,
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
        return execute_plain_http(req, policy, opts, 0);
    }
    if lower.starts_with("https://") {
        return execute_via_system_curl(req, policy, opts, 0);
    }
    Err(format!("Unsupported HTTP scheme in URL: {}", req.url))
}

fn connect_pinned_addrs(
    addrs: &[std::net::SocketAddr],
    ip_stack: IpStackMode,
    timeout: Duration,
) -> Result<std::net::TcpStream, String> {
    let mut last_err: Option<std::io::Error> = None;
    for addr in addrs {
        match ip_stack {
            IpStackMode::Ipv4Only if !addr.is_ipv4() => continue,
            IpStackMode::Ipv6Only if !addr.is_ipv6() => continue,
            _ => {}
        }
        match std::net::TcpStream::connect_timeout(addr, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last_err = Some(e),
        }
    }
    Err(match last_err {
        Some(e) => format!("HTTP connect failed (pinned): {}", e),
        None => "HTTP connect failed: no pinned addresses match IP stack policy".to_string(),
    })
}

pub(crate) fn format_curl_resolve_arg(host: &str, port: u16, ip: std::net::IpAddr) -> String {
    let bare_host = host.trim_matches(['[', ']']);
    match ip {
        std::net::IpAddr::V4(v4) => format!("{}:{}:{}", bare_host, port, v4),
        std::net::IpAddr::V6(v6) => format!("{}:{}:[{}]", bare_host, port, v6),
    }
}

fn execute_plain_http(
    req: &HttpRequestSpec,
    policy: &NetworkPolicy,
    opts: &HttpExecutionOptions,
    redirects: u8,
) -> Result<HttpResponseData, String> {
    if redirects > 5 {
        return Err("Too many HTTP redirects".to_string());
    }
    let parsed = ParsedHttpUrl::parse(&req.url)?;
    if parsed.is_https {
        return execute_via_system_curl(req, policy, opts, redirects);
    }

    let timeout = Duration::from_millis(req.timeout_ms as u64);
    let mut stream = if !opts.pinned_addrs.is_empty() {
        connect_pinned_addrs(&opts.pinned_addrs, policy.ip_stack, timeout)?
    } else {
        connect_stream_with_policy(&parsed.host, parsed.port, policy, None, timeout)
            .map_err(|e| format!("HTTP connect failed: {}", e))?
            .0
    };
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
    if opts.follow_redirects && matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
        if let Some(loc) = resp.header("location") {
            let next_req = build_curl_redirect_request(req, &parsed, resp.status, loc)?;
            let next_opts = HttpExecutionOptions {
                follow_redirects: opts.follow_redirects,
                pinned_addrs: Vec::new(),
            };
            return execute_plain_http(&next_req, policy, &next_opts, redirects + 1);
        }
    }
    Ok(resp)
}

const MAX_CURL_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

struct CurlConfigGuard(std::path::PathBuf);

impl Drop for CurlConfigGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn resolve_system_curl_path() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        if let Ok(root) = std::env::var("SystemRoot") {
            let candidate = std::path::PathBuf::from(root).join("System32").join("curl.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
        std::path::PathBuf::from("curl.exe")
    }
    #[cfg(not(windows))]
    {
        for p in ["/usr/bin/curl", "/bin/curl", "/usr/local/bin/curl"] {
            let candidate = std::path::PathBuf::from(p);
            if candidate.is_file() {
                return candidate;
            }
        }
        std::path::PathBuf::from("curl")
    }
}

pub(crate) fn escape_curl_config_value(val: &str) -> Result<String, String> {
    if val.contains(['\r', '\n', '\0']) {
        return Err("Curl config value contains forbidden control characters".to_string());
    }
    let mut out = String::with_capacity(val.len() + 2);
    out.push('"');
    for ch in val.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out.push('"');
    Ok(out)
}

/// Strict allowlist of non-sensitive request headers safe to forward across origins on redirect.
pub fn is_safe_cross_origin_redirect_header(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "accept"
            | "accept-encoding"
            | "accept-language"
            | "user-agent"
            | "range"
            | "if-modified-since"
            | "if-none-match"
            | "cache-control"
            | "pragma"
    )
}

/// Builds the next HTTP request for a 3xx redirect, refusing HTTPS-to-HTTP downgrades and
/// stripping all non-allowlisted headers (including custom auth/API-key headers) across origins.
pub fn build_redirect_request(
    req: &HttpRequestSpec,
    current_parsed: &ParsedHttpUrl,
    status: u16,
    location: &str,
) -> Result<HttpRequestSpec, String> {
    let next_url = resolve_redirect_url(&req.url, location);
    let next_parsed = ParsedHttpUrl::parse(&next_url)?;
    if current_parsed.is_https && !next_parsed.is_https {
        return Err("Refused HTTPS-to-HTTP downgrade redirect".to_string());
    }
    let mut next_req = req.clone();
    let same_origin = next_parsed.is_https == current_parsed.is_https
        && next_parsed.host.eq_ignore_ascii_case(&current_parsed.host)
        && next_parsed.port == current_parsed.port;
    if !same_origin {
        next_req
            .headers
            .retain(|(k, _)| is_safe_cross_origin_redirect_header(k));
    }
    next_req.url = next_url;
    if status == 303 {
        next_req.method = "GET".to_string();
        next_req.body.clear();
    }
    Ok(next_req)
}

pub(crate) fn build_curl_redirect_request(
    req: &HttpRequestSpec,
    current_parsed: &ParsedHttpUrl,
    status: u16,
    location: &str,
) -> Result<HttpRequestSpec, String> {
    build_redirect_request(req, current_parsed, status, location)
}

fn write_private_curl_config(
    target_url: &str,
    proxy_url: Option<&str>,
    headers: &[(String, String)],
) -> Result<CurlConfigGuard, String> {
    let mut cfg = String::new();
    let escaped_url = escape_curl_config_value(target_url)?;
    cfg.push_str("url = ");
    cfg.push_str(&escaped_url);
    cfg.push('\n');
    if let Some(p) = proxy_url {
        let escaped = escape_curl_config_value(p)?;
        cfg.push_str("proxy = ");
        cfg.push_str(&escaped);
        cfg.push('\n');
    }
    for (k, v) in headers {
        if k.contains(['\r', '\n', '\0', ':']) || v.contains(['\r', '\n', '\0']) {
            return Err("Invalid HTTP header containing control characters".to_string());
        }
        let escaped = escape_curl_config_value(&format!("{}: {}", k, v))?;
        cfg.push_str("header = ");
        cfg.push_str(&escaped);
        cfg.push('\n');
    }

    let pid = std::process::id();
    let tmp_dir = std::env::temp_dir();
    for _ in 0..8 {
        let rand_tok = crate::store::generate_secure_token();
        let path = tmp_dir.join(format!("ferrite-curl-{}-{}.cfg", pid, rand_tok));
        let mut opts = std::fs::OpenOptions::new();
        // `create_new(true)` uses O_CREAT | O_EXCL on POSIX (and CREATE_NEW on Windows),
        // atomically refusing pre-existing files and symlinks (even dangling symlinks).
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(mut f) => {
                let guard = CurlConfigGuard(path);
                f.write_all(cfg.as_bytes())
                    .map_err(|e| format!("Failed to write curl config: {}", e))?;
                return Ok(guard);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Failed to create curl config: {}", e)),
        }
    }
    Err("Failed to allocate unique temporary curl config file".to_string())
}

fn execute_via_system_curl(
    req: &HttpRequestSpec,
    policy: &NetworkPolicy,
    opts: &HttpExecutionOptions,
    redirects: u8,
) -> Result<HttpResponseData, String> {
    if redirects > 5 {
        return Err("Too many HTTP redirects".to_string());
    }
    let trimmed_url = req.url.trim();
    if trimmed_url.contains(['\r', '\n', '\0']) {
        return Err("Unsupported or invalid HTTP(S) URL".to_string());
    }
    let current_parsed = ParsedHttpUrl::parse(trimmed_url)?;
    let canonical_url = current_parsed.canonical_url();
    if req.method.contains(['\r', '\n', '\0', ' ', '\t']) {
        return Err("Invalid HTTP method".to_string());
    }
    for (k, v) in &req.headers {
        if k.contains(['\r', '\n', '\0', ':']) || v.contains(['\r', '\n', '\0']) {
            return Err("Invalid HTTP header containing control characters".to_string());
        }
    }

    let curl_bin = resolve_system_curl_path();
    let secs = ((req.timeout_ms as f64) / 1000.0).ceil().max(2.0) as u32;
    // When addresses are pinned (e.g. SSRF-hardened plugin webhooks), bypass proxies so
    // curl connects directly to the pre-validated IP via `--resolve` rather than delegating DNS.
    let proxy_url = if opts.pinned_addrs.is_empty() {
        policy
            .effective_proxy_for_url(&canonical_url, None)
            .map(|p| p.to_url_string())
    } else {
        None
    };
    let cfg_guard = write_private_curl_config(&canonical_url, proxy_url.as_deref(), &req.headers)?;

    let mut cmd = Command::new(&curl_bin);
    cmd.args([
        "-sS",
        "-g",
        "-i",
        "--http1.1",
        "--proto",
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
    cmd.arg("-K").arg(&cfg_guard.0);
    if !opts.pinned_addrs.is_empty() {
        cmd.args(["--noproxy", "*"]);
        for addr in &opts.pinned_addrs {
            cmd.arg("--resolve").arg(format_curl_resolve_arg(
                &current_parsed.host,
                current_parsed.port,
                addr.ip(),
            ));
        }
    }
    if !req.body.is_empty() {
        cmd.args(["--data-binary", "@-"]);
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to invoke {}: {}", curl_bin.display(), e))?;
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

    let stderr_reader = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.take(65_536).read_to_end(&mut buf);
            buf
        })
    });
    let mut stdout_buf = Vec::new();
    let mut exceeded = false;
    if let Some(stdout) = child.stdout.take() {
        let mut limited = stdout.take((MAX_CURL_RESPONSE_BYTES + 1) as u64);
        limited
            .read_to_end(&mut stdout_buf)
            .map_err(|e| format!("Failed to read curl stdout: {}", e))?;
        if stdout_buf.len() > MAX_CURL_RESPONSE_BYTES {
            exceeded = true;
            let _ = child.kill();
        }
    }
    let stderr_buf = stderr_reader
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let status = child
        .wait()
        .map_err(|e| format!("curl execution failed: {}", e))?;
    if let Some(handle) = body_writer {
        let _ = handle.join();
    }
    if exceeded {
        return Err(format!(
            "HTTP response exceeded {} byte limit",
            MAX_CURL_RESPONSE_BYTES
        ));
    }
    let output = std::process::Output {
        status,
        stdout: stdout_buf,
        stderr: stderr_buf,
    };
    if !output.status.success() && output.stdout.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "HTTPS request failed".to_string()
        } else {
            err
        });
    }

    let resp = parse_final_http_response(&output.stdout)?;
    if opts.follow_redirects && matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
        if let Some(loc) = resp.header("location") {
            let next_req = build_curl_redirect_request(req, &current_parsed, resp.status, loc)?;
            let next_opts = HttpExecutionOptions {
                follow_redirects: opts.follow_redirects,
                pinned_addrs: Vec::new(),
            };
            return execute_via_system_curl(&next_req, policy, &next_opts, redirects + 1);
        }
    }
    Ok(resp)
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
    if (loc.len() >= 7 && loc[..7].eq_ignore_ascii_case("http://"))
        || (loc.len() >= 8 && loc[..8].eq_ignore_ascii_case("https://"))
    {
        return loc.to_string();
    }
    if let Some((scheme, rest)) = base.split_once("://") {
        let scheme_lower = scheme.to_ascii_lowercase();
        if loc.starts_with("//") {
            return format!("{}:{}", scheme_lower, loc);
        }
        let authority = match rest.find(['/', '?', '#']) {
            Some(idx) => &rest[..idx],
            None => rest,
        };
        if loc.starts_with('/') {
            return format!("{}://{}{}", scheme_lower, authority, loc);
        }
        let base_no_query = match base.find(['?', '#']) {
            Some(idx) => &base[..idx],
            None => base,
        };
        let scheme_end = scheme.len() + 3;
        let base_dir = if let Some(rel_slash) = base_no_query[scheme_end..].rfind('/') {
            &base_no_query[..scheme_end + rel_slash]
        } else {
            base_no_query
        };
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

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn curl_redirect_blocks_https_to_http_downgrade() {
        let req = HttpRequestSpec::get("https://api.example.com/v1")
            .with_header("Authorization", "Bearer secret-tok");
        let parsed = ParsedHttpUrl::parse(&req.url).unwrap();
        let err = build_curl_redirect_request(&req, &parsed, 302, "http://api.example.com/v1")
            .expect_err("HTTPS->HTTP downgrade must be rejected");
        assert!(err.contains("downgrade"));
    }

    #[test]
    fn curl_redirect_strips_sensitive_headers_cross_origin() {
        let req = HttpRequestSpec::get("https://api.example.com/v1")
            .with_header("Authorization", "Bearer secret-tok")
            .with_header("X-Emby-Token", "emby-secret")
            .with_header("X-Emby-Authorization", "MediaBrowser Token=abc")
            .with_header("X-Plex-Token", "plex-secret")
            .with_header("trakt-api-key", "trakt-secret")
            .with_header("Cookie", "sid=123")
            .with_header("User-Agent", "Ferrite/0.3")
            .with_header("Accept", "application/json");
        let parsed = ParsedHttpUrl::parse(&req.url).unwrap();
        let next = build_curl_redirect_request(&req, &parsed, 302, "https://cdn.other.org/v1").unwrap();
        assert_eq!(next.headers.len(), 2);
        assert!(next.headers.iter().any(|(k, _)| k == "Accept"));
        assert!(next.headers.iter().any(|(k, _)| k == "User-Agent"));
    }

    #[test]
    fn curl_redirect_preserves_headers_same_origin() {
        let req = HttpRequestSpec::get("https://api.example.com/v1")
            .with_header("Authorization", "Bearer secret-tok");
        let parsed = ParsedHttpUrl::parse(&req.url).unwrap();
        let next = build_curl_redirect_request(&req, &parsed, 302, "/v2").unwrap();
        assert_eq!(next.headers.len(), 1);
        assert_eq!(next.url, "https://api.example.com/v2");
    }

    #[test]
    fn curl_config_value_escaping_quotes_and_backslashes() {
        assert_eq!(
            escape_curl_config_value(r#"Authorization: Bearer a"b\c"#).unwrap(),
            r#""Authorization: Bearer a\"b\\c""#
        );
    }

    #[test]
    fn curl_config_rejects_control_char_injection() {
        assert!(escape_curl_config_value("http://proxy:8080\noutput = /tmp/pwn").is_err());
        assert!(escape_curl_config_value("http://proxy:8080\r\nurl = file:///etc/passwd").is_err());
        assert!(escape_curl_config_value("Bearer tok\0en").is_err());
        assert!(
            write_private_curl_config(
                "https://example.com/feed",
                Some("http://127.0.0.1:8080\noutput = /tmp/evil"),
                &[]
            )
            .is_err()
        );
    }

    #[test]
    fn curl_config_creates_private_unpredictable_file() {
        let guard = write_private_curl_config(
            "https://example.com/feed?token=topsecret",
            Some("http://127.0.0.1:8080"),
            &[("Authorization".to_string(), "Bearer secret".to_string())],
        )
        .unwrap();
        let content = std::fs::read_to_string(&guard.0).unwrap();
        assert!(content.contains("url = \"https://example.com/feed?token=topsecret\""));
        assert!(content.contains("proxy = \"http://127.0.0.1:8080\""));
        assert!(content.contains("header = \"Authorization: Bearer secret\""));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&guard.0).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let path = guard.0.clone();
        drop(guard);
        assert!(!path.exists(), "temp curl config must be removed on drop");
    }
}
