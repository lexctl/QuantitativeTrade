mod desktop;
mod scan;
use super::*;
use chrono::{NaiveDate, NaiveTime};
use crate::theme::{FALL, RISE, segmented};
use nsh_core::TouchEvent;
use quant_core::radar::{Report, Stats, Stock, ranking};

const BOARDS: &[&str] = &["全部", "主板", "创业板", "科创板", "北交所"];
#[derive(Clone, Copy)]
struct Radar {
    data: Signal<Report>,
    message: Signal<String>,
    selected: Signal<Option<(NaiveDate, Option<NaiveTime>)>>,
    playing: Signal<bool>,
    tab: Signal<usize>,
    board: Signal<usize>,
    mode: Signal<usize>,
    side: Signal<usize>,
    query: Signal<String>,
    topic: Signal<String>,
    include_st: Signal<bool>,
}
impl Radar {
    fn new() -> Self {
        Self {
            data: signal(Report::default()),
            message: signal("正在读取封板数据…".into()),
            selected: signal(None),
            playing: signal(false),
            tab: signal(0),
            board: signal(0),
            mode: signal(0),
            side: signal(0),
            query: signal(String::new()),
            topic: signal(String::new()),
            include_st: signal(false),
        }
    }
    fn rows(self, state: State) -> Vec<Stock> {
        let query = self.query.get().trim().to_uppercase();
        let topic = self.topic.get();
        let board = self.board.get();
        let tab = self.tab.get();
        let include = self.include_st.get();
        self.data.with(|data| {
            let Some(frame) = &data.frame else {
                return Vec::new();
            };
            frame
                .stocks
                .iter()
                .filter(|stock| {
                    (board == 0 || BOARDS[board] == stock.board())
                        && (include || !stock.name.to_uppercase().contains("ST"))
                        && (tab != 3 || state.watched(&stock.symbol))
                        && (tab != 4 || stock.reversal)
                        && (topic.is_empty() || stock.topics.contains(&topic))
                        && (stock.symbol.to_uppercase().contains(&query)
                            || stock.name.to_uppercase().contains(&query)
                            || stock.industry.contains(&query)
                            || stock
                                .topics
                                .iter()
                                .any(|name| name.to_uppercase().contains(&query)))
                })
                .cloned()
                .collect()
        })
    }
    fn step(self, offset: isize) {
        self.data.with_untracked(|data| {
            let Some(frame) = &data.frame else {
                return;
            };
            let Ok(index) = data.times.binary_search(&frame.time) else {
                return;
            };
            let next = index.saturating_add_signed(offset);
            if let Some(time) = data.times.get(next) {
                self.selected.set(Some((frame.date, Some(*time))));
            } else {
                self.playing.set(false);
            }
        });
    }
    fn day(self, offset: isize) {
        self.playing.set(false);
        self.data.with_untracked(|data| {
            let Some(frame) = &data.frame else {
                return;
            };
            if let Some(index) = data.dates.iter().position(|date| *date == frame.date)
                && let Some(date) = data.dates.get(index.saturating_add_signed(offset))
            {
                self.selected.set(Some((*date, None)));
            }
        });
    }
    fn run(self, session: Session) {
        spawn(async move {
            let mut loaded = None;
            let mut ticks = 0;
            loop {
                let selection = self.selected.get_untracked();
                if loaded != Some(selection) || (selection.is_none() && ticks >= 25) {
                    let mut path = "/market/radar".to_string();
                    if let Some((date, time)) = selection {
                        path.push_str(&format!("?date={date}"));
                        if let Some(time) = time {
                            path.push_str(&format!("&at={time}"));
                        }
                    }
                    let result = session.server.get().get::<Report>(&path).await;
                    if self.selected.get_untracked() == selection {
                        match result {
                            Ok(data) => {
                                self.message.set(if data.frame.is_some() {
                                    String::new()
                                } else {
                                    "等待首份有效双榜快照".into()
                                });
                                self.data.set(data);
                            }
                            Err(error) => {
                                self.message.set(format!("读取失败 · {error}"));
                                self.playing.set(false);
                            }
                        }
                        loaded = Some(selection);
                        ticks = 0;
                    }
                }
                timer(Duration::from_millis(200)).await;
                ticks += 1;
                if self.playing.get_untracked()
                    && ticks >= 4
                    && loaded == Some(self.selected.get_untracked())
                {
                    self.step(1);
                }
            }
        });
    }
}
pub(super) fn action(label: &'static str, press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .h(px(34.0))
        .px_1()
        .justify_center()
        .on_press(move || press())
        .child(text(label).text_size(px(13.0)).text_color(NAVY))
}
fn toggle_playback(radar: Radar) {
    let play = !radar.playing.get_untracked();
    if play
        && radar.data.with_untracked(|data| {
            data.frame
                .as_ref()
                .is_some_and(|frame| data.times.last() == Some(&frame.time))
        })
    {
        radar.step(isize::MIN);
    }
    radar.playing.set(play);
}
fn seek_bar(radar: Radar) -> impl IntoElement {
    let bounds = signal(0.0f32);
    let choose = move |position: f32| {
        let width = bounds.get_untracked();
        if width <= 0.0 {
            return;
        }
        radar.playing.set(false);
        radar.data.with_untracked(|data| {
            let fraction = (position / width).clamp(0.0, 1.0);
            let index = (fraction * data.times.len().saturating_sub(1) as f32).round() as usize;
            if let (Some(time), Some(frame)) = (data.times.get(index), &data.frame) {
                radar.selected.set(Some((frame.date, Some(*time))));
            }
        });
    };
    canvas(move || {
        let width = bounds.get();
        let fraction = radar.data.with(|data| {
            let Some(frame) = &data.frame else {
                return 0.0;
            };
            data.times.binary_search(&frame.time).unwrap_or_default() as f32
                / data.times.len().saturating_sub(1).max(1) as f32
        });
        Painter::new()
            .fill_color(LINE)
            .fill_rect(0.0, 9.0, width, 4.0)
            .fill_color(NAVY)
            .fill_rect(0.0, 9.0, width * fraction, 4.0)
            .fill_rect((width - 6.0) * fraction, 4.0, 6.0, 14.0)
    })
    .w_full()
    .h(px(24.0))
    .on_layout(move |area: &Bounds<Points>| bounds.set(area.size.width.0))
    .on_mouse_move(move |event: &MouseEvent| {
        if event.pressed_button.is_some() {
            choose(event.position.x.0)
        }
    })
    .on_mouse_up(move |event: &MouseEvent| choose(event.position.x.0))
    .on_touch(move |event: &TouchEvent| {
        if let Some(point) = event.points.iter().find(|point| point.changed) {
            choose(point.location.x.0)
        }
    })
}
fn timeline(radar: Radar) -> impl IntoElement {
    view()
        .gap_1()
        .child(
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .child(action("前日", move || radar.day(1)))
                .child(
                    text(move || {
                        radar.data.with(|data| {
                            data.frame
                                .as_ref()
                                .map(|frame| format!("{}  {}", frame.date, frame.time))
                                .unwrap_or_default()
                        })
                    })
                    .text_color(INK)
                    .text_size(px(14.0)),
                )
                .child(action("后日", move || radar.day(-1)))
                .child(action("最新", move || {
                    radar.playing.set(false);
                    radar.selected.set(None);
                })),
        )
        .child(when(
            move || radar.data.with(|data| data.times.len() > 1),
            move || {
                view().child(seek_bar(radar)).child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(action("上一帧", move || {
                            radar.playing.set(false);
                            radar.step(-1);
                        }))
                        .child(
                            button()
                                .h(px(34.0))
                                .justify_center()
                                .on_press(move || {
                                    toggle_playback(radar);
                                })
                                .child(
                                    text(move || {
                                        if radar.playing.get() {
                                            "暂停"
                                        } else {
                                            "播放"
                                        }
                                    })
                                    .text_color(NAVY),
                                ),
                        )
                        .child(action("下一帧", move || {
                            radar.playing.set(false);
                            radar.step(1);
                        })),
                )
            },
        ))
}
fn tools(state: State, radar: Radar) -> impl IntoElement {
    let mut stats = view().flex_row().justify_between();
    for (index, (label, color)) in [
        ("涨停", RISE),
        ("炸板", FALL),
        ("封板率", NAVY),
        ("连板", crate::theme::BLUE),
        ("最高板", AMBER),
    ]
    .into_iter()
    .enumerate()
    {
        stats = stats.child(
            view().items_center().gap_1().child(muted(label)).child(
                text(move || {
                    let summary = Stats::count(&radar.rows(state));
                    match index {
                        0 => summary.sealed.to_string(),
                        1 => summary.open.to_string(),
                        2 => summary.rate(),
                        3 => summary.multiple.to_string(),
                        _ => summary.height.to_string(),
                    }
                })
                .text_size(px(18.0))
                .font_weight(FontWeight::BOLD)
                .text_color(color),
            ),
        );
    }
    card(
        view()
            .gap_2()
            .child(timeline(radar))
            .child(muted(move || {
                radar.data.with(|data| {
                    format!(
                        "东方财富双榜 · {} 帧 · {}",
                        data.times.len(),
                        if radar.selected.get().is_some() {
                            "历史回放"
                        } else {
                            "最近采集"
                        }
                    )
                })
            }))
            .child(when(
                move || !radar.message.get().is_empty(),
                move || muted(move || radar.message.get()),
            ))
            .child(stats)
            .child(segmented(
                &["双榜", "梯队", "题材", "自选", "弱转强"],
                move || radar.tab.get(),
                move |tab| {
                    radar.tab.set(tab);
                    radar.topic.set(String::new());
                },
            ))
            .child(segmented(
                BOARDS,
                move || radar.board.get(),
                move |board| radar.board.set(board),
            ))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        view().flex_1().child(field(
                            input()
                                .placeholder("名称、代码或题材")
                                .value(move || radar.query.get())
                                .on_change(move |value: &str| radar.query.set(value.to_owned())),
                        )),
                    )
                    .child(
                        button()
                            .h(px(36.0))
                            .justify_center()
                            .on_press(move || {
                                radar.include_st.set(!radar.include_st.get_untracked())
                            })
                            .child(
                                text(move || {
                                    if radar.include_st.get() {
                                        "含 ST"
                                    } else {
                                        "剔除 ST"
                                    }
                                })
                                .text_color(NAVY)
                                .text_size(px(13.0)),
                            ),
                    ),
            )
            .child(when(
                move || !radar.topic.get().is_empty(),
                move || {
                    button()
                        .on_press(move || radar.topic.set(String::new()))
                        .child(text(move || format!("{}   ×", radar.topic.get())).text_color(NAVY))
                },
            ))
            .child(when(
                move || radar.tab.get() != 2 && radar.tab.get() != 1,
                move || {
                    segmented(
                        &["时间优先", "连板优先", "开板次数", "质量分"],
                        move || radar.mode.get(),
                        move |mode| radar.mode.set(mode),
                    )
                },
            ))
            .child(when(
                move || radar.tab.get() == 4,
                || muted("仅显示当日竞价强档中已触板的股票"),
            ))
            .child(when(
                move || radar.mode.get() == 3,
                || muted("规则分 · 封单占流通市值 40 分、开板次数 30 分、首封时间 30 分"),
            ))
            .child(notice(state.watch_task)),
    )
}
fn instrument(stock: &Stock) -> Instrument {
    Instrument {
        symbol: stock.symbol.clone(),
        name: stock.name.clone(),
    }
}
fn history(item: ReadSignal<Stock>) -> impl IntoElement {
    let width = signal(0.0f32);
    view()
        .gap_1()
        .child(when(
            move || item.with(|stock| stock.history.len() > 1),
            move || {
                canvas(move || {
                    item.with(|stock| {
                        let samples = &stock.history;
                        let mut painter = Painter::new();
                        if samples.len() < 2 {
                            return painter;
                        }
                        let low = samples
                            .iter()
                            .map(|point| point.change)
                            .fold(f64::INFINITY, f64::min);
                        let high = samples
                            .iter()
                            .map(|point| point.change)
                            .fold(f64::NEG_INFINITY, f64::max);
                        let step = width.get() / (samples.len() - 1) as f32;
                        let top = |value: f64| {
                            24.0 - 36.0
                                * ((value - (high + low) / 2.0) / (high - low).max(0.1)) as f32
                        };
                        for (index, pair) in samples.windows(2).enumerate() {
                            painter = painter
                                .stroke_color(if pair[1].sealed { RISE } else { FALL })
                                .begin_path()
                                .move_to(index as f32 * step, top(pair[0].change))
                                .line_to((index + 1) as f32 * step, top(pair[1].change))
                                .stroke();
                        }
                        painter
                    })
                })
                .w_full()
                .h(px(48.0))
                .on_layout(move |area: &Bounds<Points>| width.set(area.size.width.0))
            },
        ))
        .child(muted(move || {
            item.with(|stock| {
                let mut events = Vec::new();
                for pair in stock.history.windows(2) {
                    let current = &pair[1];
                    if current.sealed != pair[0].sealed || current.opens > pair[0].opens {
                        events.push(format!(
                            "{} {}",
                            current.time,
                            if current.sealed { "回封" } else { "开板" }
                        ));
                    }
                }
                if events.is_empty() {
                    format!("采样 {} 帧 · 暂无状态切换", stock.history.len())
                } else {
                    format!("采样记录 · {}", events.join("、"))
                }
            })
        }))
}

fn favorite(session: Session, state: State, item: ReadSignal<Stock>) -> impl IntoElement {
    let watched = move || item.with(|stock| state.watched(&stock.symbol));
    button()
        .w(px(24.0))
        .h(px(42.0))
        .justify_center()
        .on_press(move || {
            let stock = item.get_untracked();
            if !state.watch_task.busy.get_untracked() && !stock.symbol.starts_with("bj") {
                change_watch(session, state, instrument(&stock), !watched());
            }
        })
        .child(icon::icon(icon::STAR, 16.0, move || {
            paint(if watched() { AMBER } else { MUTED })
        }))
}
fn details(
    session: Session,
    state: State,
    item: ReadSignal<Stock>,
    expanded: Signal<bool>,
) -> impl IntoElement {
    when(
        move || expanded.get(),
        move || {
            view()
                .gap_1()
                .child(muted(move || {
                    item.with(|stock| {
                        format!(
                            "首触 {} · 现价 {:.2} · 封单 {}",
                            stock.first,
                            stock.price,
                            format_amount(stock.fund)
                        )
                    })
                }))
                .child(history(item))
                .child(when(
                    move || item.with(|stock| stock.quote_time.is_some()),
                    move || {
                        muted(move || {
                            item.with(|stock| {
                                stock
                                    .quote_time
                                    .map(|time| format!("行情时间 {time}"))
                                    .unwrap_or_default()
                            })
                        })
                    },
                ))
                .child(muted(move || {
                    item.with(|stock| format!("{} · {}", stock.industry, stock.topics.join("、")))
                }))
                .child(action("个股详情", move || {
                    open(session, state, item.with(instrument))
                }))
        },
    )
}
fn stock_press(
    session: Session,
    state: State,
    item: ReadSignal<Stock>,
    expanded: Signal<bool>,
) -> impl Fn(&PressEvent) + Copy {
    move |event| {
        if event.clicks == 2 {
            expanded.set(false);
            open(session, state, item.with(instrument));
        } else {
            expanded.set(!expanded.get_untracked());
        }
    }
}

fn row(session: Session, state: State, item: ReadSignal<Stock>) -> impl IntoElement {
    let expanded = signal(false);
    let press = stock_press(session, state, item, expanded);

    view()
        .gap_1()
        .child(divider())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(favorite(session, state, item))
                .child(
                    view()
                        .flex_1()
                        .gap_1()
                        .on_press(press)
                        .child(
                            text(move || {
                                item.with(|stock| format!("{}  {}", stock.name, &stock.symbol[2..]))
                            })
                            .text_color(INK)
                            .text_size(px(14.0)),
                        )
                        .child(muted(move || {
                            item.with(|stock| {
                                format!(
                                    "{} {} · 开{}次",
                                    if stock.sealed() && stock.last.is_some() {
                                        "末封"
                                    } else {
                                        "首触"
                                    },
                                    if stock.sealed() {
                                        stock.last.unwrap_or(stock.first)
                                    } else {
                                        stock.first
                                    },
                                    stock.opens
                                )
                            })
                        })),
                )
                .child(
                    view()
                        .items_end()
                        .gap_1()
                        .on_press(press)
                        .child(
                            text(move || item.with(|stock| format!("{:+.2}%", stock.change)))
                                .text_color(move || paint(trend(item.with(|stock| stock.change))))
                                .text_size(px(14.0)),
                        )
                        .child(muted(move || {
                            item.with(|stock| {
                                if stock.sealed() && stock.height == 0 {
                                    "连板待确认".into()
                                } else if stock.sealed() {
                                    format!(
                                        "{}板 · {}",
                                        stock.height,
                                        stock
                                            .quality()
                                            .map(|score| format!("{score}分"))
                                            .unwrap_or_else(|| "—".into())
                                    )
                                } else {
                                    stock.industry.clone()
                                }
                            })
                        })),
                ),
        )
        .child(details(session, state, item, expanded))
}
fn sorted(state: State, radar: Radar, sealed: bool, mode: usize) -> Vec<Stock> {
    let ladder = radar.tab.get() == 1;
    let mode = if ladder { 1 } else { mode };
    let mut rows = radar.rows(state);
    rows.retain(|stock| stock.sealed() == sealed && (!ladder || stock.height > 1));
    rows.sort_by_key(|stock| {
        std::cmp::Reverse((
            match mode {
                1 => stock.height,
                2 => stock.opens,
                3 => stock.quality().unwrap_or_default(),
                _ => 0,
            },
            stock.last.unwrap_or(stock.first),
        ))
    });
    rows
}
fn list(session: Session, state: State, radar: Radar, sealed: bool) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    let items = move || {
        let rows = sorted(state, radar, sealed, radar.mode.get());
        sort.apply(rows, |order, left, right| match order.column {
            0 => order.cmp(&left.name, &right.name),
            1 => order.cmp(&left.symbol, &right.symbol),
            2 if sealed => order.optional(left.last, right.last),
            2 => order.cmp(&left.first, &right.first),
            3 => order.cmp(&left.opens, &right.opens),
            4 => order.cmp(&left.change, &right.change),
            5 => order.cmp(&left.height, &right.height),
            _ => order.optional(left.quality(), right.quality()),
        })
    };
    card(
        view()
            .gap_2()
            .child(
                text(move || {
                    format!(
                        "{}  {}",
                        if sealed { "涨停股" } else { "炸板股" },
                        items().len()
                    )
                })
                .text_size(px(16.0))
                .text_color(if sealed { RISE } else { FALL }),
            )
            .child(if sealed {
                sort.headings(&[("名称", false), ("代码", false), ("末封", true), ("开板", true), ("涨跌幅", true), ("连板", true), ("质量分", true)])
            } else {
                sort.headings(&[("名称", false), ("代码", false), ("首触", true), ("开板", true), ("涨跌幅", true)])
            })
            .child(when(
                move || items().is_empty(),
                || muted("当前筛选范围暂无记录"),
            ))
            .child(each(
                items,
                |stock: &Stock| stock.symbol.clone(),
                move |item, _| row(session, state, item),
            )),
    )
}
fn mobile_stocks(session: Session, state: State, radar: Radar) -> impl IntoElement {
    view()
        .gap_2()
        .child(segmented(
            &["涨停股", "炸板股"],
            move || radar.side.get(),
            move |side| radar.side.set(side),
        ))
        .child(
            when(
                move || radar.side.get() == 0,
                move || list(session, state, radar, true),
            )
            .otherwise(move || list(session, state, radar, false)),
        )
}
pub(super) fn page(session: Session, state: State) -> impl IntoElement {
    let radar = Radar::new();
    radar.run(session);
    let width = signal(0.0f32);
    view()
        .flex_1()
        .on_layout(move |area: &Bounds<Points>| width.set(area.size.width.0))
        .child(
            when(
                move || width.get() >= 760.0,
                move || desktop::page(session, state, radar, width),
            )
            .otherwise(move || {
                view()
                    .flex_1()
                    .child(theme::header(
                        "封板雷达",
                        theme::header_button("返回市场", state.idle, move || session.tab.set(Tab::Market)),
                    ))
                    .child(scroll().flex_1().child(
                    view()
                        .px_4()
                        .py_3()
                        .gap_3()
                        .child(action("全市场监控", move || radar.tab.set(5)))
                        .child(
                            when(
                                move || radar.tab.get() == 5,
                                move || scan::page(session, state, radar, false),
                            )
                            .otherwise(move || tools(state, radar)),
                        )
                        .child(when(move || radar.tab.get() == 5, view).otherwise(move || {
                            when(
                                move || radar.tab.get() == 2,
                                move || desktop::topics(state, radar, false),
                            )
                            .otherwise(move || {
                                when(
                                    move || radar.tab.get() == 1,
                                    move || {
                                        desktop::board(
                                            session,
                                            state,
                                            radar,
                                            desktop::Board::Ladder,
                                            signal(Default::default()),
                                            false,
                                        )
                                    },
                                )
                                .otherwise(move || mobile_stocks(session, state, radar))
                            })
                        })),
                    ))
            }),
        )
}
