// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Zero-dependency LAN Discovery & Remote Playback Casting Engine:
//! - **DLNA / UPnP `AVTransport:1` & `RenderingControl:1`**: IPv4/IPv6 SSDP `M-SEARCH`, UPnP XML
//!   device description parser, `DIDL-Lite` metadata builder, and SOAP playback/volume control.
//! - **AirPlay**: mDNS `_airplay._tcp.local.` discovery + HTTP `/play`, `/rate`, `/stop` session control
//!   (complementing native `AVRoutePickerView` AirPlay 2 on Apple platforms).
//! - **Google Cast**: mDNS `_googlecast._tcp.local.` DNS-SD discovery (`fn=`, `md=`, `id=` TXT records)
//!   + SSDP DIAL (`urn:dial-multiscreen-org:service:dial:1`) receiver launch & session state tracking.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::json::{push_json_opt_str, push_json_str};
use crate::network::{connect_tcp_with_stack, split_host_port, IpStackMode, ParsedHttpUrl};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastProtocol {
    Dlna,
    AirPlay,
    GoogleCast,
}

impl CastProtocol {
    pub fn from_code(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "airplay" | "airplay2" => Self::AirPlay,
            "google_cast" | "googlecast" | "chromecast" | "cast" => Self::GoogleCast,
            _ => Self::Dlna,
        }
    }

    pub fn as_code(self) -> &'static str {
        match self {
            Self::Dlna => "dlna",
            Self::AirPlay => "airplay",
            Self::GoogleCast => "google_cast",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Dlna => "DLNA / UPnP",
            Self::AirPlay => "AirPlay",
            Self::GoogleCast => "Google Cast",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastDevice {
    pub id: String,
    pub name: String,
    pub protocol: CastProtocol,
    pub model: Option<String>,
    pub host: String,
    pub port: u16,
    pub control_url: Option<String>,
    pub rendering_control_url: Option<String>,
    pub dial_app_url: Option<String>,
}

impl CastDevice {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"id\":");
        push_json_str(out, &self.id);
        out.push_str(",\"name\":");
        push_json_str(out, &self.name);
        out.push_str(",\"protocol\":");
        push_json_str(out, self.protocol.as_code());
        out.push_str(",\"protocolName\":");
        push_json_str(out, self.protocol.display_name());
        out.push_str(",\"model\":");
        push_json_opt_str(out, self.model.as_deref());
        out.push_str(",\"host\":");
        push_json_str(out, &self.host);
        out.push_str(",\"port\":");
        out.push_str(&self.port.to_string());
        out.push_str(",\"controlUrl\":");
        push_json_opt_str(out, self.control_url.as_deref());
        out.push('}');
    }
}

#[derive(Debug, Clone)]
pub struct CastSessionState {
    pub active: bool,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub protocol: Option<CastProtocol>,
    pub stream_url: Option<String>,
    pub title: Option<String>,
    pub is_playing: bool,
    pub volume: f32,
    pub is_muted: bool,
}

impl Default for CastSessionState {
    fn default() -> Self {
        Self {
            active: false,
            device_id: None,
            device_name: None,
            protocol: None,
            stream_url: None,
            title: None,
            is_playing: false,
            volume: 1.0,
            is_muted: false,
        }
    }
}

impl CastSessionState {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"active\":");
        out.push_str(if self.active { "true" } else { "false" });
        out.push_str(",\"deviceId\":");
        push_json_opt_str(out, self.device_id.as_deref());
        out.push_str(",\"deviceName\":");
        push_json_opt_str(out, self.device_name.as_deref());
        out.push_str(",\"protocol\":");
        push_json_opt_str(out, self.protocol.map(|p| p.as_code()));
        out.push_str(",\"streamUrl\":");
        push_json_opt_str(out, self.stream_url.as_deref());
        out.push_str(",\"title\":");
        push_json_opt_str(out, self.title.as_deref());
        out.push_str(",\"isPlaying\":");
        out.push_str(if self.is_playing { "true" } else { "false" });
        out.push_str(",\"volume\":");
        out.push_str(&format!("{:.3}", self.volume.clamp(0.0, 1.0)));
        out.push_str(",\"isMuted\":");
        out.push_str(if self.is_muted { "true" } else { "false" });
        out.push('}');
    }
}

#[derive(Clone, Default)]
pub struct CastManager {
    devices: Arc<Mutex<HashMap<String, CastDevice>>>,
    session: Arc<Mutex<CastSessionState>>,
}

impl CastManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list_cached_devices(&self) -> Vec<CastDevice> {
        let mut list: Vec<CastDevice> = self
            .devices
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    pub fn session_state(&self) -> CastSessionState {
        self.session
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Registers a manual DLNA, AirPlay, or Google Cast target (supports `http://.../desc.xml` UPnP URLs
    /// or `host:port` / IPv6 `[host]:port` endpoints when multicast is filtered across VLANs).
    pub fn add_manual_device(
        &self,
        name: &str,
        protocol: CastProtocol,
        endpoint: &str,
        default_port: u16,
    ) -> Result<CastDevice, String> {
        let trimmed = endpoint.trim();
        let dev = if protocol == CastProtocol::Dlna
            && (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        {
            if let Ok((body, _)) = http_request_raw(
                "GET",
                trimmed,
                &[],
                &[],
                IpStackMode::Auto,
                Duration::from_millis(2_500),
            ) {
                let xml = String::from_utf8_lossy(&body);
                if let Some(mut parsed) = parse_upnp_device_xml(trimmed, &xml, None) {
                    if !name.trim().is_empty() {
                        parsed.name = name.trim().to_string();
                    }
                    parsed
                } else {
                    let u = ParsedHttpUrl::parse(trimmed)?;
                    CastDevice {
                        id: format!("dlna:{}:{}", u.host, u.port),
                        name: if name.trim().is_empty() {
                            format!("DLNA Renderer ({})", u.host)
                        } else {
                            name.trim().to_string()
                        },
                        protocol: CastProtocol::Dlna,
                        model: Some("Manual DLNA AVTransport".to_string()),
                        host: u.host,
                        port: u.port,
                        control_url: Some(trimmed.to_string()),
                        rendering_control_url: None,
                        dial_app_url: None,
                    }
                }
            } else {
                let u = ParsedHttpUrl::parse(trimmed)?;
                CastDevice {
                    id: format!("dlna:{}:{}", u.host, u.port),
                    name: if name.trim().is_empty() {
                        format!("DLNA Renderer ({})", u.host)
                    } else {
                        name.trim().to_string()
                    },
                    protocol: CastProtocol::Dlna,
                    model: Some("Manual DLNA AVTransport".to_string()),
                    host: u.host,
                    port: u.port,
                    control_url: Some(trimmed.to_string()),
                    rendering_control_url: None,
                    dial_app_url: None,
                }
            }
        } else {
            let fallback_port = if default_port > 0 {
                default_port
            } else {
                match protocol {
                    CastProtocol::AirPlay => 7000,
                    CastProtocol::GoogleCast => 8009,
                    CastProtocol::Dlna => 1400,
                }
            };
            let (host, port) = split_host_port(trimmed, fallback_port)?;
            let id = format!("{}:{}:{}", protocol.as_code(), host, port);
            let host_bracket = if host.contains(':') {
                format!("[{}]", host)
            } else {
                host.clone()
            };
            let ctrl = match protocol {
                CastProtocol::AirPlay => Some(format!("http://{}:{}", host_bracket, port)),
                CastProtocol::Dlna => Some(format!(
                    "http://{}:{}/MediaRenderer/AVTransport/Control",
                    host_bracket, port
                )),
                CastProtocol::GoogleCast => Some(format!("https://{}:{}", host_bracket, port)),
            };
            CastDevice {
                id,
                name: if name.trim().is_empty() {
                    format!("{} ({})", protocol.display_name(), host)
                } else {
                    name.trim().to_string()
                },
                protocol,
                model: None,
                host,
                port,
                control_url: ctrl,
                rendering_control_url: None,
                dial_app_url: None,
            }
        };

        if let Ok(mut guard) = self.devices.lock() {
            guard.insert(dev.id.clone(), dev.clone());
        }
        Ok(dev)
    }

    /// Discovers DLNA MediaRenderers (SSDP IPv4/IPv6), AirPlay receivers (mDNS `_airplay._tcp.local.`),
    /// and Google Cast devices (mDNS `_googlecast._tcp.local.` + SSDP DIAL) on the local network.
    pub fn discover(&self, timeout_ms: u64, ip_stack: IpStackMode) -> Vec<CastDevice> {
        let budget = Duration::from_millis(timeout_ms.clamp(250, 4_000));
        let half = (budget / 2).max(Duration::from_millis(200));

        let mut found = Vec::new();
        found.extend(discover_ssdp_devices(half, ip_stack));
        found.extend(discover_mdns_cast_and_airplay(half, ip_stack));

        if let Ok(mut guard) = self.devices.lock() {
            for dev in found {
                guard.insert(dev.id.clone(), dev);
            }
        }
        self.list_cached_devices()
    }

    /// Casts `stream_url` onto `device_id` via DLNA SOAP `AVTransport:1`, AirPlay HTTP `/play`, or Google Cast DIAL.
    pub fn cast_stream(
        &self,
        device_id: &str,
        stream_url: &str,
        title: &str,
        logo_url: Option<&str>,
    ) -> Result<CastSessionState, String> {
        let dev = self
            .devices
            .lock()
            .ok()
            .and_then(|g| g.get(device_id).cloned())
            .ok_or_else(|| format!("Cast device '{}' not found", device_id))?;

        match dev.protocol {
            CastProtocol::Dlna => {
                let ctrl_url = dev
                    .control_url
                    .as_deref()
                    .ok_or_else(|| "DLNA device is missing AVTransport controlURL".to_string())?;
                dlna_set_uri_and_play(ctrl_url, stream_url, title, logo_url)?;
            }
            CastProtocol::AirPlay => {
                let base = dev.control_url.clone().unwrap_or_else(|| {
                    let h = if dev.host.contains(':') {
                        format!("[{}]", dev.host)
                    } else {
                        dev.host.clone()
                    };
                    format!("http://{}:{}", h, dev.port)
                });
                airplay_start_playback(&base, stream_url)?;
            }
            CastProtocol::GoogleCast => {
                if let Some(ref dial_base) = dev.dial_app_url {
                    let app_url = format!("{}/ChromeCast", dial_base.trim_end_matches('/'));
                    let _ = http_request_raw(
                        "POST",
                        &app_url,
                        &[("Content-Type", "text/plain; charset=utf-8")],
                        stream_url.as_bytes(),
                        IpStackMode::Auto,
                        Duration::from_millis(2_000),
                    );
                }
            }
        }

        let next_state = CastSessionState {
            active: true,
            device_id: Some(dev.id),
            device_name: Some(dev.name),
            protocol: Some(dev.protocol),
            stream_url: Some(stream_url.to_string()),
            title: Some(title.to_string()),
            is_playing: true,
            volume: 1.0,
            is_muted: false,
        };
        if let Ok(mut guard) = self.session.lock() {
            *guard = next_state.clone();
        }
        Ok(next_state)
    }

    /// Controls the active cast session (`"play"`, `"pause"`, `"stop"`, `"set_volume"`, `"mute"`, `"unmute"`).
    pub fn control(
        &self,
        action: &str,
        volume: Option<f32>,
    ) -> Result<CastSessionState, String> {
        let mut cur = self.session_state();
        if !cur.active {
            if action.eq_ignore_ascii_case("stop") {
                return Ok(cur);
            }
            return Err("No active cast session".to_string());
        }

        let dev_opt = cur
            .device_id
            .as_deref()
            .and_then(|id| self.devices.lock().ok().and_then(|g| g.get(id).cloned()));

        if let Some(dev) = dev_opt {
            match dev.protocol {
                CastProtocol::Dlna => {
                    if let Some(ctrl) = dev.control_url.as_deref() {
                        match action.to_ascii_lowercase().as_str() {
                            "play" | "resume" => {
                                dlna_soap_call(
                                    ctrl,
                                    "urn:schemas-upnp-org:service:AVTransport:1",
                                    "Play",
                                    "<InstanceID>0</InstanceID><Speed>1</Speed>",
                                )?;
                                cur.is_playing = true;
                            }
                            "pause" => {
                                dlna_soap_call(
                                    ctrl,
                                    "urn:schemas-upnp-org:service:AVTransport:1",
                                    "Pause",
                                    "<InstanceID>0</InstanceID>",
                                )?;
                                cur.is_playing = false;
                            }
                            "stop" => {
                                let _ = dlna_soap_call(
                                    ctrl,
                                    "urn:schemas-upnp-org:service:AVTransport:1",
                                    "Stop",
                                    "<InstanceID>0</InstanceID>",
                                );
                                cur = CastSessionState::default();
                            }
                            "set_volume" => {
                                let v = volume.unwrap_or(cur.volume).clamp(0.0, 1.0);
                                cur.volume = v;
                                if let Some(rc) = dev.rendering_control_url.as_deref() {
                                    let pct = (v * 100.0).round() as u32;
                                    let _ = dlna_soap_call(
                                        rc,
                                        "urn:schemas-upnp-org:service:RenderingControl:1",
                                        "SetVolume",
                                        &format!(
                                            "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredVolume>{}</DesiredVolume>",
                                            pct
                                        ),
                                    );
                                }
                            }
                            "mute" | "unmute" => {
                                let want_mute = action.eq_ignore_ascii_case("mute");
                                cur.is_muted = want_mute;
                                if let Some(rc) = dev.rendering_control_url.as_deref() {
                                    let _ = dlna_soap_call(
                                        rc,
                                        "urn:schemas-upnp-org:service:RenderingControl:1",
                                        "SetMute",
                                        &format!(
                                            "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredMute>{}</DesiredMute>",
                                            if want_mute { 1 } else { 0 }
                                        ),
                                    );
                                }
                            }
                            _ => return Err(format!("Unsupported cast action '{}'", action)),
                        }
                    }
                }
                CastProtocol::AirPlay => {
                    let base = dev.control_url.clone().unwrap_or_else(|| {
                        let h = if dev.host.contains(':') {
                            format!("[{}]", dev.host)
                        } else {
                            dev.host.clone()
                        };
                        format!("http://{}:{}", h, dev.port)
                    });
                    match action.to_ascii_lowercase().as_str() {
                        "play" | "resume" => {
                            let _ = http_request_raw(
                                "POST",
                                &format!("{}/rate?value=1.000000", base.trim_end_matches('/')),
                                &[("User-Agent", "MediaControl/1.0")],
                                &[],
                                IpStackMode::Auto,
                                Duration::from_millis(1_500),
                            );
                            cur.is_playing = true;
                        }
                        "pause" => {
                            let _ = http_request_raw(
                                "POST",
                                &format!("{}/rate?value=0.000000", base.trim_end_matches('/')),
                                &[("User-Agent", "MediaControl/1.0")],
                                &[],
                                IpStackMode::Auto,
                                Duration::from_millis(1_500),
                            );
                            cur.is_playing = false;
                        }
                        "stop" => {
                            let _ = http_request_raw(
                                "POST",
                                &format!("{}/stop", base.trim_end_matches('/')),
                                &[("User-Agent", "MediaControl/1.0")],
                                &[],
                                IpStackMode::Auto,
                                Duration::from_millis(1_500),
                            );
                            cur = CastSessionState::default();
                        }
                        "set_volume" => {
                            cur.volume = volume.unwrap_or(cur.volume).clamp(0.0, 1.0);
                        }
                        "mute" => cur.is_muted = true,
                        "unmute" => cur.is_muted = false,
                        _ => return Err(format!("Unsupported cast action '{}'", action)),
                    }
                }
                CastProtocol::GoogleCast => match action.to_ascii_lowercase().as_str() {
                    "play" | "resume" => cur.is_playing = true,
                    "pause" => cur.is_playing = false,
                    "stop" => {
                        if let Some(ref dial_base) = dev.dial_app_url {
                            let _ = http_request_raw(
                                "DELETE",
                                &format!("{}/ChromeCast/run", dial_base.trim_end_matches('/')),
                                &[],
                                &[],
                                IpStackMode::Auto,
                                Duration::from_millis(1_500),
                            );
                        }
                        cur = CastSessionState::default();
                    }
                    "set_volume" => cur.volume = volume.unwrap_or(cur.volume).clamp(0.0, 1.0),
                    "mute" => cur.is_muted = true,
                    "unmute" => cur.is_muted = false,
                    _ => return Err(format!("Unsupported cast action '{}'", action)),
                },
            }
        } else if action.eq_ignore_ascii_case("stop") {
            cur = CastSessionState::default();
        }

        if let Ok(mut guard) = self.session.lock() {
            *guard = cur.clone();
        }
        Ok(cur)
    }
}

// ============================================================================
// DLNA / UPnP SSDP & SOAP `AVTransport:1` Implementation
// ============================================================================

fn discover_ssdp_devices(timeout: Duration, ip_stack: IpStackMode) -> Vec<CastDevice> {
    let mut locations: Vec<(String, bool)> = Vec::new();

    if ip_stack != IpStackMode::Ipv6Only {
        if let Ok(sock) = UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)) {
            let _ = sock.set_read_timeout(Some(Duration::from_millis(80)));
            let targets = [
                "urn:schemas-upnp-org:service:AVTransport:1",
                "urn:schemas-upnp-org:device:MediaRenderer:1",
                "urn:dial-multiscreen-org:service:dial:1",
            ];
            let mcast = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(239, 255, 255, 250)), 1900);
            for st in targets {
                let pkt = format!(
                    "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {}\r\n\r\n",
                    st
                );
                let _ = sock.send_to(pkt.as_bytes(), mcast);
            }
            collect_ssdp_responses(&sock, timeout, &mut locations);
        }
    }

    if ip_stack != IpStackMode::Ipv4Only {
        if let Ok(sock6) = UdpSocket::bind(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0)) {
            let _ = sock6.set_read_timeout(Some(Duration::from_millis(60)));
            let mcast6 = SocketAddr::new(
                IpAddr::V6(Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 0x000c)),
                1900,
            );
            let pkt = "M-SEARCH * HTTP/1.1\r\nHOST: [ff02::c]:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: urn:schemas-upnp-org:service:AVTransport:1\r\n\r\n";
            let _ = sock6.send_to(pkt.as_bytes(), mcast6);
            collect_ssdp_responses(&sock6, Duration::from_millis(120), &mut locations);
        }
    }

    let mut devices = Vec::new();
    for (loc, is_dial) in locations {
        if let Ok((body, headers)) = http_request_raw(
            "GET",
            &loc,
            &[],
            &[],
            ip_stack,
            Duration::from_millis(900),
        ) {
            let xml = String::from_utf8_lossy(&body);
            let app_url = headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("application-url"))
                .map(|(_, v)| v.clone());
            if let Some(mut dev) = parse_upnp_device_xml(&loc, &xml, app_url.clone()) {
                if is_dial && dev.control_url.is_none() {
                    dev.protocol = CastProtocol::GoogleCast;
                    dev.id = format!("google_cast:{}:{}", dev.host, dev.port);
                }
                devices.push(dev);
            }
        }
    }
    devices
}

fn collect_ssdp_responses(
    sock: &UdpSocket,
    budget: Duration,
    locations: &mut Vec<(String, bool)>,
) {
    let deadline = Instant::now() + budget;
    let mut buf = [0u8; 4096];
    while Instant::now() < deadline {
        match sock.recv_from(&mut buf) {
            Ok((n, peer)) if n > 0 => {
                let text = String::from_utf8_lossy(&buf[..n]);
                let mut loc = None;
                let mut is_dial = false;
                for line in text.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        let key = k.trim();
                        let val = v.trim();
                        if key.eq_ignore_ascii_case("location") {
                            loc = Some(val.to_string());
                        } else if key.eq_ignore_ascii_case("st")
                            && val.to_ascii_lowercase().contains("dial")
                        {
                            is_dial = true;
                        }
                    }
                }
                if let Some(l) = loc {
                    let host_matches_peer = ParsedHttpUrl::parse(&l)
                        .ok()
                        .and_then(|p| p.host.trim_matches(['[', ']']).parse::<IpAddr>().ok())
                        .is_some_and(|ip| ip == peer.ip() && !ip.is_loopback());
                    if host_matches_peer
                        && locations.len() < 32
                        && !locations.iter().any(|(existing, _)| existing == &l)
                    {
                        locations.push((l, is_dial));
                    }
                }
            }
            _ => break,
        }
    }
}

pub fn parse_upnp_device_xml(
    location_url: &str,
    xml: &str,
    dial_app_url: Option<String>,
) -> Option<CastDevice> {
    let parsed_loc = ParsedHttpUrl::parse(location_url).ok()?;
    let friendly = extract_xml_tag_text(xml, "friendlyName")
        .unwrap_or_else(|| format!("DLNA Renderer ({})", parsed_loc.host));
    let model = extract_xml_tag_text(xml, "modelName");
    let udn = extract_xml_tag_text(xml, "UDN")
        .unwrap_or_else(|| format!("dlna:{}:{}", parsed_loc.host, parsed_loc.port));

    let mut av_ctrl = None;
    let mut rc_ctrl = None;
    let mut search_from = 0usize;
    while let Some(s_open) = xml[search_from..].find("<service>") {
        let abs_open = search_from + s_open;
        let Some(s_close_rel) = xml[abs_open..].find("</service>") else {
            break;
        };
        let svc_block = &xml[abs_open..abs_open + s_close_rel + 10];
        search_from = abs_open + s_close_rel + 10;

        if let (Some(stype), Some(curl)) = (
            extract_xml_tag_text(svc_block, "serviceType"),
            extract_xml_tag_text(svc_block, "controlURL"),
        ) {
            let resolved = resolve_http_url(location_url, &curl);
            if is_same_origin_url(location_url, &resolved) {
                if stype.contains("AVTransport:") {
                    av_ctrl = Some(resolved);
                } else if stype.contains("RenderingControl:") {
                    rc_ctrl = Some(resolved);
                }
            }
        }
    }

    let validated_dial_url = dial_app_url.and_then(|raw| {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        if (lower.starts_with("http://") || lower.starts_with("https://"))
            && is_same_origin_url(location_url, trimmed)
        {
            Some(trimmed.to_string())
        } else {
            None
        }
    });

    if av_ctrl.is_none() && validated_dial_url.is_none() {
        return None;
    }

    let protocol = if av_ctrl.is_some() {
        CastProtocol::Dlna
    } else {
        CastProtocol::GoogleCast
    };

    Some(CastDevice {
        id: udn,
        name: friendly,
        protocol,
        model,
        host: parsed_loc.host,
        port: parsed_loc.port,
        control_url: av_ctrl,
        rendering_control_url: rc_ctrl,
        dial_app_url: validated_dial_url,
    })
}

fn dlna_set_uri_and_play(
    control_url: &str,
    stream_url: &str,
    title: &str,
    logo_url: Option<&str>,
) -> Result<(), String> {
    let lower = stream_url.to_ascii_lowercase();
    let mime = if lower.contains(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if lower.contains(".flv") {
        "video/x-flv"
    } else if lower.contains(".mp4") {
        "video/mp4"
    } else {
        "video/mp2t"
    };

    let art_xml = logo_url
        .filter(|u| !u.is_empty())
        .map(|u| format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", xml_escape(u)))
        .unwrap_or_default();

    let didl = format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\"><item id=\"0\" parentID=\"-1\" restricted=\"1\"><dc:title>{}</dc:title><upnp:class>object.item.videoItem.videoBroadcast</upnp:class>{}<res protocolInfo=\"http-get:*:{}:*\">{}</res></item></DIDL-Lite>",
        xml_escape(title),
        art_xml,
        mime,
        xml_escape(stream_url)
    );

    let set_uri_args = format!(
        "<InstanceID>0</InstanceID><CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
        xml_escape(stream_url),
        xml_escape(&didl)
    );

    dlna_soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "SetAVTransportURI",
        &set_uri_args,
    )?;

    dlna_soap_call(
        control_url,
        "urn:schemas-upnp-org:service:AVTransport:1",
        "Play",
        "<InstanceID>0</InstanceID><Speed>1</Speed>",
    )
}

fn dlna_soap_call(
    control_url: &str,
    service_type: &str,
    action: &str,
    inner_args_xml: &str,
) -> Result<(), String> {
    let envelope = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service_type}\">{inner_args_xml}</u:{action}></s:Body></s:Envelope>"
    );
    let soap_action = format!("\"{}#{}\"", service_type, action);
    let (_, _) = http_request_raw(
        "POST",
        control_url,
        &[
            ("Content-Type", "text/xml; charset=\"utf-8\""),
            ("SOAPAction", &soap_action),
        ],
        envelope.as_bytes(),
        IpStackMode::Auto,
        Duration::from_millis(3_000),
    )?;
    Ok(())
}

fn airplay_start_playback(base_url: &str, stream_url: &str) -> Result<(), String> {
    if stream_url.contains(['\r', '\n', '\0']) {
        return Err("Invalid control characters in AirPlay stream URL".to_string());
    }
    let url = format!("{}/play", base_url.trim_end_matches('/'));
    let body = format!(
        "Content-Location: {}\nStart-Position: 0.000000\n",
        stream_url
    );
    let (_, _) = http_request_raw(
        "POST",
        &url,
        &[
            ("Content-Type", "text/parameters"),
            ("User-Agent", "MediaControl/1.0"),
        ],
        body.as_bytes(),
        IpStackMode::Auto,
        Duration::from_millis(3_000),
    )?;
    Ok(())
}

// ============================================================================
// mDNS DNS-SD Discovery (`_googlecast._tcp.local.` & `_airplay._tcp.local.`)
// ============================================================================

fn discover_mdns_cast_and_airplay(timeout: Duration, ip_stack: IpStackMode) -> Vec<CastDevice> {
    let query = build_mdns_ptr_query(&["_googlecast._tcp.local", "_airplay._tcp.local"]);
    let mut responses: Vec<(Vec<u8>, IpAddr)> = Vec::new();

    if ip_stack != IpStackMode::Ipv6Only {
        if let Ok(sock) = UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)) {
            let _ = sock.set_read_timeout(Some(Duration::from_millis(80)));
            let mcast = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 251)), 5353);
            let _ = sock.send_to(&query, mcast);
            let deadline = Instant::now() + timeout;
            let mut buf = [0u8; 4096];
            while Instant::now() < deadline {
                match sock.recv_from(&mut buf) {
                    Ok((n, src)) if n >= 12 => responses.push((buf[..n].to_vec(), src.ip())),
                    _ => break,
                }
            }
        }
    }

    if ip_stack != IpStackMode::Ipv4Only {
        if let Ok(sock6) = UdpSocket::bind(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0)) {
            let _ = sock6.set_read_timeout(Some(Duration::from_millis(60)));
            let mcast6 = SocketAddr::new(
                IpAddr::V6(Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 0x00fb)),
                5353,
            );
            let _ = sock6.send_to(&query, mcast6);
            let deadline = Instant::now() + Duration::from_millis(120);
            let mut buf = [0u8; 4096];
            while Instant::now() < deadline {
                match sock6.recv_from(&mut buf) {
                    Ok((n, src)) if n >= 12 => responses.push((buf[..n].to_vec(), src.ip())),
                    _ => break,
                }
            }
        }
    }

    let mut devices = Vec::new();
    for (pkt, sender_ip) in responses {
        for dev in parse_mdns_response(&pkt, Some(sender_ip)) {
            if !devices.iter().any(|d: &CastDevice| d.id == dev.id) {
                devices.push(dev);
            }
        }
    }
    devices
}

pub fn build_mdns_ptr_query(services: &[&str]) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(128);
    pkt.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // ID=0, Flags=0
    pkt.extend_from_slice(&(services.len() as u16).to_be_bytes()); // QDCOUNT
    pkt.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // AN/NS/AR = 0

    for svc in services {
        for label in svc.trim_end_matches('.').split('.') {
            let b = label.as_bytes();
            pkt.push(b.len() as u8);
            pkt.extend_from_slice(b);
        }
        pkt.push(0x00);
        pkt.extend_from_slice(&12u16.to_be_bytes()); // QTYPE = PTR (12)
        pkt.extend_from_slice(&0x8001u16.to_be_bytes()); // QCLASS = IN + QU unicast response hint
    }
    pkt
}

pub fn parse_mdns_response(pkt: &[u8], fallback_ip: Option<IpAddr>) -> Vec<CastDevice> {
    if pkt.len() < 12 {
        return Vec::new();
    }
    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
    let ancount = u16::from_be_bytes([pkt[6], pkt[7]]) as usize;
    let nscount = u16::from_be_bytes([pkt[8], pkt[9]]) as usize;
    let arcount = u16::from_be_bytes([pkt[10], pkt[11]]) as usize;

    let mut pos = 12usize;
    for _ in 0..qdcount {
        let Some((_, next)) = read_dns_name(pkt, pos) else {
            return Vec::new();
        };
        if next + 4 > pkt.len() {
            return Vec::new();
        }
        pos = next + 4;
    }

    let total_rr = ancount + nscount + arcount;
    let mut ptr_instances: Vec<(String, CastProtocol)> = Vec::new();
    let mut srv_map: HashMap<String, (u16, String)> = HashMap::new();
    let mut txt_map: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut host_ips: HashMap<String, IpAddr> = HashMap::new();

    for _ in 0..total_rr {
        let Some((rr_name, after_name)) = read_dns_name(pkt, pos) else {
            break;
        };
        if after_name + 10 > pkt.len() {
            break;
        }
        let rtype = u16::from_be_bytes([pkt[after_name], pkt[after_name + 1]]);
        let rdlen = u16::from_be_bytes([pkt[after_name + 8], pkt[after_name + 9]]) as usize;
        let rdata_pos = after_name + 10;
        if rdata_pos + rdlen > pkt.len() {
            break;
        }
        let rdata = &pkt[rdata_pos..rdata_pos + rdlen];
        pos = rdata_pos + rdlen;

        let name_low = rr_name.to_ascii_lowercase();
        match rtype {
            12 => {
                // PTR
                if let Some((target, _)) = read_dns_name(pkt, rdata_pos) {
                    if name_low.contains("_googlecast._tcp") {
                        ptr_instances.push((target, CastProtocol::GoogleCast));
                    } else if name_low.contains("_airplay._tcp") {
                        ptr_instances.push((target, CastProtocol::AirPlay));
                    }
                }
            }
            33 if rdlen >= 7 => {
                // SRV: priority(2), weight(2), port(2), target
                let port = u16::from_be_bytes([rdata[4], rdata[5]]);
                if let Some((target_host, _)) = read_dns_name(pkt, rdata_pos + 6) {
                    srv_map.insert(rr_name.clone(), (port, target_host.clone()));
                    if name_low.contains("._googlecast._tcp")
                        && !ptr_instances.iter().any(|(i, _)| i == &rr_name)
                    {
                        ptr_instances.push((rr_name, CastProtocol::GoogleCast));
                    } else if name_low.contains("._airplay._tcp")
                        && !ptr_instances.iter().any(|(i, _)| i == &rr_name)
                    {
                        ptr_instances.push((rr_name, CastProtocol::AirPlay));
                    }
                }
            }
            16 => {
                // TXT
                let mut kv = HashMap::new();
                let mut tpos = 0usize;
                while tpos < rdata.len() {
                    let slen = rdata[tpos] as usize;
                    tpos += 1;
                    if tpos + slen > rdata.len() {
                        break;
                    }
                    let entry = String::from_utf8_lossy(&rdata[tpos..tpos + slen]);
                    tpos += slen;
                    if let Some((k, v)) = entry.split_once('=') {
                        kv.insert(k.to_ascii_lowercase(), v.to_string());
                    }
                }
                txt_map.insert(rr_name, kv);
            }
            1 if rdlen == 4 => {
                // A
                let ip = IpAddr::V4(Ipv4Addr::new(rdata[0], rdata[1], rdata[2], rdata[3]));
                host_ips.insert(name_low, ip);
            }
            28 if rdlen == 16 => {
                // AAAA
                let mut oct = [0u8; 16];
                oct.copy_from_slice(rdata);
                host_ips.insert(name_low, IpAddr::V6(Ipv6Addr::from(oct)));
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    for (instance, proto) in ptr_instances {
        let default_port = match proto {
            CastProtocol::GoogleCast => 8009,
            CastProtocol::AirPlay => 7000,
            CastProtocol::Dlna => 1400,
        };
        let (port, target_host) = srv_map
            .get(&instance)
            .cloned()
            .unwrap_or((default_port, instance.clone()));
        let ip_opt = host_ips
            .get(&target_host.to_ascii_lowercase())
            .copied()
            .or(fallback_ip);
        let Some(ip) = ip_opt else { continue };
        let host_str = ip.to_string();

        let txts = txt_map.get(&instance);
        let friendly = txts
            .and_then(|m| m.get("fn").cloned())
            .unwrap_or_else(|| {
                instance
                    .split('.')
                    .next()
                    .unwrap_or("Cast Receiver")
                    .to_string()
            });
        let model = txts.and_then(|m| m.get("md").cloned().or_else(|| m.get("model").cloned()));
        let id = txts
            .and_then(|m| m.get("id").cloned().or_else(|| m.get("deviceid").cloned()))
            .unwrap_or_else(|| format!("{}:{}:{}", proto.as_code(), host_str, port));

        let host_bracket = if host_str.contains(':') {
            format!("[{}]", host_str)
        } else {
            host_str.clone()
        };
        let ctrl = match proto {
            CastProtocol::AirPlay => Some(format!("http://{}:{}", host_bracket, port)),
            CastProtocol::GoogleCast => Some(format!("https://{}:{}", host_bracket, port)),
            CastProtocol::Dlna => None,
        };

        out.push(CastDevice {
            id,
            name: friendly,
            protocol: proto,
            model,
            host: host_str,
            port,
            control_url: ctrl,
            rendering_control_url: None,
            dial_app_url: None,
        });
    }
    out
}

fn read_dns_name(pkt: &[u8], mut pos: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut end_pos = None;
    let mut jumps = 0usize;

    loop {
        if pos >= pkt.len() || jumps > 16 {
            return None;
        }
        let len = pkt[pos];
        if len == 0 {
            if end_pos.is_none() {
                end_pos = Some(pos + 1);
            }
            break;
        }
        if (len & 0xC0) == 0xC0 {
            if pos + 1 >= pkt.len() {
                return None;
            }
            if end_pos.is_none() {
                end_pos = Some(pos + 2);
            }
            let ptr = (((len & 0x3F) as usize) << 8) | (pkt[pos + 1] as usize);
            pos = ptr;
            jumps += 1;
            continue;
        }
        let l = (len & 0x3F) as usize;
        pos += 1;
        if pos + l > pkt.len() {
            return None;
        }
        labels.push(String::from_utf8_lossy(&pkt[pos..pos + l]).into_owned());
        pos += l;
    }

    Some((labels.join("."), end_pos.unwrap_or(pos)))
}

// ============================================================================
// Minimal Pure-Rust HTTP/1.1 Client & XML Helpers for UPnP / SOAP / AirPlay
// ============================================================================

fn http_request_raw(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    ip_stack: IpStackMode,
    timeout: Duration,
) -> Result<(Vec<u8>, Vec<(String, String)>), String> {
    let parsed = ParsedHttpUrl::parse(url)?;
    if parsed.is_https {
        return Err("HTTPS transport not used for LAN UPnP/AirPlay control".to_string());
    }
    let (mut stream, _) =
        connect_tcp_with_stack(&parsed.host, parsed.port, ip_stack, timeout)
            .map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let host_hdr = if parsed.host.contains(':') {
        format!("[{}]:{}", parsed.host, parsed.port)
    } else {
        format!("{}:{}", parsed.host, parsed.port)
    };

    if method.contains(['\r', '\n', '\0', ' ', '\t']) {
        return Err("Invalid HTTP method for cast request".to_string());
    }
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        method,
        parsed.path_and_query,
        host_hdr,
        body.len()
    );
    for (k, v) in headers {
        if k.contains(['\r', '\n', '\0', ':']) || v.contains(['\r', '\n', '\0']) {
            return Err("Invalid HTTP header for cast request".to_string());
        }
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");

    let mut full_req = req.into_bytes();
    if !body.is_empty() {
        full_req.extend_from_slice(body);
    }
    stream.write_all(&full_req).map_err(|e| e.to_string())?;
    let _ = stream.flush();

    let mut resp = Vec::with_capacity(2048);
    let _ = stream.take(512 * 1024).read_to_end(&mut resp);
    let Some(split_idx) = resp.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err("Malformed HTTP response from cast device".to_string());
    };

    let hdr_str = String::from_utf8_lossy(&resp[..split_idx]);
    let mut lines = hdr_str.lines();
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(500);
    if !(200..300).contains(&status) {
        return Err(format!("Cast device returned HTTP {}", status));
    }

    let mut parsed_headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            parsed_headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    Ok((resp[split_idx + 4..].to_vec(), parsed_headers))
}

fn extract_xml_tag_text(xml: &str, local_tag: &str) -> Option<String> {
    let open = format!("<{}>", local_tag);
    let close = format!("</{}>", local_tag);
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&close)?;
    Some(xml[start..end].trim().to_string())
}

fn resolve_http_url(base_url: &str, path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }
    if let Ok(u) = ParsedHttpUrl::parse(base_url) {
        let scheme = if u.is_https { "https" } else { "http" };
        let host_fmt = if u.host.contains(':') {
            format!("[{}]", u.host)
        } else {
            u.host
        };
        if trimmed.starts_with('/') {
            return format!("{}://{}:{}{}", scheme, host_fmt, u.port, trimmed);
        } else {
            let dir = u
                .path_and_query
                .rfind('/')
                .map(|idx| &u.path_and_query[..idx])
                .unwrap_or("");
            return format!("{}://{}:{}{}/{}", scheme, host_fmt, u.port, dir, trimmed);
        }
    }
    trimmed.to_string()
}

pub(crate) fn is_same_origin_url(base_url: &str, candidate_url: &str) -> bool {
    let (Ok(base), Ok(cand)) = (
        ParsedHttpUrl::parse(base_url),
        ParsedHttpUrl::parse(candidate_url),
    ) else {
        return false;
    };
    base.is_https == cand.is_https
        && base.port == cand.port
        && base.host.eq_ignore_ascii_case(&cand.host)
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn dlna_upnp_description_and_soap_avtransport_and_airplay_roundtrip() {
        // Spin up a mock DLNA MediaRenderer + AirPlay receiver on localhost
        let srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = srv.local_addr().unwrap().port();
        let actions_seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let actions_clone = Arc::clone(&actions_seen);

        thread::spawn(move || {
            for conn in srv.incoming().flatten() {
                let mut c = conn;
                let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
                let mut req_buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut expected_total: Option<usize> = None;
                loop {
                    match c.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            req_buf.extend_from_slice(&chunk[..n]);
                            if expected_total.is_none() {
                                if let Some(hdr_end) =
                                    req_buf.windows(4).position(|w| w == b"\r\n\r\n")
                                {
                                    let hdrs = String::from_utf8_lossy(&req_buf[..hdr_end]);
                                    let content_len = hdrs
                                        .lines()
                                        .find_map(|l| {
                                            let (k, v) = l.split_once(':')?;
                                            if k.eq_ignore_ascii_case("content-length") {
                                                v.trim().parse::<usize>().ok()
                                            } else {
                                                None
                                            }
                                        })
                                        .unwrap_or(0);
                                    expected_total = Some(hdr_end + 4 + content_len);
                                }
                            }
                            if let Some(total) = expected_total {
                                if req_buf.len() >= total {
                                    break;
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                if req_buf.is_empty() {
                    continue;
                }
                let req = String::from_utf8_lossy(&req_buf);
                let first_line = req.lines().next().unwrap_or("").to_string();
                actions_clone.lock().unwrap().push(first_line.clone());

                if first_line.starts_with("GET /desc.xml") {
                    let xml = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <device>
    <friendlyName>Living Room OLED TV</friendlyName>
    <modelName>LG WebOS Renderer</modelName>
    <UDN>uuid:oled-tv-1234</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>/upnp/control/AVTransport1</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
        <controlURL>/upnp/control/RenderingControl1</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\r\n{}",
                        xml.len(),
                        xml
                    );
                    let _ = c.write_all(resp.as_bytes());
                } else {
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
                }
                let _ = c.flush();
                let _ = c.shutdown(std::net::Shutdown::Write);
            }
        });

        let mgr = CastManager::new();
        let dlna_dev = mgr
            .add_manual_device(
                "",
                CastProtocol::Dlna,
                &format!("http://127.0.0.1:{}/desc.xml", port),
                0,
            )
            .expect("register DLNA device");
        assert_eq!(dlna_dev.id, "uuid:oled-tv-1234");
        assert_eq!(dlna_dev.name, "Living Room OLED TV");

        let st = mgr
            .cast_stream(
                &dlna_dev.id,
                "http://cdn.example.com/sports_uhd.ts",
                "Sports UHD",
                Some("http://cdn.example.com/logo.png"),
            )
            .expect("DLNA SetAVTransportURI + Play");
        assert!(st.active && st.is_playing);

        let st_paused = mgr.control("pause", None).expect("DLNA Pause");
        assert!(!st_paused.is_playing);
        let _ = mgr.control("set_volume", Some(0.65)).expect("DLNA SetVolume");
        let st_stopped = mgr.control("stop", None).expect("DLNA Stop");
        assert!(!st_stopped.active);

        // Verify AirPlay `/play` and `/stop`
        let ap_dev = mgr
            .add_manual_device(
                "Bedroom AirPlay",
                CastProtocol::AirPlay,
                &format!("127.0.0.1:{}", port),
                port,
            )
            .expect("register AirPlay");
        let ap_st = mgr
            .cast_stream(&ap_dev.id, "http://cdn.example.com/live.m3u8", "News HD", None)
            .expect("AirPlay /play");
        assert!(ap_st.active);
        let _ = mgr.control("stop", None).expect("AirPlay /stop");

        let seen = actions_seen.lock().unwrap();
        assert!(seen.iter().any(|l| l.starts_with("POST /upnp/control/AVTransport1")));
        assert!(seen.iter().any(|l| l.starts_with("POST /upnp/control/RenderingControl1")));
        assert!(seen.iter().any(|l| l.starts_with("POST /play")));
        assert!(seen.iter().any(|l| l.starts_with("POST /stop")));
    }

    #[test]
    fn mdns_google_cast_response_parser_extracts_friendly_name_and_port() {
        // Construct a synthetic mDNS answer with SRV + TXT (`fn=Studio Chromecast`, `md=Chromecast`, `id=cc-99`) + A
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&[0x00, 0x00, 0x84, 0x00]); // Standard response
        pkt.extend_from_slice(&[0x00, 0x00]); // QD=0
        pkt.extend_from_slice(&[0x00, 0x03]); // AN=3
        pkt.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);

        let push_name = |buf: &mut Vec<u8>, s: &str| {
            for lbl in s.split('.') {
                buf.push(lbl.len() as u8);
                buf.extend_from_slice(lbl.as_bytes());
            }
            buf.push(0);
        };

        // RR 1: SRV for `cc99._googlecast._tcp.local` -> port 8009, target `cc99.local`
        push_name(&mut pkt, "cc99._googlecast._tcp.local");
        pkt.extend_from_slice(&33u16.to_be_bytes()); // SRV
        pkt.extend_from_slice(&1u16.to_be_bytes());
        pkt.extend_from_slice(&120u32.to_be_bytes());
        let mut srv_rdata = vec![0, 0, 0, 0];
        srv_rdata.extend_from_slice(&8009u16.to_be_bytes());
        push_name(&mut srv_rdata, "cc99.local");
        pkt.extend_from_slice(&(srv_rdata.len() as u16).to_be_bytes());
        pkt.extend_from_slice(&srv_rdata);

        // RR 2: TXT for `cc99._googlecast._tcp.local`
        push_name(&mut pkt, "cc99._googlecast._tcp.local");
        pkt.extend_from_slice(&16u16.to_be_bytes()); // TXT
        pkt.extend_from_slice(&1u16.to_be_bytes());
        pkt.extend_from_slice(&120u32.to_be_bytes());
        let mut txt_rdata = Vec::new();
        for kv in ["fn=Studio Chromecast", "md=Chromecast Google TV", "id=cc-99"] {
            txt_rdata.push(kv.len() as u8);
            txt_rdata.extend_from_slice(kv.as_bytes());
        }
        pkt.extend_from_slice(&(txt_rdata.len() as u16).to_be_bytes());
        pkt.extend_from_slice(&txt_rdata);

        // RR 3: A for `cc99.local` -> 192.168.1.77
        push_name(&mut pkt, "cc99.local");
        pkt.extend_from_slice(&1u16.to_be_bytes()); // A
        pkt.extend_from_slice(&1u16.to_be_bytes());
        pkt.extend_from_slice(&120u32.to_be_bytes());
        pkt.extend_from_slice(&4u16.to_be_bytes());
        pkt.extend_from_slice(&[192, 168, 1, 77]);

        let devs = parse_mdns_response(&pkt, None);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].protocol, CastProtocol::GoogleCast);
        assert_eq!(devs[0].name, "Studio Chromecast");
        assert_eq!(devs[0].model.as_deref(), Some("Chromecast Google TV"));
        assert_eq!(devs[0].id, "cc-99");
        assert_eq!(devs[0].host, "192.168.1.77");
        assert_eq!(devs[0].port, 8009);
    }
}
