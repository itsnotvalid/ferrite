use super::*;
use crate::ferrite_player::{COMPONENT_NAME, normalize_media_url};
use ferrite_core::{NetworkPolicy, StreamRoute};
use nsh_core::{JsonValue, element::NativeEvent};
use serde_json::json;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Opening,
    Playing,
    Failed,
    Ended,
}

impl Phase {
    fn stops_playback(self) -> bool {
        matches!(self, Self::Ended | Self::Failed)
    }
}

#[allow(clippy::too_many_arguments)]
fn build_request_json(
    generation: u64,
    routes: &[StreamRoute],
    preferred_route: usize,
    paused: bool,
    muted: bool,
    volume: f64,
    decode_mode: &str,
    policy: &NetworkPolicy,
    raw_proxy_url: Option<&str>,
) -> Option<JsonValue> {
    let mut normalized = Vec::new();
    let mut remapped_preferred: Option<usize> = None;
    for (idx, r) in routes.iter().enumerate() {
        let Some(url) = normalize_media_url(&r.url) else {
            continue;
        };
        if idx == preferred_route {
            remapped_preferred = Some(normalized.len());
        }
        normalized.push(json!({
            "url": url,
            "label": r.label,
            "userAgent": r.user_agent,
            "referer": r.referer,
        }));
    }
    if normalized.is_empty() {
        return None;
    }
    let proxy_url = raw_proxy_url
        .map(str::to_owned)
        .or_else(|| policy.proxy.as_ref().map(|p| p.to_url_string()));
    Some(json!({
        "generation": generation,
        "preferredRoute": remapped_preferred.unwrap_or(0),
        "resizeMode": "contain",
        "paused": paused,
        "muted": muted,
        "volume": volume,
        "decodeMode": decode_mode,
        "networkPolicy": {
            "ipStack": policy.ip_stack.as_code(),
            "smartRouting": policy.smart_routing,
            "proxyMode": policy.proxy_mode.as_code(),
            "proxyUrl": proxy_url,
            "noProxy": policy.no_proxy_list,
        },
        "routes": normalized,
    }))
}

pub(super) fn stage(s: Session, source: Source, generation: u64) -> impl IntoElement {
    let data = s.data.get_untracked();
    let initial_paused = s.paused.get_untracked()
        || s.page.get_untracked() == Page::Settings
        || (!s.page.get_untracked().player() && !data.background);
    let initial_muted = s.muted.get_untracked();
    let (mut request, detail, title) = match source {
        Source::Station(id) => data.channels.iter().find(|c| c.id == id).map(|c| {
            let title = if c.title.is_empty() {
                c.name.clone()
            } else {
                c.title.clone()
            };
            let req = build_request_json(
                generation,
                &c.routes,
                c.preferred_route,
                initial_paused,
                initial_muted,
                1.0,
                &data.decode_mode,
                &data.network_policy,
                data.raw_proxy_url.as_deref(),
            );
            (req, format!("{}   ·   {}", c.name, c.group), title)
        }),
        Source::Stream(channel) => s.stream.get_untracked().map(|(title, route)| {
            let mut req = build_request_json(
                generation,
                &[route],
                0,
                initial_paused,
                initial_muted,
                1.0,
                &data.decode_mode,
                &data.network_policy,
                data.raw_proxy_url.as_deref(),
            );
            if let Some(request) = &mut req {
                request["archive"] = json!(channel.is_some());
            }
            (
                req,
                if channel.is_some() {
                    "Catch-up"
                } else {
                    "Plugin stream"
                }
                .to_string(),
                title,
            )
        }),
        Source::Movie(id) => data.media.iter().find(|m| m.id == id).map(|m| {
            let routes = vec![StreamRoute {
                url: m.path.clone(),
                label: None,
                user_agent: None,
                referer: None,
            }];
            let req = build_request_json(
                generation,
                &routes,
                0,
                initial_paused,
                initial_muted,
                1.0,
                &data.decode_mode,
                &data.network_policy,
                data.raw_proxy_url.as_deref(),
            );
            (req, m.kind.clone(), m.title.clone())
        }),
    }
    .unwrap_or_default();

    if let Some(req) = &mut request {
        req["preferMpv"] = json!(data.prefer_mpv);
        req["live"] = json!(matches!(source, Source::Station(_)));
    }
    let seconds = signal(0u32);
    let duration = signal(0u32);
    let buffered = signal(false);
    let height = signal(0u32);
    let engine = signal(String::new());
    let subtitle = signal(String::new());
    let audio_track = signal((0u64, 0u64));
    let sub_track = signal((0u64, 0u64));
    let error_detail = signal(String::new());
    let phase = signal(Phase::Opening);
    let handle = element_ref();
    let paused = move || {
        s.paused.get()
            || s.page.get() == Page::Settings
            || (!s.page.get().player() && !s.data.get().background)
    };
    let mut stage = view().flex_1().overflow_hidden().bg(rgb(0x0b0d13));
    if let Some(req_json) = request {
        stage = stage.child(
            native(COMPONENT_NAME)
                .element_ref(&handle)
                .absolute()
                .inset_0()
                .size_full()
                .prop("paused", move || {
                    JsonValue::Bool(paused() || phase.get().stops_playback())
                })
                .prop("muted", move || JsonValue::Bool(s.muted.get()))
                .prop("volume", JsonValue::from(1.0))
                .prop("request", req_json)
                .on_native_event(move |ev: &NativeEvent| {
                    if ev.data.get("generation").and_then(JsonValue::as_u64) != Some(generation) {
                        return;
                    }
                    if s.source.get() != Some(source) || s.generation.get() != generation {
                        return;
                    }
                    match ev.name.as_ref() {
                        "tracks" => {
                            let n = |key: &str| {
                                ev.data.get(key).and_then(JsonValue::as_u64).unwrap_or(0)
                            };
                            audio_track.set((n("audio"), n("audioCount")));
                            sub_track.set((n("subtitle"), n("subtitleCount")));
                            subtitle.set(String::new());
                        }
                        "load" => {
                            buffered.set(false);
                            duration.set(
                                ev.data
                                    .get("duration")
                                    .and_then(JsonValue::as_f64)
                                    .filter(|d| d.is_finite())
                                    .unwrap_or_default() as u32,
                            );
                            if let Some(h) = ev.data.get("height").and_then(JsonValue::as_u64) {
                                if h > 0 {
                                    height.set(h as u32);
                                }
                            }
                            if let Some(eng) = ev.data.get("engine").and_then(JsonValue::as_str) {
                                engine.set(eng.to_owned());
                            }
                            error_detail.set(String::new());
                            phase.set(Phase::Playing);
                        }
                        "progress" => {
                            if phase.get() == Phase::Playing {
                                if let Some(live) =
                                    ev.data.get("buffered").and_then(JsonValue::as_bool)
                                {
                                    buffered.set(live);
                                }
                                if let Some(d) = ev.data.get("duration").and_then(JsonValue::as_f64)
                                {
                                    if d.is_finite()
                                        && (d > 0.0 || ev.data.get("buffered").is_some())
                                    {
                                        duration.set(d as u32);
                                    }
                                }
                                if let Some(t) =
                                    ev.data.get("currentTime").and_then(JsonValue::as_f64)
                                {
                                    if t.is_finite() && t >= 0.0 {
                                        seconds.set(t as u32);
                                        if let Source::Movie(id) = source {
                                            if duration.get() > 0 {
                                                s.progress.set(Some((
                                                    id,
                                                    generation,
                                                    (t * 100. / f64::from(duration.get())).min(100.)
                                                        as u8,
                                                )));
                                            }
                                        }
                                    }
                                }
                                if let Some(h) = ev.data.get("height").and_then(JsonValue::as_u64) {
                                    if h > 0 {
                                        height.set(h as u32);
                                    }
                                }
                                if let Some(eng) = ev.data.get("engine").and_then(JsonValue::as_str)
                                {
                                    if !eng.is_empty() {
                                        engine.set(eng.to_owned());
                                    }
                                }
                                if let Some(sub) =
                                    ev.data.get("subtitle").and_then(JsonValue::as_str)
                                {
                                    subtitle.set(sub.to_owned());
                                }
                            }
                        }
                        "end" => {
                            s.progress.set(None);
                            seconds.set(duration.get());
                            subtitle.set(String::new());
                            phase.set(Phase::Ended);
                        }
                        "error" => {
                            s.progress.set(None);
                            subtitle.set(String::new());
                            if let Some(msg) = ev.data.get("message").and_then(JsonValue::as_str) {
                                error_detail.set(msg.to_owned());
                            }
                            phase.set(Phase::Failed);
                        }
                        _ => {}
                    }
                }),
        );
    } else {
        phase.set(Phase::Failed);
    }

    let retry = move || phase.get().stops_playback();
    let seek = move |target: f32| {
        let t = target.clamp(0., duration.get() as f32);
        match phase.get() {
            Phase::Playing if duration.get() > 0 => {
                handle.command("seek", json!({ "seconds": f64::from(t) }));
                seconds.set(t as u32);
            }
            _ => {}
        }
    };
    let progress = signal(0.);
    stage.child(
        view()
            .flex_1()
            .p_6()
            .gap_2()
            .bg_linear_to_b()
            .gradient_from(rgba(0x05091440))
            .gradient_via(rgba(0x05091400))
            .gradient_to(rgba(0x06080dec))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .self_start()
                    .rounded_md()
                    .px_3()
                    .py_1()
                    .bg(rgba(0x07090ec0))
                    .child(view().size(px(8.)).rounded_full().bg(rgb(0xff635c)))
                    .child(
                        text(move || match phase.get() {
                            Phase::Failed => "PLAYBACK ERROR",
                            Phase::Ended => "ENDED",
                            Phase::Opening => "OPENING",
                            Phase::Playing if s.paused.get() => "PAUSED",
                            Phase::Playing if buffered.get() => "TIMESHIFT",
                            Phase::Playing if engine.get() == "RUST + AUDIO" => "RADIO",
                            Phase::Playing => {
                                if matches!(source, Source::Station(_)) {
                                    "LIVE TV"
                                } else {
                                    "VIDEO"
                                }
                            }
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK)),
                    ),
            )
            .child(view().flex_1())
            .child(when(
                move || !subtitle.get().is_empty(),
                move || {
                    view()
                        .self_center()
                        .rounded_md()
                        .px_3()
                        .py_1()
                        .bg(rgba(0x07090ed8))
                        .child(text(move || subtitle.get()).text_sm().text_color(rgb(INK)))
                },
            ))
            .child(when(
                move || phase.get() == Phase::Failed,
                move || {
                    text(move || {
                        let detail = error_detail.get();
                        if detail.is_empty() {
                            "Cannot play this source. Check the file, stream or codec and retry."
                                .to_string()
                        } else {
                            format!("Cannot play this source: {detail}")
                        }
                    })
                    .text_color(rgb(INK))
                },
            ))
            .child(when(
                move || !retry() && (audio_track.get().1 > 1 || sub_track.get().1 > 0),
                move || {
                    view()
                        .flex_row()
                        .gap_2()
                        .child(when(
                            move || audio_track.get().1 > 1,
                            move || {
                                button()
                                    .accessibility_label("Next audio track")
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(CARD))
                                    .focus_visible(|v| v.bg(rgb(FOCUS)))
                                    .on_press(move || handle.command("nextAudio", json!({})))
                                    .child(
                                        text(move || {
                                            let (i, n) = audio_track.get();
                                            format!("Audio {i}/{n}")
                                        })
                                        .text_color(rgb(INK)),
                                    )
                            },
                        ))
                        .child(when(
                            move || sub_track.get().1 > 0,
                            move || {
                                button()
                                    .accessibility_label("Next subtitle track or off")
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(CARD))
                                    .focus_visible(|v| v.bg(rgb(FOCUS)))
                                    .on_press(move || handle.command("nextSubtitle", json!({})))
                                    .child(
                                        text(move || {
                                            let (i, n) = sub_track.get();
                                            if i == 0 {
                                                "Subtitles off".to_string()
                                            } else {
                                                format!("Subtitles {i}/{n}")
                                            }
                                        })
                                        .text_color(rgb(INK)),
                                    )
                            },
                        ))
                },
            ))
            .child(text(detail).text_color(rgb(INK)).text_sm())
            .child(
                text(move || match source {
                    Source::Station(id) => s
                        .data
                        .get()
                        .channels
                        .iter()
                        .find(|c| c.id == id)
                        .map(|c| {
                            if c.title.is_empty() {
                                c.name.clone()
                            } else {
                                c.title.clone()
                            }
                        })
                        .unwrap_or_default(),
                    Source::Movie(_) | Source::Stream(_) => title.clone(),
                })
                .text_4xl()
                .font_weight(FontWeight::SEMIBOLD)
                .style_when(move || s.compact.get(), |v| v.text_2xl())
                .text_color(rgb(INK)),
            )
            .child(
                view()
                    .h(px(20.))
                    .justify_center()
                    .accessible(true)
                    .label("Seek with left and right arrows")
                    .focusable(true)
                    .focus_visible(|v| v.bg(rgb(FOCUS)))
                    .on_key_down(move |e: &KeyEvent| match e.key.as_str() {
                        "ArrowLeft" => seek(seconds.get() as f32 - 5.),
                        "ArrowRight" => seek(seconds.get() as f32 + 5.),
                        _ => {}
                    })
                    .on_layout(move |b: &Bounds<Points>| progress.set(b.size.width.0))
                    .on_press(move |ev: &PressEvent| {
                        if ev.clicks > 0 && progress.get() > 0. {
                            seek(ev.position.x.0 / progress.get() * duration.get() as f32)
                        }
                    })
                    .child(
                        view().h(px(4.)).rounded_full().bg(rgba(0xffffff66)).child(
                            view()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(AMBER))
                                .w(move || {
                                    relative(
                                        (seconds.get() as f32 / duration.get().max(1) as f32)
                                            .min(1.),
                                    )
                                })
                                .child(
                                    view()
                                        .absolute()
                                        .right_0()
                                        .top(px(-4.))
                                        .size(px(12.))
                                        .rounded_full()
                                        .bg(rgb(AMBER)),
                                ),
                        ),
                    ),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .style_when(move || s.compact.get(), |v| v.gap_1())
                    .child(action("Previous", icon(PREV, 21., INK), move || {
                        s.adjacent(source, false)
                    }))
                    .child(
                        button()
                            .size(px(43.))
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(AMBER))
                            .accessibility_label("Pause, resume or replay")
                            .hover(|v| v.bg(rgb(0xffda75)))
                            .focus_visible(|v| v.bg(rgb(INK)))
                            .on_press(move || {
                                if retry() {
                                    s.restart()
                                } else {
                                    s.paused.set(!s.paused.get())
                                }
                            })
                            .child(
                                when(retry, || icon("M4 10a8 8 0 1 1 1 7M4 4v6h6", 22., DARK))
                                    .otherwise(move || {
                                        when(
                                            move || s.paused.get(),
                                            || icon("M6 4l13 8-13 8z", 23., DARK),
                                        )
                                        .otherwise(|| {
                                            view().flex_row().gap_1().child((0..2).map(|_| {
                                                view()
                                                    .w(px(4.))
                                                    .h(px(17.))
                                                    .rounded_full()
                                                    .bg(rgb(DARK))
                                            }))
                                        })
                                    }),
                            ),
                    )
                    .child(action("Next", icon(NEXT, 21., INK), move || {
                        s.adjacent(source, true)
                    }))
                    .child(action(
                        "Toggle mute",
                        when(move || s.muted.get(), || icon(SILENT, 22., INK))
                            .otherwise(|| icon(SOUND, 22., INK)),
                        move || s.muted.set(!s.muted.get()),
                    ))
                    .child(
                        text(move || {
                            format!("{}  /  {}", clock(seconds.get()), clock(duration.get()))
                        })
                        .text_sm()
                        .text_color(rgb(INK)),
                    )
                    .child(view().flex_1())
                    .child(when(
                        move || {
                            (height.get() > 0 || !engine.get().is_empty())
                                && !s.compact.get()
                                && s.data.get().diagnostics
                        },
                        move || {
                            text(move || {
                                let h = height.get();
                                let eng = engine.get();
                                match (h > 0, !eng.is_empty()) {
                                    (true, true) => format!("{h}p · {eng}"),
                                    (true, false) => format!("{h}p"),
                                    (false, true) => eng,
                                    (false, false) => String::new(),
                                }
                            })
                            .text_sm()
                            .text_color(rgb(INK))
                        },
                    ))
                    .child(when(
                        move || !s.full.get(),
                        move || {
                            action("Playback settings", icon(SETTINGS, 21., INK), move || {
                                s.switch(Page::Settings)
                            })
                        },
                    ))
                    .child(action(
                        "Toggle full screen",
                        when(move || s.full.get(), || icon(EXIT, 22., INK))
                            .otherwise(|| icon(FULL, 22., INK)),
                        move || s.fullscreen(!s.full.get()),
                    )),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_json_keeps_headers_remaps_preferred_route_and_filters_unsafe_urls() {
        let routes = vec![
            StreamRoute {
                url: "file://host.example/bad.mp4".into(),
                label: None,
                user_agent: None,
                referer: None,
            },
            StreamRoute {
                url: "http://127.0.0.1:8080/live.ts".into(),
                label: Some("Primary".into()),
                user_agent: Some("FerriteTest/1.0".into()),
                referer: Some("https://portal.invalid/".into()),
            },
            StreamRoute {
                url: "http://127.0.0.1:8080/backup.ts".into(),
                label: Some("Backup".into()),
                user_agent: None,
                referer: None,
            },
        ];
        let req = build_request_json(
            7,
            &routes,
            2,
            false,
            true,
            0.8,
            "auto",
            &NetworkPolicy::default(),
            None,
        )
        .expect("valid route");
        assert_eq!(req["generation"], 7);
        assert_eq!(req["preferredRoute"], 1);
        assert_eq!(req["muted"], true);
        assert_eq!(req["routes"].as_array().unwrap().len(), 2);
        assert_eq!(req["routes"][0]["userAgent"], "FerriteTest/1.0");
        assert_eq!(req["routes"][0]["referer"], "https://portal.invalid/");
    }
}
