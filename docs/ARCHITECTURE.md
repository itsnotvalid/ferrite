# Ferrite — Clean-Room Cross-Platform Architecture

> **100% Clean-Room & Zero External Rust Crates**: Every Rust crate in **Ferrite** (`ferrite-core`, `ferrite-media`, `ferrite-ffi`, `ferrite-windows`, `ferrite-linux`) is implemented from public broadcast, container, colorimetry, subtitle, casting, and network specifications (`ISO/IEC 13818-1` MPEG-TS, `ISO/IEC 14496-3/10/15` AAC/AVC/HEVC, `AOMedia AV1`, `SMPTE ST 2084/2086/2094-40`, `ITU-R BT.2100`, `ATSC A/52` & `A/53` CEA-608, `ETS 300 706` Teletext, `ETSI EN 300 743` DVB Subtitles, `W3C WebVTT`, `ETSI TS 103 190` AC-4, `RFC 7845` Opus, `RFC 8216bis` HLS, `RFC 3550` RTP, `RFC 8305` Happy Eyeballs Dual-Stack IPv6/IPv4, `RFC 1928/1929` SOCKS5/SOCKS5h, `UPnP AVTransport:1`, `RFC 6762/6763` mDNS/DNS-SD, `RFC 1951/1952` GZIP/DEFLATE, and `MCP 2025-03-26`) using **zero third-party Cargo dependencies** (`std` + native OS system frameworks only).

---

## 1. Repository & Workspace Topology

```text
ferrite/
├── Cargo.toml                        # Zero-external-crate Rust workspace
├── LICENSE                           # MIT + NO CLAUDE License (MITNC-1.0)
├── README.md                         # Feature & build reference
├── docs/
│   └── ARCHITECTURE.md               # Cross-platform system, media, cast & network architecture
├── crates/
│   ├── ferrite-core/                 # M3U/TXT/Xtream parsers, streaming .xml/.xml.gz EPG,
│   │                                 # 6-mode catch-up resolver, SQLite WAL+FTS5 store,
│   │                                 # Dual-Stack IPv4/IPv6 + SOCKS5/HTTP Proxy + SmartRouter,
│   │                                 # DLNA / AirPlay / Google Cast manager, 21-tool MCP server
│   ├── ferrite-media/                # Stream prober, HLS HDR & SUBTITLES selector, IPv4/IPv6 UDP/RTP,
│   │                                 # MPEG-TS & Enhanced FLV demuxers, H.264/HEVC/AV1 + 7-HDR
│   │                                 # normalizer, 15-codec audio framers, CEA-608/Teletext/WebVTT/SRT
│   │                                 # subtitle decoders, PI rate controller
│   └── ferrite-ffi/                  # Panic-safe C-ABI (`ferrite.h`) + zero-GC Android JNI bridge
├── apps/
│   ├── apple/                        # SwiftUI + CoreMedia/VideoToolbox/Metal/AirPlay 2 (macOS, iOS, tvOS)
│   ├── android/                      # Kotlin + HW/SW MediaCodec/AudioTrack/ExoPlayer (Phone, Tablet & TV)
│   ├── windows/                      # Pure-Rust Win32 GUI + WinHTTP/SOCKS5 + D3D11VA / Software MFTs
│   └── linux/                        # Pure-Rust runtime-bound GTK 4 + libcurl + GStreamer HW/SW
├── scripts/
│   ├── build-apple.sh                # macOS arm64/x86_64/Universal DMGs, XCFramework, iOS & tvOS IPAs
│   ├── build-android.sh              # NDK JNI cross-build + split ABI & Universal signed APKs
│   ├── build-windows.ps1             # x86_64 & ARM64 MSVC builds + Inno Setup 6 installers & portable ZIPs
│   └── build-linux.sh                # x86_64 & arm64 release binary + .deb, .rpm, .AppImage, .tar.gz
└── .github/workflows/
    └── ci.yml                        # 5-runner native CI matrix + automated tag release publishing
```

---

## 2. End-to-End Cross-Platform Architecture

```mermaid
flowchart TB
    subgraph Core["Shared Zero-Crate-Dependency Rust Engine (crates/)"]
        FC["ferrite-core<br/>M3U/TXT · Xtream API · Streaming XMLTV (.gz)<br/>6-Mode Catch-up · SQLite WAL + Dual FTS5<br/>IPv4/IPv6 Happy Eyeballs · HTTP/SOCKS5/SOCKS5h Proxy · SmartRouter<br/>DLNA SOAP / AirPlay / Google Cast mDNS+DIAL<br/>Embedded 21-Tool MCP Server (:9876 / --mcp-stdio)"]
        FM["ferrite-media<br/>Byte Probe · HLS HDR & SUBTITLES Selector · IPv4/IPv6 UDP/RTP<br/>MPEG-TS (188/192/204B) & Enhanced FLV Demuxers<br/>H.264 / HEVC / AV1 + 7 HDR Formats · 15 Audio Codecs<br/>CEA-608 · DVB Teletext · WebVTT · SRT Subtitles<br/>Multi-Track PMT Switcher · PI Clock Controller"]
        FFI["ferrite-ffi<br/>C-ABI (ferrite.h) + DirectByteBuffer Android JNI"]
        FC --> FFI
        FM --> FFI
    end

    subgraph Apple["Apple Native Clients (macOS 14+, iOS/iPadOS 17+, tvOS 17+)"]
        ASW["SwiftUI Adaptive Views · Siri Remote 10-Foot UI<br/>2x2 Multi-View · Subtitle Overlay · AirPlay 2 Picker · LAN Drop"]
        ASBDL["AVSampleBufferDisplayLayer (EDR PQ/HLG/DV)<br/>+ HW/SW VideoToolbox Switch + Metal .rgba16Float 1080i<br/>+ Off-Screen Audio Mode + AVSampleBufferAudioRenderer"]
        AAVP["AVPlayer / AVPlayerViewController Fallback"]
        ASW --> ASBDL
        ASBDL -.->|"DRM / Encrypted HLS / Unsupported"| AAVP
    end

    subgraph Android["Android & Android TV (API 26..35)"]
        AKT["Adaptive Touch + 10-Foot Leanback D-Pad UI<br/>0-9 Numeric Zap · Subtitle Overlay · Cast & Net Dialogs · PiP"]
        AMC["HW / SW MediaCodec Switch (Surface + CTA-861.3 HDR / DV)<br/>+ Off-Screen Surface Detach + AudioTrack / IEC 61937 Passthrough"]
        AEXO["AndroidX Media3 ExoPlayer Fallback"]
        AKT --> AMC
        AMC -.->|"DRM / Encrypted HLS / fMP4"| AEXO
    end

    subgraph Desktop["Native Rust Desktop Clients"]
        WIN["ferrite-windows (x86_64 & ARM64)<br/>Win32 Dark-Cinema GUI + WinHTTP/SOCKS5 + winsqlite3.dll<br/>D3D11VA HW / SW MFTs + Off-Screen Audio + Subtitle Overlay"]
        LIN["ferrite-linux (x86_64 & arm64)<br/>GTK 4 (Wayland/X11) + libcurl + libsqlite3<br/>GStreamer VA-API/NVDEC HW or avdec/dav1d SW + GtkOverlay Subtitles"]
    end

    FFI -->|"Static XCFramework"| Apple
    FFI -->|"DirectByteBuffer JNI .so"| Android
    FC -->|"Direct Rust Workspace Crate"| WIN
    FM -->|"Direct Rust Workspace Crate"| WIN
    FC -->|"Direct Rust Workspace Crate"| LIN
    FM -->|"Direct Rust Workspace Crate"| LIN
```

---

## 3. Hybrid Media, 7-HDR, 15-Audio, Subtitle & Decode Switch Pipeline

```mermaid
flowchart LR
    In["Dual-Stack IPv4/IPv6 Stream<br/>HTTP-TS · HLS · HTTP-FLV · UDP/RTP<br/>(Direct or HTTP/SOCKS5/SOCKS5h Proxy)"] --> Probe["probe_stream()<br/>Stride & Magic Lock<br/>(Handles Disguised PNG/JPEG TS)"]
    Probe --> Demux["MpegTsDemuxer / FlvDemuxer<br/>PAT/PMT Multi-Audio & Teletext/DVB Discovery<br/>33-bit PTS Unwrapper (26.5h Rollover)"]

    Demux -->|"Video PES / Tag"| VNorm["VideoBitstreamNormalizer<br/>H.264 · HEVC · AV1 + 7 HDR Formats"]
    Demux -->|"Selected Audio PID / Tag"| ANorm["BroadcastAudioFramer<br/>15 Audio Formats"]
    Demux -->|"PES 0x06 Teletext / HLS WebVTT / SRT"| SubDec["Subtitle Decoders<br/>Teletext Page 888 · WebVTT · SRT"]
    VNorm -->|"ITU-T T.35 GA94 SEI / OBU"| SubDec

    VNorm --> DecSw{"Decode Mode Switch<br/>(Auto / HW / SW)<br/>& Off-Screen Gate"}
    DecSw -->|"Hardware"| HW["VideoToolbox HW · MediaCodec HW<br/>VA-API/NVDEC/V4L2 · D3D11VA MFT"]
    DecSw -->|"Software"| SW["VideoToolbox SW · c2.android/OMX SW<br/>avdec_*/dav1ddec · Software MFT"]
    DecSw -->|"Off-Screen Audio"| Off["Suspend GPU Video Decode<br/>Resume on Next Keyframe"]

    ANorm --> AHW["CoreAudio · AudioTrack / IEC 61937 · GStreamer · WASAPI"]
    SubDec -->|"90 kHz PTS - DelayOffset"| SubUI["Native Caption Overlay"]
```

### Key Media, Subtitle, Cast & Network Design Decisions

1. **Hardware / Software Decode Switch & Off-Screen Video Suspension**:
   - Every platform exposes `decode_mode` (`"auto"`, `"hardware"`, `"software"`). On Apple, `"software"` routes progressive and interlaced frames through a CPU `VTDecompressionSession` (`kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder = false`) with a progressive passthrough flag in `MetalDeinterlaceEngine`. On Android, `MediaCodecList` partitions silicon-vendor `isHardwareAccelerated` codecs from `c2.android.*` / `OMX.google.*` software decoders. On Linux and Windows, GStreamer and Media Foundation switch between `VA-API`/`NVDEC`/`D3D11VA` hardware elements and `avdec_*`/`dav1ddec`/software MFTs.
   - When `background_play_offscreen` is enabled and a window/scene transitions off-screen (`ScenePhase` on Apple, `SurfaceHolder.surfaceDestroyed` on Android, `!gtk_widget_get_mapped` on Linux, `SIZE_MINIMIZED` on Windows), GPU video presentation is suspended while the audio clock continues uninterrupted, re-synchronizing cleanly on the next video keyframe upon foregrounding.
2. **Unified `90 kHz` Subtitle Timeline (`CEA-608`, `Teletext`, `DVB`, `WebVTT`, `SRT`)**:
   - [`subtitles.rs`](../crates/ferrite-media/src/subtitles.rs) normalizes embedded `ATSC A/53 GA94` CEA-608 SEI/OBU closed captions, `ETS 300 706` Hamming-decoded EBU Teletext subtitle pages, HLS `#EXT-X-MEDIA:TYPE=SUBTITLES` WebVTT segments (honoring `X-TIMESTAMP-MAP=MPEGTS:<ticks>,LOCAL:<clock>`), and external `.srt` files onto the same unwrapped `90 kHz` PTS clock, delivered over C-ABI JSON or zero-GC `JNI_EVENT_SUBTITLE = 6` `DirectByteBuffer` packets with user-adjustable millisecond lip-sync offset (`subtitle_delay_ms`).
3. **Dual-Stack IPv4/IPv6 Happy Eyeballs, SOCKS5/SOCKS5h & Smart Split-Proxy Routing**:
   - [`network.rs`](../crates/ferrite-core/src/network.rs) implements RFC 8305 Happy Eyeballs dual-stack connection racing (`180 ms` IPv6 head start), strict `ipv4_only` / `ipv6_only` socket policies (including multicast/SSM `UdpEndpoint::parse_with_family`), and RFC 1928/1929 `socks5://` + `socks5h://` (remote DNS) and HTTP `CONNECT` proxies.
   - `SmartRouter` probes candidate channel routes in parallel, tracks EWMA latency and failure penalties, automatically fails over across backup M3U/Xtream lines, and in `"smart"` proxy mode routes healthy CDNs directly while tunneling timed-out or geo-fenced (`HTTP 401/403/451`) upstreams through the proxy.
4. **Zero-Dependency AirPlay 2, DLNA `AVTransport:1` & Google Cast**:
   - [`cast.rs`](../crates/ferrite-core/src/cast.rs) combines IPv4/IPv6 SSDP `M-SEARCH` (DLNA `MediaRenderer:1` & DIAL `multiscreen-org:service:dial:1`) with multicast DNS-SD (`_googlecast._tcp.local.` & `_airplay._tcp.local.`), driving remote TVs via DLNA SOAP `AVTransport:1`/`RenderingControl:1`, AirPlay HTTP `/play`·`/rate`·`/stop`, Google Cast DIAL launch, and native Apple `AVRoutePickerView` AirPlay 2.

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

All v0.3 capabilities stay **100% zero-external-crate Rust** (`std` + OS system APIs only) and **100% free & open source** (`MITNC-1.0`, zero telemetry):

- **`crates/ferrite-media/`**:
  - `containers.rs`: 34 video / 18 audio / 15 subtitle extension registry, `.strm`/`.strmlnk` resolver (with Kodi pipe headers), `BDMV`/`VIDEO_TS` folder resolver, ISO/UDF detector, zero-dependency `EBML/MKV` & `ISO-BMFF/MP4` track/metadata/chapter parsers with Intro/Credits chapter matching.
  - `mpv_backend.rs`: IINA-style optional runtime `dlopen` / `LoadLibraryA` loader for `libmpv` (`MpvConfig`, `MpvRuntimeEngine`) — zero build-time linker dependencies.
  - `subtitles.rs` & `probe.rs`: Extended to all 15 subtitle formats (`ASS/SSA`, `MicroDVD`, `MPL2`, `SAMI`, `TMP`, `TTML`, `VobSub`, `PGS/SUP`, `DVDSub`, `XSUB`), OpenSubtitles 64-bit hash helper, and `.m2ts`/`.mkv`/`.webm`/`.mov`/`.avi`/`.wmv`/`.mxf`/`.ogv`/`.rmvb`/`.vob`/`.iso`/`.wtv` detection.
- **`crates/ferrite-core/`**:
  - `http_client.rs`: Pure-Rust HTTP/1.1 client over `connect_stream_with_policy` (`GET`/`POST`/`PUT`/`PROPFIND`, redirects, chunked, gzip) + `curl` HTTPS fallback respecting `NetworkPolicy`.
  - `sha256.rs`: Compact RFC 6234 SHA-256 implementation for salted parental PIN hashing.
  - `plugins.rs`: IINA-style `Info.json` cross-platform plugin manifest parser, 4 built-in free plugins (`opensubtitles`, `introdb`, `trakt`, `metadata-trailers`), `install_plugin_from_dir`, and `trigger_plugin_action`.
  - `enrichment.rs`: Filename parser, TMDB & zero-key Apple iTunes (with HD trailers) / TVMaze metadata lookup, OpenSubtitles search/download, `TheIntroDB.org` / `IntroDB.app` skip segments, and Trakt.tv scrobbling.
  - `media_servers.rs`: `Plex`, `Jellyfin`, and `Emby` scanners and 2-way watched/progress sync.
  - `vfs.rs`: Universal share scanner covering Local, SMB, NFS, SFTP, WebDAV, OpenList, DLNA `ContentDirectory:1`, FTP `PASV`, FTPS/FTPES, HTTP autoindex, Wi-Fi drives, Plex/Jellyfin/Emby, and 12 cloud services (`Dropbox`, `Google Drive`, `OneDrive`, `Box`, `pCloud`, `Yandex.Disk`, `MEGA`, `Aliyun Drive`, `123 Drive`, `115 Drive`, `Baidu NetDisk`, `GuangYaPan`), plus WebDAV `push_cloud_sync` / `pull_cloud_sync`.
  - `send_to_tv.rs`: Unified `:8765` HTML5 Drag-and-Drop Web Transfer Portal (`/api/upload`, `/api/import-m3u`, `/api/restore-backup`, `/api/play-now`, HTTP 206 Range local file streamer `/stream/<token>`) and UDP `:8766` `FERRITE_DISCOVER_V1` LAN peer discovery/handoff.
  - `library.rs`: Universal SQLite schema (`media_shares`, `media_items`, `media_items_fts`, `collections`, `collection_items`, `installed_plugins`), `list_tv_guide_grid`, shares/items/collections/plugins CRUD, salted SHA-256 parental PIN & `is_rating_allowed`, and `.ferritebackup.json` export/import.
- **`crates/ferrite-ffi/`**:
  - `universal_ffi.rs`, `universal_jni.rs`, and extended `ferrite.h` exposing `FerriteSendToTvHandle`, TV guide grid, backup/restore, cloud sync, library/shares/collections/enrichment/OpenSubtitles/skip segments/Trakt/parental PIN/plugins, and `ferrite_mpv_is_available`.
- **30-Tool MCP Catalog**: Preserves all 21 v0.2 tools and adds `library_list_shares`, `library_scan_share`, `library_list_items`, `collections_list`, `epg_tv_guide_grid`, `backup_export`, `send_to_tv_discover`, `plugins_list`, and `plugins_toggle`.
