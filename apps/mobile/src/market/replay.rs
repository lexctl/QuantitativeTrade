use super::*;
use crate::server::TickSeries;
use chrono::NaiveDate;

#[derive(Clone, Copy)]
pub(super) struct Replay {
    pub(super) series: Signal<TickSeries>,
    pub(super) active: Signal<bool>,
    pub(super) playing: Signal<bool>,
    pub(super) cursor: Signal<usize>,
    pub(super) task: Task,
}

impl Replay {
    pub(super) fn new() -> Self {
        Self {
            series: signal(TickSeries::default()),
            active: signal(false),
            playing: signal(false),
            cursor: signal(0),
            task: Task::new(),
        }
    }

    fn load(self, session: Session, state: State, date: Option<NaiveDate>) {
        if self.task.busy.get_untracked() {
            return;
        }
        let Some(instrument) = state.detail.get_untracked() else {
            return;
        };
        self.playing.set(false);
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
                    self.active.set(date.is_some() && !series.points.is_empty());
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

pub(super) fn panel(session: Session, state: State, replay: Replay) -> impl IntoElement {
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
                && !replay.active.get_untracked()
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
                        .child(when(
                            move || state.period.get() != chart::INTRADAY,
                            move || super::intraday::plot(state, replay, true),
                        ))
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
                                            replay.active.set(true);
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
