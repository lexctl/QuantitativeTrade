use super::{replay::Replay, *};
use crate::server::{TickPoint, TickSeries};
use chrono::{NaiveDate, NaiveTime};
use crate::theme::{FALL, RISE};
use nsh_core::{
    TouchEvent, TouchPhase,
    canvas::{CanvasTextAlign, CanvasTextBaseline},
};

const HEIGHT: f32 = 306.0;
const VOLUME_BASE: f32 = 226.0;
const RATIO_BASE: f32 = 270.0;
const MAX_GAP: i64 = 9;

impl TickPoint {
    fn imbalance(&self) -> Option<f64> {
        let total = |levels: &[Option<(f64, i64)>; 5]| {
            levels
                .iter()
                .flatten()
                .map(|(_, size)| *size as f64)
                .sum::<f64>()
        };
        let bids = total(&self.bids);
        let asks = total(&self.asks);
        (bids + asks > 0.0).then(|| 100.0 * (bids - asks) / (bids + asks))
    }

    fn average(&self) -> Option<f64> {
        let volume = self.volume?;
        let amount = self.amount?;
        (volume > 0 && amount > 0.0).then(|| amount / volume as f64)
    }
}

fn draw(
    day: &Day,
    width: f32,
    decimals: usize,
    playback: bool,
    end: usize,
    cursor: Option<usize>,
) -> Painter {
    let samples = &day.samples[..end.min(day.samples.len())];
    let mut painter = Painter::new()
        .font("tabular-nums 10px sans-serif")
        .text_baseline(CanvasTextBaseline::Middle);
    let Some(first) = samples.first() else {
        return painter;
    };
    if width < 48.0 {
        return painter;
    }
    let center = if day.reference > 0.0 {
        day.reference
    } else {
        first.price
    };
    let mut half = 10f64.powi(-(decimals as i32));
    let mut max_volume = 1;
    for sample in samples {
        half = half.max((sample.price - center).abs());
        if let Some(average) = sample.book.and_then(|point| point.average()) {
            half = half.max((average - center).abs());
        }
        max_volume = max_volume.max(sample.volume.unwrap_or_default());
    }
    let (start, length) = span(&day.samples, playback);
    let left = |sample: &Sample| {
        1.0 + (width - 2.0) * offset(sample.time).saturating_sub(start) as f32 / length as f32
    };
    let top = |value: f64| 86.0 + 69.0 * ((center - value) / half) as f32;
    painter = painter.stroke_color(LINE).line_width(1.0).begin_path();
    for height in [43.0, 86.0, 129.0, 172.0, VOLUME_BASE, RATIO_BASE] {
        painter = painter.move_to(0.0, height).line_to(width, height);
    }
    for column in [0.25, 0.5, 0.75] {
        painter = painter
            .move_to(width * column, 0.0)
            .line_to(width * column, HEIGHT);
    }
    painter = painter.stroke();
    for (price, height, color) in [
        (center + half, 8.0, RISE),
        (center, 86.0, MUTED),
        (center - half, 164.0, FALL),
    ] {
        painter = painter
            .fill_color(color)
            .text_align(CanvasTextAlign::Left)
            .fill_text(&format_number(price, decimals), 3.0, height);
        if day.reference > 0.0 && width > 104.0 {
            painter = painter.text_align(CanvasTextAlign::Right).fill_text(
                &format_percent(100.0 * (price / center - 1.0)),
                width - 3.0,
                height,
            );
        }
    }
    let (morning, close) = if playback {
        (
            first.time.format("%H:%M").to_string(),
            day.samples.last().unwrap().time.format("%H:%M").to_string(),
        )
    } else {
        ("09:30".into(), "15:00".into())
    };
    painter = painter
        .fill_color(MUTED)
        .text_align(CanvasTextAlign::Left)
        .fill_text(&morning, 2.0, 181.0)
        .text_align(CanvasTextAlign::Right)
        .fill_text(&close, width - 2.0, 181.0);
    if !playback && width > 140.0 {
        painter = painter.text_align(CanvasTextAlign::Center).fill_text(
            "11:30/13:00",
            width / 2.0,
            181.0,
        );
    }
    let bar = (width
        / if playback {
            day.samples.len() as f32
        } else {
            240.0
        })
    .clamp(1.0, 3.0);
    for sample in samples {
        let position = left(sample);
        if let Some(volume) = sample.volume {
            let height = 32.0 * volume as f32 / max_volume as f32;
            painter = painter.fill_color(trend(sample.change)).fill_rect(
                position,
                VOLUME_BASE - height,
                bar,
                height,
            );
        }
        if let Some(imbalance) = sample.book.and_then(|point| point.imbalance()) {
            let height = imbalance as f32 * 0.31;
            painter = painter.fill_color(trend(imbalance)).fill_rect(
                position,
                RATIO_BASE - height.max(0.0),
                bar,
                height.abs().max(1.0),
            );
        }
    }
    painter = painter
        .fill_color(MUTED)
        .text_align(CanvasTextAlign::Left)
        .fill_text("成交量", 3.0, 196.0)
        .fill_text("五档委比", 3.0, 235.0);
    for average in [true, false] {
        let color = if average { AMBER } else { INK };
        painter = painter
            .stroke_color(color)
            .line_width(if average { 1.0 } else { 1.4 })
            .begin_path();
        let mut prior = None;
        for sample in samples {
            let price = if average {
                sample.book.and_then(|point| point.average())
            } else {
                Some(sample.price)
            };
            let Some(price) = price else {
                prior = None;
                continue;
            };
            let position = left(sample);
            let height = top(price);
            let gap = if playback { MAX_GAP } else { 60 };
            if prior.is_some_and(|time: NaiveTime| (sample.time - time).num_seconds() <= gap) {
                painter = painter.line_to(position, height);
            } else {
                painter = painter
                    .move_to(position, height)
                    .line_to(position + 1.0, height);
            }
            prior = Some(sample.time);
        }
        painter = painter.stroke();
    }
    if let Some(sample) = cursor.and_then(|index| samples.get(index)) {
        let position = left(sample);
        let height = top(sample.price);
        painter = painter
            .stroke_color(NAVY)
            .line_width(1.0)
            .begin_path()
            .move_to(position, 0.0)
            .line_to(position, HEIGHT)
            .move_to(0.0, height)
            .line_to(width, height)
            .stroke()
            .fill_color(NAVY)
            .fill_rect(position - 2.0, height - 2.0, 4.0, 4.0);
    }
    painter
}

#[derive(Clone, Copy, PartialEq)]
struct Sample {
    time: NaiveTime,
    price: f64,
    volume: Option<i64>,
    change: f64,
    book: Option<TickPoint>,
}

#[derive(Default, PartialEq)]
struct Day {
    date: Option<NaiveDate>,
    reference: f64,
    samples: Vec<Sample>,
}

fn offset(time: NaiveTime) -> u32 {
    let seconds = time.num_seconds_from_midnight();
    if time.hour() >= 13 {
        (seconds - 11 * 3600).min(14400)
    } else {
        seconds.saturating_sub(9 * 3600 + 1800).min(7200)
    }
}

fn book_at(series: &TickSeries, date: NaiveDate, time: NaiveTime) -> Option<TickPoint> {
    if series.date != Some(date) {
        return None;
    }
    let end = series.points.partition_point(|point| point.time <= time);
    let point = series.points.get(end.checked_sub(1)?)?;
    ((time - point.time).num_seconds() <= MAX_GAP).then_some(*point)
}

fn minutes(chart: &Chart, series: &TickSeries, quote: Option<&Quote>) -> Day {
    let Some(&date) = chart.dates.last() else {
        return Day::default();
    };
    let start = chart.dates.partition_point(|day| *day < date);
    let mut samples: Vec<_> = (start..chart.times.len())
        .map(|index| {
            let time = chart.times[index];
            Sample {
                time,
                price: chart.close[index],
                volume: Some(chart.volume[index]),
                change: chart.close[index] - chart.open[index],
                book: book_at(series, date, time),
            }
        })
        .collect();
    let quote = quote.filter(|quote| quote.date == date);
    if let Some(quote) = quote
        && let Some(time) = quote.time
        && let Some(last) = samples.last_mut()
        && time >= last.time
        && time >= NaiveTime::from_hms_opt(9, 30, 0).unwrap()
    {
        let current = Sample {
            time,
            price: quote.price,
            volume: None,
            change: quote.price - last.price,
            book: Some(TickPoint {
                time,
                price: quote.price,
                prev_close: quote.prev_close,
                bids: quote.bids,
                asks: quote.asks,
                volume: quote.volume,
                amount: Some(quote.amount),
            }),
        };
        if time == last.time || (offset(time) == offset(last.time) && last.time.hour() != 11) {
            last.book = current.book;
        } else {
            samples.push(current);
        }
    }
    let reference = quote
        .map(|quote| quote.prev_close)
        .or_else(|| {
            samples
                .iter()
                .find_map(|sample| sample.book.map(|point| point.prev_close))
        })
        .or_else(|| start.checked_sub(1).map(|index| chart.close[index]))
        .unwrap_or_default();
    Day {
        date: Some(date),
        reference,
        samples,
    }
}

fn snapshots(series: &TickSeries) -> Day {
    let mut previous: Option<&TickPoint> = None;
    let samples = series
        .points
        .iter()
        .map(|point| {
            let prior = previous
                .replace(point)
                .filter(|prior| (point.time - prior.time).num_seconds() <= MAX_GAP);
            Sample {
                time: point.time,
                price: point.price,
                volume: prior
                    .and_then(|prior| point.volume?.checked_sub(prior.volume?))
                    .filter(|delta| *delta >= 0),
                change: prior.map_or(0.0, |prior| point.price - prior.price),
                book: Some(*point),
            }
        })
        .collect();
    Day {
        date: series.date,
        reference: series.points.first().map_or(0.0, |point| point.prev_close),
        samples,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_lookup_stays_on_the_selected_day_and_avoids_future_or_stale_quotes() {
        let series: TickSeries = serde_json::from_value(serde_json::json!({
            "date":"2026-12-28", "dates":["2026-12-28"],
            "points":[
                {"time":"11:30:00", "price":4.0, "bids":[[4.0,10],null,null,null,[3.99,20]],
                    "asks":[null,[4.01,10],null,null,null],"volume":100,"amount":400.0},
                {"time":"13:00:03", "price":4.1}
            ]
        }))
        .unwrap();
        let date = series.date.unwrap();
        let lookup = |time: &str| book_at(&series, date, time.parse().unwrap());
        assert!(lookup("11:29:59").is_none());
        assert!(lookup("11:30:10").is_none());
        assert!(lookup("13:00:00").is_none());
        assert!(book_at(&series, date.pred_opt().unwrap(), series.points[0].time).is_none());
        let point = lookup("11:30:09").unwrap();
        assert_eq!(point.imbalance(), Some(50.0));
        assert_eq!(point.average(), Some(4.0));
        assert_eq!(series.points[1].imbalance(), None);
        let day = snapshots(&series);
        assert_eq!(span(&day.samples, true), (7200, 3));
        assert_eq!(nearest(&day.samples, true, 0.0), Some(0));
        assert_eq!(nearest(&day.samples, true, 1.0), Some(1));
    }
}

fn span(samples: &[Sample], playback: bool) -> (u32, u32) {
    if playback && let (Some(first), Some(last)) = (samples.first(), samples.last()) {
        let start = offset(first.time);
        return (start, offset(last.time).saturating_sub(start).max(1));
    }
    (0, 14400)
}

fn nearest(samples: &[Sample], playback: bool, fraction: f32) -> Option<usize> {
    let (start, length) = span(samples, playback);
    let target = start + (fraction.clamp(0.0, 1.0) * length as f32).round() as u32;
    let after = samples.partition_point(|sample| offset(sample.time) <= target);
    match (after.checked_sub(1), samples.get(after)) {
        (Some(before), Some(next))
            if offset(next.time) - target < target - offset(samples[before].time) =>
        {
            Some(after)
        }
        (Some(before), _) => Some(before),
        (None, Some(_)) => Some(0),
        (None, None) => None,
    }
}

pub(super) fn plot(state: State, replay: Replay, playback: bool) -> impl IntoElement {
    let index = state.detail.with_untracked(|item| {
        item.as_ref().is_some_and(|item| ths::is_code(&item.symbol))
    });
    let width = signal(0.0_f32);
    let hover = signal(None::<usize>);
    let decimals = state.detail.with_untracked(|item| {
        item.as_ref()
            .map_or(2, |item| symbol_decimals(&item.symbol))
    });
    let day = computed(move || {
        replay.series.with(|series| {
            if playback {
                return snapshots(series);
            }
            state.chart.with(|part| {
                let Part::Ready(chart) = part else {
                    return Day::default();
                };
                state.quote.with(|quote| {
                    minutes(
                        chart,
                        series,
                        match quote {
                            Part::Ready(quote) => Some(quote),
                            _ => None,
                        },
                    )
                })
            })
        })
    });
    let cursor = computed(move || {
        day.with(|day| {
            let end = if playback {
                replay.cursor.get()
            } else {
                day.samples.len()
            };
            let last = end.min(day.samples.len()).checked_sub(1)?;
            Some(hover.get().unwrap_or(last).min(last))
        })
    });
    let selected = computed(move || day.with(|day| day.samples.get(cursor.get()?).copied()));
    let book = computed(move || selected.get()?.book);
    let locate = move |left: f32, seek: bool| {
        if width.get_untracked() <= 0.0 {
            return;
        }
        let position =
            day.with_untracked(|day| nearest(&day.samples, playback, left / width.get_untracked()));
        if playback
            && seek
            && !replay.task.busy.get_untracked()
            && let Some(index) = position
        {
            replay.playing.set(false);
            replay.active.set(true);
            replay.cursor.set(index + 1);
            hover.set(None);
        } else {
            hover.set(position);
        }
    };
    view()
        .gap(px(5.0))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    text(move || {
                        day.with(|day| match (day.date, selected.get()) {
                            (Some(date), Some(sample)) => {
                                format!("{} {}", date.format("%m-%d"), sample.time)
                            }
                            _ => String::new(),
                        })
                    })
                    .text_color(MUTED)
                    .text_size(px(11.0))
                    .tabular_nums(),
                )
                .child(
                    text(move || {
                        selected.get().map_or_else(String::new, |sample| {
                            format!("分时价 {}", format_number(sample.price, decimals))
                        })
                    })
                    .text_size(px(12.0))
                    .tabular_nums()
                    .text_color(move || {
                        paint(day.with(|day| {
                            selected
                                .get()
                                .map_or(INK, |sample| trend(sample.price - day.reference))
                        }))
                    }),
                )
                .child(
                    text(move || {
                        book.get().and_then(|point| point.average()).map_or_else(
                            || "均价 —".into(),
                            |avg| format!("均价 {}", format_number(avg, decimals)),
                        )
                    })
                    .text_color(AMBER)
                    .text_size(px(12.0))
                    .tabular_nums(),
                ),
        )
        .child(
            view()
                .flex_row()
                .border_1()
                .border_color(LINE)
                .child(
                    view().flex_1().child(
                        canvas(move || {
                            day.with(|day| {
                                let end = if playback {
                                    replay.cursor.get()
                                } else {
                                    day.samples.len()
                                };
                                let crosshair = if playback || hover.get().is_some() {
                                    cursor.get()
                                } else {
                                    None
                                };
                                draw(day, width.get(), decimals, playback, end, crosshair)
                            })
                        })
                        .test_id(if playback {
                            "tick-chart"
                        } else {
                            "intraday-chart"
                        })
                        .role(AccessibilityRole::Image)
                        .label("分时价格、均价、成交量和五档委比")
                        .w_full()
                        .h(px(HEIGHT))
                        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
                        .on_mouse_move(move |event: &MouseEvent| {
                            locate(event.position.x.0, event.pressed_button.is_some())
                        })
                        .on_mouse_up(move |event: &MouseEvent| locate(event.position.x.0, true))
                        .on_mouse_leave(move |_: &MouseEvent| hover.set(None))
                        .on_touch(move |event: &TouchEvent| match event.phase {
                            TouchPhase::Start | TouchPhase::Move => {
                                if let Some(point) = event.points.iter().find(|point| point.changed)
                                {
                                    locate(point.location.x.0, true);
                                }
                            }
                            TouchPhase::End | TouchPhase::Cancel => hover.set(None),
                        }),
                    ),
                )
                .when(!index, |row| row.child(ladder(book, decimals))),
        )
        .child(
            view()
                .flex_row()
                .justify_between()
                .flex_wrap()
                .child(
                    text(move || {
                        selected.get().and_then(|sample| sample.volume).map_or_else(
                            || "成交量 —".into(),
                            |size| format!("成交量 {}", format_amount(size as f64)),
                        )
                    })
                    .text_color(MUTED)
                    .text_size(px(11.0)),
                )
                .child(
                    text(move || {
                        if !playback && hover.get().is_none() && state.quote_stale.get() {
                            return "报价暂未更新".to_owned();
                        }
                        if index {
                            return "同花顺指数".to_owned();
                        }
                        match book.get() {
                            Some(point) if point.imbalance().is_some() => {
                                format!("盘口 {} · 源单位", point.time)
                            }
                            _ => "该时刻暂无五档".to_owned(),
                        }
                    })
                    .text_size(px(11.0))
                    .text_color(MUTED),
                ),
        )
}

fn ladder(book: Memo<Option<TickPoint>>, decimals: usize) -> impl IntoElement {
    let side = move |buy: bool| {
        let labels = if buy {
            ["买一", "买二", "买三", "买四", "买五"]
        } else {
            ["卖五", "卖四", "卖三", "卖二", "卖一"]
        };
        labels
            .into_iter()
            .enumerate()
            .map(move |(index, label)| {
                let level = move || {
                    let point = book.get()?;
                    if buy {
                        point.bids[index]
                    } else {
                        point.asks[4 - index]
                    }
                };
                view()
                    .h(px(24.0))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(text(label).text_size(px(11.0)).text_color(MUTED))
                    .child(
                        text(move || {
                            level().map_or_else(
                                || "—".into(),
                                |(price, _)| format_number(price, decimals),
                            )
                        })
                        .tabular_nums()
                        .text_size(px(12.0))
                        .text_color(move || {
                            paint(match (level(), book.get()) {
                                (Some((price, _)), Some(point)) if point.prev_close > 0.0 => {
                                    trend(price - point.prev_close)
                                }
                                _ => INK,
                            })
                        }),
                    )
                    .child(
                        text(move || {
                            level().map_or_else(
                                || "—".into(),
                                |(_, size)| {
                                    if size >= 1000000 {
                                        format_amount(size as f64)
                                    } else {
                                        size.to_string()
                                    }
                                },
                            )
                        })
                        .text_size(px(11.0))
                        .text_color(INK)
                        .tabular_nums(),
                    )
            })
            .collect::<Vec<_>>()
    };
    let ratio = move || book.get().and_then(|point| point.imbalance());
    let width = signal(0.0f32);
    view()
        .test_id("intraday-book")
        .w(px(128.0))
        .border_l(px(1.0))
        .border_color(LINE)
        .px(px(5.0))
        .justify_between()
        .child(
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .h(px(24.0))
                .child(
                    text("五档")
                        .text_color(RISE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.0)),
                )
                .child(text("价格 / 挂单量").text_color(MUTED).text_size(px(10.0))),
        )
        .child(side(false))
        .child(
            canvas(move || {
                let width = width.get();
                let Some(value) = ratio() else {
                    return Painter::new()
                        .fill_color(LINE)
                        .fill_rect(0.0, 0.0, width, 3.0);
                };
                let split = (value as f32 + 100.0) * width / 200.0;
                Painter::new()
                    .fill_color(RISE)
                    .fill_rect(0.0, 0.0, split, 3.0)
                    .fill_color(FALL)
                    .fill_rect(split, 0.0, width - split, 3.0)
            })
            .w_full()
            .h(px(3.0))
            .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0)),
        )
        .child(side(true))
        .child(
            text(move || {
                ratio().map_or_else(
                    || "委比 —".into(),
                    |value| format!("委比 {}", format_percent(value)),
                )
            })
            .text_size(px(12.0))
            .tabular_nums()
            .text_color(move || paint(ratio().map_or(MUTED, trend)))
            .h(px(24.0)),
        )
}
