//! The chart card: moving averages, ranges, the readout and the
//! candles drawn on a canvas.

use chrono::{Months, NaiveDate, Timelike};
use hc_ui::{
    AMBER, BLUE, FALL, INK, LINE, MINT, MUTED, RISE, card, muted, paint, segmented, trend,
};
use nsh_core::{
    TouchEvent, TouchPhase,
    canvas::{CanvasTextAlign, CanvasTextBaseline, LineCap, LineJoin},
    prelude::*,
};

use super::{Part, State, format_amount, format_number, format_percent, retry, symbol_decimals};
use crate::{
    home::Session,
    server::{Chart, Quote},
};

static RANGES: [&str; 4] = ["3月", "6月", "1年", "全部"];
static PERIODS: [&str; 7] = ["日K线", "分时", "1分", "5分", "15分", "30分", "60分"];
pub(super) const INTRADAY: usize = 1;
pub(super) const MINUTES: [Option<u8>; 7] = [
    None,
    Some(1),
    Some(1),
    Some(5),
    Some(15),
    Some(30),
    Some(60),
];
static MINUTE_RANGES: [&str; 4] = ["60根", "120根", "240根", "全部"];
static ADJUSTED: [&str; 2] = ["前复权", "不复权"];
const MA_PERIODS: [usize; 3] = [5, 10, 20];
const MA_COLORS: [Rgba; 3] = [AMBER, BLUE, MINT];
/// Height of the whole canvas, in points.
const HEIGHT: f32 = 204.0;
const DATE_BAND: f32 = 16.0;
const VOLUME_HEIGHT: f32 = 32.0;
const GAP: f32 = 6.0;
const PRICE_TOP: f32 = 4.0;
const AXIS_FONT: &str = "tabular-nums 11px sans-serif";

pub(super) fn update_daily(chart: &mut Chart, quote: &Quote) {
    let Some(volume) = quote.volume else { return };
    if !chart.times.is_empty()
        || chart.dates.last().is_some_and(|date| *date > quote.date)
        || volume <= 0
        || quote.open <= 0.0
        || quote.low <= 0.0
        || quote.high < quote.open.max(quote.price)
        || quote.low > quote.open.min(quote.price)
    {
        return;
    }
    if chart.dates.last() == Some(&quote.date) {
        let index = chart.dates.len() - 1;
        chart.open[index] = quote.open;
        chart.high[index] = quote.high;
        chart.low[index] = quote.low;
        chart.close[index] = quote.price;
        chart.volume[index] = volume;
    } else {
        chart.dates.push(quote.date);
        chart.open.push(quote.open);
        chart.high.push(quote.high);
        chart.low.push(quote.low);
        chart.close.push(quote.price);
        chart.volume.push(volume);
    }
}

pub(super) fn chart_card(session: Session, state: State) -> impl IntoElement {
    card(
        view()
            .gap(px(8.0))
            .child(when(
                move || state.period.get() != INTRADAY,
                move || {
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(view().w(px(116.0)).child(segmented(
                            &ADJUSTED,
                            move || usize::from(!state.adjusted.get()),
                            move |index| select_adjusted(session, state, index == 0),
                        )))
                        .child(view().flex_1())
                        .child(ma_legend())
                },
            ))
            .child(segmented(
                &PERIODS,
                move || state.period.get(),
                move |index| {
                    if state.period.get() != index {
                        state.period.set(index);
                        select_range(state, 0);
                        state.chart.set(Part::Loading);
                        super::request_chart(session, state);
                    }
                },
            ))
            .child(when(
                move || state.period.get() != INTRADAY,
                move || {
                    view()
                        .gap(px(8.0))
                        .child(
                            when(
                                move || state.period.get() == 0,
                                move || range_buttons(state, &RANGES),
                            )
                            .otherwise(move || range_buttons(state, &MINUTE_RANGES)),
                        )
                        .child(readout_view(state))
                },
            ))
            .child(chart_body(session, state))
            .child(when(
                move || {
                    state
                        .chart
                        .with(|part| matches!(part, Part::Ready(chart) if chart.stale))
                },
                move || {
                    text("行情暂未更新，显示的是已保存的数据")
                        .text_size(px(12.0))
                        .text_color(AMBER)
                },
            )),
    )
}

fn range_buttons(state: State, labels: &'static [&'static str]) -> impl IntoElement {
    segmented(
        labels,
        move || state.range.get(),
        move |index| select_range(state, index),
    )
}

fn select_range(state: State, index: usize) {
    state.range.set(index);
    state.hover.set(None);
}

fn select_adjusted(session: Session, state: State, adjusted: bool) {
    if state.adjusted.get() == adjusted {
        return;
    }
    state.adjusted.set(adjusted);
    state.hover.set(None);
    state.chart.set(Part::Loading);
    super::request_chart(session, state);
}

fn ma_legend() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(legend_item(MA_PERIODS[0], MA_COLORS[0]))
        .child(legend_item(MA_PERIODS[1], MA_COLORS[1]))
        .child(legend_item(MA_PERIODS[2], MA_COLORS[2]))
}

fn legend_item(period: usize, color: Rgba) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .child(view().size(px(6.0)).rounded(px(3.0)).bg(color))
        .child(
            text(format!("MA{period}"))
                .text_size(px(11.0))
                .text_color(MUTED)
                .tabular_nums(),
        )
}

/// The touched day's figures, or the latest in the range.
fn readout_view(state: State) -> impl IntoElement {
    view().flex_row().flex_wrap().gap_y(px(6.0)).child(each(
        move || readout_cells(state),
        |cell: &Cell| cell.label,
        |cell, _| {
            view()
                .w(relative(0.25))
                .pr(px(4.0))
                .gap(px(1.0))
                .child(
                    text(cell.with_untracked(|cell| cell.label))
                        .text_size(px(11.0))
                        .text_color(MUTED),
                )
                .child(
                    text(move || cell.with(|cell| cell.value.clone()))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(move || paint(cell.with(|cell| cell.color.unwrap_or(INK)))),
                )
        },
    ))
}

fn chart_body(session: Session, state: State) -> impl IntoElement {
    when(
        move || matches!(state.chart.get(), Part::Loading),
        move || placeholder("读取行情…"),
    )
    .otherwise(move || {
        when(
            move || matches!(state.chart.get(), Part::Failed(_)),
            move || {
                let error = state.chart.with(|part| match part {
                    Part::Failed(error) => error.clone(),
                    _ => String::new(),
                });
                view()
                    .h(px(HEIGHT))
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .child(
                        text(error)
                            .text_size(px(13.0))
                            .text_color(MUTED)
                            .text_center(),
                    )
                    .child(retry("retry-chart", state.chart_task.busy, move || {
                        super::retry_chart(session, state)
                    }))
            },
        )
        .otherwise(move || {
            when(
                move || {
                    state
                        .chart
                        .with(|part| matches!(part, Part::Ready(chart) if chart.close.is_empty()))
                },
                move || placeholder("暂无 K 线数据"),
            )
            .otherwise(move || {
                when(
                    move || state.period.get() == INTRADAY,
                    move || intraday_view(state),
                )
                .otherwise(move || canvas_view(state))
            })
        })
    })
}

fn placeholder(label: &'static str) -> impl IntoElement {
    view()
        .h(px(HEIGHT))
        .items_center()
        .justify_center()
        .child(muted(label))
}

fn intraday_view(state: State) -> impl IntoElement {
    let width = signal(0.0_f32);
    view()
        .gap(px(6.0))
        .child(
            text(move || {
                state.chart.with(|part| match part {
                    Part::Ready(chart) if !chart.close.is_empty() => {
                        let last = chart.close.len() - 1;
                        format!(
                            "{}  {}   分时价 {}   成交量 {}",
                            chart.dates[last],
                            chart.times[last].format("%H:%M"),
                            format_number(chart.close[last], decimals_of(state)),
                            super::format_amount(chart.volume[last] as f64)
                        )
                    }
                    _ => String::new(),
                })
            })
            .text_size(px(12.0))
            .text_color(INK)
            .tabular_nums(),
        )
        .child(
            canvas(move || {
                state.chart.with(|part| match part {
                    Part::Ready(chart) if !chart.times.is_empty() => {
                        draw_intraday(chart, width.get(), decimals_of(state))
                    }
                    _ => Painter::new(),
                })
            })
            .test_id("intraday-chart")
            .role(AccessibilityRole::Image)
            .label("分时价格和分钟成交量")
            .w_full()
            .h(px(HEIGHT))
            .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0)),
        )
}

fn draw_intraday(chart: &Chart, width: f32, decimals: usize) -> Painter {
    let mut painter = Painter::new().font(AXIS_FONT);
    let right = width - 58.0;
    if right < 60.0 {
        return painter;
    }
    let last = chart.dates.len() - 1;
    let start = chart
        .dates
        .partition_point(|date| *date < chart.dates[last]);
    let prices = &chart.close[start..];
    let high = prices.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let low = prices.iter().copied().fold(f64::INFINITY, f64::min);
    let middle = (high + low) / 2.0;
    let half = ((high - low) / 2.0).max(10f64.powi(-(decimals as i32)));
    let volume_max = chart.volume[start..]
        .iter()
        .copied()
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let bottom = HEIGHT - DATE_BAND;
    let price_height = bottom - VOLUME_HEIGHT - GAP - 12.0;
    let top = |price: f64| 6.0 + ((middle + half - price) / (2.0 * half)) as f32 * price_height;
    for price in [middle + half, middle, middle - half] {
        painter = painter
            .stroke_color(LINE)
            .begin_path()
            .move_to(0.0, top(price))
            .line_to(right, top(price))
            .stroke()
            .fill_color(MUTED)
            .text_align(CanvasTextAlign::Right)
            .text_baseline(CanvasTextBaseline::Middle)
            .fill_text(&format_number(price, decimals), width - 1.0, top(price));
    }
    painter = painter
        .text_align(CanvasTextAlign::Left)
        .fill_text("09:30", 0.0, HEIGHT - 6.0)
        .text_align(CanvasTextAlign::Center)
        .fill_text("11:30 / 13:00", right / 2.0, HEIGHT - 6.0)
        .text_align(CanvasTextAlign::Right)
        .fill_text("15:00", right, HEIGHT - 6.0);
    let mut previous = None;
    for index in start..=last {
        let time = chart.times[index];
        let minute = time.hour() * 60 + time.minute();
        let slot = match minute {
            570..=690 => minute - 570,
            780..=900 => minute - 780 + 120,
            _ => continue,
        };
        let left = right * slot as f32 / 240.0;
        let price = chart.close[index];
        let height = VOLUME_HEIGHT * chart.volume[index] as f32 / volume_max;
        painter = painter
            .fill_color(trend(price - chart.open[index]))
            .fill_rect(left, bottom - height, 1.0, height);
        if let Some((prior, prior_left, prior_top)) = previous
            && slot == prior + 1
        {
            painter = painter
                .stroke_color(MINT)
                .line_width(1.5)
                .begin_path()
                .move_to(prior_left, prior_top)
                .line_to(left, top(price))
                .stroke();
        } else {
            painter = painter
                .fill_color(MINT)
                .fill_rect(left, top(price), 2.0, 2.0);
        }
        previous = Some((slot, left, top(price)));
    }
    painter
}

fn canvas_view(state: State) -> impl IntoElement {
    let area = signal((0.0_f32, 0.0_f32));
    canvas(move || {
        let (width, height) = area.get();
        state.chart.with(|part| match part {
            Part::Ready(chart) => draw(
                chart,
                decimals_of(state),
                state.range.get(),
                state.hover.get(),
                width,
                height,
            ),
            _ => Painter::new(),
        })
    })
    .test_id("chart")
    .role(AccessibilityRole::Image)
    .label("K线图")
    .w_full()
    .h(px(HEIGHT))
    .on_layout(move |frame: &Bounds<Points>| area.set((frame.size.width.0, frame.size.height.0)))
    .on_mouse_move(move |event: &MouseEvent| hover_at(state, area, event.position.x.0))
    .on_mouse_leave(move |_: &MouseEvent| state.hover.set(None))
    .on_touch(move |event: &TouchEvent| match event.phase {
        TouchPhase::Start | TouchPhase::Move => {
            if let Some(point) = event.points.iter().find(|point| point.changed) {
                hover_at(state, area, point.location.x.0);
            }
        }
        TouchPhase::End | TouchPhase::Cancel => state.hover.set(None),
    })
}

/// The decimals of the open detail's prices.
fn decimals_of(state: State) -> usize {
    state.detail.with(|detail| {
        detail
            .as_ref()
            .map_or(2, |item| symbol_decimals(&item.symbol))
    })
}

fn hover_at(state: State, area: Signal<(f32, f32)>, x: f32) {
    let width = area.get_untracked().0;
    let index = state.chart.with_untracked(|part| match part {
        Part::Ready(chart) => bar_at(
            chart,
            decimals_of(state),
            state.range.get_untracked(),
            width,
            x,
        ),
        _ => None,
    });
    state.hover.set(index);
}

#[derive(Clone, PartialEq)]
struct Cell {
    label: &'static str,
    value: String,
    color: Option<Rgba>,
}

fn visible_start(chart: &Chart, range: usize) -> usize {
    if chart.times.is_empty() {
        return range_start(&chart.dates, range);
    }
    [60, 120, 240]
        .get(range)
        .map_or(0, |count| chart.close.len().saturating_sub(*count))
}

fn timestamp(chart: &Chart, index: usize) -> String {
    let date = chart.dates[index];
    match chart.times.get(index) {
        Some(time) => date.and_time(*time).format("%m-%d %H:%M").to_string(),
        None => date.to_string(),
    }
}

fn selected(chart: &Chart, range: usize, hover: Option<usize>) -> Option<usize> {
    let count = chart.close.len();
    if count == 0 || chart.dates.len() != count {
        return None;
    }
    let start = visible_start(chart, range);
    match hover {
        Some(index) if index >= start && index < count => Some(index),
        _ => (count > start).then_some(count - 1),
    }
}

fn readout_cells(state: State) -> Vec<Cell> {
    state.chart.with(|part| {
        let Part::Ready(chart) = part else {
            return Vec::new();
        };
        readout(
            chart,
            decimals_of(state),
            state.range.get(),
            state.hover.get(),
        )
    })
}

fn readout(chart: &Chart, decimals: usize, range: usize, hover: Option<usize>) -> Vec<Cell> {
    let Some(index) = selected(chart, range, hover) else {
        return Vec::new();
    };
    let previous = if index > 0 {
        chart.close[index - 1]
    } else {
        chart.open[index]
    };
    let percent = if previous > 0.0 {
        (chart.close[index] / previous - 1.0) * 100.0
    } else {
        0.0
    };
    let color = trend(percent);
    vec![
        Cell {
            label: if chart.times.is_empty() {
                "日期"
            } else {
                "北京时间"
            },
            value: timestamp(chart, index),
            color: None,
        },
        Cell {
            label: "开",
            value: format_number(chart.open[index], decimals),
            color: None,
        },
        Cell {
            label: "高",
            value: format_number(chart.high[index], decimals),
            color: None,
        },
        Cell {
            label: "低",
            value: format_number(chart.low[index], decimals),
            color: None,
        },
        Cell {
            label: "收",
            value: format_number(chart.close[index], decimals),
            color: Some(color),
        },
        Cell {
            label: "涨跌",
            value: format_percent(percent),
            color: Some(color),
        },
        Cell {
            label: "成交量",
            value: format_amount(chart.volume[index] as f64),
            color: None,
        },
    ]
}

/// The average close of the last `period` bars ending at each bar; `None`
/// until there are `period` bars. Over the whole series, so a cut range
/// still has it from its first bar.
fn moving_average(closes: &[f64], period: usize) -> Vec<Option<f64>> {
    if period == 0 {
        return vec![None; closes.len()];
    }
    closes
        .iter()
        .enumerate()
        .map(|(i, _)| {
            if i + 1 < period {
                None
            } else {
                let sum: f64 = closes[i + 1 - period..=i].iter().sum();
                Some(sum / period as f64)
            }
        })
        .collect()
}

fn averages(chart: &Chart) -> [Vec<Option<f64>>; 3] {
    [
        moving_average(&chart.close, MA_PERIODS[0]),
        moving_average(&chart.close, MA_PERIODS[1]),
        moving_average(&chart.close, MA_PERIODS[2]),
    ]
}

/// The first bar shown for `range`, an index into the dates.
fn range_start(dates: &[NaiveDate], range: usize) -> usize {
    let Some(&last) = dates.last() else {
        return 0;
    };
    let months = match range {
        0 => 3,
        1 => 6,
        2 => 12,
        _ => return 0,
    };
    let Some(cutoff) = last.checked_sub_months(Months::new(months)) else {
        return 0;
    };
    dates.partition_point(|&date| date < cutoff)
}

/// Where the price band, bars and their labels lie in a canvas of `width`.
struct Frame {
    /// Index of the first bar shown, in the whole series.
    start: usize,
    count: usize,
    low: f64,
    high: f64,
    plot_right: f32,
    step: f32,
}

fn frame(
    chart: &Chart,
    averages: &[Vec<Option<f64>>; 3],
    decimals: usize,
    range: usize,
    width: f32,
) -> Option<Frame> {
    let total = chart.close.len();
    if width <= 0.0
        || total == 0
        || chart.dates.len() != total
        || chart.open.len() != total
        || chart.high.len() != total
        || chart.low.len() != total
        || chart.volume.len() != total
    {
        return None;
    }
    let start = visible_start(chart, range);
    let count = total - start;
    if count == 0 {
        return None;
    }
    let mut low = f64::MAX;
    let mut high = f64::MIN;
    for i in start..total {
        low = low.min(chart.low[i]);
        high = high.max(chart.high[i]);
    }
    for series in averages {
        for value in series[start..].iter().flatten() {
            low = low.min(*value);
            high = high.max(*value);
        }
    }
    if !low.is_finite() || !high.is_finite() {
        return None;
    }
    let mut pad = (high - low) * 0.04;
    if pad <= 0.0 {
        pad = (high.abs() * 0.01).max(0.005);
    }
    let (low, high) = (low - pad, high + pad);
    let ticks = [high, (high + low) / 2.0, low];
    let widest = ticks
        .iter()
        .map(|value| format_number(*value, decimals).len())
        .max()
        .unwrap_or(5);
    let gutter = (widest as f32 * 6.6 + 8.0).max(34.0);
    let plot_right = (width - gutter).max(24.0);
    Some(Frame {
        start,
        count,
        low,
        high,
        plot_right,
        step: plot_right / count as f32,
    })
}

/// The bar of the whole series under `x` in a canvas of `width`.
fn bar_at(chart: &Chart, decimals: usize, range: usize, width: f32, x: f32) -> Option<usize> {
    let averages = averages(chart);
    let frame = frame(chart, &averages, decimals, range, width)?;
    if !(0.0..=frame.plot_right).contains(&x) {
        return None;
    }
    let offset = ((x / frame.step).floor() as isize).clamp(0, frame.count as isize - 1);
    Some(frame.start + offset as usize)
}

/// Records the drawing: price grid, candles or a close line, moving
/// averages, volume bars, the touched day's crosshair and the labels.
fn draw(
    chart: &Chart,
    decimals: usize,
    range: usize,
    hover: Option<usize>,
    width: f32,
    height: f32,
) -> Painter {
    let mut painter = Painter::new();
    let averages = averages(chart);
    let Some(frame) = frame(chart, &averages, decimals, range, width) else {
        return painter;
    };
    let price_bottom = height - DATE_BAND - VOLUME_HEIGHT - GAP;
    let price_height = price_bottom - PRICE_TOP;
    if price_height < 16.0 {
        return painter;
    }
    let volume_bottom = height - DATE_BAND;
    let y = |value: f64| -> f32 {
        PRICE_TOP + ((frame.high - value) / (frame.high - frame.low)) as f32 * price_height
    };
    let x = |offset: usize| -> f32 { frame.step * (offset as f32 + 0.5) };

    // Price grid and its labels on the right.
    let ticks = [frame.high, (frame.high + frame.low) / 2.0, frame.low];
    painter = painter
        .font(AXIS_FONT)
        .line_width(1.0)
        .line_dash(&[])
        .text_align(CanvasTextAlign::Right)
        .text_baseline(CanvasTextBaseline::Middle);
    for tick in ticks {
        let ty = y(tick);
        painter = painter
            .stroke_color(LINE)
            .begin_path()
            .move_to(0.0, ty)
            .line_to(frame.plot_right, ty)
            .stroke()
            .fill_color(MUTED)
            .fill_text(&format_number(tick, decimals), width - 1.0, ty);
    }

    // Volume bars; a candle thinner than about two points would smear into
    // a blot, so dense ranges draw the closes as a line instead.
    let body_width = frame.step * 0.68;
    let candles = body_width >= 2.0;
    let volume_width = if candles {
        body_width
    } else {
        (frame.step * 0.6).max(1.0)
    };
    let max_volume = chart.volume[frame.start..]
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .max(1) as f32;
    for offset in 0..frame.count {
        let i = frame.start + offset;
        let color = if chart.close[i] >= chart.open[i] {
            RISE
        } else {
            FALL
        };
        let tall = ((chart.volume[i].max(0) as f32 / max_volume) * VOLUME_HEIGHT).max(1.0);
        painter = painter.fill_color(color.opacity(0.55)).fill_rect(
            x(offset) - volume_width / 2.0,
            volume_bottom - tall,
            volume_width,
            tall,
        );
    }

    if candles {
        for offset in 0..frame.count {
            let i = frame.start + offset;
            let (open, close) = (chart.open[i], chart.close[i]);
            let color = if close >= open { RISE } else { FALL };
            let (high_y, low_y) = (y(chart.high[i]), y(chart.low[i]));
            let (open_y, close_y) = (y(open), y(close));
            painter = painter.fill_color(color).fill_rect(
                x(offset) - 0.5,
                high_y,
                1.0,
                (low_y - high_y).max(1.0),
            );
            painter = painter.fill_rect(
                x(offset) - body_width / 2.0,
                open_y.min(close_y),
                body_width,
                (open_y - close_y).abs().max(1.0),
            );
        }
    } else {
        painter = painter
            .stroke_color(INK)
            .line_width(1.5)
            .line_join(LineJoin::Round)
            .line_cap(LineCap::Round)
            .begin_path();
        for offset in 0..frame.count {
            let point = (x(offset), y(chart.close[frame.start + offset]));
            painter = if offset == 0 {
                painter.move_to(point.0, point.1)
            } else {
                painter.line_to(point.0, point.1)
            };
        }
        painter = painter.stroke();
    }

    painter = painter
        .line_width(1.2)
        .line_join(LineJoin::Round)
        .line_cap(LineCap::Round);
    for (series, color) in averages.iter().zip(MA_COLORS) {
        painter = painter.stroke_color(color).begin_path();
        let mut started = false;
        for offset in 0..frame.count {
            let Some(value) = series[frame.start + offset] else {
                continue;
            };
            let (px, py) = (x(offset), y(value));
            painter = if started {
                painter.line_to(px, py)
            } else {
                started = true;
                painter.move_to(px, py)
            };
        }
        if started {
            painter = painter.stroke();
        }
    }

    if let Some(index) = hover
        && index >= frame.start
        && index < frame.start + frame.count
    {
        let hx = x(index - frame.start);
        let color = if chart.close[index] >= chart.open[index] {
            RISE
        } else {
            FALL
        };
        painter = painter
            .stroke_color(MUTED.opacity(0.7))
            .line_width(1.0)
            .line_dash(&[px(3.0), px(3.0)])
            .begin_path()
            .move_to(hx, PRICE_TOP)
            .line_to(hx, volume_bottom)
            .stroke()
            .line_dash(&[])
            .fill_color(color)
            .begin_path()
            .arc(hx, y(chart.close[index]), 3.0, 0.0, std::f32::consts::TAU)
            .fill();
    }

    painter = painter
        .font(AXIS_FONT)
        .fill_color(MUTED)
        .text_baseline(CanvasTextBaseline::Bottom)
        .text_align(CanvasTextAlign::Left)
        .fill_text(&timestamp(chart, frame.start), 0.0, height - 1.0);
    if frame.count > 1 {
        painter = painter.text_align(CanvasTextAlign::Right).fill_text(
            &timestamp(chart, chart.dates.len() - 1),
            frame.plot_right,
            height - 1.0,
        );
    }
    painter
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    #[test]
    fn moving_averages_start_once_the_period_is_full() {
        let closes = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let ma3 = moving_average(&closes, 3);
        assert_eq!(
            ma3,
            vec![None, None, Some(2.0), Some(3.0), Some(4.0), Some(5.0)]
        );
        assert_eq!(moving_average(&[1.0, 2.0], 5), vec![None, None]);
        assert_eq!(moving_average(&[], 5), Vec::<Option<f64>>::new());
    }

    #[test]
    fn averages_cover_the_whole_series_before_a_range_is_cut() {
        // 60 bars over half a year: the 3-month range starts well inside the
        // series, where MA20 already has values from the bars before it.
        let closes: Vec<f64> = (0..60).map(|i| i as f64 + 1.0).collect();
        let ma20 = moving_average(&closes, 20);
        assert_eq!(ma20[18], None);
        assert_eq!(ma20[19], Some(10.5));
        let dates: Vec<NaiveDate> = (0..60)
            .map(|i| date("2026-01-01") + chrono::Duration::days(i * 3))
            .collect();
        let start = range_start(&dates, 0);
        assert!(start >= 20, "start {start}");
        assert!(ma20[start].is_some());
        assert!(ma20[start - 1].is_some());
    }

    #[test]
    fn ranges_cut_by_calendar_months() {
        let dates: Vec<NaiveDate> = [
            "2025-09-01",
            "2025-10-01",
            "2025-12-15",
            "2026-01-05",
            "2026-02-01",
            "2026-03-25",
            "2026-03-28",
        ]
        .iter()
        .map(|text| date(text))
        .collect();
        assert_eq!(range_start(&dates, 0), 3);
        assert_eq!(range_start(&dates, 1), 1);
        assert_eq!(range_start(&dates, 2), 0);
        assert_eq!(range_start(&dates, 3), 0);
    }

    fn sample() -> Chart {
        let count = 40;
        let mut chart = Chart {
            stale: false,
            dates: Vec::new(),
            times: Vec::new(),
            open: Vec::new(),
            high: Vec::new(),
            low: Vec::new(),
            close: Vec::new(),
            volume: Vec::new(),
        };
        for i in 0..count {
            let base = 4.0 + i as f64 * 0.01;
            chart
                .dates
                .push(date("2026-01-01") + chrono::Duration::days(i));
            chart.open.push(base);
            chart.high.push(base + 0.05);
            chart.low.push(base - 0.05);
            chart
                .close
                .push(base + if i % 2 == 0 { 0.02 } else { -0.02 });
            chart.volume.push(1_000_000 + i as i64 * 1000);
        }
        chart
    }

    #[test]
    fn readout_shows_the_touched_day_or_the_last_one() {
        let chart = sample();
        let last = readout(&chart, 3, 3, None);
        assert_eq!(last.len(), 7);
        assert_eq!(last[0].value, "2026-02-09");
        assert_eq!(last[4].value, "4.370");
        assert_eq!(last[5].color, Some(FALL));
        assert_eq!(last[6].label, "成交量");
        let touched = readout(&chart, 3, 3, Some(0));
        assert_eq!(touched[0].value, "2026-01-01");
        assert_eq!(touched[1].value, "4.000");
        assert_eq!(touched[4].value, "4.020");
    }

    #[test]
    fn touching_finds_the_bar_under_the_pointer() {
        let chart = sample();
        // 40 bars all shown; 200 points wide, 44 for labels: 156 / 40 = 3.9 a bar.
        let frame = frame(&chart, &averages(&chart), 3, 3, 244.0).unwrap();
        assert_eq!(frame.count, 40);
        let first = bar_at(&chart, 3, 3, 244.0, 0.1);
        assert_eq!(first, Some(0));
        let last = bar_at(&chart, 3, 3, 244.0, frame.plot_right - 0.1);
        assert_eq!(last, Some(39));
        assert_eq!(bar_at(&chart, 3, 3, 244.0, 244.0), None);
    }
}
