# Ferrite

[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)
[![Repository: ngjames/ferrite](https://img.shields.io/badge/GitHub-ngjames%2Fferrite-181717?logo=github)](https://github.com/ngjames/ferrite)
[![Latest Build: v0.3.0-pre.9](https://img.shields.io/badge/Latest%20Build-v0.3.0--pre.9-blue?logo=github)](https://github.com/ngjames/ferrite/releases/tag/v0.3.0-pre.9)

**Ferrite** is a fast, lightweight, 100% free & source-available **Universal Media & IPTV Player** (inspired by **Infuse** and **IINA** — zero Pro paywall, zero tracking, zero telemetry) powered by a **high-efficiency SIMD & pure-Rust crate-accelerated engine** (`memchr`, `bytes`, `crc32fast`, `rustc-hash`, `symphonia`, `serde_json`, `flate2`, `quick-xml`, `sha2`, `base64`) paired with native hardware- and software-accelerated UI clients across **macOS, iOS, iPadOS, Apple TV (tvOS), Android, Android TV, Windows, and Linux**.

For deep-dive system diagrams, crate boundaries, container/bitstream normalizers, subtitle & cast protocols, dual-stack Happy Eyeballs & SOCKS5 routing, SQLite FTS5 schema, IINA-style plugin architecture, and FFI/JNI memory layout, see **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)**. For per-build release notes and full commit history, see **[CHANGELOG.md](CHANGELOG.md)**.

---

## Downloads (Latest Build: `v0.3.0-pre.9`)

> **Latest Pre-release:** **[Ferrite `v0.3.0-pre.9`](https://github.com/ngjames/ferrite/releases/tag/v0.3.0-pre.9)** · [All Releases](https://github.com/ngjames/ferrite/releases) · [Changelog](CHANGELOG.md)

### Apple (macOS, iOS / iPadOS & Apple TV)

| Platform | Architecture / Target | Format | Direct Download (`v0.3.0-pre.9`) |
| :--- | :--- | :--- | :--- |
| **macOS 14+** | Apple Silicon (`arm64`) | `.dmg` | [Ferrite-0.3.0-macos-arm64.dmg](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-macos-arm64.dmg) |
| **macOS 14+** | Intel (`x86_64`) | `.dmg` | [Ferrite-0.3.0-macos-x86_64.dmg](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-macos-x86_64.dmg) |
| **macOS 14+** | Universal (`arm64` + `x86_64`) | `.dmg` | [Ferrite-0.3.0-macos-universal.dmg](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-macos-universal.dmg) |
| **iOS & iPadOS 17+** | `arm64` | `.ipa` | [Ferrite-0.3.0-ios-arm64.ipa](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-ios-arm64.ipa) |
| **Apple TV (`tvOS 17+`)** | `arm64` | `.ipa` | [Ferrite-0.3.0-tvos-arm64.ipa](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-tvos-arm64.ipa) |
| **Apple SDK (Developers)** | macOS / iOS / tvOS | `.xcframework.zip` | [Ferrite-0.3.0-FerriteFFI.xcframework.zip](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-FerriteFFI.xcframework.zip) |

### Windows (Windows 10 / 11)

| Platform | Architecture | Format | Direct Download (`v0.3.0-pre.9`) |
| :--- | :--- | :--- | :--- |
| **Windows 10 / 11** | `x86_64` | Installer (`Setup.exe`) | [Ferrite-0.3.0-windows-x86_64-setup.exe](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-windows-x86_64-setup.exe) |
| **Windows 10 / 11** | `x86_64` | Portable (`.zip`) | [Ferrite-0.3.0-windows-x86_64-portable.zip](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-windows-x86_64-portable.zip) |
| **Windows 10 / 11** | `ARM64` | Installer (`Setup.exe`) | [Ferrite-0.3.0-windows-arm64-setup.exe](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-windows-arm64-setup.exe) |
| **Windows 10 / 11** | `ARM64` | Portable (`.zip`) | [Ferrite-0.3.0-windows-arm64-portable.zip](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-windows-arm64-portable.zip) |

### Linux Desktop (Wayland & X11)

| Architecture | Debian / Ubuntu (`.deb`) | Fedora / RHEL (`.rpm`) | Universal (`.AppImage`) | Portable (`.tar.gz`) |
| :--- | :--- | :--- | :--- | :--- |
| **`x86_64` (`amd64`)** | [ferrite_0.3.0_amd64.deb](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/ferrite_0.3.0_amd64.deb) | [ferrite-0.3.0-1.x86_64.rpm](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/ferrite-0.3.0-1.x86_64.rpm) | [Ferrite-0.3.0-linux-x86_64.AppImage](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-linux-x86_64.AppImage) | [Ferrite-0.3.0-linux-x86_64.tar.gz](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-linux-x86_64.tar.gz) |
| **`arm64` (`aarch64`)** | [ferrite_0.3.0_arm64.deb](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/ferrite_0.3.0_arm64.deb) | [ferrite-0.3.0-1.aarch64.rpm](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/ferrite-0.3.0-1.aarch64.rpm) | [Ferrite-0.3.0-linux-aarch64.AppImage](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-linux-aarch64.AppImage) | [Ferrite-0.3.0-linux-arm64.tar.gz](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-linux-arm64.tar.gz) |

### Android & Android TV (`API 26–35`)

| Platform | ABI / Architecture | Format | Direct Download (`v0.3.0-pre.9`) |
| :--- | :--- | :--- | :--- |
| **Android / Android TV** | `arm64-v8a` (64-bit ARM — Recommended) | `.apk` | [Ferrite-0.3.0-android-arm64-v8a.apk](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-android-arm64-v8a.apk) |
| **Android / Android TV** | `armeabi-v7a` (32-bit ARM) | `.apk` | [Ferrite-0.3.0-android-armeabi-v7a.apk](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-android-armeabi-v7a.apk) |
| **Android / Android TV** | `x86_64` (Emulators / Chromebooks) | `.apk` | [Ferrite-0.3.0-android-x86_64.apk](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-android-x86_64.apk) |
| **Android / Android TV** | Universal (All ABIs) | `.apk` | [Ferrite-0.3.0-android-universal.apk](https://github.com/ngjames/ferrite/releases/download/v0.3.0-pre.9/Ferrite-0.3.0-android-universal.apk) |

---

## Table of Contents

1. [Downloads (Latest Build: `v0.3.0-pre.9`)](#downloads-latest-build-v030-pre9)
2. [Supported Platforms & Native Clients](#supported-platforms--native-clients)
3. [Feature Overview (Existing & v0.3 Universal Media Player)](#feature-overview-existing--added)
   - [IPTV Sources, Xtream Codes & Living-Room LAN Drop](#1-iptv-sources-xtream-codes--living-room-lan-drop)
   - [Streaming XMLTV EPG, 2D TV Guide & 6-Mode Catch-up Replay](#2-streaming-xmltv-epg--6-mode-catch-up-replay)
   - [SQLite WAL + Dual FTS5 Instant Search & Catalog](#3-sqlite-wal--dual-fts5-instant-search--catalog)
   - [Hybrid Hardware / Software Media Engine, Optional `libmpv`, Off-Screen Play & Multi-View](#4-hybrid-hardware--software-media-engine-off-screen-play-fast-zap--multi-view)
   - [33 Default Video Formats (+ Opt-in VVC), 5 Default HDR Formats (+ Opt-in SL-HDR / HDR Vivid) & Upscaling](#5-video-codecs-hdr-formats--patent-clean-defaults)
   - [17 Software/OS-Decoded Audio Formats, 5.1/7.1 Bed Decode & IEC 61937 HDMI Bitstream Passthrough](#6-audio-formats-5171-bed-decode--iec-61937-hdmi-bitstream-passthrough)
   - [15 Subtitle Formats & One-Tap OpenSubtitles](#7-broadcast--streaming-subtitle-options)
   - [AirPlay 2, DLNA / UPnP & Google Cast Support](#8-airplay-2-dlna--upnp--google-cast-support)
   - [Dual-Stack IPv4/IPv6 Network Stack, Smart Routing & Proxy Support](#9-dual-stack-ipv4ipv6-network-stack-smart-routing--proxy-support)
   - [Embedded 30-Tool Model Context Protocol (MCP) Server](#10-embedded-model-context-protocol-mcp-server)
   - [Universal Media Player, Cloud VFS, Metadata, IntroDB, Trakt & IINA-Style Plugins (v0.3)](#12-universal-media-player-cloud-vfs-settings-tab--iina-style-plugins-v03)
   - [Codec Licensing, Patent Build Flags, HDMI Passthrough & FFmpeg Fallback](#13-codec-licensing-patent-build-flags-hdmi-passthrough--ffmpeg-fallback)
   - [Compact Playback Statistics, Dedicated Video Tab & Explicit Full Screen Controls](#11-compact-playback-statistics-dedicated-video-tab--explicit-full-screen-controls)
4. [Building, Testing & Native Packaging](#building-testing--native-packaging)
5. [License](#license)

---

## Supported Platforms & Native Clients

| Platform | Architectures | Client Directory | Native UI Stack | Primary Hardware / Software Media Pipeline | Automatic Circuit-Breaker Fallback |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **macOS 14+** | `arm64`, `x86_64`, `Universal` (`.dmg`) | [`apps/apple`](apps/apple) | SwiftUI **Liquid Glass** (`Library`, `Live TV`, dedicated `Video`, `TV Guide`, `Shares`, `Plugins`, clamped `Preferences`/`⌘,`, resizable sidebar, `960×600` min size) | `ferrite-media` → `AVSampleBufferDisplayLayer` (EDR/HDR/DV P5 & P8) + HW/SW `VideoToolbox` + Metal `1080i` & CAS/Lanczos-3 + optional `libmpv` (`FFmpeg` / `audio-spdif`) | Apple `AVPlayer` (honors proxy/IP-stack guard) |
| **iOS & iPadOS 17+** | `arm64` (`.ipa` + `.xcframework`) | [`apps/apple`](apps/apple) | SwiftUI (iPad split tabs; iPhone bottom tab bar + swipe-to-zap + PiP + dedicated Preferences + `.fileExporter`/`.fileImporter` Backup/Restore) | `ferrite-media` → `AVSampleBufferDisplayLayer` (EDR/HDR/DV P5 & P8) + HW/SW `VideoToolbox` + Metal `1080i` & Upscaling + `AVAudioSession` (AC-4 SW cut) | Apple `AVPlayerViewController` (honors proxy/IP-stack guard) |
| **Apple TV (`tvOS 17+`)** | `arm64` (`.ipa` + `.xcframework`) | [`apps/apple`](apps/apple) | 10-Foot Siri Remote Focus UI + dedicated Preferences sheet + 2×2 Multi-View + AirPlay 2 + opt-in Send-to-TV Web Portal (`:8765`) | `ferrite-media` → `AVSampleBufferDisplayLayer` + HW/SW `VideoToolbox` + Metal `1080i` + `CoreAudio` 5.1/7.1 Bed Surround | Apple `AVPlayerViewController` (honors proxy/IP-stack guard) |
| **Android & Android TV** (`API 26–35`) | `arm64-v8a`, `armeabi-v7a`, `x86_64`, `Universal` (`.apk`) | [`apps/android`](apps/android) | Kotlin **Material Design 3 Expressive** 7-tab Phone/Tablet & Android TV (`Live TV`, dedicated `Video`, `Library` w/ Delete & M3U8 filters, `TV Guide`, `Shares`, `Plugins`, clamped `Settings`) | Zero-GC `DirectByteBuffer` JNI → HW/SW `MediaCodec` (`Surface`, DV P5/P8) + `E-AC-3` Bed / HDMI `AudioTrack` `IEC 61937` Passthrough | `androidx.media3.exoplayer` (`ExoPlayer`, honors proxy/IP-stack guard) |
| **Windows 10 / 11** | `x86_64`, `ARM64` (`Setup.exe` + `.zip`) | [`apps/windows`](apps/windows) | **WinUI 3 / Fluent 2** desktop UI (DWM Mica, rounded cards, `960×600` min size, resizable splitters, dedicated `Video` tab w/ scrubber & M3U8 resolution cap, clamped `Preferences`) | `ferrite-media` stream inspection and optional `libmpv` playback | Windows Media Foundation (`IMFMediaEngine`) for supported sources |
| **Linux Desktop** (`Wayland` & `X11`) | `x86_64`, `arm64` (`.deb`, `.rpm`, `.AppImage`, `.tar.gz`) | [`apps/linux`](apps/linux) | 100% Rust Runtime-Bound **GTK 4 Adwaita** (`960×600` min size, resizable `GtkPaned` splitters, dedicated `Video` tab w/ `GtkScale` scrubber, clamped `Preferences`, compact wrapping `Statistics`) | `ferrite-media` + `libcurl` → GStreamer `appsrc` + VA-API/NVDEC/V4L2 HW or `gst-libav`/`dav1ddec` SW + `audio/x-iec958` + auto `libmpv.so` | GStreamer `playbin3` / `playbin` (honors proxy/header/IP-stack guard) |

---

## Feature Overview (Existing & Added)

### 1. IPTV Sources, Xtream Codes & Living-Room LAN Drop

- **Extended M3U / M3U8 & `#genre#` TXT Playlists**:
  - Streaming line parser handling quoted commas in `#EXTINF`, `tvg-id`, `tvg-name`, `tvg-logo`, `group-title`, `url-tvg` / `x-tvg-url` header EPG auto-discovery, and classic `Category,#genre#` playlists.
  - **Multi-Route Deduplication & `$Label` Merging**: Automatically merges duplicate channel entries and `http://...$HD Backup` suffixes into ordered primary/backup `StreamRoute`s per channel for latency-probed smart routing and automatic route failover.
  - **Per-Stream HTTP Headers**: Extracts `#EXTVLCOPT:http-user-agent=...`, `#EXTVLCOPT:http-referrer=...`, `#KODIPROP`, and Kodi pipe-delimited `|User-Agent=...&Referer=...` options and applies them across both the Rust transport and native fallback players.
- **Xtream Codes Account Importer**:
  - Authenticates against `player_api.php`, extracts account `max_connections` (used to guard hover pre-warming on single-connection panels), imports live categories, registers **dual live routes** (low-latency `.ts` primary + `.m3u8` HLS backup), configures `tv_archive` / `tv_archive_duration` catch-up rules, and links `xmltv.php` guide feeds.
- **Local File, Clipboard & Living-Room LAN Web Drop (`:8765`)**:
  - **Per-Session Opt-In Across All Platforms**: **Send to TV (`:8765`)** is OFF by default and never auto-starts on app launch or backup restore on any OS. Enable **Preferences → Send to TV Server** manually per session only on a trusted LAN, and turn it off when finished. The HTTP portal enforces same-origin CSRF checks, filename path-traversal sanitization, and body size caps.
  - Native file pickers on macOS/iOS (`fileImporter`), Android Storage Access Framework (SAF), and Windows (`Ctrl+O` Clipboard M3U/URL/`xtream://user:pass@host:port`/`socks5://...`/`cast://...` quick import).
  - **Zero-Typing TV Onboarding**: Apple TV (`tvOS`) and Android TV include an opt-in embedded HTTP portal (`http://<tv-lan-ip>:8765`) so users can paste M3U URLs, upload playlists, or enter Xtream credentials from any phone or laptop on the same Wi-Fi.

### 2. Streaming XMLTV EPG & 6-Mode Catch-up Replay

- **Chunked `.xml` & `.xml.gz` Streaming Engine**:
  - Streams raw and gzipped XMLTV guides through **`flate2`** and **`quick-xml`** in 64 KiB chunks, with a 128 MiB limit on decompressed input. Invalid UTF-8 is replaced with U+FFFD.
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
  - Supports `${utc}`, `${start}`, `${end}`, `${lutc}`/`${now}`, `${duration}`, `${duration_min}`, `${offset}`, `${Y}`/`${m}`/`${d}`/`${H}`/`${M}`/`${S}`, and `${(b)...}`/`${(e)...}` placeholders.

### 3. SQLite WAL + Dual FTS5 Instant Search & Catalog

- **Sub-5 ms Full-Text Search**: Dual SQLite WAL + `FTS5` virtual tables index 50,000+ channels/groups (`channels_fts`) and millions of EPG programmes (`epg_programmes_fts`) for instant prefix search.
- **State-Preserving Playlist Refresh**: Re-syncing an M3U or Xtream source updates stream URLs and adds new channels while preserving user **Favorites (`★`)**, **Hidden channels**, **Custom user-added channels**, and **Preferred stream route indices**.
- **Native System SQLite Linking**: Links system `libsqlite3` on Apple & Linux, compiled SQLite Amalgamation with `SQLITE_ENABLE_FTS5` on Android NDK, and Windows 10/11's built-in system `winsqlite3.dll`.

### 4. Hybrid Hardware / Software Media Engine, Off-Screen Play, Fast-Zap & Multi-View

- **Hardware / Software Video Decoding Switch (`decodeMode`: `auto`, `hardware`, `software`)**:
  - Explicitly toggle between silicon-vendor **Hardware Decoding**, **Software CPU Decoding** (useful for non-standard broadcast profiles, Hi10P streams, or driver workarounds), and **Auto (Hardware → Software Fallback)** across all 6 OSes:
    - **macOS / iOS / tvOS**: Hardware `AVSampleBufferDisplayLayer` & `kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder = true` vs Software `VTDecompressionSession` (`enableHardwareDecode = false` + progressive Metal shader passthrough).
    - **Android & Android TV**: Silicon-vendor `isHardwareAccelerated` `MediaCodec` (`RUST + HW MEDIACODEC`) vs `c2.android.*` / `OMX.google.*` software `MediaCodec` (`RUST + SW MEDIACODEC`).
    - **Linux**: `VA-API` / `NVDEC` / `V4L2` (`vah264dec`, `vah265dec`, `vaav1dec`, `nvh265dec`, `v4l2sl*`) vs `avdec_h264` / `avdec_h265` / `dav1ddec` software decoders.
    - **Windows** uses Media Foundation (`IMFMediaEngine`) and optional `libmpv`. The Rust diagnostics can identify stream formats and available decoders before playback starts. To check output, play a short clip with sound, confirm that the picture moves and the audio matches, then pause and resume.
- **Off-Screen Background Audio Playback (`backgroundPlayOffscreen`)**:
  - Toggleable option allowing continuous live audio playback when the app is minimized, hidden, unmapped, or the device screen is locked—while **suspending GPU video decoding/rendering (`[AUDIO]` mode)** to save battery and GPU cycles (and automatically re-locking on the next IDR/CRA keyframe when brought back on-screen), or automatically pausing off-screen when disabled.
- **Byte-Level Stream Prober & Broadcast Transports**:
  - Locks onto `188` / `192` (`M2TS`) / `204` (DVB Reed-Solomon)-byte MPEG-TS strides—**even behind fake PNG/JPEG/GIF CDN headers**—plus Enhanced `FLV\x01` HTTP-FLV, IPv4/IPv6 `udp://` / `rtp://` multicast & SSM (with 16-bit wrap-safe RFC 3550 RTP reordering), and RFC 8216bis Live/VOD HLS.
  - **26.5-hour 33-bit `90 kHz` PTS/DTS rollover unwrapping** and sub-300 ms Fast-Zap open-GOP keyframe recovery (dropping leading HEVC `RASL` frames).
- **PI Live-Edge Clock Controller, `1080i` GPU Deinterlacing, 4-Stream Multi-View & PiP**:
  - Proportional-integral (PI) playback rate loop (`0.94×` → `1.00×` → `1.03×`), zero-copy Metal / `D3D11VideoProcessor` / `VA-API` `1080i` deinterlacing, **2×2 4-Stream Simultaneous Multi-View Grid**, and native **Picture-in-Picture (PiP)**.

### 5. Video Codecs, HDR Formats & Patent-Clean Defaults

Ferrite parses bitstream VUI, AV1 `color_config`, MPEG-TS PMT descriptors, SEI messages, and AV1 Metadata OBUs in pure Rust and wires colorimetry + static/dynamic HDR metadata directly into each OS's display compositor. Active-patent `H.266 / VVC` and `HDR Vivid` / `SL-HDR` are **disabled in default pre-compiled releases** (`--features vvc` / `--features patent-hdr` to opt in).

| HDR / Video Format | Default Build | Bitstream & Container Signaling Parsed | Native OS Presentation |
| :--- | :--- | :--- | :--- |
| **Dolby Vision (Single-Layer P5 & P8)** | **Enabled** | MPEG-TS PMT `0xB0` (`DOVI` profile/BL/RPU), HEVC `UNSPEC62` RPU preservation (**dual-layer Profile 7 FEL `UNSPEC63` is stripped** and gracefully falls back to 10-bit `HDR10`), Enhanced FLV & HLS `dvh1`/`dvhe`/`dav1` | **Apple**: `AVSampleBufferDisplayLayer` EDR + `dvh1`/`dvhe`<br>**Android / TV**: `video/dolby-vision` `MediaCodec` (with HDR10 base fallback)<br>**Desktop**: `libmpv` (`libdovi` + `libplacebo`) |
| **HDR10+** | **Enabled** | `SMPTE ST 2094-40` Dynamic Metadata via Prefix SEI `4` & AV1 `OBU_METADATA_ITUT_T35` (`0xB5 / 0x003C / 0x0001`) | **Android / TV**: `COLOR_TRANSFER_ST2084` + dynamic SEI/OBU passthrough<br>**Apple**: EDR PQ + ST 2086 static base |
| **HDR10** | **Enabled** | `SMPTE ST 2084 (PQ)` (`transfer=16`) + `BT.2020` (`primaries=9`), SEI `137` / `OBU_METADATA_HDR_MDCV` (24B `SMPTE ST 2086`), SEI `144` / `OBU_METADATA_HDR_CLL` (`MaxCLL`/`MaxFALL`) | **Apple**: `ITU_R_2020` + `SMPTE_ST_2084_PQ` + 24B MDCV + 4B CLL + `.rgba16Float` Metal EDR<br>**Android**: 25B `CTA-861.3` `KEY_HDR_STATIC_INFO`<br>**Linux / Win**: 10-bit `VA-API` / `D3D11VA` |
| **HLG (Hybrid Log-Gamma)** | **Enabled** | `ARIB STD-B67` (`transfer=18`) in VUI / AV1 `color_config` **plus** DVB UHD mid-stream Prefix SEI `147` (`alternative_transfer_characteristics = 18`) | **Apple**: `ITU_R_2100_HLG` + `.itur_2100_HLG` Metal EDR<br>**Android**: `COLOR_STANDARD_BT2020` + `COLOR_TRANSFER_HLG` |
| **SDR** | **Enabled** | `ITU-R BT.709` (`primaries=1`, `transfer=1`, `matrix=1`) & `Display P3` (`primaries=12`) | Color-accurate `ITU_R_709_2` / `P3_D65` display planes |
| **HDR Vivid** (`CUVA 005`) | Opt-in (`patent-hdr`) | UWA Dynamic Metadata via ITU-T T.35 (`0x26 / 0x0004 / 0x0005`); falls back to open `HDR10` / `HLG` base transfer in default builds | PQ/HLG transfer surface + dynamic metadata badge when enabled |
| **SL-HDR (`SL-HDR1` / `SL-HDR2`)** | Opt-in (`patent-hdr`) | `ETSI TS 103 433` via ITU-T T.35 (`0xB5` / `0xFF` provider `0x003A`); falls back to `SDR` / `HDR10` base in default builds | Transfer surface + SEI preservation when enabled |

- **Configurable HDR Output & HLS Variant Preference**: Switch between `Auto HDR`, `Prefer Dolby Vision`, `Prefer HDR10 / PQ`, `Prefer Broadcast HLG`, and `Force SDR` (`hdrPreference`).

### 6. Audio Formats, 5.1/7.1 Bed Decode & IEC 61937 HDMI Bitstream Passthrough

Ferrite supports **17 software/OS-decoded audio format families** (plus live ISO 639-2 multi-track PMT switching via `audio_track_index`) alongside **pure-Rust `IEC 61937` HDMI/eARC bitstream passthrough**:

- **Broadcast, Streaming & Lossless (Local Software/OS Decode)**: `AAC-LC`, `HE-AAC v1 (SBR)`, `HE-AAC v2 (SBR + PS, ADTS & DVB 0x11 LOAS/LATM)`, `MPEG-1/2 Layer II (MP2)`, `MP3`, `Opus` (`0x3FF` TS control header + RFC 7845 `OpusHead`), `Ogg/Vorbis`, `FLAC` (`16`/`24`-bit + CRC-8 + 42B `STREAMINFO`), `ALAC`, `TTA`, `LPCM` / `24-bit PCM` / `WAV` / `AIFF`, and `WMA`.
- **Surround 5.1 / 7.1 Bed Decode (Local) + Passthrough (HDMI/eARC)**: `Dolby Digital (AC-3)`, `Dolby Digital Plus (E-AC-3 5.1/7.1 bed)`, `DTS Digital Surround`, `DTS-HD MA (Core 7.1 bed)`, and `Dolby TrueHD (Core 7.1 bed, 0xF8726FBA)`.
- **Cut from Software Decoding (`IEC 61937` HDMI/eARC Bitstream Passthrough Only)**:
  - **`Dolby AC-4` (`0xAC40`/`0xAC41`)**: Software decoding is completely removed across Rust, Apple `AudioToolbox`, Android `MediaCodec`, and Linux GStreamer `decodebin`. Raw syncframes are wrapped in pure-Rust `IEC 61937` bursts (`Pa=0xF872, Pb=0x4E1F`, `pack_iec61937_burst`) for direct HDMI/eARC passthrough to licensed external AVRs/soundbars.
  - **3D Spatial Object Layers (`Dolby Atmos JOC` & `DTS:X`)**: Software 3D height/object rendering is cut (`dec3` JOC extension is stripped for local decode; Android disables `MIMETYPE_AUDIO_EAC3_JOC` in favor of `MIMETYPE_AUDIO_EAC3` 5.1/7.1 bed). Setting `audioOutputMode = "passthrough"` forwards untouched Atmos/DTS:X bitstreams over HDMI `IEC 61937`.

### 7. Broadcast & Streaming Subtitle Options

- **Multi-Format Subtitle Parsers & Decoders (`ferrite-media/src/subtitles.rs`)**:
  - **CEA-608 (`ATSC A/53 GA94`) Closed Captions**: Extracted directly from H.264/HEVC ITU-T T.35 Prefix SEI and AV1 Metadata OBUs (supports Pop-On & Roll-Up CC1 buffers, PAC row/indent addressing, special North American characters, and erase-display commands).
  - **EBU / DVB Teletext Subtitles (`ETS 300 706`)**: Decodes MPEG-TS PES `0x06` Teletext subtitle pages (such as **Page 888** and PMT descriptor `0x56` pages) using Hamming `8/4` and odd-parity decoding.
  - **DVB Subtitles (`ETSI EN 300 743`)**: Automatic PMT descriptor `0x59` language & hearing-impaired track discovery.
  - **WebVTT (`WEBVTT`) & HLS `#EXT-X-MEDIA:TYPE=SUBTITLES`**: Parses standalone and segmented HLS WebVTT renditions—including **`X-TIMESTAMP-MAP=MPEGTS:<ticks>,LOCAL:<clock>`** synchronization to the `90 kHz` MPEG-TS video timeline—plus tag/cue-setting normalization.
  - **SubRip (`.srt`)**: Multi-line `.srt` parser with HTML and ASS/SSA `{ \an8 }` override tag stripping.
- **User Subtitle Controls & Full Appearance Customization Across All Platforms & MCP**:
  - Enable/disable captions (`subtitlesEnabled`), switch live embedded or external subtitle tracks (`subtitle_track_index`) with timestamp-synced cue playback, fine-tune lip-sync (`subtitleDelayMs`, `±250 ms` steps), and adjust preferred ISO 639-2 language (`preferredSubtitleLanguage`).
  - Customize **text color** (`subtitleColor`, hex/presets), **style** (`subtitleStyle`: `boxed`, `outline`, `shadow`, `cinema`), **font family** (`subtitleFontFamily`: `system`, `sans`, `serif`, `mono`), **bold weight** (`subtitleBold`), **font size / scale** (`subtitleScale`: `60%`–`220%`), **background opacity** (`subtitleBgOpacity`), and **vertical position** (`subtitlePosition`: `bottom`, `middle`, `top`) — applied live to native SwiftUI/`AVTextStyleRule`, Android overlays, Windows GDI/`libmpv`, and Linux GTK 4 CSS/`libmpv`.

### 8. AirPlay 2, DLNA / UPnP & Google Cast Support

- **Native Apple AirPlay 2 (`macOS`, `iOS/iPadOS`, `tvOS`)**:
  - Integrates `AVRoutePickerView` (`prioritizesVideoDevices = true`) in the player toolbar and enables wireless external HDR/Dolby Vision route handoff (`allowsExternalPlayback = true`).
- **Cross-Platform DLNA / UPnP `AVTransport:1` & `RenderingControl:1` (`ferrite-core/src/cast.rs`)**:
  - Dual-stack IPv4 (`239.255.255.250:1900`) and IPv6 (`[ff02::c]:1900`) SSDP `M-SEARCH` discovery, UPnP XML description parsing, `DIDL-Lite` live-broadcast metadata generation, and SOAP `SetAVTransportURI`, `Play`, `Pause`, `Stop`, `SetVolume`, and `SetMute` remote control.
- **Cross-Platform AirPlay & Google Cast Discovery + Receiver Launch**:
  - Native mDNS (`224.0.0.251:5353` / `[ff02::fb]:5353`) DNS-SD discovery for **`_googlecast._tcp.local.`** (extracting `fn=` friendly name, `md=` model, and `id=` TXT records) and **`_airplay._tcp.local.`**, paired with SSDP DIAL (`urn:dial-multiscreen-org:service:dial:1`) `/apps/ChromeCast` launch, AirPlay HTTP `/play` · `/rate` · `/stop` session control, and manual receiver registration (`host:port`, `[ipv6]:port`, or UPnP XML URL) for cross-VLAN setups.

### 9. Dual-Stack IPv4/IPv6 Network Stack, Smart Routing & Proxy Support

- **Configurable IPv4 / IPv6 Network Stack (`ipStackMode`)**:
  - **`auto` (RFC 8305 Happy Eyeballs)**: Resolves both IPv6 (`AAAA`) and IPv4 (`A`) records, gives IPv6 a `180 ms` head start, and races IPv4 in parallel—returning whichever socket connects fastest.
  - **`prefer_ipv6`** / **`prefer_ipv4`**: Ordered dual-stack preference with automatic cross-family fallback.
  - **`ipv4_only`** / **`ipv6_only`**: Strict `AF_INET` or `AF_INET6` enforcement across HTTP(S), SOCKS5, and multicast/SSM `udp://` / `rtp://` sockets.
- **HTTP, HTTPS, SOCKS5 & SOCKS5h Proxy Support (`proxyMode`, `proxyUrl`, `noProxy`)**:
  - Full **RFC 1928 / RFC 1929 Username/Password `socks5://` and `socks5h://` (remote proxy-side DNS resolution preventing DNS leaks)** plus **`http://` / `https://` `CONNECT` & Basic-Auth proxies**.
  - Automatic RFC 1918 private LAN, loopback (`127.0.0.1`, `::1`), link-local (`169.254.0.0/16`, `fe80::/10`), multicast, and custom `noProxy` domain suffix bypass (`.local`, `.lan`).
- **Smart Multi-Route Probing & Split-Proxy Geo-Unblock (`smartRoutingEnabled`, `proxyMode: "smart"`)**:
  - **`SmartRouter`**: Probes candidate primary/backup channel routes in parallel, maintains EWMA latency and consecutive-failure scores per URL and CDN host (`FxHashMap`), and automatically fails over mid-session if an upstream line drops.
  - **Smart Split-Proxy (`proxyMode: "smart"`)**: Streams reachable CDNs directly at full line speed while automatically routing timed-out or geo-blocked (`HTTP 401 / 403 / 451`) hosts through the configured proxy.

### 10. Embedded Model Context Protocol (MCP) Server

Ferrite embeds a **`serde_json`-backed Model Context Protocol** server inside `ferrite-core` supporting:
- **`2025-03-26` Streamable HTTP**: `POST` / `GET` / `DELETE` on `http://127.0.0.1:9876/mcp`
- **`2024-11-05` Legacy HTTP + SSE**: `GET /sse` + `POST /messages`
- **Desktop `stdio` Proxy**: `--mcp-stdio` (`--mcp-port <port>`) on macOS, Windows, and Linux
- **Opt-In Bearer Token Auth & Hardening**:
  - Toggle **Preferences → MCP Server → Require Bearer Auth Token** (or enable **Allow LAN Connections**, which automatically enforces Bearer token authentication).
  - Constant-time `Authorization: Bearer <token>` validation (`401 Unauthorized` + `WWW-Authenticate: Bearer`), token rotation from Preferences, DNS-rebinding `Host` header validation on loopback, and strict loopback-only `Origin` checking (no wildcard `Access-Control-Allow-Origin: *`).
  - For `--mcp-stdio` clients when Bearer auth is enabled, pass the token via the `FERRITE_MCP_TOKEN` environment variable.

#### Client Configuration

**Streamable HTTP (`2025-03-26`, Local or LAN TV):**
```json
{
  "mcpServers": {
    "ferrite": {
      "url": "http://127.0.0.1:9876/mcp",
      "headers": {
        "Authorization": "Bearer <optional-token-from-preferences>"
      }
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
      "args": ["--mcp-stdio"],
      "env": {
        "FERRITE_MCP_TOKEN": "<optional-token-from-preferences>"
      }
    }
  }
}
```
*(Use `ferrite --mcp-stdio` on Linux or `Ferrite.exe --mcp-stdio` on Windows.)*

#### Complete MCP Tools (30) & Resources (4)

| Category | Tool / Resource | Capabilities & Key Parameters |
| :--- | :--- | :--- |
| **Playback & Options** | `playback_status` | Live snapshot: `isPlaying`, `volume`, `isMuted`, `enginePreference`, `hdrPreference`, `activeEngine`, `hdrFormat`, `audioCodec`, `audioTrackIndex`, `currentChannelId`/`Name`, `activeRouteIndex`, `bitrateMbps`, `resolution`, `multiViewEnabled`. |
| | `playback_play_channel` | Tune by `channel_id` or fuzzy FTS5 `channel_name`, optional `route_index` and Multi-View `slot` (`0..3`). |
| | `playback_control` | `action`: `play`, `pause`, `toggle_play_pause`, `stop`, `next_channel`, `previous_channel`, `return_to_live`, `toggle_pip`. |
| | `playback_set_audio` | Set `volume` (`0.0..1.0`) and/or `muted` (`true`/`false`). |
| | `playback_set_options` | Configure `engine_preference`, `decode_mode` (`auto`/`hardware`/`software`), `hdr_preference`, `audio_track_index`, `subtitles_enabled`, `subtitle_track_index` (`-1`=off), `subtitle_delay_ms`, `subtitle_scale`, `background_play_offscreen`, `route_index`, `multi_view_enabled`, `focused_slot`, `show_diagnostics_hud`, `show_epg`. |
| | `playback_play_catchup` | Replay an archived EPG programme by `channel_id` + `programme_id` or `[start_ts, stop_ts]`. |
| **AirPlay / DLNA / Cast** | `cast_discover_and_list` | Discover DLNA/UPnP MediaRenderers, AirPlay receivers, and Google Cast devices on the IPv4/IPv6 LAN, or register a manual cast endpoint (`add_manual_name`, `add_manual_protocol`, `add_manual_endpoint`). |
| | `cast_control` | Start casting (`action: "cast"`, `device_id`, optional `channel_id`/`stream_url`) or control active remote playback (`play`, `pause`, `stop`, `set_volume`, `mute`, `unmute`, `status`). |
| **Sources & EPG** | `sources_list` | List all M3U, Xtream, and custom playlist sources (`id`, `name`, `sourceKind`, `channelCount`, `epgUrl`, `maxConnections`). |
| | `sources_add_m3u` | Import a remote M3U/M3U8 `url`, inline `#EXTM3U` `raw_text`, or create an empty custom source (+ optional `epg_url`). |
| | `sources_add_xtream` | Authenticate and import an Xtream Codes account (`name`, `server_url`, `username`, `password`). |
| | `sources_update` | Rename a source, update its `source_url` / `epg_url` / `max_connections`, or trigger `refresh: true` while preserving favorites/custom edits. |
| | `sources_remove` | Delete a playlist source and its associated channels by `playlist_id`. |
| | `epg_query_and_sync` | `mode`: `now_playing`, `schedule`, `search` (FTS5 across EPG), or `sync` (fetch & index `.xml`/`.xml.gz`). |
| **Channels & Groups** | `channels_list` | Query channels via FTS5 `query`, `playlist_id`, `group_name`, `favorites_only`, `include_hidden`, or `groups_only: true`. |
| | `channels_get_details` | Inspect full channel metadata and all primary & backup `StreamRoute`s (`url`, `label`, `userAgent`, `referer`) for `channel_id`. |
| | `channels_add` | Add a custom channel (`name`, `stream_url`, `group_name`, `logo_url`, `tvg_id`, `user_agent`, `referer`) to any existing or auto-created source. |
| | `channels_update` | Modify `name`, `group_name`, `stream_url`, `logo_url`, `tvg_id`, `is_favorite`, `is_hidden`, or `preferred_stream_idx`. |
| | `channels_remove` | Permanently delete a channel by `channel_id`. |
| **Settings & Resources** | `settings_get` / `settings_update` | Read or persist `enginePreference`, `decodeMode`, `hdrPreference`, `preferredAudioLanguage`, `backgroundPlayOffscreen`, `subtitlesEnabled`, `preferredSubtitleLanguage`, `subtitleDelayMs`, `subtitleScale`, `subtitleBgOpacity`, `subtitleColor`, `subtitleStyle`, `subtitleFontFamily`, `subtitleBold`, `subtitlePosition`, `ipStackMode`, `smartRoutingEnabled`, `proxyMode`, `proxyUrl`, `noProxy`, `defaultVolume`, `liveSnapshotsEnabled`, `showDiagnosticsHud`, `targetBufferMs`, `customUserAgent`, `mcpPort`, `mcpAllowLan`, `mcpAuthEnabled`, `mcpEnabled`. |
| | `library_list_shares` · `library_scan_share` · `library_list_items` · `collections_list` · `epg_tv_guide_grid` · `backup_export` · `send_to_tv_discover` · `plugins_list` · `plugins_toggle` | **v0.3 Universal Media MCP Tools** (30 tools total): inspect/scan NAS/cloud/media-server shares, query library items & collections, fetch the 2D TV Guide grid, export `.ferritebackup.json`, discover LAN Send-to-TV peers, and list/toggle IINA-style plugins. |
| | `ferrite://status` · `ferrite://sources` · `ferrite://channels/favorites` · `ferrite://settings` | Direct JSON MCP resources for zero-tool-call context inspection. |

### 12. Universal Media Player, Cloud VFS, Dedicated Preferences Menu & IINA-Style Plugins (v0.3)

Everything is **100% free & source-available** under `MITNC-1.0` (non-commercial) — no Pro subscription, no ads, no tracking, and zero telemetry.

- **Play Everything (`crates/ferrite-media/src/containers.rs` & `mpv_backend.rs`)**:
  - **33 Default Video Formats (+ Opt-in `H.266 / VVC`)**: `3GP`, `ASF`, `AV1`, `AVI`, `BDMV`, `DivX`, `DVDMEDIA`, `DVR-MS`, `FLV`, `H.264 (AVC)`, `H.265 (HEVC)`, `ISO/IMG`, `M4V`, `MKV`, `MOV`, `MP4`, `MPEG-1/2`, `MTS/M2TS`, `MXF`, `OGM`, `OGV`, `RMVB`, `STRM`, `STRMLNK`, `TS`, `VC-1`, `VIDEO_TS`, `VOB`, `VP8`, `VP9`, `WebM`, `WMV`, `WTV` (`H.266 / VVC` is gated behind compile-time `--features vvc` / `--enable-vvc` / `-EnableVvc`, OFF in default pre-compiled releases).
  - **17 Software/OS-Decoded Audio Formats + `IEC 61937` Bitstream Passthrough**: `AAC`, `HE-AAC v1/v2`, `AIFF`, `ALAC`, `Dolby Digital (AC-3)`, `Dolby Digital Plus (E-AC-3 5.1/7.1 Bed / Atmos Passthrough)`, `Dolby TrueHD (Core 7.1 / Passthrough)`, `DTS`, `DTS-HD MA (Core 7.1 / Passthrough)`, `FLAC`, `MP2`, `MP3`, `Ogg/Vorbis`, `Opus`, `24-bit PCM`, `TTA`, `WAV`, `WMA`, plus **`Dolby AC-4` (HDMI Bitstream Passthrough Only)**.
  - **15 Subtitle Formats + One-Tap OpenSubtitles**: `DVB`, `DVDSub`, `MicroDVD`, `MPL2`, `PGS/SUP`, `SAMI/SMI`, `SRT`, `SSA/ASS`, `SUB`, `Timed Text (TTML)`, `TMP`, `TXT`, `VobSub`, `WebVTT`, `XSUB`, plus embedded `CEA-608`/`Teletext`, automatic `OpenSubtitles` file-hash search & download.
  - **Unencrypted Discs, Links & Optional `libmpv`**: `.strm`/`.strmlnk` resolver (with Kodi pipe headers), **unencrypted** `BDMV`/`VIDEO_TS`/ISO UDF detection (zero bundled `AACS`/`BD+`/`CSS` decryption keys or libraries; `detect_disc_encryption()` flags encrypted commercial discs and instructs users to install external system decryption libraries), **Symphonia** pure-Rust container/metadata prober plus fast `EBML/MKV` & `ISO-BMFF/MP4` track/metadata/chapter parsers, and a hardened IINA-style runtime `dlopen`/`LoadLibraryExW` **`libmpv` (`FFmpeg` / `libavcodec`)** backend (strictly validating library paths on Unix and executable-adjacent loading on Windows).
- **Stream from Anywhere (`crates/ferrite-core/src/vfs.rs` & `media_servers.rs`)**:
  - Local folders, `SMB`, `NFS`, `SFTP`, `WebDAV`, `OpenList`, `UPnP/DLNA`, `FTP`/`FTPS`/`FTPES`, `HTTP/HTTPS` autoindex, Wi-Fi Travel Drives (`AirStash`, `SanDisk Connect`).
  - **Media Servers**: **Plex**, **Emby**, and **Jellyfin** browsing plus 2-way watched/progress sync.
  - **12 Cloud Services**: `Dropbox`, `Google Drive`, `OneDrive`, `Box`, `pCloud`, `Yandex.Disk`, `MEGA`, `Aliyun Drive`, `123 Drive`, `115 Drive`, `Baidu NetDisk`, `GuangYaPan`.
- **Get Organized, Automagically (`crates/ferrite-core/src/enrichment.rs` & `library.rs`)**:
  - Automatic metadata, posters, backdrops, ratings & HD video trailers (TMDB API or zero-key Apple iTunes / TVMaze).
  - **Skip Intros & Credits**: Powered by MKV/MP4 chapters, **TheIntroDB.org**, and **IntroDB.app** (floating `Skip Intro` button or automatic skip).
  - **Trakt.tv Scrobbling**, **Custom Collections & Playlists** (Shuffle & Loop), **AI / Spatial CAS & Lanczos-3 Video Upscaling**, and **Parental Controls** (salted `sha2` SHA-256 PIN + max rating filter).
- **Dedicated 2D TV Guide & Unified Preferences Menu (Native UI on All 6 Platforms)**:
  - **2D TV Guide Grid**: Multi-channel × timeline EPG with live indicator, instant tune, and 6-mode catch-up replay.
  - **Dedicated Preferences Menu** (never scattered across channel sidebars, live TV overlays, or playback control bars): macOS `Preferences… (⌘,)` & `Preferences` menu, iOS/iPadOS/tvOS `Preferences` tab/sheet (with live subtitle appearance preview), Windows dedicated `&Preferences` top-level menu + 32-row panel, Linux dedicated 34-row `Preferences` tab, and Android/Android TV unified `Prefs` menu — housing **Per-Session Send to TV** (`:8765`), **Backup & Restore** (`.ferritebackup.json`), **Player Engine** (`Auto Hybrid` / `Ferrite Rust` / `Native OS` / `libmpv`), **HW/SW Decode**, **HDR**, **Subtitle Appearance & Sync**, **Background Playback**, **Picture-in-Picture (PiP)**, **Audio Output**, **Preview On/Off**, **Themes**, **iCloud / WebDAV Cloud Sync**, **Parental Controls**, **Plugins**, **Network IPv4/IPv6 & Proxy**, **MCP Server & Opt-In Bearer Auth**, and live **Codec Policy & Engine Capabilities**.
- **IINA-Style Cross-Platform Plugin System (`crates/ferrite-core/src/plugins.rs`)**:
  - Standard `Info.json` manifest loader supporting 4 built-in free plugins (`opensubtitles`, `introdb`, `trakt`, `metadata-trailers`) and installing custom plugin directories from disk.

### 13. Codec Licensing, Patent Build Flags, HDMI Passthrough & FFmpeg Fallback

Ferrite follows a strict **3-tier codec/decoder & patent-compliance policy** so default pre-compiled releases stay clean while preserving full home-theater playback:

| Tier | Formats / Components | Policy in Ferrite v0.3 |
| :--- | :--- | :--- |
| **Tier 1 — Cut from SW Decode / Core Repo** | `Dolby AC-4`, `Dolby Atmos JOC` / `DTS:X` 3D spatial objects, `Dolby Vision Profile 7 FEL` (`UNSPEC63`), `AACS` / `BD+` / `CSS` disc decryption | `AC-4` software decode removed (`IEC 61937` passthrough only); `Atmos`/`DTS:X` decode strictly the **5.1/7.1 bed** locally + `IEC 61937` passthrough for intact 3D objects; DV P7 `UNSPEC63` stripped (falls back to 10-bit `HDR10`); encrypted discs detected via `detect_disc_encryption()` with **zero bundled decryption libraries**. |
| **Tier 2 — Opt-In Build Flags (Default OFF)** | `VVC / H.266` (`--features vvc`), `SL-HDR1/2` & `HDR Vivid` (`--features patent-hdr`) | Disabled in default binary releases (`--enable-vvc` / `--enable-patent-hdr` or `-EnableVvc` / `-EnablePatentHdr` to opt in); `libmpv` passes `vd=-vvc,-libvvdec` when `vvc` is off; `SL-HDR` and `HDR Vivid` gracefully fall back to open `HDR10` / `HLG` base transfers. |
| **Tier 3 — Safe Default Pipeline** | 33 video formats (`H.264`, `HEVC`, `AV1`, `VP8/9`, `MPEG-1/2`, `WMV/VC-1`, `RMVB`, `DivX`...), 5 HDR (`SDR`, `HLG`, `HDR10`, `HDR10+`, single-layer DV P5/P8), 17 SW/bed audio (`AC-3`, `E-AC-3` bed, `TrueHD Core 7.1`, `DTS`, `DTS-HD MA Core 7.1`, `WMA`, `AAC`/`HE-AAC`, `FLAC`, `Opus`, `Vorbis`, `MP2/3`, `ALAC`, `TTA`, `PCM`/`WAV`/`AIFF`), 15 subtitles, unencrypted `BDMV`/`DVD` | Shipped enabled across all 6 platforms with pure-Rust crate acceleration and unchanged C-ABI / JNI integer IDs. |

**Crate-Accelerated Pure-Rust Engine Stack (`[workspace.dependencies]`):**

| Crate | Purpose |
| :--- | :--- |
| `memchr` (`2`) | AVX2/SSE2/NEON SIMD scanning for MPEG-TS `0x47` sync lock, Annex-B `00 00 01` NAL splitting, and container searches |
| `bytes` (`1`) | Zero-copy `BytesMut` TS residual buffer with O(1) `advance()` |
| `crc32fast` (`1`) | Hardware-accelerated IEEE 802.3 CRC-32 (`crc32_ieee`) |
| `symphonia` (`0.5`, patent-safe) | Pure-Rust container & metadata probing (`mkv`, `isomp4`, `ogg`, `wav`, `aiff`, `flac`, `mp3`, `aac`, `pcm`, `alac`, `vorbis`, `adpcm`) |
| `serde` / `serde_json` (`1`) | Fast RFC 8259 JSON parsing/serialization (`EngineCapabilities`, MCP, catalog, Xtream, cloud, plugins) |
| `flate2` (`1`, `rust_backend`) | Pure-Rust streaming `MultiGzDecoder` (`miniz_oxide`) replacing hand-rolled DEFLATE & Unix `libz` FFI |
| `quick-xml` (`0.43`) | Streaming XMLTV EPG parser & XML entity unescaping |
| `sha2` (`0.10`) · `base64` (`0.22`) · `rustc-hash` (`2`) | Hardware-accelerated SHA-256 parental PINs, RFC 4648 proxy auth encoding, and fast `FxHashMap` `SmartRouter` lookups |

**Why Ferrite uses BOTH `IEC 61937` HDMI Bitstream Passthrough AND Runtime `FFmpeg` (`libmpv` / `gst-libav`) Fallback:**
1. **`IEC 61937` HDMI / eARC / S/PDIF Bitstream Passthrough** (`pack_iec61937_burst`, `Pa=0xF872, Pb=0x4E1F`) is required for `Dolby AC-4` and intact 3D `Dolby Atmos` / `DTS:X` spatial object layers, because mainline **`FFmpeg` (`libavcodec`) cannot decode `AC-4` in software and cannot render 3D Atmos/DTS:X objects**.
2. **Runtime `FFmpeg` (`libavcodec` via `libmpv` / `gst-libav`) Fallback** (`requires_ffmpeg_fallback_for_path`) handles local **5.1/7.1 bed decoding** (`TrueHD Core 7.1`, `DTS-HD MA Core 7.1`, `WMA`), legacy video formats (`WMV/VC-1`, `RMVB RV30/RV40`, `DivX MPEG-4 ASP`), single-layer **`Dolby Vision P5/P8`** (`libdovi` + `libplacebo`), and **unencrypted `BDMV`/`DVD`** menus (`libbluray` / `libdvdnav`) whenever native OS decoders don't cover them or no HDMI AVR is attached.

### 11. Compact Playback Statistics, Dedicated Video Tab & Explicit Full Screen Controls

- **Compact Line-Wrapping Playback Statistics (100% Local, Zero User Data Collection)**: Content-hugging top-right overlay (wrapping long lines cleanly without covering the playback screen) across **Ferrite Rust**, **AVPlayer**, **ExoPlayer**, **Media Foundation**, **GStreamer**, and **`libmpv`** — displaying **Incoming Codec** (stream video + audio codecs), **Playback Format** (decoded pixel/HDR surface + PCM/IEC 61937 output format), plus:
  - **Incoming Video Specs**: Codec (`H.265/HEVC`, `AV1`, `H.264`, etc.), resolution/scan & live frame rate (`3840x2160p@59.9fps`), color bit depth (`8-bit`/`10-bit`/`12-bit`), and HDR format (`Dolby Vision P8`, `HDR10 · 1000 nits`, `HDR10+`, `HLG · BT.2100`, `SDR`).
  - **Incoming Audio Specs**: Codec, channel count (`2.0`/`5.1`/`7.1`), sample rate (`48.0 kHz`), and active output mode (`[IEC 61937 HDMI]` / `[5.1/7.1 BED]`).
  - **Active Decoder & Stream Health**: Hardware/software decoder name (`VideoToolbox HW`, `MediaCodec`, `VA-API/NVDEC`, `Media Foundation D3D11VA`, `libmpv`), live bitrate (`Mbps`), playback rate (`1.00x`), buffer cushion (`ms`), dropped frames, TS packets & continuity-counter errors, active network stack/proxy/route (`NET : AUTO · PROXY · Route #1`), and fast-zap latency (`ms`).
  - **Local Process Resource Usage**: Process **CPU %**, **Memory (RAM MB)**, and **GPU VRAM (MB)** (Apple Metal `currentAllocatedSize`, Linux DRM `fdinfo`/`mem_info_vram_used`, Android `Debug.MemoryInfo` graphics, Windows process counters).
- **Responsive Window & Video Surface Resizing**: Smooth aspect-preserving resize across macOS/iOS/iPadOS (`AVSampleBufferDisplayLayer` & `AVPlayerContainerView` layout sync), Windows (`WM_SIZE`/`WM_PAINT` immediate video rect sync with non-occluded HUD/subtitle strips), Linux GTK 4 (`gtk_picture_set_can_shrink` + aspect contain fit), and Android (orientation & split-screen aspect fitting).
- **Native Enter / Exit Full Screen & Keyboard/Remote Shortcuts**:
  - **Desktop (`macOS` / `Windows` / `Linux`)**: Dedicated **Full Screen / Exit Full Screen** toolbar & menu actions (`⌃⌘F` / `Esc` on macOS, `F11` / `Esc` on Windows & Linux) · `Space` Play/Pause · `↑` / `↓` Instant Channel Zap · `C` Cycle Subtitles (Windows) · `Ctrl+P` Toggle Topmost PiP (Windows) · `⌘I` / `Ctrl+I` Toggle Diagnostics HUD · `⌘G` / `Ctrl+G` Toggle EPG Guide · `⇧⌘M` / `Ctrl+Shift+M` Toggle MCP Server.
  - **Mobile & Living-Room TV (`iOS/iPadOS`, `tvOS`, `Android` & `Android TV`)**: Dedicated **Full / Exit Full** controls (with floating `Exit Full` overlay button and `Back` key exit on Android) · D-pad `Up`/`Down` & `CH+`/`CH-` instant zapping · `0–9` direct numeric channel jump OSD (`CH 12`) · `CAPTIONS` button direct subtitle toggle · `Menu`/`Back`/`Center` translucent Live Guide overlay.

---

## Building, Testing & Native Packaging

> All platform build scripts default to **patent-clean builds** (`vvc` and `patent-hdr` OFF). Pass `--enable-vvc` / `--enable-patent-hdr` (`-EnableVvc` / `-EnablePatentHdr` on Windows) only if you intend to compile optional active-patent support.

### 1. Rust Workspace Tests, Strict C-ABI Smoke Test & JVM JNI Verification

```bash
# Run all unit & integration tests with default patent-clean flags
cargo test --workspace

# Optional: verify compile-time opt-in patent-flagged paths
cargo test -p ferrite-media --features "vvc,patent-hdr"

# Verify C-ABI header (ferrite.h) with Clang -Wall -Wextra -Werror
cargo build --release -p ferrite-ffi
clang -Wall -Wextra -Werror \
  -Icrates/ferrite-ffi/include \
  -Iapps/apple/Sources/CFerrite/include \
  crates/ferrite-ffi/tests/c_abi_smoke.c \
  -Ltarget/release -lferrite_ffi -Wl,-rpath,"$PWD/target/release" \
  -o target/release/c_abi_smoke
./target/release/c_abi_smoke

# Verify Android/Kotlin DirectByteBuffer JNI bridge (`NativeBridgeJniTest.kt`)
FERRITE_JNI_LIB_DIR="$PWD/target/release" gradle -p apps/android testDebugUnitTest
```

### 2. Apple — macOS (`arm64`, `x86_64`, `Universal`), iOS/iPadOS & Apple TV (`tvOS`)

```bash
# Builds Ferrite-0.3.0-macos-{arm64,x86_64,universal}.dmg, FerriteFFI.xcframework,
# Ferrite-0.3.0-ios-arm64.ipa, and Ferrite-0.3.0-tvos-arm64.ipa into dist/
./scripts/build-apple.sh --xcframework --ipa --all-macos-dmgs
# Optional opt-in patent flags: --enable-vvc --enable-patent-hdr
```

### 3. Android & Android TV (`arm64-v8a`, `armeabi-v7a`, `x86_64` & `Universal` APKs)

```bash
export ANDROID_NDK_HOME=/path/to/android-ndk
export SQLITE_AMALGAMATION_DIR=/path/to/sqlite-amalgamation
# Builds Ferrite-0.3.0-android-{arm64-v8a,armeabi-v7a,x86_64,universal}-unsigned.apk into dist/
./scripts/build-android.sh
# Optional opt-in patent flags: --enable-vvc --enable-patent-hdr

# Release-signed APKs (Ferrite-0.3.0-android-<abi>.apk), verified with apksigner from the Android SDK:
export FERRITE_RELEASE_KEYSTORE=/path/to/release.jks
export FERRITE_RELEASE_STORE_PASSWORD=... FERRITE_RELEASE_KEY_ALIAS=... FERRITE_RELEASE_KEY_PASSWORD=...
./scripts/build-android.sh --require-signed
```

### 4. Windows 10 / 11 (`x86_64` & `ARM64` `Setup.exe` Installers + Portable `.zip`)

For optional `libmpv` playback, put a trusted copy of `libmpv-2.dll`, `mpv-2.dll`, or `libmpv-1.dll` and its private dependencies beside `Ferrite.exe` (`LoadLibraryExW` restricts loading to the executable directory and `System32`). Match the DLL architecture to the player, and keep the application directory separate from downloads and shared media folders.

```powershell
# Builds Ferrite-0.3.0-windows-{x86_64,arm64}-setup.exe and portable .zip archives into dist\
pwsh ./scripts/build-windows.ps1 -AllArch
# Optional opt-in patent flags: -EnableVvc -EnablePatentHdr
```

### 5. Linux Desktop (`x86_64` & `arm64` `.deb`, `.rpm`, `.AppImage` & `.tar.gz`)

```bash
# Builds ferrite_0.3.0_{amd64,arm64}.deb, .rpm, .AppImage, and .tar.gz into dist/
./scripts/build-linux.sh --package
# Optional opt-in patent flags: --enable-vvc --enable-patent-hdr
```

---

## License

Source-available under the [**MIT + NO CLAUDE License (`MITNC-1.0`)**](LICENSE) (`SPDX-License-Identifier: LicenseRef-MITNC-1.0`).
