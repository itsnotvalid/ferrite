# Ferrite

[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)

**Ferrite** is a fast, lightweight, 100% clean-room cross-platform IPTV player powered by a **zero-crate-dependency Rust media, EPG & catalog engine** paired with native hardware-accelerated clients across **macOS, iOS, iPadOS, Apple TV (tvOS), Android, Android TV, Windows, and Linux**.

---

## Supported Platforms & Native Clients

| Platform | Client Directory | UI Stack | Primary Hardware Media Pipeline | Automatic Native Fallback |
| :--- | :--- | :--- | :--- | :--- |
| **macOS 14+** | [`apps/apple`](apps/apple) | Native SwiftUI (`NavigationSplitView` + `.inspector` + Multi-View) | `ferrite-media` → `AVSampleBufferDisplayLayer` (EDR/HDR) + Metal 1080i Deinterlacer | Apple `AVPlayer` |
| **iOS & iPadOS 17+** | [`apps/apple`](apps/apple) | Native SwiftUI (iPad 3-pane split; iPhone 16:9 swipe-to-zap + PiP + Files importer) | `ferrite-media` → `AVSampleBufferDisplayLayer` + Metal 1080i + `AVAudioSession` | Apple `AVPlayerViewController` |
| **Apple TV (tvOS 17+)** | [`apps/apple`](apps/apple) | 10-Foot Siri Remote Focus UI + Embedded LAN Web Drop (`:8765`) | `ferrite-media` → `AVSampleBufferDisplayLayer` + Metal 1080i + 4-Stream Grid | Apple `AVPlayerViewController` |
| **Android & Android TV** | [`apps/android`](apps/android) | Kotlin Adaptive Phone/Tablet (Touch + PiP) & Android TV (`LEANBACK_LAUNCHER` D-pad + `0–9` Zap + LAN Drop) | Zero-GC `DirectByteBuffer` JNI → Hardware-only `MediaCodec` (`Surface`) + `AudioTrack` PI Sync | `androidx.media3.exoplayer` (`ExoPlayer`) |
| **Windows 10/11** (`x64`/`ARM64`) | [`apps/windows`](apps/windows) | 100% Rust Native Win32 Dark-Cinema GUI (`user32` / `gdi32` / `dwmapi`) | `ferrite-media` + `WinHTTP` → `D3D11` (`D3D11VA`) / Media Foundation Hardware MFTs | Windows Media Foundation URL Engine |
| **Linux Desktop** (`Wayland`/`X11`) | [`apps/linux`](apps/linux) | 100% Rust Runtime-Bound GTK 4 (`libgtk-4.so.1`) | `ferrite-media` + `libcurl` → GStreamer `appsrc` + VA-API / NVDEC / V4L2 → `gtk4paintablesink` | GStreamer `playbin3` / `playbin` |

---

## Core Engine Highlights (`crates/`)

- **[`ferrite-core`](crates/ferrite-core)** *(Zero external Rust crates)*:
  - **Playlist & Xtream Codes Importer**: Extended M3U/M3U8 & `#genre#` TXT parser with `$Label` multi-line route merging, `#EXTVLCOPT` per-channel `User-Agent`/`Referer`, and `player_api.php` Xtream importer (extracting `max_connections`, live categories, dual MPEG-TS + HLS routes, `xc` archive rules, and `xmltv.php` EPG URLs).
  - **Streaming `.xml` / `.xml.gz` XMLTV Engine**: Chunked 64 KB gzip decompression (`zlib` on Unix/Apple/Android + pure-Rust RFC 1952/1951 DEFLATE on Windows) + zero-DOM XMLTV parser with **3-tier automatic channel linking** (`tvg-id` → exact name → broadcast short-name stripping `HD`/`UHD`/`4K`/`50fps`).
  - **Catch-up URL Resolver**: Supports `default`, `append`, `shift`/`timeshift`, `flussonic`, Xtream `xc` (`/timeshift/...`), and operator `PLTV` `${(b)yyyyMMddHHmmss}` templates.
  - **SQLite WAL + Dual FTS5 Search**: Sub-5 ms prefix search across channels/groups (`channels_fts`) and EPG schedules (`epg_programmes_fts`), linking system `libsqlite3` on Apple/Linux, bundled SQLite FTS5 on Android NDK, and built-in `winsqlite3.dll` on Windows 10/11.
- **[`ferrite-media`](crates/ferrite-media)** *(Zero external Rust crates)*:
  - **Byte-Level Stream Prober**: Locks onto `188` / `192` / `204`-byte MPEG-TS strides (even behind disguised PNG/JPEG headers), `FLV\x01` HTTP-FLV, `udp://` / `rtp://` multicast, and `#EXTM3U` HLS.
  - **Low-Latency RFC 8216 HLS Tracker**: Multivariant bandwidth/codec selection + live-edge sliding window.
  - **Sync-Locked MPEG-TS, HTTP-FLV & RTP/UDP Demuxers**: PAT/PMT PSI discovery, PES reassembly, 26.5-hour 33-bit PTS rollover unwrapping, Enhanced RTMP/FLV (`AVC` + `hvc1` `HEVC`), IPv4/IPv6 multicast/SSM sockets, and 16-bit wrap-safe RFC 3550 RTP reordering.
  - **Broadcast Video & 5-Codec Audio Normalizers**: Exp-Golomb H.264/HEVC SPS parsing (10-bit HDR & 1080i interlacing detection), open-GOP non-IDR recovery, HEVC RASL trimming, and framing for **AAC-LC, Dolby AC-3, Dolby E-AC-3, MP2, and MP3**.
  - **PI Live-Edge Rate Controller**: Smooth `0.94× → 1.00× → 1.03×` clock controller preventing buffer bloat and underruns.
- **[`ferrite-ffi`](crates/ferrite-ffi)**:
  - Panic-guarded C-ABI header ([`ferrite.h`](crates/ferrite-ffi/include/ferrite.h)) for Apple `CoreMedia` / C consumers.
  - Zero-dependency Android/JVM JNI bridge ([`jni_bridge.rs`](crates/ferrite-ffi/src/jni_bridge.rs)) draining Annex-B video & audio packets into a single reusable `DirectByteBuffer` with zero per-frame GC allocations.

---

## Embedded Model Context Protocol (MCP) Server

Ferrite embeds a zero-dependency **Model Context Protocol (`2025-03-26` Streamable HTTP + `2024-11-05` HTTP/SSE + `--mcp-stdio`)** server directly inside `ferrite-core` so AI coding assistants and home-theater agents (e.g. Antigravity, Cursor, VS Code) can control live playback, manage IPTV sources/channels, query EPG & catch-up schedules, and update persistent settings.

### Toggling the MCP Server in the App Menu
- **macOS**: Top menu bar **`MCP Server → Enable MCP Server`** (`⇧⌘M`) or Sidebar `Preferences → MCP Server (:9876)`
- **Windows**: Top menu bar **`MCP Server → Enable MCP Server (:9876)`** (`Ctrl+Shift+M`) or Sidebar `MCP Server` toggle
- **Linux**: Left Sidebar **`○ MCP Server: OFF / ● MCP Server: ON (:9876 /mcp)`** toggle button
- **iOS / iPadOS**: Sidebar `Preferences → MCP Server (:9876)` (+ `Allow LAN MCP Access`)
- **Apple TV (`tvOS`) & Android / Android TV**: Quick-actions **`MCP Server`** / **`MCP`** toggle (with LAN mode available to control living-room TVs over Wi-Fi/Ethernet)

### Connecting an MCP Client

**Option A — Streamable HTTP (`2025-03-26`, works locally or over LAN):**
```json
{
  "mcpServers": {
    "ferrite": {
      "url": "http://127.0.0.1:9876/mcp"
    }
  }
}
```
*(Legacy HTTP+SSE clients can connect to `http://127.0.0.1:9876/sse`.)*

**Option B — Desktop `stdio` Bridge (`--mcp-stdio`):**
```json
{
  "mcpServers": {
    "ferrite": {
      "command": "/Applications/Ferrite.app/Contents/MacOS/Ferrite",
      "args": ["--mcp-stdio"]
    }
  }
}
```
*(Use `ferrite --mcp-stdio` on Linux or `Ferrite.exe --mcp-stdio` on Windows.)*

### Available MCP Tools (19) & Resources (4)
- **Playback & Play Options**: `playback_get_status`, `playback_play_channel` (by ID or fuzzy FTS5 channel name), `playback_control` (`play`, `pause`, `toggle_play_pause`, `stop`, `next_channel`, `previous_channel`, `return_to_live`, `toggle_pip`), `playback_set_audio` (`volume`, `muted`), `playback_set_options` (`engine_preference`, backup `route_index`, 4-stream `multi_view_enabled` & `focused_slot`, `show_diagnostics_hud`, `show_epg`), `playback_play_catchup`.
- **Sources & EPG**: `sources_list`, `sources_add_m3u` (URL, raw `#EXTM3U` text, or empty custom source), `sources_add_xtream`, `sources_update`, `sources_remove`, `epg_query_and_sync` (`now_playing`, `channel_schedule`, `search` FTS5, `sync` `.xml`/`.xml.gz`).
- **Channels & Groups**: `channels_list_groups`, `channels_list` (filter by source/group/favorites or FTS5 `search_query`), `channels_get_streams`, `channels_add`, `channels_update` (rename, regroup, re-URL, favorite, hide, preferred route), `channels_remove`.
- **Settings & Resources**: `settings_get`, `settings_update`, plus `ferrite://status`, `ferrite://sources`, `ferrite://channels/favorites`, and `ferrite://settings`.

---

## Building & Testing

### 1. Run Rust Workspace, C-ABI & JVM JNI Verification (Linux or macOS)

```bash
cargo test --workspace
```

### 2. Apple Platforms — macOS (`arm64`, `x86_64`, `Universal`), iOS/iPadOS & Apple TV (`tvOS`)

```bash
# Build dedicated arm64, x86_64, and universal macOS .dmg installers (with AppIcon.icns & /Applications drop link),
# multi-platform FerriteFFI.xcframework, and sideloadable iOS + tvOS .ipa packages -> dist/
./scripts/build-apple.sh --xcframework --ipa --all-macos-dmgs
```

### 3. Android & Android TV (`arm64-v8a`, `armeabi-v7a`, `x86_64` & `Universal` APKs)

```bash
export ANDROID_NDK_HOME=/path/to/android-ndk-r26d
export SQLITE_AMALGAMATION_DIR=/path/to/sqlite-amalgamation
./scripts/build-android.sh
```

### 4. Windows 10 / 11 (`x86_64` & `ARM64` `Setup.exe` Installers + Portable `.zip`)

```powershell
pwsh ./scripts/build-windows.ps1 -AllArch
```

### 5. Linux Desktop (`x86_64` & `ARM64` `.deb`, `.rpm`, `.AppImage` & `.tar.gz`)

```bash
./scripts/build-linux.sh --package
```

---

## License

Source-available under the [**MIT + NO CLAUDE License (`MITNC-1.0`)**](LICENSE) (`SPDX-License-Identifier: LicenseRef-MITNC-1.0`).
