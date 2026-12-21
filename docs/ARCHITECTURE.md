# Ferrite — Cross-Platform Architecture

> **High-Efficiency Pure-Rust Crate & Native UI Architecture**: Every Rust crate in **Ferrite** (`ferrite-core`, `ferrite-media`, `ferrite-ffi`, `ferrite-windows`, `ferrite-linux`) implements broadcast, container, colorimetry, subtitle, casting, and network specifications (`ISO/IEC 13818-1` MPEG-TS, `ISO/IEC 14496-3/10/15` AAC/AVC/HEVC, `AOMedia AV1`, `SMPTE ST 2084/2086/2094-40`, `ITU-R BT.2100`, `ATSC A/52` & `A/53` CEA-608, `ETS 300 706` Teletext, `ETSI EN 300 743` DVB Subtitles, `W3C WebVTT`, `ETSI TS 103 190` AC-4 syncframe framing for `IEC 61937` bitstream passthrough, `IEC 61937-1/3/5/13/14`, `RFC 7845` Opus, `RFC 8216bis` HLS, `RFC 3550` RTP, `RFC 8305` Happy Eyeballs Dual-Stack IPv6/IPv4, `RFC 1928/1929` SOCKS5/SOCKS5h, `UPnP AVTransport:1`, `RFC 6762/6763` mDNS/DNS-SD, `RFC 1951/1952` GZIP/DEFLATE, and `MCP 2025-03-26`) accelerated by **100% pure-Rust crates** (`memchr`, `bytes`, `crc32fast`, `rustc-hash`, `symphonia`, `serde`/`serde_json`, `flate2`/`miniz_oxide`, `quick-xml`, `sha2`, `base64`) — zero C build-script dependencies — paired with native OS UIs across all 6 platforms.

---

## 1. Repository & Workspace Topology

```text
ferrite/
├── Cargo.toml                        # Pure-Rust workspace dependencies (`[workspace.dependencies]`)
├── LICENSE                           # MIT + NO CLAUDE License (MITNC-1.0)
├── README.md                         # Feature & build reference
├── docs/
│   └── ARCHITECTURE.md               # Cross-platform system, media, cast & network architecture
├── crates/
│   ├── ferrite-core/                 # M3U/TXT/Xtream parsers, quick-xml + flate2 streaming XMLTV EPG,
│   │                                 # serde_json MCP/API engine, sha2 parental PIN, base64 & FxHashMap
│   │                                 # Dual-Stack IPv4/IPv6 + SOCKS5/HTTP Proxy + SmartRouter,
│   │                                 # DLNA / AirPlay / Google Cast manager, VFS/Cloud/Plugins,
│   │                                 # Send-to-TV (:8765/:8766), 30-tool MCP server
│   ├── ferrite-media/                # SIMD memchr probe & Annex-B splitter, BytesMut TS demuxer,
│   │                                 # crc32fast IEEE CRC-32, Symphonia container/metadata prober,
│   │                                 # 33 default video (+ opt-in vvc), 5 default HDR (+ opt-in patent-hdr),
│   │                                 # single-layer DV P5/P8 (UNSPEC63 P7 FEL stripped), 17 SW/bed audio +
│   │                                 # IEC 61937 burst packer (AC-4 passthrough-only), disc encryption
│   │                                 # detector, EngineCapabilities JSON, runtime libmpv/FFmpeg fallback
│   └── ferrite-ffi/                  # Panic-safe C-ABI (`ferrite.h`) + zero-GC Android JNI bridge
├── apps/
│   ├── apple/                        # SwiftUI + CoreMedia/VideoToolbox/Metal/AirPlay 2 (macOS, iOS, tvOS)
│   ├── android/                      # Kotlin + HW/SW MediaCodec/AudioTrack passthrough/ExoPlayer
│   ├── windows/                      # Pure-Rust Win32 GUI + WinHTTP/SOCKS5 + Media Foundation / libmpv-2.dll
│   └── linux/                        # Pure-Rust runtime-bound GTK 4 + libcurl + GStreamer / libmpv.so
├── scripts/
│   ├── build-apple.sh                # macOS DMGs, XCFramework, iOS & tvOS IPAs (--enable-vvc/--enable-patent-hdr)
│   ├── build-android.sh              # NDK JNI cross-build + split ABI & Universal APKs
│   ├── build-windows.ps1             # x86_64 & ARM64 MSVC builds + Inno Setup 6 (-EnableVvc/-EnablePatentHdr)
│   └── build-linux.sh                # x86_64 & arm64 release binary + .deb, .rpm, .AppImage, .tar.gz
└── .github/workflows/
    └── ci.yml                        # 5-runner native CI matrix + automated tag release publishing
```

---

## 2. End-to-End Cross-Platform Architecture

```mermaid
flowchart TB
    subgraph Core["Shared Pure-Rust Crate-Accelerated Engine (crates/)"]
        FC["ferrite-core<br/>M3U/TXT · Xtream API · Streaming XMLTV (.gz)<br/>6-Mode Catch-up · SQLite WAL + Dual FTS5<br/>IPv4/IPv6 Happy Eyeballs · HTTP/SOCKS5/SOCKS5h Proxy · SmartRouter<br/>DLNA SOAP / AirPlay / Google Cast mDNS+DIAL<br/>VFS/Cloud/Plugins · Send-to-TV · Embedded 30-Tool MCP Server"]
        FM["ferrite-media<br/>Byte Probe · HLS HDR & SUBTITLES Selector · IPv4/IPv6 UDP/RTP<br/>33 Default Video (+ opt-in vvc) · 5 Default HDR (+ opt-in patent-hdr)<br/>Single-Layer DV P5/P8 (P7 UNSPEC63 FEL stripped → HDR10)<br/>17 SW/Bed Audio + IEC 61937 Passthrough (AC-4 / Atmos / DTS:X)<br/>15 Subtitles · Unencrypted Disc Detector · Runtime libmpv/FFmpeg"]
        FFI["ferrite-ffi<br/>C-ABI (ferrite.h) + DirectByteBuffer Android JNI"]
        FC --> FFI
        FM --> FFI
    end

    subgraph Apple["Apple Native Clients (macOS 14+, iOS/iPadOS 17+, tvOS 17+)"]
        ASW["SwiftUI Adaptive Views · Siri Remote 10-Foot UI<br/>2x2 Multi-View · Subtitle Overlay · AirPlay 2 Picker · LAN Drop"]
        ASBDL["AVSampleBufferDisplayLayer (EDR PQ/HLG/DV P5/P8)<br/>+ HW/SW VideoToolbox + Metal .rgba16Float 1080i<br/>+ 5.1/7.1 Bed Audio (AC-4 SW cut) + Optional libmpv"]
        AAVP["AVPlayer / AVPlayerViewController Fallback"]
        ASW --> ASBDL
        ASBDL -.->|"DRM / Encrypted HLS / Unsupported"| AAVP
    end

    subgraph Android["Android & Android TV (API 26..35)"]
        AKT["Adaptive Touch + 10-Foot Leanback D-Pad UI<br/>0-9 Numeric Zap · Subtitle Overlay · Cast & Net Dialogs · PiP"]
        AMC["HW / SW MediaCodec Switch (Surface + CTA-861.3 HDR / DV P5/P8)<br/>+ E-AC-3 Bed Decode (No AC-4/JOC SW) + HDMI AudioTrack Passthrough"]
        AEXO["AndroidX Media3 ExoPlayer Fallback"]
        AKT --> AMC
        AMC -.->|"DRM / Encrypted HLS / fMP4"| AEXO
    end

    subgraph Desktop["Native Rust Desktop Clients"]
        WIN["ferrite-windows (x86_64 & ARM64)<br/>Win32 Dark-Cinema GUI + WinHTTP/SOCKS5 + winsqlite3.dll<br/>Media Foundation Media Engine + optional libmpv-2.dll (FFmpeg / audio-spdif)"]
        LIN["ferrite-linux (x86_64 & arm64)<br/>GTK 4 (Wayland/X11) + libcurl + libsqlite3<br/>GStreamer VA-API/NVDEC + audio/x-iec958 + Auto libmpv.so (FFmpeg)"]
    end

    FFI -->|"Static XCFramework"| Apple
    FFI -->|"DirectByteBuffer JNI .so"| Android
    FC -->|"Direct Rust Workspace Crate"| WIN
    FM -->|"Direct Rust Workspace Crate"| WIN
    FC -->|"Direct Rust Workspace Crate"| LIN
    FM -->|"Direct Rust Workspace Crate"| LIN
```

---

## 3. Hybrid Media, Patent-Clean HDR, Bed Audio, IEC 61937 Passthrough & FFmpeg Fallback Pipeline

```mermaid
flowchart LR
    In["Dual-Stack IPv4/IPv6 Stream / Local / Share<br/>HTTP-TS · HLS · HTTP-FLV · UDP/RTP · MKV · MP4 · Disc"] --> Probe["probe_stream() & detect_disc_encryption()<br/>Stride & Magic Lock · Rejects AACS/BD+/CSS"]
    Probe --> Demux["MpegTsDemuxer / FlvDemuxer / Container Parsers<br/>PAT/PMT Multi-Audio & Teletext/DVB Discovery<br/>33-bit PTS Unwrapper (26.5h Rollover)"]

    Demux -->|"Video PES / Tag"| VNorm["VideoBitstreamNormalizer<br/>Single-Layer DV P5/P8 (UNSPEC63 FEL → HDR10)<br/>HDR10+ · HDR10 · HLG · SDR<br/>+ opt-in patent-hdr (HDR Vivid / SL-HDR)"]
    Demux -->|"Selected Audio PID / Tag"| ANorm["BroadcastAudioFramer<br/>5.1/7.1 Bed Decode (AC-4 SW Cut)<br/>+ pack_iec61937_burst()"]
    Demux -->|"PES 0x06 Teletext / HLS WebVTT / SRT"| SubDec["Subtitle Decoders<br/>Teletext Page 888 · WebVTT · SRT"]
    VNorm -->|"ITU-T T.35 GA94 SEI / OBU"| SubDec

    VNorm --> DecSw{"Decode Mode / Runtime<br/>FFmpeg Fallback Gate"}
    DecSw -->|"Hardware"| HW["VideoToolbox HW · MediaCodec HW<br/>VA-API/NVDEC/V4L2 · Media Foundation"]
    DecSw -->|"Software"| SW["VideoToolbox SW · c2.android/OMX SW<br/>avdec_*/dav1ddec · Media Foundation"]
    DecSw -->|"Legacy / TrueHD / DV P5/P8 / Disc"| MPV["Runtime libmpv / FFmpeg (gst-libav)<br/>audio-spdif or auto-safe 5.1/7.1 Bed"]
    DecSw -->|"Off-Screen Audio"| Off["Suspend GPU Video Decode<br/>Resume on Next Keyframe"]

    ANorm -->|"Local Bed Decode"| AHW["CoreAudio · AudioTrack (E-AC-3 Bed) · GStreamer · WASAPI"]
    ANorm -->|"audioOutputMode = passthrough"| SPDIF["HDMI / eARC IEC 61937 Bitstream<br/>(AC-4 · Atmos · DTS:X · TrueHD · DTS-HD)"]
    SubDec -->|"90 kHz PTS - DelayOffset"| SubUI["Native Caption Overlay"]
```

### Key Media, Subtitle, Cast & Network Design Decisions

1. **Hardware / Software Decode Switch & Off-Screen Video Suspension**:
   - Every platform exposes `decode_mode` (`"auto"`, `"hardware"`, `"software"`). On Apple, `"software"` routes progressive and interlaced frames through a CPU `VTDecompressionSession` (`kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder = false`) with a progressive passthrough flag in `MetalDeinterlaceEngine`. On Android, `MediaCodecList` partitions silicon-vendor `isHardwareAccelerated` codecs from `c2.android.*` / `OMX.google.*` software decoders. Linux uses GStreamer hardware or software decoders. On Windows, the Media Foundation Media Engine (`IMFMediaEngine`) selects decoders and renders directly to a dedicated child video window, while the Rust demuxer reports stream diagnostics for transports without a native Windows renderer.
   - When `background_play_offscreen` is enabled and a window/scene transitions off-screen (`ScenePhase` on Apple, `SurfaceHolder.surfaceDestroyed` on Android, `!gtk_widget_get_mapped` on Linux, `SIZE_MINIMIZED` on Windows), GPU video presentation is suspended while the audio clock continues uninterrupted, re-synchronizing cleanly on the next video keyframe upon foregrounding.
2. **Unified `90 kHz` Subtitle Timeline (`CEA-608`, `Teletext`, `DVB`, `WebVTT`, `SRT`)**:
   - [`subtitles.rs`](../crates/ferrite-media/src/subtitles.rs) normalizes embedded `ATSC A/53 GA94` CEA-608 SEI/OBU closed captions, `ETS 300 706` Hamming-decoded EBU Teletext subtitle pages, HLS `#EXT-X-MEDIA:TYPE=SUBTITLES` WebVTT segments (honoring `X-TIMESTAMP-MAP=MPEGTS:<ticks>,LOCAL:<clock>`), and external `.srt` files onto the same unwrapped `90 kHz` PTS clock, delivered over C-ABI JSON or zero-GC `JNI_EVENT_SUBTITLE = 6` `DirectByteBuffer` packets with user-adjustable millisecond lip-sync offset (`subtitle_delay_ms`).
3. **Dual-Stack IPv4/IPv6 Happy Eyeballs, SOCKS5/SOCKS5h & Smart Split-Proxy Routing**:
   - [`network.rs`](../crates/ferrite-core/src/network.rs) implements RFC 8305 Happy Eyeballs dual-stack connection racing (`180 ms` IPv6 head start), strict `ipv4_only` / `ipv6_only` socket policies (including multicast/SSM `UdpEndpoint::parse_with_family`), and RFC 1928/1929 `socks5://` + `socks5h://` (remote DNS) and HTTP `CONNECT` proxies.
   - `SmartRouter` probes candidate channel routes in parallel, tracks EWMA latency and failure penalties, automatically fails over across backup M3U/Xtream lines, and in `"smart"` proxy mode routes healthy CDNs directly while tunneling timed-out or geo-fenced (`HTTP 401/403/451`) upstreams through the proxy.
4. **AirPlay 2, DLNA `AVTransport:1` & Google Cast**:
   - [`cast.rs`](../crates/ferrite-core/src/cast.rs) combines IPv4/IPv6 SSDP `M-SEARCH` (DLNA `MediaRenderer:1` & DIAL `multiscreen-org:service:dial:1`) with multicast DNS-SD (`_googlecast._tcp.local.` & `_airplay._tcp.local.`), driving remote TVs via DLNA SOAP `AVTransport:1`/`RenderingControl:1`, AirPlay HTTP `/play`·`/rate`·`/stop`, Google Cast DIAL launch, and native Apple `AVRoutePickerView` AirPlay 2.
5. **3-Tier Codec Licensing Policy, `IEC 61937` Burst Framer & Auto-Routed Runtime `libmpv`/`FFmpeg` Fallback**:
   - **Patent-Clean Compile-Time Flags** ([`Cargo.toml`](../crates/ferrite-media/Cargo.toml)): `default = []` excludes active-patent `VVC / H.266` (`--features vvc`, `VVC_ENABLED`) and `SL-HDR` / `HDR Vivid` (`--features patent-hdr`, `PATENT_HDR_ENABLED`) from pre-compiled binaries. `video.rs` strips HEVC `UNSPEC63` (DV Profile 7 FEL) and restricts `UNSPEC62` to single-layer DV Profile 5/8/10 (`is_supported_single_layer_dovi_profile`), falling back Profile 7 streams to `HdrFormat::Hdr10`.
   - **Why Both `IEC 61937` Passthrough AND Runtime `FFmpeg`/`libmpv` Fallback**: [`audio.rs`](../crates/ferrite-media/src/audio.rs) cuts `Dolby AC-4` software decoding (`supports_software_decode() == false`) and removes the 2-byte JOC spatial object extension from `E-AC-3` `dec3` cookies (decoding strictly the 5.1/7.1 bed locally). Because mainline `FFmpeg` (`libavcodec`) also cannot decode `AC-4` or render 3D `Atmos`/`DTS:X` spatial objects, pure-Rust **`pack_iec61937_burst(frame)`** frames untouched syncframes into `IEC 61937` bursts (`Pa=0xF872, Pb=0x4E1F`) for HDMI/eARC passthrough (`audio/x-iec958` on Linux, `AudioTrack` compressed bitstream on Android, `audio-spdif` on `libmpv`). Meanwhile, [`mpv_backend.rs`](../crates/ferrite-media/src/mpv_backend.rs) **`requires_ffmpeg_fallback_for_path()`** auto-routes legacy video (`WMV/VC-1`, `RMVB`, `DivX`), lossless bed audio (`TrueHD Core 7.1`, `DTS-HD MA Core 7.1`, `WMA`), single-layer DV P5/P8 (`libdovi`+`libplacebo`), and unencrypted discs (`libbluray`/`libdvdnav`) to runtime `libmpv`/`FFmpeg`.
   - **Unencrypted Disc Detection** ([`containers.rs`](../crates/ferrite-media/src/containers.rs)): `detect_disc_encryption()` and `is_mpeg_ps_vob_css_scrambled()` reject `AACS/`, `BDSVM/`, and CSS-scrambled `VOB` discs without bundling `libaacs`, `libbdplus`, or `libdvdcss`.
   - **ABI Stability**: All integer codec/HDR enum IDs in [`ferrite.h`](../crates/ferrite-ffi/include/ferrite.h) and JNI `NativeBridge` remain unchanged.

---

## 4. SQLite WAL + Dual FTS5 Catalog & 30-Tool Embedded MCP Bus

```mermaid
sequenceDiagram
    participant Agent as MCP Client (HTTP /mcp, /sse, or --mcp-stdio)
    participant MCP as ferrite-core::McpServer (Background Thread)
    participant Cast as Shared CastManager (DLNA / AirPlay / Google Cast)
    participant DB as SQLite WAL + FTS5 (CatalogStore)
    participant UI as Native OS UI & Hybrid Player (250ms Tick / Main RunLoop)

    Agent->>MCP: tools/call (playback_set_options / library_scan_share / epg_tv_guide_grid / plugins_toggle)
    MCP->>DB: Transactional SQL / FTS5 query & settings persistence
    MCP->>Cast: Optional LAN SSDP/mDNS discovery or SOAP/AirPlay/DIAL cast action
    MCP-->>UI: Enqueue McpUiCommand (Engine, DecodeMode, Subtitles, NetworkPolicy, PlayChannel)
    MCP-->>Agent: JSON-RPC 2.0 CallToolResult

    loop Continuous Sync
        UI->>MCP: poll_commands_json() -> Apply engine, decode, HDR, subtitle, route, or catalog update
        UI->>MCP: update_player_status_json(McpPlayerSnapshot)
    end
```

- **Shared GUI & MCP State**: `CatalogStore` (`WAL` mode + `FTS5`) and `CastManager` are shared directly between the native GUI and `McpServer`, allowing AI agents and CLI scripts to inspect/control live playback, switch engines (`auto`/`rust`/`native`/`mpv`) and hardware/software decoding, manage media shares/collections/plugins, query the 2D TV Guide grid, export backups, discover Send-to-TV peers, configure IPv6/SOCKS5 proxies, or cast channels to LAN TVs in real time.

---

## 5. Ferrite v0.3 Universal Media Player Extensions (Infuse + IINA Architecture)

All v0.3 capabilities use **100% pure-Rust crates** (zero C build-script dependencies — cross-compiles cleanly to `tvOS -Z build-std`, iOS, Android NDK, Windows `x86_64`/`ARM64`, and Linux `x86_64`/`arm64`) and stay **100% free & open source** (`MITNC-1.0`, zero telemetry):

- **`crates/ferrite-media/`**:
  - `containers.rs`: **33 default video formats** (`#[cfg(feature = "vvc")]` adds `H.266`/`VVC`) / **17 SW/bed audio formats + `IEC 61937` passthrough** (`AC-4` passthrough-only) / **15 subtitle formats**, `.strm`/`.strmlnk` resolver (with Kodi pipe headers), unencrypted `BDMV`/`VIDEO_TS`/ISO UDF resolver (`DiscEncryptionStatus` rejecting `AACS`/`BD+`/`CSS` without bundling decryption libraries), **Symphonia** pure-Rust container/metadata prober (`inspect_container_with_symphonia`, `inspect_container_bytes`), plus fast `EBML/MKV` & `ISO-BMFF/MP4` track/metadata/chapter parsers with Intro/Credits chapter matching.
  - `probe.rs`, `ts.rs`, `video.rs`: SIMD `memchr` MPEG-TS `0x47` sync & Annex-B NAL start-code splitting, zero-copy `bytes::BytesMut` TS residual buffer with O(1) `advance()`, hardware-accelerated `crc32fast` (`crc32_ieee`), `serde_json` **`EngineCapabilities`**, and `ferrite_engine_capabilities_json()`.
  - `audio.rs` & `video.rs`: `supports_software_decode()`, `supports_iec61937_passthrough()`, `pack_iec61937_burst()`, JOC-stripped `E-AC-3` bed `dec3` cookie, single-layer DV P5/P8 `is_supported_single_layer_dovi_profile()` (`UNSPEC63` P7 FEL stripped → `Hdr10`), and `#[cfg(feature = "patent-hdr")]` gating for `HDR Vivid` and `SL-HDR`.
  - `mpv_backend.rs`: Hardened IINA-style optional runtime loader for `libmpv` (`MpvConfig`, `MpvRuntimeEngine`) — restricted to the executable directory with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32` on Windows and trusted absolute system / bundled `Frameworks` paths (rejecting relative or `..` paths) on macOS/Linux — configuring `audio-spdif` passthrough vs `auto-safe` 5.1/7.1 bed decode, DV P5/P8 tone-mapping, `vd=-vvc,-libvvdec` when `not(feature = "vvc")`, live property telemetry (`MpvTelemetrySnapshot` via `read_telemetry()`), and live subtitle appearance sync (`apply_subtitle_style()`).
  - `subtitles.rs` & `probe.rs`: Extended to all 15 subtitle formats (`ASS/SSA`, `MicroDVD`, `MPL2`, `SAMI`, `TMP`, `TTML`, `VobSub`, `PGS/SUP`, `DVDSub`, `XSUB`), OpenSubtitles 64-bit hash helper, and `.m2ts`/`.mkv`/`.webm`/`.mov`/`.avi`/`.wmv`/`.mxf`/`.ogv`/`.rmvb`/`.vob`/`.iso`/`.wtv` detection.
- **`crates/ferrite-core/`**:
  - `sys_metrics.rs`: Pure-Rust cross-platform `SystemMetricsSampler` sampling process **CPU %**, **RAM (MB)**, and **GPU VRAM (MB)** (Linux/Android `/proc/self/stat` + `VmRSS` + DRM `fdinfo`/`mem_info_vram_used`, Windows `GetProcessTimes` + `K32GetProcessMemoryInfo`, Darwin `getrusage` + `mach_task_basic_info` + Metal `MTLDevice.currentAllocatedSize`, Android `Debug.MemoryInfo` `summary.graphics`) for the live Diagnostics HUD across every engine.
  - `http_client.rs`: Pure-Rust HTTP/1.1 client over `connect_stream_with_policy` (`GET`/`POST`/`PUT`/`PROPFIND`, redirects, chunked, gzip) + `curl` HTTPS fallback respecting `NetworkPolicy`.
  - `mcp.rs`: 30-tool / 4-resource embedded MCP server (`2025-03-26` Streamable HTTP + `2024-11-05` SSE + `--mcp-stdio`) with **opt-in Bearer token authentication** (`mcpAuthEnabled` / `mcpAuthToken`, auto-enforced when `mcpAllowLan` is enabled, constant-time token comparison, `FERRITE_MCP_TOKEN` stdio forwarding), DNS-rebinding `Host` checks, and loopback-only `Origin` validation (zero wildcard CORS).
  - `send_to_tv.rs`: Strictly **per-session opt-in** (`send_to_tv_enabled: false` by default across all 6 OSes, never re-enabled by backup restore) `:8765` HTML5 Drag-and-Drop Web Transfer Portal with same-origin CSRF rejection, filename traversal sanitization, 64 MiB payload cap (`413`), HTTP 206 Range local file streamer `/stream/<token>`, and UDP `:8766` LAN peer discovery.
  - `plugins.rs`, `enrichment.rs`, `media_servers.rs`, `vfs.rs`, `library.rs`: IINA-style `Info.json` plugins, TMDB/iTunes/TVMaze metadata & trailers, OpenSubtitles, IntroDB skip segments, Trakt scrobbling, Plex/Jellyfin/Emby sync, 12 cloud services + NAS/WebDAV sync, salted `sha2` SHA-256 parental PIN, and `.ferritebackup.json` export/import.
- **Cross-OS Playback Integrity, Live Telemetry, Customizable Subtitles, Resizing & Native Full Screen**:
  - Native fallback players (`IMFMediaEngine` on Windows, GStreamer `playbin3`/`playbin` & `libmpv` on Linux, `AVPlayer` on Apple, `ExoPlayer` on Android) verify playback startup honestly, refuse to silently bypass configured HTTP/SOCKS5 proxies, custom headers, or strict IPv4/IPv6 stack policies, and emit live periodic stream/decoder/CPU/RAM/VRAM telemetry so the Diagnostics HUD stays live on every engine.
  - Video presentation surfaces resize smoothly with aspect preservation on every OS (`AVSampleBufferDisplayLayer` + `AVPlayerContainerView` layout sync on Apple, immediate `WM_SIZE`/`WM_PAINT` video child window sync on Windows, `gtk_picture_set_can_shrink` + `content_fit` on Linux GTK 4, and layout/orientation-aware aspect-ratio `SurfaceView` fitting on Android).
  - Subtitles support live embedded & external track switching, timestamp-synced rendering, and full appearance customization (`subtitleColor`, `subtitleStyle`, `subtitleFontFamily`, `subtitleBold`, `subtitleScale`, `subtitleBgOpacity`, `subtitlePosition`, `subtitleDelayMs`) applied uniformly across Apple (`AVTextStyleRule` + SwiftUI overlay), Windows (GDI + `libmpv`), Linux (GTK 4 CSS + `libmpv`), and Android (`TextView` overlay).
  - All 6 native UIs consolidate configuration into a single dedicated **Preferences** menu/panel instead of scattering preference controls across channel sidebars, live overlays, or playback bars, and provide explicit **Enter Full Screen / Exit Full Screen** controls (`⌃⌘F` / `Esc` on macOS, `F11` / `Esc` on Windows & Linux, Full / Exit Full buttons on every platform).
- **`crates/ferrite-ffi/`**:
  - `universal_ffi.rs`, `universal_jni.rs`, and extended `ferrite.h` exposing `FerriteSendToTvHandle`, TV guide grid, backup/restore, cloud sync, library/shares/collections/enrichment/OpenSubtitles/skip segments/Trakt/parental PIN/plugins, and `ferrite_mpv_is_available`.
