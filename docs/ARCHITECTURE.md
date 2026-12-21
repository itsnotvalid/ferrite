# Ferrite — Clean-Room Cross-Platform Architecture

> **100% Clean-Room & Zero External Rust Crates**: Every Rust crate in **Ferrite** (`ferrite-core`, `ferrite-media`, `ferrite-ffi`, `ferrite-windows`, `ferrite-linux`) is implemented from public broadcast, container, colorimetry, and protocol specifications (`ISO/IEC 13818-1` MPEG-TS, `ISO/IEC 14496-3/10/15` AAC/AVC/HEVC, `AOMedia AV1`, `SMPTE ST 2084/2086/2094-40`, `ITU-R BT.2100`, `ATSC A/52`, `ETSI TS 103 190` AC-4, `RFC 7845` Opus, `RFC 8216bis` HLS, `RFC 3550` RTP, `RFC 1951/1952` GZIP/DEFLATE, and `MCP 2025-03-26`) using **zero third-party Cargo dependencies** (`std` + native OS system frameworks only).

---

## 1. Repository & Workspace Topology

```text
ferrite/
├── Cargo.toml                        # Zero-external-crate Rust workspace
├── LICENSE                           # MIT + NO CLAUDE License (MITNC-1.0)
├── README.md                         # Feature & build reference
├── docs/
│   └── ARCHITECTURE.md               # Cross-platform system & media pipeline architecture
├── crates/
│   ├── ferrite-core/                 # M3U/TXT/Xtream parsers, streaming .xml/.xml.gz EPG,
│   │                                 # 6-mode catch-up resolver, SQLite WAL+FTS5 store, MCP server
│   ├── ferrite-media/                # Stream prober, HLS HDR variant selector, RTP/UDP reorder,
│   │                                 # MPEG-TS & Enhanced FLV demuxers, H.264/HEVC/AV1 + 7-HDR
│   │                                 # normalizer, 15-codec audio framers, PI rate controller
│   └── ferrite-ffi/                  # Panic-safe C-ABI (`ferrite.h`) + zero-GC Android JNI bridge
├── apps/
│   ├── apple/                        # SwiftUI + CoreMedia/VideoToolbox/Metal (macOS 14+, iOS 17+, tvOS 17+)
│   ├── android/                      # Kotlin + Hardware MediaCodec/AudioTrack/ExoPlayer (Phone, Tablet & Android TV)
│   ├── windows/                      # Pure-Rust Win32 GUI + WinHTTP + Direct3D 11 (`D3D11VA`) / Media Foundation
│   └── linux/                        # Pure-Rust runtime-bound GTK 4 + libcurl + GStreamer VA-API/NVDEC/V4L2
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
        FC["ferrite-core<br/>M3U/TXT · Xtream API · Streaming XMLTV (.gz)<br/>6-Mode Catch-up · SQLite WAL + Dual FTS5<br/>Embedded MCP Server (:9876 / --mcp-stdio)"]
        FM["ferrite-media<br/>Byte Probe · HLS VIDEO-RANGE Selector · UDP/RTP Reorder<br/>MPEG-TS (188/192/204B) & Enhanced FLV Demuxers<br/>H.264 / HEVC / AV1 + 7 HDR Formats · 15 Audio Codecs<br/>Multi-Track PMT Switcher · PI Clock Controller"]
        FFI["ferrite-ffi<br/>C-ABI (ferrite.h) + DirectByteBuffer Android JNI"]
        FC --> FFI
        FM --> FFI
    end

    subgraph Apple["Apple Native Clients (macOS 14+, iOS/iPadOS 17+, tvOS 17+)"]
        ASW["SwiftUI Adaptive Views<br/>Split Workspace · Siri Remote 10-Foot UI · 2x2 Multi-View · LAN Drop"]
        ASBDL["AVSampleBufferDisplayLayer (EDR PQ/HLG/DV)<br/>+ Metal .rgba16Float 1080i Deinterlacer<br/>+ AVSampleBufferAudioRenderer (12 CoreAudio Codecs)"]
        AAVP["AVPlayer / AVPlayerViewController Fallback"]
        ASW --> ASBDL
        ASBDL -.->|"DRM / Encrypted HLS / Unsupported"| AAVP
    end

    subgraph Android["Android & Android TV (API 26..35)"]
        AKT["Adaptive Touch + 10-Foot Leanback D-Pad UI<br/>0-9 Numeric Zap · PiP · LAN Drop"]
        AMC["Hardware-Only MediaCodec (Surface + CTA-861.3 HDR / DV)<br/>+ AudioTrack / IEC 61937 HDMI Passthrough (Atmos/AC-4/DTS-HD/TrueHD)"]
        AEXO["AndroidX Media3 ExoPlayer Fallback"]
        AKT --> AMC
        AMC -.->|"DRM / Software-Only Codec / fMP4"| AEXO
    end

    subgraph Desktop["Native Rust Desktop Clients"]
        WIN["ferrite-windows (x86_64 & ARM64)<br/>Win32 Dark-Cinema GUI + WinHTTP + winsqlite3.dll<br/>D3D11VA Hardware MFTs -> MF Fallback"]
        LIN["ferrite-linux (x86_64 & arm64)<br/>GTK 4 (Wayland/X11) + libcurl + libsqlite3<br/>GStreamer appsrc + VA-API/NVDEC/V4L2 -> playbin3 Fallback"]
    end

    FFI -->|"Static XCFramework"| Apple
    FFI -->|"DirectByteBuffer JNI .so"| Android
    FC -->|"Direct Rust Workspace Crate"| WIN
    FM -->|"Direct Rust Workspace Crate"| WIN
    FC -->|"Direct Rust Workspace Crate"| LIN
    FM -->|"Direct Rust Workspace Crate"| LIN
```

---

## 3. Hybrid Media, 7-HDR & 15-Codec Audio Pipeline

```mermaid
flowchart LR
    In["Live Stream Bytes<br/>HTTP-TS · HLS · HTTP-FLV · UDP/RTP"] --> Probe["probe_stream()<br/>Stride & Magic Lock<br/>(Handles Disguised PNG/JPEG TS)"]
    Probe --> Demux["MpegTsDemuxer / FlvDemuxer<br/>PAT/PMT Multi-Audio Discovery<br/>33-bit PTS Unwrapper (26.5h Rollover)"]

    Demux -->|"Video PES / Tag"| VNorm["VideoBitstreamNormalizer<br/>H.264 · HEVC · AV1"]
    Demux -->|"Selected Audio PID / Tag"| ANorm["BroadcastAudioFramer<br/>15 Audio Formats"]

    VNorm --> HDR["HDR & Colorimetry Classifier<br/>VUI / AV1 color_config (BT.2020, PQ, HLG)<br/>SEI 137/144 ST 2086 + CTA-861.3<br/>SEI 147 DVB HLG · PMT 0xB0 / NAL 62 DOVI<br/>ITU-T T.35 HDR10+ / HDR Vivid / SL-HDR"]
    ANorm --> AudOut["NormalizedAudioFrame<br/>AAC-LC · HE-AAC v1/v2 (ADTS & LOAS/LATM)<br/>AC-3 · E-AC-3 · Dolby Atmos JOC · AC-4<br/>DTS · DTS-HD · TrueHD · FLAC · Opus · LPCM · MP2/MP3"]

    HDR --> HW["OS Hardware Video Plane + EDR/HDR Compositor"]
    AudOut --> AHW["OS Hardware Audio Decoder / HDMI Bitstream Passthrough"]
    HW <--> PI["LiveRateController (PI Loop)<br/>0.94x Cushion Fill -> 1.00x -> 1.03x Catch-Up"]
    AHW <--> PI
```

### Key Media Engine Design Decisions

1. **Zero-Copy Compressed Hardware Display Planes**:
   - On Apple platforms, progressive H.264, HEVC, Dolby Vision, and AV1 frames are wrapped directly into `CMSampleBuffer`s with `CMFormatDescription` colorimetry (`ITU_R_2020`, `SMPTE_ST_2084_PQ`, `ITU_R_2100_HLG`), 24-byte `MasteringDisplayColorVolume`, and 4-byte `ContentLightLevelInfo` extensions and enqueued onto `AVSampleBufferDisplayLayer` (`wantsExtendedDynamicRangeContent = true`).
   - Only `1080i` interlaced broadcast streams enter `VTDecompressionSession` → `CVMetalTextureCache` → `MetalDeinterlaceEngine`, which upgrades its pipeline to `.rgba16Float` with `.itur_2100_HLG` / `.itur_2100_PQ` colorspaces when decoding 10-bit HDR interlaced feeds.
2. **Zero-Allocation Android JNI Ring**:
   - [`jni_bridge.rs`](../crates/ferrite-ffi/src/jni_bridge.rs) packs video access units (Annex-B for H.264/HEVC/Dolby Vision, raw OBUs for AV1), packed CICP + 25-byte `CTA-861.3` `KEY_HDR_STATIC_INFO` descriptors, and audio frames + codec magic cookies into a single pre-allocated `2 MiB` `DirectByteBuffer` shared between Rust and Kotlin, avoiding per-packet byte-array allocations or GC pauses on budget TV sticks.
3. **Live Multi-Track PMT Switching Without Re-Buffering**:
   - [`MpegTsDemuxer`](../crates/ferrite-media/src/ts.rs) records every audio elementary stream in the PMT along with its ISO 639-2 language descriptor (`0x0A`) and registration/DVB audio descriptors (`AC-3`, `E-AC-3`, `AC-4`, `DTS`, `DTS-HD`, `Opus`, `fLaC`, `BSSD`). Calling `select_audio_track(idx)` atomically switches the active audio PID and resets `BroadcastAudioFramer` so the new `AudioFormat` event reconfigures downstream OS audio renderers mid-stream.

---

## 4. SQLite WAL + Dual FTS5 Catalog & Embedded MCP Bus

```mermaid
sequenceDiagram
    participant Agent as MCP Client (HTTP /mcp, /sse, or --mcp-stdio)
    participant MCP as ferrite-core::McpServer (Background Thread)
    participant DB as SQLite WAL + FTS5 (CatalogStore)
    participant UI as Native OS UI & Hybrid Player (250ms Tick / Main RunLoop)

    Agent->>MCP: tools/call (e.g. sources_add_m3u / channels_list / settings_update)
    MCP->>DB: Direct transactional SQL / FTS5 query
    MCP-->>UI: Enqueue McpUiCommand (e.g. ReloadCatalog, SetOptions, PlayChannel)
    MCP-->>Agent: JSON-RPC 2.0 CallToolResult

    loop Continuous Sync
        UI->>MCP:poll_commands_json() -> Apply playback, HDR, audio track, or catalog update
        UI->>MCP: update_player_status_json(McpPlayerSnapshot)
    end
```

- **Database Concurrency**: `CatalogStore` opens SQLite in `WAL` (`Write-Ahead Logging`) mode with `NORMAL` synchronous durability and foreign-key enforcement, enabling concurrent instant FTS5 reads from the UI thread while background threads stream XMLTV guides or execute MCP catalog mutations.
- **Bidirectional MCP Control**: Catalog, EPG, channel CRUD, and persistent settings tools mutate SQLite directly and notify the UI to refresh, while live playback commands (`play_channel`, `playback_control`, `set_audio`, `set_options` including `hdrPreference` and `audioTrackIndex`, and `play_catchup`) dispatch through a lock-protected command queue drained every `250 ms` by the active native OS player.
