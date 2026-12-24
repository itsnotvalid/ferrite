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
- **TV Guide** uses a local XMLTV or compressed XMLTV file selected through **Open file**. Import the playlist first. The guide shows current and next programmes for the selected channel.
- **Video** plays files from disk or the library using GStreamer and `gtk4paintablesink`. Local WebM files prefer `playbin` to avoid intermittent startup stalls. Other files prefer `playbin3` when available. Focus the timeline with Tab and use Left or Right to seek five seconds. Escape exits fullscreen.
- **Library** shows up to 1,000 catalog items. Search loaded titles and select one to play.
- **Shares** indexes local folders and mounted shares. Select a folder to scan again. Indexing is incremental. A partial scan keeps indexed titles and a rescan does not remove missing files.
- **Plugins** changes enabled flags for installed catalog plugins. Plugin actions and external services are inactive.
- **Settings** controls offscreen playback, programme labels, and diagnostics display. Preferences persist between launches.

Only open trusted media and playlists. Selecting a station can contact its provider.
