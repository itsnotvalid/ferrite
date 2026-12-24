//! Read and update the desktop catalog off the UI thread.
use ferrite_core::{
    CatalogStore, IpStackMode, NetworkPolicy, ProxyConfig, ProxyRoutingMode, StreamRoute,
    parse_playlist, scan_local_directory, vfs::is_supported_media_filename,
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
    pub folders: Vec<(i64, String, usize)>,
    pub plugins: Vec<(String, String, String, bool)>,
    pub background: bool,
    pub diagnostics: bool,
    pub previews: bool,
    pub decode_mode: String,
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
    Open(PathBuf),
    Folder(PathBuf),
    Scan(i64),
    Plugin(String, bool),
    Preference(&'static str, bool),
}
#[derive(Default)]
pub struct Outcome {
    pub message: String,
    pub movie: Option<i64>,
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
pub fn run(job: Job) -> Result<(Library, Result<Outcome>)> {
    let path = catalog_path()?;
    let _lock = lock_profile(&path)?;
    let mut db = CatalogStore::open(&path).map_err(|_| "Cannot open the Ferrite catalog.")?;
    let outcome = apply(&mut db, job);
    let state = snapshot(&db)
        .map_err(|_| "Cannot refresh the catalog. Reopen Ferrite before retrying changes.")?;
    Ok((state, outcome))
}
pub fn snapshot(db: &CatalogStore) -> Result<Library> {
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
                preferred_route: c.preferred_stream_idx,
                routes,
            }
        })
        .collect();
    let media = db
        .list_media_items(None, None, false, false, 1000)
        .map_err(|_| "Cannot read the library.")?
        .into_iter()
        .map(|item| Movie {
            id: item.id,
            title: item.clean_title,
            kind: item.media_kind,
            path: item.stream_url,
        })
        .collect();
    let folders = db
        .list_media_shares()
        .map_err(|_| "Cannot read folders.")?
        .into_iter()
        .filter(|s| s.protocol == "local" && !s.is_locked)
        .map(|s| (s.id, s.name, s.item_count))
        .collect();
    let plugins = db
        .list_plugins()
        .map_err(|_| "Cannot read plugins.")?
        .into_iter()
        .map(|p| (p.identifier, p.name, p.description, p.enabled))
        .collect();
    let proxy = settings
        .proxy_url
        .as_deref()
        .and_then(|u| ProxyConfig::parse(u).ok());
    let network_policy = NetworkPolicy {
        ip_stack: IpStackMode::from_code(&settings.ip_stack_mode),
        smart_routing: settings.smart_routing_enabled,
        proxy_mode: ProxyRoutingMode::from_code(&settings.proxy_mode),
        proxy,
        no_proxy_list: settings
            .no_proxy
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect(),
    };
    Ok(Library {
        channels,
        media,
        folders,
        plugins,
        background: settings.background_play_offscreen,
        diagnostics: settings.show_diagnostics_hud,
        previews: settings.preview_enabled,
        decode_mode: settings.decode_mode,
        raw_proxy_url: settings.proxy_url,
        network_policy,
    })
}

pub fn apply(db: &mut CatalogStore, job: Job) -> Result<Outcome> {
    let mut result = Outcome::default();
    result.message = match job {
        Job::Refresh => String::new(),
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
        Job::Plugin(id, enabled) => {
            db.set_plugin_enabled(&id, enabled)
                .map_err(|_| "Cannot save plugin state.")?;
            String::new()
        }
        Job::Preference(key, enabled) => {
            db.set_setting(key, if enabled { "1" } else { "0" })
                .map_err(|_| "Cannot save this preference.")?;
            String::new()
        }
    };
    Ok(result)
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
    fn toggles_round_trip_across_restarts() {
        let tmp = Fixture::new();
        let path = tmp.0.join("test.db");
        let mut db = CatalogStore::open(&path).unwrap();
        let before = snapshot(&db).unwrap();
        let (id, _, _, enabled) = &before.plugins[0];
        apply(&mut db, Job::Plugin(id.clone(), !*enabled)).unwrap();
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
            after.plugins.iter().find(|p| &p.0 == id).unwrap().3,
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
    fn xmltv_matches_imported_channel() {
        let tmp = Fixture::new();
        let mut db = CatalogStore::open_in_memory().unwrap();
        let playlist = tmp.write(
            "tv.m3u",
            "#EXTM3U\n#EXTINF:-1 tvg-id=\"fixture\",Vista\nhttps://example.invalid/movie\n",
        );
        apply(&mut db, Job::Open(playlist)).unwrap();
        let guide=tmp.write("shows.xml",r#"<tv><channel id="fixture"><display-name>Vista</display-name></channel><programme start="20200101000000 +0000" stop="20980101000000 +0000" channel="fixture"><title>Today</title></programme><programme start="20980101000000 +0000" stop="20980101010000 +0000" channel="fixture"><title>Tomorrow</title></programme></tv>"#);
        apply(&mut db, Job::Open(guide)).unwrap();
        let list = snapshot(&db).unwrap();
        assert_eq!(list.channels[0].title, "Today");
        assert_eq!(list.channels[0].next, "Tomorrow");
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
