//! Optional Ferrite Linux desktop.
mod catalog;
#[allow(dead_code, unsafe_op_in_unsafe_fn)]
#[path = "../../linux/src/curl_net.rs"]
mod curl_net;
#[path = "../../linux/src/dl.rs"]
mod dl;
mod ferrite_player;
#[path = "../../linux/src/gst_common.rs"]
mod gst_common;
mod player;
mod ui;

use catalog::{Job, Library};
use nsh_base::button;
use nsh_core::{
    desktop::WindowMode,
    element::{
        desktop::{current_window, window},
        input,
    },
    prelude::*,
};
use nsh_platform_linux as platform;
use std::{rc::Rc, time::Duration};
use ui::*;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Live,
    Video,
    Library,
    Guide,
    Shares,
    Plugins,
    Settings,
}
const TABS: [(Page, &str); 7] = [
    (Page::Live, "Live TV"),
    (Page::Video, "Video"),
    (Page::Library, "Library"),
    (Page::Guide, "TV Guide"),
    (Page::Shares, "Shares"),
    (Page::Plugins, "Plugins"),
    (Page::Settings, "Settings"),
];
impl Page {
    fn tv(self) -> bool {
        matches!(self, Self::Live | Self::Guide)
    }
    fn player(self) -> bool {
        self.tv() || self == Self::Video
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Source {
    Station(i64),
    Movie(i64),
    Stream(Option<i64>),
}
#[derive(Clone, Copy)]
struct Session {
    owner: nsh_core::element::Owner,
    source: Signal<Option<Source>>,
    stream: Signal<Option<(String, ferrite_core::StreamRoute)>>,
    guide_day: Signal<i32>,
    progress: Signal<Option<(i64, u64, u8)>>,
    data: Signal<Rc<Library>>,
    page: Signal<Page>,
    tuned: Signal<Option<i64>>,
    movie: Signal<Option<i64>>,
    full: Signal<bool>,
    compact: Signal<bool>,
    paused: Signal<bool>,
    muted: Signal<bool>,
    generation: Signal<u64>,
    notice: Signal<String>,
    busy: Signal<bool>,
    picking: Signal<bool>,
}
impl Session {
    fn select(self, source: Source) {
        self.source.set(Some(source));
        match source {
            Source::Stream(None) => self.page.set(Page::Video),
            Source::Station(id) | Source::Stream(Some(id)) => {
                self.tuned.set(Some(id));
                if !self.page.get().tv() {
                    self.page.set(Page::Live)
                }
            }
            Source::Movie(id) => {
                self.movie.set(Some(id));
                self.page.set(Page::Video)
            }
        }
        self.notice.set(String::new());
        self.restart();
    }
    fn restart(self) {
        self.progress.set(None);
        self.paused.set(false);
        self.generation.set(self.generation.get().wrapping_add(1));
    }
    fn fullscreen(self, enabled: bool) {
        self.full.set(enabled);
        current_window().set_mode(if enabled {
            WindowMode::FullScreen
        } else {
            WindowMode::Normal
        });
    }
    fn switch(self, page: Page) {
        if page == self.page.get() {
            return;
        }
        self.notice.set(String::new());
        let previous = self.source.get();
        if page.tv() {
            if !matches!(self.source.get(), Some(Source::Stream(Some(_)))) || page == Page::Live {
                self.source.set(self.tuned.get().map(Source::Station));
            }
        } else if page == Page::Video {
            if self.source.get() != Some(Source::Stream(None)) {
                self.source.set(self.movie.get().map(Source::Movie));
            }
        }
        if previous != self.source.get() {
            self.restart();
        }
        self.page.set(page);
    }
    fn adjacent(self, source: Source, forward: bool) {
        let data = self.data.get();
        let index = |i: usize, n: usize| {
            if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            }
        };
        match source {
            Source::Stream(None) => {}
            Source::Station(id) | Source::Stream(Some(id)) => {
                if let Some(i) = data.channels.iter().position(|c| c.id == id) {
                    self.select(Source::Station(
                        data.channels[index(i, data.channels.len())].id,
                    ))
                }
            }
            Source::Movie(id) => {
                if let Some(i) = data.media.iter().position(|m| m.id == id) {
                    self.select(Source::Movie(data.media[index(i, data.media.len())].id))
                }
            }
        }
    }
    fn unavailable(self) -> bool {
        self.busy.get() || self.picking.get()
    }

    fn choose(self, folder: bool) {
        self.pick(folder, false)
    }
    fn pick(self, folder: bool, plugin: bool) {
        if self.unavailable() {
            return;
        }
        self.picking.set(true);
        self.owner.run(|| {
            spawn(async move {
                let choice = if plugin {
                    file_dialog()
                        .title("Install a trusted plugin manifest")
                        .open_file()
                        .await
                } else if folder {
                    file_dialog().title("Add media folder").open_folder().await
                } else {
                    file_dialog()
                        .title("Open video, M3U playlist or XMLTV guide")
                        .open_file()
                        .await
                };
                self.picking.set(false);
                match choice {
                    Ok(Some(path)) => self.request(if plugin {
                        Job::Install(path)
                    } else if folder {
                        Job::Folder(path)
                    } else {
                        Job::Open(path)
                    }),
                    Ok(None) => {}
                    Err(_) => self.notice.set("Cannot open the file picker.".into()),
                }
            })
        });
    }
    fn request(self, job: Job) {
        if self.busy.get() {
            if !matches!(job, Job::Refresh) {
                self.notice
                    .set("Catalog busy. Try again when the update finishes.".into())
            }
            return;
        }
        self.busy.set(true);
        let refresh = matches!(job, Job::Refresh);
        let pages = self.data.get().pages.max(1) + usize::from(matches!(job, Job::More));
        let archive = match job {
            Job::Replay(id, _) => Some(id),
            _ => None,
        };
        let generation = self.generation.get();
        let page = self.page.get();
        if !refresh {
            self.notice.set("Updating catalog…".into())
        }
        self.owner.run(|| {
            spawn(async move {
                let result = gtk4::gio::spawn_blocking(move || catalog::run(job, pages))
                    .await
                    .unwrap_or(Err("Catalog operation interrupted."));
                self.busy.set(false);
                let outcome = result.and_then(|(data, status)| {
                    if self
                        .tuned
                        .get()
                        .is_some_and(|id| !data.channels.iter().any(|c| c.id == id))
                    {
                        self.tuned.set(None);
                        if matches!(
                            self.source.get(),
                            Some(Source::Station(_) | Source::Stream(Some(_)))
                        ) {
                            self.source.set(None)
                        }
                    }
                    if self
                        .movie
                        .get()
                        .is_some_and(|id| !data.media.iter().any(|m| m.id == id))
                    {
                        self.movie.set(None);
                        if matches!(self.source.get(), Some(Source::Movie(_))) {
                            self.source.set(None)
                        }
                    }
                    if self.full.get() && self.source.get().is_none() {
                        self.fullscreen(false)
                    }
                    self.data.set(Rc::new(data));
                    status
                });
                match outcome {
                    Ok(r) => {
                        if !refresh {
                            self.notice.set(r.message.clone())
                        }
                        if self.page.get() == page {
                            if let Some(stream) = r.stream {
                                if self.generation.get() == generation
                                    && archive.is_none_or(|id| self.tuned.get() == Some(id))
                                {
                                    self.stream.set(Some(stream));
                                    self.select(Source::Stream(archive));
                                }
                            } else if let Some(id) = r.movie {
                                if self.data.get().media.iter().any(|m| m.id == id) {
                                    self.select(Source::Movie(id))
                                } else {
                                    self.notice.set(
                                        "This item is unavailable in the current library.".into(),
                                    )
                                }
                            } else if r.imported {
                                self.switch(Page::Live);
                                self.notice.set(r.message)
                            }
                        }
                    }
                    Err(e) => self.notice.set(e.into()),
                }
            })
        });
    }
}

fn navigation(s: Session) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .px_5()
        .h(px(64.))
        .gap_6()
        .style_when(move || s.compact.get(), |v| v.gap_3().px_3())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .mr_2()
                .child(brand())
                .child(when(
                    move || !s.compact.get(),
                    || {
                        text("Ferrite")
                            .font_weight(FontWeight::BOLD)
                            .text_xl()
                            .text_color(rgb(INK))
                    },
                )),
        )
        .child(TABS.into_iter().map(move |(tab, name)| {
            let selected = move || s.page.get() == tab;
            button()
                .h_full()
                .justify_center()
                .selected(selected)
                .hover(|v| v.bg(rgb(CARD)))
                .focus_visible(|v| v.bg(rgb(FOCUS)))
                .on_press(move || s.switch(tab))
                .child(
                    text(name)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(MUTED))
                        .style_when(selected, |t| t.text_color(rgb(INK))),
                )
                .child(when(selected, || {
                    view()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .h(px(2.))
                        .w_full()
                        .rounded_full()
                        .bg(rgb(AMBER))
                }))
        }))
        .child(view().flex_1())
        .child(
            button()
                .flex_row()
                .items_center()
                .gap_2()
                .p_2()
                .rounded_lg()
                .hover(|v| v.bg(rgb(CARD)))
                .focus_visible(|v| v.bg(rgb(FOCUS)))
                .disabled(move || s.unavailable())
                .on_press(move || s.choose(false))
                .child(icon("M12 5v14M5 12h14", 16., MUTED))
                .child(text("Open file").text_sm().text_color(rgb(INK))),
        )
}

fn search(label: &'static str, query: Signal<String>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .h(px(38.))
        .rounded_lg()
        .bg(rgb(CARD))
        .child(icon(SEARCH, 18., MUTED))
        .child(
            input()
                .flex_1()
                .text_sm()
                .text_color(rgb(INK))
                .label(label)
                .placeholder(label)
                .placeholder_color(Hsla::from(rgb(MUTED)))
                .on_change(move |q: &str| query.set(q.trim().to_lowercase())),
        )
}
fn hint(message: impl Into<String>) -> impl IntoElement {
    text(message.into()).text_sm().text_color(rgb(MUTED))
}
fn primary(s: Session, label: &'static str, action: impl Fn() + 'static) -> impl IntoElement {
    button()
        .px_4()
        .py_3()
        .rounded_lg()
        .bg(rgb(AMBER))
        .hover(|v| v.bg(rgb(0xffdd77)))
        .focus_visible(|v| v.bg(rgb(INK)))
        .disabled(move || s.unavailable())
        .style_when(move || s.unavailable(), |v| v.opacity(0.6))
        .on_press(action)
        .child(
            text(label)
                .text_color(rgb(DARK))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

fn sidebar(s: Session) -> impl IntoElement {
    let group = signal(String::new());
    let expanded = signal(false);
    let query = signal(String::new());
    let limit = signal(60usize);
    view()
        .flex_1()
        .w(px(282.))
        .style_when(move || s.compact.get(), |v| v.w(px(220.)))
        .bg(rgb(0x16171d))
        .p_4()
        .gap_3()
        .child(
            button()
                .flex_row()
                .justify_between()
                .items_center()
                .rounded_md()
                .p_1()
                .focus_visible(|v| v.bg(rgb(FOCUS)))
                .hover(|v| v.bg(rgb(CARD)))
                .on_press(move || expanded.set(!expanded.get()))
                .child(
                    text(move || {
                        if group.get().is_empty() {
                            "All channels".to_string()
                        } else {
                            group.get()
                        }
                    })
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK))
                    .flex_1(),
                )
                .child(icon(CHEVRON, 20., INK)),
        )
        .child(when(
            move || expanded.get(),
            move || {
                let mut groups = std::collections::BTreeSet::new();
                groups.insert(String::new());
                for c in &s.data.get().channels {
                    groups.insert(c.group.clone());
                }
                scroll().flex_1().child(groups.into_iter().map(move |name| {
                    let label = if name.is_empty() {
                        "All channels"
                    } else {
                        &name
                    }
                    .to_string();
                    button()
                        .p_2()
                        .rounded_md()
                        .hover(|v| v.bg(rgb(CARD)))
                        .focus_visible(|v| v.bg(rgb(FOCUS)))
                        .on_press(move || {
                            group.set(name.clone());
                            expanded.set(false);
                            limit.set(60)
                        })
                        .child(text(label).text_color(rgb(INK)))
                }))
            },
        ))
        .child(search("Search channels", query))
        .child(scroll().flex_1().child(dynamic(move || {
            let data = s.data.get();
            let q = query.get();
            let g = group.get();
            let mut rows = view();
            let mut n = 0;
            for c in &data.channels {
                if (!g.is_empty() && g != c.group)
                    || (!q.is_empty()
                        && !c.name.to_lowercase().contains(&q)
                        && !c.title.to_lowercase().contains(&q))
                {
                    continue;
                }
                if n == limit.get() {
                    rows = rows.child(primary(s, "Show more", move || limit.set(limit.get() + 60)));
                    break;
                }
                n += 1;
                let id = c.id;
                let tuned = move || s.tuned.get() == Some(id);
                let badge = c
                    .name
                    .split_whitespace()
                    .filter_map(|w| w.chars().next())
                    .take(2)
                    .collect::<String>()
                    .to_uppercase();
                let color = [
                    0x247769, 0x557432, 0x9d4068, 0x3562a5, 0xb44b1c, 0x6949a7, 0x825540, 0x237390,
                ][(id.saturating_sub(1) as usize) % 8];
                rows = rows.child(
                    button()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .p_3()
                        .rounded_lg()
                        .selected(tuned)
                        .style_when(tuned, |v| v.bg(rgb(0x352d20)))
                        .hover(|v| v.bg(rgb(0x292b33)))
                        .focus_visible(|v| v.bg(rgb(FOCUS)))
                        .on_press(move || s.select(Source::Station(id)))
                        .child(
                            view()
                                .size(px(39.))
                                .rounded_lg()
                                .items_center()
                                .justify_center()
                                .bg(rgb(color))
                                .child(
                                    text(badge)
                                        .text_color(rgb(INK))
                                        .font_weight(FontWeight::BOLD),
                                ),
                        )
                        .child(
                            view()
                                .flex_1()
                                .gap_1()
                                .child(
                                    text(c.name.clone())
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK)),
                                )
                                .child(
                                    text(if !data.previews || c.title.is_empty() {
                                        c.group.clone()
                                    } else {
                                        c.title.clone()
                                    })
                                    .text_xs()
                                    .text_color(rgb(MUTED)),
                                ),
                        )
                        .child(when(tuned, || icon(LEVEL, 18., AMBER))),
                );
            }
            if n == 0 {
                rows = rows.child(hint(if data.channels.is_empty() {
                    "Open an M3U playlist to add channels."
                } else {
                    "No matching channels"
                }))
            }
            rows
        })))
}

fn guide(s: Session) -> impl IntoElement {
    use gtk4::glib::DateTime;
    let data = s.data.get();
    let mut panel = view().h(px(220.)).gap_2().p_3();
    let Some(c) = data.channels.iter().find(|c| Some(c.id) == s.tuned.get()) else {
        return panel.child(hint(
            "Choose a channel and import an XMLTV file for its schedule.",
        ));
    };
    let id = c.id;
    let offset = s.guide_day.get();
    let day = DateTime::now_local()
        .and_then(|now| now.add_days(offset))
        .and_then(|d| DateTime::from_local(d.year(), d.month(), d.day_of_month(), 0, 0, 0.));
    let Ok(day) = day else {
        return panel.child(hint("Date unavailable."));
    };
    let Ok(end) = day.add_days(1) else {
        return panel.child(hint("Date unavailable."));
    };
    let label = day.format("%a %d %b %Y").unwrap_or_default().to_string();
    let mut bar = view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(action("Previous day", icon(PREV, 18., INK), move || {
            s.guide_day.set(offset - 1)
        }))
        .child(text(label).text_color(rgb(INK)))
        .child(action("Next day", icon(NEXT, 18., INK), move || {
            s.guide_day.set(offset + 1)
        }))
        .child(primary(s, "Today", move || s.guide_day.set(0)));
    if c.has_catchup {
        bar = bar.child(primary(s, "−5 min", move || {
            s.request(Job::Replay(id, None))
        }));
    }
    bar = bar.child(primary(s, "Live", move || s.select(Source::Station(id))));
    let range = (day.to_unix(), end.to_unix());
    let shows = signal(None);
    spawn(async move {
        let result = gtk4::gio::spawn_blocking(move || catalog::schedule(id, range.0, range.1))
            .await
            .unwrap_or(Err("Guide interrupted."));
        shows.set(Some(Rc::new(result)));
    });
    panel = panel.child(bar);
    panel.child(scroll().flex_1().child(dynamic(move || {
        let mut rows = view().gap_1();
        let Some(result) = shows.get() else {
            return rows.child(hint("Loading schedule…"));
        };
        let programmes = match result.as_ref() {
            Err(e) => return rows.child(hint(*e)),
            Ok(list) if list.is_empty() => return rows.child(hint("No programmes for this day.")),
            Ok(list) => list,
        };
        let time = |ts| {
            DateTime::from_unix_local(ts)
                .and_then(|d| d.format("%H:%M"))
                .unwrap_or_default()
        };
        for p in programmes {
            let slot = (p.id, p.start_ts, p.stop_ts);
            let mut line = view()
                .flex_row()
                .items_center()
                .gap_2()
                .p_2()
                .bg(rgb(if p.is_live { 0x352d20 } else { CARD }))
                .child(hint(format!("{}–{}", time(p.start_ts), time(p.stop_ts))))
                .child(
                    view()
                        .flex_1()
                        .child(text(p.title.clone()).text_color(rgb(INK)))
                        .child(hint(
                            p.description
                                .clone()
                                .or_else(|| p.subtitle.clone())
                                .unwrap_or_default(),
                        )),
                );
            if p.catchup_url.is_some() {
                line = line.child(primary(
                    s,
                    if p.is_live { "Start over" } else { "Replay" },
                    move || s.request(Job::Replay(id, Some(slot))),
                ));
            }
            rows = rows.child(line);
        }
        rows
    })))
}

fn row(
    s: Session,
    label: String,
    detail: String,
    accessory: impl IntoElement,
    action: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .flex_row()
        .items_center()
        .gap_4()
        .p_4()
        .rounded_lg()
        .bg(rgb(CARD))
        .hover(|v| v.bg(rgb(0x303039)))
        .focus_visible(|v| v.bg(rgb(FOCUS)))
        .disabled(move || s.unavailable())
        .style_when(move || s.unavailable(), |v| v.opacity(0.6))
        .on_press(action)
        .child(
            view()
                .flex_1()
                .gap_1()
                .child(text(label).text_color(rgb(INK)))
                .child(hint(detail)),
        )
        .child(accessory)
}
fn toggle(
    s: Session,
    label: String,
    detail: String,
    on: bool,
    action: impl Fn() + 'static,
) -> impl IntoElement {
    row(
        s,
        label,
        detail,
        view()
            .flex_row()
            .items_center()
            .gap_3()
            .child(text(if on { "On" } else { "Off" }).text_color(rgb(INK)))
            .child(switch(move || on)),
        action,
    )
}
fn collection(s: Session, page: Page) -> impl IntoElement {
    let (title, subtitle) = match page {
        Page::Library => (
            "Library",
            "Open a file or add a folder in Shares. Select a title to play it.",
        ),
        Page::Shares => (
            "Shares",
            "Index a local folder or mounted share. Select a folder to scan it again.",
        ),
        Page::Plugins => (
            "Plugins",
            "Install trusted manifests only. Run sends requests for network actions. Built-ins use the selected video.",
        ),
        _ => ("Playback", "Changes are saved in this desktop catalog."),
    };
    let mut content = view()
        .w_full()
        .max_w(px(820.))
        .gap_3()
        .child(
            text(title)
                .text_3xl()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(INK)),
        )
        .child(hint(subtitle));
    if page == Page::Plugins {
        content = content.child(primary(s, "Install manifest", move || s.pick(false, true)));
    }
    if page == Page::Shares {
        content = content.child(
            view()
                .flex_row()
                .child(primary(s, "Add folder", move || s.choose(true))),
        )
    }
    if page == Page::Library {
        let query = signal(String::new());
        let count = signal(40usize);
        content = content
            .child(search("Search library", query))
            .child(dynamic(move || {
                let q = query.get();
                let mut rows = view().gap_2();
                let data = s.data.get();
                let mut n = 0;
                for item in &data.media {
                    if !item.title.to_lowercase().contains(&q) {
                        continue;
                    }
                    if n >= count.get() {
                        rows = rows
                            .child(primary(s, "Show more", move || count.set(count.get() + 40)));
                        return rows;
                    }
                    n += 1;
                    let id = item.id;
                    rows = rows.child(row(
                        s,
                        item.title.clone(),
                        item.kind.clone(),
                        icon("M6 4l13 8-13 8z", 21., AMBER),
                        move || s.select(Source::Movie(id)),
                    ));
                }
                if data.more_media {
                    rows = rows.child(primary(s, "Load more titles", move || {
                        count.set(count.get() + 40);
                        s.request(Job::More)
                    }));
                } else if n == 0 {
                    rows = rows.child(hint(if q.is_empty() {
                        "Your library is empty."
                    } else {
                        "No matching titles"
                    }))
                }
                rows
            }));
    } else {
        content = content.child(dynamic(move || {
            let data = s.data.get();
            let mut rows = view().gap_2();
            match page {
                Page::Shares => {
                    for (id, name, count) in &data.folders {
                        let id = *id;
                        rows = rows.child(row(
                            s,
                            name.clone(),
                            format!("{count} items"),
                            hint("Rescan"),
                            move || s.request(Job::Scan(id)),
                        ));
                    }
                }
                Page::Plugins => {
                    for plugin in &data.plugins {
                        let id = plugin.identifier.clone();
                        let on = plugin.enabled;
                        rows = rows.child(toggle(
                            s,
                            plugin.name.clone(),
                            plugin.description.clone(),
                            on,
                            move || s.request(Job::Plugin(id.clone(), !on)),
                        ));
                        if on {
                            for item in &plugin.menu_items {
                                let item = item.clone();
                                let id = plugin.identifier.clone();
                                let label = if item.action_target == "metadata.enrich_all"
                                    && plugin.is_builtin
                                {
                                    "Refresh selected video metadata".to_string()
                                } else {
                                    item.title.clone()
                                };
                                let detail = if matches!(
                                    item.action_type.as_str(),
                                    "webhook" | "open-stream"
                                ) {
                                    let host =
                                        ferrite_core::ParsedHttpUrl::parse(&item.action_target)
                                            .map(|u| u.host)
                                            .unwrap_or_default();
                                    format!("{} · {host}", item.action_type)
                                } else if plugin.is_builtin {
                                    s.movie
                                        .get()
                                        .and_then(|mid| data.media.iter().find(|m| m.id == mid))
                                        .map(|m| m.title.clone())
                                        .unwrap_or_else(|| "Select a library video first".into())
                                } else {
                                    item.action_type.clone()
                                };
                                rows = rows.child(row(s, label, detail, hint("Run"), move || {
                                    let progress = s.progress.get().and_then(|(id, g, pct)| {
                                        (s.source.get() == Some(Source::Movie(id))
                                            && s.movie.get() == Some(id)
                                            && g == s.generation.get())
                                        .then_some(pct)
                                    });
                                    s.request(Job::Action(
                                        id.clone(),
                                        item.clone(),
                                        s.movie.get(),
                                        progress,
                                    ))
                                }));
                            }
                        }
                    }
                }
                _ => {
                    for (key, name, detail, enabled) in [
                        (
                            "engine_preference",
                            "Prefer libmpv and local timeshift",
                            "Buffer live TV for rewind on the next tune. Requires libmpv. Some network settings require the default player.",
                            data.prefer_mpv,
                        ),
                        (
                            "background_play_offscreen",
                            "Background playback",
                            "Keep playing while browsing the library, shares or plugins.",
                            data.background,
                        ),
                        (
                            "preview_enabled",
                            "Programme previews",
                            "Show current programme titles in the channel list.",
                            data.previews,
                        ),
                        (
                            "show_diagnostics_hud",
                            "Playback details",
                            "Show the decoded video resolution in the player.",
                            data.diagnostics,
                        ),
                    ] {
                        rows = rows.child(toggle(
                            s,
                            name.to_string(),
                            detail.to_string(),
                            enabled,
                            move || s.request(Job::Preference(key, !enabled)),
                        ));
                    }
                }
            }
            rows
        }));
    }
    scroll()
        .flex_1()
        .child(view().items_center().p_6().child(content))
}

#[component]
fn Desktop() -> impl IntoElement {
    window().id("main").content(|| {
        let s = Session {
            owner: nsh_core::element::Owner::current(),
            data: signal(Rc::new(Library::default())),
            page: signal(Page::Live),
            tuned: signal(None),
            movie: signal(None),
            source: signal(None),
            stream: signal(None),
            guide_day: signal(0),
            progress: signal(None),
            full: signal(false),
            compact: signal(false),
            muted: signal(false),
            paused: signal(false),
            generation: signal(0),
            notice: signal(String::new()),
            busy: signal(false),
            picking: signal(false),
        };
        s.request(Job::Refresh);
        set_interval(Duration::from_secs(60), move || {
            if !s.picking.get() {
                s.request(Job::Refresh)
            }
        });
        view()
            .flex_1()
            .bg(rgb(DARK))
            .on_layout(move |b: &Bounds<Points>| s.compact.set(b.size.width.0 < 960.))
            .on_key_down(move |e: &KeyEvent| {
                if s.full.get() && e.key.as_str() == "Escape" {
                    s.fullscreen(false)
                }
            })
            .child(
                view()
                    .style_when(move || s.full.get(), |v| v.hidden())
                    .child(navigation(s)),
            )
            .child(when(
                move || !s.notice.get().is_empty() && !s.full.get(),
                move || {
                    button()
                        .p_2()
                        .bg(rgb(0x352d20))
                        .on_press(move || s.notice.set(String::new()))
                        .child(text(move || s.notice.get()).text_sm().text_color(rgb(INK)))
                },
            ))
            .child(
                view()
                    .flex_row()
                    .flex_1()
                    .style_when(move || !s.page.get().player(), |v| v.hidden())
                    .child(
                        view()
                            .style_when(move || s.full.get() || !s.page.get().tv(), |v| v.hidden())
                            .child(sidebar(s)),
                    )
                    .child(
                        view()
                            .flex_1()
                            .child(dynamic(move || {
                                let generation = s.generation.get();
                                match s.source.get() {
                                    Some(source) => {
                                        player::stage(s, source, generation).into_element()
                                    }
                                    None => view()
                                        .flex_1()
                                        .items_center()
                                        .justify_center()
                                        .gap_4()
                                        .bg(rgb(0x0b0d13))
                                        .child(brand())
                                        .child(
                                            text(move || {
                                                if s.page.get() == Page::Video {
                                                    "Open a video"
                                                } else if s.data.get().channels.is_empty() {
                                                    "Add your channels"
                                                } else {
                                                    "Choose a channel"
                                                }
                                            })
                                            .text_2xl()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(INK)),
                                        )
                                        .child(hint(
                                            "Open a local video, M3U playlist or XMLTV guide.",
                                        ))
                                        .child(primary(s, "Open file", move || s.choose(false)))
                                        .into_element(),
                                }
                            }))
                            .child(when(
                                move || s.page.get() == Page::Guide && !s.full.get(),
                                move || dynamic(move || guide(s)),
                            )),
                    ),
            )
            .child(dynamic(move || {
                let page = s.page.get();
                if page.player() {
                    view().hidden().into_element()
                } else {
                    collection(s, page).into_element()
                }
            }))
    })
}

fn main() -> impl std::process::Termination {
    let components = platform::Components::default();
    components.register(
        ferrite_player::COMPONENT_NAME,
        Rc::new(ferrite_player::create_component),
    );
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<Desktop>()),
        platform::AppOptions {
            title: "Ferrite".to_owned(),
            app_id: "io.ngjames.ferrite.nsh".to_owned(),
            size: (1280, 760),
            components,
            ..Default::default()
        },
    )
}
