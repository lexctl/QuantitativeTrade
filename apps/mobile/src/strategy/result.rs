//! The backtest result: return against buy and hold, the metrics grid, the
//! equity curve, the trades and the signals that could not be traded.

use crate::theme::{
    AMBER, FALL, INK, LINE, NAVY, MUTED, RISE, card, heading, muted, paint, percent, trend,
};
use nsh_core::canvas::{CanvasTextAlign, CanvasTextBaseline, LineCap, LineJoin};
use nsh_core::prelude::*;
use quant_core::backtest::{Side, Skipped, Trade};

use super::{State, divider, link_button, tag};
use crate::server::Report;

/// Trades and skipped signals shown before "展开全部".
const SHOWN: usize = 3;

pub(super) fn screen(state: State, wide: Signal<bool>) -> impl IntoElement {
    view()
        .px_4()
        .py_3()
        .gap_3()
        .child(when(
            move || state.outcome.with(Option::is_some),
            move || body(state, wide),
        ))
}

fn body(state: State, wide: Signal<bool>) -> impl IntoElement {
    view()
        .gap_4()
        .child(intro(state))
        .child(when(
            move || {
                state
                    .outcome
                    .with(|o| o.as_ref().is_some_and(|o| o.report.stale))
            },
            move || stale_note(state),
        ))
        .child(crate::home::columns(
            wide,
            summary_card(state),
            chart_card(state),
        ))
        .child(trades_card(state))
        .child(when(
            move || {
                state.outcome.with(|o| {
                    o.as_ref()
                        .is_some_and(|o| !o.report.result.skipped.is_empty())
                })
            },
            move || skipped_card(state),
        ))
        .child(footnote())
}

fn intro(state: State) -> impl IntoElement {
    view()
        .gap(px(2.0))
        .child(
            text(move || {
                SharedString::from(state.outcome.with(|o| {
                    o.as_ref()
                        .map(|o| format!("{} · {}", o.spec.name, o.spec.symbol))
                        .unwrap_or_default()
                }))
            })
            .text_size(px(15.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(INK),
        )
        .child(
            text(move || {
                SharedString::from(state.outcome.with(|o| {
                    o.as_ref()
                        .map(|o| {
                            let m = &o.report.result.metrics;
                            format!(
                                "{} 至 {} · 起始资金 ¥{}",
                                m.start,
                                m.end,
                                grouped(m.initial_cash, 0)
                            )
                        })
                        .unwrap_or_default()
                }))
            })
            .text_size(px(13.0))
            .text_color(MUTED)
            .tabular_nums(),
        )
}

fn stale_note(state: State) -> impl IntoElement {
    view().p_3().rounded(px(10.0)).bg(AMBER.alpha(0.14)).child(
        text(move || {
            SharedString::from(state.outcome.with(|o| {
                o.as_ref()
                    .map(|o| format!("行情更新失败，数据只到 {}。", o.report.as_of))
                    .unwrap_or_default()
            }))
        })
        .text_size(px(13.0))
        .line_height(px(19.0))
        .text_color(AMBER),
    )
}

fn summary_card(state: State) -> impl IntoElement {
    card(
        view()
            .gap_3()
            .child(
                view().gap_1().child(muted("策略收益")).child(
                    text(move || {
                        SharedString::from(state.outcome.with(|o| {
                            o.as_ref()
                                .map(|o| percent(o.report.result.metrics.total_return))
                                .unwrap_or_default()
                        }))
                    })
                    .text_size(px(38.0))
                    .line_height(px(46.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .tabular_nums()
                    .text_color(move || {
                        paint(trend(state.outcome.with(|o| {
                            o.as_ref()
                                .map(|o| o.report.result.metrics.total_return)
                                .unwrap_or(0.0)
                        })))
                    }),
                ),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(muted("同期买入持有"))
                    .child(
                        text(move || {
                            SharedString::from(state.outcome.with(|o| {
                                o.as_ref()
                                    .map(|o| percent(o.report.result.metrics.benchmark_return))
                                    .unwrap_or_default()
                            }))
                        })
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(move || {
                            paint(trend(state.outcome.with(|o| {
                                o.as_ref()
                                    .map(|o| o.report.result.metrics.benchmark_return)
                                    .unwrap_or(0.0)
                            })))
                        }),
                    ),
            )
            .child(divider())
            .child(metric_grid(state))
            .child(when(
                move || {
                    state
                        .outcome
                        .with(|o| o.as_ref().is_some_and(|o| o.report.result.metrics.holding))
                },
                || muted("期末仍有持仓，按最后一天的收盘价计入。"),
            )),
    )
}

fn metric(
    label: &'static str,
    value: impl IntoReactive<SharedString>,
    color: impl IntoReactive<AdaptiveColor>,
) -> impl IntoElement {
    view()
        .flex_1()
        .gap(px(2.0))
        .child(text(label).text_size(px(12.0)).text_color(MUTED))
        .child(
            text(value)
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .tabular_nums()
                .text_color(color),
        )
}

fn metric_grid(state: State) -> impl IntoElement {
    let annual = move || {
        state.outcome.with(|o| {
            o.as_ref()
                .map(|o| o.report.result.metrics.annualized_return)
                .unwrap_or(0.0)
        })
    };
    let drawdown = move || {
        state.outcome.with(|o| {
            o.as_ref()
                .map(|o| o.report.result.metrics.max_drawdown)
                .unwrap_or(0.0)
        })
    };
    view()
        .gap_3()
        .child(
            view()
                .flex_row()
                .gap_3()
                .child(metric(
                    "年化收益",
                    move || SharedString::from(percent(annual())),
                    move || paint(trend(annual())),
                ))
                .child(metric(
                    "最大回撤",
                    move || SharedString::from(drawdown_text(drawdown())),
                    move || paint(if drawdown() > 0.0 { FALL } else { MUTED }),
                ))
                .child(metric(
                    "夏普比率",
                    move || {
                        SharedString::from(state.outcome.with(|o| {
                            o.as_ref()
                                .map(|o| format!("{:.2}", o.report.result.metrics.sharpe))
                                .unwrap_or_default()
                        }))
                    },
                    paint(INK),
                )),
        )
        .child(
            view()
                .flex_row()
                .gap_3()
                .child(metric(
                    "交易次数",
                    move || {
                        SharedString::from(state.outcome.with(|o| {
                            o.as_ref()
                                .map(|o| format!("{} 笔", o.report.result.metrics.trades))
                                .unwrap_or_default()
                        }))
                    },
                    paint(INK),
                ))
                .child(metric(
                    "胜率",
                    move || {
                        SharedString::from(state.outcome.with(|o| {
                            o.as_ref()
                                .map(|o| {
                                    let m = &o.report.result.metrics;
                                    if m.trades == 0 {
                                        "—".to_owned()
                                    } else {
                                        format!("{:.0}%", m.wins as f64 * 100.0 / m.trades as f64)
                                    }
                                })
                                .unwrap_or_default()
                        }))
                    },
                    paint(INK),
                ))
                .child(metric(
                    "费用",
                    move || {
                        SharedString::from(state.outcome.with(|o| {
                            o.as_ref()
                                .map(|o| format!("¥{}", money(o.report.result.metrics.fees)))
                                .unwrap_or_default()
                        }))
                    },
                    paint(INK),
                )),
        )
}

/// A drop from the peak, as a negative percentage: "-10.00%".
fn drawdown_text(drawdown: f64) -> String {
    if drawdown > 0.0 {
        format!("-{:.2}%", drawdown * 100.0)
    } else {
        "0.00%".to_owned()
    }
}

fn chart_card(state: State) -> impl IntoElement {
    let area = signal((0.0_f32, 0.0_f32));
    card(
        view()
            .gap_2()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(heading("资金曲线"))
                    .child(muted("相对起始资金")),
            )
            .child(
                canvas(move || {
                    let (width, height) = area.get();
                    if width <= 0.0 {
                        return Painter::new();
                    }
                    state.outcome.with(|outcome| match outcome.as_ref() {
                        Some(outcome) => equity_painter(width, height, &outcome.report),
                        None => Painter::new(),
                    })
                })
                .h(px(196.0))
                .on_layout(move |frame: &Bounds<Points>| {
                    area.set((frame.size.width.0, frame.size.height.0))
                }),
            ),
    )
}

/// Equity as the return against the starting cash, with a zero line
/// between profit and loss, the range on the left and dates below.
fn equity_painter(width: f32, height: f32, report: &Report) -> Painter {
    let points = &report.result.equity;
    let initial = report.result.metrics.initial_cash;
    if points.len() < 2 || !(initial > 0.0) {
        return Painter::new();
    }
    let returns: Vec<f64> = points
        .iter()
        .map(|point| (point.equity / initial - 1.0) * 100.0)
        .collect();
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    for value in &returns {
        low = low.min(*value);
        high = high.max(*value);
    }
    if high - low < 1e-6 {
        low = -0.5;
        high = 0.5;
    }
    let pad = (high - low) * 0.1;
    high += pad;
    low -= pad;

    let left = 48.0_f32;
    let right = 4.0_f32;
    let top = 8.0_f32;
    let bottom = (height - 22.0).max(top + 1.0);
    let x0 = left;
    let x1 = (width - right).max(left + 1.0);
    let span = high - low;
    let y = move |value: f64| -> f32 { top + ((high - value) / span) as f32 * (bottom - top) };
    let last = (returns.len() - 1) as f32;
    let x = move |index: usize| -> f32 { x0 + (x1 - x0) * index as f32 / last };
    let digits = if span >= 20.0 {
        0
    } else if span >= 2.0 {
        1
    } else {
        2
    };
    let tick = |value: f64| -> String {
        if value.abs() < 1e-9 {
            "0%".to_owned()
        } else {
            format!("{value:+.digits$}%")
        }
    };

    let mut p = Painter::new().font("11px system-ui").line_width(1.0);
    p = p
        .stroke_color(LINE)
        .begin_path()
        .move_to(x0, y(high))
        .line_to(x1, y(high))
        .stroke()
        .begin_path()
        .move_to(x0, y(low))
        .line_to(x1, y(low))
        .stroke();
    let y_zero = y(0.0);
    p = p
        .stroke_color(MUTED.alpha(0.55))
        .line_dash(&[Points(3.0), Points(3.0)])
        .begin_path()
        .move_to(x0, y_zero)
        .line_to(x1, y_zero)
        .stroke()
        .line_dash(&[]);
    // The area between the curve and zero, then the curve itself.
    p = p
        .fill_color(NAVY.alpha(0.12))
        .begin_path()
        .move_to(x(0), y_zero);
    for (i, value) in returns.iter().enumerate() {
        p = p.line_to(x(i), y(*value));
    }
    p = p
        .line_to(x(returns.len() - 1), y_zero)
        .close_path()
        .fill()
        .begin_path();
    for (i, value) in returns.iter().enumerate() {
        p = if i == 0 {
            p.move_to(x(i), y(*value))
        } else {
            p.line_to(x(i), y(*value))
        };
    }
    p = p
        .stroke_color(NAVY)
        .line_width(2.0)
        .line_join(LineJoin::Round)
        .line_cap(LineCap::Round)
        .stroke();

    let label_x = left - 8.0;
    p = p
        .fill_color(MUTED)
        .text_align(CanvasTextAlign::Right)
        .text_baseline(CanvasTextBaseline::Middle)
        .fill_text(&tick(high), label_x, y(high))
        .fill_text(&tick(low), label_x, y(low));
    if (y_zero - y(high)).abs() > 16.0 && (y_zero - y(low)).abs() > 16.0 {
        p = p.fill_text(&tick(0.0), label_x, y_zero);
    }
    let date_y = height - 6.0;
    let middle = points.len() / 2;
    p.text_baseline(CanvasTextBaseline::Middle)
        .text_align(CanvasTextAlign::Start)
        .fill_text(&points[0].date.to_string(), x0, date_y)
        .text_align(CanvasTextAlign::Center)
        .fill_text(&points[middle].date.to_string(), (x0 + x1) / 2.0, date_y)
        .text_align(CanvasTextAlign::End)
        .fill_text(&points[points.len() - 1].date.to_string(), x1, date_y)
}

fn never_bought(report: &Report) -> bool {
    let result = &report.result;
    result.trades.is_empty()
        && !result.skipped.is_empty()
        && result
            .skipped
            .iter()
            .all(|s| s.side == Side::Buy && s.reason == "资金不足一手")
}

fn trades_card(state: State) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    let count = move || {
        state.outcome.with(|o| {
            o.as_ref()
                .map(|o| o.report.result.trades.len())
                .unwrap_or(0)
        })
    };
    card(
        view()
            .gap_1()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(heading("交易记录"))
                    .child(
                        text(move || SharedString::from(format!("共 {} 笔", count())))
                            .text_size(px(13.0))
                            .text_color(MUTED)
                            .tabular_nums(),
                    ),
            )
            .child(when(
                move || {
                    count() == 0
                        && state
                            .outcome
                            .with(|o| o.as_ref().is_some_and(|o| never_bought(&o.report)))
                },
                move || never_bought_box(state),
            ))
            .child(when(
                move || {
                    count() == 0
                        && !state
                            .outcome
                            .with(|o| o.as_ref().is_some_and(|o| never_bought(&o.report)))
                },
                || view().py(px(8.0)).child(muted("这段时间没有成交")),
            ))
            .child(when(move || count() > 0, move || sort.headings(&[
                ("买入日期", false), ("卖出日期", false), ("买入价", true), ("卖出价", true),
                ("股数", true), ("费用", true), ("盈亏", true),
            ])))
            .child(each(
                move || {
                    state.outcome.with(|o| {
                        let Some(outcome) = o else {
                            return Vec::new();
                        };
                        let trades = &outcome.report.result.trades;
                        let shown = if state.all_trades.get() {
                            trades.len()
                        } else {
                            trades.len().min(SHOWN)
                        };
                        let sorted = sort.apply(trades.iter().cloned().enumerate().collect(), |order, (_, left), (_, right)| {
                            match order.column {
                                0 => order.cmp(&left.entry_date, &right.entry_date),
                                1 => order.cmp(&left.exit_date, &right.exit_date),
                                2 => order.cmp(&left.entry_price, &right.entry_price),
                                3 => order.cmp(&left.exit_price, &right.exit_price),
                                4 => order.cmp(&left.shares, &right.shares),
                                5 => order.cmp(&left.fees, &right.fees),
                                _ => order.cmp(&left.profit, &right.profit),
                            }
                        });
                        sorted.into_iter().take(shown).collect::<Vec<_>>()
                    })
                },
                |item: &(usize, Trade)| item.0,
                |item, index| {
                    trade_row(item.get().1, index.get() > 0)
                },
            ))
            .child(when(
                move || count() > SHOWN,
                move || {
                    view().child(link_button(
                        "toggle-trades",
                        move || {
                            SharedString::from(if state.all_trades.get() {
                                "收起".to_owned()
                            } else {
                                format!("展开全部 {} 笔", count())
                            })
                        },
                        move || state.all_trades.update(|all| *all = !*all),
                    ))
                },
            )),
    )
}

fn never_bought_box(state: State) -> impl IntoElement {
    view()
        .my(px(8.0))
        .p_3()
        .rounded(px(10.0))
        .bg(AMBER.alpha(0.14))
        .child(
            text(move || {
                SharedString::from(state.outcome.with(|o| {
                    o.as_ref()
                        .map(|o| {
                            format!(
                                "起始资金 {} 元不够买一手（100 股），所以一次也没有成交。",
                                grouped(o.report.result.metrics.initial_cash, 0)
                            )
                        })
                        .unwrap_or_default()
                }))
            })
            .text_size(px(13.0))
            .line_height(px(19.0))
            .text_color(AMBER),
        )
}

fn price(value: f64) -> String {
    if value < 10.0 {
        format!("{value:.3}")
    } else {
        format!("{value:.2}")
    }
}

fn trade_row(trade: Trade, divided: bool) -> impl IntoElement {
    view()
        .py(px(10.0))
        .gap(px(3.0))
        .when(divided, |row| row.border_t(px(1.0)).border_color(LINE))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(format!("{} → {}", trade.entry_date, trade.exit_date))
                        .text_size(px(14.0))
                        .tabular_nums()
                        .text_color(INK),
                )
                .child(
                    text(signed_money(trade.profit))
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(trend(trade.profit)),
                ),
        )
        .child(
            text(format!(
                "{} → {} · {} 股 · 费用 {}",
                price(trade.entry_price),
                price(trade.exit_price),
                grouped(trade.shares as f64, 0),
                money(trade.fees)
            ))
            .text_size(px(12.0))
            .tabular_nums()
            .text_color(MUTED),
        )
}

fn skipped_card(state: State) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    let count = move || {
        state.outcome.with(|o| {
            o.as_ref()
                .map(|o| o.report.result.skipped.len())
                .unwrap_or(0)
        })
    };
    card(
        view()
            .gap_1()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(heading("未成交的信号"))
                    .child(
                        text(move || SharedString::from(format!("共 {} 次", count())))
                            .text_size(px(13.0))
                            .text_color(MUTED)
                            .tabular_nums(),
                    ),
            )
            .child(sort.headings(&[("日期", false), ("方向", false), ("原因", false)]))
            .child(each(
                move || {
                    state.outcome.with(|o| {
                        let Some(outcome) = o else {
                            return Vec::new();
                        };
                        let skipped = &outcome.report.result.skipped;
                        let shown = if state.all_skipped.get() {
                            skipped.len()
                        } else {
                            skipped.len().min(SHOWN)
                        };
                        let sorted = sort.apply(skipped.iter().cloned().enumerate().collect(), |order, (_, left), (_, right)| {
                            match order.column {
                                0 => order.cmp(&left.date, &right.date),
                                1 => order.cmp(&matches!(left.side, Side::Sell), &matches!(right.side, Side::Sell)),
                                _ => order.cmp(&left.reason, &right.reason),
                            }
                        });
                        sorted.into_iter().take(shown).collect::<Vec<_>>()
                    })
                },
                |item: &(usize, Skipped)| item.0,
                |item, index| {
                    skipped_row(item.get().1, index.get() > 0)
                },
            ))
            .child(when(
                move || count() > SHOWN,
                move || {
                    view().child(link_button(
                        "toggle-skipped",
                        move || {
                            SharedString::from(if state.all_skipped.get() {
                                "收起".to_owned()
                            } else {
                                format!("展开全部 {} 次", count())
                            })
                        },
                        move || state.all_skipped.update(|all| *all = !*all),
                    ))
                },
            )),
    )
}

fn skipped_row(skipped: Skipped, divided: bool) -> impl IntoElement {
    let (side, color) = match skipped.side {
        Side::Buy => ("买入", RISE),
        Side::Sell => ("卖出", FALL),
    };
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .py(px(10.0))
        .when(divided, |row| row.border_t(px(1.0)).border_color(LINE))
        .child(
            text(skipped.date.to_string())
                .text_size(px(13.0))
                .text_color(MUTED)
                .tabular_nums(),
        )
        .child(tag(side, color, color.alpha(0.14)))
        .child(
            view()
                .flex_1()
                .child(text(skipped.reason).text_size(px(14.0)).text_color(INK)),
        )
}

fn footnote() -> impl IntoElement {
    text("历史回测不代表未来收益。信号在次日开盘成交，已计入佣金、印花税和滑点。")
        .text_size(px(12.0))
        .line_height(px(19.0))
        .text_color(MUTED)
}

/// `value` with thousands separators and `decimals` decimals.
fn grouped(value: f64, decimals: usize) -> String {
    let text = format!("{:.*}", decimals, value.abs());
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole.to_owned(), Some(fraction.to_owned())),
        None => (text, None),
    };
    let mut out = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    if let Some(fraction) = fraction {
        out.push('.');
        out.push_str(&fraction);
    }
    if value < 0.0 {
        out.insert(0, '-');
    }
    out
}

fn money(value: f64) -> String {
    grouped(value, 2)
}

fn signed_money(value: f64) -> String {
    let sign = if value < 0.0 { '-' } else { '+' };
    format!("{sign}{}", grouped(value.abs(), 2))
}
