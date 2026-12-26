# Ferrite desktop for Linux with Native Shell

This opt-in client pairs Ferrite's SQLite catalog and Ferrite's GStreamer / `ferrite-media` / `libcurl` playback engine with Native Shell's seven-tab desktop UI. The existing `ferrite` GTK executable, its catalog, and the distribution packages remain independent.

Playback bypasses NSH's built-in GTK `MediaFile` video component through a registered NSH `NativeComponent` (`ferrite.player`) that renders frames onto a `gtk4::Picture` backed by `gstreamer1.0-gtk4` (`gtk4paintablesink`). This avoids GTK 4.18's `GtkGstMediaFile` Wayland EGL teardown issue and pause-to-clear race without patching `nsh-platform-linux` or disabling OpenGL.

Build inside a disposable environment with GTK 4.14 or newer, SQLite development files, `libcurl4`, GStreamer 1.0 runtime libraries, `gstreamer1.0-gtk4`, and codec plugins. Review the lockfile before fetching dependencies. Use no host mounts or credentials and disable networking before compiling. From this directory, after fetching the locked sources, run the following in a graphical Linux session.

```sh
cargo test --frozen
cargo run --frozen
```

The client stores its catalog in `$XDG_DATA_HOME/ferrite-nsh/catalog.db`, falling back to `~/.local/share/ferrite-nsh/catalog.db`. It starts empty. For a disposable profile, set `XDG_DATA_HOME` to an empty, private directory.

- **Live TV** opens a trusted local M3U or TXT playlist through **Open file**. Select a channel to play it (including custom `User-Agent` / `Referer` headers and multi-route failover via Ferrite's `libcurl` + `TsMediaSession` / `HlsLiveTracker` / `UdpEndpoint` pipeline). Search by channel or current programme and filter by group. Importing the same path again updates that playlist.
- **TV Guide** uses a local XMLTV or compressed XMLTV file selected through **Open file**. Import the playlist first. Select a channel and browse its schedule by local calendar day. Choose **Replay** for archived programmes, **Start over** for a programme in progress, **−5 min** for the last five minutes, or **Live** to return. These controls use the provider’s archive when available. For local rewind, turn on **Prefer libmpv and local timeshift** in Settings and tune again.
- **Radio** plays audio-only MPEG-TS stations through the same channel list, using the selected audio track.
- **Video** plays files from disk or the library using GStreamer and `gtk4paintablesink`. When available, GStreamer `playbin` supplies audio and subtitle selection. Click the audio or subtitle label to cycle through tracks, including subtitles off. Live MPEG-TS uses Ferrite’s own track selector. Paused UDP playback returns at the next live keyframe. The client prefers classic `playbin` for its track controls and uses `playbin3` as a fallback. Focus the timeline with Tab and use Left or Right to seek five seconds. Escape exits fullscreen.
- **Library** searches loaded titles. **Show more** reveals another 40 results, and **Load more titles** reads the next catalog page of up to 1,000 items.
- **Shares** indexes local folders and mounted shares. Select a folder to scan again. Indexing is incremental. A partial scan keeps indexed titles and a rescan does not remove missing files.
- **Plugins** installs trusted JSON manifests disabled. Enable a plugin and select an action to run it. Network actions can open HTTP streams or send a webhook with an empty JSON object. Built-ins use the selected library video to search for English subtitles, fetch skip markers, refresh metadata or send progress to Trakt. Service credentials must already be configured in the catalog. HTTPS services require curl.
- **Settings** controls offscreen playback, programme labels, and diagnostics display. Preferences persist between launches.

## Optional libmpv playback

Install libmpv and enable the playback preference to use it for local media and eligible channels. **TIMESHIFT** appears once libmpv reports a seekable range. Pause or seek within the available timeline. The buffer uses memory (up to 128 MiB of previous packets and 64 MiB of read-ahead, plus decoder overhead). Its duration depends on the bitrate. Changing channels or closing playback discards the buffer. Provider replays, custom headers, proxies and strict IP routing continue through the default player. Keep GStreamer installed for these sources and as a fallback.

## Linux packages

From the repository root run `./scripts/build-linux.sh --nsh --package`. The tarball and packages from available tools (`dpkg-deb`, `rpmbuild`, `appimagetool`) appear in `dist/`. Install the GTK and GStreamer runtime dependencies above even for the tarball and AppImage. Launch `ferrite-nsh` or **Ferrite NSH**.

Only open trusted media and playlists. Selecting a station can contact its provider.
