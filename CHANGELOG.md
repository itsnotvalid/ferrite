# Changelog

All notable changes, release builds, and per-commit summaries for **Ferrite** (`io.ngjames.ferrite`) are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) paired with complete commit-level descriptions for every published build.

---

## [Unreleased]

- _No unreleased changes yet._

---

## [v0.3.0-pre.9] — 2026-12-23 (Pre-release)

**Tag:** `v0.3.0-pre.9` · **Compare:** [`v0.3.0-pre.8...v0.3.0-pre.9`](https://github.com/ngjames/ferrite/compare/v0.3.0-pre.8...v0.3.0-pre.9)

Thoroughly resolves Apple App Transport Security (ATS) `-1022` blocking on remote `http://` IPTV/HLS streams and adds a live macOS CFNetwork runtime verification suite in CI.

### Release Highlights

#### Apple ATS Fix (`apps/apple/Info.plist`, `apps/apple/project.yml`, `scripts/build-apple.sh`)
- **Removed Conflicting ATS Sibling Keys**: On macOS 10.12+ / iOS 10+ / tvOS 10+, Apple's App Transport Security **ignores `NSAllowsArbitraryLoads`** (defaulting back to `NO`) whenever `NSAllowsLocalNetworking` or `NSAllowsArbitraryLoadsForMedia` is also present in `NSAppTransportSecurity`. Removed those conflicting sibling keys across `Info.plist` and all 3 targets in `project.yml` so `NSAllowsArbitraryLoads: true` is the sole ATS key and actually takes effect for remote `http://` domains, IPv4/IPv6 literals, `URLSession`, and `AVFoundation` (while keeping the non-blocking 3.5-second unencrypted HTTP toast warning).
- **Build-Time Plist Guard (`scripts/build-apple.sh`)**: Added `plutil -lint` and an ATS key assertion on every packaged `Ferrite.app/Contents/Info.plist`.

#### Live macOS CFNetwork ATS Runtime Test & XCTest Enforcement
- **Live macOS ATS Functional Probe (`scripts/verify-macos-ats.sh`, `.github/workflows/ci.yml`)**: Runs on `macos-26` CI against real `.app` bundles: verifies a negative-control bundle with `NSAllowsArbitraryLoads + NSAllowsLocalNetworking` IS rejected with `-1022` (`NSURLErrorAppTransportSecurityRequiresSecureConnection`), and verifies a bundle using the production `apps/apple/Info.plist` permits remote HTTP domains, remote HTTP IPv4 literals, and local HTTP M3U8 servers (`HTTP 200 OK`) with zero `-1022` errors.
- **Strict XCTest ATS Policy Guard (`SecurityAuditTests.swift`)**: Enforces `Array(ats.keys) == ["NSAllowsArbitraryLoads"]` on `Info.plist` and checks all 3 targets in `project.yml` so conflicting ATS sibling keys can never regress.

---

## [v0.3.0-pre.8] — 2026-12-23 (Pre-release)

**Tag:** `v0.3.0-pre.8` · **Compare:** [`v0.3.0-pre.7...v0.3.0-pre.8`](https://github.com/ngjames/ferrite/compare/v0.3.0-pre.7...v0.3.0-pre.8)

Adopts macOS 26 native **Liquid Glass unified toolbar** chrome with draggable glass window surfaces across macOS, Linux, and Windows; implements native pure-Rust **HLS external audio rendition (`#EXT-X-MEDIA:TYPE=AUDIO`)** playback (eliminating `hls_external_audio` fallbacks across fMP4, MPEG-TS, and RFC 8216 packed audio); and resolves Apple App Transport Security (ATS) HTTP blocking with a non-blocking auto-dismissing unencrypted HTTP toast notice.

### Release Highlights

#### Native Liquid Glass Upper Bar & Cross-OS Top-Bar Window Dragging
- **macOS Native Liquid Glass Unified Toolbar (`FerriteApp.swift`, `MainWorkspaceView.swift`, `LiquidGlassDesign.swift`, `UniversalModels.swift`)**: Adopted `.windowStyle(.titleBar)` + `.windowToolbarStyle(.unified(showsTitle: false))`, moved workspace navigation into SwiftUI `.toolbar` (`ToolbarItem(placement: .principal)` segmented `Picker` with macOS 26's draggable Liquid Glass selection lens, leading `.navigation` sidebar toggle, and trailing `.primaryAction` Live TV actions), and added `MacWindowChromePolicy` / `MacWindowChromeConfigurator` (`titleVisibility = .hidden`, `titlebarAppearsTransparent = true`, `.fullSizeContentView`, `isMovableByWindowBackground = !isFullscreen`, `.unified` toolbar style) so dragging the glass upper bar moves the window smoothly.
- **Linux & Windows Top-Bar Dragging (`apps/linux/src/gtk_ui.rs`, `apps/windows/src/win32_ui.rs`)**: Wrapped the GTK4 top workspace bar in dynamically loaded `GtkWindowHandle` on Linux (Wayland & X11) and forwarded empty top-bar clicks to `WM_NCLBUTTONDOWN` (`HTCAPTION`) on Windows.

#### Native Rust HLS External Audio Renditions (`hls_external_audio` Fix)
- **HLS Audio Rendition Parsing (`crates/ferrite-media/src/hls.rs`)**: Added `HlsAudioRendition` and `parse_hls_audio_renditions`, resolving `#EXT-X-MEDIA:TYPE=AUDIO` (`DEFAULT=YES` > `AUTOSELECT=YES` > playlist order) into `HlsVariant.audio_group` and `HlsVariant.audio_uri`.
- **Dual-Rendition Rust Demuxer (`crates/ferrite-media/src/pipeline.rs`)**: Added `ExternalAudioState` inside `TsMediaSession` (`set_external_audio_fmp4_init`, `notify_external_audio_segment`, `push_external_audio_chunk`, `flush_external_audio`) supporting **CMAF/fMP4 audio**, **MPEG-TS audio**, and **RFC 8216 §3.4 Packed Audio** (parsing ID3v2 `PRIV` `com.apple.streaming.transportStreamTimestamp` `90 kHz` timestamps followed by ADTS AAC, AC-3, E-AC-3, MP2/MP3, or LOAS/LATM) on the shared `90 kHz` timeline.
- **C-ABI, JNI & All 4 Platform HLS Drivers (`crates/ferrite-ffi/`, `RustSampleBufferEngine.swift`, `FerriteCodecEngine.kt`, `gst_media.rs`, `win32_media.rs`)**: Updated `hls_variant_json` to return `audioUri` instead of `hls_external_audio` fallback, exported 4 new C-ABI and JNI external-audio functions, and wired companion external-audio HLS fetchers (with dedicated audio headroom pacing on Apple and clean cancellation across all OSes).

#### Apple ATS & Android HTTP Stream Compatibility + Auto-Dismissing HTTP Toast
- **Unblocked HTTP IPTV/HLS Streams (`apps/apple/Info.plist`, `apps/apple/project.yml`, `apps/android/app/src/main/res/xml/network_security_config.xml`)**: Enabled `NSAllowsArbitraryLoads` and `NSAllowsArbitraryLoadsInMedia` alongside `NSAllowsLocalNetworking` across macOS, iOS/iPadOS, and tvOS (and `cleartextTrafficPermitted="true"` on Android) so standard `http://` IPTV feeds and HLS segments load without OS transport rejection.
- **Non-Blocking Auto-Dismissing Unencrypted HTTP Pop-up (`AppViewModel.swift`, `HybridPlayerCoordinator.swift`, `MainWorkspaceView.swift`, `TvOSLivingRoomView.swift`)**: Added a compact, floating Liquid Glass toast banner (`.allowsHitTesting(false)`) that appears for 3.5 seconds and auto-dismisses whenever an unencrypted `http://` stream, playlist, Xtream server, or EPG feed is used—never rejecting playback.

#### Verification & New Tests
- Added Rust integration tests (`hls_external_audio_rendition_selection_and_packed_id3_adts_demux`, `hls_external_audio_fmp4_and_video_fmp4_dual_rendition_session`), C-ABI smoke tests (`c_abi_smoke.c`), Android Kotlin JNI tests (`NativeBridgeJniTest.kt`), and Apple XCTest coverage (`SecurityAuditTests.swift`) for `MacWindowChromePolicy`, ATS `Info.plist` keys, and auto-dismissing HTTP toasts.

---

## [v0.3.0-pre.7] — 2026-12-23 (Pre-release)

**Tag:** `v0.3.0-pre.7` · **Compare:** [`v0.3.0-pre.6...v0.3.0-pre.7`](https://github.com/ngjames/ferrite/compare/v0.3.0-pre.6...v0.3.0-pre.7)

Comprehensive security & bug-audit hardening across the Rust core (`ferrite-core`, `ferrite-media`, `ferrite-ffi`) and all four native client codebases (Apple, Android, Linux, Windows), plus a new OS/platform-sorted direct download matrix in `README.md`.

### Release Highlights

#### Rust Core Security & Networking (`crates/ferrite-core`)
- **SSRF & Cloud-Sync Authority Parser Fix (`network.rs`, `plugins.rs`, `vfs.rs`, `http_client.rs`)**: Fixed `ParsedHttpUrl::parse` to terminate authority at the earliest of `'/'`, `'?'`, or `'#'` and pass the canonical URL inside curl's `0o600` config file with `-g` (`--globoff`), eliminating `?@` / `#@` parser discrepancies, URL argv secret exposure, and curl URL globbing; expanded `is_blocked_webhook_ip` to block `0.0.0.0/8`, `198.18.0.0/15`, IPv4-compatible IPv6 (`::x.x.x.x`), and NAT64 (`64:ff9b::/96`).
- **Proxy, Cast & Send-to-TV Hardening (`network.rs`, `cast.rs`, `send_to_tv.rs`)**: Refused plaintext `Proxy-Authorization` transmission on `https://` proxies over raw TCP and required `\r\n\r\n` within 8 KB; enforced same-origin `http(s)://` validation on SSDP DIAL `Application-URL` headers; added write timeouts, bounded command queues, `subtitleUrl` validation, and CSRF token retrieval in `push_payload_to_tv`.
- **MCP Server DoS & Concurrency Hardening (`mcp.rs`, `json.rs`, `library.rs`, `sys_metrics.rs`)**: Capped JSON-RPC batches (64 items / 16 MiB), replaced upfront `Content-Length` pre-allocation with incremental reads, synchronized SSE client sockets with per-client `Mutex` + 2 s timeouts, fixed IPv6 stdio host bracketing + response read caps, rejected `NaN`/`Infinity` floats in JSON settings, redacted query-embedded API tokens (`api_key`, `X-Plex-Token`) in redacted backups and MCP `library_list_items`, expanded the backup restore security blocklist (`noProxy`, `regenerateMcpAuthToken`, `mcpPort`, `sendToTvPort`), and fixed the 32-bit `sysconf` FFI ABI (`c_long`).

#### Rust Media Core & JNI (`crates/ferrite-media`, `crates/ferrite-ffi`)
- **fMP4, HLS, Subtitle & AV1 Fixes (`fmp4.rs`, `hls.rs`, `subtitles.rs`, `video.rs`)**: Bounded `esds` descriptor recursion depth (`<= 8`) to prevent stack-overflow crashes; capped sample sizes and active buffers during progressive `mdat` streaming; handled `size32 == 0` unbounded streaming `mdat` boxes; fixed Opus `dOps` big-endian → RFC 7845 little-endian `OpusHead` conversion; fixed 32-bit integer overflows in AVCC NAL scanners and AV1 LEB128; rejected non-finite HLS floats and fixed protocol-relative `//host/...` resolution; added checked timestamp arithmetic and CEA-608 line length caps.
- **Android JNI Fixes (`jni_bridge.rs`)**: Partitioned multi-SPS/PPS H.264 parameter sets by NAL type (`7` → `csd-0`, `8` → `csd-1`), fixed 32-bit `write_avcc_as_annex_b` bounds checks, and wrapped the JNI UDP worker in `catch_unwind`.

#### Native Platform Clients (`apps/apple`, `apps/android`, `apps/linux`, `apps/windows`)
- **Apple (`MetalDeinterlaceEngine.swift`, `RustSampleBufferEngine.swift`, `HybridPlayerCoordinator.swift`, `AppViewModel.swift`, `RustCatalogBridge.swift`)**: Eliminated `renderLock` self-deadlock and AB-BA deadlock in `MetalDeinterlaceEngine`; broke the permanent `URLSession` retain cycle via a weak delegate proxy; added `sessionGeneration` guards against stale HLS/subtitle tasks + ephemeral subtitle session invalidation; fixed Metal discontinuity freezes, main-thread EDR updates, failover on blocked fallback, stale VOD state in `playCatchup`, and `http(s)://` validation on playlist refresh & MCP catch-up.
- **Android (`FerriteCodecEngine.kt`, `MainActivity.kt`, `HybridAndroidPlayer.kt`, `LanDropServer.kt`)**: Fixed `stop()` JNI use-after-free and reaper races (disconnecting active `HttpURLConnection`, stopping `AudioTrack`, locking `sessionHandle`, releasing snapshotted old codecs only); fixed hardware `MediaCodec`/`AudioTrack` error leaks and `LanDropServer` thread pool leaks; fixed local video picker OOM (`readBytes()` → 64-byte `#EXTM3U` peek); reordered `onDestroy()` to cancel coroutines and shut down `probeExecutor` before `catalog.close()`; offloaded VOD progress writes off the UI thread; marked copied MCP Bearer tokens sensitive (`EXTRA_IS_SENSITIVE`).
- **Linux (`gst_media.rs`, `curl_net.rs`, `gtk_ui.rs`)**: Fixed the permanent pause/stop deadlock caused by `appsrc block=true`; initialized `curl_global_init` and enabled `CURLOPT_FAILONERROR` so Smart Split-Proxy retries properly on `401`/`403`/`451`; percent-encoded local `file://` URIs; removed the GLib `g_timeout_add` source ID on GTK4 shutdown to prevent UAF.
- **Windows (`win32_media.rs`, `win32_ui.rs`)**: Closed NTLMv2 credential-coercion bypasses (`file://host/...`, `\\?\UNC\...`, secondary failover routes, and `pre_resolve_hls_url`) and added `KillTimer(hwnd, 1)` on `WM_DESTROY`.

#### Documentation
- **README Direct Download Matrix (`README.md`)**: Added an OS/platform-sorted direct download section (`Apple`, `Windows`, `Linux`, `Android & Android TV`) linking directly to the latest build artifacts.

---

## [v0.3.0-pre.6] — 2026-12-23 (Pre-release)

**Tag:** `v0.3.0-pre.6` · **Compare:** [`v0.3.0-pre.5...v0.3.0-pre.6`](https://github.com/ngjames/ferrite/compare/v0.3.0-pre.5...v0.3.0-pre.6)

Fixes the burst-download → stall → stop playback cycle in the Rust media core across fMP4 HLS, TS HLS, HTTP-TS, HTTP-FLV, and UDP/RTP on all platforms; adds progressive CMAF `mdat` streaming and missing-`tfdt` DTS continuity; validates fragmented HLS startup and Media Foundation codec reporting; converts the JNI test harness from Java to Kotlin (`NativeBridgeJniTest.kt`, zero `.java` files remaining); and upgrades GitHub Actions CI with `threeal/cache-action@v1.0.0` in a 3-stage test-before-package pipeline.

### Release Highlights

#### Rust Media Core & Cross-Platform Buffering / Pacing Fixes
- **Progressive CMAF / fMP4 Demuxing (`crates/ferrite-media/src/fmp4.rs`)**: Stream samples incrementally as `mdat` network chunks arrive instead of buffering multi-megabyte `mdat` boxes before emitting frame 1; account for intervening boxes (`free`/`skip`/`emsg`) between `moof` and `mdat`; preserve per-track DTS continuity when encoders omit `tfdt`; added regression test `fmp4_streams_samples_progressively_before_mdat_completes_and_preserves_dts_without_tfdt`.
- **Fragmented HLS Validation & Windows MF Diagnostics (`d601229`, `51d6b90`)**: Validate `#EXT-X-MAP` init segments (`set_fmp4_init`), reject unsupported byte-range / external-audio / changing-map layouts cleanly before advancing the live window, and stop guessing Windows Media Foundation codec/acceleration capabilities when unavailable.
- **Apple Pull-Driven Queues & Chunked HTTP/2 HLS (`apps/apple/Sources/Ferrite/Player/RustSampleBufferEngine.swift`)**: Replaced drop-on-full `enqueue` calls with pull-driven FIFO sample queues (`requestMediaDataWhenReady`), prebuffer + underrun rebuffering clock protection, discontinuity barriers, HLS-safe `1.00x` sawtooth rate pacing, persistent keep-alive `ChunkedHLSClient` (eliminating per-byte `AsyncBytes` overhead), HLS/TCP flow-control backpressure, and RFC 8216 poll-start manifest reload timing.
- **Android Non-Dropping Queues & Backpressure (`FerriteCodecEngine.kt`, `crates/ferrite-ffi/src/jni_bridge.rs`)**: Added network buffer high-water backpressure, non-dropping deferred `MediaCodec` queues, blocking `AudioTrack` PCM writes with 4× buffer headroom, pause/stall clock re-anchoring, HLS-safe rate pacing, and a 4096-packet JNI queue protecting format/fallback control packets.
- **Linux & Windows Streaming Pacing (`apps/linux/src/gst_media.rs`, `apps/windows/src/win32_media.rs`)**: Stamped real rebased PTS/DTS onto GStreamer `GstBuffer`s with `do-timestamp=false block=true` and 8-second per-branch queues on Linux; switched Linux & Windows HLS loops to progressive chunk streaming (`http_stream_chunks_with_policy`) with poll-start reload pacing.

#### Testing & CI Workflow
- **Pure-Kotlin Android JNI Verification (`apps/android/app/src/test/java/io/ngjames/ferrite/NativeBridgeJniTest.kt`)**: Replaced `crates/ferrite-ffi/tests/NativeBridge.java` with a Kotlin JUnit suite testing the production `NativeBridge` object directly against `libferrite_ffi.so` via Gradle `testDebugUnitTest`, removing the last `.java` file from the repository.
- **Cached 3-Stage CI Pipeline (`.github/workflows/ci.yml`)**: Integrated `threeal/cache-action@v1.0.0` across all runners (`core-tests`, `linux-packages x86_64/arm64`, `windows-packages`, `apple-packages`, `android-packages`) and rearranged jobs into Stage 1 fast Core gate → Stage 2 parallel OS tests-before-packaging → Stage 3 tagged pre-release publication.

---

## [v0.3.0-pre.5] — 2026-12-22 (Pre-release)

**Tag:** `v0.3.0-pre.5` · **Compare:** [`v0.3.0-pre.4...v0.3.0-pre.5`](https://github.com/ngjames/ferrite/compare/v0.3.0-pre.4...v0.3.0-pre.5)

Native pure-Rust **CMAF / fMP4 HLS** demuxer (eliminating `fmp4_hls` fallback), native **Apple OS 26 Liquid Glass** (`GlassEffectContainer`, `Glass.regular` / `Glass.clear`, `glassEffectID`, `.buttonStyle(.glass)` built with Xcode 26 / `macos-26` SDK), native **iPadOS** `.sidebarAdaptable` floating tab bar UI, restored **Live Feed** add/edit/sync/remove controls, reachable scrollable top navigation tabs (fixing Settings access from Live TV), **Right-Click / Long-Press Copy Stream Link** menus, **3-second idle HUD auto-fade**, **960×600 non-stretching M3U8 player viewports**, and platform-HIG transition animations.

### Release Highlights

#### Media Engine (`ferrite-media`, `ferrite-ffi`, All Platforms)
- **Pure-Rust CMAF / fMP4 HLS Demuxer (`crates/ferrite-media/src/fmp4.rs`)**: Implemented streaming ISO-BMFF (`ftyp`/`moov`/`avcC`/`hvcC`/`av1C`/`esds`/`dac3`/`dec3`/`dOps`/`colr`/`mdcv`/`clli` + `moof`/`mdat`) demuxing directly inside `TsMediaSession`; parsed `#EXT-X-MAP:URI="..."` into `initMapUri` across `ferrite-media`, `ferrite-ffi`, Apple, Android, Linux, and Windows so modern CMAF fMP4 HLS broadcasts decode natively on Rust + hardware decoders without falling back (`fmp4_hls`).
- **Rust-Core Playback Retention & Streaming HLS**: Stopped bypassing Rust-core for `.m3u8`/`.ts`/`.flv`/UDP streams in the Video tab on Apple & Android; tracked final redirected HLS manifest URLs (`mResp.url` / `conn.url`) for relative segment resolution; switched HLS segment fetching from full-segment buffering to 32 KiB incremental streaming (`URLSession.bytes` / `streamSegmentToSession`); raised startup watchdog from `3.5s`/`3.8s` to `10s`.

#### Apple Native Liquid Glass & iPadOS UI
- **Native Apple Liquid Glass (`macos-26` / Xcode 26 SDK)**: Upgraded CI to `macos-26` so `#if compiler(>=6.2)` compiles native `.glassEffect(.regular / .clear, in:)`, `GlassEffectContainer` (`LiquidGlassGroup`), `.glassEffectID`, and `.buttonStyle(.glass)` into shipped macOS/iOS/iPadOS/tvOS binaries; applied `Glass.clear` over floating video HUDs per Apple HIG.
- **Native iPadOS UI**: Added iPadOS 18+/26+ `TabView` with `.tabViewStyle(.sidebarAdaptable)` (floating Liquid Glass top tab bar morphing into a collapsible sidebar), `.hoverEffect(.highlight)` pointer hover, and adaptive Split View / Stage Manager layout.

#### Live TV UX, Context Menus, Idle HUD Fade & Minimum Window Layout
- **Live Feeds Add / Edit / Sync / Remove & Reachable Settings Tab**: Always display the **Live Feeds** sidebar section with **+ Add Feed**, **Edit Feed** sheet (rename, change M3U/M3U8 & EPG URLs, re-sync in place), **Sync**, and **Remove** controls; made the top Liquid Glass tab bar horizontally scrollable so **Settings** and all 7 tabs remain clickable even at `960×600`.
- **Right-Click / Long-Press Copy Stream Link**: Added Live TV channel `.contextMenu` on Apple (Copy Stream Link, Play, Multi-View, Favorites, Edit Live Feed), long-press menu on Android, and Copy Link button on Linux.
- **3-Second Idle Player HUD Auto-Fade & Non-Stretching `960×600` Viewport**: Added 3s mouse/touch/remote idle fade-out on Apple, Android, and Windows fullscreen; moved Apple player HUDs into non-expanding `.overlay` containers over `.clipped()` video stages with horizontally scrollable control decks, and wrapped Linux GTK 4 control bars in horizontal `GtkScrolledWindow`s.
- **Platform-HIG Transition Animations**: Added Apple fluid spring tab/fullscreen transitions with morphing active tab capsule, Material 3 Expressive spring transitions on Android, and responsive UI feedback.

---

## [v0.3.0-pre.4] — 2026-12-22 (Pre-release)

**Tag:** `v0.3.0-pre.4` · **Compare:** [`v0.3.0-pre.3...v0.3.0-pre.4`](https://github.com/ngjames/ferrite/compare/v0.3.0-pre.3...v0.3.0-pre.4)

Platform-native Human Interface Guidelines UI revamp (**Apple Liquid Glass**, **Windows WinUI 3 / Fluent 2**, **Android Material Design 3 Expressive**, **Linux GTK 4 Adwaita**), dedicated **Video** playback tab with full VOD transport controls, M3U8 filter chips & variant resolution control (`Auto` default), Media Library single/bulk deletion, resizable sidebars, responsive width-clamped Settings (`960×600` desktop minimum window size), explicit **Full Screen / Exit Full Screen** controls, compact line-wrapping local **Playback Statistics** (`Incoming Codec` + `Playback Format`, strictly 100% local on-device stream inspection with zero user statistics collection), and expanded cross-platform unit & integration test suites.

### Release Highlights

#### Platform-Specific HIG UI Revamp
- **Apple (`macOS 14+`, `iOS/iPadOS 17+`, `tvOS 17+` — Liquid Glass Design)**: Added `LiquidGlassDesign.swift` with native Xcode 16+ `.glassEffect` / `GlassEffectContainer` support (`#if compiler(>=6.2)`) and multi-layer refractive material + specular highlight fallbacks on macOS 14 / iOS 17 / tvOS 17; redesigned workspace navigation, floating VOD transport bar, filter pills, and grouped Preferences cards to follow Apple Human Interface Guidelines.
- **Windows (`Windows 10 / 11` `x86_64` & `ARM64` — WinUI 3 / Fluent 2)**: Enabled DWM Mica backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`) and Windows 11 rounded corners (`DWMWA_WINDOW_CORNER_PREFERENCE`), Fluent 2 elevation tokens (`WinThemePalette`), `3px` active navigation pill indicators, rounded cards and toggle switches, native `GetOpenFileNameW` file picker (including `.m3u8`/`.m3u`), and Segoe UI Variable typography.
- **Android & Android TV (`API 26–35` — Material Design 3 Expressive)**: Rebuilt `MainActivity.kt` around Material 3 Expressive dynamic tonal containers (`system_accent1_*` / `system_neutral*` on Android 12+ with curated Dark Cinema, AMOLED Black, and Light palettes), `28dp`/`20dp`/stadium pill geometry, `OvershootInterpolator` spring transitions, and an embedded 7-tab workspace (`Live TV`, `Video`, `Library`, `TV Guide`, `Shares`, `Plugins`, `Settings`).
- **Linux (`Wayland` & `X11` — GTK 4 Adwaita Parity)**: Upgraded `gtk_ui.rs` and `gst_media.rs` with dual `GtkPaned` splitters, 7-tab workspace parity, inline `gtk4paintablesink` binding for `playbin3`/`playbin` VOD playback, and a GTK `< 4.12` CSS loader fallback (`gtk_css_provider_load_from_data` when `gtk_css_provider_load_from_string` is absent).

#### Added
- **Dedicated `Video` Tab & Full VOD Playback Controls (All Platforms)**: Separated file, Media Library, network share, catch-up archive, and Send-to-TV video playback out of `Live TV` into a dedicated **Video** workspace tab equipped with an interactive timeline seek scrubber, elapsed/total duration clock, `-10s` / `+10s` skip controls, playback speed selector (`0.5×`–`2.0×`), Play/Pause, Stop, audio/subtitle selectors, M3U8 resolution picker, and automatic watch-progress persistence.
- **M3U8 / HLS Variant Resolution Control (`Auto` Default)**: Added `HlsResolutionOption`, `list_hls_resolutions`, and `select_best_variant_with_options` in `ferrite-media`, persisted `hlsMaxHeight` (`0` = `Auto` default, plus discovered stream rungs / `2160p`, `1440p`, `1080p`, `720p`, `480p`, `360p`) in `CatalogStore` (`AppSettings`), exposed `ferrite_hls_parse_variants_json` and `ferrite_hls_session_ingest_with_options_json` across C-ABI and JNI, wired Media3 `TrackSelectionParameters` on Android and `AVPlayerItem.preferredMaximumResolution` on Apple, and added MCP `playback_set_hls_resolution`.
- **M3U8 Filter Chips & VFS `.m3u8` Recognition**: Added `PLAYLIST_EXTENSIONS` (`m3u`, `m3u8`) in `ferrite-media/src/containers.rs`, VFS `.m3u8`/`.m3u` indexing in `ferrite-core/src/vfs.rs`, `classify_stream_protocol` + `matches_stream_protocol_filter` + `CatalogStore::list_channels_filtered` (`ferrite_store_list_channels_filtered_json` / `nativeStoreListChannelsFilteredJson`), file-picker `.m3u8` filters, and `All` / `M3U8` / `TS` / `UDP` / `Catch-up` filter chips across Live TV and Library views.
- **Media Library Delete & Clear Options**: Added `delete_media_item` (single item delete), `clear_media_items` (bulk clear all or per-share), and `remove_collection_item` across `ferrite-core`, C-ABI, JNI, MCP (`library_delete_item`, `library_clear_items`), and all platform Library/Share UIs.
- **Resizable Sidebars**: Added draggable sidebar/rail splitters clamped to `160..=520 px` (`240 px` default) and persisted via `sidebarWidth` across sessions on macOS, iPadOS, Windows, Linux (`GtkPaned`), and Android tablets/landscape.
- **Incoming Codec & Playback Format in Compact Statistics Pane (Zero User Data Collection)**: Added `StreamFormatStats` (`describe_stream_and_playback_formats`, `TsMediaSession::format_stats`, `ferrite_media_session_format_stats_json`, `nativeSessionFormatStatsJson`) surfacing live **Incoming Codec** (video + audio stream codecs) and **Playback Format** (decoded pixel/HDR surface + PCM/IEC 61937 audio output format) purely locally in memory—with zero user analytics or data collection.

#### Fixed
- **Compact, Content-Hugging, Line-Wrapping Playback Statistics Overlay**: Replaced full-width / rigid statistics overlays (including Linux's `100%`-width `stage_col` label) with a compact top-right floating overlay (`<= 316–345 px` / `<= 44` columns) that hugs its content and wraps long codec/format descriptors cleanly without occluding the video frame.
- **Responsive Width-Clamped Settings & `960×600` Minimum Desktop Window Size**: Clamped and centered Settings/Preferences views (`<= 740–920 px`) so controls no longer stretch across `100%` of ultrawide windows or cram into narrow sidebars, and enforced a `960×600` minimum window size across macOS (`FerriteApp.swift`), Windows (`WM_GETMINMAXINFO`), and Linux (`gtk_widget_set_size_request`).
- **Explicit `Full Screen` & `Exit Full Screen` Controls**: Decoupled player chrome fullscreen from OS/window-manager maximize/fullscreen events (`NSWindow.didEnterFullScreenNotification` on macOS, `notify::fullscreened` on Linux) and provided explicit **Full Screen** and floating **Exit Full Screen** buttons across all platforms.
- **HLS Variant & FTS5 Consistency Fixes**: Fixed VP9 Profile 2 (`vp09`) HDR10 variant eligibility and audio-only variant exclusion in `ferrite-media/src/hls.rs`; purged `media_items_fts` and `collection_items` rows on media/share deletion in `ferrite-core/src/library.rs`; added `#KODIPROP` and Kodi pipe-header (`|User-Agent=...&Referer=...`) parsing in `playlist.rs`; and preserved primary SONAME `dlerror()` diagnostics in `apps/linux/src/dl.rs`.

#### Tests & CI
- Added `crates/ferrite-core/tests/ui_revamp_and_vod_integration_tests.rs` and `crates/ferrite-media/tests/hls_resolution_and_format_stats_tests.rs`, expanded `apps/windows/src/state.rs`, `apps/linux/src/{dl,gst_media,gtk_ui}.rs`, `crates/ferrite-ffi/tests/c_abi_smoke.c`, `crates/ferrite-ffi/tests/NativeBridge.java`, `apps/apple/Tests/FerriteSecurityTests/SecurityAuditTests.swift`, and `apps/android/app/src/test/java/io/ngjames/ferrite/SecurityAuditTests.kt`.
- **Multi-OS GitHub Actions Test Matrix (`.github/workflows/ci.yml`, `apps/apple/Package.swift`)**: Wired unit tests (`--lib --bins`), integration tests (`--tests` + opt-in `vvc,patent-hdr` codecs), and platform functional tests (`c_abi_smoke.c`, `NativeBridge.java` JVM JNI, `swift test` `FerriteSecurityTests` on macOS, and Gradle `testDebugUnitTest` `SecurityAuditTests.kt` on Android) across Core Rust and every OS runner (`Linux x86_64/arm64`, `Windows x86_64/ARM64`, `Apple macOS/iOS/tvOS`, and `Android & Android TV`), plus guarded `.listStyle(.sidebar)` for tvOS (`MainWorkspaceView.swift`).

---

## [v0.3.0-pre.3] — 2026-12-22 (Pre-release)

**Tag:** `v0.3.0-pre.3` · **Compare:** [`v0.3.0-pre.2...v0.3.0-pre.3`](https://github.com/ngjames/ferrite/compare/v0.3.0-pre.2...v0.3.0-pre.3)

Deep security audit remediation, standard RustCrypto/CSPRNG migration, DNS-pinned SSRF protection, default-on MCP authentication with legacy install migration, atomic file/SSE locking, cross-platform transport hardening, and expanded security regression test suites.

### Release Highlights

#### Security & Cryptography
- **Standard RustCrypto & OS CSPRNG (`ferrite-core`)**: Replaced hand-rolled HMAC, PBKDF2, constant-time equality, and salt RNG with audited `hmac`, `pbkdf2`, `subtle`, and `getrandom` crates; upgraded parental PIN hashing to `100,000`-iteration PBKDF2-HMAC-SHA256 with automatic legacy SHA-256 rehash-on-verify and brute-force attempt lockout.
- **Default-On MCP Bearer Auth & Legacy Migration (`ferrite-core`)**: Enabled `mcp_auth_enabled = true` by default with a one-time migration upgrading existing installs, redacted secrets in MCP `backup_export`, and enforced concurrent SSE client limits (`8`) atomically with proper HTTP `503` headers.
- **DNS-Pinned Webhook SSRF Protection & Redirect Hardening (`ferrite-core`, `apps/windows`)**: Resolved and pinned plugin webhook IP addresses before dispatch while disabling redirects and blocking RFC 1918/CGNAT/ULA/IPv4-mapped IPv6/loopback targets; switched cross-origin redirect header filtering to an explicit allow-list; blocked HTTPS→HTTP downgrades; shared core redirect validation with Windows `win32_net.rs`.
- **Curl Config & Subprocess Safety (`ferrite-core`)**: Created private `0600` curl `-K` config files atomically with `create_new` and unpredictable filenames, rejected control-character injection, capped response reads (`32 MiB`), and drained `stderr` concurrently to prevent pipe deadlocks.
- **Send-to-TV & Transport Hardening (`ferrite-core`, `ferrite-media`, `ferrite-ffi`)**: Created Send-to-TV inbox uploads atomically via `create_new` with extension allow-list, `256 MiB` quota, constant-time CSRF on all mutating endpoints (including `/api/play-now`), and `416` on empty Range requests; blocked `libmpv` pseudo-protocols (`edl://`, `av://`, `fd://`, `-` prefix), remote HLS → `file://` transitions, and silent SSM→ASM fallback; enforced HTTPS for non-loopback WebDAV Cloud Sync, OpenSubtitles direct downloads, and default Xtream base URLs; preserved 64-bit `JsonValue` integers and guarded non-finite JSON numbers; added `sqlite3_busy_timeout(5000)` and JNI UTF-16 `Drop` guards.
- **Native Client & CI Hardening**: Added Android `network_security_config.xml`, opt-in release/debug signing config, `LanDropServer` thread pool/HTML escaping/SSRF validation, and deferred native teardown reaper; hardened Apple ATS (`NSAllowsLocalNetworking`), concealed/expiring MCP clipboard copies, ESDS cookie bounds, `LanRemoteImportServer` strict `Content-Length`/HTML escaping, and hardened runtime signing support; added `32 MiB` HTTP caps on Linux/Windows, `RTLD_LOCAL` on Linux, `runasoriginaluser` on Windows installer, and least-privilege `contents: read` CI permissions.

#### Documentation & Tests
- Added comprehensive security regression test suites across `crates/ferrite-core/tests/security_audit_tests.rs`, `crates/ferrite-media/tests/security_audit_tests.rs`, `apps/android/app/src/test/java/io/ngjames/ferrite/SecurityAuditTests.kt`, and `apps/apple/Tests/FerriteSecurityTests/SecurityAuditTests.swift`.
- Aligned `README.md` and `CHANGELOG.md` license wording with `MITNC-1.0` (source-available, non-commercial).

### Commits in `v0.3.0-pre.3`

- **`bf4c1d4`** *(2026-12-22)* — `chore: update Cargo.lock for hmac, pbkdf2, subtle, and getrandom`
  - Locked dependency resolution for the four pure-Rust cryptography crates added in `5925ac6`.
- **`348524d`** *(2026-12-22)* — `docs: align README and CHANGELOG license wording with MITNC-1.0`
  - Updated license phrasing across `README.md` and `CHANGELOG.md` to accurately reflect `MITNC-1.0` non-commercial source-available terms.
- **`47cd390`** *(2026-12-22)* — `fix(core): drain curl stderr concurrently and guard non-finite JSON numbers`
  - Spawned a background reader thread for curl `stderr` to prevent pipe buffer deadlocks and guarded non-finite floating-point JSON numbers in `http_client.rs` and `json.rs`.
- **`1015e47`** *(2026-12-22)* — `fix(mcp): enforce SSE client limit atomically and send proper 503 headers`
  - Eliminated check-then-act races on the MCP SSE client cap and returned properly framed HTTP `503 Service Unavailable` headers when at capacity.
- **`afa17ef`** *(2026-12-22)* — `fix(security): create Send-to-TV uploads atomically with create_new`
  - Replaced existence-check-then-write with atomic `OpenOptions::create_new(true)` upload creation in `send_to_tv.rs` to prevent overwrite/TOCTOU races.
- **`06c7435`** *(2026-12-22)* — `fix(security): share core redirect validation in win32_net`
  - Reused `ferrite-core` redirect validation inside `apps/windows/src/win32_net.rs` to enforce consistent scheme and downgrade protections.
- **`c49544c`** *(2026-12-22)* — `fix(security): use header allowlist for cross-origin redirects`
  - Replaced cross-origin redirect header denylisting with an explicit safe-header allow-list in `http_client.rs`.
- **`5925ac6`** *(2026-12-22)* — `refactor(crypto): replace hand-rolled HMAC, PBKDF2, ct_eq, and salt RNG with standard crates`
  - Migrated `crates/ferrite-core/src/sha256.rs` to `hmac`, `pbkdf2`, `subtle`, and `getrandom`.
- **`9554ba5`** *(2026-12-22)* — `fix(security): upgrade legacy parental PIN hashes and add attempt lockout`
  - Automatically upgraded legacy SHA-256 parental PIN hashes to PBKDF2 upon successful verification and added rate-limited attempt lockout in `library.rs`.
- **`be4b990`** *(2026-12-22)* — `fix(security): add one-time migration enabling MCP auth for legacy installs`
  - Added a one-time SQLite migration in `store.rs` so existing installations automatically opt into MCP Bearer authentication.
- **`8c81dee`** *(2026-12-22)* — `fix(security): use create_new with random name and reject control chars in curl config`
  - Hardened curl `-K` temporary config creation with random names, `create_new(true)`, and strict control-character rejection in `http_client.rs`.
- **`dde9ad7`** *(2026-12-22)* — `fix(security): pin plugin webhook DNS resolution and disable redirects`
  - Pinned validated webhook DNS results to prevent DNS-rebinding TOCTOU and disabled HTTP redirects on plugin webhook requests in `plugins.rs` and `http_client.rs`.
- **`5454a1d`** *(2026-12-22)* — `test(jni): attach Bearer token in NativeBridge MCP smoke test`
  - Updated `crates/ferrite-ffi/tests/NativeBridge.java` to authenticate with the auto-generated MCP Bearer token.
- **`9bcd8a5`** *(2026-12-22)* — `fix(security): integrate security audit fixes and regression tests`
  - Integrated the full multi-platform security audit patch across `ferrite-core`, `ferrite-media`, `ferrite-ffi`, Apple, Android, Windows, Linux, and CI, fixing Swift/Rust compile issues and adding regression tests.
- **`1f5eec7`** *(2026-12-22)* — `docs: add CHANGELOG.md with per-build release notes and commit descriptions`
  - Added `CHANGELOG.md` and linked it from `README.md`.

### Release Artifacts (`22` Packages)
- **Apple**: `Ferrite-0.3.0-macos-arm64.dmg`, `Ferrite-0.3.0-macos-x86_64.dmg`, `Ferrite-0.3.0-macos-universal.dmg`, `Ferrite-0.3.0-ios-arm64.ipa`, `Ferrite-0.3.0-tvos-arm64.ipa`, `Ferrite-0.3.0-FerriteFFI.xcframework.zip`
- **Windows**: `Ferrite-0.3.0-windows-x86_64-setup.exe`, `Ferrite-0.3.0-windows-x86_64-portable.zip`, `Ferrite-0.3.0-windows-arm64-setup.exe`, `Ferrite-0.3.0-windows-arm64-portable.zip`
- **Linux (`x86_64` & `arm64`)**: `ferrite_0.3.0_amd64.deb`, `ferrite_0.3.0_arm64.deb`, `ferrite-0.3.0-1.x86_64.rpm`, `ferrite-0.3.0-1.aarch64.rpm`, `Ferrite-0.3.0-linux-x86_64.AppImage`, `Ferrite-0.3.0-linux-aarch64.AppImage`, `Ferrite-0.3.0-linux-x86_64.tar.gz`, `Ferrite-0.3.0-linux-arm64.tar.gz`
- **Android & TV**: `Ferrite-0.3.0-android-arm64-v8a.apk`, `Ferrite-0.3.0-android-armeabi-v7a.apk`, `Ferrite-0.3.0-android-x86_64.apk`, `Ferrite-0.3.0-android-universal.apk`

---

## [v0.3.0-pre.2] — 2026-12-22 (Pre-release)

**Tag:** `v0.3.0-pre.2` · **Commit:** [`59c147a`](https://github.com/ngjames/ferrite/commit/59c147a59efc5f62f544b22179802068378210b1985333284cdbc3013d129f26) · **Compare:** [`v0.3.0-pre.1...v0.3.0-pre.2`](https://github.com/ngjames/ferrite/compare/v0.3.0-pre.1...v0.3.0-pre.2)

Security hardening, UI reliability fixes, and Swift 6 concurrency cleanup across the Rust core/media/FFI crates and all six native clients.

### Release Highlights

#### Security
- **MCP Server Hardening (`ferrite-core`)**: Fail-closed Bearer token checks (`503` on store errors), bounded concurrent connections (`32`) and HTTP header reads (`8192` bytes, max `64` headers), Host/Origin/Bearer enforcement prior to body allocation, exact loopback host matching (blocking prefix spoofing such as `http://localhost.evil.com`), secret masking (`mask_secret_token`, `redact_url_credentials`, `AppSettings::to_json_redacted`), and an explicit allow-list (`ALLOWED_MCP_SETTINGS`) blocking remote security-setting modifications via `settings_update`.
- **SQLite, Backup & Send-to-TV Hardening (`ferrite-core`)**: Escaped SQL `LIKE` wildcards (`ESCAPE '\'`) and enforced `parental_controls_enabled` filtering in `search_media_items`; expanded `import_backup_json` blocklist to prevent backup files from overriding MCP auth/LAN, proxy, cloud sync, or parental control settings; hardened `SendToTvServer` with `16`-connection cap, `128`-bit random stream tokens, per-session `X-Ferrite-Csrf` validation, `128`-entry shared-file limit, and strict `http`/`https`/`udp`/`rtp` URL scheme validation.
- **HTTP, Proxy, FTP, SSDP & Plugin SSRF Guards (`ferrite-core`)**: Rejected CR/LF/NUL header injection across HTTP/proxy/FTP/SSDP requests; capped HTTP responses (`32 MiB`); stripped `Authorization`/`Cookie` headers on cross-origin redirects; locked `curl` fallback to `--proto =http,https --proto-redir =http,https`; validated SOCKS5 hostname lengths (`<= 255`); required SSDP `LOCATION` hosts to match the responding UDP peer IP (non-loopback); locked FTP PASV connections to the control peer IP; and blocked loopback/link-local/metadata webhook targets in `plugins.rs`.
- **Demuxer & FFI/JNI Safety (`ferrite-media`, `ferrite-ffi`)**: Guarded `0 Hz` LATM sample rates against divide-by-zero; capped EBML chapter recursion depth (`32`) and FLV `data_offset` (`9..=1 MiB`); fixed 32-bit MP4 box bounds and `u128` `mvhd` v1 duration math; fixed TTML `ms`-before-`s` parsing; updated active MPEG-TS stride on resync; and migrated JNI strings to UTF-16 (`NewString`/`GetStringChars`) with RAII `ReleaseByteArrayElements` cleanup to eliminate Android ART crashes on 4-byte UTF-8 sequences.
- **Native Client Security Fixes**: Disabled `android:allowBackup`; isolated `LanDropServer` per-client errors with CSRF checks and security headers; masked password/PIN/MCP token fields across Apple, Android, Windows, and Linux; blocked UNC `\\...` and SOCKS5 `libmpv` proxy bypasses on Windows/Linux; normalized GTK subtitle CSS colors; and fixed WinHTTP proxy/credential/`no_proxy` serialization and fail-closed IPv4/IPv6 checks.

#### Fixed & Changed
- **Apple (`macOS`, `iOS`, `tvOS`)**: Fixed Swift 6 `MainActor` `deinit` isolation, `ChannelRecord` argument order, and detached `Task` captures; replaced raw JSON string interpolations with `JSONSerialization`; fixed `file://` URL parsing and external subtitle clock synchronization; added full `Content-Length` accumulation and CSRF tokens to `TvOSRemoteImportServer`; invalidated ephemeral `URLSession` instances; kept floating `Exit Full Screen` reachable when overlays hide; clipped Multi-View grid tiles; and shifted global Space/Arrow shortcuts to `.option` so text fields receive typing normally.
- **Android & Android TV**: Fixed `DirectByteBuffer` bounds checks in `FerriteCodecEngine`, wired live 90 kHz PTS into HLS WebVTT subtitles, cleared `subtitleCues` on empty events, wrapped `AudioTrack` setup defensively, wrapped guide action rows in `HorizontalScrollView`, made guide split orientation responsive on rotation, wired `enginePreference` changes from Preferences, stopped `LanDropServer` on dialog dismiss, and removed manual JSON string concatenation.
- **Windows (`Win32`) & Linux (`GTK 4`)**: Fixed C variadic ABI UB on `libcurl` and `g_object_get`/`set` calls; freed leaked `GError*` and paintables; fixed `libmpv` double-rendered subtitles; decoupled Windows PiP from fullscreen with responsive button layout and non-occluded banner/subtitle strips; synced settings on backup restore and MCP `apply_settings`; and eliminated `playbin3` paused-loop drift.

### Commits in `v0.3.0-pre.2`

- **`59c147a`** *(2026-12-22)* — `fix(apple): eliminate Swift 6 Task.detached actor-isolation warnings`
  - Captured `MainActor`-isolated `viewModel.catalog`, `item.id`, `share.id`, `openSubsQuery`, and subtitle candidate fields before entering `Task.detached` blocks in `apps/apple/Sources/Ferrite/UI/SettingsTabView.swift` and `apps/apple/Sources/Ferrite/UI/MediaLibraryView.swift`.
- **`0a717d2`** *(2026-12-22)* — `fix(apple): resolve Swift 6 deinit isolation and ChannelRecord init order`
  - Marked `notificationObservers` as `nonisolated(unsafe)` in `apps/apple/Sources/Ferrite/App/AppViewModel.swift` for `deinit` observer cleanup under Swift 6 strict concurrency, and matched `ChannelRecord`'s parameter order (including `matchedEpgId: nil`) inside `handleSendToTvCommand`.
- **`e02b3f7`** *(2026-12-22)* — `security & ui: harden core, FFI, and all native clients`
  - Applied workspace-wide vulnerability and UI bug fixes across 43 files (`crates/ferrite-core`, `crates/ferrite-media`, `crates/ferrite-ffi`, `apps/apple`, `apps/android`, `apps/windows`, and `apps/linux`), and added regression tests in `ferrite-core` and `ferrite-media` verifying MCP allow-lists, secret redaction, backup blocklists, SQL escaping, parental search filters, UTF-8 playlist handling, CR/LF rejection, TTML ms parsing, FLV bounds, LATM 0 Hz guards, and EBML depth caps.

### Release Artifacts (`22` Packages)
- **Apple**: `Ferrite-0.3.0-macos-arm64.dmg`, `Ferrite-0.3.0-macos-x86_64.dmg`, `Ferrite-0.3.0-macos-universal.dmg`, `Ferrite-0.3.0-ios-arm64.ipa`, `Ferrite-0.3.0-tvos-arm64.ipa`, `Ferrite-0.3.0-FerriteFFI.xcframework.zip`
- **Windows**: `Ferrite-0.3.0-windows-x86_64-setup.exe`, `Ferrite-0.3.0-windows-x86_64-portable.zip`, `Ferrite-0.3.0-windows-arm64-setup.exe`, `Ferrite-0.3.0-windows-arm64-portable.zip`
- **Linux (`x86_64` & `arm64`)**: `ferrite_0.3.0_amd64.deb`, `ferrite_0.3.0_arm64.deb`, `ferrite-0.3.0-1.x86_64.rpm`, `ferrite-0.3.0-1.aarch64.rpm`, `Ferrite-0.3.0-linux-x86_64.AppImage`, `Ferrite-0.3.0-linux-aarch64.AppImage`, `Ferrite-0.3.0-linux-x86_64.tar.gz`, `Ferrite-0.3.0-linux-arm64.tar.gz`
- **Android & TV**: `Ferrite-0.3.0-android-arm64-v8a.apk`, `Ferrite-0.3.0-android-armeabi-v7a.apk`, `Ferrite-0.3.0-android-x86_64.apk`, `Ferrite-0.3.0-android-universal.apk`

---

## [v0.3.0-pre.1] — 2026-12-21 (Pre-release)

**Tag:** `v0.3.0-pre.1` · **Commit:** [`7c8d42e`](https://github.com/ngjames/ferrite/commit/7c8d42e3b2ffbc5c1cf9cc514c218ce7fc42437dab5bf531f82919f0b0575aa0) · **Compare:** [`v0.2.0-pre.1...v0.3.0-pre.1`](https://github.com/ngjames/ferrite/compare/v0.2.0-pre.1...v0.3.0-pre.1)

Major overhaul turning Ferrite into a free, source-available **Universal Media & IPTV Player** (with Infuse-style media library/shares/metadata and IINA-style plugin architecture) across all six platforms, plus pure-Rust crate acceleration, 3-tier codec licensing policy, dedicated Preferences menus, live system/playback telemetry, customizable subtitles, fullscreen/resizing support, and security hardening.

### Release Highlights

#### Added
- **Universal Media Library, Network Shares & Cloud VFS (`ferrite-core`)**: Added SQLite + FTS5 media tables (`media_shares`, `media_items`, `collections`), filename parser, TMDB metadata/trailer enrichment, IntroDB/TheIntroDB skip-intro & credits support, Trakt scrobbling, OpenSubtitles hash search/download, 2D TV Guide grid queries, `.ferritebackup.json` export/import, WebDAV cloud sync, 26 share protocols (`SMB`, `NFS`, `WebDAV`, `OpenList`, `FTP`, `FTPS`, `SFTP`, `Plex`, `Jellyfin`, `Emby`, `DLNA`, `Google Drive`, `Dropbox`, `OneDrive`, `Box`, `pCloud`, `Yandex.Disk`, `Aliyun Drive`, `MEGA`, `123 Drive`, `115 Drive`, `Baidu NetDisk`, `GuangYaPan`, `Local`, Wi-Fi drives), salted SHA-256 parental PINs, and 4 built-in IINA-style `Info.json` plugins.
- **Containers, Optical Discs, Extended Subtitles & `libmpv` (`ferrite-media`)**: Added pure-Rust `EBML`/Matroska (`MKV`/`WebM`) and `ISO-BMFF` (`MP4`/`MOV`/`M4V`) parsers, `BDMV`/`VIDEO_TS`/`ISO` unencrypted disc probing (blocking AACS/BD+/CSS encrypted discs), `.strm`/`.strmlnk` resolution, 15 subtitle parsers (`SRT`, `VTT`, `ASS`/`SSA`, `TTML`/`DFXP`, `MicroDVD`, `MPL2`, `TMP`, `SMI`, `PGS`, `VobSub`, `DVBSub`, `XSUB`, `CEA-608`, `Teletext`, `Timed Text`), dynamic runtime `libmpv` loader, and `IEC 61937` HDMI/eARC bitstream passthrough packing.
- **Send-to-TV & 30-Tool MCP Expansion**: Added `:8765` Send-to-TV HTTP portal + `:8766` UDP LAN peer discovery and expanded `ferrite-core` MCP server to 30 tools with opt-in Bearer authentication (`mcpAuthEnabled`, `mcpAuthToken`, `mcpAllowLan`), Host/Origin DNS-rebinding checks, and CORS restrictions.
- **Native Universal UIs & Preferences Consolidation**: Added Library, TV Guide Grid, Shares, Plugins, Themes (`Dark Cinema`, `AMOLED Black`, `Light`, `System`), and dedicated Preferences screens across macOS/iOS/tvOS, Android/TV, Windows Win32 (`Setup.exe` & `libmpv` merged from `itsnotvalid/ferrite` with `LoadLibraryExW` hardening), and Linux GTK 4.
- **Live Telemetry, Resizable Video, Fullscreen & Customizable Subtitles**: Added `sys_metrics` sampler (`CPU %`, `RAM MB`, `VRAM` where supported, video/audio codec, color depth, bitrate, decoder backend), aspect-preserving resize & fullscreen toggles (`F11`/`Esc`/GUI button/tvOS/Android), and configurable subtitle color, style, font family, bold, size scale, opacity, position, and timing offset.

#### Changed & Performance
- **High-Efficiency Pure-Rust Crates**: Adopted zero-C-build-script pure-Rust crates (`memchr`, `bytes`, `crc32fast`, `rustc-hash`, `symphonia`, `serde_json`, `flate2`, `quick-xml`, `sha2`, `base64`) across `ferrite-core` and `ferrite-media` while preserving cross-compilation to `tvOS -Z build-std`, `iOS`, `Android NDK`, `Windows`, and `Linux`.
- **3-Tier Codec Licensing Policy**: Disabled active-patent codecs (`VVC`/`H.266`, `SL-HDR`, `HDR Vivid`) in default builds behind opt-in `--features vvc,patent-hdr`, removed proprietary Dolby AC-4/Dual-Layer FEL/disc DRM decoders in favor of OS/HDMI passthrough or core HDR10 fallback, and unified documentation naming across `README.md` and `docs/ARCHITECTURE.md`.

### Commits in `v0.3.0-pre.1`

- **`7c8d42e`** *(2026-12-21)* — `fix(windows): derive Default on RectI32 for ControlBarButtons`
  - Derived `Default` on `RectI32` in `apps/windows/src/state.rs` to fix Windows compilation of `ControlBarButtons::default()`.
- **`0f6fd13`** *(2026-12-21)* — `fix: resolve Apple AVPlayer, Android nullable vramMb, and Windows unsafe closure build issues`
  - Fixed Swift player property types in `AVPlayerFallbackEngine.swift`, nullable `vramMb` handling in Android `MainActivity.kt`, Win32 `unsafe` GDI closure scoping in `win32_ui.rs`, `sys_metrics.rs` platform compilation, and CI annotations.
- **`0419017`** *(2026-12-21)* — `feat: live playback/system telemetry, customizable subtitles, resizing, fullscreen & refined menus`
  - Added `crates/ferrite-core/src/sys_metrics.rs` (`CPU`/`RAM`/`VRAM` sampling + `normalize_subtitle_color`); enriched HUD telemetry (`codec`, channel layout, color depth, bitrate, decoder backend) and added full subtitle styling, responsive video resizing, borderless/native fullscreen toggles, and refined menus across Apple, Android, Windows, Linux, `ferrite-core`, `ferrite-media`, and docs.
- **`91bb153`** *(2026-12-21)* — `Consolidate Preferences menus and harden cross-OS security and playback`
  - Consolidated scattered settings into dedicated Preferences menus across Apple (`⌘,` / tab), Android, Windows, and Linux; added opt-in MCP Bearer auth and DNS-rebinding/CORS checks; fixed `SendToTvServer` CSRF and path sanitization; enforced proxy/IP-stack guards across fallback players; and disabled automatic LAN receiver startup on Windows/Linux/Apple/Android.
- **`96d5976`** *(2026-12-21)* — `feat(windows): merge itsnotvalid/ferrite Windows playback, LoadLibraryExW, Send-to-TV opt-in & docs`
  - Adapted Windows Media Foundation (`native_player.rs`) playback improvements from `itsnotvalid/ferrite`, hardened DLL loading with `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)`, added `SetDllDirectoryW("")` startup protection, kept Send-to-TV opt-in, and updated Win32/CI/docs.
- **`c9eecb9`** *(2026-12-21)* — `Update README.md`
  - Normalized the opening tagline in `README.md` (`**Ferrite** ...`).
- **`657d130`** *(2026-12-21)* — `docs: standardize engine terminology and refresh Linux metadata & README`
  - Updated `README.md`, `docs/ARCHITECTURE.md`, `apps/linux/io.ngjames.ferrite.desktop`, `apps/linux/io.ngjames.ferrite.metainfo.xml`, and `scripts/build-linux.sh` descriptions and metadata.
- **`0938fa3`** *(2026-12-21)* — `perf(engine): adopt high-efficiency pure-Rust crates, upgrade native UIs & docs`
  - Replaced hand-rolled inflate, JSON, SHA-256, and container scan hot paths with `flate2`/`miniz_oxide`, `quick-xml`, `serde_json`, `sha2`, `base64`, `memchr`, `bytes`, `crc32fast`, `rustc-hash`, and `symphonia`; added `ferrite_engine_capabilities_json()` to C-ABI/JNI and exposed engine capabilities across all native UIs and docs.
- **`14746da`** *(2026-12-21)* — `feat(codecs): apply 3-tier codec/patent policy, IEC 61937 passthrough, FFmpeg fallback & docs`
  - Enforced the 3-tier patent/licensing codec policy across `ferrite-media` (`vvc`/`patent-hdr` opt-in Cargo features, DV Profile 7 FEL removal, AC-4 software removal, AACS/BD+/CSS disc checks), added `IEC 61937` HDMI bitstream passthrough across engines, and added FFmpeg/libmpv fallback helpers and build script flags.
- **`95d362d`** *(2026-12-21)* — `fix(ci): resolve Swift @Bindable/tvOS SDK guards and Android StreamRoute import`
  - Added `@Bindable`/tvOS SDK availability guards (`FerritePlatform.swift`, Apple views) and missing `StreamRoute` import in Android `MainActivity.kt` so all 5 CI runners compiled cleanly.
- **`7da8e74`** *(2026-12-21)* — `feat(v0.3): universal media player overhaul (Infuse + IINA parity, free & open source)`
  - Overhauled Ferrite to `v0.3.0` with Universal Media Library, 26 share/cloud VFS connectors, Plex/Emby/Jellyfin 2-way sync, TMDB/IntroDB/Trakt/OpenSubtitles integrations, MKV/MP4/ISO/BDMV container parsers, dynamic `libmpv` integration, 2D TV Guide grid, backup/restore, themes, Parental PIN, Send-to-TV portal, IINA-style plugins, 30 MCP tools, and universal FFI/JNI + UI views across all 6 OSes.

### Release Artifacts (`22` Packages)
- Same 22 platform package targets as `v0.3.0-pre.2` built at version `0.3.0`.

---

## [v0.2.0-pre.1] — 2026-12-21 (Pre-release)

**Tag:** `v0.2.0-pre.1` · **Commit:** [`9e22968`](https://github.com/ngjames/ferrite/commit/9e229684bb02a540618d9f757376fc3007d4761227cd571d201ebc6414d634b8) · **History:** [`commits/v0.2.0-pre.1`](https://github.com/ngjames/ferrite/commits/v0.2.0-pre.1)

Initial multi-platform Ferrite IPTV release featuring the pure-Rust demuxer/EPG core, C-ABI & JNI bridges, HDR/multi-codec audio pipelines, MCP server, AirPlay/DLNA/Google Cast, subtitle engines, IPv4/IPv6 + proxy routing, and native CI packaging for Apple (`macOS`/`iOS`/`tvOS`), Android/TV, Windows, and Linux.

### Release Highlights

- **Cross-Platform Native Foundation**: Rebranded from initial prototype to **Ferrite** (`io.ngjames.ferrite`) and added native `iOS`/`iPadOS`/`tvOS`, `Android`/`Android TV`, `Windows` (Win32), and `Linux` (GTK 4 + GStreamer) clients alongside `macOS`.
- **HDR, AV1 & Multi-Codec Broadcast Audio**: Added bitstream detection and rendering wiring for 7 HDR profiles (`Dolby Vision`, `HDR10+`, `HDR10`, `HLG`, `HDR Vivid`, `SL-HDR`, `SDR`), `AV1`, 15 broadcast/streaming audio codec pipelines (including multi-track ISO 639-2 PMT switching), and 1080i Metal/OS deinterlacing.
- **Subtitles, Casting, Off-Screen Play & Smart Network Stack**: Added CEA-608, DVB Teletext (page 888), WebVTT, SRT, and HLS subtitle rendering; AirPlay 2 / DLNA-UPnP / Google Cast LAN discovery & control; off-screen audio-only playback; Hardware/Software decoder switching; and Happy Eyeballs IPv4/IPv6 + HTTP/HTTPS/SOCKS5 proxy + Smart Multi-Route probing/failover.
- **Embedded MCP Server & CI Pre-release Packaging**: Added embedded Streamable HTTP + SSE + `--mcp-stdio` MCP server (19 tools & 4 resources) and 5-runner GitHub Actions packaging generating 22 standard distribution installers/archives marked as GitHub Pre-releases.

### Commits in `v0.2.0-pre.1`

- **`9e22968`** *(2026-12-21)* — `ci: configure GitHub Releases as Pre-release`
  - Enabled `prerelease: true` on `softprops/action-gh-release@v2` in `.github/workflows/ci.yml` for tagged builds (`v*`).
- **`68e20c4`** *(2026-12-21)* — `fix(windows): use ProxyConfig::basic_auth_header_value in win32_net`
  - Replaced missing proxy helper reference in `apps/windows/src/win32_net.rs` with `ProxyConfig::basic_auth_header_value()`.
- **`e402119`** *(2026-12-21)* — `feat: add subtitles, AirPlay/DLNA/Google Cast, off-screen play, HW/SW decode switch, IPv4/IPv6 smart routing & proxy, and update docs`
  - Added `ferrite-core` SSDP/mDNS/AirPlay/DIAL `cast.rs` and dual-stack `network.rs` (HTTP/HTTPS/SOCKS5 + `no_proxy` + latency probing), `ferrite-media/src/subtitles.rs` (CEA-608, Teletext, WebVTT, SRT), off-screen playback & HW/SW decoder switching across all 6 OS clients, FFI/JNI exports, and documentation updates.
- **`b0964a8`** *(2026-12-21)* — `docs: update repository URLs to ngjames/ferrite and expand full feature & architecture documentation`
  - Updated repository URLs across `Cargo.toml`, `README.md`, `apps/linux/io.ngjames.ferrite.metainfo.xml`, `apps/windows/installer.iss`, `scripts/build-linux.sh`, and expanded `docs/ARCHITECTURE.md`.
- **`62bc77a`** *(2026-12-21)* — `feat(media): add 7 HDR formats, AV1, 15 audio codecs, and multi-track PMT switching across all platforms`
  - Expanded `ferrite-media` (`video.rs`, `audio.rs`, `ts.rs`, `flv.rs`, `hls.rs`, `pipeline.rs`), `ferrite-ffi`, and all native UIs with AV1, 7 HDR colorimetry/SEI/OBU parsers, 15 audio codecs (AC-3, E-AC-3, Atmos, DTS, DTS-HD, FLAC, Opus, TrueHD, LPCM, HE-AAC, MP2/MP3), live PMT audio-track switching, and telemetry updates.
- **`7be3512`** *(2026-12-21)* — `feat(mcp): add embedded MCP server, 19 playback/source/channel/settings tools, and menu toggles across all platforms`
  - Added `crates/ferrite-core/src/mcp.rs` implementing Streamable HTTP (`/mcp`), SSE (`/sse` + `/messages`), and `--mcp-stdio` JSON-RPC 2.0 server with 19 tools & 4 resources, SQLite settings toggles, FFI/JNI hooks, and menu controls on macOS, iOS, tvOS, Android, Windows, and Linux.
- **`bae83a1`** *(2026-12-20)* — `fix(apple): use explicit Binding for viewModel.snapshots.isEnabled`
  - Fixed SwiftUI `Toggle` binding syntax in `apps/apple/Sources/Ferrite/UI/MainWorkspaceView.swift`.
- **`cb31266`** *(2026-12-20)* — `fix(apple): deduplicate CFerrite modulemap in XCFramework and isolate XcodeGen Info.plists`
  - Updated `apps/apple/project.yml`, `scripts/build-apple.sh`, `scripts/build-linux.sh`, `.github/workflows/ci.yml`, and `.gitignore` to eliminate duplicate `module.modulemap` warnings and separate generated per-target `Info.plist` paths.
- **`d22ecaa`** *(2026-12-20)* — `ci: use git init --object-format=sha256 for SHA-256 repository checkout`
  - Updated CI checkout steps in `.github/workflows/ci.yml` to initialize `.git` with `--object-format=sha256` before fetching SHA-256 commits.
- **`3ac6486`** *(2026-12-20)* — `build: package x86_64, arm64, and universal standard app distributions across all OSes`
  - Added native app icons (`ferrite.svg`, Apple/Android/Win32/Linux assets), Inno Setup installer (`apps/windows/installer.iss`), `.deb`/`.rpm`/`.AppImage`/`.tar.gz` packagers (`scripts/build-linux.sh`), Apple DMGs & IPAs (`scripts/build-apple.sh`), Android ABI-split & Universal APKs (`scripts/build-android.sh`), Windows multi-arch scripts (`scripts/build-windows.ps1`), and 5-runner `.github/workflows/ci.yml`.
- **`a13795e`** *(2026-12-20)* — `feat: rebrand to Ferrite and add iOS/tvOS, Android/TV, Windows, and Linux clients`
  - Renamed workspace crates (`ferrite-core`, `ferrite-media`, `ferrite-ffi`) and Apple target to **Ferrite** (`io.ngjames.ferrite`), added unified Apple SwiftUI targets (`macOS`/`iOS`/`tvOS` + tvOS `:8765` Web Drop), Kotlin Android/TV client (`DirectByteBuffer` JNI + `MediaCodec` + ExoPlayer fallback), Win32 Windows client, and runtime-loaded GTK 4 + GStreamer Linux client.
- **`a1e9ce2`** *(2026-12-20)* — `feat: initial native Rust media/EPG engine and macOS 14+ SwiftUI player (Phases 1-3)` *(historical bootstrap commit)*
  - Bootstrapped workspace under `MITNC-1.0`: pure-Rust `ferrite-core` (M3U/`#genre#` parser, Xtream Codes importer, XMLTV `.xml`/`.xml.gz` EPG, 6-mode catch-up engine, SQLite WAL + FTS5 catalog), `ferrite-media` (188/192/204 TS/FLV/HLS/UDP-RTP demuxer, H.264/HEVC Annex-B to `AVCC`/`HVCC`, ADTS AAC, PI live-edge rate controller, PNG-disguised probe), `ferrite-ffi` (`C-ABI` header & smoke tests), and initial macOS 14+ SwiftUI player (`AVSampleBufferDisplayLayer` + Metal 1080i deinterlace + 2x2 Multi-View + `AVPlayer` fallback + Diagnostics HUD).

### Release Artifacts (`22` Packages)
- Initial pre-release packages (`0.2.0`) across macOS (`arm64`/`x86_64`/`Universal` DMGs), iOS IPA, tvOS IPA, `FerriteFFI.xcframework`, Windows `x86_64`/`ARM64` installers & ZIPs, Linux `x86_64`/`arm64` `.deb`/`.rpm`/`.AppImage`/`.tar.gz`, and Android split & universal APKs.
