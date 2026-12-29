use super::*;
mod batch;
use hc_ui::{percent, segmented, trend};
use quant_core::{
    screener::{Kind, Metric, Screen, ScreenRow},
    strategy::is_symbol,
};

const KINDS: &[&str] = &["全部", "A 股", "ETF"];
const SORTS: &[&str] = &["成交额", "日涨幅", "20 日涨幅"];
const TEMPLATES: &[&str] = &["双均线", "MACD", "通道突破", "RSI 均值回归"];

#[derive(Clone, Copy)]
pub(super) struct Research {
    batch: batch::Panel,
    section: Signal<usize>,
    pub active: Signal<bool>,
    client: Signal<Option<api::Client>>,
    checking: Signal<bool>,
    syncing: Signal<bool>,
    snapshot: Signal<String>,
    progress: Signal<Note>,
    kind: Signal<usize>,
    sort: Signal<usize>,
    screening: Signal<bool>,
    summary: Signal<Note>,
    rows: Signal<Vec<ScreenRow>>,
    symbol: Signal<String>,
    template: Signal<usize>,
    testing: Signal<bool>,
    result: Signal<Note>,
    metrics: Signal<Vec<(&'static str, String)>>,
    rules: Signal<Vec<String>>,
}

impl Research {
    pub fn new() -> Self {
        Self {
            batch: batch::Panel::new(),
            section: signal(0),
            active: signal(false),
            client: signal(None),
            checking: signal(false),
            syncing: signal(false),
            snapshot: signal(String::new()),
            progress: signal(Note::default()),
            kind: signal(0),
            sort: signal(0),
            screening: signal(false),
            summary: signal(Note::default()),
            rows: signal(Vec::new()),
            symbol: signal("sh510300".to_owned()),
            template: signal(0),
            testing: signal(false),
            result: signal(Note::default()),
            metrics: signal(Vec::new()),
            rules: signal(Vec::new()),
        }
    }

    pub fn select(self, active: bool) {
        self.active.set(active);
        if active {
            self.sync(false);
        }
    }

    pub fn refresh(self, client: Option<api::Client>) {
        let changed = self.client.get() != client;
        if changed {
            self.batch.clear();
            self.client.set(client);
            self.snapshot.set(String::new());
            self.progress.set(Note::default());
            self.syncing.set(false);
            self.rows.set(Vec::new());
            self.summary.set(Note::default());
            self.clear_report();
        }
        if self.active.get() && (changed || self.syncing.get()) {
            self.sync(false);
        }
    }

    fn sync(self, start: bool) {
        let Some(client) = self.client.get() else {
            return;
        };
        if self.checking.get() || (start && self.syncing.get()) {
            return;
        }
        self.checking.set(true);
        if start {
            self.progress.set(Note::info("正在提交同步请求…"));
        }
        spawn(async move {
            let reply = client.sync(start).await;
            self.checking.set(false);
            if self.client.get().as_ref() != Some(&client) {
                self.sync(false);
                return;
            }
            let status = match reply {
                Ok(status) => status,
                Err(message) => {
                    self.progress.set(Note::error(message));
                    return;
                }
            };
            self.syncing.set(status.running);
            self.snapshot.set(match status.as_of {
                Some(date) => format!(
                    "{date}   ·   可筛选 {} / {} 只",
                    status.rows, status.symbols
                ),
                None => "暂无日线快照，请先同步".to_owned(),
            });
            self.progress.set(if status.running {
                let phase = match status.phase.as_deref() {
                    Some("universe") => "更新标的",
                    Some("quotes") => "获取行情",
                    Some("history") => "补齐日线",
                    _ => "准备同步",
                };
                Note::info(format!(
                    "{phase}   {}/{}   失败 {}",
                    status.done, status.total, status.failed
                ))
            } else if let Some(error) = status.last_error {
                Note::error(error)
            } else if status.failed > 0 {
                Note::warn(format!("同步结束，{} 只失败", status.failed))
            } else {
                Note::default()
            });
        });
    }

    fn screen(self) {
        let Some(client) = self.client.get() else {
            return;
        };
        let kind = self.kind.get();
        let sort = self.sort.get();
        let screen = Screen {
            kind: [Kind::All, Kind::Stock, Kind::Etf][kind],
            sort: [Metric::Amount, Metric::Change, Metric::Return20][sort],
            limit: 10,
            ..Screen::default()
        };
        self.screening.set(true);
        self.rows.set(Vec::new());
        self.summary.set(Note::info("筛选中…"));
        spawn(async move {
            let reply = client.screen(&screen).await;
            self.screening.set(false);
            if self.client.get().as_ref() != Some(&client) {
                return;
            }
            match reply {
                Ok(matches) => {
                    self.summary.set(Note::info(format!(
                        "{}   ·   {}按{}降序   ·   匹配 {} 只，显示 {} 只",
                        matches.as_of,
                        KINDS[kind],
                        SORTS[sort],
                        matches.total,
                        matches.rows.len()
                    )));
                    self.rows.set(matches.rows);
                }
                Err(error) => self.summary.set(Note::error(error)),
            }
        });
    }

    fn clear_report(self) {
        self.result.set(Note::default());
        self.metrics.set(Vec::new());
        self.rules.set(Vec::new());
    }

    fn backtest(self) {
        let Some(client) = self.client.get() else {
            return;
        };
        let symbol = self.symbol.get().trim().to_ascii_lowercase();
        self.clear_report();
        if !is_symbol(&symbol) {
            self.result
                .set(Note::error("请输入 sh 或 sz 加 6 位数字，如 sh510300"));
            return;
        }
        let name = TEMPLATES[self.template.get()];
        self.testing.set(true);
        self.result
            .set(Note::info(format!("正在回测 {symbol} · {name}…")));
        spawn(async move {
            let reply = client.backtest(&symbol, name).await;
            self.testing.set(false);
            if self.client.get().as_ref() != Some(&client) {
                return;
            }
            let report = match reply {
                Ok(report) => report,
                Err(error) => {
                    self.result.set(Note::error(error));
                    return;
                }
            };
            let label = format!("{symbol} · {name} · 数据截至 {}", report.as_of);
            self.result.set(if report.stale {
                Note::warn(format!("{label}（更新失败，使用缓存）"))
            } else {
                Note::good(label)
            });
            let metrics = report.metrics;
            self.metrics.set(vec![
                ("回测区间", format!("{} 至 {}", metrics.start, metrics.end)),
                ("策略收益", percent(metrics.total_return)),
                ("买入持有收益", percent(metrics.benchmark_return)),
                ("最大回撤", format!("{:.2}%", metrics.max_drawdown * 100.0)),
                ("夏普比率", format!("{:.2}", metrics.sharpe)),
                (
                    "初始资金 → 期末权益（元）",
                    format!("{:.2} → {:.2}", metrics.initial_cash, metrics.final_equity),
                ),
                (
                    "已平仓 / 盈利（笔）",
                    format!("{} / {}", metrics.trades, metrics.wins),
                ),
                (
                    "期末持仓",
                    if metrics.holding { "有" } else { "无" }.to_owned(),
                ),
            ]);
            self.rules.set(report.rules);
        });
    }
}

pub(super) fn page(state: Research) -> impl IntoElement {
    when(
        move || state.client.get().is_none(),
        || card(muted("等待连接，请在服务管理中检查服务和令牌")),
    )
    .otherwise(move || {
        view()
            .gap_4()
            .child(view().w(px(340.0)).child(segmented(
                &["日线研究", "批量分析"],
                move || state.section.get(),
                move |index| state.section.set(index),
            )))
            .child(
                when(move || state.section.get() == 1, move || batch::page(state))
                    .otherwise(move || daily(state)),
            )
    })
}

fn daily(state: Research) -> impl IntoElement {
    view()
        .gap_4()
        .child(card(
            view()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(heading("日线数据"))
                        .child(view().flex_1().child(muted(move || state.snapshot.get())))
                        .child(secondary("刷新状态", state.checking, move || {
                            state.sync(false)
                        }))
                        .child(when(
                            move || !state.syncing.get(),
                            move || {
                                secondary(
                                    "同步并开启自动补数",
                                    state.checking,
                                    move || state.sync(true),
                                )
                            },
                        )),
                )
                .child(note_line(state.progress)),
        ))
        .child(
            view()
                .flex_row()
                .items_start()
                .gap_4()
                .child(view().flex_1().child(screener(state)))
                .child(view().w(px(450.0)).child(backtest(state))),
        )
}

fn screener(state: Research) -> impl IntoElement {
    card(
        view()
            .gap_3()
            .child(heading("市场筛选"))
            .child(segmented(
                KINDS,
                move || state.kind.get(),
                move |index| state.kind.set(index),
            ))
            .child(segmented(
                SORTS,
                move || state.sort.get(),
                move |index| state.sort.set(index),
            ))
            .child(muted("排除风险标的、停牌和历史不足 60 个交易日的标的"))
            .child(primary("筛选前 10 只", state.screening, move || {
                state.screen()
            }))
            .child(note_line(state.summary))
            .child(each(
                move || state.rows.get(),
                |item| item.symbol.clone(),
                move |item, _| {
                    button()
                        .h(px(48.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .bg(move || {
                            paint(if item.get().symbol == state.symbol.get() {
                                hc_ui::MINT_DIM
                            } else {
                                hc_ui::CARD
                            })
                        })
                        .on_press(move || state.symbol.set(item.get().symbol))
                        .child(
                            view()
                                .flex_1()
                                .child(text(move || item.get().name).text_size(px(14.0)))
                                .child(muted(move || item.get().symbol)),
                        )
                        .child(muted(move || format!("{:.3}", item.get().price)))
                        .child(
                            text(move || format!("{:+.2}%", item.get().change))
                                .text_size(px(14.0))
                                .text_color(move || paint(trend(item.get().change))),
                        )
                        .child(
                            view()
                                .w(px(102.0))
                                .items_end()
                                .child(muted(move || format!("{:.2} 亿", item.get().amount / 1e8)))
                                .child(muted(move || match item.get().technicals.return20 {
                                    Some(value) => format!("20日 {value:+.2}%"),
                                    None => "20日 —".to_owned(),
                                })),
                        )
                },
            )),
    )
}

fn backtest(state: Research) -> impl IntoElement {
    card(
        view()
            .gap_3()
            .child(heading("单标的回测"))
            .child(muted(
                "点选左侧标的或输入代码，按收盘信号在下一交易日开盘模拟成交",
            ))
            .child(text_field(
                "research-symbol",
                "sh510300",
                state.symbol,
                false,
            ))
            .child(segmented(
                TEMPLATES,
                move || state.template.get(),
                move |index| state.template.set(index),
            ))
            .child(primary("运行回测", state.testing, move || {
                state.backtest()
            }))
            .child(note_line(state.result))
            .child(view().child(each(
                move || state.metrics.get(),
                |entry| entry.0.to_owned(),
                |entry, _| row(move || entry.get().0.to_owned(), move || entry.get().1, INK),
            )))
            .child(each(
                move || state.rules.get(),
                |rule| rule.clone(),
                |rule, _| muted(move || rule.get()),
            )),
    )
}
