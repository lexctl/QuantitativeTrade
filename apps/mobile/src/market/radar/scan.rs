use super::*;
use crate::server::encode;
use quant_core::scan::{Industry, Report, Stock};
use crate::sorting::Sort;

const FIELDS: [(&str, &str, bool); 10] = [
    ("name", "名称", false),
    ("symbol", "代码", false),
    ("price", "现价", true),
    ("change", "涨跌幅", true),
    ("gap", "距涨停", false),
    ("speed", "1分涨速", true),
    ("amount_1m", "1分成交", true),
    ("volume_ratio", "量能倍数", true),
    ("amount", "成交额", true),
    ("industry", "行业", false),
];

const MODES: &[&str] = &["全市场", "异动", "冲板", "资金", "行业", "策略", "状态"];
#[derive(Clone, Copy)]
struct Panel {
    data: Signal<Report>,
    mode: Signal<usize>,
    search: Signal<String>,
    industry: Signal<String>,
    gap: Signal<usize>,
    offset: Signal<usize>,
    sort: Sort,
    change: Signal<String>,
    amount: Signal<String>,
    error: Signal<String>,
}
impl Panel {
    fn new() -> Self {
        Self {
            data: signal(Report::default()),
            mode: signal(0),
            search: signal(String::new()),
            industry: signal(String::new()),
            gap: signal(2),
            offset: signal(0),
            sort: Sort::new(),
            change: signal(String::new()),
            amount: signal(String::new()),
            error: signal("加载行情中…".into()),
        }
    }
    fn path(self) -> Result<String, String> {
        let mode = self.mode.get_untracked();
        let mut path = format!(
            "/market/scan?mode={mode}&gap={}&offset={}&search={}&industry={}",
            self.gap.get_untracked() + 1,
            self.offset.get_untracked(),
            encode(self.search.get_untracked().trim()),
            encode(&self.industry.get_untracked())
        );
        if let Some(order) = self.sort.0.get_untracked() {
            path.push_str(&format!("&sort={}&descending={}", FIELDS[order.column].0, order.descending));
        }
        if mode == 5 {
            for (name, field, scale) in [
                ("min_change", self.change, 1.0),
                ("min_amount", self.amount, 10000.0),
            ] {
                let input = field.get_untracked();
                if !input.trim().is_empty() {
                    let number = input
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|number| number.is_finite())
                        .ok_or("请输入有效数值")?;
                    path.push_str(&format!("&{name}={}", number * scale));
                }
            }
        }
        Ok(path)
    }
    fn load(self, session: Session) {
        spawn(async move {
            let mut last = String::new();
            let mut ticks = 0;
            loop {
                match self.path() {
                    Err(error) => {
                        self.error.set(error);
                        last.clear();
                    }
                    Ok(path) if path != last || ticks >= 20 => {
                        if last != path {
                            self.data.update(|data| {
                                data.rows.clear();
                                data.industries.clear();
                                data.matches = 0;
                            });
                        }
                        let response = session.server.get().get::<Report>(&path).await;
                        if self.path().as_ref() == Ok(&path) {
                            match response {
                                Ok(data) => {
                                    self.error.set(data.status.note.clone());
                                    self.data.set(data);
                                }
                                Err(error) => self.error.set(error),
                            }
                            last = path;
                            ticks = 0;
                        }
                    }
                    _ => {}
                }
                timer(Duration::from_millis(250)).await;
                ticks += 1;
            }
        });
    }
    fn switch(self, mode: usize) {
        self.mode.set(mode);
        self.sort.0.set(None);
        self.industry.set(String::new());
        self.offset.set(0);
    }
}
fn entry(panel: Panel, field_value: Signal<String>, hint: &'static str) -> impl IntoElement {
    field(
        input()
            .placeholder(hint)
            .value(move || field_value.get())
            .on_change(move |value: &str| {
                field_value.set(value.to_string());
                panel.offset.set(0);
            }),
    )
}
fn controls(panel: Panel, wide: bool) -> impl IntoElement {
    let header = view()
        .gap_2()
        .child(
            text(move || {
                panel.data.with(|data| {
                    let status = &data.status;
                    let Some(date) = status.date else {
                        return "全市场行情 · 等待首次扫描".to_string();
                    };
                    format!(
                        "{}   ·   收到 {}/{}   ·   有效 {}   ·   {:.1} 秒",
                        date,
                        status.received,
                        status.expected,
                        status.trading,
                        status.elapsed_ms as f64 / 1000.0
                    )
                })
            })
            .text_size(px(if wide { 17.0 } else { 13.0 }))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(INK),
        )
        .child(when(
            move || !panel.error.get().is_empty(),
            move || text(move || panel.error.get()).text_color(AMBER),
        ))
        .child(
            view()
                .gap_2()
                .style_with(move |style| {
                    if wide {
                        style.flex_row().items_center()
                    } else {
                        style
                    }
                })
                .child(
                    view()
                        .style_with(move |style| if wide { style.flex_1() } else { style })
                        .child(segmented(
                            MODES,
                            move || panel.mode.get(),
                            move |mode| panel.switch(mode),
                        )),
                )
                .child(
                    view()
                        .style_with(move |style| if wide { style.w(px(192.0)) } else { style })
                        .child(entry(panel, panel.search, "代码、名称或行业")),
                )
                .child(action("重置", move || {
                    panel.search.set(String::new());
                    panel.industry.set(String::new());
                    panel.offset.set(0);
                    panel.change.set(String::new());
                    panel.amount.set(String::new());
                    panel.gap.set(2);
                })),
        )
        .child(when(
            move || !panel.industry.get().is_empty(),
            move || {
                button().on_press(move || panel.switch(4)).child(
                    text(move || format!("‹ 返回行业排行   {}", panel.industry.get()))
                        .text_color(NAVY),
                )
            },
        ))
        .child(when(
            move || panel.mode.get() == 2,
            move || {
                view()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .child(muted("距涨停价"))
                    .child(view().w(px(188.0)).child(segmented(
                        &["≤1%", "≤2%", "≤3%"],
                        move || panel.gap.get(),
                        move |gap| {
                            panel.gap.set(gap);
                            panel.offset.set(0);
                        },
                    )))
            },
        ))
        .child(when(
            move || panel.mode.get() == 5,
            move || {
                view()
                    .gap_2()
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(
                                view()
                                    .flex_1()
                                    .child(entry(panel, panel.change, "最低涨幅 %")),
                            )
                            .child(view().flex_1().child(entry(
                                panel,
                                panel.amount,
                                "最低成交额（万）",
                            ))),
                    )
                    .child(muted(move || {
                        panel.data.with(|data| {
                            format!(
                                "条件留空时显示已保存的选股方案命中 · {} 个方案{}",
                                data.plans.len(),
                                data.plan_date
                                    .map(|date| format!(" · 日线基准 {date}"))
                                    .unwrap_or_default()
                            )
                        })
                    }))
            },
        ))
        .child(when(
            move || panel.mode.get() == 1,
            || muted("近 1 分钟涨跌 ≥ 2% 或 ≤ −2% · 放量 ≥ 3 倍且成交 ≥ 500 万 · 距涨停 ≤ 1%"),
        ))
        .child(when(
            move || panel.mode.get() == 3 && panel.sort.0.get().is_none(),
            || muted("按近 1 分钟成交额排序，缺少连续样本时展示当日成交额"),
        ));
    card(header)
}
fn percent(value: Option<f64>) -> String {
    value
        .map(|value| format!("{value:+.2}%"))
        .unwrap_or_else(|| "—".into())
}
fn row(session: Session, state: State, item: ReadSignal<Stock>, wide: bool) -> impl IntoElement {
    let expanded = signal(false);
    let show_detail = move || {
        expanded.set(false);
        open(session, state, item.with_untracked(|stock| Instrument {
            symbol: stock.symbol.clone(),
            name: stock.name.clone(),
        }));
    };
    let mut cells = view()
        .role(AccessibilityRole::Button)
        .flex_row()
        .items_center()
        .gap_1()
        .h(px(52.0))
        .border_b_1()
        .border_color(LINE)
        .on_press(move |event: &PressEvent| {
            if event.clicks == 2 {
                show_detail();
            } else {
                expanded.set(!expanded.get_untracked());
            }
        })
        .child(
            view()
                .w(px(if wide { 112.0 } else { 90.0 }))
                .child(
                    text(move || item.with(|stock| stock.name.clone()))
                        .text_color(INK)
                        .truncate(),
                )
                .child(muted(move || item.with(|stock| stock.symbol.clone()))),
        );
    let count = if wide { 8 } else { 3 };
    for index in 0..count {
        cells = cells.child(
            view().flex_1().child(
                text(move || {
                    item.with(|stock| match index {
                        0 => format!("{:.2}", stock.price),
                        1 => percent(Some(stock.change)),
                        2 if stock.gap == Some(0.0) => {
                            stock.limit_state.label().unwrap_or("触板待确认").into()
                        }
                        2 => stock
                            .gap
                            .map(|gap| format!("{gap:.2}%"))
                            .unwrap_or_else(|| "—".into()),
                        3 => percent(stock.speed),
                        4 => stock
                            .amount_1m
                            .map(format_amount)
                            .unwrap_or_else(|| "—".into()),
                        5 => stock
                            .volume_ratio
                            .map(|value| format!("{value:.1}倍"))
                            .unwrap_or_else(|| "—".into()),
                        6 => format_amount(stock.amount),
                        _ => stock.industry.clone(),
                    })
                })
                .text_size(px(13.0))
                .truncate()
                .text_color(move || {
                    paint(item.with(|stock| match index {
                        1 => trend(stock.change),
                        3 => trend(stock.speed.unwrap_or_default()),
                        2 if stock.approaching() => AMBER,
                        5 if stock.volume_spike() => NAVY,
                        _ => INK,
                    }))
                }),
            ),
        );
    }
    view().child(cells).child(when(
        move || expanded.get(),
        move || {
            view()
                .py_2()
                .gap_1()
                .child(muted(move || {
                    item.with(|stock| {
                        format!(
                            "{} · {} · 五档委比 {} · 成交额 {} · 1 分钟 {}",
                            stock.time,
                            stock.industry,
                            percent(stock.imbalance),
                            format_amount(stock.amount),
                            percent(stock.speed)
                        )
                    })
                }))
                .child(when(
                    move || item.with(|stock| !stock.plans.is_empty()),
                    move || muted(move || item.with(|stock| stock.plans.join(" · "))),
                ))
                .child(action("个股详情", show_detail))
        },
    ))
}
fn table(session: Session, state: State, panel: Panel, wide: bool) -> impl IntoElement {
    let heading = move |index: usize| {
        let (_, label, descending) = FIELDS[index];
        panel.sort.heading_with(index, label, descending, move || panel.offset.set(0))
    };
    let mut columns = view().flex_row().gap_1().items_center().h(px(34.0)).child(
        view()
            .flex_row()
            .gap_1()
            .w(px(if wide { 112.0 } else { 90.0 }))
            .child(heading(0))
            .child(heading(1)),
    );
    for index in 2..if wide { FIELDS.len() } else { 5 } {
        columns = columns.child(view().flex_1().child(heading(index)));
    }
    view()
        .flex_1()
        .child(columns)
        .child(when(
            move || panel.data.with(|data| data.rows.is_empty()),
            || muted("当前条件暂无有效样本"),
        ))
        .child(scroll().flex_1().child(view().child(each(
            move || panel.data.with(|data| data.rows.clone()),
            |stock: &Stock| stock.symbol.clone(),
            move |item, _| row(session, state, item, wide),
        ))))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(action("上一页", move || {
                    panel
                        .offset
                        .update(|offset| *offset = offset.saturating_sub(80))
                }))
                .child(muted(move || {
                    panel.data.with(|data| {
                        format!(
                            "{} 只 · 第 {} 页",
                            data.matches,
                            panel.offset.get() / 80 + 1
                        )
                    })
                }))
                .child(action("下一页", move || {
                    if panel.offset.get() + 80 < panel.data.with(|data| data.matches) {
                        panel.offset.update(|offset| *offset += 80)
                    }
                })),
        )
}
fn industries(panel: Panel) -> impl IntoElement {
    let sort = Sort::new();
    scroll().flex_1().child(
        view()
            .gap_2()
            .child(sort.headings(&[
                ("行业", false), ("涨跌幅", true), ("强势", true),
                ("上涨", true), ("家数", true), ("成交额", true),
            ]))
            .child(each(
                move || sort.apply(panel.data.with(|data| data.industries.clone()), |order, left, right| {
                    match order.column {
                        0 => order.cmp(&left.name, &right.name),
                        1 => order.cmp(&left.average, &right.average),
                        2 => order.cmp(&left.strong, &right.strong),
                        3 => order.cmp(&left.rising, &right.rising),
                        4 => order.cmp(&left.members, &right.members),
                        _ => order.cmp(&left.amount, &right.amount),
                    }
                }),
                |group: &Industry| group.name.clone(),
                move |group, _| {
                    button()
                        .gap_1()
                        .py_2()
                        .border_b_1()
                        .border_color(LINE)
                        .on_press(move || {
                            panel.switch(0);
                            panel.search.set(String::new());
                            panel.industry.set(group.get().name);
                        })
                        .child(
                            text(move || {
                                group.with(|group| {
                                    format!("{}   {:+.2}%", group.name, group.average)
                                })
                            })
                            .text_color(INK),
                        )
                        .child(muted(move || {
                            group.with(|group| {
                                format!(
                                    "强势 {} · 上涨 {}/{} · 成交额 {}",
                                    group.strong,
                                    group.rising,
                                    group.members,
                                    format_amount(group.amount)
                                )
                            })
                        }))
                },
            )),
    )
}
fn status(panel: Panel) -> impl IntoElement {
    scroll().flex_1().child(view().gap_3().child(heading("采集状态"))
        .child(muted(move||panel.data.with(|data|{
            let status=&data.status;
            format!("最近完成 {} · 行情覆盖 {:.2}% · 北交所名单 {} 只",status.completed.map(|time|time.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_else(||"—".into()),100.0*status.received as f64/status.expected.max(1) as f64,status.beijing)
        })))
        .child(muted(move||panel.data.with(|data|format!("异常批次 {} · 缺失 {} · 加速跟踪 {} · 盘中最大延迟 {}",data.status.failed_batches,data.missing.len(),data.status.accelerated,data.status.max_lag.map(|seconds|format!("{seconds} 秒")).unwrap_or_else(||"—".into())))))
        .child(muted("交易时段目标每 20 秒一轮，异动和临近涨停股约每 4 秒加采。停牌、无成交和过期报价排除在有效样本外。"))
        .child(muted(move||panel.data.with(|data|data.missing.join("、")))))
}
pub(super) fn page(session: Session, state: State, radar: Radar, wide: bool) -> impl IntoElement {
    let panel = Panel::new();
    panel.load(session);
    view()
        .gap_3()
        .style_with(move |style| {
            if wide {
                style.flex_1().p_4()
            } else {
                style.h(px(680.0))
            }
        })
        .child(when(
            move || !wide,
            move || action("返回封板雷达", move || radar.tab.set(0)),
        ))
        .child(controls(panel, wide))
        .child(
            view()
                .flex_1()
                .bg(crate::theme::CARD)
                .rounded(px(12.0))
                .p_3()
                .child(
                    when(move || panel.mode.get() == 4, move || industries(panel)).otherwise(
                        move || {
                            when(move || panel.mode.get() == 6, move || status(panel))
                                .otherwise(move || table(session, state, panel, wide))
                        },
                    ),
                ),
        )
}
