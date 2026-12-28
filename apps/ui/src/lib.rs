//! The look shared by the client and the server's admin app: the colors and
//! icons of the prototype (`HcApp.html`), always dark.

pub mod icon;

use nsh_base::button;
use nsh_core::{
    color::{Rgba, rgb},
    element::AdaptiveColor,
    prelude::*,
};

pub const BACKGROUND: Rgba = rgb(0x0d1118);
pub const CARD: Rgba = rgb(0x151b25);
pub const RAISED: Rgba = rgb(0x212a37);
pub const LINE: Rgba = rgb(0x27303c);
pub const INK: Rgba = rgb(0xf2f5fa);
pub const MUTED: Rgba = rgb(0x97a6b9);
/// Actions and what is selected.
pub const MINT: Rgba = rgb(0x58e0c2);
/// Text on [`MINT`].
pub const ON_MINT: Rgba = rgb(0x0b2722);
/// Behind a selected item.
pub const MINT_DIM: Rgba = rgb(0x173630);
/// Prices rise in red and fall in green.
pub const RISE: Rgba = rgb(0xff808a);
pub const FALL: Rgba = rgb(0x4cd7a5);
/// The benchmark's line.
pub const BLUE: Rgba = rgb(0x879eff);
pub const AMBER: Rgba = rgb(0xf9be77);

/// The color of a change in price or profit.
pub fn trend(value: f64) -> Rgba {
    if value > 0.0 {
        RISE
    } else if value < 0.0 {
        FALL
    } else {
        MUTED
    }
}

/// `+1.26%` for `0.0126`.
pub fn percent(value: f64) -> String {
    format!("{:+.2}%", value * 100.0)
}

/// A color for a property that follows a signal.
pub fn paint(color: Rgba) -> AdaptiveColor {
    color.into()
}

pub fn card(content: impl IntoElement) -> impl IntoElement {
    view()
        .p_4()
        .rounded(px(16.0))
        .border_1()
        .border_color(LINE)
        .bg(CARD)
        .child(content)
}

pub fn title(label: &'static str) -> impl IntoElement {
    text(label)
        .text_size(px(26.0))
        .font_weight(FontWeight::BOLD)
        .text_color(INK)
}

pub fn heading(label: &'static str) -> impl IntoElement {
    text(label)
        .text_size(px(17.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(INK)
}

pub fn muted(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label).text_size(px(13.0)).text_color(MUTED)
}

/// The one main action of a card. Pale and inert while `busy`.
pub fn primary(
    label: &'static str,
    busy: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    pressable(label, busy, MINT, ON_MINT, on_press)
}

pub fn secondary(
    label: &'static str,
    busy: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    pressable(label, busy, RAISED, INK, on_press)
}

fn pressable(
    label: &'static str,
    busy: Signal<bool>,
    fill: Rgba,
    ink: Rgba,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .h(px(44.0))
        .px_4()
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .bg(fill)
        .opacity(move || if busy.get() { 0.5_f32 } else { 1.0_f32 })
        .active(|s| s.opacity(0.8))
        .on_press(move || {
            if !busy.get() {
                on_press();
            }
        })
        .child(
            text(label)
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink),
        )
}

/// The box around an input.
pub fn field(input: impl IntoElement) -> impl IntoElement {
    view()
        .px_3()
        .py_3()
        .rounded(px(10.0))
        .bg(RAISED)
        .text_color(INK)
        .child(input)
}

/// A choice of one among a few, such as a chart's range.
pub fn segmented(
    labels: &'static [&'static str],
    selected: impl Fn() -> usize + Copy + 'static,
    on_select: impl Fn(usize) + Copy + 'static,
) -> impl IntoElement {
    let items: Vec<_> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            button()
                .flex_1()
                .h(px(34.0))
                .items_center()
                .justify_center()
                .rounded(px(8.0))
                .bg(move || paint(if selected() == i { LINE } else { BACKGROUND }))
                .on_press(move || on_select(i))
                .child(
                    text(*label)
                        .text_size(px(13.0))
                        .text_color(move || paint(if selected() == i { INK } else { MUTED })),
                )
        })
        .collect();
    view()
        .flex_row()
        .p(px(3.0))
        .rounded(px(10.0))
        .bg(BACKGROUND)
        .child(items)
}

/// A name with its value on the right.
pub fn row(
    label: impl IntoReactive<SharedString>,
    value: impl IntoReactive<SharedString>,
    color: Rgba,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .py(px(10.0))
        .child(text(label).text_size(px(14.0)).text_color(MUTED))
        .child(
            text(value)
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .tabular_nums()
                .text_color(color),
        )
}
