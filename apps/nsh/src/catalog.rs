//! Read and update the desktop catalog off the UI thread.
use ferrite_core::{
    CatalogStore, NetworkPolicy, PluginRecord, StreamRoute, parse_playlist, scan_local_directory,
    vfs::is_supported_media_filename,
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, PartialEq, Default)]
pub struct Library {
    pub channels: Vec<Station>,
    pub media: Vec<Movie>,
    pub more_media: bool,
    pub pages: usize,
    pub folders: Vec<(i64, String, usize)>,
    pub plugins: Vec<PluginRecord>,
    pub background: bool,
    pub diagnostics: bool,
    pub previews: bool,
    pub decode_mode: String,
    pub prefer_mpv: bool,
    pub raw_proxy_url: Option<String>,
    pub network_policy: NetworkPolicy,
}
#[derive(Clone, PartialEq)]
pub struct Station {
    pub id: i64,
    pub name: String,
    pub group: String,
    pub title: String,
    pub next: String,
    pub has_catchup: bool,
    pub preferred_route: usize,
    pub routes: Vec<StreamRoute>,
}
#[derive(Clone, PartialEq)]
pub struct Movie {
    pub id: i64,
    pub title: String,
    pub kind: String,
    pub path: String,
}

pub enum Job {
    Refresh,
    More,
    Replay(i64, Option<(i64, i64, i64)>),
    Open(PathBuf),
    Folder(PathBuf),
    Scan(i64),
    Plugin(String, bool),
    Install(PathBuf),
    Action(
        String,
        ferrite_core::PluginMenuItem,
        Option<i64>,
        Option<u8>,
    ),
    Preference(&'static str, bool),
}
#[derive(Default)]
pub struct Outcome {
    pub message: String,
    pub movie: Option<i64>,
    pub stream: Option<(String, StreamRoute)>,
    pub imported: bool,
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn catalog_path() -> Result<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/share"))
        })
        .ok_or("Set HOME or XDG_DATA_HOME to an absolute path.")?;
    let directory = home.join("ferrite-nsh");
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)
        .map_err(|_| "Cannot create the catalog directory.")?;
    Ok(directory.join("catalog.db"))
}

// SQLite serializes each write. This lock also covers the lookup before an import.
fn lock_profile(path: &Path) -> Result<fs::File> {
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(|_| "Cannot open the catalog lock.")?;
    lock.try_lock()
        .map_err(|_| "Another Ferrite window is updating the catalog. Try again.")?;
    Ok(lock)
}
pub fn run(job: Job, pages: usize) -> Result<(Library, Result<Outcome>)> {
    let path = catalog_path()?;
    let _lock = lock_profile(&path)?;
    let mut db = CatalogStore::open(&path).map_err(|_| "Cannot open the Ferrite catalog.")?;
    let outcome = apply(&mut db, job);
    let state = load_pages(&db, pages)
        .map_err(|_| "Cannot refresh the catalog. Reopen Ferrite before retrying changes.")?;
    Ok((state, outcome))
}
#[cfg(test)]
fn snapshot(db: &CatalogStore) -> Result<Library> {
    load_pages(db, 1)
}

fn load_pages(db: &CatalogStore, pages: usize) -> Result<Library> {
    let settings = db
        .get_settings()
        .map_err(|_| "Cannot read playback preferences.")?;
    let now_playing: HashMap<_, _> = db
        .list_now_playing(None, now())
        .map_err(|_| "Cannot read the TV guide.")?
        .into_iter()
        .map(|item| (item.channel_id, item))
        .collect();
    let channels = db
        .list_channels(None, None, false)
        .map_err(|_| "Cannot read channels.")?
        .into_iter()
        .map(|c| {
            let show = now_playing.get(&c.id);
            let mut routes = if c.stream_count > 1 {
                db.get_channel_streams(c.id).unwrap_or_default()
            } else {
                Vec::new()
            };
            if routes.is_empty() && !c.active_url.trim().is_empty() {
                routes.push(StreamRoute {
                    url: c.active_url.clone(),
                    label: None,
                    user_agent: c.active_user_agent.clone(),
                    referer: c.active_referer.clone(),
                });
            }
            Station {
                id: c.id,
                name: c.name,
                group: c.group_name,
                title: show.map(|s| s.title.clone()).unwrap_or_default(),
                next: show.and_then(|s| s.next_title.clone()).unwrap_or_default(),
                has_catchup: c.has_catchup,
                preferred_route: c.preferred_stream_idx,
                routes,
            }
        })
        .collect();
    let mut media = Vec::new();
    let mut more_media = true;
    let mut loaded = 0;
    while more_media && loaded < pages.max(1) {
        let (items, more) = db
            .list_media_items_page(None, None, false, false, 1000, loaded * 1000)
            .map_err(|_| "Cannot read the library.")?;
        media.extend(items.into_iter().map(|item| Movie {
            id: item.id,
            title: item.clean_title,
            kind: item.media_kind,
            path: item.stream_url,
        }));
        more_media = more;
        loaded += 1;
    }
    let folders = db
        .list_media_shares()
        .map_err(|_| "Cannot read folders.")?
        .into_iter()
        .filter(|s| s.protocol == "local" && !s.is_locked)
        .map(|s| (s.id, s.name, s.item_count))
        .collect();
    let plugins = db.list_plugins().map_err(|_| "Cannot read plugins.")?;
    let network_policy = settings.network_policy();
    Ok(Library {
        channels,
        media,
        more_media,
        pages: loaded,
        folders,
        plugins,
        background: settings.background_play_offscreen,
        diagnostics: settings.show_diagnostics_hud,
        previews: settings.preview_enabled,
        decode_mode: settings.decode_mode,
        prefer_mpv: settings.engine_preference == "mpv",
        raw_proxy_url: settings.proxy_url,
        network_policy,
    })
}

pub fn apply(db: &mut CatalogStore, job: Job) -> Result<Outcome> {
    let mut result = Outcome::default();
    result.message = match job {
        Job::Refresh | Job::More => String::new(),
        Job::Replay(id, programme) => {
            result.stream = Some(replay(db, id, programme, now())?);
            String::new()
        }
        Job::Open(path) => {
            let path = path
                .canonicalize()
                .map_err(|_| "The selected file is unavailable.")?;
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("Choose a file with a UTF-8 name.")?;
            let source = path.to_str().ok_or("Unsupported file path.")?;
            if !path.is_file() {
                return Err("Select a regular file.");
            }
            let lower = name.to_ascii_lowercase();
            if matches!(lower.rsplit_once('.'), Some((_, "m3u" | "m3u8" | "txt"))) {
                let text =
                    fs::read_to_string(&path).map_err(|_| "Cannot read that playlist as UTF-8.")?;
                if parse_playlist(&text).channels.is_empty() {
                    return Err("No channels found. The existing playlist is unchanged.");
                }
                let existing = db
                    .list_playlists()
                    .map_err(|_| "Cannot check existing playlists.")?
                    .into_iter()
                    .find(|p| p.source_url.as_deref() == Some(source));
                let added = db
                    .import_playlist_text(existing.map(|p| p.id), name, Some(source), &text)
                    .map_err(|_| "Playlist import failed.")?;
                result.imported = true;
                format!("{} channels imported", added.channel_count)
            } else if lower.ends_with(".xml")
                || lower.ends_with(".xml.gz")
                || lower.ends_with(".xmltv")
                || lower.ends_with(".xmltv.gz")
            {
                let bytes = fs::read(&path).map_err(|_| "Cannot read the guide.")?;
                let guide = db
                    .import_epg_bytes(&bytes, now() - 7 * 86400)
                    .map_err(|_| "Cannot import that XMLTV guide.")?;
                format!(
                    "{} programmes imported · {} channels matched",
                    guide.programmes_imported, guide.matched_channels
                )
            } else if is_supported_media_filename(name) {
                let item = db
                    .import_local_media_path(source, None)
                    .map_err(|_| "Cannot add this video to the library.")?;
                result.movie = Some(item.id);
                String::new()
            } else {
                return Err("Choose a video, M3U playlist or XMLTV guide.");
            }
        }
        Job::Scan(id) => {
            let folder = db
                .get_media_share(id)
                .map_err(|_| "Cannot read folder.")?
                .filter(|f| f.protocol == "local" && !f.is_locked)
                .ok_or("Folder unavailable.")?;
            scan(db, id, Path::new(&folder.endpoint_url))?
        }
        Job::Folder(path) => {
            let path = path
                .canonicalize()
                .map_err(|_| "Cannot open this folder.")?;
            let source = path.to_str().ok_or("Unsupported folder path.")?;
            // CatalogStore trims endpoints. Never index one folder and rescan another.
            if source.trim_end() != source {
                return Err("Choose a folder whose name does not end in whitespace.");
            }
            if !path.is_dir() {
                return Err("Choose a media folder.");
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Choose a media folder.")?;
            let existing = db
                .list_media_shares()
                .map_err(|_| "Cannot read folders.")?
                .into_iter()
                .find(|f| f.endpoint_url == source && f.protocol == "local");
            let id = match existing {
                Some(f) if f.is_locked => return Err("This folder is locked."),
                Some(f) => f.id,
                None => {
                    db.upsert_media_share(None, name, "local", source, None, None, None, false)
                        .map_err(|_| "Cannot add this folder.")?
                        .id
                }
            };
            scan(db, id, &path)?
        }
        Job::Install(path) => {
            let invalid = "Choose a valid plugin manifest up to 1 MiB.";
            let meta = fs::metadata(&path).map_err(|_| invalid)?;
            if !meta.is_file() || meta.len() > 1_048_576 {
                return Err(invalid);
            }
            let raw = fs::read_to_string(path).map_err(|_| invalid)?;
            let mut plugin =
                ferrite_core::parse_plugin_manifest(&raw, false).map_err(|_| invalid)?;
            if db
                .list_plugins()
                .map_err(|_| invalid)?
                .iter()
                .any(|p| p.identifier == plugin.identifier)
            {
                return Err("A plugin with this identifier is already installed.");
            }
            plugin.enabled = false;
            db.upsert_plugin(&plugin, &raw)
                .map_err(|_| "Cannot install plugin.")?;
            "Plugin installed. Enable it to see its actions.".into()
        }
        Job::Action(id, item, movie, progress) => {
            return plugin_action(db, &id, &item, movie, progress);
        }
        Job::Plugin(id, enabled) => {
            db.set_plugin_enabled(&id, enabled)
                .map_err(|_| "Cannot save plugin state.")?;
            String::new()
        }
        Job::Preference(key, enabled) => {
            let value = match (key, enabled) {
                ("engine_preference", true) => "mpv",
                ("engine_preference", false) => "auto",
                (_, true) => "1",
                (_, false) => "0",
            };
            db.set_setting(key, value)
                .map_err(|_| "Cannot save this preference.")?;
            String::new()
        }
    };
    Ok(result)
}
fn plugin_action(
    db: &CatalogStore,
    id: &str,
    item: &ferrite_core::PluginMenuItem,
    movie: Option<i64>,
    progress: Option<u8>,
) -> Result<Outcome> {
    let stale = "Plugin disabled or changed. Check its actions and try again.";
    let plugin = db
        .list_plugins()
        .map_err(|_| stale)?
        .into_iter()
        .find(|p| p.identifier == id && p.enabled)
        .ok_or(stale)?;
    // The core dispatcher falls back to the first item for unknown IDs.
    if plugin.menu_items.iter().find(|m| m.id == item.id) != Some(item) {
        return Err(stale);
    }
    let failed = "Plugin action failed. Check service settings before retrying.";
    let effect = ferrite_core::trigger_plugin_action(db, id, &item.id, "{}").map_err(|_| failed)?;
    let mut out = Outcome::default();
    out.message = match effect.kind.as_str() {
        "webhook-result" => effect
            .message
            .split(':')
            .next()
            .unwrap_or_default()
            .to_string(),
        "osd" => effect.message.chars().take(240).collect(),
        "open-stream" => {
            let url = effect.message;
            if !plugin.permissions.iter().any(|p| p == "network")
                || ferrite_core::ParsedHttpUrl::parse(&url).is_err()
            {
                return Err("Plugin streams require network permission and an HTTP or HTTPS URL.");
            }
            out.stream = Some((
                item.title.clone(),
                StreamRoute {
                    url,
                    label: None,
                    user_agent: None,
                    referer: None,
                },
            ));
            String::new()
        }
        "builtin" if plugin.is_builtin && plugin.permissions.iter().any(|p| p == "network") => {
            let id = movie.ok_or("Select a library video first.")?;
            let mut offset = 0;
            let media = loop {
                let (page, more) = db
                    .list_media_items_page(None, None, false, false, 1000, offset)
                    .map_err(|_| failed)?;
                if let Some(m) = page.into_iter().find(|m| m.id == id) {
                    break m;
                }
                if !more {
                    return Err("Video unavailable.");
                }
                offset += 1000;
            };
            match effect.message.as_str() {
                "opensubtitles.search" => {
                    let list = ferrite_core::search_opensubtitles(
                        db,
                        &media.clean_title,
                        media.imdb_id.as_deref(),
                        "en",
                    )
                    .map_err(|_| failed)?;
                    let names = list
                        .iter()
                        .take(3)
                        .map(|v| v.release.as_str())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    format!(
                        "{} subtitle matches · {}",
                        list.len(),
                        names.chars().take(180).collect::<String>()
                    )
                }
                "introdb.resolve" => {
                    let marks = ferrite_core::resolve_skip_segments(db, id).map_err(|_| failed)?;
                    let stamp = |ms: Option<i64>| {
                        ms.map(|n| format!("{}s", n / 1000))
                            .unwrap_or_else(|| "unavailable".into())
                    };
                    format!(
                        "Intro {} – {} · Credits {}",
                        stamp(marks.intro_start_ms),
                        stamp(marks.intro_end_ms),
                        stamp(marks.credits_start_ms)
                    )
                }
                "trakt.sync" => {
                    let settings = db.get_settings().map_err(|_| failed)?;
                    if [settings.trakt_client_id, settings.trakt_access_token]
                        .iter()
                        .any(|v| v.as_deref().unwrap_or_default().trim().is_empty())
                    {
                        return Err(
                            "Trakt requires a client ID and access token in this desktop catalog.",
                        );
                    }
                    let pct = progress.ok_or("Wait for video progress before syncing.")?;
                    ferrite_core::trakt_scrobble(db, id, "pause", f32::from(pct))
                        .map_err(|_| failed)?;
                    format!("Sent {pct}% progress to Trakt.")
                }
                "metadata.enrich_all" => {
                    ferrite_core::enrich_media_item(db, id).map_err(|_| failed)?;
                    "Metadata lookup finished. Some titles may have no match.".into()
                }
                _ => return Err("Unknown built-in action."),
            }
        }
        _ => return Err("Unsupported plugin action."),
    };
    Ok(out)
}

pub fn schedule(
    id: i64,
    start: i64,
    end: i64,
) -> Result<Vec<ferrite_core::ChannelProgrammeRecord>> {
    let db =
        CatalogStore::open(&catalog_path()?).map_err(|_| "Cannot open the Ferrite catalog.")?;
    db.list_channel_programmes(id, start, end, now())
        .map_err(|_| "Cannot load the schedule.")
}

fn replay(
    db: &CatalogStore,
    id: i64,
    programme: Option<(i64, i64, i64)>,
    now: i64,
) -> Result<(String, StreamRoute)> {
    let unavailable = "This archive is unavailable. Refresh the guide and try again.";
    let channel = db
        .list_channels(None, None, false)
        .map_err(|_| unavailable)?
        .into_iter()
        .find(|c| c.id == id && c.has_catchup)
        .ok_or(unavailable)?;
    let (title, url) = if let Some((pid, start, stop)) = programme {
        let p = db
            .list_channel_programmes(id, start, stop, now)
            .map_err(|_| unavailable)?
            .into_iter()
            .find(|p| (p.id, p.start_ts, p.stop_ts) == (pid, start, stop))
            .ok_or(unavailable)?;
        (p.title, p.catchup_url.ok_or(unavailable)?)
    } else {
        (
            format!("{} · Last 5 minutes", channel.name),
            db.resolve_channel_catchup_url(id, now - 300, now, now)
                .map_err(|_| unavailable)?
                .ok_or(unavailable)?,
        )
    };
    let target = ferrite_core::ParsedHttpUrl::parse(&url).map_err(|_| unavailable)?;
    let same_origin = ferrite_core::ParsedHttpUrl::parse(&channel.active_url).is_ok_and(|live| {
        live.is_https == target.is_https
            && live.port == target.port
            && live.host.eq_ignore_ascii_case(&target.host)
    });
    Ok((
        title,
        StreamRoute {
            url,
            label: None,
            user_agent: channel.active_user_agent,
            referer: if same_origin {
                channel.active_referer
            } else {
                None
            },
        },
    ))
}

fn scan(db: &CatalogStore, id: i64, path: &Path) -> Result<String> {
    if !path.is_dir() {
        return Err("Folder unavailable. Reconnect it and try again.");
    }
    let count = scan_local_directory(db, Some(id), path, 0)
        .map_err(|_| "Scan incomplete. Indexed items are kept. Retry from Shares.")?;
    db.update_media_share_count(id, count)
        .map_err(|_| "Items indexed. Retry the scan to refresh the count.")?;
    Ok(format!("Indexed {count} media files"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "ferrite-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn write(&self, name: &str, content: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, content).unwrap();
            path
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn import_replaces_only_a_valid_playlist_at_the_same_path() {
        let tmp = Fixture::new();
        let mut db = CatalogStore::open_in_memory().unwrap();
        let path = tmp.write(
            "tv.m3u",
            "#EXTM3U\n#EXTINF:-1 group-title=\"Nature\",Vista\nfile:///media/Station.mp4\n",
        );
        for _ in 0..2 {
            assert!(apply(&mut db, Job::Open(path.clone())).unwrap().imported);
        }
        assert_eq!(db.list_playlists().unwrap().len(), 1);
        let before = snapshot(&db).unwrap();
        assert_eq!(before.channels.len(), 1);
        assert_eq!(before.channels[0].name, "Vista");
        tmp.write("tv.m3u", "#EXTM3U\n");
        assert!(apply(&mut db, Job::Open(path)).is_err());
        assert!(snapshot(&db).unwrap() == before);
    }
    #[test]
    fn empty_proxy_bypass_uses_local_defaults() {
        let db = CatalogStore::open_in_memory().unwrap();
        db.set_setting("no_proxy", " , ").unwrap();
        let policy = snapshot(&db).unwrap().network_policy;
        assert!(policy.should_bypass_proxy("tv.local"));
        assert!(policy.should_bypass_proxy("tv.lan"));
        db.set_setting("no_proxy", " .HOME ").unwrap();
        assert_eq!(
            snapshot(&db).unwrap().network_policy.no_proxy_list,
            [".home"]
        );
    }

    #[test]
    fn toggles_round_trip_across_restarts() {
        let tmp = Fixture::new();
        let path = tmp.0.join("test.db");
        let mut db = CatalogStore::open(&path).unwrap();
        let before = snapshot(&db).unwrap();
        let PluginRecord {
            identifier: id,
            enabled,
            ..
        } = &before.plugins[0];
        apply(&mut db, Job::Plugin(id.clone(), !*enabled)).unwrap();
        apply(&mut db, Job::Preference("engine_preference", true)).unwrap();
        assert!(snapshot(&db).unwrap().prefer_mpv);
        apply(&mut db, Job::Preference("engine_preference", false)).unwrap();
        assert!(!snapshot(&db).unwrap().prefer_mpv);
        apply(
            &mut db,
            Job::Preference("show_diagnostics_hud", !before.diagnostics),
        )
        .unwrap();
        drop(db);
        let after = snapshot(&CatalogStore::open(&path).unwrap()).unwrap();
        assert_ne!(after.diagnostics, before.diagnostics);
        assert_eq!(after.background, before.background);
        assert_ne!(
            after
                .plugins
                .iter()
                .find(|p| &p.identifier == id)
                .unwrap()
                .enabled,
            *enabled
        );
    }
    #[test]
    fn repeated_scans_and_missing_folder_do_not_duplicate_or_remove_items() {
        let tmp = Fixture::new();
        tmp.write("Local.Movie.2026.mp4", "");
        let mut db = CatalogStore::open_in_memory().unwrap();
        for _ in 0..2 {
            apply(&mut db, Job::Folder(tmp.0.clone())).unwrap();
        }
        let data = snapshot(&db).unwrap();
        assert_eq!(data.folders.len(), 1);
        assert_eq!(data.folders[0].2, 1);
        assert_eq!(data.media.len(), 1);
        drop(tmp);
        assert!(apply(&mut db, Job::Scan(data.folders[0].0)).is_err());
        assert!(snapshot(&db).unwrap() == data);
    }
    #[test]
    fn invalid_open_keeps_library_unchanged() {
        let tmp = Fixture::new();
        let mut db = CatalogStore::open_in_memory().unwrap();
        let file = tmp.write("test.mp4", "");
        let id = apply(&mut db, Job::Open(file.clone()))
            .unwrap()
            .movie
            .unwrap();
        let before = snapshot(&db).unwrap();
        assert_eq!(before.media[0].id, id);
        fs::remove_file(&file).unwrap();
        assert!(apply(&mut db, Job::Open(file)).is_err());
        assert!(apply(&mut db, Job::Open(tmp.write("unsupported.bin", ""))).is_err());
        assert!(snapshot(&db).unwrap() == before);
    }

    #[test]
    fn actions_require_enabled_unchanged_manifests() {
        let tmp = Fixture::new();
        let mut db = CatalogStore::open_in_memory().unwrap();
        let path=tmp.write("Info.json",r#"{"identifier":"fixture","menuItems":[{"id":"a","title":"Hello","actionType":"osd","actionTarget":"Ready"},{"id":"b","title":"Media","actionType":"open-stream","actionTarget":"file:///private"}]}"#);
        apply(&mut db, Job::Install(path.clone())).unwrap();
        assert!(apply(&mut db, Job::Install(path)).is_err());
        let p = db
            .list_plugins()
            .unwrap()
            .into_iter()
            .find(|p| p.identifier == "fixture")
            .unwrap();
        let mut item = p.menu_items[0].clone();
        assert!(plugin_action(&db, "fixture", &item, None, None).is_err());
        apply(&mut db, Job::Plugin("fixture".into(), true)).unwrap();
        assert_eq!(
            plugin_action(&db, "fixture", &item, None, None)
                .unwrap()
                .message,
            "Ready"
        );
        item.id = "stale".into();
        assert!(plugin_action(&db, "fixture", &item, None, None).is_err());
        assert!(plugin_action(&db, "fixture", &p.menu_items[1], None, None).is_err());
    }

    #[test]
    fn locked_first_page_does_not_hide_later_allowed_items() {
        let db = CatalogStore::open_in_memory().unwrap();
        db.set_setting("parental_controls_enabled", "true").unwrap();
        let allowed = db
            .import_local_media_path("/test/visible.mkv", None)
            .unwrap();
        let locked = db
            .upsert_media_share(None, "Private", "local", "/locked", None, None, None, true)
            .unwrap();
        db.upsert_media_item(&ferrite_core::build_item_from_path(
            Some(locked.id),
            "/locked/private.mkv",
            None,
        ))
        .unwrap();
        let (first, more) = db
            .list_media_items_page(None, None, false, false, 1, 0)
            .unwrap();
        assert!(first.is_empty() && more);
        let (last, more) = db
            .list_media_items_page(None, None, false, false, 1, 1)
            .unwrap();
        assert!(!more);
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].id, allowed.id);
    }

    #[test]
    fn later_pages_keep_order_and_do_not_repeat_titles() {
        let db = CatalogStore::open_in_memory().unwrap();
        for i in 0..1001 {
            db.import_local_media_path(&format!("/test/Film {i}.mkv"), None)
                .unwrap();
        }
        let first = snapshot(&db).unwrap();
        assert!(first.more_media);
        assert_eq!(first.media.len(), 1000);
        let all = load_pages(&db, 2).unwrap();
        assert!(!all.more_media);
        assert_eq!(all.media.len(), 1001);
        assert!(all.media[..1000] == first.media);
        assert!(first.media.iter().all(|m| m.id != all.media[1000].id));
    }

    #[test]
    fn xmltv_matches_imported_channel() {
        let tmp = Fixture::new();
        let mut db = CatalogStore::open_in_memory().unwrap();
        let playlist = tmp.write(
            "tv.m3u",
            "#EXTM3U\n#EXTINF:-1 tvg-id=\"fixture\" catchup=\"shift\",Vista\nhttps://example.invalid/movie\n",
        );
        apply(&mut db, Job::Open(playlist)).unwrap();
        let guide=tmp.write("shows.xml",r#"<tv><channel id="fixture"><display-name>Vista</display-name></channel><programme start="20200101000000 +0000" stop="20980101000000 +0000" channel="fixture"><title>Today</title></programme><programme start="20980101000000 +0000" stop="20980101010000 +0000" channel="fixture"><title>Tomorrow</title></programme></tv>"#);
        apply(&mut db, Job::Open(guide)).unwrap();
        let list = snapshot(&db).unwrap();
        assert_eq!(list.channels[0].title, "Today");
        assert_eq!(list.channels[0].next, "Tomorrow");
        let id = list.channels[0].id;
        let at = now();
        let p = db
            .list_channel_programmes(id, at, at + 1, at)
            .unwrap()
            .remove(0);
        assert_eq!(
            replay(&db, id, Some((p.id, p.start_ts, p.stop_ts)), at)
                .unwrap()
                .0,
            "Today"
        );
        assert!(replay(&db, id, Some((p.id + 1, p.start_ts, p.stop_ts)), at).is_err());
        assert!(
            replay(&db, id, None, at)
                .unwrap()
                .1
                .url
                .contains(&format!("utc={}", at - 300))
        );
    }

    #[test]
    fn lock_prevents_overlapping_imports() {
        let dir = Fixture::new();
        let path = dir.0.join("catalog.db");
        let guard = lock_profile(&path).unwrap();
        assert!(lock_profile(&path).is_err());
        drop(guard);
        assert!(lock_profile(&path).is_ok());
    }

    #[test]
    fn folder_names_must_round_trip_through_the_catalog() {
        let tmp = Fixture::new();
        let path = tmp.0.join("Films ");
        fs::create_dir(&path).unwrap();
        let mut db = CatalogStore::open_in_memory().unwrap();
        assert!(apply(&mut db, Job::Folder(path)).is_err());
        assert!(db.list_media_shares().unwrap().is_empty());
    }
    #[test]
    fn open_classifies_literal_local_names() {
        let tmp = Fixture::new();
        let mut db = CatalogStore::open_in_memory().unwrap();
        let film = tmp.write("Episode #1.mp4", "");
        let added = apply(&mut db, Job::Open(film.clone())).unwrap();
        let item = db.get_media_item(added.movie.unwrap()).unwrap().unwrap();
        assert_eq!(Path::new(&item.stream_url), film);
        let list = tmp.write(
            "TV #1?.m3u",
            "#EXTM3U\n#EXTINF:-1,Example\nfile:///media/Movie.mp4\n",
        );
        assert!(apply(&mut db, Job::Open(list)).unwrap().imported);
    }

    #[test]
    fn scan_and_rescan_use_literal_names_and_skip_special_files() {
        let tmp = Fixture::new();
        let movie = tmp.write("Episode #1.mp4", "");
        tmp.write("clip.mp4#old.bin", "");
        let _socket = std::os::unix::net::UnixListener::bind(tmp.0.join("special.strm")).unwrap();
        let mut db = CatalogStore::open_in_memory().unwrap();
        apply(&mut db, Job::Folder(tmp.0.clone())).unwrap();
        let data = snapshot(&db).unwrap();
        assert_eq!(data.folders[0].2, 1);
        assert_eq!(data.media.len(), 1);
        assert_eq!(Path::new(&data.media[0].path), movie);
        apply(&mut db, Job::Scan(data.folders[0].0)).unwrap();
        assert!(snapshot(&db).unwrap() == data);
        assert!(ferrite_core::is_supported_media_file(
            "https://example.invalid/file.mp4?token=abc#x"
        ));
    }
}
