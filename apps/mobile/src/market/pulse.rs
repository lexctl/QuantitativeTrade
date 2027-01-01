use super::*;
use chrono::NaiveDate;
use nsh_core::canvas::CanvasTextAlign;
use quant_core::watch::{Event, Pulse};

mod breadth;

pub(crate) fn panel(
    session: Session,
    market: Option<State>,
    date: Option<NaiveDate>,
) -> impl IntoElement {
    let data = market.map_or_else(|| signal(None), |state| state.pulse);
    let message = signal(String::new());
    let choice = signal(None);
    let expanded = move || choice.get().unwrap_or_else(|| date.is_some() || session.wide.get());
    let filter = signal(0usize);
    spawn(async move {
        let path = date
            .map(|date| format!("/market/pulse?date={date}"))
            .unwrap_or_else(|| "/market/pulse".to_string());
        loop {
            match session.server.get().get::<Pulse>(&path).await {
                Ok(value) => {
                    message.set(String::new());
                    data.set(Some(value));
                }
                Err(error) => message.set(error),
            }
            if date.is_some() {
                break;
            }
            timer(Duration::from_secs(10)).await;
        }
    });
    let sort = crate::sorting::Sort::new();
    let items = move || {
        let events = data.with(|value| {
            value
                .as_ref()
                .map(|pulse| {
                    pulse
                        .events
                        .iter()
                        .filter(|item| match filter.get() {
                            1 => item.symbol == "883900",
                            2 => {
                                item.symbol != "883900"
                                    && market.is_none_or(|state| state.in_group(&item.symbol))
                            }
                            3 => session.alerts.unread(item.id),
                            _ => true,
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        });
        sort.apply(events, |order, left, right| match order.column {
            0 => order.cmp(&left.time, &right.time),
            1 => order.cmp(&left.name, &right.name),
            2 => order.cmp(&left.symbol, &right.symbol),
            _ => order.optional(left.price, right.price),
        })
    };
    view()
        .gap_2()
        .child(when(
            move || data.get().is_some(),
            move || {
                card(
                    view()
                        .gap_2()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(heading(if date.is_some() {
                                    "情绪与异动复盘"
                                } else {
                                    "市场情绪"
                                }))
                                .child(
                                    button()
                                        .h(px(36.0))
                                        .px_2()
                                        .justify_center()
                                        .on_press(move || choice.set(Some(!expanded())))
                                        .child(
                                            text(move || {
                                                if expanded() {
                                                    "收起"
                                                } else {
                                                    "异动提醒"
                                                }
                                            })
                                            .text_color(NAVY),
                                        ),
                                ),
                        )
                        .child(
                            text(move || {
                                data.with(|value| value.as_ref().map(summary).unwrap_or_default())
                            })
                            .text_color(INK)
                            .text_size(px(14.0)),
                        )
                        .child(when(
                            move || data.with(|value| value.as_ref().is_some_and(|pulse| !pulse.breadth.is_empty())),
                            move || breadth::panel(data),
                        ))
                        .child(when(
                            expanded,
                            move || {
                                let mut body = view()
                                    .gap_2()
                                    .child(when(
                                        move || {
                                            data.with(|value| {
                                                value
                                                    .as_ref()
                                                    .is_some_and(|pulse| pulse.index.is_some())
                                            })
                                        },
                                        move || chart(data),
                                    ))
                                    .child(crate::theme::segmented(
                                        if date.is_some() {
                                            &["全部", "市场", "个股"]
                                        } else {
                                            &["全部", "市场", "自选", "未读"]
                                        },
                                        move || filter.get(),
                                        move |index| filter.set(index),
                                    ));
                                if let Some(state) = market {
                                    body = body.child(when(
                                        move || filter.get() == 2,
                                        move || groups::selector(state, false),
                                    ));
                                }
                                body.child(muted(
                                    "自选 3 分钟涨跌 ≥ 3% · 同向冷却 10 分钟 · 竞价强股 · 情绪反转",
                                ))
                                .child(when(
                                    move || items().is_empty(),
                                    || muted("此范围暂无异动记录"),
                                ))
                    .child(when(move || !items().is_empty(), move || sort.headings(&[
                        ("时间", true), ("名称", false), ("代码", false), ("触发价", true),
                    ])))
                                .child(each(
                                    items,
                                    |item: &Event| item.id,
                                    move |item, _| event(session, market, item),
                                ))
                            },
                        )),
                )
            },
        ))
        .child(when(
            move || !message.get().is_empty() && (data.get().is_some() || date.is_some()),
            move || muted(move || message.get()),
        ))
}

pub(super) fn index_result(data: Signal<Option<Pulse>>) -> impl IntoElement {
    card(
        view()
            .test_id("result-883900")
            .gap_2()
            .child(heading("昨日涨停表现"))
            .child(muted("同花顺 883900"))
            .child(
                text(move || {
                    data.with(|value| {
                        let Some(index) = value.as_ref().and_then(|pulse| pulse.index.as_ref()) else {
                            return "暂无指数行情".to_owned();
                        };
                        format!(
                            "{:.3}  {}  ·  {} {}",
                            index.latest,
                            format_percent(index.change_pct),
                            index.date,
                            index.time.format("%H:%M")
                        )
                    })
                })
                .text_color(INK)
                .tabular_nums(),
            )
            .child(when(
                move || {
                    data.with(|value| {
                        value
                            .as_ref()
                            .and_then(|pulse| pulse.index.as_ref())
                            .and_then(|index| index.sentiment.as_ref())
                            .is_some_and(|score| !score.curve.is_empty())
                    })
                },
                move || view().child(muted("情绪分走势")).child(chart(data)),
            )),
    )
}

fn summary(pulse: &Pulse) -> String {
    let count = pulse.events.len();
    let Some(index) = &pulse.index else {
        return format!("{} · {count} 条异动 · 暂无指数分时", pulse.date);
    };
    let mut line = format!(
        "{} {} · 昨日涨停表现 {:+.2}%",
        pulse.date,
        index.time.format("%H:%M"),
        index.change_pct
    );
    if let Some(score) = &index.sentiment {
        line.push_str(&format!("\n{} {} 分", score.level, score.score));
        if let Some(delta) = score.delta_5m {
            line.push_str(&format!(" · 5 分钟 {delta:+} 分"));
        }
    }
    format!("{line} · {count} 条异动")
}
fn chart(data: Signal<Option<Pulse>>) -> impl IntoElement {
    let width = signal(0.0f32);
    canvas(move || {
        data.with(|value| {
            let mut painter = Painter::new();
            let Some(score) = value
                .as_ref()
                .and_then(|pulse| pulse.index.as_ref())
                .and_then(|index| index.sentiment.as_ref())
            else {
                return painter;
            };
            let right = width.get() - 24.0;
            if right <= 0.0 {
                return painter;
            }
            let top = |value: u8| 105.0 - value as f32;
            for level in score.rules.thresholds {
                painter = painter
                    .stroke_color(LINE)
                    .begin_path()
                    .move_to(0.0, top(level))
                    .line_to(right, top(level))
                    .stroke()
                    .fill_color(MUTED)
                    .fill_text(&level.to_string(), right + 4.0, top(level));
            }
            let mut previous = None;
            for &(time, level) in &score.curve {
                let minute = time.hour() * 60 + time.minute();
                let slot = match minute {
                    570..=690 => minute - 570,
                    780..=900 => minute - 660,
                    _ => continue,
                };
                let left = right * slot as f32 / 240.0;
                if let Some((prior, start, high)) = previous
                    && prior + 1 == minute
                {
                    painter = painter
                        .stroke_color(NAVY)
                        .line_width(1.8)
                        .begin_path()
                        .move_to(start, high)
                        .line_to(left, top(level))
                        .stroke();
                }
                if score.reversals.iter().any(|turn| turn.confirmed_at == time) {
                    painter =
                        painter
                            .fill_color(AMBER)
                            .fill_rect(left - 2.5, top(level) - 2.5, 5.0, 5.0);
                }
                previous = Some((minute, left, top(level)));
            }
            painter
                .fill_color(MUTED)
                .fill_text("09:30", 0.0, 121.0)
                .text_align(CanvasTextAlign::Center)
                .fill_text("11:30 / 13:00", right / 2.0, 121.0)
                .text_align(CanvasTextAlign::Right)
                .fill_text("15:00", right, 121.0)
        })
    })
    .w_full()
    .h(px(130.0))
    .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
}
fn event(session: Session, market: Option<State>, item: ReadSignal<Event>) -> impl IntoElement {
    let id = item.get_untracked().id;
    view().gap_1().child(divider()).child(
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                view()
                    .flex_1()
                    .gap_1()
                    .on_press(move |event: &PressEvent| {
                        let value = item.get_untracked();
                        if value.symbol != "883900" && (market.is_some() || event.clicks == 2) {
                            open(
                                session,
                                session.market,
                                Instrument {
                                    symbol: value.symbol,
                                    name: value.name,
                                },
                            );
                        }
                    })
                    .child(
                        text(move || {
                            item.with(|value| {
                                format!("{} · {} · {}", value.time, value.name, value.symbol)
                            })
                        })
                        .text_color(INK)
                        .text_size(px(14.0)),
                    )
                    .child(muted(move || {
                        item.with(|value| {
                            let mut line = value.reason.clone();
                            if let Some(price) = value.price {
                                line.push_str(&format!(" · 触发 {price:.3}"));
                                if let Some(close) = value.close {
                                    line.push_str(&format!(
                                        " · 至收盘 {:+.2}%",
                                        (close / price - 1.0) * 100.0
                                    ));
                                } else if market.is_none() {
                                    line.push_str(" · 缺收盘价");
                                }
                            }
                            line
                        })
                    })),
            )
            .child(when(
                move || market.is_some() && session.alerts.unread(id),
                move || {
                    secondary("已读", signal(false), move || {
                        session.alerts.read(session, id)
                    })
                },
            )),
    )
}
