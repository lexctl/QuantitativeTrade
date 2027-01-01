pub use hc_ui::{icon, paint, percent};
use nsh_base::button;
use nsh_core::{
    color::{Rgba, rgb},
    prelude::*,
};

pub const NAVY: Rgba = rgb(0x22375d);
pub const BACKGROUND: Rgba = rgb(0xf3f5fa);
pub const CARD: Rgba = rgb(0xffffff);
pub const INK: Rgba = rgb(0x17263e);
pub const MUTED: Rgba = rgb(0x61718a);
pub const LINE: Rgba = rgb(0xe3e8f1);
pub const RAISED: Rgba = rgb(0xeef3fa);
pub const SELECTED: Rgba = rgb(0xe1ecfc);
pub const RISE: Rgba = rgb(0xdb3745);
pub const FALL: Rgba = rgb(0x06835e);
pub const GOLD: Rgba = rgb(0xffce70);
pub const BLUE: Rgba = rgb(0x3266b1);
pub const AMBER: Rgba = rgb(0xa64d18);
pub const HEADER_TEXT: Rgba = rgb(0xd5dfef);

pub fn header(
    label: impl IntoReactive<SharedString>,
    actions: impl IntoElement,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .bg(NAVY)
        .px_4()
        .py_2()
        .gap_2()
        .child(
            view()
                .rounded(px(3.))
                .w(px(5.))
                .h(px(18.))
                .bg(rgb(0xff963c)),
        )
        .child(
            text(label)
                .text_color(CARD)
                .font_weight(FontWeight::BOLD)
                .text_size(px(18.))
                .flex_1()
                .truncate(),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .min_h(px(30.))
                .child(actions),
        )
}

pub fn tabs(
    labels: &'static [&'static str],
    selected: Signal<usize>,
    choose: impl Fn(usize) + Copy + 'static,
) -> impl IntoElement {
    let mut row = view()
        .flex_row()
        .items_center()
        .gap_1()
        .bg(NAVY)
        .px_4()
        .pb_2();
    for (index, &label) in labels.iter().enumerate() {
        let active = move || selected.get() == index;
        row = row.child(
            button()
                .px_2()
                .h(px(32.))
                .justify_center()
                .rounded(px(6.))
                .bg(move || paint(if active() { CARD } else { NAVY }))
                .on_press(move || choose(index))
                .child(
                    text(label)
                        .text_size(px(13.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || paint(if active() { NAVY } else { HEADER_TEXT })),
                ),
        );
    }
    row
}

pub fn header_button(
    label: &'static str,
    busy: Signal<bool>,
    press: impl Fn() + 'static,
) -> impl IntoElement {
    pressable(label, busy, rgb(0x405680), CARD, 30., press)
}

pub fn header_primary(
    label: &'static str,
    busy: Signal<bool>,
    press: impl Fn() + 'static,
) -> impl IntoElement {
    pressable(label, busy, GOLD, INK, 30., press)
}

pub fn trend(value: f64) -> Rgba {
    if value > 0.0 {
        RISE
    } else if value < 0.0 {
        FALL
    } else {
        MUTED
    }
}

pub fn card(content: impl IntoElement) -> impl IntoElement {
    view()
        .p_3()
        .rounded(px(9.))
        .border_1()
        .border_color(LINE)
        .bg(CARD)
        .child(content)
}

pub fn title(label: &'static str) -> impl IntoElement {
    text(label)
        .text_size(px(18.))
        .font_weight(FontWeight::BOLD)
        .text_color(NAVY)
}

pub fn heading(label: &'static str) -> impl IntoElement {
    text(label)
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(NAVY)
}

pub fn muted(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label).text_size(px(13.0)).text_color(MUTED)
}

pub fn primary(
    label: &'static str,
    busy: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    pressable(label, busy, NAVY, CARD, 38., on_press)
}

pub fn secondary(
    label: &'static str,
    busy: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    pressable(label, busy, RAISED, NAVY, 36., on_press)
}

fn pressable(
    label: &'static str,
    busy: Signal<bool>,
    fill: Rgba,
    ink: Rgba,
    height: f32,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .h(px(height))
        .px_3()
        .items_center()
        .justify_center()
        .rounded(px(6.))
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
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink),
        )
}

pub fn field(input: impl IntoElement) -> impl IntoElement {
    view()
        .px_3()
        .py_2()
        .rounded(px(7.))
        .border_1()
        .border_color(LINE)
        .bg(CARD)
        .text_color(INK)
        .child(input)
}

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
                .h(px(32.))
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .bg(move || paint(if selected() == i { NAVY } else { BACKGROUND }))
                .on_press(move || on_select(i))
                .child(
                    text(*label)
                        .text_size(px(13.0))
                        .text_color(move || paint(if selected() == i { CARD } else { MUTED })),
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
