# TVMate

[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)

A fast, lightweight, clean-room IPTV player built around a **zero-dependency Rust media & catalog engine** paired with native platform frontends (**macOS 14+ SwiftUI** first).

## Architecture Highlights

- **Shared Zero-Crate-Dependency Rust Core (`crates/`)**:
  - [`tvmate-core`](crates/tvmate-core):
    - Streaming Extended M3U/M3U8 & `#genre#` TXT parser with `$Label` multi-line route merging and `#EXTVLCOPT` header support.
    - **Xtream Codes Importer**: Parses `player_api.php` account limits (`max_connections`), live categories, dual **MPEG-TS + HLS** routes, `xc` archive rules, and `xmltv.php` guide URLs.
    - **Streaming `.xml` / `.xml.gz` XMLTV Engine**: Chunked system-`zlib` decompression + zero-DOM XMLTV parser with **3-tier automatic channel linking** (`tvg-id` → exact name → broadcast short-name stripping `HD`/`UHD`/`4K`/`50fps`) and XMLTV `<icon>` backfill.
    - **Catch-up URL Builder**: Supports `default`, `append`, `shift`/`timeshift`, `flussonic`, Xtream `xc` (`/timeshift/...`), and operator `PLTV` `${(b)yyyyMMddHHmmss}` templates.
    - **SQLite WAL + Dual FTS5 Indexes**: Sub-5 ms prefix search across both channels/groups (`channels_fts`) and EPG programmes (`epg_programmes_fts`).
  - [`tvmate-media`](crates/tvmate-media):
    - **Byte-Level Prober**: Locks onto `188` / `192` / `204`-byte MPEG-TS strides (even behind disguised PNG/JPEG headers), `FLV\x01` HTTP-FLV, `udp://`/`rtp://` multicast, and `#EXTM3U` HLS, routing encrypted/fMP4/MP4 streams cleanly to `AVPlayer`.
    - **Low-Latency RFC 8216 HLS Tracker**: Multivariant bandwidth/codec selection + live-edge sliding window.
    - **Sync-Locked MPEG-TS & HTTP-FLV Demuxers**: PAT/PMT PSI discovery, PES reassembly, 26.5-hour 33-bit PTS rollover unwrapping, and HTTP-FLV / Enhanced RTMP (`AVC` + `hvc1` `HEVC` + `AAC`/`MP3`).
    - **UDP / RTP Multicast Engine**: Native multicast socket joiner (including SSM) + 16-bit wrap-safe RFC 3550 RTP sequence reorder buffer.
    - **Broadcast Video & 5-Codec Audio Normalizers**: Exp-Golomb H.264/HEVC SPS parsing (10-bit HDR & 1080i interlacing detection), open-GOP non-IDR recovery & HEVC RASL trimming, Annex-B → AVCC/HVCC conversion, and syncframe framing + CoreAudio magic cookies for **AAC-LC, Dolby AC-3 (`dac3`), Dolby E-AC-3 (`dec3`), MP2, and MP3**.
    - **PI Live-Edge Rate Controller**: Smooth `0.94× → 1.00× → 1.03×` clock controller.
  - [`tvmate-ffi`](crates/tvmate-ffi): Panic-guarded C-ABI bridge (`tvmate.h`) delivering zero-copy frames to Apple `CoreMedia`.
- **Native macOS 14+ SwiftUI Frontend (`apps/macos`)**:
  - **Progressive Direct Plane**: `AVSampleBufferDisplayLayer` (`AVSampleBufferVideoRenderer`) + `AVSampleBufferAudioRenderer` + `AVSampleBufferRenderSynchronizer` for zero-copy WindowServer EDR (HDR10/HLG/Dolby Vision) display and native Picture-in-Picture.
  - **1080i Metal Deinterlacer (`MetalDeinterlaceEngine`)**: Automatic `VTDecompressionSession` → `IOSurface` `CVMetalTextureCache` → motion-adaptive NV12 Metal compute kernel (`25i→50p` / `30i→60p`).
  - **Automatic `AVPlayer` Circuit-Breaker Fallback**: Startup watchdog & format fallback preserving per-channel `User-Agent` and `Referer`.
  - **4-Stream Multi-View Grid (`⌘M`)**: Up to 4 simultaneous hardware-decoded live streams with click-to-focus audio routing and 1-connection provider warnings.
  - **1-Frame Live Channel Snapshots & Hover Pre-Warm**: Single-keyframe hardware thumbnail capture (disconnecting immediately after the first keyframe) and connection-safe origin `HEAD /` pre-warming.
  - **Programme Guide & Catch-up Inspector (`⌘G`) + Diagnostics HUD (`⌘I`)**: Live Now Playing progress bars, 1-click Catch-up / Start-Over, `Back to Live` (`⌘L`), and global FTS5 **"What's On"** discovery.

## Building & Testing

### 1. Run Rust Core & C-ABI Tests (macOS or Linux)

```bash
cargo test --workspace
```

### 2. Build `TVMate.app` / `TVMate.dmg` on macOS 14+

```bash
# Fast native-architecture build -> build/TVMate.app
./scripts/build-macos.sh

# Universal (Apple Silicon arm64 + Intel x86_64) app & disk image -> build/TVMate.dmg
./scripts/build-macos.sh --universal --dmg
```

## License

Source-available under the [**MIT + NO CLAUDE License (`MITNC-1.0`)**](LICENSE) (`SPDX-License-Identifier: LicenseRef-MITNC-1.0`).
