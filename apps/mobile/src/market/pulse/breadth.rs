use super::*;
use quant_core::watch::{BoardPoint, Breadth};

fn signed(change: Option<f64>) -> String {
    change
        .map(|value| format!("{value:+.2}%"))
        .unwrap_or_else(|| "—".into())
}

fn rate(count: usize, total: usize) -> Option<f64> {
    (total > 0).then(|| count as f64 * 100.0 / total as f64)
}

fn percent(value: Option<f64>) -> String {
    value
        .map(|number| format!("{number:.1}%"))
        .unwrap_or_else(|| "—".into())
}

fn ratios(point: &BoardPoint) -> [Option<f64>; 2] {
    [
        rate(point.sealed, point.sealed + point.broken),
        rate(point.resealed, point.resealed + point.broken),
    ]
}

pub(super) fn panel(data: Signal<Option<Pulse>>) -> impl IntoElement {
    let selected = signal(None::<usize>);
    let mut metrics = view().flex_row().gap_1();
    for (index, label) in ["沪深同期增幅", "人气前20反馈", "封板率"]
        .into_iter()
        .enumerate()
    {
        metrics = metrics.child(
            button()
                .flex_1()
                .py_2()
                .items_center()
                .rounded(px(8.0))
                .bg(move || {
                    paint(if selected.get() == Some(index) {
                        SELECTED
                    } else {
                        BACKGROUND
                    })
                })
                .on_press(move || selected.set((selected.get() != Some(index)).then_some(index)))
                .child(muted(label))
                .child(
                    text(move || {
                        data.with(|pulse| {
                            let Some(pulse) = pulse else {
                                return String::new();
                            };
                            let breadth = &pulse.breadth;
                            match index {
                                0 => {
                                    signed(breadth.turnover.last().and_then(|point| point.change()))
                                }
                                1 => {
                                    signed(breadth.popular.as_ref().and_then(|sample| sample.mean))
                                }
                                _ => percent(
                                    breadth.boards.last().and_then(|point| ratios(point)[0]),
                                ),
                            }
                        })
                    })
                    .text_size(px(16.))
                    .text_color(INK),
                )
                .child(muted(move || {
                    data.with(|pulse| {
                        let time = pulse.as_ref().and_then(|pulse| match index {
                            0 => pulse.breadth.turnover.last().map(|point| point.time),
                            1 => pulse.breadth.popular.as_ref().map(|sample| sample.time),
                            _ => pulse.breadth.boards.last().map(|point| point.time),
                        });
                        time.map(|time| time.format("%H:%M").to_string())
                            .unwrap_or_else(|| "待采集".into())
                    })
                })),
        );
    }
    view().gap_2().child(metrics).child(when(
        move || selected.get().is_some(),
        move || {
            view()
                .gap_1()
                .child(
                    text(move || {
                        data.with(|pulse| {
                            pulse
                                .as_ref()
                                .map(|pulse| {
                                    detail(&pulse.breadth, selected.get().unwrap_or_default())
                                })
                                .unwrap_or_default()
                        })
                    })
                    .text_color(INK)
                    .text_size(px(13.)),
                )
                .child(when(
                    move || {
                        data.with(|pulse| {
                            pulse.as_ref().is_some_and(|pulse| match selected.get() {
                                Some(0) => !pulse.breadth.turnover.is_empty(),
                                Some(2) => !pulse.breadth.boards.is_empty(),
                                _ => false,
                            })
                        })
                    },
                    move || curves(data, selected),
                ))
        },
    ))
}

fn detail(breadth: &Breadth, index: usize) -> String {
    match index {
        0 => {
            let Some(latest) = breadth.turnover.last() else {
                return "暂无沪深同期成交额".into();
            };
            let mut lines = vec![format!(
                "{}  沪深累计 {:.1} 亿",
                latest.time.format("%H:%M"),
                latest.amount / 1e8
            )];
            if let (Some(date), Some(amount)) = (breadth.previous, latest.prior) {
                lines.push(format!(
                    "{} 同期 {:.1} 亿  ·  {:+.1} 亿",
                    date.format("%m-%d"),
                    amount / 1e8,
                    (latest.amount - amount) / 1e8
                ));
            } else {
                lines.push("缺少前一交易日同分钟数据".into());
            }
            let checkpoints = breadth
                .turnover
                .iter()
                .filter(|point| {
                    matches!(
                        point.time.hour() * 60 + point.time.minute(),
                        575 | 585 | 600
                    )
                })
                .map(|point| format!("{} {}", point.time.format("%H:%M"), signed(point.change())))
                .collect::<Vec<_>>();
            if !checkpoints.is_empty() {
                lines.push(checkpoints.join("   "));
            }
            lines.join("\n")
        }
        1 => {
            let Some(sample) = &breadth.popular else {
                return "等待上一期人气榜和当日有效行情".into();
            };
            format!(
                "{} {} 榜单  ·  {} 行情\n平均涨跌 {}（{}/{}）  ·  上涨 {}  涨停 {}\n开盘平均 {}（{} 只）",
                sample.date,
                sample.ranked_at.format("%H:%M"),
                sample.time.format("%H:%M"),
                signed(sample.mean),
                sample.quoted,
                sample.total,
                sample.positive,
                sample.sealed,
                signed(sample.opening),
                sample.opened
            )
        }
        _ => {
            let Some(point) = breadth.boards.last() else {
                return "等待涨停和炸板快照".into();
            };
            let mut lines = vec![format!(
                "{}  涨停 {}  ·  炸板 {}  ·  回封 {}",
                point.time.format("%H:%M"),
                point.sealed,
                point.broken,
                point.resealed
            )];
            if let Some(tiers) = breadth.promotion {
                for (labels, pair) in [["一进二", "二进三"], ["三进四", "四板以上"]]
                    .iter()
                    .zip(tiers.chunks(2))
                {
                    lines.push(
                        labels
                            .iter()
                            .zip(pair)
                            .map(|(label, tier)| {
                                format!(
                                    "{label} {}/{} {}",
                                    tier.advanced,
                                    tier.eligible,
                                    percent(rate(tier.advanced, tier.eligible))
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("   "),
                    );
                }
            } else {
                lines.push("缺前一交易日收盘榜，晋级率待补".into());
            }
            lines.join("\n")
        }
    }
}

fn curves(data: Signal<Option<Pulse>>, selected: Signal<Option<usize>>) -> impl IntoElement {
    let width = signal(0.0f32);
    canvas(move || {
        data.with(|pulse| {
            let mut painter = Painter::new();
            let Some(pulse) = pulse else { return painter };
            let right = width.get() - 2.;
            if right < 1. {
                return painter;
            }
            let turnover = selected.get() == Some(0);
            let breadth = &pulse.breadth;
            let mut points = Vec::new();
            let mut maximum = 100.;
            let mut labels = ["当日累计".to_owned(), "前日同期".to_owned()];
            if turnover {
                for point in &breadth.turnover {
                    maximum = point
                        .amount
                        .max(maximum)
                        .max(point.prior.unwrap_or_default());
                    points.push((point.time, [Some(point.amount), point.prior]));
                }
            } else {
                for point in &breadth.boards {
                    points.push((point.time, ratios(point)));
                }
                if let Some((_, values)) = points.last() {
                    labels = [
                        format!("封板率 {}", percent(values[0])),
                        format!("回封率 {}", percent(values[1])),
                    ];
                }
            }
            painter = painter
                .fill_color(NAVY)
                .fill_text(&labels[0], 0., 12.)
                .fill_color(AMBER)
                .fill_text(&labels[1], right / 2., 12.);
            for (index, color) in [NAVY, AMBER].into_iter().enumerate() {
                let mut previous = None;
                for (time, values) in &points {
                    let Some(value) = values[index] else { continue };
                    let minute = time.hour() * 60 + time.minute();
                    let slot = match minute {
                        570..=690 => minute - 570,
                        780..=900 => minute - 660,
                        _ => continue,
                    };
                    let left = right * slot as f32 / 240.;
                    let top = 95. - (value / maximum) as f32 * 70.;
                    if let Some((prior, start, high)) = previous
                        && prior + 1 == minute
                    {
                        painter = painter
                            .stroke_color(color)
                            .line_width(1.6)
                            .begin_path()
                            .move_to(start, high)
                            .line_to(left, top)
                            .stroke();
                    } else {
                        painter = painter.fill_color(color).fill_rect(left, top, 2., 2.);
                    }
                    previous = Some((minute, left, top));
                }
            }
            painter
                .fill_color(MUTED)
                .fill_text("09:30", 0., 110.)
                .text_align(CanvasTextAlign::Center)
                .fill_text("11:30 / 13:00", right / 2., 110.)
                .text_align(CanvasTextAlign::Right)
                .fill_text("15:00", right, 110.)
        })
    })
    .w_full()
    .h(px(118.))
    .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
}
