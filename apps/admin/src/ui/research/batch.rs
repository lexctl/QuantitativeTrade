use super::*;
use quant_core::research::{Batch, Candidate, Factor, Request};

#[derive(Clone, Copy)]
pub(super) struct Panel {
    days: Signal<usize>,
    end: Signal<String>,
    limit: Signal<usize>,
    kind: Signal<usize>,
    factor: Signal<usize>,
    template: Signal<usize>,
    busy: Signal<bool>,
    note: Signal<Note>,
    review: Signal<String>,
    result: Signal<Option<Batch>>,
}

impl Panel {
    pub(super) fn new() -> Self {
        Self {
            days: signal(1),
            end: signal(String::new()),
            limit: signal(1),
            kind: signal(0),
            factor: signal(0),
            template: signal(0),
            busy: signal(false),
            note: signal(Note::default()),
            review: signal(String::new()),
            result: signal(None),
        }
    }

    pub(super) fn clear(self) {
        self.result.set(None);
        self.review.set(String::new());
        self.note.set(Note::default());
    }

    fn run(self, state: Research) {
        let Some(client) = state.client.get() else {
            return;
        };
        if self.busy.get() {
            return;
        }
        let end = self.end.get();
        let end = if end.trim().is_empty() {
            None
        } else {
            let Ok(date) = end.trim().parse() else {
                self.note.set(Note::error("截止日期请按 YYYY-MM-DD 填写"));
                return;
            };
            Some(date)
        };
        let request = Request {
            end,
            days: [1, 5, 20, 60][self.days.get()],
            limit: [5, 10, 20, 50][self.limit.get()],
            factor: Factor::ALL[self.factor.get()],
            kind: [Kind::All, Kind::Stock, Kind::Etf][self.kind.get()],
            template: TEMPLATES[self.template.get()].to_owned(),
        };
        self.clear();
        self.busy.set(true);
        self.note.set(Note::info("正在读取快照并回测候选标的…"));
        spawn(async move {
            let reply = client.batch(&request).await;
            self.busy.set(false);
            if state.client.get().as_ref() != Some(&client) {
                return;
            }
            match reply {
                Ok(batch) => {
                    self.result.set(Some(batch));
                    self.note.set(Note::default());
                }
                Err(error) => self.note.set(Note::error(error)),
            }
        });
    }

    fn review(self, state: Research) {
        let Some(client) = state.client.get() else {
            return;
        };
        let Some(id) = self
            .result
            .with(|batch| batch.as_ref().map(|batch| batch.id.clone()))
        else {
            return;
        };
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.note.set(Note::info("AI 正在复盘本次结果…"));
        spawn(async move {
            let reply = client.batch_review(&id).await;
            self.busy.set(false);
            if state.client.get().as_ref() != Some(&client)
                || !self
                    .result
                    .with(|result| result.as_ref().is_some_and(|batch| batch.id == id))
            {
                return;
            }
            match reply {
                Ok(report) => {
                    self.review.set(report);
                    self.note.set(Note::default());
                }
                Err(error) => self.note.set(Note::error(error)),
            }
        });
    }
}

fn options(
    title: &'static str,
    labels: &'static [&'static str],
    index: Signal<usize>,
) -> impl IntoElement {
    view().gap_2().child(label(title)).child(segmented(
        labels,
        move || index.get(),
        move |value| index.set(value),
    ))
}

pub(super) fn page(state: Research) -> impl IntoElement {
    let panel = state.batch;
    view()
        .gap_4()
        .child(card(
            view()
                .gap_3()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(heading("快照选股与批量回测"))
                        .child(view().flex_1())
                        .child(label("截止日期"))
                        .child(view().w(px(175.0)).child(text_field(
                            "batch-end",
                            "留空取最新日期",
                            panel.end,
                            false,
                        ))),
                )
                .child(
                    view()
                        .flex_row()
                        .gap_4()
                        .child(
                            view()
                                .flex_1()
                                .gap_3()
                                .child(options(
                                    "采样日期范围",
                                    &["1 日", "5 日", "20 日", "60 日"],
                                    panel.days,
                                ))
                                .child(options("标的类型", KINDS, panel.kind))
                                .child(options(
                                    "按因子日均值降序",
                                    &["涨跌幅", "盘口失衡", "成交额", "采样振幅"],
                                    panel.factor,
                                )),
                        )
                        .child(
                            view()
                                .flex_1()
                                .gap_3()
                                .child(options(
                                    "入选上限",
                                    &["5 只", "10 只", "20 只", "50 只"],
                                    panel.limit,
                                ))
                                .child(options("日线策略", TEMPLATES, panel.template))
                                .child(muted("每只独立模拟 10 万元，使用最近最多 250 根已完成日线"))
                                .child(primary("运行批量分析", panel.busy, move || {
                                    panel.run(state)
                                })),
                        ),
                )
                .child(note_line(panel.note)),
        ))
        .child(when(
            move || panel.result.with(|result| result.is_some()),
            move || {
                let batch = panel.result.get_untracked().expect("batch is visible");
                let ic = batch
                    .rank_ic
                    .map(|ic| format!("{ic:+.3} · {} 组", batch.ic_days))
                    .unwrap_or_else(|| "样本不足".into());
                let factor = batch.request.factor;
                let completed = batch
                    .rows
                    .iter()
                    .filter(|item| item.metrics.is_some())
                    .count();
                let summary = format!(
                    "{} 至 {}  ·  {} 个采样日（含 {} 日缓冲）  ·  {} 条快照",
                    batch.first, batch.last, batch.days, batch.pending_days, batch.samples
                );
                let title = format!(
                    "{}排名  ·  入选 {} / {}  ·  {}回测完成 {} 只",
                    factor.label(),
                    batch.rows.len(),
                    batch.eligible,
                    batch.request.template,
                    completed
                );
                view()
                    .gap_4()
                    .child(card(
                        view()
                            .gap_2()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        view()
                                            .gap_1()
                                            .child(
                                                text(title)
                                                    .text_size(px(17.0))
                                                    .font_weight(FontWeight::SEMIBOLD),
                                            )
                                            .child(muted(summary)),
                                    )
                                    .child(secondary("AI 复盘本批", panel.busy, move || {
                                        panel.review(state)
                                    })),
                            )
                            .child(row("因子与下一采样日收益的平均秩相关（Rank IC）", ic, MINT))
                            .child(muted(
                                "至少需要两个已结束采样日和三只共同标的。回测结果受事后选股影响。",
                            ))
                            .child(when(
                                move || !panel.review.get().is_empty(),
                                move || {
                                    view()
                                        .gap_2()
                                        .child(divider())
                                        .child(heading("AI 复盘"))
                                        .child(text(move || panel.review.get()).text_size(px(15.0)))
                                },
                            )),
                    ))
                    .child(card(
                        view()
                            .gap_2()
                            .child(
                                view()
                                    .flex_row()
                                    .gap_2()
                                    .child(view().flex_1().child(label("标的 / 最新报价")))
                                    .child(view().flex_1().child(label("因子均值 / 样本")))
                                    .child(view().flex_1().child(label("当日涨幅 / 盘口失衡")))
                                    .child(view().flex_1().child(label("策略收益 / 基准")))
                                    .child(view().flex_1().child(label("最大回撤 / 平仓"))),
                            )
                            .child(each(
                                move || {
                                    panel.result.with(|result| {
                                        result
                                            .as_ref()
                                            .map(|batch| batch.rows.clone())
                                            .unwrap_or_default()
                                    })
                                },
                                |item| item.symbol.clone(),
                                move |item, _| candidate(item, factor),
                            )),
                    ))
            },
        ))
}

fn candidate(item: ReadSignal<Candidate>, factor: Factor) -> impl IntoElement {
    let entry = item.get_untracked();
    let score = match factor {
        Factor::Amount => format!("{:.2} 亿", entry.score / 1e8),
        Factor::Imbalance => percent(entry.score),
        _ => format!("{:+.2}%", entry.score),
    };
    let cell = |top: String, bottom: String, color: Rgba| {
        view()
            .flex_1()
            .gap_1()
            .child(
                text(top)
                    .text_color(paint(color))
                    .text_size(px(15.0))
                    .tabular_nums(),
            )
            .child(muted(bottom))
    };
    let name = if entry.name.is_empty() {
        entry.symbol.clone()
    } else {
        format!("{} {}", entry.name, entry.symbol)
    };
    let mut columns = view()
        .flex_row()
        .gap_2()
        .items_center()
        .child(cell(
            name,
            format!("{:.3}  {}", entry.price, entry.last_time),
            INK,
        ))
        .child(cell(
            score,
            format!(
                "{} 日 {} 条 · {} 处缺口",
                entry.days, entry.samples, entry.gaps
            ),
            MINT,
        ))
        .child(cell(
            entry
                .change_pct
                .map(|value| format!("{value:+.2}%"))
                .unwrap_or_else(|| "—".into()),
            entry.imbalance.map(percent).unwrap_or_else(|| "—".into()),
            trend(entry.change_pct.unwrap_or_default()),
        ));
    if let Some(metrics) = entry.metrics {
        columns = columns
            .child(cell(
                percent(metrics.total_return),
                percent(metrics.benchmark_return),
                trend(metrics.total_return),
            ))
            .child(cell(
                format!("{:.2}%", metrics.max_drawdown * 100.0),
                format!("{} 笔", metrics.trades),
                INK,
            ));
        view()
            .gap_1()
            .child(divider())
            .child(columns)
            .child(muted(format!(
                "回测区间  {} 至 {}",
                metrics.start, metrics.end
            )))
    } else {
        view().gap_1().child(divider()).child(
            columns
                .child(
                    view()
                        .flex_1()
                        .child(muted(entry.error.unwrap_or_else(|| "回测不可用".into()))),
                )
                .child(view().flex_1()),
        )
    }
}
