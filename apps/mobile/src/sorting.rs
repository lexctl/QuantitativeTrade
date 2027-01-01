use crate::theme::{MUTED, NAVY, paint};
use nsh_base::button;
use nsh_core::prelude::*;
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Order {
    pub column: usize,
    pub descending: bool,
}

impl Order {
    pub fn cmp<T: PartialOrd + ?Sized>(self, left: &T, right: &T) -> Ordering {
        let order = left.partial_cmp(right).unwrap_or(Ordering::Equal);
        if self.descending { order.reverse() } else { order }
    }

    pub fn optional<T: PartialOrd>(self, left: Option<T>, right: Option<T>) -> Ordering {
        match (left, right) {
            (Some(left), Some(right)) => self.cmp(&left, &right),
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (None, None) => Ordering::Equal,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Sort(pub Signal<Option<Order>>);

impl Sort {
    pub fn new() -> Self {
        Self(signal(None))
    }

    pub fn apply<T>(self, mut rows: Vec<T>, compare: impl Fn(Order, &T, &T) -> Ordering) -> Vec<T> {
        if let Some(order) = self.0.get() {
            rows.sort_by(|left, right| compare(order, left, right));
        }
        rows
    }

    pub fn heading(self, index: usize, label: &'static str, descending: bool) -> impl IntoElement {
        self.heading_with(index, label, descending, || {})
    }

    pub fn heading_with(
        self,
        index: usize,
        label: &'static str,
        descending: bool,
        changed: impl Fn() + 'static,
    ) -> impl IntoElement {
        let selected = move || self.0.get().filter(|order| order.column == index);
        button()
            .h(px(32.0))
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .on_press(move || {
                self.0.set(Some(Order {
                    column: index,
                    descending: selected().map_or(descending, |order| !order.descending),
                }));
                changed();
            })
            .child(text(label).text_size(px(12.0)).text_color(move || {
                paint(if selected().is_some() { NAVY } else { MUTED })
            }).truncate())
            .child(text(move || match selected() {
                None => "↕",
                Some(order) if order.descending => "▼",
                Some(_) => "▲",
            }).text_size(px(10.0)).text_color(NAVY))
    }

    pub fn headings(self, labels: &'static [(&'static str, bool)]) -> impl IntoElement {
        let mut row = view().flex_row().items_center().gap_3().justify_between().min_w(relative(1.0));
        for (index, &(name, descending)) in labels.iter().enumerate() {
            row = row.child(self.heading(index, name, descending));
        }
        scroll().horizontal().h(px(32.0)).child(row)
    }
}
