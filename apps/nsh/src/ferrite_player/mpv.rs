// SPDX-License-Identifier: LicenseRef-MITNC-1.0
use super::*;
use ferrite_media::{MpvConfig, MpvRuntimeEngine};

pub(super) struct Frame {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

// GTK objects never cross the playback thread boundary. Keep only the newest frame.
pub(super) fn present(
    picture: &gtk::Picture,
    controls: &Arc<PlaybackControls>,
    fallback: &gdk::Paintable,
) {
    let weak = picture.downgrade();
    let controls = Arc::downgrade(controls);
    let fallback = fallback.clone();
    let mut showing = false;
    glib::timeout_add_local(Duration::from_millis(16), move || {
        let (Some(controls), Some(picture)) = (controls.upgrade(), weak.upgrade()) else {
            return glib::ControlFlow::Break;
        };
        if controls.stop.load(Ordering::Acquire) {
            return glib::ControlFlow::Break;
        }
        if !controls.mpv_active.load(Ordering::Acquire) {
            if showing {
                picture.set_paintable(Some(&fallback));
                showing = false;
            }
        } else if let Some(frame) = controls.frame.lock().ok().and_then(|mut slot| slot.take()) {
            let texture = gdk::MemoryTexture::new(
                frame.width,
                frame.height,
                gdk::MemoryFormat::R8g8b8x8,
                &glib::Bytes::from_owned(frame.pixels),
                frame.width as usize * 4,
            );
            picture.set_paintable(Some(&texture));
            showing = true;
        }
        glib::ControlFlow::Continue
    });
}

fn number(engine: &MpvRuntimeEngine, key: &str) -> Option<f64> {
    engine
        .get_property(key)?
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

fn cache_span(start: f64, end: f64) -> Option<(f64, f64)> {
    (start.is_finite() && end.is_finite() && start >= 0.0 && end - start >= 1.0)
        .then_some((start, end))
}

fn window(state: &str) -> Option<(f64, f64)> {
    let cache: JsonValue = serde_json::from_str(state).ok()?;
    let range = cache.get("seekable-ranges")?.as_array()?.last()?;
    cache_span(range.get("start")?.as_f64()?, range.get("end")?.as_f64()?)
}

fn tracks(engine: &MpvRuntimeEngine, controls: &PlaybackControls) -> Tracks {
    let mut audio = Vec::new();
    let mut subtitles = Vec::new();
    let count = number(engine, "track-list/count").unwrap_or_default() as usize;
    for i in 0..count.min(256) {
        let Some(id) = engine.get_property(&format!("track-list/{i}/id")) else {
            continue;
        };
        match engine
            .get_property(&format!("track-list/{i}/type"))
            .as_deref()
        {
            Some("audio") => audio.push(id),
            Some("sub") => subtitles.push(id),
            _ => {}
        }
    }
    let selected = |key, ids: &[String]| {
        engine
            .get_property(key)
            .and_then(|id| ids.iter().position(|i| *i == id))
    };
    let mut t = Tracks {
        audio: selected("aid", &audio).unwrap_or_default(),
        audio_count: audio.len(),
        subtitle: selected("sid", &subtitles),
        subtitle_count: subtitles.len(),
    };
    if controls.next_audio.swap(false, Ordering::AcqRel) && audio.len() > 1 {
        let next = (t.audio + 1) % audio.len();
        if engine.set_property("aid", &audio[next]).is_ok() {
            t.audio = next;
        }
    }
    if controls.next_subtitle.swap(false, Ordering::AcqRel) {
        let next = t.next_subtitle();
        if engine
            .set_property("sid", next.map_or("no", |i| &subtitles[i]))
            .is_ok()
        {
            t.subtitle = next;
        }
    }
    t
}

pub(super) fn play(
    url: &str,
    mode: &str,
    controls: &PlaybackControls,
    generation: u64,
    emit: impl Fn(&str, JsonValue),
) -> Result<(), String> {
    let engine = MpvRuntimeEngine::new(&MpvConfig {
        hwdec: mode != "software",
        ..Default::default()
    })?;
    engine.set_property("vo", "libmpv")?;
    engine.set_property("network-timeout", "10")?;
    engine.set_property("tls-verify", "yes")?;
    engine.set_property("access-references", "no")?;
    if controls.live {
        // Bounded, in-memory packet history. Never write a channel to the user's disk.
        for (key, value) in [
            ("cache", "yes"),
            ("cache-on-disk", "no"),
            ("demuxer-seekable-cache", "yes"),
            ("demuxer-max-back-bytes", "128MiB"),
            ("demuxer-max-bytes", "64MiB"),
            ("demuxer-readahead-secs", "30"),
            ("cache-pause", "no"),
        ] {
            engine.set_property(key, value)?;
        }
    }
    let done = AtomicBool::new(false);
    let size = AtomicU64::new(0);
    thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(1);
        let (player, finished, dimensions) = (&engine, &done, &size);
        let render = scope.spawn(move || -> Result<(), String> {
            let mut renderer = player.software_renderer()?;
            tx.send(()).map_err(|_| "Render thread stopped.")?;
            while !finished.load(Ordering::Acquire) && !controls.stop.load(Ordering::Acquire) {
                let value = dimensions.load(Ordering::Acquire);
                let (width, height) = ((value >> 32) as i32, value as i32);
                if width > 0
                    && height > 0
                    && let Some(pixels) = renderer.frame(width, height)?
                {
                    *controls.frame.lock().map_err(|_| "Frame queue closed.")? = Some(Frame {
                        width,
                        height,
                        pixels,
                    });
                } else {
                    thread::sleep(Duration::from_millis(8));
                }
            }
            Ok(())
        });
        let result = (|| -> Result<(), String> {
            rx.recv_timeout(Duration::from_secs(3))
                .map_err(|_| "Cannot open libmpv renderer.")?;
            if controls.stop.load(Ordering::Acquire) {
                return Ok(());
            }
            controls.mpv_active.store(true, Ordering::Release);
            let mut paused = controls.paused.load(Ordering::Acquire);
            let gain = || {
                if controls.muted.load(Ordering::Relaxed) {
                    0.0
                } else {
                    controls.volume() as f32
                }
            };
            let mut volume = gain();
            engine.set_paused(paused);
            engine.set_volume(volume);
            engine.load_file(url)?;
            let start = Instant::now();
            let mut loaded = false;
            let mut last_tracks = None;
            while !controls.stop.load(Ordering::Acquire) {
                if render.is_finished() {
                    return Err("libmpv renderer stopped.".into());
                }
                let next = controls.paused.load(Ordering::Acquire);
                if next != paused {
                    engine.set_paused(next);
                    paused = next;
                }
                if gain() != volume {
                    volume = gain();
                    engine.set_volume(volume);
                }
                let position = number(&engine, "time-pos");
                let width = number(&engine, "dwidth").unwrap_or_default();
                let height = number(&engine, "dheight").unwrap_or_default();
                if width > 0.0 && height > 0.0 {
                    let scale = (1920.0 / width).min(1080.0 / height).min(1.0);
                    let w = (width * scale).round().max(1.0) as u64;
                    let h = (height * scale).round().max(1.0) as u64;
                    size.store((w << 32) | h, Ordering::Release);
                }
                let window = if controls.live {
                    engine
                        .get_property("demuxer-cache-state")
                        .as_deref()
                        .and_then(window)
                } else {
                    None
                };
                let (base, duration) = if controls.live {
                    window.map_or((0.0, 0.0), |(a, b)| (a, b - a))
                } else {
                    (0.0, number(&engine, "duration").unwrap_or_default())
                };
                if let Some(ms) = controls
                    .pending_seek_ms
                    .lock()
                    .ok()
                    .and_then(|mut s| s.take())
                    && duration > 0.0
                {
                    let target = (ms as f64 / 1000.0).min((duration - 0.1).max(0.0));
                    let _ =
                        engine.command_string(&format!("seek {:.3} absolute+exact", base + target));
                }
                if let Some(pos) = position {
                    let current = tracks(&engine, controls);
                    if last_tracks != Some(current) {
                        emit("tracks", current.json(generation));
                        last_tracks = Some(current);
                    }
                    let data = json!({
                        "generation":generation, "width":width as u32, "height":height as u32,
                        "currentTime":(pos-base).max(0.0), "duration":duration, "engine":"LIBMPV",
                        "buffered":window.is_some(), "subtitle":""
                    });
                    if !loaded {
                        emit("load", data.clone());
                        loaded = true;
                    }
                    emit("progress", data);
                }
                if loaded && engine.get_property("eof-reached").as_deref() == Some("yes") {
                    emit("end", json!({"generation":generation}));
                    return Ok(());
                }
                if (!loaded && start.elapsed() > Duration::from_secs(12))
                    || (start.elapsed() > Duration::from_millis(500)
                        && engine.get_property("idle-active").as_deref() == Some("yes"))
                {
                    return Err("libmpv could not play this source.".into());
                }
                thread::sleep(Duration::from_millis(100));
            }
            Ok(())
        })();
        done.store(true, Ordering::Release);
        render.join().map_err(|_| "libmpv renderer failed.")??;
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_missing_or_invalid_live_ranges() {
        let ranges = r#"{"seekable-ranges":[{"start":1,"end":5},{"start":10,"end":15}]}"#;
        assert_eq!(window(ranges), Some((10., 15.)));
        for state in [
            "",
            "{}",
            r#"{"seekable-ranges":[]}"#,
            r#"{"seekable-ranges":[{"start":"unknown","end":1}]}"#,
        ] {
            assert_eq!(window(state), None);
        }
        for (a, b) in [(4., 4.), (6., 3.), (-1., 3.), (0., f64::INFINITY)] {
            assert_eq!(cache_span(a, b), None);
        }
    }
}
