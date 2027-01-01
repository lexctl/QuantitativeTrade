use super::*;
use crate::theme::{self, BLUE, CARD};
use crate::sorting::Sort;
use nsh_core::color::{Rgba, rgb};
use std::collections::HashMap;

const LILAC: Rgba = rgb(0x7051b5);
const COLORS: [Rgba; 5] = [RISE, FALL, BLUE, LILAC, AMBER];
const TABS: [&str; 6] = [
    "封板雷达",
    "连板梯队",
    "题材排行",
    "我的自选",
    "弱转强",
    "全市场监控",
];

fn header(session: Session, state: State, radar: Radar) -> impl IntoElement {
    let actions = view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(when(
            move || radar.tab.get() != 5,
            move || {
                text(move || {
                    let mode = if radar.selected.get().is_some() {
                        "历史回放"
                    } else {
                        "最近采集"
                    };
                    radar.data.with(|report| match &report.frame {
                        Some(frame) => format!("{mode}  {}", frame.date.format("%Y.%m.%d")),
                        None => mode.to_owned(),
                    })
                })
                .text_size(px(12.))
                .text_color(theme::HEADER_TEXT)
            },
        ))
        .child(theme::header_button(
            "返回市场",
            state.idle,
            move || session.tab.set(Tab::Market),
        ));
    view()
        .child(theme::header("市场监控", actions))
        .child(theme::tabs(&TABS, radar.tab, move |index| {
            radar.tab.set(index);
            radar.topic.set(String::new());
        }))
}

fn filters(radar: Radar, width: Signal<f32>) -> impl IntoElement {
    let mut boards = view()
        .flex_row()
        .gap_1()
        .p_1()
        .rounded(px(8.0))
        .bg(CARD)
        .border_1()
        .border_color(LINE);
    for (index, label) in BOARDS.iter().copied().enumerate() {
        boards = boards.child(
            button()
                .px_3()
                .h(px(28.0))
                .rounded(px(5.0))
                .justify_center()
                .bg(move || {
                    paint(if index == radar.board.get() {
                        NAVY
                    } else {
                        CARD
                    })
                })
                .on_press(move || radar.board.set(index))
                .child(text(label).text_size(px(13.0)).text_color(move || {
                    paint(if index == radar.board.get() {
                        CARD
                    } else {
                        MUTED
                    })
                })),
        );
    }
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(boards)
        .child(when(
            move || width.get() >= 1000.0,
            move || {
                button()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .h(px(38.0))
                    .rounded(px(7.0))
                    .bg(CARD)
                    .border_1()
                    .border_color(LINE)
                    .on_press(move || {
                        if radar.topic.get_untracked().is_empty() {
                            radar.tab.set(2)
                        } else {
                            radar.topic.set(String::new())
                        }
                    })
                    .child(
                        text(move || {
                            if radar.topic.get().is_empty() {
                                "全部题材  ▾".to_string()
                            } else {
                                format!("{}  ×", radar.topic.get())
                            }
                        })
                        .text_size(px(13.0))
                        .text_color(INK),
                    )
            },
        ))
        .child(
            button()
                .flex_row()
                .items_center()
                .gap_1()
                .h(px(36.0))
                .on_press(move || radar.include_st.set(!radar.include_st.get_untracked()))
                .child(
                    view()
                        .w(px(15.0))
                        .h(px(15.0))
                        .rounded(px(3.0))
                        .justify_center()
                        .items_center()
                        .bg(move || paint(if radar.include_st.get() { LINE } else { NAVY }))
                        .child(
                            text(move || if radar.include_st.get() { "" } else { "✓" })
                                .text_color(CARD)
                                .text_size(px(12.0)),
                        ),
                )
                .child(text("剔除 ST").text_size(px(13.0)).text_color(INK)),
        )
        .child(view().flex_1())
        .child(
            view()
                .w(px(206.0))
                .h(px(38.0))
                .px_2()
                .gap_1()
                .flex_row()
                .items_center()
                .bg(CARD)
                .rounded(px(7.0))
                .border_1()
                .border_color(LINE)
                .child(icon::icon(icon::SEARCH, 16.0, paint(MUTED)))
                .child(
                    input()
                        .test_id("radar-search")
                        .flex_1()
                        .placeholder("股票名称、代码或题材")
                        .value(move || radar.query.get())
                        .on_change(move |value: &str| radar.query.set(value.to_owned())),
                ),
        )
        .child(action("重置", move || {
            radar.board.set(0);
            radar.query.set(String::new());
            radar.topic.set(String::new());
            radar.include_st.set(false);
        }))
}

fn line(values: &[f64], width: f32, height: f32, color: Rgba) -> Painter {
    if values.len() < 2 {
        return Painter::new();
    }
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let step = width / (values.len() - 1) as f32;
    let top = |value: f64| 2.0 + (height - 4.0) * ((high - value) / (high - low).max(0.001)) as f32;
    let path = |mut painter: Painter| {
        painter = painter.begin_path().move_to(0.0, top(values[0]));
        for (index, value) in values.iter().enumerate().skip(1) {
            painter = painter.line_to(step * index as f32, top(*value));
        }
        painter
    };
    let fill = path(Painter::new())
        .line_to(width, height)
        .line_to(0.0, height)
        .close_path()
        .fill_color(Rgba { a: 0.12, ..color })
        .fill();
    path(fill).stroke_color(color).line_width(1.5).stroke()
}

fn overview(state: State, radar: Radar, width: Signal<f32>) -> impl IntoElement {
    let rows = computed(move || radar.rows(state));
    let stats = computed(move || rows.with(|stocks| Stats::count(stocks)));
    let mut panel = view().flex_row().gap_2();
    for (index, label) in ["涨停家数", "炸板家数", "封板率", "连板家数", "最高连板"]
        .into_iter()
        .enumerate()
    {
        let color = COLORS[index];
        let number = move || {
            let current = stats.get();
            match index {
                0 => current.sealed.to_string(),
                1 => current.open.to_string(),
                2 => current.rate().trim_end_matches('%').to_owned(),
                3 => current.multiple.to_string(),
                _ => current.height.to_string(),
            }
        };
        panel = panel.child(
            view()
                .flex_1()
                .p_3()
                .bg(CARD)
                .rounded(px(9.))
                .border_1()
                .border_color(LINE)
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    view().gap_1().child(muted(label)).child(
                        view()
                            .flex_row()
                            .items_end()
                            .gap_1()
                            .child(
                                text(number)
                                    .text_size(px(21.0))
                                    .text_color(color)
                                    .font_weight(FontWeight::BOLD),
                            )
                            .child(view().pb_1().child(muted(match index {
                                2 => "%",
                                4 => "板",
                                _ => "家",
                            }))),
                    ),
                )
                .child(when(
                    move || width.get() >= 1080.0,
                    move || {
                        let chart_width = if index == 2 { 54.0 } else { 84.0 };
                        canvas(move || {
                            if index == 2 {
                                let current = stats.get();
                                let ratio = current.sealed as f32
                                    / (current.sealed + current.open).max(1) as f32;
                                let start = -std::f32::consts::FRAC_PI_2;
                                let mut painter = Painter::new().line_width(6.0);
                                for (tint, fraction) in [(LINE, 1.0), (BLUE, ratio)] {
                                    painter = painter
                                        .stroke_color(tint)
                                        .begin_path()
                                        .arc(
                                            27.0,
                                            26.0,
                                            21.0,
                                            start,
                                            start + std::f32::consts::TAU * fraction,
                                        )
                                        .stroke();
                                }
                                return painter;
                            }
                            let mut bins = [0.0f64; 20];
                            rows.with(|stocks| {
                                for stock in stocks {
                                    if (index == 1) == stock.sealed()
                                        || (index == 3 && stock.height < 2)
                                    {
                                        continue;
                                    }
                                    let minutes = stock.first.hour() * 60 + stock.first.minute();
                                    let elapsed = minutes.saturating_sub(if minutes >= 780 {
                                        660
                                    } else {
                                        570
                                    });
                                    let bucket = (elapsed as usize / 12).min(bins.len() - 1);
                                    if index == 4 {
                                        bins[bucket] = bins[bucket].max(stock.height as f64);
                                    } else {
                                        bins[bucket] += 1.0;
                                    }
                                }
                            });
                            if index < 2 {
                                for pos in 1..bins.len() {
                                    bins[pos] += bins[pos - 1];
                                }
                                return line(&bins, chart_width, 44.0, color);
                            }
                            let peak = bins.iter().copied().fold(1.0, f64::max);
                            let mut painter = Painter::new();
                            for (pos, value) in bins.into_iter().enumerate() {
                                let height = (value / peak) as f32 * 38.0;
                                let left = pos as f32 * 4.2;
                                painter = painter
                                    .fill_color(LINE)
                                    .fill_rect(left, 7.0, 2.9, 38.0)
                                    .fill_color(color)
                                    .fill_rect(left, 45.0 - height, 2.9, height);
                            }
                            painter
                        })
                        .w(px(chart_width))
                        .h(px(52.0))
                    },
                )),
        );
    }
    panel
}

type Curves = Signal<HashMap<(NaiveDate, String), Vec<(NaiveTime, f64)>>>;
fn load_curves(
    session: Session,
    radar: Radar,
    items: Memo<Vec<Stock>>,
    curves: Curves,
) {
    spawn(async move {
        loop {
            timer(Duration::from_millis(650)).await;
            let Some(date) = radar
                .data
                .with_untracked(|report| report.frame.as_ref().map(|frame| frame.date))
            else {
                continue;
            };
            let candidate = items.get_untracked().into_iter()
                .find(|stock| {
                    stock.history.len() < 2
                        && !stock.symbol.starts_with("bj")
                        && !curves
                            .with_untracked(|map| map.contains_key(&(date, stock.symbol.clone())))
                });
            let Some(stock) = candidate else {
                timer(Duration::from_secs(4)).await;
                continue;
            };
            let mut points = Vec::new();
            if let Ok(chart) = session
                .server
                .get()
                .chart(&stock.symbol, false, Some(5))
                .await
            {
                for ((day, time), price) in
                    chart.dates.into_iter().zip(chart.times).zip(chart.close)
                {
                    if day == date {
                        points.push((time, price));
                    }
                }
            }
            curves.update(|map| {
                map.insert((date, stock.symbol), points);
            });
        }
    });
}
fn spark(item: ReadSignal<Stock>, radar: Radar, curves: Curves) -> impl IntoElement {
    canvas(move || {
        item.with(|stock| {
            radar.data.with(|report| {
                let Some(frame) = report.frame.as_ref() else {
                    return Painter::new();
                };
                let values: Vec<f64> = if stock.history.len() > 1 {
                    stock.history.iter().map(|sample| sample.change).collect()
                } else {
                    curves.with(|map| {
                        map.get(&(frame.date, stock.symbol.clone()))
                            .into_iter()
                            .flatten()
                            .filter(|(time, _)| *time <= frame.time)
                            .map(|(_, price)| *price)
                            .collect()
                    })
                };
                if values.len() < 2 {
                    return Painter::new()
                        .fill_color(MUTED)
                        .fill_rect(26.0, 13.0, 10.0, 1.0);
                }
                let start =
                    values
                        .len()
                        .saturating_sub(if stock.history.len() > 1 { 110 } else { 12 });
                line(
                    &values[start..],
                    66.0,
                    27.0,
                    if stock.sealed() { RISE } else { FALL },
                )
            })
        })
    })
    .w(px(66.0))
    .h(px(27.0))
}

fn stock_sector(stock: &Stock) -> &str {
    stock.topics.iter().find(|name| {
        !name.contains("板块") && !name.contains("融资")
            && !name.contains("股通") && name.chars().count() <= 6
    }).map_or(&stock.industry, String::as_str)
}

#[derive(Clone, Copy)]
struct Table {
    sealed: bool,
    width: Signal<f32>,
    sort: Sort,
    curves: Curves,
}
impl Table {
    fn wide(self) -> bool {
        self.width.get() >= 590.0
    }
    fn extra(self) -> bool {
        self.width.get() >= 708.0
    }
    fn sector(self) -> bool {
        self.width.get() >= 472.0 || !self.sealed
    }
    fn column(self, index: usize, content: impl IntoElement) -> impl IntoElement {
        view()
            .style_with(move |style| {
                let size = match index {
                    0 => {
                        if self.wide() {
                            135.0
                        } else {
                            108.0
                        }
                    }
                    1 => {
                        if self.wide() {
                            85.0
                        } else {
                            65.0
                        }
                    }
                    2 => {
                        if self.wide() {
                            63.0
                        } else {
                            44.0
                        }
                    }
                    3 => {
                        if self.wide() {
                            72.0
                        } else {
                            52.0
                        }
                    }
                    4 => 85.0,
                    5 => 70.0,
                    6 => {
                        if self.wide() {
                            80.0
                        } else {
                            62.0
                        }
                    }
                    _ => return style.flex_1().items_end(),
                };
                if self.extra() && index < 5 {
                    style.w(px(size + (self.width.get() - 710.0) * 0.14))
                } else {
                    style.w(px(size))
                }
            })
            .justify_center()
            .child(content)
    }
    fn headings(self) -> impl IntoElement {
        let label = move |index, name| self.sort.heading(index, name, !matches!(index, 0 | 7));
        view()
            .on_layout(move |area: &Bounds<Points>| self.width.set(area.size.width.0))
            .flex_row()
            .px_3()
            .h(px(36.0))
            .items_center()
            .bg(rgb(0xf8fafd))
            .child(self.column(0, label(0, "股票名称")))
            .child(self.column(
                1,
                label(1, if self.sealed {
                    "末封时间"
                } else {
                    "首触时间"
                }),
            ))
            .child(when(
                move || self.sealed,
                move || self.column(2, label(2, "连板")),
            ))
            .child(self.column(3, label(3, "开板次数")))
            .child(when(
                move || self.wide(),
                move || self.column(4, label(4, "分时走势")),
            ))
            .child(when(
                move || self.extra() && self.sealed,
                move || self.column(5, label(5, "质量分")),
            ))
            .child(self.column(6, label(6, "涨跌幅")))
            .child(when(
                move || self.sector(),
                move || self.column(7, label(7, "题材 / 行业")),
            ))
    }
    fn row(
        self,
        session: Session,
        state: State,
        radar: Radar,
        item: ReadSignal<Stock>,
    ) -> impl IntoElement {
        let expanded = signal(false);
        let press = stock_press(session, state, item, expanded);
        let sector = move || item.with(|stock| stock_sector(stock).to_owned());
        view()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .px_3()
                    .h(px(56.0))
                    .border_t_1()
                    .border_color(LINE)
                    .bg(move || paint(if expanded.get() { RAISED } else { CARD }))
                    .child(
                        self.column(
                            0,
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(favorite(session, state, item))
                                .child(
                                    view()
                                        .role(AccessibilityRole::Button)
                                        .test_id(&format!(
                                            "radar-stock-{}",
                                            item.with_untracked(|stock| stock.symbol.clone())
                                        ))
                                        .flex_1()
                                        .justify_center()
                                        .h(px(54.0))
                                        .on_press(press)
                                        .child(
                                            text(move || item.with(|stock| stock.name.clone()))
                                                .text_color(INK)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_size(px(14.0))
                                                .truncate(),
                                        )
                                        .child(
                                            text(move || {
                                                item.with(|stock| stock.symbol[2..].to_string())
                                            })
                                            .text_size(px(12.0))
                                            .text_color(MUTED),
                                        ),
                                ),
                        ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .h(px(54.0))
                            .on_press(press)
                            .child(
                                self.column(
                                    1,
                                    text(move || {
                                        item.with(|stock| {
                                            if stock.sealed() {
                                                stock
                                                    .last
                                                    .map(|time| time.to_string())
                                                    .unwrap_or_else(|| "待确认".into())
                                            } else {
                                                stock.first.to_string()
                                            }
                                        })
                                    })
                                    .text_size(px(13.0))
                                    .text_color(INK),
                                ),
                            )
                            .child(when(
                                move || self.sealed,
                                move || {
                                    self.column(
                                        2,
                                        view().items_start().child(
                                            view()
                                                .px_1()
                                                .py_1()
                                                .rounded(px(4.0))
                                                .bg(move || {
                                                    paint(if item.with(|stock| stock.height > 1) {
                                                        rgb(0xffebed)
                                                    } else {
                                                        CARD
                                                    })
                                                })
                                                .child(
                                                    text(move || {
                                                        item.with(|stock| {
                                                            if stock.height == 0 {
                                                                "待确认".into()
                                                            } else if stock.height == 1 {
                                                                "首板".into()
                                                            } else {
                                                                format!("{}连板", stock.height)
                                                            }
                                                        })
                                                    })
                                                    .text_size(px(12.0))
                                                    .text_color(move || {
                                                        paint(
                                                            if item.with(|stock| stock.height > 1) {
                                                                RISE
                                                            } else {
                                                                MUTED
                                                            },
                                                        )
                                                    }),
                                                ),
                                        ),
                                    )
                                },
                            ))
                            .child(
                                self.column(
                                    3,
                                    text(move || item.with(|stock| format!("{} 次", stock.opens)))
                                        .text_size(px(13.0))
                                        .text_color(move || {
                                            paint(if item.with(|stock| stock.opens > 0) {
                                                INK
                                            } else {
                                                MUTED
                                            })
                                        }),
                                ),
                            )
                            .child(when(
                                move || self.wide(),
                                move || self.column(4, spark(item, radar, self.curves)),
                            ))
                            .child(when(
                                move || self.extra() && self.sealed,
                                move || {
                                    self.column(
                                        5,
                                        text(move || {
                                            item.with(|stock| {
                                                stock
                                                    .quality()
                                                    .map(|score| score.to_string())
                                                    .unwrap_or_else(|| "—".into())
                                            })
                                        })
                                        .text_size(px(13.0))
                                        .text_color(AMBER),
                                    )
                                },
                            ))
                            .child(
                                self.column(
                                    6,
                                    text(move || {
                                        item.with(|stock| format!("{:+.2}%", stock.change))
                                    })
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(13.0))
                                    .text_color(move || {
                                        paint(trend(item.with(|stock| stock.change)))
                                    }),
                                ),
                            ),
                    )
                    .child(when(
                        move || self.sector(),
                        move || {
                            self.column(
                                7,
                                button()
                                    .h(px(50.0))
                                    .justify_center()
                                    .on_press(move || {
                                        let name = sector();
                                        if item.with(|stock| stock.topics.contains(&name)) {
                                            radar.topic.set(name);
                                        } else {
                                            radar.query.set(name);
                                        }
                                    })
                                    .child(
                                        text(sector)
                                            .truncate()
                                            .text_size(px(13.0))
                                            .text_color(MUTED),
                                    ),
                            )
                        },
                    )),
            )
            .child(when(
                move || expanded.get(),
                move || {
                    view()
                        .px_4()
                        .py_2()
                        .child(details(session, state, item, expanded))
                },
            ))
    }
}
fn table_panel(
    title: impl IntoElement,
    headings: impl IntoElement,
    rows: impl IntoElement,
    desktop: bool,
    min_width: f32,
) -> impl IntoElement {
    let panel = view()
        .bg(CARD)
        .border_1()
        .border_color(LINE)
        .rounded(px(9.0))
        .child(title);
    if desktop {
        panel
            .flex_1()
            .child(headings)
            .child(scroll().flex_1().child(rows))
    } else {
        panel.child(
            scroll().horizontal().child(
                view()
                    .min_w(px(min_width))
                    .w_full()
                    .child(headings)
                    .child(rows),
            ),
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Board {
    Sealed,
    Open,
    Ladder,
}

pub(super) fn board(
    session: Session,
    state: State,
    radar: Radar,
    board: Board,
    curves: Curves,
    desktop: bool,
) -> impl IntoElement {
    let sealed = board != Board::Open;
    let order = signal(0usize);
    let table = Table {
        sealed,
        width: signal(0.0f32),
        curves,
        sort: Sort::new(),
    };
    let color = if sealed { RISE } else { FALL };
    let items = computed(move || {
        let rows = sorted(state, radar, sealed, order.get());
        let movement = |stock: &Stock| {
            if stock.history.len() > 1 {
                let start = stock.history.len().saturating_sub(110);
                return Some(stock.history.last()?.change - stock.history[start].change);
            }
            let (date, time) = radar.data.with(|report| {
                report.frame.as_ref().map(|frame| (frame.date, frame.time))
            })?;
            curves.with(|map| {
                let points = map.get(&(date, stock.symbol.clone()))?;
                let end = points.partition_point(|point| point.0 <= time);
                if end < 2 { return None; }
                let first = points[end.saturating_sub(12)].1;
                (first > 0.0).then(|| 100.0 * (points[end - 1].1 / first - 1.0))
            })
        };
        table.sort.apply(rows, |sort, left, right| match sort.column {
            0 => sort.cmp(&left.name, &right.name),
            1 if sealed => sort.optional(left.last, right.last),
            1 => sort.cmp(&left.first, &right.first),
            2 => sort.cmp(&left.height, &right.height),
            3 => sort.cmp(&left.opens, &right.opens),
            4 => sort.optional(movement(left), movement(right)),
            5 => sort.optional(left.quality(), right.quality()),
            6 => sort.cmp(&left.change, &right.change),
            _ => sort.cmp(stock_sector(left), stock_sector(right)),
        })
    });
    load_curves(session, radar, items, curves);
    let mut title = view()
        .flex_row()
        .px_3()
        .items_center()
        .gap_2()
        .h(px(50.0))
        .child(view().h(px(16.0)).w(px(4.0)).rounded(px(2.0)).bg(color))
        .child(heading(match board {
            Board::Sealed => "涨停股",
            Board::Open => "炸板股",
            Board::Ladder => "连板梯队",
        }))
        .child(
            view()
                .px_2()
                .py_1()
                .rounded(px(5.0))
                .bg(if sealed { rgb(0xffebed) } else { SELECTED })
                .child(
                    text(move || items.with(|rows| rows.len().to_string()))
                        .text_color(color)
                        .text_size(px(13.0)),
                ),
        )
        .child(view().flex_1());
    let choices: &[(usize, &'static str)] = match board {
        Board::Sealed => &[(0, "最新封板"), (1, "连板优先"), (3, "质量分")],
        Board::Open => &[(0, "最新触板"), (2, "开板最多")],
        Board::Ladder => &[],
    };
    for &(mode, name) in choices {
        title =
            title.child(
                button()
                    .h(px(42.0))
                    .justify_center()
                    .on_press(move || {
                        table.sort.0.set(None);
                        order.set(mode);
                    })
                    .child(text(name).text_size(px(13.0)).text_color(move || {
                        paint(if table.sort.0.get().is_none() && order.get() == mode { color } else { MUTED })
                    })),
            );
    }
    let rows = view()
        .child(when(
            move || items.with(|rows| rows.is_empty()),
            || view().p_4().child(muted("当前范围暂无记录")),
        ))
        .child(each(
            move || items.get(),
            |stock: &Stock| stock.symbol.clone(),
            move |item, _| table.row(session, state, radar, item),
        ));
    table_panel(title, table.headings(), rows, desktop, 710.0)
}

fn topic_cells(
    rank: impl IntoElement,
    name: impl IntoElement,
    metrics: [impl IntoElement; 5],
) -> impl IntoElement {
    let mut cells = view()
        .flex_row()
        .items_center()
        .px_3()
        .w_full()
        .child(view().w(px(48.0)).child(rank))
        .child(view().flex_1().min_w(px(130.0)).child(name));
    for metric in metrics {
        cells = cells.child(view().flex_1().items_end().child(metric));
    }
    cells
}

pub(super) fn topics(state: State, radar: Radar, desktop: bool) -> impl IntoElement {
    let stocks = computed(move || radar.rows(state));
    let sort = Sort::new();
    let items = computed(move || {
        let ranked = stocks.with(|rows| ranking(rows)).into_iter().enumerate().collect();
        sort.apply(ranked, |order, (rank, (name, left)), (other_rank, (other_name, right))| {
            let rate = |group: &Stats| group.sealed as f64 / (group.sealed + group.open) as f64;
            match order.column {
                0 => order.cmp(rank, other_rank),
                1 => order.cmp(name, other_name),
                2 => order.cmp(&left.sealed, &right.sealed),
                3 => order.cmp(&left.open, &right.open),
                4 => order.cmp(&rate(left), &rate(right)),
                5 => order.cmp(&left.multiple, &right.multiple),
                _ => order.cmp(&left.height, &right.height),
            }
        })
    });
    let title = view()
        .flex_row()
        .items_center()
        .px_3()
        .gap_3()
        .h(px(50.0))
        .child(heading("题材排行"))
        .child(muted(move || {
            stocks.with(|rows| {
                let matched = rows.iter().filter(|stock| !stock.topics.is_empty()).count();
                format!("板块可重叠 · 已匹配 {matched} / {} 只", rows.len())
            })
        }));
    let label = move |(index, name)| sort.heading(index, name, index >= 2);
    let headings = view()
        .h(px(36.0))
        .justify_center()
        .bg(rgb(0xf8fafd))
        .child(topic_cells(
            label((0, "排名")),
            label((1, "题材名称")),
            [(2, "涨停家数"), (3, "炸板家数"), (4, "封板率"), (5, "连板家数"), (6, "最高连板")].map(label),
        ));
    let rows = view()
        .child(when(
            move || items.with(|rows| rows.is_empty()),
            || view().p_4().child(muted("当前范围暂无题材记录")),
        ))
        .child(each(
            move || items.get(),
            |(_, (name, _))| name.clone(),
            move |item, _| {
                let metric = move |value: fn(&Stats) -> String, color| {
                    text(move || item.with(|(_, (_, stats))| value(stats)))
                        .text_size(px(14.0))
                        .tabular_nums()
                        .text_color(color)
                };
                button()
                    .h(px(46.0))
                    .justify_center()
                    .border_t_1()
                    .border_color(LINE)
                    .on_press(move || {
                        radar
                            .topic
                            .set(item.with_untracked(|(_, (name, _))| name.clone()));
                        radar.tab.set(0);
                        radar.side.set(0);
                    })
                    .child(topic_cells(
                        muted(move || item.with(|(rank, _)| (rank + 1).to_string())),
                        text(move || item.with(|(_, (name, _))| name.clone()))
                            .text_color(INK)
                            .text_size(px(14.0))
                            .truncate(),
                        [
                            metric(|stats| stats.sealed.to_string(), RISE),
                            metric(|stats| stats.open.to_string(), FALL),
                            metric(Stats::rate, BLUE),
                            metric(|stats| stats.multiple.to_string(), LILAC),
                            metric(|stats| format!("{}板", stats.height), AMBER),
                        ],
                    ))
            },
        ));
    table_panel(title, headings, rows, desktop, 540.0)
}
fn footer(radar: Radar) -> impl IntoElement {
    let available = move || radar.data.with(|data| data.times.len() > 1);
    view()
        .flex_row()
        .px_4()
        .gap_3()
        .h(px(64.0))
        .items_center()
        .bg(CARD)
        .border_t_1()
        .border_color(LINE)
        .child(
            button()
                .w(px(34.0))
                .h(px(34.0))
                .rounded(px(17.0))
                .bg(move || paint(if available() { NAVY } else { LINE }))
                .items_center()
                .justify_center()
                .on_press(move || {
                    if available() {
                        toggle_playback(radar)
                    }
                })
                .child(
                    text(move || if radar.playing.get() { "Ⅱ" } else { "▶" })
                        .text_color(CARD),
                ),
        )
        .child(
            view().child(muted("回放时间")).child(
                text(move || {
                    radar.data.with(|data| {
                        data.frame
                            .as_ref()
                            .map(|frame| frame.time.to_string())
                            .unwrap_or_else(|| "—".into())
                    })
                })
                .text_color(NAVY)
                .text_size(px(18.0))
                .font_weight(FontWeight::SEMIBOLD),
            ),
        )
        .child(
            view()
                .flex_1()
                .child(when(available, move || seek_bar(radar)).otherwise(|| {
                    view()
                        .h(px(24.0))
                        .justify_center()
                        .child(view().h(px(3.0)).bg(LINE))
                }))
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .child(muted(move || {
                            radar
                                .data
                                .with(|data| format!("东方财富双榜 · {} 帧", data.times.len()))
                        }))
                        .child(muted("指标小图按首触时间统计")),
                ),
        )
        .child(when(available, move || {
            view()
                .flex_row()
                .gap_2()
                .child(action("上一帧", move || {
                    radar.playing.set(false);
                    radar.step(-1);
                }))
                .child(action("下一帧", move || {
                    radar.playing.set(false);
                    radar.step(1);
                }))
        }))
        .child(action("前日", move || radar.day(1)))
        .child(action("后日", move || radar.day(-1)))
        .child(action("最新", move || {
            radar.playing.set(false);
            radar.selected.set(None);
        }))
}

pub(super) fn page(
    session: Session,
    state: State,
    radar: Radar,
    width: Signal<f32>,
) -> impl IntoElement {
    view().flex_1().child(header(session, state, radar)).child(
        when(
            move || radar.tab.get() == 5,
            move || scan::page(session, state, radar, true),
        )
        .otherwise(move || boards(session, state, radar, width)),
    )
}

fn boards(session: Session, state: State, radar: Radar, width: Signal<f32>) -> impl IntoElement {
    let curves = signal(HashMap::new());
    view()
        .flex_1()
        .child(
            view()
                .flex_1()
                .px_4()
                .py_3()
                .gap_3()
                .child(overview(state, radar, width))
                .child(filters(radar, width))
                .child(when(
                    move || !radar.message.get().is_empty(),
                    move || muted(move || radar.message.get()),
                ))
                .child(notice(state.watch_task))
                .child(
                    when(
                        move || radar.tab.get() == 2,
                        move || topics(state, radar, true),
                    )
                    .otherwise(move || {
                        when(
                            move || radar.tab.get() == 1,
                            move || board(session, state, radar, Board::Ladder, curves, true),
                        )
                        .otherwise(move || {
                            view()
                                .flex_1()
                                .flex_row()
                                .gap_3()
                                .child(board(session, state, radar, Board::Sealed, curves, true))
                                .child(board(session, state, radar, Board::Open, curves, true))
                        })
                    }),
                ),
        )
        .child(footer(radar))
}
