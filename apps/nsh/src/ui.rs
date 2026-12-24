//! Presentation shared by the player, guide and playback settings.
use nsh_base::button;
use nsh_core::{
    canvas::{LineCap, LineJoin},
    prelude::*,
};

pub(super) const INK: u32 = 0xfafafc;
pub(super) const MUTED: u32 = 0xaaaebd;
pub(super) const AMBER: u32 = 0xfbbf24;
pub(super) const DARK: u32 = 0x101116;
pub(super) const CARD: u32 = 0x202127;
pub(super) const FOCUS: u32 = 0x395679;

pub(super) const SEARCH: &str = "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0M15 15l6 6";
pub(super) const CHEVRON: &str = "M6 9l6 6 6-6";
pub(super) const LEVEL: &str = "M4 10v4M9 5v14M14 8v8M19 3v18";
pub(super) const PREV: &str = "M6 5v14M19 5 9 12l10 7z";
pub(super) const NEXT: &str = "M18 5v14M5 5l10 7-10 7z";
pub(super) const SOUND: &str = "M3 9v6h4l5 4V5L7 9zM16 9q3 3 0 6M19 6q6 6 0 12";
pub(super) const SILENT: &str = "M3 9v6h4l5 4V5L7 9zM16 10l5 5M21 10l-5 5";
pub(super) const FULL: &str = "M3 9V3h6M15 3h6v6M21 15v6h-6M9 21H3v-6";
pub(super) const EXIT: &str = "M3 9h6V3M15 3v6h6M21 15h-6v6M9 21v-6H3";
pub(super) const SETTINGS: &str =
    "M4 7h8m4 0h4M4 17h4m4 0h8M16 7a2 2 0 1 1-4 0 2 2 0 1 1 4 0M12 17a2 2 0 1 1-4 0 2 2 0 1 1 4 0";

pub(super) fn icon(path: &str, size: f32, color: u32) -> impl IntoElement {
    canvas(
        Painter::new()
            .scale(size / 24., size / 24.)
            .line_cap(LineCap::Round)
            .line_join(LineJoin::Round)
            .line_width(1.85)
            .stroke_color(rgb(color))
            .stroke_svg(path),
    )
    .size(px(size))
}

// Use the paths from assets/icon/ferrite.svg with the minimal desktop features.
pub(super) fn brand() -> impl IntoElement {
    view().rounded_lg().bg(rgb(0x0f172a)).child(
        canvas(
            Painter::new()
                .scale(36. / 512., 36. / 512.)
                .fill_color(rgb(0x377bfa))
                .fill_svg("M140 132H304V188H204V236H284V290H204V380H140Z")
                .fill_color(rgb(0x38bdf8))
                .fill_svg("M304 202L404 264L304 326Z"),
        )
        .size(px(36.)),
    )
}
pub(super) fn action(
    label: &'static str,
    content: impl IntoElement,
    press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .size(px(38.))
        .items_center()
        .justify_center()
        .rounded_lg()
        .hover(|s| s.bg(rgba(0xffffff30)))
        .focus_visible(|s| s.bg(rgb(FOCUS)))
        .on_press(press)
        .child(content)
}

pub(super) fn switch(on: impl Fn() -> bool + Copy + 'static) -> impl IntoElement {
    view()
        .w(px(46.))
        .p_1()
        .rounded_full()
        .bg(rgb(0x636775))
        .style_when(on, |s| s.bg(rgb(AMBER)).items_end())
        .child(
            view()
                .size(px(16.))
                .rounded_full()
                .bg(rgb(INK))
                .style_when(on, |s| s.bg(rgb(DARK))),
        )
}

pub(super) fn clock(seconds: u32) -> String {
    let min = seconds / 60;
    if min >= 60 {
        format!("{}:{:02}:{:02}", min / 60, min % 60, seconds % 60)
    } else {
        format!("{min:02}:{:02}", seconds % 60)
    }
}
