use super::*;
use crate::theme::BLUE;
use nsh_core::{
    TouchEvent, TouchPhase,
    canvas::{CanvasTextAlign, CanvasTextBaseline},
};
use quant_core::watch::{AuctionPoint, AuctionSeries};

const HEIGHT: f32 = 226.0;
const LEFT: f32 = 54.0;

fn seconds(point: &AuctionPoint) -> f32 {
    (point.time.num_seconds_from_midnight() - (9 * 60 + 15) * 60) as f32
}

fn draw(data: &AuctionSeries, width: f32, decimals: usize, cursor: Option<usize>) -> Painter {
    let mut chart = Painter::new()
        .font("tabular-nums 11px sans-serif")
        .text_baseline(CanvasTextBaseline::Middle);
    if width < 140.0 || data.points.is_empty() {
        return chart;
    }
    let span = width - LEFT - 18.0;
    let horizontal = |point: &AuctionPoint| LEFT + seconds(point) / 600.0 * span;
    let mut high = data.points[0].price;
    let mut low = high;
    let mut max_matched = 1;
    let mut max_unmatched = 1;
    for point in &data.points {
        high = high.max(point.price);
        low = low.min(point.price);
        max_matched = max_matched.max(point.matched.unwrap_or_default());
        max_unmatched = max_unmatched.max(point.unmatched.unwrap_or_default().abs());
    }
    if low == high {
        let step = 10f64.powi(-(decimals as i32));
        high += step;
        low -= step;
    }
    let vertical = |price: f64| 10.0 + 98.0 * ((high - price) / (high - low)) as f32;
    chart = chart.stroke_color(LINE).line_width(1.0).begin_path();
    for height in [10.0, 59.0, 108.0, 151.0, 180.0] {
        chart = chart.move_to(LEFT, height).line_to(LEFT + span, height);
    }
    for fraction in [0.0, 0.5, 1.0] {
        let position = LEFT + span * fraction;
        chart = chart.move_to(position, 5.0).line_to(position, 205.0);
    }
    chart = chart
        .stroke()
        .fill_color(MUTED)
        .text_align(CanvasTextAlign::Left);
    for price in [high, (high + low) / 2.0, low] {
        chart = chart.fill_text(&format_number(price, decimals), 0.0, vertical(price));
    }
    chart = chart
        .fill_color(BLUE)
        .fill_text("匹配量", 0.0, 133.0)
        .fill_color(MUTED)
        .fill_text("估算余量", 0.0, 180.0)
        .text_align(CanvasTextAlign::Center);
    for (fraction, label) in [(0.0, "09:15"), (0.5, "09:20"), (1.0, "09:25")] {
        chart = chart.fill_text(label, LEFT + fraction * span, 216.0);
    }
    let bar_width = (span / 220.0).clamp(1.0, 4.0);
    let mut previous = None;
    for point in &data.points {
        let position = horizontal(point);
        let height = vertical(point.price);
        if let Some((last_time, last_position, last_height)) = previous
            && seconds(point) - last_time <= 9.0
        {
            chart = chart
                .stroke_color(NAVY)
                .line_width(1.6)
                .begin_path()
                .move_to(last_position, last_height)
                .line_to(position, height)
                .stroke();
        }
        previous = Some((seconds(point), position, height));
        chart = chart
            .fill_color(NAVY)
            .fill_rect(position - 1.2, height - 1.2, 2.4, 2.4);
        if let Some(volume) = point.matched {
            let size = 34.0 * volume as f32 / max_matched as f32;
            chart = chart.fill_color(BLUE).fill_rect(
                position - bar_width / 2.0,
                151.0 - size,
                bar_width,
                size,
            );
        }
        if let Some(volume) = point.unmatched {
            let size = 22.0 * volume as f32 / max_unmatched as f32;
            chart = chart.fill_color(trend(volume as f64)).fill_rect(
                position - bar_width / 2.0,
                180.0 - size.max(0.0),
                bar_width,
                size.abs(),
            );
        }
    }
    if let Some(point) = cursor
        .and_then(|index| data.points.get(index))
        .or(data.points.last())
    {
        let position = horizontal(point);
        chart = chart
            .stroke_color(AMBER)
            .line_width(1.0)
            .begin_path()
            .move_to(position, 4.0)
            .line_to(position, 204.0)
            .stroke()
            .fill_color(AMBER)
            .fill_rect(position - 3.0, vertical(point.price) - 3.0, 6.0, 6.0);
    }
    chart
}

fn readout(point: &AuctionPoint, decimals: usize) -> String {
    let price = format_number(point.price, decimals);
    let size = point
        .matched
        .map(|value| format!("{} 股", format_amount(value as f64)))
        .unwrap_or_else(|| "—".into());
    if point.time.minute() == 25 {
        return format!("09:25:00  开盘 {price} · 成交 {size}");
    }
    let remainder = point
        .unmatched
        .map(|value| {
            let side = if value > 0 { "余买" } else { "余卖" };
            format!("估算{side} {} 股", format_amount(value.abs() as f64))
        })
        .unwrap_or_else(|| "余量缺样".into());
    format!("{}  试撮 {price} · 匹配 {size} · {remainder}", point.time)
}

pub(super) fn panel(session: Session, symbol: String) -> impl IntoElement {
    let decimals = symbol_decimals(&symbol);
    let series = signal(None::<AuctionSeries>);
    let status = signal("读取竞价行情…".to_owned());
    let cursor = signal(None::<usize>);
    let width = signal(0.0_f32);
    let locate = move |position: f32| {
        let target = (position - LEFT) / (width.get_untracked() - LEFT - 18.0).max(1.0) * 600.0;
        cursor.set(series.with_untracked(|data| {
            data.as_ref()?
                .points
                .iter()
                .enumerate()
                .min_by_key(|(_, point)| (seconds(point) - target).abs() as u32)
                .map(|(index, _)| index)
        }));
    };
    spawn(async move {
        let path = format!("/charts/{symbol}/auction");
        loop {
            match session.server.get().get::<AuctionSeries>(&path).await {
                Ok(data) => {
                    let label = match data.confirmed_at {
                        Some(time) => format!("{} · 行情回报 {time}", data.date),
                        None if data.points.is_empty() => format!("{} · 暂无竞价样本", data.date),
                        None => format!("{} · 试撮行情", data.date),
                    };
                    status.set(label);
                    series.set(Some(data));
                }
                Err(error) => {
                    status.set(error);
                    series.set(None);
                }
            }
            let now = DateTime::<Utc>::from(SystemTime::now()) + chrono::Duration::hours(8);
            let live = now.hour() == 9 && (14..29).contains(&now.minute());
            timer(Duration::from_secs(if live { 3 } else { 60 })).await;
        }
    });
    card(
        view()
            .gap_2()
            .child(heading("集合竞价分时"))
            .child(muted(move || status.get()))
            .child(when(
                move || series.with(|data| data.as_ref().is_some_and(|day| !day.points.is_empty())),
                move || {
                    view()
                        .gap_2()
                        .child(
                            text(move || {
                                series.with(|data| {
                                    let Some(day) = data else {
                                        return String::new();
                                    };
                                    cursor
                                        .get()
                                        .and_then(|index| day.points.get(index))
                                        .or(day.points.last())
                                        .map(|point| readout(point, decimals))
                                        .unwrap_or_default()
                                })
                            })
                            .text_color(INK)
                            .text_size(px(13.0))
                            .tabular_nums(),
                        )
                        .child(
                            canvas(move || {
                                series.with(|data| {
                                    data.as_ref().map_or_else(Painter::new, |day| {
                                        draw(day, width.get(), decimals, cursor.get())
                                    })
                                })
                            })
                            .test_id("auction-chart")
                            .role(AccessibilityRole::Image)
                            .label("竞价价格、匹配量、估算余买余卖")
                            .w_full()
                            .h(px(HEIGHT))
                            .on_layout(move |bounds: &Bounds<Points>| {
                                width.set(bounds.size.width.0)
                            })
                            .on_mouse_move(move |event: &MouseEvent| locate(event.position.x.0))
                            .on_mouse_leave(move |_: &MouseEvent| cursor.set(None))
                            .on_touch(move |event: &TouchEvent| match event.phase {
                                TouchPhase::Start | TouchPhase::Move => {
                                    if let Some(point) =
                                        event.points.iter().find(|point| point.changed)
                                    {
                                        locate(point.location.x.0);
                                    }
                                }
                                TouchPhase::End | TouchPhase::Cancel => cursor.set(None),
                            }),
                        )
                },
            )),
    )
}
