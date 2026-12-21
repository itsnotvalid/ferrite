# Ferrite

[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)
[![Repository: ngjames/ferrite](https://img.shields.io/badge/GitHub-ngjames%2Fferrite-181717?logo=github)](https://github.com/ngjames/ferrite)

**Ferrite** (`io.ngjames.ferrite`) is a fast, lightweight, 100% clean-room cross-platform IPTV player powered by a **zero-external-crate Rust media, HDR, EPG, catalog & MCP engine** paired with native hardware-accelerated clients across **macOS, iOS, iPadOS, Apple TV (tvOS), Android, Android TV, Windows, and Linux**.

For deep-dive system diagrams, crate boundaries, bitstream normalizers, SQLite FTS5 schema, and FFI/JNI memory layout, see **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)**.

---

## Table of Contents

1. [Supported Platforms & Native Clients](#supported-platforms--native-clients)
2. [Feature Overview (Existing & Added)](#feature-overview-existing--added)
   - [IPTV Sources, Xtream Codes & Living-Room LAN Drop](#1-iptv-sources-xtream-codes--living-room-lan-drop)
   - [Streaming XMLTV EPG & 6-Mode Catch-up Replay](#2-streaming-xmltv-epg--6-mode-catch-up-replay)
   - [SQLite WAL + Dual FTS5 Instant Search & Catalog](#3-sqlite-wal--dual-fts5-instant-search--catalog)
   - [Hybrid Hardware Media Engine, Fast-Zap & Multi-View](#4-hybrid-hardware-media-engine-fast-zap--multi-view)
   - [Video Codecs (`H.264`, `HEVC`, `AV1`) & 7 HDR Formats](#5-video-codecs-h264-hevc-av1--7-hdr-formats)
   - [15 Audio Formats & Live Multi-Track PMT Switching](#6-15-audio-formats--live-multi-track-pmt-switching)
   - [Embedded Model Context Protocol (MCP) Server](#7-embedded-model-context-protocol-mcp-server)
   - [Real-Time Diagnostics HUD & Controls](#8-real-time-diagnostics-hud--controls)
3. [Building, Testing & Native Packaging](#building-testing--native-packaging)
4. [License](#license)

---

## Supported Platforms & Native Clients

| Platform | Architectures | Client Directory | Native UI Stack | Primary Hardware Media Pipeline | Automatic Circuit-Breaker Fallback |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **macOS 14+** | `arm64`, `x86_64`, `Universal` (`.dmg`) | [`apps/apple`](apps/apple) | SwiftUI (`NavigationSplitView` + `.inspector` + 2×2 Multi-View + Menu Bar) | `ferrite-media` → `AVSampleBufferDisplayLayer` (EDR/HDR) + Metal `1080i` Compute Deinterlacer | Apple `AVPlayer` |
| **iOS & iPadOS 17+** | `arm64` (`.ipa` + `.xcframework`) | [`apps/apple`](apps/apple) | SwiftUI (iPad 3-pane split; iPhone 16:9 swipe-to-zap + PiP + `Files` importer) | `ferrite-media` → `AVSampleBufferDisplayLayer` (EDR/HDR) + Metal `1080i` + `AVAudioSession` | Apple `AVPlayerViewController` |
| **Apple TV (`tvOS 17+`)** | `arm64` (`.ipa` + `.xcframework`) | [`apps/apple`](apps/apple) | 10-Foot Siri Remote Focus UI + 2×2 Multi-View + Embedded LAN Web Drop (`:8765`) | `ferrite-media` → `AVSampleBufferDisplayLayer` + Metal `1080i` + `CoreAudio` Surround/Atmos | Apple `AVPlayerViewController` |
| **Android & Android TV** (`API 26–35`) | `arm64-v8a`, `armeabi-v7a`, `x86_64`, `Universal` (`.apk`) | [`apps/android`](apps/android) | Kotlin Adaptive Phone/Tablet (Touch + PiP) & Android TV (`LEANBACK_LAUNCHER` D-pad + `0–9` Zap + LAN Drop) | Zero-GC `DirectByteBuffer` JNI → Hardware-only `MediaCodec` (`Surface`) + `AudioTrack` / IEC 61937 Passthrough | `androidx.media3.exoplayer` (`ExoPlayer`) |
| **Windows 10 / 11** | `x86_64`, `ARM64` (`Setup.exe` + `.zip`) | [`apps/windows`](apps/windows) | 100% Rust Native Win32 Dark-Cinema GUI (`user32` / `gdi32` / `dwmapi`) | `ferrite-media` + `WinHTTP` → Direct3D 11 (`D3D11VA`) / Media Foundation Hardware MFTs | Windows Media Foundation URL Engine |
| **Linux Desktop** (`Wayland` & `X11`) | `x86_64`, `arm64` (`.deb`, `.rpm`, `.AppImage`, `.tar.gz`) | [`apps/linux`](apps/linux) | 100% Rust Runtime-Bound GTK 4 (`libgtk-4.so.1`) | `ferrite-media` + `libcurl` → GStreamer `appsrc` + VA-API / NVDEC / V4L2 → `gtk4paintablesink` | GStreamer `playbin3` / `playbin` |

---

## Feature Overview (Existing & Added)

### 1. IPTV Sources, Xtream Codes & Living-Room LAN Drop

- **Extended M3U / M3U8 & `#genre#` TXT Playlists**:
  - Streaming line parser handling quoted commas in `#EXTINF`, `tvg-id`, `tvg-name`, `tvg-logo`, `group-title`, `url-tvg` / `x-tvg-url` header EPG auto-discovery, and classic `Category,#genre#` playlists.
  - **Multi-Route Deduplication & `$Label` Merging**: Automatically merges duplicate channel entries and `http://...$HD Backup` suffixes into ordered primary/backup `StreamRoute`s per channel for instant 1-click or MCP route failover.
  - **Per-Stream HTTP Headers**: Extracts `#EXTVLCOPT:http-user-agent=...`, `#EXTVLCOPT:http-referrer=...`, `#KODIPROP`, and Kodi pipe-delimited `|User-Agent=...&Referer=...` options and applies them across both the Rust transport and native fallback players.
- **Xtream Codes Account Importer**:
  - Authenticates against `player_api.php`, extracts account `max_connections` (used to guard hover pre-warming on single-connection panels), imports live categories, registers **dual live routes** (low-latency `.ts` primary + `.m3u8` HLS backup), configures `tv_archive` / `tv_archive_duration` catch-up rules, and links `xmltv.php` guide feeds.
- **Local File, Clipboard & Living-Room LAN Web Drop (`:8765`)**:
  - Native file pickers on macOS/iOS (`fileImporter`), Android Storage Access Framework (SAF), and Windows (`Ctrl+O` Clipboard M3U/URL/`xtream://user:pass@host:port` quick import).
  - **Zero-Typing TV Onboarding**: Apple TV (`tvOS`) and Android TV include an embedded HTTP portal (`http://<tv-lan-ip>:8765`) so users can paste M3U URLs, upload playlists, or enter Xtream credentials from any phone or laptop on the same Wi-Fi.

### 2. Streaming XMLTV EPG & 6-Mode Catch-up Replay

- **Chunked `.xml` & `.xml.gz` Streaming Engine**:
  - Decompresses multi-hundred-megabyte `.xml.gz` guides in 64 KB chunks (`libz` on Apple/Linux/Android; pure-Rust RFC 1952/1951 Fixed & Dynamic Huffman DEFLATE on Windows) into a zero-DOM streaming XMLTV state machine with minimal memory footprint.
- **3-Tier Automatic Channel Linking & Logo Backfill**:
  - Matches XMLTV `<programme>` entries to catalog channels via: **(1)** exact `tvg-id`, **(2)** exact case-insensitive channel name, and **(3)** normalized broadcast short-name (stripping `HD`, `FHD`, `UHD`, `4K`, `HEVC`, `50fps`, `60fps`, and regional tags), while backfilling missing channel logos from XMLTV `<icon>` tags.
- **6 Catch-up / Timeshift URL Engines**:
  - Click any past programme with a `↺` badge (or invoke `playback_play_catchup` via MCP) to replay archives across all major operator formats:
    - `default` (full URL replacement template)
    - `append` (query/path suffix template)
    - `shift` / `timeshift` (`?utc={utc}&lutc={lutc}`)
    - `flussonic` (`archive-{utc}-{duration}.m3u8` / `timeshift_abs-{utc}.ts`)
    - `xc` (Xtream Codes `/timeshift/{user}/{pass}/{duration_min}/{Y-m-d:H-i}/{stream_id}.ts`)
    - `pltv` (Operator `playseek=${(b)yyyyMMddHHmmss}-${(e)yyyyMMddHHmmss}`)
  -Supports `${utc}`, `${start}`, `${end}`, `${lutc}`/`${now}`, `${duration}`, `${duration_min}`, `${offset}`, `${Y}`/`${m}`/`${d}`/`${H}`/`${M}`/`${S}`, and `${(b)...}`/`${(e)...}` placeholders.

### 3. SQLite WAL + Dual FTS5 Instant Search & Catalog

- **Sub-5 ms Full-Text Search**: Dual SQLite WAL + `FTS5` virtual tables index 50,000+ channels/groups (`channels_fts`) and millions of EPG programmes (`epg_programmes_fts`) for instant prefix search.
- **State-Preserving Playlist Refresh**: Re-syncing an M3U or Xtream source updates stream URLs and adds new channels while preserving user **Favorites (`★`)**, **Hidden channels**, **Custom user-added channels**, and **Preferred stream route indices**.
- **Zero External Database Crates**: Links system `libsqlite3` on Apple & Linux, compiled SQLite Amalgamation with `SQLITE_ENABLE_FTS5` on Android NDK, and Windows 10/11's built-in system `winsqlite3.dll`.

### 4. Hybrid Hardware Media Engine, Fast-Zap & Multi-View

- **Byte-Level Stream Prober**:
  - Inspects initial transport bytes to lock onto `188` / `192` (`M2TS`) / `204` (DVB Reed-Solomon)-byte MPEG-TS strides—**even when disguised behind fake PNG/JPEG/GIF magic headers** used by IPTV CDNs—plus `FLV\x01` HTTP-FLV, `udp://` / `rtp://` multicast, and `#EXTM3U` HLS.
- **Sync-Locked MPEG-TS, Enhanced HTTP-FLV, HLS & RTP/UDP Transports**:
  - **MPEG-TS**: PAT (`0x0000`) & PMT PSI parsing, PES packet reassembly, continuity-counter loss tracking, and **26.5-hour 33-bit `90 kHz` PTS/DTS rollover unwrapping**.
  - **Enhanced RTMP / HTTP-FLV**: Supports legacy FLV tags and Enhanced FLV FourCCs (`avc1`, `hvc1`, `av01`, `dvh1`/`dvhe`/`dav1`, `mp4a`, `Opus`, `fLaC`, `ac-3`, `ec-3`, `ac-4`, `.mp3`).
  - **UDP / RTP Multicast & SSM**: IPv4 & IPv6 `IP_ADD_MEMBERSHIP` / `IP_ADD_SOURCE_MEMBERSHIP` (`udp://source@group:port`) sockets with a **16-bit wrap-safe RFC 3550 RTP reorder buffer**.
  - **RFC 8216bis Low-Latency HLS**: Live-edge sliding window tracker, discontinuity handling, and automatic fallback handoff for FairPlay/AES-128 encrypted or fMP4 init-map playlists.
- **Sub-300 ms Fast-Zap & PI Live-Edge Clock Controller**:
  - Immediate rendering on open-GOP recovery keyframes (dropping undecodable leading HEVC `RASL` frames to eliminate green/gray macroblock flash on channel switch).
  - Proportional-integral (PI) playback clock controller smoothly modulates rate (`0.94×` cushion fill → `1.00×` locked → `1.03×` drift catch-up) for zero buffer stalls and zero latency creep.
  - **Connection-Limit-Safe Hover Pre-Warm**: Pre-warms DNS/TCP/TLS on channel hover without pulling media bytes when `max_connections > 1`, plus **1-Keyframe Live Channel Preview Snapshots** on macOS/iOS.
- **GPU `1080i` Deinterlacing, 4-Stream Multi-View & PiP**:
  - Hardware `1080i` interlaced broadcast detection (`frame_mbs_only_flag == 0` / HEVC `field_seq_flag`) routed through zero-copy `IOSurface` **Metal motion-adaptive compute deinterlacing** (Apple), `D3D11VideoProcessor` (Windows), and `VA-API` (Linux).
  - **2×2 4-Stream Simultaneous Multi-View Grid** with solo audio focus switching, plus native **Picture-in-Picture (PiP)** on macOS, iOS/iPadOS, and Android.
- **Seamless Circuit-Breaker Fallback**:
  - Watchdog automatically hands off DRM, encrypted HLS, DASH, or unsupported VOD containers to the platform's native engine (`AVPlayer`, `ExoPlayer`, `Media Foundation`, `GStreamer playbin3`) while preserving custom HTTP headers.

### 5. Video Codecs (`H.264`, `HEVC`, `AV1`) & 7 HDR Formats

Ferrite parses bitstream VUI, AV1 `color_config`, MPEG-TS PMT descriptors, SEI messages, and AV1 Metadata OBUs in pure Rust and wires colorimetry + static/dynamic HDR metadata directly into each OS's hardware compositor:

| HDR / Video Format | Bitstream & Container Signaling Parsed | Native OS Hardware Presentation |
| :--- | :--- | :--- |
| **Dolby Vision** | MPEG-TS PMT `0xB0` (`DOVI` profile/BL/EL/RPU), HEVC `UNSPEC62` RPU & `UNSPEC63` EL NAL preservation, Enhanced FLV & HLS `dvh1`/`dvhe`/`dav1` (`SUPPLEMENTAL-CODECS`), ITU-T T.35 `0xB5 / 0x003B` | **Apple**: `AVSampleBufferDisplayLayer` EDR + `dvh1`/`dvhe`<br>**Android / TV**: Hardware `video/dolby-vision` `MediaCodec` |
| **HDR10+** | `SMPTE ST 2094-40` Dynamic Metadata via Prefix SEI `4` & AV1 `OBU_METADATA_ITUT_T35` (`0xB5 / 0x003C / 0x0001`) | **Android / TV**: `COLOR_TRANSFER_ST2084` + dynamic SEI/OBU passthrough to hardware `MediaCodec`<br>**Apple**: EDR PQ + ST 2086 static base |
| **HDR10** | `SMPTE ST 2084 (PQ)` (`transfer=16`) + `BT.2020` (`primaries=9`), SEI `137` / `OBU_METADATA_HDR_MDCV` (24B `SMPTE ST 2086` primaries + min/max luminance), SEI `144` / `OBU_METADATA_HDR_CLL` (`MaxCLL`/`MaxFALL`) | **Apple**: `ITU_R_2020` + `SMPTE_ST_2084_PQ` + 24B `MasteringDisplayColorVolume` + 4B `ContentLightLevelInfo` + `.rgba16Float` Metal EDR<br>**Android**: 25B `CTA-861.3` `KEY_HDR_STATIC_INFO`<br>**Linux / Win**: 10-bit `VA-API` / `D3D11VA` |
| **HLG (Hybrid Log-Gamma)** | `ARIB STD-B67` (`transfer=18`) in VUI / AV1 `color_config` **plus** DVB UHD mid-stream Prefix SEI `147` (`alternative_transfer_characteristics = 18`) | **Apple**: `ITU_R_2100_HLG` + `.itur_2100_HLG` Metal EDR<br>**Android**: `COLOR_STANDARD_BT2020` + `COLOR_TRANSFER_HLG` |
| **HDR Vivid** | `CUVA 005` / UWA Dynamic Metadata via ITU-T T.35 (`0x26 / 0x0004 / 0x0005`) over PQ or HLG | Hardware PQ/HLG transfer surface + dynamic SEI/OBU preservation + HUD telemetry badge |
| **SL-HDR (`SL-HDR1` / `SL-HDR2`)** | `ETSI TS 103 433` via ITU-T T.35 (`0xB5` / `0xFF` provider `0x003A`) | Hardware transfer surface + SEI preservation + HUD telemetry badge |
| **SDR** | `ITU-R BT.709` (`primaries=1`, `transfer=1`, `matrix=1`) & `Display P3` (`primaries=12`) | Color-accurate `ITU_R_709_2` / `P3_D65` hardware display planes |
| **Video Codecs** | **H.264 / AVC** (AVCC/Annex-B, 8/10-bit, `1080i` PAFF/MBAFF), **H.265 / HEVC** (`hvc1`/Annex-B, Main & Main10, `1080i` field-seq), **AV1** (`OBU_SEQUENCE_HEADER` + `av1C` atom + raw OBUs) | **Apple**: `VideoToolbox` (`VTIsHardwareDecodeSupported` for `av01`)<br>**Android**: Hardware-only `MediaCodec` (`avc`, `hevc`, `av01`, `dolby-vision`)<br>**Linux**: `vah264dec`/`vah265dec`/`vaav1dec`/`nvav1dec`/`dav1ddec`<br>**Windows**: `D3D11VA` H.264, HEVC & `MF_VIDEO_FORMAT_AV1` MFTs |

- **Configurable HDR Output & HLS Variant Preference**: Switch between `Auto HDR`, `Prefer Dolby Vision`, `Prefer HDR10 / PQ`, `Prefer Broadcast HLG`, and `Force SDR` from the app UI, TV remote menu, or MCP (`hdr_preference`) to steer RFC 8216bis HLS `VIDEO-RANGE` / `SUPPLEMENTAL-CODECS` variant selection.

### 6. 15 Audio Formats & Live Multi-Track PMT Switching

Ferrite detects, frames, and normalizes **15 broadcast, home-theater surround, object-based, and lossless audio formats** across MPEG-TS, Enhanced FLV, HLS, and RTP/UDP:

| Audio Format | MPEG-TS / Container Signaling | Bitstream Framing & Codec Config | Native OS Decode & Passthrough |
| :--- | :--- | :--- | :--- |
| **AAC-LC** | `0x0F` ADTS, FLV tag `10` / `mp4a` | 7/9-byte ADTS → raw frame + ISO 14496-3 `AudioSpecificConfig` | Hardware/OS `CoreAudio`, `MediaCodec`, GStreamer `aacparse`, `WASAPI` |
| **HE-AAC v1 (`SBR`)** | `0x0F` ADTS + SBR, `0x11` `LOAS/LATM`, FLV `mp4a` (`AOT 5`) | Explicit hierarchical 4–7B ASC (`kAudioFormatMPEG4AAC_HE`) | Native `CoreAudio` SBR, Android `KEY_AAC_SBR_MODE`, GStreamer |
| **HE-AAC v2 (`SBR + PS`)** | `0x0F` ADTS, DVB `0x11` **`LOAS/LATM` (`0x2B7`)** (`AOT 29`) | Unwraps `AudioMuxElement` + `StreamMuxConfig` → raw AU + explicit PS ASC (`aach`/`aacp`) | Native `CoreAudio` Parametric Stereo, Android `MediaCodec`, GStreamer |
| **Dolby Digital (`AC-3`)** | `0x81` ATSC, `0x06` DVB descriptor `0x6A`, FLV `ac-3` | `0x0B77` (`bsid ≤ 10`), `fscod`/`acmod`/`lfeon` + 3B `dac3` | `CoreAudio`, Android IEC 61937 HDMI (`ENCODING_AC3`) or `MediaCodec`, `ac3parse` |
| **Dolby Digital Plus (`E-AC-3`)** | `0x87` ATSC, `0x06` DVB descriptor `0x7A`, FLV `ec-3` | `0x0B77` (`bsid 11..16`) + dependent substream coalescing + `dec3` | `CoreAudio`, Android IEC 61937 (`ENCODING_E_AC3`) or `MediaCodec`, `ac3parse` |
| **Dolby Atmos (`E-AC-3 JOC`)** | `E-AC-3` `addbsi` Joint Object Coding (`ec3_extension_type_a`) & DVB Atmos flag | Synthesizes `dec3` with `flag_ec3_extension_type_a = 1` + `complexity_index_type_a` | Apple Spatial Audio / `CoreAudio` (`ec-3` JOC), Android HDMI `ENCODING_E_AC3_JOC` / Atmos `MediaCodec` |
| **Dolby AC-4** | `0x06` DVB registration `"AC-4"` / ext descriptor `0x15`, FLV `ac-4` | `0xAC40` / `0xAC41` syncword (strips trailing CRC-16) + `ac4_toc` sample rate + `dac4` | Apple `kAudioFormatAC4` (`ac-4`), Android HDMI `ENCODING_AC4` / `audio/ac4` `MediaCodec`, GStreamer |
| **DTS Digital Surround** | `0x82` / `0x8A`, DVB descriptor `0x7B`, reg `"DTS1"`–`"DTS3"` | `0x7FFE8001` (16b BE), `0xFE7F0180` (16b LE), `0x1FFFE800` / `0xFF1F00E8` (14b) | Android IEC 61937 HDMI (`ENCODING_DTS`) / `audio/vnd.dts`, GStreamer `dcaparse`, native fallback on Apple |
| **DTS-HD (Master / High-Res)** | `0x85` / `0x86`, DVB descriptor `0x7C`, reg `"DTSH"` | Coalesces `0x64582025` extension substream onto core DTS frame | Android IEC 61937 HDMI (`ENCODING_DTS_HD`) / `audio/vnd.dts.hd`, GStreamer `dcaparse` |
| **Dolby TrueHD** | `0x83` MLP/TrueHD (including Atmos over TrueHD) | Locks onto `0xF8726FBA` major sync (`48`/`96`/`192 kHz`, up to 8ch) | Android IEC 61937 HDMI (`ENCODING_DOLBY_TRUEHD` on API 30+), GStreamer `decodebin` |
| **FLAC** | `0x06` registration `"fLaC"`, Enhanced FLV `fLaC` | `0xFFF8` / `0xFFF9` UTF-8 frame number + CRC-8 validation + 42B `fLaC` `STREAMINFO` cookie | Native `CoreAudio` (`flac`), Android `MIMETYPE_AUDIO_FLAC`, GStreamer `flacparse` |
| **Opus** | `0x06` registration `"Opus"` + ext descriptor `0x80`, Enhanced FLV `Opus` | Unpacks MPEG-TS `0x3FF` control header + TOC duration + 19B RFC 7845 `OpusHead` (`csd-0..2`) | Native `CoreAudio` (`opus`), Android `MIMETYPE_AUDIO_OPUS`, GStreamer `audio/x-opus` |
| **LPCM** | `0x80` Blu-ray HDMV LPCM, `0x06` `"BSSD"`, FLV tag `0`/`3` | Converts 16/20/24-bit big-endian HDMV LPCM into zero-copy interleaved 16-bit LE PCM (`S16LE`) | Zero-copy `CoreAudio` `lpcm`, direct low-latency Android `AudioTrack` (`ENCODING_PCM_16BIT`), GStreamer `S16LE` |
| **MPEG-1/2 Layer II (`MP2`)** | `0x03` / `0x04` (European DVB-T/S/C broadcast standard) | Validated 11-bit syncword (`Layer == 2`), exact bitrate/padding frame slicer | Native `CoreAudio` (`.mp2`), Android `audio/mpeg-L2`, GStreamer `mpegaudioparse` |
| **MP3** | `0x03` / `0x04`, FLV tag `2` / `.mp3` | Validated 11-bit syncword (`Layer == 1`), MPEG-1 / MPEG-2 / MPEG-2.5 sample-per-frame sizing | Native `CoreAudio` (`.mp3`), Android `MIMETYPE_AUDIO_MPEG`, GStreamer `mpegaudioparse` |

- **Multi-Track MPEG-TS PMT Audio Discovery & Live Switching**:
  - Automatically discovers all audio PIDs and ISO 639-2 language descriptors (`ENG`, `JPN`, `ZHO`, `SPA`, `FRA`, `DEU`, etc.) in the PMT and lets users switch audio tracks live—without restarting the HTTP/UDP connection—from the player UI, TV remote menu, macOS/Windows menu bar, or MCP (`audio_track_index`).

### 7. Embedded Model Context Protocol (MCP) Server

Ferrite embeds a zero-dependency **Model Context Protocol** server inside `ferrite-core` supporting:
- **`2025-03-26` Streamable HTTP**: `POST` / `GET` / `DELETE` on `http://127.0.0.1:9876/mcp`
- **`2024-11-05` Legacy HTTP + SSE**: `GET /sse` + `POST /message`
- **Desktop `stdio` Proxy**: `--mcp-stdio` (`--mcp-port <port>`) on macOS, Windows, and Linux

#### Toggling MCP in the UI
- **macOS**: Menu bar **`MCP Server → Enable MCP Server`** (`⇧⌘M`) or Sidebar `Preferences → MCP Server (:9876)`
- **Windows**: Menu bar **`MCP Server → Enable MCP Server (:9876)`** (`Ctrl+Shift+M`) or Sidebar `MCP Server` toggle
- **Linux**: Sidebar **`○ MCP Server: OFF / ● MCP Server: ON (:9876 /mcp)`** toggle button
- **iOS / iPadOS**: Sidebar `Preferences → MCP Server (:9876)` (+ `Allow LAN MCP Access`)
- **Apple TV (`tvOS`) & Android / Android TV**: Quick-actions **`MCP Server`** / **`MCP`** dialog (with **LAN mode** to control living-room TVs over Wi-Fi/Ethernet)

#### Client Configuration

**Streamable HTTP (`2025-03-26`, Local or LAN TV):**
```json
{
  "mcpServers": {
    "ferrite": {
      "url": "http://127.0.0.1:9876/mcp"
    }
  }
}
```

**Desktop `stdio` Bridge (`--mcp-stdio`):**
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

#### Complete MCP Tools (19) & Resources (4)

| Category | Tool / Resource | Capabilities & Key Parameters |
| :--- | :--- | :--- |
| **Playback & Options** | `playback_get_status` | Live snapshot: `isPlaying`, `volume`, `isMuted`, `enginePreference`, `hdrPreference`, `activeEngine`, `hdrFormat`, `audioCodec`, `audioTrackIndex`, `currentChannelId`/`Name`, `bitrateMbps`, `resolution`, `multiViewEnabled`. |
| | `playback_play_channel` | Tune by `channel_id` or fuzzy FTS5 `query`, optional `route_index` and Multi-View `slot` (`0..3`). |
| | `playback_control` | `action`: `play`, `pause`, `toggle_play_pause`, `stop`, `next_channel`, `previous_channel`, `return_to_live`, `toggle_pip`. |
| | `playback_set_audio` | Set `volume` (`0.0..1.0`) and/or `muted` (`true`/`false`). |
| | `playback_set_options` | Configure `engine_preference` (`auto`/`rust`/`native_fallback`), `hdr_preference` (`auto`/`dolby_vision`/`hdr10`/`hlg`/`sdr`), `audio_track_index`, `route_index`, `multi_view_enabled`, `focused_slot`, `show_diagnostics_hud`, `show_epg`. |
| | `playback_play_catchup` | Replay an EPG programme by `channel_id` + `programme_start_ts` (auto-resolving catch-up URL) or explicit `catchup_url`. |
| **Sources & EPG** | `sources_list` | List all M3U, Xtream, and custom playlist sources (`id`, `name`, `kind`, `channelCount`, `epgUrl`, `maxConnections`). |
| | `sources_add_m3u` | Import a remote M3U/M3U8 `url`, raw `#EXTM3U` `raw_text`, or create an empty custom source (+ optional `epg_url`). |
| | `sources_add_xtream` | Authenticate and import an Xtream Codes account (`name`, `server_url`, `username`, `password`, `sync_epg`). |
| | `sources_update` | Rename a source, update its `source_url` / `epg_url`, or trigger `refresh: true` while preserving favorites/custom edits. |
| | `sources_remove` | Delete a playlist source and its associated channels by `playlist_id`. |
| | `epg_query_and_sync` | `mode`: `now_playing` (live titles across channels), `channel_schedule` (past catch-up & upcoming guide), `search` (FTS5 across EPG), or `sync` (fetch & index `.xml`/`.xml.gz`). |
| **Channels & Groups** | `channels_list_groups` | List channel categories and counts (optionally scoped to `playlist_id`). |
| | `channels_list` | Query channels by `playlist_id`, `group_name`, `favorites_only`, `include_hidden`, or FTS5 `search_query` with pagination. |
| | `channels_get_streams` | Inspect all primary & backup `StreamRoute`s (`url`, `label`, `userAgent`, `referer`) for `channel_id`. |
| | `channels_add` | Add a custom channel (`name`, `stream_url`, `group_name`, `logo_url`, `tvg_id`, `user_agent`, `referer`, `is_favorite`) to any existing or auto-created source. |
| | `channels_update` | Modify `name`, `group_name`, `stream_url`, `logo_url`, `tvg_id`, `favorite`, `hidden`, or `preferred_stream_index`. |
| | `channels_remove` | Permanently delete a channel by `channel_id`. |
| **Settings & Resources** | `settings_get` / `settings_update` | Read or persist `engine_preference`, `hdr_preference`, `preferred_audio_language`, `default_volume`, `target_latency_ms`, `auto_refresh_hours`, `hover_prewarm`, `show_diagnostics_hud`, `mcp_port`, `mcp_allow_lan`, plus arbitrary custom `key`/`value`. |
| | `ferrite://status` · `ferrite://sources` · `ferrite://channels/favorites` · `ferrite://settings` | Direct JSON MCP resources for zero-tool-call context inspection. |

### 8. Real-Time Diagnostics HUD & Controls

- **Live Telemetry Overlay**: Toggleable monospace HUD displaying active engine & hardware decoder (`RUST + SBDL/VT`, `RUST + METAL 1080i`, `RUST + HW MediaCodec`, `RUST + VAH265DEC`, `RUST + D3D11VA MFT`, or fallback reason), video codec, resolution/scan (`3840x2160p`), HDR badge (`Dolby Vision P8`, `HDR10 · 1000 nits`, `HDR10+`, `HLG · BT.2100`, `HDR Vivid`, `SL-HDR`), audio codec/kHz/channels (`Dolby Atmos (E-AC-3 JOC) · 48 kHz · 6ch`), PI clock rate (`1.00x`), buffer cushion (`ms`), live bitrate (`Mbps`), TS packet count, continuity-counter errors, and fast-zap first-keyframe latency (`ms`).
- **Keyboard & Remote Shortcuts**:
  - **Desktop (`macOS` / `Windows` / `Linux`)**: `Space` Play/Pause · `↑` / `↓` Instant Channel Zap · `⌘I` / `Ctrl+I` Toggle Diagnostics HUD · `⌘G` / `Ctrl+G` Toggle EPG Guide · `⇧⌘M` / `Ctrl+Shift+M` Toggle MCP Server · `F11` Fullscreen (Windows).
  - **Living-Room TV (`tvOS` & `Android TV`)**: D-pad `Up`/`Down` & `CH+`/`CH-` instant zapping while fullscreen · `0–9` direct numeric channel jump OSD (`CH 12`) · `Menu`/`Back`/`Center` translucent Live Guide overlay · `AV/HDR` remote dialog for HDR preference & audio track switching.

---

## Building, Testing & Native Packaging

### 1. Rust Workspace Tests, Strict C-ABI Smoke Test & JVM JNI Verification

```bash
# Run all unit & integration tests across ferrite-core, ferrite-media, ferrite-ffi, ferrite-linux, and ferrite-windows
cargo test --workspace

# Verify C-ABI header (ferrite.h) with Clang -Wall -Wextra -Werror
cargo build --release -p ferrite-ffi
clang -Wall -Wextra -Werror \
  -Iapps/apple/Sources/CFerrite/include \
  crates/ferrite-ffi/tests/c_abi_smoke.c \
  -Ltarget/release -lferrite_ffi -Wl,-rpath,"$PWD/target/release" \
  -o target/release/c_abi_smoke
./target/release/c_abi_smoke

# Verify Android/JVM DirectByteBuffer JNI bridge in OpenJDK 21
mkdir -p target/jni-test
javac -d target/jni-test crates/ferrite-ffi/tests/NativeBridge.java
java -ea -Djava.library.path="$PWD/target/release" -cp target/jni-test io.ngjames.ferrite.NativeBridge
```

### 2. Apple — macOS (`arm64`, `x86_64`, `Universal`), iOS/iPadOS & Apple TV (`tvOS`)

```bash
# Builds Ferrite-0.2.0-macos-{arm64,x86_64,universal}.dmg, FerriteFFI.xcframework,
# Ferrite-0.2.0-ios-arm64.ipa, and Ferrite-0.2.0-tvos-arm64.ipa into dist/
./scripts/build-apple.sh --xcframework --ipa --all-macos-dmgs
```

### 3. Android & Android TV (`arm64-v8a`, `armeabi-v7a`, `x86_64` & `Universal` APKs)

```bash
export ANDROID_NDK_HOME=/path/to/android-ndk
export SQLITE_AMALGAMATION_DIR=/path/to/sqlite-amalgamation
# Builds Ferrite-0.2.0-android-{arm64-v8a,armeabi-v7a,x86_64,universal}.apk into dist/
./scripts/build-android.sh
```

### 4. Windows 10 / 11 (`x86_64` & `ARM64` `Setup.exe` Installers + Portable `.zip`)

```powershell
# Builds Ferrite-0.2.0-windows-{x86_64,arm64}-setup.exe and portable .zip archives into dist\
pwsh ./scripts/build-windows.ps1 -AllArch
```

### 5. Linux Desktop (`x86_64` & `arm64` `.deb`, `.rpm`, `.AppImage` & `.tar.gz`)

```bash
# Builds ferrite_0.2.0_{amd64,arm64}.deb, .rpm, .AppImage, and .tar.gz into dist/
./scripts/build-linux.sh --package
```

---

## License

Source-available under the [**MIT + NO CLAUDE License (`MITNC-1.0`)**](LICENSE) (`SPDX-License-Identifier: LicenseRef-MITNC-1.0`).
