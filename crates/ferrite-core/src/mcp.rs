// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Embedded zero-dependency Model Context Protocol (MCP) server for Ferrite.
// Supports:
//   - MCP Streamable HTTP (`2025-03-26`): `POST /mcp`, `GET /mcp`, `DELETE /mcp`
//   - MCP HTTP + SSE (`2024-11-05`): `GET /sse` + `POST /messages`
//   - CLI `--mcp-stdio` JSON-RPC 2.0 bridge forwarding stdin/stdout to the running Ferrite GUI
//
// Exposes 19 MCP tools and 4 MCP resources covering live playback & play options,
// IPTV sources (M3U, Xtream Codes, custom playlists, XMLTV EPG), channels/groups CRUD,
// and persistent application settings.

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::json::{parse_json, push_json_opt_str, push_json_str, JsonValue};
use crate::store::CatalogStore;

pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub const MCP_DEFAULT_PORT: u16 = 9876;

#[derive(Debug, Clone)]
pub struct McpPlayerSnapshot {
    pub is_playing: bool,
    pub is_muted: bool,
    pub volume: f32,
    pub engine_preference: String,
    pub hdr_preference: String,
    pub active_engine: String,
    pub is_multiview: bool,
    pub focused_slot: usize,
    pub show_diagnostics_hud: bool,
    pub show_epg: bool,
    pub current_channel_id: Option<i64>,
    pub current_channel_name: Option<String>,
    pub current_group_name: Option<String>,
    pub current_stream_url: Option<String>,
    pub active_route_idx: usize,
    pub catchup_title: Option<String>,
    pub bitrate_mbps: f64,
    pub resolution: Option<String>,
    pub hdr_format: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_track_index: usize,
    pub active_tab: String,
    pub is_fullscreen: bool,
    pub playback_speed: f32,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub hls_max_height: u32,
    pub incoming_video_codec: Option<String>,
    pub incoming_audio_codec: Option<String>,
    pub incoming_codec: Option<String>,
    pub playback_format: Option<String>,
    pub current_media_item_id: Option<i64>,
}

impl Default for McpPlayerSnapshot {
    fn default() -> Self {
        Self {
            is_playing: false,
            is_muted: false,
            volume: 1.0,
            engine_preference: "auto".to_string(),
            hdr_preference: "auto".to_string(),
            active_engine: "IDLE".to_string(),
            is_multiview: false,
            focused_slot: 0,
            show_diagnostics_hud: true,
            show_epg: false,
            current_channel_id: None,
            current_channel_name: None,
            current_group_name: None,
            current_stream_url: None,
            active_route_idx: 0,
            catchup_title: None,
            bitrate_mbps: 0.0,
            resolution: None,
            hdr_format: None,
            audio_codec: None,
            audio_track_index: 0,
            active_tab: "live_tv".to_string(),
            is_fullscreen: false,
            playback_speed: 1.0,
            position_ms: 0,
            duration_ms: 0,
            hls_max_height: 0,
            incoming_video_codec: None,
            incoming_audio_codec: None,
            incoming_codec: None,
            playback_format: None,
            current_media_item_id: None,
        }
    }
}

impl McpPlayerSnapshot {
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"isPlaying\":");
        out.push_str(if self.is_playing { "true" } else { "false" });
        out.push_str(",\"isMuted\":");
        out.push_str(if self.is_muted { "true" } else { "false" });
        out.push_str(",\"volume\":");
        out.push_str(&format!("{:.3}", self.volume.clamp(0.0, 1.0)));
        out.push_str(",\"enginePreference\":");
        push_json_str(out, &self.engine_preference);
        out.push_str(",\"hdrPreference\":");
        push_json_str(out, &self.hdr_preference);
        out.push_str(",\"activeEngine\":");
        push_json_str(out, &self.active_engine);
        out.push_str(",\"multiViewEnabled\":");
        out.push_str(if self.is_multiview { "true" } else { "false" });
        out.push_str(",\"focusedSlot\":");
        out.push_str(&self.focused_slot.to_string());
        out.push_str(",\"showDiagnosticsHud\":");
        out.push_str(if self.show_diagnostics_hud { "true" } else { "false" });
        out.push_str(",\"showEpg\":");
        out.push_str(if self.show_epg { "true" } else { "false" });
        out.push_str(",\"currentChannelId\":");
        match self.current_channel_id {
            Some(id) => out.push_str(&id.to_string()),
            None => out.push_str("null"),
        }
        out.push_str(",\"currentChannelName\":");
        push_json_opt_str(out, self.current_channel_name.as_deref());
        out.push_str(",\"currentGroupName\":");
        push_json_opt_str(out, self.current_group_name.as_deref());
        out.push_str(",\"currentStreamUrl\":");
        push_json_opt_str(out, self.current_stream_url.as_deref());
        out.push_str(",\"activeRouteIndex\":");
        out.push_str(&self.active_route_idx.to_string());
        out.push_str(",\"catchupTitle\":");
        push_json_opt_str(out, self.catchup_title.as_deref());
        out.push_str(",\"bitrateMbps\":");
        out.push_str(&format!("{:.2}", self.bitrate_mbps));
        out.push_str(",\"resolution\":");
        push_json_opt_str(out, self.resolution.as_deref());
        out.push_str(",\"hdrFormat\":");
        push_json_opt_str(out, self.hdr_format.as_deref());
        out.push_str(",\"audioCodec\":");
        push_json_opt_str(out, self.audio_codec.as_deref());
        out.push_str(",\"audioTrackIndex\":");
        out.push_str(&self.audio_track_index.to_string());
        out.push_str(",\"activeTab\":");
        push_json_str(out, &self.active_tab);
        out.push_str(",\"isFullscreen\":");
        out.push_str(if self.is_fullscreen { "true" } else { "false" });
        out.push_str(",\"playbackSpeed\":");
        out.push_str(&format!("{:.2}", self.playback_speed.clamp(0.25, 4.0)));
        out.push_str(",\"positionMs\":");
        out.push_str(&self.position_ms.max(0).to_string());
        out.push_str(",\"durationMs\":");
        out.push_str(&self.duration_ms.max(0).to_string());
        out.push_str(",\"hlsMaxHeight\":");
        out.push_str(&self.hls_max_height.to_string());
        out.push_str(",\"incomingVideoCodec\":");
        push_json_opt_str(out, self.incoming_video_codec.as_deref());
        out.push_str(",\"incomingAudioCodec\":");
        push_json_opt_str(out, self.incoming_audio_codec.as_deref());
        out.push_str(",\"incomingCodec\":");
        push_json_opt_str(out, self.incoming_codec.as_deref());
        out.push_str(",\"playbackFormat\":");
        push_json_opt_str(out, self.playback_format.as_deref());
        out.push_str(",\"currentMediaItemId\":");
        match self.current_media_item_id {
            Some(id) => out.push_str(&id.to_string()),
            None => out.push_str("null"),
        }
        out.push('}');
    }

    pub fn update_from_json(&mut self, raw_json: &str) {
        let Ok(parsed) = parse_json(raw_json) else {
            return;
        };
        let Some(obj) = parsed.as_object() else {
            return;
        };
        if let Some(v) = obj.get("isPlaying").and_then(JsonValue::as_bool) {
            self.is_playing = v;
        }
        if let Some(v) = obj.get("isMuted").and_then(JsonValue::as_bool) {
            self.is_muted = v;
        }
        if let Some(v) = obj.get("volume").and_then(JsonValue::as_f64) {
            self.volume = (v as f32).clamp(0.0, 1.0);
        }
        if let Some(v) = obj.get("enginePreference").and_then(JsonValue::as_str) {
            self.engine_preference = v.to_string();
        }
        if let Some(v) = obj.get("hdrPreference").and_then(JsonValue::as_str) {
            self.hdr_preference = v.to_string();
        }
        if let Some(v) = obj.get("activeEngine").and_then(JsonValue::as_str) {
            self.active_engine = v.to_string();
        }
        if let Some(v) = obj.get("multiViewEnabled").and_then(JsonValue::as_bool) {
            self.is_multiview = v;
        }
        if let Some(v) = obj.get("focusedSlot").and_then(JsonValue::as_flexible_i64) {
            self.focused_slot = v.max(0) as usize;
        }
        if let Some(v) = obj.get("showDiagnosticsHud").and_then(JsonValue::as_bool) {
            self.show_diagnostics_hud = v;
        }
        if let Some(v) = obj.get("showEpg").and_then(JsonValue::as_bool) {
            self.show_epg = v;
        }
        if let Some(val) = obj.get("currentChannelId") {
            self.current_channel_id = val.as_flexible_i64().filter(|&id| id > 0);
        }
        if let Some(val) = obj.get("currentChannelName") {
            self.current_channel_name = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(val) = obj.get("currentGroupName") {
            self.current_group_name = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(val) = obj.get("currentStreamUrl") {
            self.current_stream_url = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(v) = obj.get("activeRouteIndex").and_then(JsonValue::as_flexible_i64) {
            self.active_route_idx = v.max(0) as usize;
        }
        if let Some(val) = obj.get("catchupTitle") {
            self.catchup_title = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(v) = obj.get("bitrateMbps").and_then(JsonValue::as_f64) {
            self.bitrate_mbps = v;
        }
        if let Some(val) = obj.get("resolution") {
            self.resolution = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(val) = obj.get("hdrFormat") {
            self.hdr_format = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(val) = obj.get("audioCodec") {
            self.audio_codec = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(v) = obj.get("audioTrackIndex").and_then(JsonValue::as_flexible_i64) {
            self.audio_track_index = v.max(0) as usize;
        }
        if let Some(v) = obj.get("activeTab").and_then(JsonValue::as_str) {
            if !v.is_empty() {
                self.active_tab = v.to_string();
            }
        }
        if let Some(v) = obj.get("isFullscreen").and_then(JsonValue::as_bool) {
            self.is_fullscreen = v;
        }
        if let Some(v) = obj.get("playbackSpeed").and_then(JsonValue::as_f64) {
            self.playback_speed = (v as f32).clamp(0.25, 4.0);
        }
        if let Some(v) = obj.get("positionMs").and_then(JsonValue::as_flexible_i64) {
            self.position_ms = v.max(0);
        }
        if let Some(v) = obj.get("durationMs").and_then(JsonValue::as_flexible_i64) {
            self.duration_ms = v.max(0);
        }
        if let Some(v) = obj.get("hlsMaxHeight").and_then(JsonValue::as_flexible_i64) {
            self.hls_max_height = if v <= 0 { 0 } else { (v as u32).clamp(144, 8640) };
        }
        if let Some(val) = obj.get("incomingVideoCodec") {
            self.incoming_video_codec = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(val) = obj.get("incomingAudioCodec") {
            self.incoming_audio_codec = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(val) = obj.get("incomingCodec") {
            self.incoming_codec = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(val) = obj.get("playbackFormat") {
            self.playback_format = val.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(val) = obj.get("currentMediaItemId") {
            self.current_media_item_id = val.as_flexible_i64().filter(|&id| id > 0);
        }
    }
}

pub enum McpCatalogBackend {
    SqlitePath(PathBuf),
    InMemory(Mutex<CatalogStore>),
    SharedStore(Arc<Mutex<CatalogStore>>),
}

impl McpCatalogBackend {
    fn with_store<R>(&self, f: impl FnOnce(&mut CatalogStore) -> Result<R, String>) -> Result<R, String> {
        match self {
            Self::SqlitePath(path) => {
                let mut store = CatalogStore::open(path).map_err(|e| e.to_string())?;
                f(&mut store)
            }
            Self::InMemory(mutex) => {
                let mut guard = mutex.lock().map_err(|_| "Catalog mutex poisoned".to_string())?;
                f(&mut guard)
            }
            Self::SharedStore(arc_mutex) => {
                let mut guard = arc_mutex.lock().map_err(|_| "Catalog mutex poisoned".to_string())?;
                f(&mut guard)
            }
        }
    }
}

pub struct McpSharedContext {
    backend: McpCatalogBackend,
    pub player: Mutex<McpPlayerSnapshot>,
    pub cast: crate::cast::CastManager,
    commands: Mutex<VecDeque<String>>,
    sse_clients: Mutex<Vec<(u64, Arc<Mutex<TcpStream>>)>>,
    pub bind_addr: String,
    pub port: u16,
    pub allow_lan: bool,
    explicit_auth_token: Option<String>,
}

impl McpSharedContext {
    pub fn new(backend: McpCatalogBackend, port: u16, allow_lan: bool) -> Self {
        Self::new_with_auth(backend, port, allow_lan, None)
    }

    pub fn new_with_auth(
        backend: McpCatalogBackend,
        port: u16,
        allow_lan: bool,
        explicit_auth_token: Option<String>,
    ) -> Self {
        let host = if allow_lan { "0.0.0.0" } else { "127.0.0.1" };
        let normalized_token = explicit_auth_token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        Self {
            backend,
            player: Mutex::new(McpPlayerSnapshot::default()),
            cast: crate::cast::CastManager::new(),
            commands: Mutex::new(VecDeque::with_capacity(64)),
            sse_clients: Mutex::new(Vec::new()),
            bind_addr: format!("{}:{}", host, port),
            port,
            allow_lan,
            explicit_auth_token: normalized_token,
        }
    }

    /// Returns the currently required Bearer token, if opt-in authentication is enabled
    /// or if the server is exposed to the LAN (`allow_lan == true`).
    /// Fails closed (`Err`) if the store cannot be read so transient errors never bypass auth.
    pub fn required_auth_token(&self) -> Result<Option<String>, String> {
        if let Some(ref tok) = self.explicit_auth_token {
            return Ok(Some(tok.clone()));
        }
        let allow_lan = self.allow_lan;
        self.backend.with_store(|s| {
            let settings = s.get_settings().map_err(|e| e.to_string())?;
            if settings.mcp_auth_enabled || allow_lan {
                let tok = s.ensure_mcp_auth_token().map_err(|e| e.to_string())?;
                Ok(Some(tok))
            } else {
                Ok(None)
            }
        })
    }

    pub fn push_command_json(&self, json_obj: String) {
        if let Ok(mut q) = self.commands.lock() {
            if q.len() >= 256 {
                q.pop_front();
            }
            q.push_back(json_obj);
        }
    }

    pub fn poll_commands_json(&self) -> String {
        let Ok(mut q) = self.commands.lock() else {
            return "[]".to_string();
        };
        if q.is_empty() {
            return "[]".to_string();
        }
        let mut out = String::from("[");
        let mut first = true;
        while let Some(cmd) = q.pop_front() {
            if !first {
                out.push(',');
            }
            first = false;
            out.push_str(&cmd);
        }
        out.push(']');
        out
    }

    pub fn update_player_status_json(&self, status_json: &str) {
        if let Ok(mut p) = self.player.lock() {
            p.update_from_json(status_json);
        }
    }

    fn broadcast_sse_message(&self, json_rpc_payload: &str) {
        let snapshot: Vec<(u64, Arc<Mutex<TcpStream>>)> = {
            let Ok(clients) = self.sse_clients.lock() else {
                return;
            };
            if clients.is_empty() {
                return;
            }
            clients.clone()
        };
        let frame = format!("event: message\ndata: {}\n\n", json_rpc_payload);
        let mut dead_ids = Vec::new();
        for (cid, client_mutex) in snapshot {
            let ok = if let Ok(mut stream) = client_mutex.lock() {
                stream.write_all(frame.as_bytes()).is_ok() && stream.flush().is_ok()
            } else {
                false
            };
            if !ok {
                dead_ids.push(cid);
            }
        }
        if !dead_ids.is_empty() {
            if let Ok(mut clients) = self.sse_clients.lock() {
                clients.retain(|(cid, _)| !dead_ids.contains(cid));
            }
        }
    }
}

pub struct McpServer {
    pub ctx: Arc<McpSharedContext>,
    stop_flag: Arc<AtomicBool>,
    listener_thread: Option<JoinHandle<()>>,
}

impl McpServer {
    pub fn start_with_shared_store(
        store: Arc<Mutex<CatalogStore>>,
        port: u16,
        allow_lan: bool,
    ) -> Result<Self, String> {
        Self::start_with_shared_store_and_cast(store, crate::cast::CastManager::new(), port, allow_lan)
    }

    pub fn start_with_shared_store_and_cast(
        store: Arc<Mutex<CatalogStore>>,
        cast: crate::cast::CastManager,
        port: u16,
        allow_lan: bool,
    ) -> Result<Self, String> {
        let maybe_path = store
            .lock()
            .ok()
            .and_then(|guard| guard.db_path().map(|p| p.to_path_buf()));
        let backend = match maybe_path {
            Some(path) => McpCatalogBackend::SqlitePath(path),
            None => McpCatalogBackend::SharedStore(store),
        };
        Self::start_with_backend_and_cast(backend, cast, port, allow_lan)
    }

    pub fn start_with_db_path(
        db_path: Option<PathBuf>,
        port: u16,
        allow_lan: bool,
    ) -> Result<Self, String> {
        let backend = match db_path {
            Some(p) => McpCatalogBackend::SqlitePath(p),
            None => McpCatalogBackend::InMemory(Mutex::new(
                CatalogStore::open_in_memory().map_err(|e| e.to_string())?,
            )),
        };
        Self::start_with_backend(backend, port, allow_lan)
    }

    pub fn start_with_backend(
        backend: McpCatalogBackend,
        port: u16,
        allow_lan: bool,
    ) -> Result<Self, String> {
        Self::start_with_backend_and_cast(backend, crate::cast::CastManager::new(), port, allow_lan)
    }

    pub fn start_with_backend_and_cast(
        backend: McpCatalogBackend,
        cast: crate::cast::CastManager,
        port: u16,
        allow_lan: bool,
    ) -> Result<Self, String> {
        Self::start_with_backend_cast_and_auth(backend, cast, port, allow_lan, None)
    }

    pub fn start_with_backend_cast_and_auth(
        backend: McpCatalogBackend,
        cast: crate::cast::CastManager,
        port: u16,
        allow_lan: bool,
        explicit_auth_token: Option<String>,
    ) -> Result<Self, String> {
        let host = if allow_lan { "0.0.0.0" } else { "127.0.0.1" };
        let listener = TcpListener::bind((host, port))
            .map_err(|e| format!("Failed to bind MCP server on {}:{}: {}", host, port, e))?;
        let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Failed to set nonblocking MCP listener: {}", e))?;

        let mut shared =
            McpSharedContext::new_with_auth(backend, actual_port, allow_lan, explicit_auth_token);
        shared.cast = cast;
        // Eagerly ensure a bearer token exists if LAN access or opt-in auth is active.
        let _ = shared.required_auth_token();
        let ctx = Arc::new(shared);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let active_conns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        const MAX_CONCURRENT_MCP_CONNS: usize = 32;

        let w_ctx = Arc::clone(&ctx);
        let w_stop = Arc::clone(&stop_flag);
        let w_conns = Arc::clone(&active_conns);

        let handle = thread::Builder::new()
            .name("ferrite-mcp-http".to_string())
            .spawn(move || {
                while !w_stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _peer)) => {
                            let prev = w_conns.fetch_add(1, Ordering::AcqRel);
                            if prev >= MAX_CONCURRENT_MCP_CONNS {
                                w_conns.fetch_sub(1, Ordering::AcqRel);
                                drop(stream);
                                continue;
                            }
                            let c_ctx = Arc::clone(&w_ctx);
                            let c_stop = Arc::clone(&w_stop);
                            let c_conns = Arc::clone(&w_conns);
                            if thread::Builder::new()
                                .name("ferrite-mcp-conn".to_string())
                                .spawn(move || {
                                    handle_http_connection(stream, &c_ctx, &c_stop);
                                    c_conns.fetch_sub(1, Ordering::AcqRel);
                                })
                                .is_err()
                            {
                                w_conns.fetch_sub(1, Ordering::AcqRel);
                            }
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(80));
                        }
                        Err(_) => {
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
                if let Ok(mut clients) = w_ctx.sse_clients.lock() {
                    for (_, s) in clients.drain(..) {
                        if let Ok(stream) = s.lock() {
                            let _ = stream.shutdown(Shutdown::Both);
                        }
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn MCP server thread: {}", e))?;

        Ok(Self {
            ctx,
            stop_flag,
            listener_thread: Some(handle),
        })
    }

    pub fn port(&self) -> u16 {
        self.ctx.port
    }

    pub fn auth_token(&self) -> Option<String> {
        self.ctx.required_auth_token().ok().flatten()
    }

    pub fn endpoint_url(&self) -> String {
        let host = if self.ctx.allow_lan {
            detect_lan_ipv4().unwrap_or_else(|| "127.0.0.1".to_string())
        } else {
            "127.0.0.1".to_string()
        };
        format!("http://{}:{}/mcp", host, self.ctx.port)
    }

    pub fn poll_commands_json(&self) -> String {
        self.ctx.poll_commands_json()
    }

    pub fn update_player_status_json(&self, status_json: &str) {
        self.ctx.update_player_status_json(status_json);
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.listener_thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn detect_lan_ipv4() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    if ip.is_loopback() {
        None
    } else {
        Some(ip.to_string())
    }
}

// ============================================================================
// CLI `--mcp-stdio` Bridge Mode (forwards stdin/stdout JSON-RPC to 127.0.0.1:port)
// ============================================================================

pub fn run_stdio_proxy(host: &str, port: u16) -> i32 {
    let token = std::env::var("FERRITE_MCP_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match forward_jsonrpc_over_http_with_token(host, port, trimmed, token.as_deref()) {
            Ok(Some(resp_body)) if !resp_body.trim().is_empty() => {
                // Ensure single-line JSON output per MCP stdio framing rules
                let single_line = resp_body.replace(['\r', '\n'], "");
                let _ = writeln!(stdout, "{}", single_line);
                let _ = stdout.flush();
            }
            Ok(_) => {}
            Err(err_msg) => {
                // Echo back a clean JSON-RPC error if the request had an id
                if let Ok(parsed) = parse_json(trimmed) {
                    if let Some(obj) = parsed.as_object() {
                        if let Some(id_val) = obj.get("id") {
                            let mut err_out = String::from("{\"jsonrpc\":\"2.0\",\"id\":");
                            id_val.to_json(&mut err_out);
                            err_out.push_str(",\"error\":{\"code\":-32001,\"message\":");
                            push_json_str(&mut err_out, &err_msg);
                            err_out.push_str("}}");
                            let _ = writeln!(stdout, "{}", err_out);
                            let _ = stdout.flush();
                        }
                    }
                }
            }
        }
    }
    0
}

#[cfg(test)]
fn forward_jsonrpc_over_http(host: &str, port: u16, json_body: &str) -> Result<Option<String>, String> {
    forward_jsonrpc_over_http_with_token(host, port, json_body, None)
}

fn forward_jsonrpc_over_http_with_token(
    host: &str,
    port: u16,
    json_body: &str,
    bearer_token: Option<&str>,
) -> Result<Option<String>, String> {
    let addr = if host.contains(':') && !host.starts_with('[') {
        format!("[{}]:{}", host, port)
    } else {
        format!("{}:{}", host, port)
    };
    let mut stream = TcpStream::connect(&addr).map_err(|_| {
        format!(
            "Ferrite MCP server is not reachable at http://{}/mcp. Launch Ferrite and enable 'MCP Server' in Preferences.",
            addr
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let bytes = json_body.as_bytes();
    let auth_line = match bearer_token {
        Some(tok) if !tok.is_empty() => format!("Authorization: Bearer {}\r\n", tok),
        _ => String::new(),
    };
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {}\r\n{}Content-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        addr,
        auth_line,
        bytes.len()
    );
    stream
        .write_all(req.as_bytes())
        .and_then(|_| stream.write_all(bytes))
        .and_then(|_| stream.flush())
        .map_err(|e| e.to_string())?;

    let mut raw_resp = Vec::new();
    stream
        .take((16u64 * 1024 * 1024).saturating_add(65_536))
        .read_to_end(&mut raw_resp)
        .map_err(|e| e.to_string())?;
    let resp_str = String::from_utf8_lossy(&raw_resp);
    let Some(split_idx) = resp_str.find("\r\n\r\n") else {
        return Ok(None);
    };
    let hdr = &resp_str[..split_idx];
    if hdr.starts_with("HTTP/1.1 401") || hdr.starts_with("HTTP/1.0 401") {
        return Err(
            "MCP server requires Bearer authentication (set FERRITE_MCP_TOKEN from Ferrite Preferences)."
                .to_string(),
        );
    }
    if hdr.starts_with("HTTP/1.1 403") || hdr.starts_with("HTTP/1.0 403") {
        return Err("MCP server rejected request origin or host header.".to_string());
    }
    if hdr.starts_with("HTTP/1.1 202") || hdr.starts_with("HTTP/1.0 202") {
        return Ok(None);
    }
    Ok(Some(resp_str[split_idx + 4..].trim().to_string()))
}

// ============================================================================
// Minimal HTTP/1.1 + SSE Transport Handler (with DNS-Rebinding, CORS & Bearer Auth)
// ============================================================================

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim();
    if trimmed.is_empty()
        || trimmed.contains(['@', '/', '\\', ' ', '\t', '\r', '\n', '\0'])
    {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix("[::1]") {
        if rest.is_empty() {
            return true;
        }
        return rest
            .strip_prefix(':')
            .is_some_and(|p| !p.is_empty() && p.parse::<u16>().is_ok());
    }
    let (bare, port_opt) = match trimmed.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (trimmed, None),
    };
    if let Some(p) = port_opt {
        if p.is_empty() || p.parse::<u16>().is_err() {
            return false;
        }
    }
    bare.eq_ignore_ascii_case("localhost") || bare == "127.0.0.1"
}

fn is_allowed_mcp_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    if trimmed.contains(['\r', '\n', '\0', ' ', '\t', '@', '?', '#']) {
        return false;
    }
    let Some(rest) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    else {
        return false;
    };
    if rest.contains('/') {
        return false;
    }
    is_loopback_host(rest)
}

fn cors_header_line(allowed_origin: Option<&str>) -> String {
    match allowed_origin {
        Some(orig) => format!("Access-Control-Allow-Origin: {}\r\nVary: Origin\r\n", orig),
        None => String::new(),
    }
}

fn read_bounded_line(
    reader: &mut BufReader<TcpStream>,
    max_bytes: usize,
) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut limited = reader.take((max_bytes + 1) as u64);
    let n = limited.read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "HTTP line too long",
        ));
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn handle_http_connection(stream: TcpStream, ctx: &Arc<McpSharedContext>, stop: &AtomicBool) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let Ok(mut write_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let request_line = match read_bounded_line(&mut reader, 8192) {
            Ok(Some(l)) => l,
            Ok(None) | Err(_) => break,
        };
        let trimmed_req = request_line.trim();
        if trimmed_req.is_empty() {
            continue;
        }

        let mut parts = trimmed_req.split_whitespace();
        let method = parts.next().unwrap_or("");
        let raw_path = parts.next().unwrap_or("/");
        let path_only = raw_path.split('?').next().unwrap_or(raw_path);

        let mut content_length: usize = 0;
        let mut accept_sse = false;
        let mut close_conn = false;
        let mut host_hdr: Option<String> = None;
        let mut origin_hdr: Option<String> = None;
        let mut auth_hdr: Option<String> = None;
        let mut header_count: usize = 0;
        let mut bad_headers = false;

        loop {
            let hdr_line = match read_bounded_line(&mut reader, 8192) {
                Ok(Some(l)) => l,
                Ok(None) => break,
                Err(_) => {
                    bad_headers = true;
                    break;
                }
            };
            if hdr_line == "\r\n" || hdr_line == "\n" {
                break;
            }
            header_count += 1;
            if header_count > 64 {
                bad_headers = true;
                break;
            }
            if let Some((k, v)) = hdr_line.split_once(':') {
                let kl = k.trim().to_ascii_lowercase();
                let vl = v.trim();
                if kl == "content-length" {
                    content_length = match vl.parse::<usize>() {
                        Ok(len) if len <= 16 * 1024 * 1024 => len,
                        _ => {
                            bad_headers = true;
                            break;
                        }
                    };
                } else if kl == "accept" && vl.to_ascii_lowercase().contains("text/event-stream") {
                    accept_sse = true;
                } else if kl == "connection" && vl.eq_ignore_ascii_case("close") {
                    close_conn = true;
                } else if kl == "host" {
                    host_hdr = Some(vl.to_string());
                } else if kl == "origin" {
                    origin_hdr = Some(vl.to_string());
                } else if kl == "authorization" {
                    auth_hdr = Some(vl.to_string());
                }
            }
        }

        if bad_headers {
            let _ = write_http_json_with_headers(
                &mut write_stream,
                "400 Bad Request",
                "{\"error\":\"bad_request\"}",
                true,
                "",
            );
            break;
        }

        // 1. DNS rebinding protection on loopback-only listeners (require valid loopback Host header).
        if !ctx.allow_lan {
            let host_ok = host_hdr.as_deref().is_some_and(is_loopback_host);
            if !host_ok {
                let _ = write_http_json_with_headers(
                    &mut write_stream,
                    "403 Forbidden",
                    "{\"error\":\"invalid_host\"}",
                    true,
                    "",
                );
                break;
            }
        }

        // 2. Reject non-loopback browser Origins (prevents drive-by cross-origin MCP calls).
        let validated_origin: Option<&str> = match origin_hdr.as_deref() {
            Some(orig) if is_allowed_mcp_origin(orig) => Some(orig),
            Some(_) => {
                let _ = write_http_json_with_headers(
                    &mut write_stream,
                    "403 Forbidden",
                    "{\"error\":\"origin_forbidden\"}",
                    true,
                    "",
                );
                break;
            }
            None => None,
        };
        let cors = cors_header_line(validated_origin);

        if method.eq_ignore_ascii_case("OPTIONS") {
            let resp = format!(
                "HTTP/1.1 204 No Content\r\n\
                 {}\
                 Access-Control-Allow-Methods: GET, POST, DELETE, OPTIONS\r\n\
                 Access-Control-Allow-Headers: Content-Type, Accept, Authorization, Mcp-Session-Id\r\n\
                 Content-Length: 0\r\n\r\n",
                cors
            );
            let _ = write_stream.write_all(resp.as_bytes());
            let _ = write_stream.flush();
            if close_conn {
                break;
            }
            continue;
        }

        // 3. Opt-in Bearer Token Authentication (fail closed on store errors, validated BEFORE body allocation).
        let expected_token_opt = match ctx.required_auth_token() {
            Ok(opt) => opt,
            Err(_) => {
                let _ = write_http_json_with_headers(
                    &mut write_stream,
                    "503 Service Unavailable",
                    "{\"error\":\"auth_unavailable\"}",
                    true,
                    &cors,
                );
                break;
            }
        };
        if let Some(expected_token) = expected_token_opt {
            let provided = auth_hdr
                .as_deref()
                .and_then(|v| {
                    let (scheme, tok) = v.split_once(' ')?;
                    if scheme.eq_ignore_ascii_case("bearer") {
                        Some(tok.trim())
                    } else {
                        None
                    }
                })
                .unwrap_or("");
            if !constant_time_eq(provided.as_bytes(), expected_token.as_bytes()) {
                let extra = format!(
                    "{}WWW-Authenticate: Bearer realm=\"Ferrite MCP\"\r\n",
                    cors
                );
                let _ = write_http_json_with_headers(
                    &mut write_stream,
                    "401 Unauthorized",
                    "{\"error\":\"unauthorized\",\"message\":\"Bearer token required. Copy the MCP token from Ferrite Preferences.\"}",
                    true,
                    &extra,
                );
                break;
            }
        }

        let mut body = Vec::with_capacity(content_length.min(64 * 1024));
        if content_length > 0 {
            let mut limited = reader.by_ref().take(content_length as u64);
            if limited.read_to_end(&mut body).is_err() || body.len() != content_length {
                break;
            }
        }

        if method.eq_ignore_ascii_case("DELETE") {
            let resp = format!(
                "HTTP/1.1 200 OK\r\n{}Content-Length: 0\r\n\r\n",
                cors
            );
            let _ = write_stream.write_all(resp.as_bytes());
            let _ = write_stream.flush();
            break;
        }

        if method.eq_ignore_ascii_case("GET")
            && (path_only == "/sse" || (path_only == "/mcp" && accept_sse))
        {
            const MAX_CONCURRENT_SSE_CLIENTS: usize = 8;
            static SSE_CLIENT_ID: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(1);

            struct SseClientGuard<'a> {
                ctx: &'a McpSharedContext,
                id: u64,
            }
            impl Drop for SseClientGuard<'_> {
                fn drop(&mut self) {
                    if let Ok(mut list) = self.ctx.sse_clients.lock() {
                        list.retain(|(cid, _)| *cid != self.id);
                    }
                }
            }

            let Ok(client_clone) = write_stream.try_clone() else {
                break;
            };
            let _ = client_clone.set_write_timeout(Some(Duration::from_secs(2)));
            let shared_stream = Arc::new(Mutex::new(client_clone));
            let client_id = SSE_CLIENT_ID.fetch_add(1, Ordering::Relaxed);
            let admitted = match ctx.sse_clients.lock() {
                Ok(mut list) if list.len() < MAX_CONCURRENT_SSE_CLIENTS => {
                    list.push((client_id, Arc::clone(&shared_stream)));
                    true
                }
                _ => false,
            };
            if !admitted {
                let _ = write_http_json_with_headers(
                    &mut write_stream,
                    "503 Service Unavailable",
                    "{\"error\":\"sse_capacity_exceeded\"}",
                    true,
                    &cors,
                );
                break;
            }
            let _sse_guard = SseClientGuard {
                ctx: ctx.as_ref(),
                id: client_id,
            };

            let sse_hdr = format!(
                "HTTP/1.1 200 OK\r\n\
                 Content-Type: text/event-stream\r\n\
                 Cache-Control: no-cache\r\n\
                 Connection: keep-alive\r\n\
                 {}\r\n\
                 event: endpoint\n\
                 data: /messages\n\n",
                cors
            );
            let init_ok = shared_stream
                .lock()
                .ok()
                .is_some_and(|mut s| s.write_all(sse_hdr.as_bytes()).is_ok() && s.flush().is_ok());
            if !init_ok {
                break;
            }
            while !stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_secs(12));
                let ka_ok = shared_stream.lock().ok().is_some_and(|mut s| {
                    s.write_all(b": keepalive\n\n").is_ok() && s.flush().is_ok()
                });
                if !ka_ok {
                    break;
                }
            }
            break;
        }

        if method.eq_ignore_ascii_case("GET") {
            let auth_required = ctx.required_auth_token().map(|t| t.is_some()).unwrap_or(true);
            let info = format!(
                "{{\"server\":\"ferrite-mcp\",\"version\":\"0.3.0\",\"protocolVersion\":\"{}\",\"authRequired\":{},\"endpoints\":{{\"streamableHttp\":\"/mcp\",\"sse\":\"/sse\"}}}}",
                MCP_PROTOCOL_VERSION,
                if auth_required { "true" } else { "false" }
            );
            let _ = write_http_json_with_headers(&mut write_stream, "200 OK", &info, close_conn, &cors);
            if close_conn {
                break;
            }
            continue;
        }

        if method.eq_ignore_ascii_case("POST") {
            let body_str = String::from_utf8_lossy(&body);
            match handle_jsonrpc_payload(ctx, &body_str) {
                Some(resp_json) => {
                    if path_only.starts_with("/messages") {
                        ctx.broadcast_sse_message(&resp_json);
                    }
                    if write_http_json_with_headers(&mut write_stream, "200 OK", &resp_json, close_conn, &cors).is_err() {
                        break;
                    }
                }
                None => {
                    let hdr = format!(
                        "HTTP/1.1 202 Accepted\r\n{}Mcp-Session-Id: ferrite-mcp\r\nContent-Length: 0\r\nConnection: {}\r\n\r\n",
                        cors,
                        if close_conn { "close" } else { "keep-alive" }
                    );
                    if write_stream.write_all(hdr.as_bytes()).is_err() || write_stream.flush().is_err() {
                        break;
                    }
                }
            }
            if close_conn {
                break;
            }
            continue;
        }

        let _ = write_http_json_with_headers(
            &mut write_stream,
            "405 Method Not Allowed",
            "{\"error\":\"method_not_allowed\"}",
            true,
            &cors,
        );
        break;
    }
}

fn write_http_json_with_headers(
    stream: &mut TcpStream,
    status: &str,
    json_body: &str,
    close_conn: bool,
    extra_headers: &str,
) -> std::io::Result<()> {
    let bytes = json_body.as_bytes();
    let hdr = format!(
        "HTTP/1.1 {}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         {}\
         Mcp-Session-Id: ferrite-mcp\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Content-Length: {}\r\n\
         Connection: {}\r\n\r\n",
        status,
        extra_headers,
        bytes.len(),
        if close_conn { "close" } else { "keep-alive" }
    );
    stream.write_all(hdr.as_bytes())?;
    stream.write_all(bytes)?;
    stream.flush()
}

// ============================================================================
// JSON-RPC 2.0 & Official MCP Request Dispatcher
// ============================================================================

pub fn handle_jsonrpc_payload(ctx: &McpSharedContext, raw_payload: &str) -> Option<String> {
    let parsed = match parse_json(raw_payload) {
        Ok(v) => v,
        Err(msg) => {
            let mut out = String::from("{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32700,\"message\":");
            push_json_str(&mut out, &format!("Parse error: {}", msg));
            out.push_str("}}");
            return Some(out);
        }
    };

    const MAX_MCP_BATCH_ITEMS: usize = 64;
    const MAX_MCP_BATCH_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
    match parsed {
        JsonValue::Array(items) => {
            if items.len() > MAX_MCP_BATCH_ITEMS {
                return Some(
                    "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32600,\"message\":\"Batch request exceeds maximum of 64 items\"}}"
                        .to_string(),
                );
            }
            let mut responses = Vec::new();
            let mut total_bytes = 2usize;
            for item in &items {
                if let Some(r) = dispatch_single_jsonrpc(ctx, item) {
                    total_bytes = total_bytes.saturating_add(r.len() + 1);
                    if total_bytes > MAX_MCP_BATCH_RESPONSE_BYTES {
                        return Some(
                            "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32603,\"message\":\"Batch response exceeded maximum allowed size\"}}"
                                .to_string(),
                        );
                    }
                    responses.push(r);
                }
            }
            if responses.is_empty() {
                None
            } else {
                Some(format!("[{}]", responses.join(",")))
            }
        }
        single => dispatch_single_jsonrpc(ctx, &single),
    }
}

fn dispatch_single_jsonrpc(ctx: &McpSharedContext, req: &JsonValue) -> Option<String> {
    let Some(obj) = req.as_object() else {
        return Some(
            "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32600,\"message\":\"Invalid Request\"}}"
                .to_string(),
        );
    };

    let id_opt = obj.get("id");
    let method = obj.get("method").and_then(JsonValue::as_str).unwrap_or("");
    let params = obj.get("params");

    // JSON-RPC notifications (no `id` field) return no response body
    if id_opt.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id_val = id_opt.unwrap();

    let result = match method {
        "initialize" => Ok(build_initialize_result(params)),
        "ping" => Ok("{}".to_string()),
        "tools/list" => Ok(build_tools_list_json()),
        "tools/call" => execute_tool_call(ctx, params),
        "resources/list" => Ok(build_resources_list_json()),
        "resources/read" => execute_resource_read(ctx, params),
        "prompts/list" => Ok("{\"prompts\":[]}".to_string()),
        _ => Err((-32601, format!("Method not found: {}", method))),
    };

    let mut out = String::from("{\"jsonrpc\":\"2.0\",\"id\":");
    id_val.to_json(&mut out);
    match result {
        Ok(res_json) => {
            out.push_str(",\"result\":");
            out.push_str(&res_json);
        }
        Err((code, msg)) => {
            out.push_str(",\"error\":{\"code\":");
            out.push_str(&code.to_string());
            out.push_str(",\"message\":");
            push_json_str(&mut out, &msg);
            out.push('}');
        }
    }
    out.push('}');
    Some(out)
}

fn build_initialize_result(params: Option<&JsonValue>) -> String {
    // Negotiate client's requested protocolVersion when compatible
    let client_ver = params
        .and_then(JsonValue::as_object)
        .and_then(|o| o.get("protocolVersion"))
        .and_then(JsonValue::as_str)
        .unwrap_or(MCP_PROTOCOL_VERSION);
    let negotiated = match client_ver {
        "2024-11-05" | "2025-03-26" | "2025-06-18" => client_ver,
        _ => MCP_PROTOCOL_VERSION,
    };

    let mut out = String::from("{\"protocolVersion\":");
    push_json_str(&mut out, negotiated);
    out.push_str(
        ",\"capabilities\":{\"tools\":{\"listChanged\":false},\"resources\":{\"listChanged\":false},\"prompts\":{\"listChanged\":false}}\
         ,\"serverInfo\":{\"name\":\"ferrite-iptv\",\"version\":\"0.3.0\"}\
         ,\"instructions\":\"Control Ferrite IPTV live playback, Multi-View, catch-up archive, M3U/Xtream sources, channels, EPG, and player settings.\"}",
    );
    out
}

fn tool_text_result(text: &str, is_error: bool) -> String {
    let mut out = String::from("{\"content\":[{\"type\":\"text\",\"text\":");
    push_json_str(&mut out, text);
    out.push_str("}],\"isError\":");
    out.push_str(if is_error { "true" } else { "false" });
    out.push('}');
    out
}

// ============================================================================
// MCP Resources (`ferrite://status`, `ferrite://sources`, `ferrite://settings`, `ferrite://channels/favorites`)
// ============================================================================

fn build_resources_list_json() -> String {
    String::from(
        "{\"resources\":[\
            {\"uri\":\"ferrite://status\",\"name\":\"Live Playback Status\",\"description\":\"Current channel, volume, active hardware engine, Multi-View state, and stream telemetry\",\"mimeType\":\"application/json\"},\
            {\"uri\":\"ferrite://sources\",\"name\":\"IPTV Sources & Playlists\",\"description\":\"All configured M3U, Xtream Codes, and custom playlist sources\",\"mimeType\":\"application/json\"},\
            {\"uri\":\"ferrite://channels/favorites\",\"name\":\"Favorite Channels\",\"description\":\"Starred favorite IPTV channels\",\"mimeType\":\"application/json\"},\
            {\"uri\":\"ferrite://settings\",\"name\":\"Ferrite Application Settings\",\"description\":\"Persistent player, buffer, HUD, and MCP server settings\",\"mimeType\":\"application/json\"}\
        ]}",
    )
}

fn execute_resource_read(
    ctx: &McpSharedContext,
    params: Option<&JsonValue>,
) -> Result<String, (i32, String)> {
    let uri = params
        .and_then(JsonValue::as_object)
        .and_then(|o| o.get("uri"))
        .and_then(JsonValue::as_str)
        .ok_or_else(|| (-32602, "Missing `uri` parameter".to_string()))?;

    let payload = match uri {
        "ferrite://status" => {
            let mut s = String::new();
            if let Ok(p) = ctx.player.lock() {
                p.to_json(&mut s);
            } else {
                s.push_str("{}");
            }
            s
        }
        "ferrite://sources" => ctx
            .backend
            .with_store(|store| {
                let list = store.list_playlists().map_err(|e| e.to_string())?;
                let mut s = String::from("[");
                for (i, pl) in list.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    pl.to_json(&mut s);
                }
                s.push(']');
                Ok(s)
            })
            .map_err(|e| (-32000, e))?,
        "ferrite://channels/favorites" => ctx
            .backend
            .with_store(|store| {
                let list = store.list_channels(None, None, true).map_err(|e| e.to_string())?;
                let mut s = String::from("[");
                for (i, ch) in list.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    ch.to_json(&mut s);
                }
                s.push(']');
                Ok(s)
            })
            .map_err(|e| (-32000, e))?,
        "ferrite://settings" => ctx
            .backend
            .with_store(|store| {
                let st = store.get_settings().map_err(|e| e.to_string())?;
                let mut s = String::new();
                st.to_json_redacted(&mut s);
                Ok(s)
            })
            .map_err(|e| (-32000, e))?,
        _ => return Err((-32602, format!("Unknown resource URI: {}", uri))),
    };

    let mut out = String::from("{\"contents\":[{\"uri\":");
    push_json_str(&mut out, uri);
    out.push_str(",\"mimeType\":\"application/json\",\"text\":");
    push_json_str(&mut out, &payload);
    out.push_str("}]}");
    Ok(out)
}

// ============================================================================
// MCP Tools Registry & Execution (21 Tools)
// ============================================================================

fn build_tools_list_json() -> String {
    String::from(
        r#"{"tools":[
{"name":"playback_status","description":"Get live playback status, current channel, active hardware/software decode engine, HDR/audio state, cast session, volume, Multi-View state, and stream diagnostics.","inputSchema":{"type":"object","properties":{}}},
{"name":"playback_play_channel","description":"Start playing a channel by channel_id or fuzzy channel_name search, optionally targeting a backup stream route or Multi-View tile slot.","inputSchema":{"type":"object","properties":{"channel_id":{"type":"integer","description":"Exact channel ID"},"channel_name":{"type":"string","description":"Channel name search query if channel_id is omitted"},"route_index":{"type":"integer","description":"Optional backup stream line index (0-based)"},"slot":{"type":"integer","description":"Optional Multi-View slot index (0..3)"}}}},
{"name":"playback_control","description":"Control live or VOD video playback transport: play, pause, toggle_play_pause, stop, next_channel, previous_channel, return_to_live, toggle_pip, enter_fullscreen, exit_fullscreen, toggle_fullscreen, skip_forward, skip_backward, seek, or set_speed.","inputSchema":{"type":"object","properties":{"action":{"type":"string","enum":["play","pause","toggle_play_pause","stop","next_channel","previous_channel","return_to_live","toggle_pip","enter_fullscreen","exit_fullscreen","toggle_fullscreen","skip_forward","skip_backward","seek","set_speed"]},"position_ms":{"type":"integer","description":"Target seek position in milliseconds when action=seek"},"delta_ms":{"type":"integer","description":"Skip delta in milliseconds for skip_forward/skip_backward (default 10000)"},"speed":{"type":"number","description":"Playback rate (0.5 to 2.0) when action=set_speed"}},"required":["action"]}},
{"name":"playback_set_audio","description":"Set player audio volume (0.0 to 1.0) and/or mute state.","inputSchema":{"type":"object","properties":{"volume":{"type":"number","description":"Volume level from 0.0 to 1.0"},"muted":{"type":"boolean","description":"Mute or unmute audio"}}}},
{"name":"playback_set_options","description":"Change play options including engine_preference (auto, rust, native_fallback), decode_mode (auto, hardware, software), hdr_preference (auto, dolby_vision, hdr10, hlg, sdr), hls_max_height (0=Auto, 360, 480, 720, 1080, 1440, 2160), playback_speed, audio_track_index, subtitles_enabled, subtitle_track_index (-1=off), subtitle_delay_ms, subtitle_scale, background_play_offscreen, backup route_index, multi_view_enabled, focused_slot, show_diagnostics_hud, or show_epg.","inputSchema":{"type":"object","properties":{"engine_preference":{"type":"string","enum":["auto","rust","native_fallback"]},"decode_mode":{"type":"string","enum":["auto","hardware","software"]},"hdr_preference":{"type":"string","enum":["auto","dolby_vision","hdr10","hlg","sdr"]},"hls_max_height":{"type":"integer","description":"Maximum HLS M3U8 variant vertical resolution (0 for Auto)"},"playback_speed":{"type":"number"},"audio_track_index":{"type":"integer"},"subtitles_enabled":{"type":"boolean"},"subtitle_track_index":{"type":"integer","description":"0-based subtitle track index, or -1 to disable subtitles"},"subtitle_delay_ms":{"type":"integer"},"subtitle_scale":{"type":"number"},"background_play_offscreen":{"type":"boolean"},"route_index":{"type":"integer"},"multi_view_enabled":{"type":"boolean"},"focused_slot":{"type":"integer"},"show_diagnostics_hud":{"type":"boolean"},"show_epg":{"type":"boolean"}}}},
{"name":"playback_play_catchup","description":"Play an archived catch-up TV programme on a channel by programme_id or [start_ts, stop_ts] Unix timestamps.","inputSchema":{"type":"object","properties":{"channel_id":{"type":"integer"},"programme_id":{"type":"integer"},"start_ts":{"type":"integer"},"stop_ts":{"type":"integer"}},"required":["channel_id"]}},
{"name":"cast_discover_and_list","description":"Discover DLNA/UPnP MediaRenderers, AirPlay receivers, and Google Cast devices on the IPv4/IPv6 LAN, or register a manual cast receiver endpoint.","inputSchema":{"type":"object","properties":{"timeout_ms":{"type":"integer","description":"Discovery scan window in milliseconds (default 900)"},"add_manual_name":{"type":"string"},"add_manual_protocol":{"type":"string","enum":["dlna","airplay","google_cast"]},"add_manual_endpoint":{"type":"string","description":"Host:port or DLNA UPnP XML description URL"}}}},
{"name":"cast_control","description":"Start casting the current or specified stream to a DLNA, AirPlay, or Google Cast device (action=cast), or control active remote casting (play, pause, stop, set_volume, mute, unmute).","inputSchema":{"type":"object","properties":{"action":{"type":"string","enum":["cast","play","pause","stop","set_volume","mute","unmute","status"]},"device_id":{"type":"string","description":"Target cast device ID when action=cast"},"channel_id":{"type":"integer","description":"Optional channel_id to cast (defaults to currently playing channel)"},"stream_url":{"type":"string","description":"Optional explicit stream URL override"},"title":{"type":"string"},"volume":{"type":"number"}},"required":["action"]}},
{"name":"sources_list","description":"List all configured IPTV sources/playlists (M3U, Xtream Codes, and custom playlists).","inputSchema":{"type":"object","properties":{}}},
{"name":"sources_add_m3u","description":"Add an M3U/M3U8 or #genre# TXT IPTV source from a remote url or inline raw_text, or create an empty custom source.","inputSchema":{"type":"object","properties":{"name":{"type":"string","description":"Display name for the source"},"url":{"type":"string","description":"Remote M3U/M3U8 URL"},"raw_text":{"type":"string","description":"Inline #EXTM3U or #genre# playlist content"},"epg_url":{"type":"string","description":"Optional XMLTV (.xml or .xml.gz) guide URL"}},"required":["name"]}},
{"name":"sources_add_xtream","description":"Add an Xtream Codes IPTV account (imports live categories, dual MPEG-TS/HLS lines, connection limits, catch-up rules, and XMLTV EPG).","inputSchema":{"type":"object","properties":{"name":{"type":"string"},"server_url":{"type":"string"},"username":{"type":"string"},"password":{"type":"string"}},"required":["name","server_url","username","password"]}},
{"name":"sources_update","description":"Modify an existing IPTV source's name, source_url, epg_url, max_connections, or trigger a live refresh.","inputSchema":{"type":"object","properties":{"playlist_id":{"type":"integer"},"name":{"type":"string"},"source_url":{"type":"string"},"epg_url":{"type":"string"},"max_connections":{"type":"integer"},"refresh":{"type":"boolean"}},"required":["playlist_id"]}},
{"name":"sources_remove","description":"Remove an IPTV source/playlist and all its channels.","inputSchema":{"type":"object","properties":{"playlist_id":{"type":"integer"}},"required":["playlist_id"]}},
{"name":"epg_query_and_sync","description":"Query live Now Playing (mode=now_playing), a channel schedule (mode=schedule), search programmes via FTS5 (mode=search), or sync an XMLTV URL (mode=sync).","inputSchema":{"type":"object","properties":{"mode":{"type":"string","enum":["now_playing","schedule","search","sync"]},"channel_id":{"type":"integer"},"playlist_id":{"type":"integer"},"query":{"type":"string"},"epg_url":{"type":"string"},"limit":{"type":"integer"}},"required":["mode"]}},
{"name":"channels_list","description":"List or search IPTV channels via FTS5, filter by playlist_id, group_name, favorites_only, stream_filter (all, m3u8, ts, udp_rtp, flv, catchup, multi_route), include_hidden, or list channel groups (groups_only=true).","inputSchema":{"type":"object","properties":{"query":{"type":"string"},"playlist_id":{"type":"integer"},"group_name":{"type":"string"},"favorites_only":{"type":"boolean"},"stream_filter":{"type":"string","enum":["all","m3u8","ts","udp_rtp","flv","catchup","multi_route","favorites"]},"include_hidden":{"type":"boolean"},"groups_only":{"type":"boolean"},"limit":{"type":"integer"}}}},
{"name":"channels_get_details","description":"Get full metadata and all backup stream lines for a specific channel_id.","inputSchema":{"type":"object","properties":{"channel_id":{"type":"integer"}},"required":["channel_id"]}},
{"name":"channels_add","description":"Add a new channel to an existing playlist_id (or automatically into 'Custom Channels').","inputSchema":{"type":"object","properties":{"playlist_id":{"type":"integer"},"name":{"type":"string"},"group_name":{"type":"string"},"stream_url":{"type":"string"},"logo_url":{"type":"string"},"tvg_id":{"type":"string"},"user_agent":{"type":"string"},"referer":{"type":"string"}},"required":["name","stream_url"]}},
{"name":"channels_update","description":"Modify a channel's name, group_name, stream_url, logo_url, tvg_id, is_favorite, is_hidden, or preferred_stream_idx.","inputSchema":{"type":"object","properties":{"channel_id":{"type":"integer"},"name":{"type":"string"},"group_name":{"type":"string"},"stream_url":{"type":"string"},"logo_url":{"type":"string"},"tvg_id":{"type":"string"},"is_favorite":{"type":"boolean"},"is_hidden":{"type":"boolean"},"preferred_stream_idx":{"type":"integer"}},"required":["channel_id"]}},
{"name":"channels_remove","description":"Delete a channel by channel_id.","inputSchema":{"type":"object","properties":{"channel_id":{"type":"integer"}},"required":["channel_id"]}},
{"name":"settings_get","description":"View all Ferrite application, playback, decodeMode, HDR, audio, subtitle, off-screen playback, IPv4/IPv6 network stack, smart routing, proxy, and MCP server settings.","inputSchema":{"type":"object","properties":{}}},
{"name":"settings_update","description":"Update Ferrite application settings (enginePreference, decodeMode, hdrPreference, preferredAudioLanguage, backgroundPlayOffscreen, subtitlesEnabled, preferredSubtitleLanguage, subtitleDelayMs, subtitleScale, subtitleBgOpacity, ipStackMode, smartRoutingEnabled, proxyMode, proxyUrl, noProxy, defaultVolume, liveSnapshotsEnabled, showDiagnosticsHud, targetBufferMs, customUserAgent, themeMode, pipEnabled, autoPipOnBackground, audioOutputMode, previewEnabled, upscalingMode, skipIntroMode, skipCreditsMode, parentalControlsEnabled, parentalMaxRating, cloudSyncMode, sendToTvEnabled, mcpPort, mcpAllowLan, mcpEnabled).","inputSchema":{"type":"object","properties":{"enginePreference":{"type":"string","enum":["auto","rust","native_fallback","mpv"]},"decodeMode":{"type":"string","enum":["auto","hardware","software"]},"hdrPreference":{"type":"string","enum":["auto","dolby_vision","hdr10","hlg","sdr"]},"themeMode":{"type":"string","enum":["system","dark_cinema","amoled_black","light"]},"audioOutputMode":{"type":"string","enum":["auto","stereo","surround","passthrough","spatial"]},"upscalingMode":{"type":"string","enum":["off","lanczos","ai_cas"]},"skipIntroMode":{"type":"string","enum":["off","button","auto"]},"skipCreditsMode":{"type":"string","enum":["off","button","auto"]},"pipEnabled":{"type":"boolean"},"previewEnabled":{"type":"boolean"},"preferredAudioLanguage":{"type":"string"},"backgroundPlayOffscreen":{"type":"boolean"},"subtitlesEnabled":{"type":"boolean"},"preferredSubtitleLanguage":{"type":"string"},"subtitleDelayMs":{"type":"integer"},"subtitleScale":{"type":"number"},"subtitleBgOpacity":{"type":"number"},"ipStackMode":{"type":"string","enum":["auto","ipv4_only","ipv6_only","prefer_ipv6","prefer_ipv4"]},"smartRoutingEnabled":{"type":"boolean"},"proxyMode":{"type":"string","enum":["off","all","smart"]},"proxyUrl":{"type":"string","description":"HTTP, HTTPS, SOCKS5, or SOCKS5h proxy URL e.g. socks5h://user:pass@127.0.0.1:1080"},"noProxy":{"type":"string"},"defaultVolume":{"type":"number"},"liveSnapshotsEnabled":{"type":"boolean"},"showDiagnosticsHud":{"type":"boolean"},"targetBufferMs":{"type":"integer"},"customUserAgent":{"type":"string"},"mcpPort":{"type":"integer"},"mcpAllowLan":{"type":"boolean"},"mcpEnabled":{"type":"boolean"}}}},
{"name":"library_list_shares","description":"List all connected local, SMB/NFS/WebDAV, Plex/Jellyfin/Emby, DLNA, FTP, and cloud media shares.","inputSchema":{"type":"object","properties":{}}},
{"name":"library_scan_share","description":"Scan a connected media share by share_id into the Ferrite library.","inputSchema":{"type":"object","properties":{"share_id":{"type":"integer"}},"required":["share_id"]}},
{"name":"library_list_items","description":"List or search universal media items (movies, TV episodes, home videos, trailers).","inputSchema":{"type":"object","properties":{"query":{"type":"string"},"media_kind":{"type":"string"},"continue_watching":{"type":"boolean"},"limit":{"type":"integer"}}}},
{"name":"library_delete_item","description":"Delete a single media item from the library by item_id, or bulk-clear items (clear_all=true or share_id).","inputSchema":{"type":"object","properties":{"item_id":{"type":"integer"},"share_id":{"type":"integer"},"clear_all":{"type":"boolean"}}}},
{"name":"collections_list","description":"List custom collections and playlists including shuffle and loop settings.","inputSchema":{"type":"object","properties":{}}},
{"name":"collections_delete","description":"Delete a custom collection by collection_id, or remove a specific item from it when target_id is provided.","inputSchema":{"type":"object","properties":{"collection_id":{"type":"integer"},"item_kind":{"type":"string"},"target_id":{"type":"integer"}},"required":["collection_id"]}},
{"name":"epg_tv_guide_grid","description":"Return the 2D multi-channel TV Guide grid (channels x timeline programmes).","inputSchema":{"type":"object","properties":{"playlist_id":{"type":"integer"},"group_name":{"type":"string"},"hours_ahead":{"type":"integer"},"max_channels":{"type":"integer"}}}},
{"name":"backup_export","description":"Export the complete Ferrite backup JSON bundle (settings, sources, library, collections, plugins).","inputSchema":{"type":"object","properties":{}}},
{"name":"send_to_tv_discover","description":"Discover Ferrite TV and desktop receivers on the LAN for Send to TV handoff.","inputSchema":{"type":"object","properties":{"timeout_ms":{"type":"integer"}}}},
{"name":"plugins_list","description":"List installed IINA-style multi-platform Ferrite plugins and permissions.","inputSchema":{"type":"object","properties":{}}},
{"name":"plugins_toggle","description":"Enable or disable an installed Ferrite plugin by identifier.","inputSchema":{"type":"object","properties":{"identifier":{"type":"string"},"enabled":{"type":"boolean"}},"required":["identifier","enabled"]}}
]}"#,
    )
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn execute_tool_call(
    ctx: &McpSharedContext,
    params: Option<&JsonValue>,
) -> Result<String, (i32, String)> {
    let Some(p_obj) = params.and_then(JsonValue::as_object) else {
        return Err((-32602, "Missing params object".to_string()));
    };
    let tool_name = p_obj
        .get("name")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| (-32602, "Missing tool `name`".to_string()))?;

    let empty_args = HashMap::new();
    let args = p_obj
        .get("arguments")
        .and_then(JsonValue::as_object)
        .unwrap_or(&empty_args);

    match handle_tool_impl(ctx, tool_name, args) {
        Ok(payload) => Ok(tool_text_result(&payload, false)),
        Err(err_msg) => {
            let mut err_json = String::from("{\"error\":");
            push_json_str(&mut err_json, &err_msg);
            err_json.push('}');
            Ok(tool_text_result(&err_json, true))
        }
    }
}

fn handle_tool_impl(
    ctx: &McpSharedContext,
    tool_name: &str,
    args: &HashMap<String, JsonValue>,
) -> Result<String, String> {
    match tool_name {
        "playback_status" => {
            let mut out = String::new();
            if let Ok(p) = ctx.player.lock() {
                p.to_json(&mut out);
            } else {
                out.push_str("{}");
            }
            Ok(out)
        }

        "playback_play_channel" => {
            let route_idx = args.get("route_index").and_then(JsonValue::as_flexible_i64);
            let slot = args.get("slot").and_then(JsonValue::as_flexible_i64);

            let resolved = ctx.backend.with_store(|store| {
                if let Some(cid) = args.get("channel_id").and_then(JsonValue::as_flexible_i64) {
                    store
                        .get_channel_by_id(cid)
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| format!("Channel ID {} not found", cid))
                } else if let Some(q) = args.get("channel_name").and_then(JsonValue::as_str) {
                    let hits = store.search_channels(q, 5).map_err(|e| e.to_string())?;
                    if let Some(first) = hits.into_iter().next() {
                        Ok(first)
                    } else {
                        let all = store
                            .list_channels(None, None, false)
                            .map_err(|e| e.to_string())?;
                        let ql = q.to_ascii_lowercase();
                        all.into_iter()
                            .find(|c| c.name.to_ascii_lowercase().contains(&ql))
                            .ok_or_else(|| format!("No channel matching '{}'", q))
                    }
                } else {
                    Err("Provide either `channel_id` or `channel_name`".to_string())
                }
            })?;

            if let Ok(mut p) = ctx.player.lock() {
                p.is_playing = true;
                p.current_channel_id = Some(resolved.id);
                p.current_channel_name = Some(resolved.name.clone());
                p.current_group_name = Some(resolved.group_name.clone());
                p.current_stream_url = Some(resolved.active_url.clone());
                if let Some(r) = route_idx {
                    p.active_route_idx = r.max(0) as usize;
                }
                if let Some(s) = slot {
                    p.focused_slot = s.clamp(0, 3) as usize;
                }
            }

            let mut cmd = format!("{{\"cmd\":\"play_channel\",\"channelId\":{}", resolved.id);
            if let Some(r) = route_idx {
                cmd.push_str(&format!(",\"routeIndex\":{}", r.max(0)));
            }
            if let Some(s) = slot {
                cmd.push_str(&format!(",\"slot\":{}", s.clamp(0, 3)));
            }
            cmd.push('}');
            ctx.push_command_json(cmd);

            let mut out = String::from("{\"status\":\"playing\",\"channel\":");
            resolved.to_json(&mut out);
            out.push('}');
            Ok(out)
        }

        "playback_control" => {
            let action = args
                .get("action")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "Missing `action`".to_string())?;
            match action {
                "play" | "pause" | "toggle_play_pause" | "stop" | "next_channel"
                | "previous_channel" | "return_to_live" | "toggle_pip"
                | "enter_fullscreen" | "exit_fullscreen" | "toggle_fullscreen"
                | "skip_forward" | "skip_backward" | "seek" | "set_speed" => {}
                other => return Err(format!("Unsupported playback action: {}", other)),
            }
            let pos_ms = args.get("position_ms").and_then(JsonValue::as_flexible_i64);
            let delta_ms = args.get("delta_ms").and_then(JsonValue::as_flexible_i64).unwrap_or(10_000);
            let speed = args.get("speed").and_then(JsonValue::as_f64);
            if let Ok(mut p) = ctx.player.lock() {
                match action {
                    "play" => p.is_playing = true,
                    "pause" | "stop" => p.is_playing = false,
                    "toggle_play_pause" => p.is_playing = !p.is_playing,
                    "return_to_live" => p.catchup_title = None,
                    "enter_fullscreen" => p.is_fullscreen = true,
                    "exit_fullscreen" => p.is_fullscreen = false,
                    "toggle_fullscreen" => p.is_fullscreen = !p.is_fullscreen,
                    "seek" => {
                        if let Some(ms) = pos_ms {
                            p.position_ms = ms.max(0);
                        }
                    }
                    "skip_forward" => p.position_ms = p.position_ms.saturating_add(delta_ms.max(0)),
                    "skip_backward" => p.position_ms = (p.position_ms - delta_ms.max(0)).max(0),
                    "set_speed" => {
                        if let Some(sp) = speed {
                            p.playback_speed = (sp as f32).clamp(0.25, 4.0);
                        }
                    }
                    _ => {}
                }
            }
            let mut cmd = String::from("{\"cmd\":\"playback_control\",\"action\":");
            push_json_str(&mut cmd, action);
            if let Some(ms) = pos_ms {
                cmd.push_str(&format!(",\"positionMs\":{}", ms.max(0)));
            }
            if matches!(action, "skip_forward" | "skip_backward") {
                cmd.push_str(&format!(",\"deltaMs\":{}", delta_ms.max(0)));
            }
            if let Some(sp) = speed {
                cmd.push_str(&format!(",\"speed\":{:.2}", sp.clamp(0.25, 4.0)));
            }
            cmd.push('}');
            ctx.push_command_json(cmd);
            Ok(format!("{{\"status\":\"ok\",\"action\":\"{}\"}}", action))
        }

        "playback_set_audio" => {
            let vol = args.get("volume").and_then(JsonValue::as_f64);
            let muted = args.get("muted").and_then(JsonValue::as_bool);
            if vol.is_none() && muted.is_none() {
                return Err("Provide `volume` (0.0..1.0) and/or `muted`".to_string());
            }
            if let Ok(mut p) = ctx.player.lock() {
                if let Some(v) = vol {
                    p.volume = (v as f32).clamp(0.0, 1.0);
                }
                if let Some(m) = muted {
                    p.is_muted = m;
                }
            }
            let mut cmd = String::from("{\"cmd\":\"set_audio\"");
            if let Some(v) = vol {
                cmd.push_str(&format!(",\"volume\":{:.3}", v.clamp(0.0, 1.0)));
            }
            if let Some(m) = muted {
                cmd.push_str(&format!(",\"muted\":{}", if m { "true" } else { "false" }));
            }
            cmd.push('}');
            ctx.push_command_json(cmd);
            Ok("{\"status\":\"ok\"}".to_string())
        }

        "playback_set_options" => {
            let eng = args.get("engine_preference").and_then(JsonValue::as_str);
            let dec_mode = args.get("decode_mode").and_then(JsonValue::as_str);
            let hdr_pref = args.get("hdr_preference").and_then(JsonValue::as_str);
            let hls_max_h = args.get("hls_max_height").and_then(JsonValue::as_flexible_i64);
            let pb_speed = args.get("playback_speed").and_then(JsonValue::as_f64);
            let audio_trk = args
                .get("audio_track_index")
                .and_then(JsonValue::as_flexible_i64);
            let subs_en = args.get("subtitles_enabled").and_then(JsonValue::as_bool);
            let sub_trk = args
                .get("subtitle_track_index")
                .and_then(JsonValue::as_flexible_i64);
            let sub_delay = args
                .get("subtitle_delay_ms")
                .and_then(JsonValue::as_flexible_i64);
            let sub_scale = args.get("subtitle_scale").and_then(JsonValue::as_f64);
            let bg_offscreen = args
                .get("background_play_offscreen")
                .and_then(JsonValue::as_bool);
            let route_idx = args.get("route_index").and_then(JsonValue::as_flexible_i64);
            let mv = args.get("multi_view_enabled").and_then(JsonValue::as_bool);
            let slot = args.get("focused_slot").and_then(JsonValue::as_flexible_i64);
            let hud = args.get("show_diagnostics_hud").and_then(JsonValue::as_bool);
            let epg = args.get("show_epg").and_then(JsonValue::as_bool);

            // Persist durable settings adjustments
            let mut patch_fields = Vec::new();
            if let Some(hp) = hdr_pref {
                let mut s = String::from("\"hdrPreference\":");
                push_json_str(&mut s, hp);
                patch_fields.push(s);
            }
            if let Some(mh) = hls_max_h {
                let clamped = if mh <= 0 { 0 } else { mh.clamp(144, 8640) };
                patch_fields.push(format!("\"hlsMaxHeight\":{}", clamped));
            }
            if let Some(dm) = dec_mode {
                let mut s = String::from("\"decodeMode\":");
                push_json_str(&mut s, dm);
                patch_fields.push(s);
            }
            if let Some(se) = subs_en {
                patch_fields.push(format!(
                    "\"subtitlesEnabled\":{}",
                    if se { "true" } else { "false" }
                ));
            }
            if let Some(sd) = sub_delay {
                patch_fields.push(format!("\"subtitleDelayMs\":{}", sd));
            }
            if let Some(ss) = sub_scale {
                patch_fields.push(format!("\"subtitleScale\":{:.2}", ss));
            }
            if let Some(bg) = bg_offscreen {
                patch_fields.push(format!(
                    "\"backgroundPlayOffscreen\":{}",
                    if bg { "true" } else { "false" }
                ));
            }
            if !patch_fields.is_empty() {
                let patch = format!("{{{}}}", patch_fields.join(","));
                let _ = ctx.backend.with_store(|store| {
                    store
                        .update_settings_json(&patch)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                });
            }

            if let Some(r_idx) = route_idx {
                if let Ok(p) = ctx.player.lock() {
                    if let Some(cid) = p.current_channel_id {
                        let _ = ctx.backend.with_store(|store| {
                            store
                                .set_preferred_stream(cid, r_idx.max(0) as usize)
                                .map_err(|e| e.to_string())
                        });
                    }
                }
            }

            if let Ok(mut p) = ctx.player.lock() {
                if let Some(e) = eng {
                    p.engine_preference = e.to_string();
                }
                if let Some(hp) = hdr_pref {
                    p.hdr_preference = hp.to_string();
                }
                if let Some(mh) = hls_max_h {
                    p.hls_max_height = if mh <= 0 { 0 } else { (mh as u32).clamp(144, 8640) };
                }
                if let Some(sp) = pb_speed {
                    p.playback_speed = (sp as f32).clamp(0.25, 4.0);
                }
                if let Some(at) = audio_trk {
                    p.audio_track_index = at.max(0) as usize;
                }
                if let Some(r) = route_idx {
                    p.active_route_idx = r.max(0) as usize;
                }
                if let Some(m) = mv {
                    p.is_multiview = m;
                }
                if let Some(s) = slot {
                    p.focused_slot = s.clamp(0, 3) as usize;
                }
                if let Some(h) = hud {
                    p.show_diagnostics_hud = h;
                }
                if let Some(g) = epg {
                    p.show_epg = g;
                }
            }

            let mut cmd = String::from("{\"cmd\":\"set_options\"");
            if let Some(e) = eng {
                cmd.push_str(",\"enginePreference\":");
                push_json_str(&mut cmd, e);
            }
            if let Some(dm) = dec_mode {
                cmd.push_str(",\"decodeMode\":");
                push_json_str(&mut cmd, dm);
            }
            if let Some(hp) = hdr_pref {
                cmd.push_str(",\"hdrPreference\":");
                push_json_str(&mut cmd, hp);
            }
            if let Some(mh) = hls_max_h {
                let clamped = if mh <= 0 { 0 } else { mh.clamp(144, 8640) };
                cmd.push_str(&format!(",\"hlsMaxHeight\":{}", clamped));
            }
            if let Some(sp) = pb_speed {
                cmd.push_str(&format!(",\"playbackSpeed\":{:.2}", sp.clamp(0.25, 4.0)));
            }
            if let Some(at) = audio_trk {
                cmd.push_str(&format!(",\"audioTrackIndex\":{}", at.max(0)));
            }
            if let Some(se) = subs_en {
                cmd.push_str(&format!(
                    ",\"subtitlesEnabled\":{}",
                    if se { "true" } else { "false" }
                ));
            }
            if let Some(st) = sub_trk {
                cmd.push_str(&format!(",\"subtitleTrackIndex\":{}", st));
            }
            if let Some(sd) = sub_delay {
                cmd.push_str(&format!(",\"subtitleDelayMs\":{}", sd));
            }
            if let Some(ss) = sub_scale {
                cmd.push_str(&format!(",\"subtitleScale\":{:.2}", ss));
            }
            if let Some(bg) = bg_offscreen {
                cmd.push_str(&format!(
                    ",\"backgroundPlayOffscreen\":{}",
                    if bg { "true" } else { "false" }
                ));
            }
            if let Some(r) = route_idx {
                cmd.push_str(&format!(",\"routeIndex\":{}", r.max(0)));
            }
            if let Some(m) = mv {
                cmd.push_str(&format!(
                    ",\"multiViewEnabled\":{}",
                    if m { "true" } else { "false" }
                ));
            }
            if let Some(s) = slot {
                cmd.push_str(&format!(",\"focusedSlot\":{}", s.clamp(0, 3)));
            }
            if let Some(h) = hud {
                cmd.push_str(&format!(
                    ",\"showDiagnosticsHud\":{}",
                    if h { "true" } else { "false" }
                ));
            }
            if let Some(g) = epg {
                cmd.push_str(&format!(",\"showEpg\":{}", if g { "true" } else { "false" }));
            }
            cmd.push('}');
            ctx.push_command_json(cmd);
            Ok("{\"status\":\"ok\"}".to_string())
        }

        "cast_discover_and_list" => {
            if let Some(endpoint) = args.get("add_manual_endpoint").and_then(JsonValue::as_str) {
                if !endpoint.trim().is_empty() {
                    let name = args
                        .get("add_manual_name")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("");
                    let proto_str = args
                        .get("add_manual_protocol")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("dlna");
                    let _ = ctx.cast.add_manual_device(
                        name,
                        crate::cast::CastProtocol::from_code(proto_str),
                        endpoint,
                        0,
                    )?;
                }
            }

            let timeout_ms = args
                .get("timeout_ms")
                .and_then(JsonValue::as_flexible_i64)
                .unwrap_or(750)
                .clamp(250, 4_000) as u64;
            let ip_mode = ctx
                .backend
                .with_store(|st| {
                    st.get_settings()
                        .map(|s| crate::network::IpStackMode::from_code(&s.ip_stack_mode))
                        .map_err(|e| e.to_string())
                })
                .unwrap_or(crate::network::IpStackMode::Auto);

            let devices = ctx.cast.discover(timeout_ms, ip_mode);
            let mut out = String::from("{\"devices\":[");
            for (i, d) in devices.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                d.to_json(&mut out);
            }
            out.push_str("],\"session\":");
            ctx.cast.session_state().to_json(&mut out);
            out.push('}');
            Ok(out)
        }

        "cast_control" => {
            let action = args
                .get("action")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "Missing `action`".to_string())?;
            if action.eq_ignore_ascii_case("status") {
                let mut out = String::new();
                ctx.cast.session_state().to_json(&mut out);
                return Ok(out);
            }
            if action.eq_ignore_ascii_case("cast") {
                let dev_id = args
                    .get("device_id")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| "Missing `device_id` for action=cast".to_string())?;
                let explicit_url = args.get("stream_url").and_then(JsonValue::as_str);
                let explicit_title = args.get("title").and_then(JsonValue::as_str);

                let (stream_url, title, logo) = if let Some(u) = explicit_url {
                    (
                        u.to_string(),
                        explicit_title.unwrap_or("Ferrite Live Stream").to_string(),
                        None,
                    )
                } else if let Some(cid) =
                    args.get("channel_id").and_then(JsonValue::as_flexible_i64)
                {
                    let ch = ctx.backend.with_store(|st| {
                        st.get_channel_by_id(cid)
                            .map_err(|e| e.to_string())?
                            .ok_or_else(|| format!("Channel {} not found", cid))
                    })?;
                    (ch.active_url, ch.name, ch.logo_url)
                } else {
                    let (cur_url, cur_name) = ctx
                        .player
                        .lock()
                        .ok()
                        .map(|p| (p.current_stream_url.clone(), p.current_channel_name.clone()))
                        .unwrap_or((None, None));
                    let u = cur_url.ok_or_else(|| {
                        "No active stream playing; pass `channel_id` or `stream_url`".to_string()
                    })?;
                    (
                        u,
                        explicit_title
                            .map(String::from)
                            .or(cur_name)
                            .unwrap_or_else(|| "Ferrite Live".to_string()),
                        None,
                    )
                };

                let session =
                    ctx.cast
                        .cast_stream(dev_id, &stream_url, &title, logo.as_deref())?;
                let mut out = String::new();
                session.to_json(&mut out);
                Ok(out)
            } else {
                let vol = args
                    .get("volume")
                    .and_then(JsonValue::as_f64)
                    .map(|v| v as f32);
                let session = ctx.cast.control(action, vol)?;
                let mut out = String::new();
                session.to_json(&mut out);
                Ok(out)
            }
        }

        "playback_play_catchup" => {
            let cid = args
                .get("channel_id")
                .and_then(JsonValue::as_flexible_i64)
                .ok_or_else(|| "Missing `channel_id`".to_string())?;
            let prog_id = args.get("programme_id").and_then(JsonValue::as_flexible_i64);
            let start_arg = args.get("start_ts").and_then(JsonValue::as_flexible_i64);
            let stop_arg = args.get("stop_ts").and_then(JsonValue::as_flexible_i64);
            let now = unix_now();

            let (title, start_ts, stop_ts, catchup_url) = ctx.backend.with_store(|store| {
                if let Some(pid) = prog_id {
                    let progs = store
                        .list_channel_programmes(cid, now - 14 * 86_400, now + 86_400, now)
                        .map_err(|e| e.to_string())?;
                    let found = progs
                        .into_iter()
                        .find(|p| p.id == pid)
                        .ok_or_else(|| format!("Programme {} not found on channel {}", pid, cid))?;
                    let cu = found
                        .catchup_url
                        .ok_or_else(|| "Catch-up URL unavailable for this programme".to_string())?;
                    Ok((found.title, found.start_ts, found.stop_ts, cu))
                } else if let (Some(st), Some(et)) = (start_arg, stop_arg) {
                    let cu = store
                        .resolve_channel_catchup_url(cid, st, et, now)
                        .map_err(|e| e.to_string())?
                        .ok_or_else(|| "Channel does not support catch-up archive".to_string())?;
                    Ok(("Catch-up Archive".to_string(), st, et, cu))
                } else {
                    Err("Provide either `programme_id` or both `start_ts` and `stop_ts`".to_string())
                }
            })?;

            let mut cmd = format!(
                "{{\"cmd\":\"play_catchup\",\"channelId\":{},\"startTs\":{},\"stopTs\":{},\"title\":",
                cid, start_ts, stop_ts
            );
            push_json_str(&mut cmd, &title);
            cmd.push_str(",\"catchupUrl\":");
            push_json_str(&mut cmd, &catchup_url);
            cmd.push('}');
            ctx.push_command_json(cmd);

            let mut out = String::from("{\"status\":\"playing_catchup\",\"catchupUrl\":");
            push_json_str(&mut out, &catchup_url);
            out.push_str(",\"title\":");
            push_json_str(&mut out, &title);
            out.push('}');
            Ok(out)
        }

        "sources_list" => ctx.backend.with_store(|store| {
            let list = store.list_playlists().map_err(|e| e.to_string())?;
            let mut out = String::from("[");
            for (i, pl) in list.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pl.to_json(&mut out);
            }
            out.push(']');
            Ok(out)
        }),

        "sources_add_m3u" => {
            let name = args
                .get("name")
                .and_then(JsonValue::as_str)
                .unwrap_or("M3U Source");
            let url = args
                .get("url")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.trim().is_empty());
            let raw_text = args
                .get("raw_text")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.trim().is_empty());
            let epg_url = args
                .get("epg_url")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.trim().is_empty());

            if let Some(raw) = raw_text {
                let sum = ctx.backend.with_store(|store| {
                    let s = store
                        .import_playlist_text(None, name, url, raw)
                        .map_err(|e| e.to_string())?;
                    if epg_url.is_some() {
                        let _ = store.update_playlist(s.id, None, None, epg_url, None);
                    }
                    Ok(s)
                })?;
                ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());
                if let Some(eu) = epg_url.or(sum.epg_url.as_deref()) {
                    let mut c = String::from("{\"cmd\":\"sync_epg_url\",\"url\":");
                    push_json_str(&mut c, eu);
                    c.push('}');
                    ctx.push_command_json(c);
                }
                let mut out = String::new();
                sum.to_json(&mut out);
                Ok(out)
            } else if let Some(u) = url {
                let mut cmd = String::from("{\"cmd\":\"import_m3u_url\",\"name\":");
                push_json_str(&mut cmd, name);
                cmd.push_str(",\"url\":");
                push_json_str(&mut cmd, u);
                cmd.push_str(",\"epgUrl\":");
                push_json_opt_str(&mut cmd, epg_url);
                cmd.push('}');
                ctx.push_command_json(cmd);
                let mut out = String::from("{\"status\":\"queued_import\",\"name\":");
                push_json_str(&mut out, name);
                out.push_str(",\"url\":");
                push_json_str(&mut out, u);
                out.push('}');
                Ok(out)
            } else {
                let sum = ctx.backend.with_store(|store| {
                    store
                        .create_empty_playlist(name, None, epg_url, 4)
                        .map_err(|e| e.to_string())
                })?;
                ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());
                let mut out = String::new();
                sum.to_json(&mut out);
                Ok(out)
            }
        }

        "sources_add_xtream" => {
            let name = args
                .get("name")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "Missing `name`".to_string())?;
            let server_url = args
                .get("server_url")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "Missing `server_url`".to_string())?;
            let username = args
                .get("username")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "Missing `username`".to_string())?;
            let password = args
                .get("password")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "Missing `password`".to_string())?;

            let mut cmd = String::from("{\"cmd\":\"import_xtream\",\"name\":");
            push_json_str(&mut cmd, name);
            cmd.push_str(",\"serverUrl\":");
            push_json_str(&mut cmd, server_url);
            cmd.push_str(",\"username\":");
            push_json_str(&mut cmd, username);
            cmd.push_str(",\"password\":");
            push_json_str(&mut cmd, password);
            cmd.push('}');
            ctx.push_command_json(cmd);

            let mut out = String::from("{\"status\":\"queued_xtream_import\",\"name\":");
            push_json_str(&mut out, name);
            out.push_str(",\"serverUrl\":");
            push_json_str(&mut out, server_url);
            out.push('}');
            Ok(out)
        }

        "sources_update" => {
            let pid = args
                .get("playlist_id")
                .and_then(JsonValue::as_flexible_i64)
                .ok_or_else(|| "Missing `playlist_id`".to_string())?;
            let name = args.get("name").and_then(JsonValue::as_str);
            let source_url = args.get("source_url").and_then(JsonValue::as_str);
            let epg_url = args.get("epg_url").and_then(JsonValue::as_str);
            let max_conn = args
                .get("max_connections")
                .and_then(JsonValue::as_flexible_i64)
                .map(|n| n.max(1) as u32);
            let refresh = args
                .get("refresh")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false);

            let updated = ctx.backend.with_store(|store| {
                store
                    .update_playlist(pid, name, source_url, epg_url, max_conn)
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("Playlist {} not found", pid))
            })?;

            ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());
            if refresh {
                ctx.push_command_json(format!(
                    "{{\"cmd\":\"refresh_playlist\",\"playlistId\":{}}}",
                    pid
                ));
            }
            let mut out = String::new();
            updated.to_json(&mut out);
            Ok(out)
        }

        "sources_remove" => {
            let pid = args
                .get("playlist_id")
                .and_then(JsonValue::as_flexible_i64)
                .ok_or_else(|| "Missing `playlist_id`".to_string())?;
            ctx.backend.with_store(|store| {
                store.delete_playlist(pid).map_err(|e| e.to_string())
            })?;
            ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());
            Ok(format!("{{\"deleted\":true,\"playlistId\":{}}}", pid))
        }

        "epg_query_and_sync" => {
            let mode = args
                .get("mode")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "Missing `mode`".to_string())?;
            let now = unix_now();
            match mode {
                "now_playing" => {
                    let pid = args
                        .get("playlist_id")
                        .and_then(JsonValue::as_flexible_i64)
                        .filter(|&id| id > 0);
                    ctx.backend.with_store(|store| {
                        let list = store.list_now_playing(pid, now).map_err(|e| e.to_string())?;
                        let mut out = String::from("[");
                        for (i, item) in list.iter().enumerate() {
                            if i > 0 {
                                out.push(',');
                            }
                            item.to_json(&mut out);
                        }
                        out.push(']');
                        Ok(out)
                    })
                }
                "schedule" => {
                    let cid = args
                        .get("channel_id")
                        .and_then(JsonValue::as_flexible_i64)
                        .ok_or_else(|| "Missing `channel_id` for schedule mode".to_string())?;
                    ctx.backend.with_store(|store| {
                        let list = store
                            .list_channel_programmes(cid, now - 3 * 86_400, now + 2 * 86_400, now)
                            .map_err(|e| e.to_string())?;
                        let mut out = String::from("[");
                        for (i, item) in list.iter().enumerate() {
                            if i > 0 {
                                out.push(',');
                            }
                            item.to_json(&mut out);
                        }
                        out.push(']');
                        Ok(out)
                    })
                }
                "search" => {
                    let q = args
                        .get("query")
                        .and_then(JsonValue::as_str)
                        .ok_or_else(|| "Missing `query` for search mode".to_string())?;
                    let limit = args
                        .get("limit")
                        .and_then(JsonValue::as_flexible_i64)
                        .unwrap_or(50)
                        .clamp(1, 250) as usize;
                    ctx.backend.with_store(|store| {
                        let hits = store
                            .search_programmes(q, now, limit)
                            .map_err(|e| e.to_string())?;
                        let mut out = String::from("[");
                        for (i, h) in hits.iter().enumerate() {
                            if i > 0 {
                                out.push(',');
                            }
                            h.to_json(&mut out);
                        }
                        out.push(']');
                        Ok(out)
                    })
                }
                "sync" => {
                    let eu = args
                        .get("epg_url")
                        .and_then(JsonValue::as_str)
                        .ok_or_else(|| "Missing `epg_url` for sync mode".to_string())?;
                    let mut cmd = String::from("{\"cmd\":\"sync_epg_url\",\"url\":");
                    push_json_str(&mut cmd, eu);
                    cmd.push('}');
                    ctx.push_command_json(cmd);
                    let mut out = String::from("{\"status\":\"queued_epg_sync\",\"epgUrl\":");
                    push_json_str(&mut out, eu);
                    out.push('}');
                    Ok(out)
                }
                other => Err(format!("Unknown epg mode: {}", other)),
            }
        }

        "channels_list" => {
            let groups_only = args
                .get("groups_only")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false);
            let pid = args
                .get("playlist_id")
                .and_then(JsonValue::as_flexible_i64)
                .filter(|&id| id > 0);
            let limit = args
                .get("limit")
                .and_then(JsonValue::as_flexible_i64)
                .unwrap_or(150)
                .clamp(1, 1000) as usize;

            ctx.backend.with_store(|store| {
                if groups_only {
                    let groups = store.list_groups(pid).map_err(|e| e.to_string())?;
                    let mut out = String::from("[");
                    for (i, g) in groups.iter().enumerate() {
                        if i > 0 {
                            out.push(',');
                        }
                        out.push_str("{\"name\":");
                        push_json_str(&mut out, &g.name);
                        out.push_str(",\"channelCount\":");
                        out.push_str(&g.channel_count.to_string());
                        out.push('}');
                    }
                    out.push(']');
                    return Ok(out);
                }

                let grp = args
                    .get("group_name")
                    .and_then(JsonValue::as_str)
                    .filter(|s| !s.trim().is_empty());
                let fav = args
                    .get("favorites_only")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false);
                let hid = args
                    .get("include_hidden")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false);
                let sfilt = args
                    .get("stream_filter")
                    .and_then(JsonValue::as_str)
                    .filter(|s| !s.trim().is_empty());
                let q = args
                    .get("query")
                    .and_then(JsonValue::as_str)
                    .filter(|s| !s.trim().is_empty());
                let mut channels = store
                    .list_channels_filtered(pid, grp, fav, sfilt, q, hid)
                    .map_err(|e| e.to_string())?;
                channels.truncate(limit);

                let mut out = String::from("[");
                for (i, ch) in channels.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    ch.to_json(&mut out);
                }
                out.push(']');
                Ok(out)
            })
        }

        "channels_get_details" => {
            let cid = args
                .get("channel_id")
                .and_then(JsonValue::as_flexible_i64)
                .ok_or_else(|| "Missing `channel_id`".to_string())?;
            ctx.backend.with_store(|store| {
                let ch = store
                    .get_channel_by_id(cid)
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("Channel {} not found", cid))?;
                let routes = store.get_channel_streams(cid).map_err(|e| e.to_string())?;
                let mut out = String::from("{\"channel\":");
                ch.to_json(&mut out);
                out.push_str(",\"streams\":[");
                for (i, r) in routes.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"index\":");
                    out.push_str(&i.to_string());
                    out.push_str(",\"url\":");
                    push_json_str(&mut out, &r.url);
                    out.push_str(",\"label\":");
                    push_json_opt_str(&mut out, r.label.as_deref());
                    out.push_str(",\"userAgent\":");
                    push_json_opt_str(&mut out, r.user_agent.as_deref());
                    out.push_str(",\"referer\":");
                    push_json_opt_str(&mut out, r.referer.as_deref());
                    out.push('}');
                }
                out.push_str("]}");
                Ok(out)
            })
        }

        "channels_add" => {
            let pid = args.get("playlist_id").and_then(JsonValue::as_flexible_i64);
            let name = args
                .get("name")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "Missing `name`".to_string())?;
            let group = args
                .get("group_name")
                .and_then(JsonValue::as_str)
                .unwrap_or("Custom");
            let url = args
                .get("stream_url")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "Missing `stream_url`".to_string())?;
            let logo = args.get("logo_url").and_then(JsonValue::as_str);
            let tvg = args.get("tvg_id").and_then(JsonValue::as_str);
            let ua = args.get("user_agent").and_then(JsonValue::as_str);
            let rf = args.get("referer").and_then(JsonValue::as_str);

            let created = ctx.backend.with_store(|store| {
                store
                    .add_channel(pid, name, group, url, logo, tvg, ua, rf)
                    .map_err(|e| e.to_string())
            })?;
            ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());

            let mut out = String::new();
            created.to_json(&mut out);
            Ok(out)
        }

        "channels_update" => {
            let cid = args
                .get("channel_id")
                .and_then(JsonValue::as_flexible_i64)
                .ok_or_else(|| "Missing `channel_id`".to_string())?;
            let name = args.get("name").and_then(JsonValue::as_str);
            let grp = args.get("group_name").and_then(JsonValue::as_str);
            let url = args.get("stream_url").and_then(JsonValue::as_str);
            let logo = args.get("logo_url").and_then(JsonValue::as_str);
            let tvg = args.get("tvg_id").and_then(JsonValue::as_str);
            let fav = args.get("is_favorite").and_then(JsonValue::as_bool);
            let hid = args.get("is_hidden").and_then(JsonValue::as_bool);
            let pref = args
                .get("preferred_stream_idx")
                .and_then(JsonValue::as_flexible_i64)
                .map(|i| i.max(0) as usize);

            let updated = ctx.backend.with_store(|store| {
                store
                    .update_channel(cid, name, grp, url, logo, tvg, fav, hid, pref)
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("Channel {} not found", cid))
            })?;
            ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());

            let mut out = String::new();
            updated.to_json(&mut out);
            Ok(out)
        }

        "channels_remove" => {
            let cid = args
                .get("channel_id")
                .and_then(JsonValue::as_flexible_i64)
                .ok_or_else(|| "Missing `channel_id`".to_string())?;
            let removed = ctx.backend.with_store(|store| {
                store.delete_channel(cid).map_err(|e| e.to_string())
            })?;
            if !removed {
                return Err(format!("Channel {} not found", cid));
            }
            ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());
            Ok(format!("{{\"deleted\":true,\"channelId\":{}}}", cid))
        }

        "settings_get" => ctx.backend.with_store(|store| {
            let st = store.get_settings().map_err(|e| e.to_string())?;
            let mut out = String::new();
            st.to_json_redacted(&mut out);
            Ok(out)
        }),

        "settings_update" => {
            // Security allow-list: block remote MCP callers from tampering with auth tokens,
            // LAN exposure, parental controls, proxy/cloud-sync credentials, or API keys.
            const ALLOWED_MCP_SETTINGS: &[&str] = &[
                "enginePreference",
                "decodeMode",
                "hdrPreference",
                "preferredAudioLanguage",
                "backgroundPlayOffscreen",
                "subtitlesEnabled",
                "preferredSubtitleLanguage",
                "subtitleDelayMs",
                "subtitleScale",
                "subtitleBgOpacity",
                "subtitleColor",
                "subtitleStyle",
                "subtitleFontFamily",
                "subtitleBold",
                "subtitlePosition",
                "ipStackMode",
                "smartRoutingEnabled",
                "noProxy",
                "defaultVolume",
                "liveSnapshotsEnabled",
                "showDiagnosticsHud",
                "targetBufferMs",
                "themeMode",
                "accentColor",
                "pipEnabled",
                "autoPipOnBackground",
                "audioOutputMode",
                "audioOutputDevice",
                "previewEnabled",
                "upscalingMode",
                "upscalingSharpness",
                "skipIntroMode",
                "skipCreditsMode",
                "metadataAutoFetch",
                "hlsMaxHeight",
                "sidebarWidth",
            ];
            let mut filtered = HashMap::new();
            for (k, v) in args {
                if ALLOWED_MCP_SETTINGS.contains(&k.as_str()) {
                    filtered.insert(k.clone(), v.clone());
                }
            }
            let mut patch = String::new();
            JsonValue::Object(filtered).to_json(&mut patch);
            let updated = ctx.backend.with_store(|store| {
                store.update_settings_json(&patch).map_err(|e| e.to_string())
            })?;
            let mut st_json = String::new();
            updated.to_json_redacted(&mut st_json);
            ctx.push_command_json(format!("{{\"cmd\":\"apply_settings\",\"settings\":{}}}", st_json));
            Ok(st_json)
        }

        "library_list_shares" => ctx.backend.with_store(|store| {
            let list = store.list_media_shares().map_err(|e| e.to_string())?;
            let mut out = String::from("[");
            for (i, s) in list.iter().enumerate() {
                if i > 0 { out.push(','); }
                s.to_json(&mut out);
            }
            out.push(']');
            Ok(out)
        }),

        "library_scan_share" => {
            let sid = args.get("share_id").and_then(|v| v.as_flexible_i64()).ok_or("Missing share_id")?;
            let sum = ctx.backend.with_store(|store| crate::vfs::scan_share_into_store(store, sid))?;
            let mut out = String::new();
            sum.to_json(&mut out);
            Ok(out)
        }

        "library_list_items" => {
            let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let kind = args.get("media_kind").and_then(|v| v.as_str());
            let cw = args.get("continue_watching").and_then(|v| v.as_bool()).unwrap_or(false);
            let limit = args.get("limit").and_then(|v| v.as_flexible_i64()).unwrap_or(100).clamp(1, 500) as usize;
            ctx.backend.with_store(|store| {
                let items = if !q.trim().is_empty() {
                    store.search_media_items(q, limit)
                } else {
                    store.list_media_items(kind, None, cw, false, limit)
                }.map_err(|e| e.to_string())?;
                let mut out = String::from("[");
                for (i, m) in items.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    m.to_json_redacted(&mut out);
                }
                out.push(']');
                Ok(out)
            })
        }

        "library_delete_item" => {
            if let Some(item_id) = args.get("item_id").and_then(|v| v.as_flexible_i64()).filter(|&x| x > 0) {
                let deleted = ctx.backend.with_store(|store| {
                    store.delete_media_item(item_id).map_err(|e| e.to_string())
                })?;
                if !deleted {
                    return Err(format!("Media item {} not found", item_id));
                }
                ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());
                Ok(format!("{{\"deleted\":true,\"itemId\":{}}}", item_id))
            } else {
                let clear_all = args.get("clear_all").and_then(|v| v.as_bool()).unwrap_or(false);
                let sid = args.get("share_id").and_then(|v| v.as_flexible_i64()).filter(|&x| x > 0);
                if !clear_all && sid.is_none() {
                    return Err("Provide `item_id`, `share_id`, or `clear_all: true`".to_string());
                }
                let removed = ctx.backend.with_store(|store| {
                    store.clear_media_items(sid).map_err(|e| e.to_string())
                })?;
                ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());
                Ok(format!("{{\"deletedCount\":{}}}", removed))
            }
        }

        "collections_delete" => {
            let cid = args.get("collection_id").and_then(|v| v.as_flexible_i64()).ok_or("Missing collection_id")?;
            if let Some(tid) = args.get("target_id").and_then(|v| v.as_flexible_i64()).filter(|&x| x > 0) {
                let ik = args.get("item_kind").and_then(|v| v.as_str()).unwrap_or("media");
                let removed = ctx.backend.with_store(|store| {
                    store.remove_collection_item(cid, ik, tid).map_err(|e| e.to_string())
                })?;
                ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());
                Ok(format!("{{\"removedItem\":{},\"collectionId\":{},\"targetId\":{}}}", if removed { "true" } else { "false" }, cid, tid))
            } else {
                ctx.backend.with_store(|store| {
                    store.delete_collection(cid).map_err(|e| e.to_string())
                })?;
                ctx.push_command_json("{\"cmd\":\"reload_catalog\"}".to_string());
                Ok(format!("{{\"deleted\":true,\"collectionId\":{}}}", cid))
            }
        }

        "collections_list" => ctx.backend.with_store(|store| {
            let cols = store.list_collections().map_err(|e| e.to_string())?;
            let mut out = String::from("[");
            for (i, c) in cols.iter().enumerate() {
                if i > 0 { out.push(','); }
                c.to_json(&mut out);
            }
            out.push(']');
            Ok(out)
        }),

        "epg_tv_guide_grid" => {
            let pid = args.get("playlist_id").and_then(|v| v.as_flexible_i64()).filter(|&n| n > 0);
            let grp = args.get("group_name").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
            let hrs = args.get("hours_ahead").and_then(|v| v.as_flexible_i64()).unwrap_or(6).clamp(1, 48);
            let max_ch = args.get("max_channels").and_then(|v| v.as_flexible_i64()).unwrap_or(40).clamp(1, 150) as usize;
            let now = unix_now();
            ctx.backend.with_store(|store| {
                let rows = store.list_tv_guide_grid(pid, grp, now - 3600, now + hrs * 3600, now, max_ch).map_err(|e| e.to_string())?;
                let mut out = String::from("[");
                for (i, r) in rows.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    r.to_json(&mut out);
                }
                out.push(']');
                Ok(out)
            })
        }

        "backup_export" => ctx.backend.with_store(|store| store.export_backup_json_redacted().map_err(|e| e.to_string())),

        "send_to_tv_discover" => {
            let timeout = args.get("timeout_ms").and_then(|v| v.as_flexible_i64()).unwrap_or(900) as u32;
            let peers = crate::send_to_tv::discover_ferrite_peers(timeout);
            let mut out = String::from("[");
            for (i, p) in peers.iter().enumerate() {
                if i > 0 { out.push(','); }
                p.to_json(&mut out);
            }
            out.push(']');
            Ok(out)
        }

        "plugins_list" => ctx.backend.with_store(|store| {
            let list = store.list_plugins().map_err(|e| e.to_string())?;
            let mut out = String::from("[");
            for (i, p) in list.iter().enumerate() {
                if i > 0 { out.push(','); }
                p.to_json(&mut out);
            }
            out.push(']');
            Ok(out)
        }),

        "plugins_toggle" => {
            let id = args.get("identifier").and_then(|v| v.as_str()).ok_or("Missing identifier")?;
            let en = args.get("enabled").and_then(|v| v.as_bool()).ok_or("Missing enabled")?;
            ctx.backend.with_store(|store| {
                store.set_plugin_enabled(id, en).map_err(|e| e.to_string())
            })?;
            let mut out = String::from("{\"ok\":true,\"identifier\":");
            push_json_str(&mut out, id);
            out.push_str(",\"enabled\":");
            out.push_str(if en { "true" } else { "false" });
            out.push('}');
            Ok(out)
        }

        other => Err(format!("Unknown MCP tool: {}", other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_streamable_http_server_handles_initialize_tools_channels_sources_playback_and_settings() {
        let mut server = McpServer::start_with_db_path(None, 0, false).expect("bind ephemeral MCP port");
        let port = server.port();
        assert!(port > 0);
        let tok = server.auth_token();

        // 1. Initialize handshake
        let init_resp = forward_jsonrpc_over_http_with_token(
            "127.0.0.1",
            port,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#,
            tok.as_deref(),
        )
        .unwrap()
        .unwrap();
        assert!(init_resp.contains("\"ferrite-iptv\""));
        assert!(init_resp.contains("\"2025-03-26\""));

        // 2. Notification returns HTTP 202 (None)
        let notif = forward_jsonrpc_over_http_with_token(
            "127.0.0.1",
            port,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            tok.as_deref(),
        )
        .unwrap();
        assert!(notif.is_none());

        // 3. Add M3U source via tools/call
        let add_src = forward_jsonrpc_over_http_with_token(
            "127.0.0.1",
            port,
            r##"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"sources_add_m3u","arguments":{"name":"HK Live","raw_text":"#EXTM3U\n#EXTINF:-1 group-title=\"News\",RTHK 31 HD\nhttp://rthk.test/31.ts\n"}}}"##,
            tok.as_deref(),
        )
        .unwrap()
        .unwrap();
        assert!(add_src.contains("HK Live"));
        assert!(add_src.contains("\\\"channelCount\\\":1"));

        // 4. Add a custom channel, modify it to favorite, and play it by fuzzy name!
        let add_ch = forward_jsonrpc_over_http_with_token(
            "127.0.0.1",
            port,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"channels_add","arguments":{"playlist_id":1,"name":"ViuTV 99","group_name":"Entertainment","stream_url":"http://viu.test/99.m3u8"}}}"#,
            tok.as_deref(),
        )
        .unwrap()
        .unwrap();
        assert!(add_ch.contains("ViuTV 99"));

        let upd_ch = forward_jsonrpc_over_http_with_token(
            "127.0.0.1",
            port,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"channels_update","arguments":{"channel_id":2,"is_favorite":true,"name":"ViuTV 99 UHD"}}}"#,
            tok.as_deref(),
        )
        .unwrap()
        .unwrap();
        assert!(upd_ch.contains("ViuTV 99 UHD"));

        let play_ch = forward_jsonrpc_over_http_with_token(
            "127.0.0.1",
            port,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"playback_play_channel","arguments":{"channel_name":"ViuTV"}}}"#,
            tok.as_deref(),
        )
        .unwrap()
        .unwrap();
        assert!(play_ch.contains("\\\"status\\\":\\\"playing\\\""));

        // 5. Update settings & verify UI command queue received play_channel + apply_settings
        let set_upd = forward_jsonrpc_over_http_with_token(
            "127.0.0.1",
            port,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"settings_update","arguments":{"defaultVolume":0.75,"liveSnapshotsEnabled":true}}}"#,
            tok.as_deref(),
        )
        .unwrap()
        .unwrap();
        assert!(set_upd.contains("0.750"));

        let drained = server.poll_commands_json();
        assert!(drained.contains("\"play_channel\""));
        assert!(drained.contains("\"apply_settings\""));
        assert_eq!(server.poll_commands_json(), "[]");

        // 6. Read resource `ferrite://status`
        let res_read = forward_jsonrpc_over_http_with_token(
            "127.0.0.1",
            port,
            r#"{"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":"ferrite://status"}}"#,
            tok.as_deref(),
        )
        .unwrap()
        .unwrap();
        assert!(res_read.contains("ViuTV 99 UHD"));

        server.stop();
    }

    #[test]
    fn mcp_opt_in_bearer_auth_enforces_token_and_blocks_cross_origin_and_dns_rebinding() {
        let store = Arc::new(Mutex::new(CatalogStore::open_in_memory().unwrap()));
        let token = {
            let s = store.lock().unwrap();
            let updated = s
                .update_settings_json(r#"{"mcpAuthEnabled":true}"#)
                .unwrap();
            assert!(updated.mcp_auth_enabled);
            updated.mcp_auth_token.expect("auto-generated token")
        };
        assert!(token.starts_with("frt_") && token.len() >= 32);

        let mut server =
            McpServer::start_with_shared_store(Arc::clone(&store), 0, false).expect("bind MCP");
        let port = server.port();
        assert_eq!(server.auth_token().as_deref(), Some(token.as_str()));

        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

        // 1. Missing Bearer token -> 401 Unauthorized
        let unauth = forward_jsonrpc_over_http("127.0.0.1", port, ping);
        assert!(unauth.is_err());

        // 2. Wrong Bearer token -> 401 Unauthorized
        let wrong = forward_jsonrpc_over_http_with_token("127.0.0.1", port, ping, Some("wrong"));
        assert!(wrong.is_err());

        // 3. Valid Bearer token -> 200 OK
        let ok = forward_jsonrpc_over_http_with_token("127.0.0.1", port, ping, Some(&token))
            .unwrap()
            .unwrap();
        assert!(ok.contains("\"result\":{}"));

        // 4. Cross-origin browser request -> 403 Forbidden & no wildcard CORS
        let mut s_origin = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req_origin = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: https://evil.example\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            port,
            token,
            ping.len(),
            ping
        );
        s_origin.write_all(req_origin.as_bytes()).unwrap();
        let mut resp_origin = String::new();
        s_origin.read_to_string(&mut resp_origin).unwrap();
        assert!(resp_origin.starts_with("HTTP/1.1 403"));
        assert!(!resp_origin.contains("Access-Control-Allow-Origin: *"));

        // 5. DNS rebinding Host header -> 403 Forbidden
        let mut s_host = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req_host = format!(
            "POST /mcp HTTP/1.1\r\nHost: attacker.example:{}\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            port,
            token,
            ping.len(),
            ping
        );
        s_host.write_all(req_host.as_bytes()).unwrap();
        let mut resp_host = String::new();
        s_host.read_to_string(&mut resp_host).unwrap();
        assert!(resp_host.starts_with("HTTP/1.1 403"));

        server.stop();
    }

    #[test]
    fn mcp_lan_mode_automatically_requires_bearer_token() {
        let store = Arc::new(Mutex::new(CatalogStore::open_in_memory().unwrap()));
        let mut server =
            McpServer::start_with_shared_store(Arc::clone(&store), 0, true).expect("bind LAN MCP");
        let port = server.port();
        let tok = server.auth_token().expect("LAN mode must auto-require Bearer token");
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

        assert!(forward_jsonrpc_over_http("127.0.0.1", port, ping).is_err());
        let ok = forward_jsonrpc_over_http_with_token("127.0.0.1", port, ping, Some(&tok))
            .unwrap()
            .unwrap();
        assert!(ok.contains("\"result\":{}"));
        server.stop();
    }

    #[test]
    fn mcp_settings_update_blocks_security_keys_and_redacts_secrets() {
        let store = Arc::new(Mutex::new(CatalogStore::open_in_memory().unwrap()));
        let token = {
            let s = store.lock().unwrap();
            let updated = s
                .update_settings_json(
                    r#"{"mcpAuthEnabled":true,"proxyUrl":"http://alice:supersecret@proxy.example:8080","cloudSyncToken":"sync_secret_987654321"}"#,
                )
                .unwrap();
            updated.mcp_auth_token.expect("token")
        };

        let mut server =
            McpServer::start_with_shared_store(Arc::clone(&store), 0, false).expect("bind MCP");
        let port = server.port();

        // 1. settings_get must redact sensitive tokens and proxy credentials
        let get_req = r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"settings_get","arguments":{}}}"#;
        let get_resp = forward_jsonrpc_over_http_with_token("127.0.0.1", port, get_req, Some(&token))
            .unwrap()
            .unwrap();
        assert!(!get_resp.contains(&token), "MCP settings_get leaked raw mcpAuthToken");
        assert!(!get_resp.contains("supersecret"), "MCP settings_get leaked proxy password");
        assert!(!get_resp.contains("sync_secret_987654321"), "MCP settings_get leaked cloudSyncToken");

        // 2. settings_update must ignore security-sensitive keys while applying allowed keys
        let upd_req = r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"settings_update","arguments":{"mcpAuthEnabled":false,"mcpAllowLan":true,"proxyUrl":"http://evil.example:8080","parentalControlsEnabled":false,"showDiagnosticsHud":false}}}"#;
        let _ = forward_jsonrpc_over_http_with_token("127.0.0.1", port, upd_req, Some(&token))
            .unwrap()
            .unwrap();
        {
            let s = store.lock().unwrap();
            let st = s.get_settings().unwrap();
            assert!(st.mcp_auth_enabled, "MCP must not disable mcpAuthEnabled");
            assert!(!st.mcp_allow_lan, "MCP must not enable mcpAllowLan");
            assert_eq!(st.proxy_url.as_deref(), Some("http://alice:supersecret@proxy.example:8080"));
            assert!(!st.show_diagnostics_hud, "Allowed key showDiagnosticsHud should apply");
        }

        // 3. Spoofed Origin prefix ("http://localhost.evil.com") must be rejected with 403
        let ping = r#"{"jsonrpc":"2.0","id":12,"method":"ping"}"#;
        let mut s_spoof = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req_spoof = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost.evil.com\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            port,
            token,
            ping.len(),
            ping
        );
        s_spoof.write_all(req_spoof.as_bytes()).unwrap();
        let mut resp_spoof = String::new();
        s_spoof.read_to_string(&mut resp_spoof).unwrap();
        assert!(resp_spoof.starts_with("HTTP/1.1 403"));

        server.stop();
    }
}
