// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Dual-Stack IPv4/IPv6 Network Policy, HTTP/SOCKS5/SOCKS5h Proxy Connector,
//! and Smart Multi-Route Health & Split-Proxy Router (backed by `rustc-hash` & `base64`).

use rustc_hash::FxHashMap as HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::json::{push_json_opt_str, push_json_str};
use crate::playlist::StreamRoute;

/// IPv4 / IPv6 dual-stack address family selection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IpStackMode {
    /// RFC 8305 Happy Eyeballs: resolves IPv6 (`AAAA`) and IPv4 (`A`), gives IPv6 a 180 ms head start,
    /// then races IPv4 concurrently and returns whichever socket connects first.
    #[default]
    Auto,
    /// Forces `AF_INET` (IPv4-only) DNS selection and socket connections.
    Ipv4Only,
    /// Forces `AF_INET6` (IPv6-only) DNS selection and socket connections.
    Ipv6Only,
    /// Tries all resolved IPv6 addresses sequentially before falling back to IPv4.
    PreferIpv6,
    /// Tries all resolved IPv4 addresses sequentially before falling back to IPv6.
    PreferIpv4,
}

impl IpStackMode {
    pub fn from_code(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ipv4" | "ipv4_only" | "v4" => Self::Ipv4Only,
            "ipv6" | "ipv6_only" | "v6" => Self::Ipv6Only,
            "prefer_ipv6" => Self::PreferIpv6,
            "prefer_ipv4" => Self::PreferIpv4,
            _ => Self::Auto,
        }
    }

    pub fn as_code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ipv4Only => "ipv4_only",
            Self::Ipv6Only => "ipv6_only",
            Self::PreferIpv6 => "prefer_ipv6",
            Self::PreferIpv4 => "prefer_ipv4",
        }
    }

    /// Maps to `libcurl` `CURLOPT_IPRESOLVE` values (`0 = WHATEVER`, `1 = V4`, `2 = V6`).
    pub fn curl_ipresolve_value(self) -> i64 {
        match self {
            Self::Ipv4Only => 1,
            Self::Ipv6Only => 2,
            Self::Auto | Self::PreferIpv6 | Self::PreferIpv4 => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyScheme {
    Http,
    Https,
    Socks5,
    /// `socks5h://` — performs remote hostname DNS resolution on the SOCKS5 server (`ATYP = 0x03`).
    Socks5RemoteDns,
}

impl ProxyScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks5 => "socks5",
            Self::Socks5RemoteDns => "socks5h",
        }
    }
}

/// Controls when traffic uses the configured [`ProxyConfig`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProxyRoutingMode {
    #[default]
    Off,
    /// Routes all non-bypassed playlist, EPG, and media traffic through the proxy.
    All,
    /// Smart Split-Tunneling: connects directly for fast reachable CDNs & LAN addresses,
    /// and automatically routes timed-out, unreachable, or geo-fenced (`401`/`403`/`451`) hosts via proxy.
    Smart,
}

impl ProxyRoutingMode {
    pub fn from_code(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "all" | "global" | "always" | "on" => Self::All,
            "smart" | "auto" | "split" => Self::Smart,
            _ => Self::Off,
        }
    }

    pub fn as_code(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::Smart => "smart",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfig {
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl ProxyConfig {
    /// Parses `http://[user:pass@]host:port`, `https://...`, `socks5://...`, or `socks5h://...`.
    pub fn parse(raw_url: &str) -> Result<Self, String> {
        if raw_url.contains(['\r', '\n', '\0']) {
            return Err("Proxy URL contains forbidden control characters".to_string());
        }
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            return Err("Empty proxy URL".to_string());
        }
        let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("socks5h://") {
            (ProxyScheme::Socks5RemoteDns, r)
        } else if let Some(r) = trimmed.strip_prefix("socks5://") {
            (ProxyScheme::Socks5, r)
        } else if let Some(r) = trimmed.strip_prefix("https://") {
            (ProxyScheme::Https, r)
        } else if let Some(r) = trimmed.strip_prefix("http://") {
            (ProxyScheme::Http, r)
        } else {
            // Default bare `host:port` to HTTP proxy
            (ProxyScheme::Http, trimmed)
        };

        let authority = rest.split('/').next().unwrap_or(rest);
        let (creds_opt, host_port) = match authority.rsplit_once('@') {
            Some((c, hp)) => (Some(c), hp),
            None => (None, authority),
        };

        let (username, password) = match creds_opt {
            Some(c) => match c.split_once(':') {
                Some((u, p)) => (
                    Some(percent_decode(u)),
                    Some(percent_decode(p)),
                ),
                None => (Some(percent_decode(c)), None),
            },
            None => (None, None),
        };

        let (host, port) = split_host_port(host_port, match scheme {
            ProxyScheme::Http => 8080,
            ProxyScheme::Https => 443,
            ProxyScheme::Socks5 | ProxyScheme::Socks5RemoteDns => 1080,
        })?;

        if host.contains(['\r', '\n', '\0'])
            || username.as_deref().is_some_and(|u| u.contains(['\r', '\n', '\0']))
            || password.as_deref().is_some_and(|p| p.contains(['\r', '\n', '\0']))
        {
            return Err("Proxy URL component contains forbidden control characters".to_string());
        }

        Ok(Self {
            scheme,
            host,
            port,
            username,
            password,
        })
    }

    pub fn to_url_string(&self) -> String {
        let host_fmt = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        match (&self.username, &self.password) {
            (Some(u), Some(p)) if !u.is_empty() => {
                format!("{}://{}:{}@{}:{}", self.scheme.as_str(), u, p, host_fmt, self.port)
            }
            (Some(u), None) if !u.is_empty() => {
                format!("{}://{}@{}:{}", self.scheme.as_str(), u, host_fmt, self.port)
            }
            _ => format!("{}://{}:{}", self.scheme.as_str(), host_fmt, self.port),
        }
    }

    pub fn basic_auth_header_value(&self) -> Option<String> {
        let u = self.username.as_deref()?;
        if u.is_empty() {
            return None;
        }
        let p = self.password.as_deref().unwrap_or("");
        let raw = format!("{}:{}", u, p);
        Some(format!("Basic {}", base64_encode(raw.as_bytes())))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkPolicy {
    pub ip_stack: IpStackMode,
    pub smart_routing: bool,
    pub proxy_mode: ProxyRoutingMode,
    pub proxy: Option<ProxyConfig>,
    pub no_proxy_list: Vec<String>,
}

impl Default for NetworkPolicy {
    fn default() -> Self {
        Self {
            ip_stack: IpStackMode::Auto,
            smart_routing: true,
            proxy_mode: ProxyRoutingMode::Off,
            proxy: None,
            no_proxy_list: vec![
                "localhost".to_string(),
                "127.0.0.1".to_string(),
                "::1".to_string(),
                ".local".to_string(),
                ".lan".to_string(),
            ],
        }
    }
}

impl NetworkPolicy {
    pub fn from_settings_fields(
        ip_stack_str: &str,
        smart_routing: bool,
        proxy_mode_str: &str,
        proxy_url_str: &str,
        no_proxy_str: &str,
    ) -> Self {
        let proxy = if proxy_url_str.trim().is_empty() {
            None
        } else {
            ProxyConfig::parse(proxy_url_str).ok()
        };
        let mut no_proxy_list: Vec<String> = no_proxy_str
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if no_proxy_list.is_empty() {
            no_proxy_list = Self::default().no_proxy_list;
        }
        Self {
            ip_stack: IpStackMode::from_code(ip_stack_str),
            smart_routing,
            proxy_mode: if proxy.is_none() {
                ProxyRoutingMode::Off
            } else {
                ProxyRoutingMode::from_code(proxy_mode_str)
            },
            proxy,
            no_proxy_list,
        }
    }

    /// Returns `true` if `host` is a loopback, link-local, RFC 1918 private LAN, multicast,
    /// or matches an explicit `no_proxy` domain suffix.
    pub fn should_bypass_proxy(&self, host: &str) -> bool {
        let clean = host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        if clean.is_empty() || clean == "localhost" {
            return true;
        }
        if let Ok(ip) = clean.parse::<IpAddr>() {
            match ip {
                IpAddr::V4(v4) => {
                    if v4.is_loopback()
                        || v4.is_private()
                        || v4.is_link_local()
                        || v4.is_multicast()
                    {
                        return true;
                    }
                }
                IpAddr::V6(v6) => {
                    if v6.is_loopback()
                        || v6.is_multicast()
                        || (v6.segments()[0] & 0xfe00) == 0xfc00 // Unique Local (fc00::/7)
                        || (v6.segments()[0] & 0xffc0) == 0xfe80 // Link-Local (fe80::/10)
                    {
                        return true;
                    }
                }
            }
        }
        for rule in &self.no_proxy_list {
            if rule == "*" {
                return true;
            }
            let suffix = rule.trim_start_matches('*');
            if clean == suffix.trim_start_matches('.')
                || (suffix.starts_with('.') && clean.ends_with(suffix))
                || clean.ends_with(&format!(".{}", suffix.trim_start_matches('.')))
            {
                return true;
            }
        }
        false
    }

    /// Returns the effective proxy URL for an external HTTP client (`libcurl`, `WinHTTP`, `URLSession`, `OkHttp/Java`)
    /// given `target_url` and optional `SmartRouter` host affinity.
    pub fn effective_proxy_for_url(
        &self,
        target_url: &str,
        router: Option<&SmartRouter>,
    ) -> Option<ProxyConfig> {
        let proxy = self.proxy.as_ref()?;
        let Ok(parsed) = ParsedHttpUrl::parse(target_url) else {
            return None;
        };
        if self.should_bypass_proxy(&parsed.host) {
            return None;
        }
        match self.proxy_mode {
            ProxyRoutingMode::Off => None,
            ProxyRoutingMode::All => Some(proxy.clone()),
            ProxyRoutingMode::Smart => {
                let prefer_proxy = router
                    .map(|r| r.host_prefers_proxy(&parsed.host))
                    .unwrap_or(false);
                if prefer_proxy {
                    Some(proxy.clone())
                } else {
                    None
                }
            }
        }
    }
}

// ============================================================================
// Dual-Stack Happy Eyeballs (RFC 8305) + SOCKS5 (RFC 1928/1929) + HTTP CONNECT
// ============================================================================

#[derive(Debug, Clone)]
pub struct ConnectedSocketInfo {
    pub remote_addr: Option<SocketAddr>,
    pub ip_family: &'static str,
    pub via_proxy: bool,
    pub latency_ms: u64,
}

/// Resolves `host:port` honoring [`IpStackMode`] and races dual-stack IPv6 + IPv4 per RFC 8305 Happy Eyeballs.
pub fn connect_tcp_with_stack(
    host: &str,
    port: u16,
    mode: IpStackMode,
    timeout: Duration,
) -> std::io::Result<(TcpStream, ConnectedSocketInfo)> {
    let start = Instant::now();
    let clean_host = host.trim().trim_start_matches('[').trim_end_matches(']');
    let lookup_target = if clean_host.contains(':') {
        format!("[{}]:{}", clean_host, port)
    } else {
        format!("{}:{}", clean_host, port)
    };

    let all_addrs: Vec<SocketAddr> = lookup_target.to_socket_addrs()?.collect();
    if all_addrs.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("No DNS records resolved for {}", lookup_target),
        ));
    }

    let v6_addrs: Vec<SocketAddr> = all_addrs.iter().copied().filter(|a| a.is_ipv6()).collect();
    let v4_addrs: Vec<SocketAddr> = all_addrs.iter().copied().filter(|a| a.is_ipv4()).collect();

    let ordered: Vec<SocketAddr> = match mode {
        IpStackMode::Ipv4Only => {
            if v4_addrs.is_empty() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AddrNotAvailable,
                    format!("No IPv4 (A) records for {} under ipv4_only policy", clean_host),
                ));
            }
            v4_addrs
        }
        IpStackMode::Ipv6Only => {
            if v6_addrs.is_empty() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AddrNotAvailable,
                    format!("No IPv6 (AAAA) records for {} under ipv6_only policy", clean_host),
                ));
            }
            v6_addrs
        }
        IpStackMode::PreferIpv6 => {
            let mut out = v6_addrs;
            out.extend(v4_addrs);
            out
        }
        IpStackMode::PreferIpv4 => {
            let mut out = v4_addrs;
            out.extend(v6_addrs);
            out
        }
        IpStackMode::Auto => {
            // RFC 8305 Happy Eyeballs: if both IPv6 and IPv4 exist, stagger-race top IPv6 vs top IPv4!
            if let (Some(&first_v6), Some(&first_v4)) = (v6_addrs.first(), v4_addrs.first()) {
                if let Ok((stream, winner)) =
                    race_happy_eyeballs_pair(first_v6, first_v4, timeout)
                {
                    let fam = if winner.is_ipv6() { "IPv6" } else { "IPv4" };
                    return Ok((
                        stream,
                        ConnectedSocketInfo {
                            remote_addr: Some(winner),
                            ip_family: fam,
                            via_proxy: false,
                            latency_ms: start.elapsed().as_millis() as u64,
                        },
                    ));
                }
            }
            // Interleave remaining V6 / V4 candidates
            let mut interleaved = Vec::with_capacity(v6_addrs.len() + v4_addrs.len());
            let max_len = v6_addrs.len().max(v4_addrs.len());
            for i in 0..max_len {
                if let Some(&a6) = v6_addrs.get(i) {
                    interleaved.push(a6);
                }
                if let Some(&a4) = v4_addrs.get(i) {
                    interleaved.push(a4);
                }
            }
            interleaved
        }
    };

    let mut last_err = None;
    let per_addr_timeout = if ordered.len() > 1 {
        (timeout / (ordered.len() as u32)).max(Duration::from_millis(400))
    } else {
        timeout
    };

    for addr in ordered {
        match TcpStream::connect_timeout(&addr, per_addr_timeout) {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                let fam = if addr.is_ipv6() { "IPv6" } else { "IPv4" };
                return Ok((
                    s,
                    ConnectedSocketInfo {
                        remote_addr: Some(addr),
                        ip_family: fam,
                        via_proxy: false,
                        latency_ms: start.elapsed().as_millis() as u64,
                    },
                ));
            }
            Err(e) => last_err = Some(e),
        }
    }

    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::TimedOut, "Connection timed out")
    }))
}

fn race_happy_eyeballs_pair(
    v6_addr: SocketAddr,
    v4_addr: SocketAddr,
    timeout: Duration,
) -> std::io::Result<(TcpStream, SocketAddr)> {
    let (tx, rx) = mpsc::channel::<std::io::Result<(TcpStream, SocketAddr)>>();
    let tx6 = tx.clone();
    thread::spawn(move || {
        let res = TcpStream::connect_timeout(&v6_addr, timeout).map(|s| {
            let _ = s.set_nodelay(true);
            (s, v6_addr)
        });
        let _ = tx6.send(res);
    });

    // Give IPv6 a 180 ms RFC 8305 head start
    match rx.recv_timeout(Duration::from_millis(180)) {
        Ok(Ok(win)) => return Ok(win),
        Ok(Err(_)) => {
            // IPv6 failed fast -> connect IPv4 immediately on current thread
            let s4 = TcpStream::connect_timeout(&v4_addr, timeout)?;
            let _ = s4.set_nodelay(true);
            return Ok((s4, v4_addr));
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            // IPv6 still pending -> launch IPv4 concurrently
            let tx4 = tx;
            thread::spawn(move || {
                let res = TcpStream::connect_timeout(&v4_addr, timeout).map(|s| {
                    let _ = s.set_nodelay(true);
                    (s, v4_addr)
                });
                let _ = tx4.send(res);
            });
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {}
    }

    let mut last_err = None;
    for _ in 0..2 {
        match rx.recv_timeout(timeout) {
            Ok(Ok(win)) => return Ok(win),
            Ok(Err(e)) => last_err = Some(e),
            Err(_) => break,
        }
    }
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::TimedOut, "Happy Eyeballs timed out")
    }))
}

/// Establishes an RFC 1928 / RFC 1929 SOCKS5 or SOCKS5h TCP tunnel to `target_host:target_port`.
pub fn connect_via_socks5(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
    ip_mode: IpStackMode,
    timeout: Duration,
) -> std::io::Result<(TcpStream, ConnectedSocketInfo)> {
    let start = Instant::now();
    let (mut stream, proxy_info) =
        connect_tcp_with_stack(&proxy.host, proxy.port, ip_mode, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let has_auth = proxy
        .username
        .as_deref()
        .map_or(false, |u| !u.is_empty());

    if has_auth {
        stream.write_all(&[0x05, 0x02, 0x00, 0x02])?;
    } else {
        stream.write_all(&[0x05, 0x01, 0x00])?;
    }

    let mut method_resp = [0u8; 2];
    stream.read_exact(&mut method_resp)?;
    if method_resp[0] != 0x05 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Invalid SOCKS5 greeting version",
        ));
    }

    match method_resp[1] {
        0x00 => {}
        0x02 => {
            // RFC 1929 Username/Password Subnegotiation
            let user = proxy.username.as_deref().unwrap_or("").as_bytes();
            let pass = proxy.password.as_deref().unwrap_or("").as_bytes();
            if user.len() > 255 || pass.len() > 255 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "SOCKS5 credentials exceed 255 bytes",
                ));
            }
            let mut auth_pkt = Vec::with_capacity(3 + user.len() + pass.len());
            auth_pkt.push(0x01);
            auth_pkt.push(user.len() as u8);
            auth_pkt.extend_from_slice(user);
            auth_pkt.push(pass.len() as u8);
            auth_pkt.extend_from_slice(pass);
            stream.write_all(&auth_pkt)?;

            let mut auth_resp = [0u8; 2];
            stream.read_exact(&mut auth_resp)?;
            if auth_resp[1] != 0x00 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "SOCKS5 username/password authentication rejected",
                ));
            }
        }
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "SOCKS5 server rejected authentication methods",
            ));
        }
    }

    let clean_host = target_host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let mut req = Vec::with_capacity(32 + clean_host.len());
    req.extend_from_slice(&[0x05, 0x01, 0x00]); // VER=5, CMD=CONNECT, RSV=0

    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                req.push(0x01);
                req.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                req.push(0x04);
                req.extend_from_slice(&v6.octets());
            }
        }
    } else if proxy.scheme == ProxyScheme::Socks5 {
        // Local DNS resolution before SOCKS5 connect (honoring IpStackMode!)
        let lookup = format!("{}:{}", clean_host, target_port);
        let resolved: Vec<SocketAddr> = lookup.to_socket_addrs()?.collect();
        let pick = match ip_mode {
            IpStackMode::Ipv4Only => resolved.iter().find(|a| a.is_ipv4()),
            IpStackMode::Ipv6Only => resolved.iter().find(|a| a.is_ipv6()),
            _ => resolved.first(),
        };
        if let Some(addr) = pick {
            match addr.ip() {
                IpAddr::V4(v4) => {
                    req.push(0x01);
                    req.extend_from_slice(&v4.octets());
                }
                IpAddr::V6(v6) => {
                    req.push(0x04);
                    req.extend_from_slice(&v6.octets());
                }
            }
        } else {
            let hb = clean_host.as_bytes();
            if hb.len() > 255 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "SOCKS5 target hostname exceeds 255 bytes",
                ));
            }
            req.push(0x03);
            req.push(hb.len() as u8);
            req.extend_from_slice(hb);
        }
    } else {
        // `socks5h://` remote DNS resolution (`ATYP = 0x03`)
        let hb = clean_host.as_bytes();
        if hb.len() > 255 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "SOCKS5 target hostname exceeds 255 bytes",
            ));
        }
        req.push(0x03);
        req.push(hb.len() as u8);
        req.extend_from_slice(hb);
    }

    req.extend_from_slice(&target_port.to_be_bytes());
    stream.write_all(req.as_slice())?;

    let mut hdr = [0u8; 4];
    stream.read_exact(&mut hdr)?;
    if hdr[0] != 0x05 || hdr[1] != 0x00 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            format!("SOCKS5 CONNECT failed with reply code 0x{:02X}", hdr[1]),
        ));
    }

    // Drain BND.ADDR + BND.PORT
    match hdr[3] {
        0x01 => {
            let mut rest = [0u8; 6];
            stream.read_exact(&mut rest)?;
        }
        0x04 => {
            let mut rest = [0u8; 18];
            stream.read_exact(&mut rest)?;
        }
        0x03 => {
            let mut dlen = [0u8; 1];
            stream.read_exact(&mut dlen)?;
            let mut rest = vec![0u8; (dlen[0] as usize) + 2];
            stream.read_exact(&mut rest)?;
        }
        _ => {}
    }

    Ok((
        stream,
        ConnectedSocketInfo {
            remote_addr: proxy_info.remote_addr,
            ip_family: proxy_info.ip_family,
            via_proxy: true,
            latency_ms: start.elapsed().as_millis() as u64,
        },
    ))
}

/// Establishes an HTTP `CONNECT` tunnel through an HTTP proxy.
pub fn connect_via_http_connect_proxy(
    proxy: &ProxyConfig,
    target_host: &str,
    target_port: u16,
    ip_mode: IpStackMode,
    timeout: Duration,
) -> std::io::Result<(TcpStream, ConnectedSocketInfo)> {
    if target_host.contains(['\r', '\n', '\0', ' ', '\t']) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Invalid target host in HTTP CONNECT",
        ));
    }
    if matches!(proxy.scheme, ProxyScheme::Https) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "HTTPS proxy CONNECT requires a TLS-capable transport; refusing plaintext Proxy-Authorization transmission",
        ));
    }
    let start = Instant::now();
    let (mut stream, proxy_info) =
        connect_tcp_with_stack(&proxy.host, proxy.port, ip_mode, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let host_fmt = if target_host.contains(':') && !target_host.starts_with('[') {
        format!("[{}]:{}", target_host, target_port)
    } else {
        format!("{}:{}", target_host, target_port)
    };

    let mut req = format!(
        "CONNECT {} HTTP/1.1\r\nHost: {}\r\nProxy-Connection: Keep-Alive\r\n",
        host_fmt, host_fmt
    );
    if let Some(auth) = proxy.basic_auth_header_value() {
        req.push_str("Proxy-Authorization: ");
        req.push_str(&auth);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes())?;

    let mut resp_buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while resp_buf.len() < 8192 {
        stream.read_exact(&mut byte)?;
        resp_buf.push(byte[0]);
        if resp_buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    if !resp_buf.ends_with(b"\r\n\r\n") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "HTTP CONNECT proxy response headers exceeded 8192-byte limit",
        ));
    }
    let header_text = String::from_utf8_lossy(&resp_buf);
    let first_line = header_text.lines().next().unwrap_or("");
    let status_code = first_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(502);
    if !(200..300).contains(&status_code) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            format!("HTTP CONNECT proxy returned status {}", status_code),
        ));
    }

    Ok((
        stream,
        ConnectedSocketInfo {
            remote_addr: proxy_info.remote_addr,
            ip_family: proxy_info.ip_family,
            via_proxy: true,
            latency_ms: start.elapsed().as_millis() as u64,
        },
    ))
}

/// Connects a TCP transport stream to `target_host:target_port` applying [`NetworkPolicy`]
/// (direct dual-stack Happy Eyeballs, SOCKS5/SOCKS5h, HTTP CONNECT, or Smart fallback!).
pub fn connect_stream_with_policy(
    target_host: &str,
    target_port: u16,
    policy: &NetworkPolicy,
    router: Option<&SmartRouter>,
    timeout: Duration,
) -> std::io::Result<(TcpStream, ConnectedSocketInfo)> {
    let bypass = policy.should_bypass_proxy(target_host);
    let proxy_opt = if bypass { None } else { policy.proxy.as_ref() };

    let connect_via_cfg = |p: &ProxyConfig| -> std::io::Result<(TcpStream, ConnectedSocketInfo)> {
        match p.scheme {
            ProxyScheme::Socks5 | ProxyScheme::Socks5RemoteDns => {
                connect_via_socks5(p, target_host, target_port, policy.ip_stack, timeout)
            }
            ProxyScheme::Http => connect_via_http_connect_proxy(
                p,
                target_host,
                target_port,
                policy.ip_stack,
                timeout,
            ),
            ProxyScheme::Https => Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "HTTPS proxy is not supported on raw plaintext TCP streams; use HTTP/SOCKS5 proxy or system TLS client",
            )),
        }
    };

    match (policy.proxy_mode, proxy_opt) {
        (ProxyRoutingMode::All, Some(p)) => connect_via_cfg(p),
        (ProxyRoutingMode::Smart, Some(p)) => {
            let prefer_proxy = router
                .map(|r| r.host_prefers_proxy(target_host))
                .unwrap_or(false);
            if prefer_proxy {
                match connect_via_cfg(p) {
                    Ok(ok) => {
                        if let Some(r) = router {
                            r.record_host_result(target_host, true, ok.1.latency_ms, true, ok.1.ip_family);
                        }
                        Ok(ok)
                    }
                    Err(e) => {
                        // Proxy failed -> try direct fallback
                        let direct = connect_tcp_with_stack(target_host, target_port, policy.ip_stack, timeout)?;
                        if let Some(r) = router {
                            r.record_host_result(target_host, true, direct.1.latency_ms, false, direct.1.ip_family);
                        }
                        let _ = e;
                        Ok(direct)
                    }
                }
            } else {
                // Try direct first with tighter timeout, automatically fail over to proxy if blocked/slow!
                let direct_budget = timeout.min(Duration::from_millis(1_800));
                match connect_tcp_with_stack(target_host, target_port, policy.ip_stack, direct_budget) {
                    Ok(ok) => {
                        if let Some(r) = router {
                            r.record_host_result(target_host, true, ok.1.latency_ms, false, ok.1.ip_family);
                        }
                        Ok(ok)
                    }
                    Err(_) => {
                        let proxied = connect_via_cfg(p)?;
                        if let Some(r) = router {
                            r.record_host_result(target_host, true, proxied.1.latency_ms, true, proxied.1.ip_family);
                        }
                        Ok(proxied)
                    }
                }
            }
        }
        _ => {
            let res = connect_tcp_with_stack(target_host, target_port, policy.ip_stack, timeout);
            if let (Ok((_, ref info)), Some(r)) = (&res, router) {
                r.record_host_result(target_host, true, info.latency_ms, false, info.ip_family);
            } else if let (Err(_), Some(r)) = (&res, router) {
                r.record_host_result(target_host, false, timeout.as_millis() as u64, false, "—");
            }
            res
        }
    }
}

// ============================================================================
// Smart Multi-Route Health Scorer, Latency Prober & Failover Engine
// ============================================================================

#[derive(Debug, Clone)]
pub struct RouteHealthEntry {
    pub ewma_latency_ms: f64,
    pub consecutive_failures: u32,
    pub total_successes: u64,
    pub prefer_proxy: bool,
    pub last_ip_family: &'static str,
}

impl Default for RouteHealthEntry {
    fn default() -> Self {
        Self {
            ewma_latency_ms: 250.0,
            consecutive_failures: 0,
            total_successes: 0,
            prefer_proxy: false,
            last_ip_family: "Auto",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SmartRouteSelection {
    pub selected_index: usize,
    pub url: String,
    pub via_proxy: bool,
    pub proxy_url: Option<String>,
    pub ip_family: &'static str,
    pub latency_ms: u64,
}

impl SmartRouteSelection {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"selectedIndex\":");
        out.push_str(&self.selected_index.to_string());
        out.push_str(",\"url\":");
        push_json_str(out, &self.url);
        out.push_str(",\"viaProxy\":");
        out.push_str(if self.via_proxy { "true" } else { "false" });
        out.push_str(",\"proxyUrl\":");
        push_json_opt_str(out, self.proxy_url.as_deref());
        out.push_str(",\"ipFamily\":");
        push_json_str(out, self.ip_family);
        out.push_str(",\"latencyMs\":");
        out.push_str(&self.latency_ms.to_string());
        out.push('}');
    }
}

/// Thread-safe Smart Router tracking CDN host latency, failure penalties, automatic backup route failover,
/// and smart direct-vs-proxy split-tunnel affinity.
#[derive(Clone, Default)]
pub struct SmartRouter {
    hosts: Arc<Mutex<HashMap<String, RouteHealthEntry>>>,
    urls: Arc<Mutex<HashMap<String, RouteHealthEntry>>>,
}

impl SmartRouter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn host_prefers_proxy(&self, host: &str) -> bool {
        let key = host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        self.hosts
            .lock()
            .ok()
            .and_then(|g| g.get(&key).map(|e| e.prefer_proxy))
            .unwrap_or(false)
    }

    pub fn record_host_result(
        &self,
        host: &str,
        success: bool,
        latency_ms: u64,
        used_proxy: bool,
        ip_family: &'static str,
    ) {
        let key = host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        if let Ok(mut guard) = self.hosts.lock() {
            let entry = guard.entry(key).or_default();
            if success {
                entry.consecutive_failures = 0;
                entry.total_successes += 1;
                let sample = (latency_ms as f64).max(1.0);
                entry.ewma_latency_ms = if entry.total_successes == 1 {
                    sample
                } else {
                    entry.ewma_latency_ms * 0.65 + sample * 0.35
                };
                entry.prefer_proxy = used_proxy;
                if ip_family != "—" {
                    entry.last_ip_family = ip_family;
                }
            } else {
                entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
                entry.ewma_latency_ms = (entry.ewma_latency_ms + 800.0).min(15_000.0);
                if !used_proxy {
                    // Direct failed -> flip Smart Proxy affinity so next attempt tries the proxy!
                    entry.prefer_proxy = true;
                }
            }
        }
    }

    pub fn record_route_result(
        &self,
        url: &str,
        success: bool,
        latency_ms: u64,
        used_proxy: bool,
        ip_family: &'static str,
    ) {
        if let Ok(parsed) = ParsedHttpUrl::parse(url) {
            self.record_host_result(&parsed.host, success, latency_ms, used_proxy, ip_family);
        }
        if let Ok(mut guard) = self.urls.lock() {
            let entry = guard.entry(url.to_string()).or_default();
            if success {
                entry.consecutive_failures = 0;
                entry.total_successes += 1;
                let sample = (latency_ms as f64).max(1.0);
                entry.ewma_latency_ms = if entry.total_successes == 1 {
                    sample
                } else {
                    entry.ewma_latency_ms * 0.65 + sample * 0.35
                };
                entry.prefer_proxy = used_proxy;
                if ip_family != "—" {
                    entry.last_ip_family = ip_family;
                }
            } else {
                entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
                entry.ewma_latency_ms = (entry.ewma_latency_ms + 900.0).min(15_000.0);
                if !used_proxy {
                    entry.prefer_proxy = true;
                }
            }
        }
    }

    /// Computes a lower-is-better routing cost score for a candidate stream URL.
    pub fn route_cost_score(&self, url: &str, preferred_index_bonus: bool) -> f64 {
        let mut cost = if preferred_index_bonus { 0.0 } else { 35.0 };
        if let Ok(guard) = self.urls.lock() {
            if let Some(e) = guard.get(url) {
                cost += e.ewma_latency_ms + f64::from(e.consecutive_failures) * 2_500.0;
                return cost;
            }
        }
        if let Ok(parsed) = ParsedHttpUrl::parse(url) {
            let key = parsed.host.to_ascii_lowercase();
            if let Ok(guard) = self.hosts.lock() {
                if let Some(e) = guard.get(&key) {
                    cost += e.ewma_latency_ms + f64::from(e.consecutive_failures) * 2_000.0;
                    return cost;
                }
            }
        }
        cost + 250.0
    }

    /// Ranks `routes` indices from best (lowest cost/latency, zero recent failures) to worst.
    pub fn rank_route_indices(&self, routes: &[StreamRoute], preferred_idx: usize) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..routes.len()).collect();
        indices.sort_by(|&a, &b| {
            let ca = self.route_cost_score(&routes[a].url, a == preferred_idx);
            let cb = self.route_cost_score(&routes[b].url, b == preferred_idx);
            ca.partial_cmp(&cb).unwrap_or(std::cmp::Ordering::Equal)
        });
        indices
    }

    /// Marks `failed_idx` as unhealthy and selects the best remaining failover route index!
    pub fn next_failover_route(
        &self,
        routes: &[StreamRoute],
        failed_idx: usize,
    ) -> Option<usize> {
        if let Some(failed) = routes.get(failed_idx) {
            self.record_route_result(&failed.url, false, 3_000, false, "—");
        }
        if routes.len() <= 1 {
            return None;
        }
        let ranked = self.rank_route_indices(routes, failed_idx);
        ranked.into_iter().find(|&idx| idx != failed_idx)
    }

    /// Probes candidate `routes` according to [`NetworkPolicy`] (measuring TCP / SOCKS5 / HTTP handshake
    /// and HTTP status on plain HTTP endpoints) and returns the optimal [`SmartRouteSelection`].
    pub fn select_and_probe_route(
        &self,
        routes: &[StreamRoute],
        preferred_idx: usize,
        policy: &NetworkPolicy,
        probe_timeout_ms: u64,
    ) -> Option<SmartRouteSelection> {
        if routes.is_empty() {
            return None;
        }
        let clamped_pref = preferred_idx.min(routes.len() - 1);
        if !policy.smart_routing {
            let r = &routes[clamped_pref];
            let proxy_cfg = policy.effective_proxy_for_url(&r.url, Some(self));
            return Some(SmartRouteSelection {
                selected_index: clamped_pref,
                url: r.url.clone(),
                via_proxy: proxy_cfg.is_some(),
                proxy_url: proxy_cfg.map(|p| p.to_url_string()),
                ip_family: policy.ip_stack.as_code(),
                latency_ms: 0,
            });
        }

        let ranked = self.rank_route_indices(routes, clamped_pref);
        let budget = Duration::from_millis(probe_timeout_ms.clamp(150, 5_000));

        // Probe up to 3 top-ranked candidate routes in parallel and pick the fastest healthy responder!
        let probe_candidates: Vec<usize> = ranked.iter().copied().take(3).collect();
        let (tx, rx) = mpsc::channel::<(usize, std::io::Result<ConnectedSocketInfo>)>();

        for idx in probe_candidates.iter().copied() {
            let url = routes[idx].url.clone();
            let pol = policy.clone();
            let rtr = self.clone();
            let tx_c = tx.clone();
            thread::spawn(move || {
                let res = probe_single_stream_url(&url, &pol, &rtr, budget);
                let _ = tx_c.send((idx, res));
            });
        }
        drop(tx);

        let mut best: Option<SmartRouteSelection> = None;
        for _ in 0..probe_candidates.len() {
            let Ok((idx, res)) = rx.recv_timeout(budget + Duration::from_millis(120)) else {
                break;
            };
            match res {
                Ok(info) => {
                    self.record_route_result(
                        &routes[idx].url,
                        true,
                        info.latency_ms,
                        info.via_proxy,
                        info.ip_family,
                    );
                    let proxy_url = if info.via_proxy {
                        policy.proxy.as_ref().map(|p| p.to_url_string())
                    } else {
                        None
                    };
                    let sel = SmartRouteSelection {
                        selected_index: idx,
                        url: routes[idx].url.clone(),
                        via_proxy: info.via_proxy,
                        proxy_url,
                        ip_family: info.ip_family,
                        latency_ms: info.latency_ms,
                    };
                    let replace = match &best {
                        None => true,
                        Some(cur) => sel.latency_ms + 25 < cur.latency_ms,
                    };
                    if replace {
                        best = Some(sel);
                    }
                    // Fast-path: if primary route responded under 120 ms, return immediately without waiting for slower mirrors!
                    if idx == clamped_pref && info.latency_ms <= 120 {
                        return best;
                    }
                }
                Err(_) => {
                    self.record_route_result(&routes[idx].url, false, probe_timeout_ms, false, "—");
                }
            }
        }

        best.or_else(|| {
            let fallback_idx = *ranked.first().unwrap_or(&clamped_pref);
            let proxy_cfg = policy.effective_proxy_for_url(&routes[fallback_idx].url, Some(self));
            Some(SmartRouteSelection {
                selected_index: fallback_idx,
                url: routes[fallback_idx].url.clone(),
                via_proxy: proxy_cfg.is_some(),
                proxy_url: proxy_cfg.map(|p| p.to_url_string()),
                ip_family: policy.ip_stack.as_code(),
                latency_ms: 0,
            })
        })
    }
}

fn probe_single_stream_url(
    url: &str,
    policy: &NetworkPolicy,
    router: &SmartRouter,
    timeout: Duration,
) -> std::io::Result<ConnectedSocketInfo> {
    if url.starts_with("udp://") || url.starts_with("rtp://") {
        return Ok(ConnectedSocketInfo {
            remote_addr: None,
            ip_family: policy.ip_stack.as_code(),
            via_proxy: false,
            latency_ms: 1,
        });
    }
    let parsed = ParsedHttpUrl::parse(url)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let (mut sock, mut info) =
        connect_stream_with_policy(&parsed.host, parsed.port, policy, Some(router), timeout)?;

    // For unencrypted `http://`, also check that the upstream doesn't return 403/451/5xx geo-block or dead stream!
    if !parsed.is_https {
        let _ = sock.set_read_timeout(Some(timeout));
        let _ = sock.set_write_timeout(Some(timeout));
        let req = format!(
            "HEAD {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Ferrite/0.2\r\nConnection: close\r\n\r\n",
            parsed.path_and_query, parsed.host
        );
        if sock.write_all(req.as_bytes()).is_ok() {
            let mut buf = [0u8; 128];
            if let Ok(n) = sock.read(&mut buf) {
                if n >= 12 {
                    let head = String::from_utf8_lossy(&buf[..n]);
                    if let Some(code) = head
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .and_then(|c| c.parse::<u16>().ok())
                    {
                        // Note: some live TS servers return 405 Method Not Allowed on HEAD (which proves stream endpoint is alive!),
                        // whereas 401/403/404/451/500..599 indicate blocked or dead route!
                        if matches!(code, 401 | 403 | 404 | 451 | 500..=599) {
                            if !info.via_proxy
                                && policy.proxy_mode == ProxyRoutingMode::Smart
                                && policy.proxy.is_some()
                                && !policy.should_bypass_proxy(&parsed.host)
                            {
                                // Geo-fenced (403/451) on direct! Automatically retry via proxy right now!
                                router.record_host_result(&parsed.host, false, info.latency_ms, false, info.ip_family);
                                let (_, proxied_info) = connect_stream_with_policy(
                                    &parsed.host,
                                    parsed.port,
                                    policy,
                                    Some(router),
                                    timeout,
                                )?;
                                info = proxied_info;
                            } else {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::PermissionDenied,
                                    format!("Upstream HTTP {}", code),
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(info)
}

#[derive(Debug, Clone)]
pub struct ParsedHttpUrl {
    pub is_https: bool,
    pub userinfo: Option<String>,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

impl ParsedHttpUrl {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.contains(['\r', '\n', '\0', ' ', '\t']) {
            return Err("Invalid control or whitespace character in HTTP URL".to_string());
        }
        let (is_https, rest) = if trimmed
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        {
            (true, &trimmed[8..])
        } else if trimmed
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        {
            (false, &trimmed[7..])
        } else {
            return Err(format!("Unsupported HTTP URL: {}", raw));
        };

        // Strip any URL fragment before parsing authority/path so `#@host` cannot spoof authority.
        let before_frag = match rest.find('#') {
            Some(idx) => &rest[..idx],
            None => rest,
        };

        // RFC 3986: authority terminates at the earliest of '/', '?', or end-of-string.
        let delim = before_frag.find(['/', '?']);
        let (authority, path_q) = match delim {
            Some(idx) if before_frag.as_bytes()[idx] == b'/' => {
                (&before_frag[..idx], before_frag[idx..].to_string())
            }
            Some(idx) => (&before_frag[..idx], format!("/{}", &before_frag[idx..])),
            None => (before_frag, "/".to_string()),
        };

        if authority.contains('\\') {
            return Err("Backslash not permitted in HTTP URL authority".to_string());
        }

        let (userinfo, host_port) = match authority.rsplit_once('@') {
            Some((ui, hp)) => (Some(ui.to_string()), hp),
            None => (None, authority),
        };
        if host_port.contains(['/', '?', '#', '@', '\\']) {
            return Err("Invalid character in HTTP URL host".to_string());
        }
        let (host, port) = split_host_port(host_port, if is_https { 443 } else { 80 })?;

        Ok(Self {
            is_https,
            userinfo,
            host,
            port,
            path_and_query: path_q,
        })
    }

    pub fn has_userinfo(&self) -> bool {
        self.userinfo.is_some()
    }

    /// Reconstructs a canonical RFC 3986 URL matching the exact parsed scheme, host, port, and path.
    pub fn canonical_url(&self) -> String {
        let scheme = if self.is_https { "https" } else { "http" };
        let default_port = if self.is_https { 443 } else { 80 };
        let host_fmt = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let mut out = format!("{}://", scheme);
        if let Some(ref ui) = self.userinfo {
            out.push_str(ui);
            out.push('@');
        }
        out.push_str(&host_fmt);
        if self.port != default_port {
            out.push(':');
            out.push_str(&self.port.to_string());
        }
        if !self.path_and_query.starts_with('/') {
            out.push('/');
        }
        out.push_str(&self.path_and_query);
        out
    }
}

pub fn split_host_port(host_port: &str, default_port: u16) -> Result<(String, u16), String> {
    let trimmed = host_port.trim();
    if trimmed.is_empty() {
        return Err("Missing host".to_string());
    }
    if let Some(after_bracket) = trimmed.strip_prefix('[') {
        let Some((v6_host, rem)) = after_bracket.split_once(']') else {
            return Err(format!("Unclosed IPv6 bracket in '{}'", host_port));
        };
        let port = if let Some(p_str) = rem.strip_prefix(':') {
            p_str
                .parse::<u16>()
                .map_err(|_| format!("Invalid port in '{}'", host_port))?
        } else {
            default_port
        };
        return Ok((v6_host.to_string(), port));
    }

    if let Some((h, p_str)) = trimmed.rsplit_once(':') {
        if !h.contains(':') {
            let port = p_str
                .parse::<u16>()
                .map_err(|_| format!("Invalid port in '{}'", host_port))?;
            return Ok((h.to_string(), port));
        }
    }

    Ok((trimmed.to_string(), default_port))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn base64_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn malformed_unicode_schemes_are_rejected() {
        assert!(ParsedHttpUrl::parse("123456世界").is_err());
        assert!(ParsedHttpUrl::parse("http://例子.tv/").is_ok());
    }

    #[test]
    fn proxy_url_parsing_no_proxy_bypass_and_ipv6_brackets_work() {
        let p = ProxyConfig::parse("socks5h://alice:s3cr3t@proxy.example.com:1080").unwrap();
        assert_eq!(p.scheme, ProxyScheme::Socks5RemoteDns);
        assert_eq!(p.host, "proxy.example.com");
        assert_eq!(p.port, 1080);
        assert_eq!(p.username.as_deref(), Some("alice"));
        assert_eq!(p.password.as_deref(), Some("s3cr3t"));

        let p6 = ProxyConfig::parse("http://[::1]:8888").unwrap();
        assert_eq!(p6.host, "::1");
        assert_eq!(p6.port, 8888);
        assert_eq!(p6.to_url_string(), "http://[::1]:8888");

        let pol = NetworkPolicy::from_settings_fields(
            "auto",
            true,
            "all",
            "socks5h://127.0.0.1:1080",
            "localhost,.internal.tv,hk-direct.example",
        );
        assert!(pol.should_bypass_proxy("192.168.1.50"));
        assert!(pol.should_bypass_proxy("239.255.255.250"));
        assert!(pol.should_bypass_proxy("[fe80::1]"));
        assert!(pol.should_bypass_proxy("cdn.internal.tv"));
        assert!(!pol.should_bypass_proxy("global-iptv.example.net"));
    }

    #[test]
    fn socks5_rfc1928_rfc1929_tunnel_and_smart_router_failover_work() {
        // 1. Spin up a local mock HTTP stream server (CDN #2 healthy) and a mock geo-blocked server (CDN #1 403)
        let blocked_srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let blocked_port = blocked_srv.local_addr().unwrap().port();
        thread::spawn(move || {
            for conn in blocked_srv.incoming().flatten() {
                let mut c = conn;
                let mut buf = [0u8; 256];
                let _ = c.read(&mut buf);
                let _ = c.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
            }
        });

        let healthy_srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let healthy_port = healthy_srv.local_addr().unwrap().port();
        thread::spawn(move || {
            for conn in healthy_srv.incoming().flatten() {
                let mut c = conn;
                let mut buf = [0u8; 256];
                let _ = c.read(&mut buf);
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\n\r\n");
            }
        });

        // 2. Verify SmartRouter probes both routes, penalizes the 403 route, and selects the 200 OK backup route!
        let router = SmartRouter::new();
        let routes = vec![
            StreamRoute {
                url: format!("http://127.0.0.1:{}/live.ts", blocked_port),
                label: Some("CDN-1 Blocked".to_string()),
                user_agent: None,
                referer: None,
            },
            StreamRoute {
                url: format!("http://127.0.0.1:{}/live.ts", healthy_port),
                label: Some("CDN-2 Healthy".to_string()),
                user_agent: None,
                referer: None,
            },
        ];
        let pol = NetworkPolicy::from_settings_fields("ipv4_only", true, "off", "", "");
        let selected = router
            .select_and_probe_route(&routes, 0, &pol, 1_000)
            .expect("smart route selection");
        assert_eq!(selected.selected_index, 1);
        assert_eq!(selected.ip_family, "IPv4");

        // 3. Spin up an in-process SOCKS5 server with RFC 1929 Username/Password auth and verify tunnel!
        let socks_srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let socks_port = socks_srv.local_addr().unwrap().port();
        thread::spawn(move || {
            if let Ok((mut client, _)) = socks_srv.accept() {
                let mut greet = [0u8; 4];
                client.read_exact(&mut greet).unwrap();
                assert_eq!(greet[0], 0x05);
                client.write_all(&[0x05, 0x02]).unwrap(); // Require username/password auth

                let mut auth_hdr = [0u8; 2];
                client.read_exact(&mut auth_hdr).unwrap();
                let mut u = vec![0u8; auth_hdr[1] as usize];
                client.read_exact(&mut u).unwrap();
                let mut plen = [0u8; 1];
                client.read_exact(&mut plen).unwrap();
                let mut p = vec![0u8; plen[0] as usize];
                client.read_exact(&mut p).unwrap();
                assert_eq!(&u, b"ferrite");
                assert_eq!(&p, b"pass123");
                client.write_all(&[0x01, 0x00]).unwrap(); // Auth OK

                let mut req_hdr = [0u8; 4];
                client.read_exact(&mut req_hdr).unwrap();
                assert_eq!(req_hdr[1], 0x01); // CONNECT
                assert_eq!(req_hdr[3], 0x03); // Domain name (socks5h)
                let mut dlen = [0u8; 1];
                client.read_exact(&mut dlen).unwrap();
                let mut domain_and_port = vec![0u8; (dlen[0] as usize) + 2];
                client.read_exact(&mut domain_and_port).unwrap();

                // Reply success BND 127.0.0.1:1080
                client
                    .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0x04, 0x38])
                    .unwrap();
                client.write_all(b"TUNNEL_OK").unwrap();
            }
        });

        let proxy = ProxyConfig::parse(&format!(
            "socks5h://ferrite:pass123@127.0.0.1:{}",
            socks_port
        ))
        .unwrap();
        let (mut tun, info) = connect_via_socks5(
            &proxy,
            "geo.iptv.example",
            8080,
            IpStackMode::Ipv4Only,
            Duration::from_secs(2),
        )
        .expect("socks5h connect");
        assert!(info.via_proxy);
        let mut magic = [0u8; 9];
        tun.read_exact(&mut magic).unwrap();
        assert_eq!(&magic, b"TUNNEL_OK");
    }
}
