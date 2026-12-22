// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IpFamilyPreference {
    #[default]
    Auto,
    Ipv4Only,
    Ipv6Only,
    PreferIpv6,
    PreferIpv4,
}

impl IpFamilyPreference {
    pub fn from_code(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ipv4" | "ipv4_only" | "v4" => Self::Ipv4Only,
            "ipv6" | "ipv6_only" | "v6" => Self::Ipv6Only,
            "prefer_ipv6" => Self::PreferIpv6,
            "prefer_ipv4" => Self::PreferIpv4,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpEndpoint {
    pub is_rtp_hint: bool,
    pub host_addr: IpAddr,
    pub port: u16,
    pub ssm_source: Option<IpAddr>,
}

impl UdpEndpoint {
    /// Parses `udp://@239.255.0.1:5000`, `rtp://239.255.0.1:5000`, `udp://[ff0e::1]:5000`,
    /// or Source-Specific Multicast `udp://10.0.0.1@232.0.1.1:5000` / `udp://[2001:db8::1]@[ff3e::1]:5000`.
    pub fn parse(url: &str) -> Result<Self, String> {
        Self::parse_with_family(url, IpFamilyPreference::Auto)
    }

    pub fn parse_with_family(url: &str, family: IpFamilyPreference) -> Result<Self, String> {
        let trimmed = url.trim();
        let (is_rtp_hint, rest) = if let Some(r) = trimmed.strip_prefix("rtp://") {
            (true, r)
        } else if let Some(r) = trimmed.strip_prefix("udp://") {
            (false, r)
        } else {
            return Err(format!("Unsupported UDP/RTP URL scheme: {}", url));
        };

        let authority = rest.split('/').next().unwrap_or(rest).split('?').next().unwrap_or(rest);
        let (ssm_source, host_port) = match authority.split_once('@') {
            Some(("", hp)) => (None, hp),
            Some((src_str, hp)) => {
                let clean_src = src_str.trim_start_matches('[').trim_end_matches(']');
                let src_ip = clean_src
                    .parse::<IpAddr>()
                    .map_err(|_| format!("Invalid SSM source IP '{}'", src_str))?;
                (Some(src_ip), hp)
            }
            None => (None, authority),
        };

        let addr: SocketAddr = if let Ok(direct) = host_port.parse::<SocketAddr>() {
            match (family, direct) {
                (IpFamilyPreference::Ipv4Only, SocketAddr::V6(_)) => {
                    return Err("IPv6 UDP/RTP address blocked by ipv4_only network policy".to_string());
                }
                (IpFamilyPreference::Ipv6Only, SocketAddr::V4(_)) => {
                    return Err("IPv4 UDP/RTP address blocked by ipv6_only network policy".to_string());
                }
                _ => direct,
            }
        } else {
            let resolved: Vec<SocketAddr> = host_port
                .to_socket_addrs()
                .map_err(|_| format!("Failed to resolve UDP/RTP endpoint '{}'", host_port))?
                .collect();
            let pick = match family {
                IpFamilyPreference::Ipv4Only => resolved.iter().find(|a| a.is_ipv4()).copied(),
                IpFamilyPreference::Ipv6Only => resolved.iter().find(|a| a.is_ipv6()).copied(),
                IpFamilyPreference::PreferIpv6 | IpFamilyPreference::Auto => resolved
                    .iter()
                    .find(|a| a.is_ipv6())
                    .or_else(|| resolved.first())
                    .copied(),
                IpFamilyPreference::PreferIpv4 => resolved
                    .iter()
                    .find(|a| a.is_ipv4())
                    .or_else(|| resolved.first())
                    .copied(),
            };
            pick.ok_or_else(|| {
                format!(
                    "No matching {:?} address resolved for UDP/RTP '{}'",
                    family, host_port
                )
            })?
        };

        Ok(Self {
            is_rtp_hint,
            host_addr: addr.ip(),
            port: addr.port(),
            ssm_source,
        })
    }

    /// Binds a non-blocking/timed `UdpSocket` and automatically joins IPv4/IPv6 multicast groups if `host_addr` is multicast.
    pub fn bind_socket(&self) -> std::io::Result<UdpSocket> {
        let bind_addr = match self.host_addr {
            IpAddr::V4(v4) if v4.is_multicast() => {
                SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), self.port)
            }
            IpAddr::V4(v4) => SocketAddr::new(IpAddr::V4(v4), self.port),
            IpAddr::V6(v6) if v6.is_multicast() => {
                SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), self.port)
            }
            IpAddr::V6(v6) => SocketAddr::new(IpAddr::V6(v6), self.port),
        };

        if self.ssm_source.is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "Source-Specific Multicast (SSM) filtering is not supported on this socket backend; refusing silent ASM fallback",
            ));
        }
        let sock = UdpSocket::bind(bind_addr)?;
        sock.set_read_timeout(Some(Duration::from_millis(200)))?;

        match self.host_addr {
            IpAddr::V4(v4) if v4.is_multicast() => {
                sock.join_multicast_v4(&v4, &Ipv4Addr::UNSPECIFIED)?;
            }
            IpAddr::V6(v6) if v6.is_multicast() => {
                sock.join_multicast_v6(&v6, 0)?;
            }
            _ => {}
        }

        Ok(sock)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RtpReorderStats {
    pub datagrams_received: u64,
    pub rtp_packets: u64,
    pub reordered_packets: u64,
    pub duplicate_or_late: u64,
    pub sequence_gaps: u64,
}

/// Unpacks RFC 3550 RTP headers (or passes raw UDP MPEG-TS datagrams through directly)
/// and reorders out-of-order 16-bit RTP sequence numbers across wrap-around boundaries.
pub struct RtpReorderBuffer {
    max_window: usize,
    expected_seq: Option<u16>,
    /// Keyed by signed 16-bit offset from `expected_seq` (`1 ..= max_window * 4`)
    window: BTreeMap<u16, Vec<u8>>,
    pub stats: RtpReorderStats,
}

impl RtpReorderBuffer {
    pub fn new(max_window: usize) -> Self {
        Self {
            max_window: max_window.clamp(2, 128),
            expected_seq: None,
            window: BTreeMap::new(),
            stats: RtpReorderStats::default(),
        }
    }

    /// Processes a single UDP datagram and returns zero, one, or multiple ordered MPEG-TS byte payloads.
    pub fn push_datagram(&mut self, datagram: &[u8]) -> Vec<Vec<u8>> {
        self.stats.datagrams_received += 1;
        if datagram.is_empty() {
            return Vec::new();
        }

        // Fast path: raw UDP MPEG-TS (`0x47` at byte 0 and length is a multiple of 188, or `0x47` at 0 and 188)
        if datagram[0] == 0x47
            && (datagram.len() == 188
                || datagram.len() % 188 == 0
                || datagram.get(188) == Some(&0x47))
        {
            return vec![datagram.to_vec()];
        }

        let Some((seq, payload)) = unpack_rtp_payload(datagram) else {
            // Unrecognized non-RTP datagram: forward as-is so sync scanner can inspect
            return vec![datagram.to_vec()];
        };
        self.stats.rtp_packets += 1;

        let mut out = Vec::new();
        let Some(mut expected) = self.expected_seq else {
            self.expected_seq = Some(seq.wrapping_add(1));
            out.push(payload.to_vec());
            return out;
        };

        let delta = seq.wrapping_sub(expected) as i16;
        if delta == 0 {
            out.push(payload.to_vec());
            expected = expected.wrapping_add(1);
            self.drain_consecutive(&mut expected, &mut out);
            self.expected_seq = Some(expected);
        } else if delta < 0 {
            // Duplicate or late packet behind playout head
            self.stats.duplicate_or_late += 1;
        } else {
            // Out-of-order future packet (`delta > 0`)
            if (delta as usize) > self.max_window * 4 {
                // Large sequence jump (stream restart): flush buffered packets and re-anchor
                self.flush_into(&mut out);
                self.stats.sequence_gaps += 1;
                out.push(payload.to_vec());
                self.expected_seq = Some(seq.wrapping_add(1));
                return out;
            }

            self.window.entry(seq).or_insert_with(|| {
                self.stats.reordered_packets += 1;
                payload.to_vec()
            });

            // If reorder window reached capacity, advance `expected` up to the earliest buffered sequence
            while self.window.len() > self.max_window {
                let Some(min_seq) = self.earliest_buffered_seq(expected) else {
                    break;
                };
                if min_seq != expected {
                    self.stats.sequence_gaps += 1;
                    expected = min_seq;
                }
                self.drain_consecutive(&mut expected, &mut out);
            }
            self.expected_seq = Some(expected);
        }

        out
    }

    pub fn flush(&mut self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        self.flush_into(&mut out);
        out
    }

    fn drain_consecutive(&mut self, expected: &mut u16, out: &mut Vec<Vec<u8>>) {
        while let Some(pkt) = self.window.remove(expected) {
            out.push(pkt);
            *expected = expected.wrapping_add(1);
        }
    }

    fn earliest_buffered_seq(&self, expected: u16) -> Option<u16> {
        self.window
            .keys()
            .copied()
            .min_by_key(|&k| k.wrapping_sub(expected))
    }

    fn flush_into(&mut self, out: &mut Vec<Vec<u8>>) {
        if let Some(expected) = self.expected_seq {
            let mut keys: Vec<u16> = self.window.keys().copied().collect();
            keys.sort_by_key(|&k| k.wrapping_sub(expected));
            for k in keys {
                if let Some(p) = self.window.remove(&k) {
                    out.push(p);
                }
            }
        } else {
            for (_, p) in std::mem::take(&mut self.window) {
                out.push(p);
            }
        }
        self.expected_seq = None;
    }
}

/// Parses an RFC 3550 RTP v2 packet and returns `(sequence_number, inner_payload)`.
pub fn unpack_rtp_payload(pkt: &[u8]) -> Option<(u16, &[u8])> {
    if pkt.len() < 12 {
        return None;
    }
    let version = (pkt[0] >> 6) & 0x03;
    if version != 2 {
        return None;
    }
    let has_padding = (pkt[0] & 0x20) != 0;
    let has_extension = (pkt[0] & 0x10) != 0;
    let csrc_count = (pkt[0] & 0x0F) as usize;

    let seq = u16::from_be_bytes([pkt[2], pkt[3]]);
    let mut offset = 12 + csrc_count * 4;
    if offset > pkt.len() {
        return None;
    }

    if has_extension {
        if offset + 4 > pkt.len() {
            return None;
        }
        let ext_words = u16::from_be_bytes([pkt[offset + 2], pkt[offset + 3]]) as usize;
        offset = offset.saturating_add(4 + ext_words * 4);
        if offset > pkt.len() {
            return None;
        }
    }

    let mut end = pkt.len();
    if has_padding {
        let pad_len = *pkt.last()? as usize;
        if pad_len == 0 || offset + pad_len > end {
            return None;
        }
        end -= pad_len;
    }

    if offset >= end {
        return None;
    }
    Some((seq, &pkt[offset..end]))
}
