use super::*;
use crate::server::{TickPoint, TickSeries};
use chrono::NaiveDate;

#[derive(Clone, Copy)]
struct Replay {
    series: Signal<TickSeries>,
    playing: Signal<bool>,
    cursor: Signal<usize>,
    task: Task,
}

impl Replay {
    fn load(self, session: Session, state: State, date: Option<NaiveDate>) {
        if self.task.busy.get_untracked() {
            return;
        }
        let Some(instrument) = state.detail.get_untracked() else {
            return;
        };
        self.task.busy.set(true);
        self.task.message.set("读取快照…".into());
        spawn(async move {
            let result = session
                .server
                .get_untracked()
                .ticks(&instrument.symbol, date)
                .await;
            match result {
                Ok(series) => {
                    self.playing.set(false);
                    self.cursor.set(series.points.len());
                    self.task.message.set(if series.points.is_empty() {
                        "暂无快照，加入自选后盘中开始积累".into()
                    } else {
                        String::new()
                    });
                    self.series.set(series);
                }
                Err(error) => self.task.message.set(error),
            }
            self.task.busy.set(false);
        });
    }

    fn step(self, session: Session, state: State, older: bool) {
        let selected = self.series.with_untracked(|series| {
            let index = series
                .dates
                .iter()
                .position(|day| Some(*day) == series.date)?;
            let next = if older {
                index + 1
            } else {
                index.checked_sub(1)?
            };
            series.dates.get(next).copied()
        });
        if selected.is_some() {
            self.load(session, state, selected);
        }
    }
}

pub(super) fn panel(session: Session, state: State) -> impl IntoElement {
    let replay = Replay {
        series: signal(TickSeries::default()),
        playing: signal(false),
        cursor: signal(0),
        task: Task::new(),
    };
    let width = signal(0.0f32);
    let decimals = state.detail.with_untracked(|item| {
        item.as_ref()
            .map(|item| symbol_decimals(&item.symbol))
            .unwrap_or(2)
    });
    replay.load(session, state, None);
    spawn(async move {
        loop {
            timer(Duration::from_millis(200)).await;
            if !replay.playing.get_untracked() {
                continue;
            }
            let length = replay.series.with_untracked(|series| series.points.len());
            let next = (replay.cursor.get_untracked() + length.div_ceil(150)).min(length);
            replay.cursor.set(next);
            if next == length {
                replay.playing.set(false);
            }
        }
    });
    spawn(async move {
        loop {
            timer(Duration::from_secs(15)).await;
            let now = DateTime::<Utc>::from(SystemTime::now()) + chrono::Duration::hours(8);
            let latest = replay.series.with_untracked(|series| {
                series.date == series.dates.first().copied()
                    && replay.cursor.get_untracked() == series.points.len()
            });
            if latest
                && !replay.playing.get_untracked()
                && now.weekday().number_from_monday() <= 5
                && matches!(now.hour()*60+now.minute(),570..=690|780..=900)
            {
                replay.load(session, state, None);
            }
        }
    });
    card(
        view()
            .gap(px(8.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(heading("分时回放"))
                    .child(
                        text(move || {
                            replay.series.with(|series| {
                                series.date.map(|date| date.to_string()).unwrap_or_default()
                            })
                        })
                        .text_color(MUTED),
                    ),
            )
            .child(when(
                move || replay.cursor.get() > 0,
                move || {
                    view()
                        .gap(px(6.0))
                        .child(
                            text(move || {
                                replay.series.with(|series| {
                                    let count = replay.cursor.get();
                                    series
                                        .points
                                        .get(count.saturating_sub(1))
                                        .map(|point| {
                                            format!(
                                                "{}    {:.*}    {count}/{}",
                                                point.time,
                                                decimals,
                                                point.price,
                                                series.points.len()
                                            )
                                        })
                                        .unwrap_or_default()
                                })
                            })
                            .tabular_nums()
                            .text_color(MINT),
                        )
                        .child(
                            canvas(move || {
                                replay.series.with(|series| {
                                    draw(&series.points, replay.cursor.get(), width.get())
                                })
                            })
                            .test_id("tick-chart")
                            .role(AccessibilityRole::Image)
                            .label("分时价格")
                            .w_full()
                            .h(px(128.0))
                            .on_layout(
                                move |bounds: &Bounds<Points>| width.set(bounds.size.width.0),
                            ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .child(secondary("前日", replay.task.busy, move || {
                                    replay.step(session, state, true)
                                }))
                                .child(
                                    button()
                                        .h(px(44.0))
                                        .px_4()
                                        .justify_center()
                                        .test_id("tick-play")
                                        .on_press(move || {
                                            if replay.task.busy.get_untracked() {
                                                return;
                                            }
                                            if replay.cursor.get_untracked()
                                                == replay
                                                    .series
                                                    .with_untracked(|series| series.points.len())
                                            {
                                                replay.cursor.set(1);
                                            }
                                            replay.playing.update(|playing| *playing = !*playing);
                                        })
                                        .child(
                                            text(move || {
                                                if replay.playing.get() {
                                                    "暂停"
                                                } else {
                                                    "回放"
                                                }
                                            })
                                            .text_color(MINT),
                                        ),
                                )
                                .child(secondary("后日", replay.task.busy, move || {
                                    replay.step(session, state, false)
                                })),
                        )
                },
            ))
            .child(when(
                move || !replay.task.message.get().is_empty(),
                move || {
                    text(move || replay.task.message.get())
                        .text_color(MUTED)
                        .text_size(px(13.0))
                },
            ))
            .child(secondary("最新快照", replay.task.busy, move || {
                replay.load(session, state, None)
            })),
    )
}

fn draw(points: &[TickPoint], count: usize, width: f32) -> Painter {
    let mut painter = Painter::new();
    let Some(first) = points.first() else {
        return painter;
    };
    let end = count.min(points.len());
    let mut high = first.price;
    let mut low = first.price;
    for point in &points[..end] {
        high = high.max(point.price);
        low = low.min(point.price);
    }
    let offset = |point: &TickPoint| {
        let seconds = point.time.num_seconds_from_midnight();
        seconds.saturating_sub(if seconds >= 13 * 3600 {
            11 * 3600
        } else {
            9 * 3600 + 1800
        })
    };
    let start = offset(first);
    let span = offset(points.last().unwrap()).saturating_sub(start).max(1);
    painter = painter.stroke_color(MINT).line_width(1.5).begin_path();
    for (index, point) in points[..end].iter().enumerate() {
        let left = 2.0 + offset(point).saturating_sub(start) as f32 / span as f32 * (width - 4.0);
        let top = if high == low {
            64.0
        } else {
            6.0 + 116.0 * ((high - point.price) / (high - low)) as f32
        };
        if index == 0 || (point.time - points[index - 1].time).num_seconds() > 9 {
            painter = painter.move_to(left, top).line_to(left + 1.0, top);
        } else {
            painter = painter.line_to(left, top);
        }
    }
    painter.stroke()
}
