use std::time::Duration;

use hc_ui::{
    AMBER, FALL, INK, MINT, MUTED, RISE, card, heading, muted, primary, secondary, title, trend,
};
use nsh_base::button;
use nsh_core::prelude::*;
use quant_core::review::{Analysis, Breadth, Review, ReviewInfo, ReviewPage, Snapshot};

use crate::home::Session;
pub(crate) mod briefing;

#[derive(Clone, Copy)]
struct State {
    session: Session,
    data: Signal<ReviewPage>,
    selected: Signal<Option<Review>>,
    busy: Signal<bool>,
    message: Signal<String>,
    history: Signal<bool>,
}

enum Action {
    Refresh,
    Open(i64),
    Generate(chrono::NaiveDate),
}

impl State {
    fn load(self, action: Action) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.message.set("读取复盘…".into());
        spawn(async move {
            let result = self.run(action).await;
            self.message.set(result.err().unwrap_or_default());
            self.busy.set(false);
        });
    }

    async fn run(self, action: Action) -> Result<(), String> {
        let server = self.session.server.get_untracked();
        let mut review = match action {
            Action::Refresh => {
                let data = server.reviews().await?;
                let latest = data
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| {
                        data.history.iter().find(|info| info.date == snapshot.date)
                    })
                    .cloned();
                self.selected.set(None);
                self.data.set(data);
                self.history.set(false);
                let Some(info) = latest else { return Ok(()) };
                let item = server.review(info.id).await?;
                if self
                    .data
                    .with_untracked(|data| data.snapshot.as_ref() != Some(&item.snapshot))
                {
                    return Ok(());
                }
                item
            }
            Action::Open(id) => server.review(id).await?,
            Action::Generate(date) => server.start_review(date).await?,
        };
        self.history.set(false);
        while review.info.status == "running" {
            self.message
                .set("AI 正在复盘，可离开页面，稍后从历史查看…".into());
            self.selected.set(Some(review.clone()));
            timer(Duration::from_secs(2)).await;
            review = server.review(review.info.id).await?;
        }
        self.data.update(|page| {
            page.history.retain(|info| info.id != review.info.id);
            page.history.push(review.info.clone());
            page.history.sort_by_key(|info| std::cmp::Reverse(info.id));
        });
        self.selected.set(Some(review));
        Ok(())
    }
}

pub fn page(session: Session) -> impl IntoElement {
    if !session.health.get_untracked().briefing {
        return original(session).into_element();
    }
    let tab = signal(0usize);
    view()
        .flex_1()
        .child(view().px_4().child(hc_ui::segmented(
            &["复盘", "公告", "财报", "重点", "晚报"],
            move || tab.get(),
            move |index| tab.set(index),
        )))
        .child(
            when(move || tab.get() == 0, move || original(session)).otherwise(move || {
                each(
                    move || vec![tab.get()],
                    |index| *index,
                    move |index, _| briefing::page(session, index.get_untracked()),
                )
            }),
        )
        .into_element()
}

fn original(session: Session) -> impl IntoElement {
    let state = State {
        session,
        data: signal(ReviewPage::default()),
        selected: signal(None),
        busy: signal(false),
        message: signal(String::new()),
        history: signal(false),
    };
    state.load(Action::Refresh);
    view()
        .flex_1()
        .p_4()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(title("收盘复盘"))
                .child(view().flex_1())
                .child(secondary("最新", state.busy, move || {
                    state.load(Action::Refresh)
                }))
                .child(secondary("历史", state.busy, move || {
                    state.history.set(true)
                })),
        )
        .child(when(
            move || state.message.with(|value| !value.is_empty()),
            move || {
                text(move || SharedString::from(state.message.get()))
                    .text_color(AMBER)
                    .text_size(px(13.0))
            },
        ))
        .child(
            when(move || state.history.get(), move || history(state)).otherwise(move || {
                each(
                    move || {
                        let selected = state.selected.get();
                        let snapshot = selected
                            .as_ref()
                            .map(|item| item.snapshot.clone())
                            .or_else(|| state.data.with(|data| data.snapshot.clone()));
                        let key = selected
                            .as_ref()
                            .map(|item| (item.info.id, item.info.status.clone()));
                        snapshot
                            .map(|snapshot| (key, snapshot, selected))
                            .into_iter()
                            .collect::<Vec<_>>()
                    },
                    |item| item.0.clone(),
                    move |item, _| {
                        let (_, snapshot, report) = item.get_untracked();
                        content(state, snapshot, report)
                    },
                )
            }),
        )
        .child(when(
            move || {
                !state.history.get()
                    && !state.busy.get()
                    && state.selected.with(Option::is_none)
                    && state.data.with(|data| data.snapshot.is_none())
                    && state.message.with(String::is_empty)
            },
            move || muted("请先在选股页同步收盘数据，再点「最新」。"),
        ))
}

fn history(state: State) -> impl IntoElement {
    scroll().flex_1().child(
        view()
            .gap_2()
            .child(when(
                move || state.data.with(|data| data.history.is_empty()),
                || muted("生成第一份报告后，可在这里回看。"),
            ))
            .child(each(
                move || state.data.with(|data| data.history.clone()),
                |info: &ReviewInfo| info.id,
                move |info, _| {
                    let info = info.get_untracked();
                    let status = match info.status.as_str() {
                        "running" => "生成中",
                        "failed" => "失败",
                        _ => "查看",
                    };
                    button()
                        .test_id(&format!("review-{}", info.id))
                        .on_press(move || state.load(Action::Open(info.id)))
                        .child(card(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(text(info.date.to_string()).text_color(INK))
                                .child(
                                    text(format!("{} · #{}", info.model, info.id))
                                        .text_color(MUTED)
                                        .text_size(px(13.0))
                                        .flex_1()
                                        .truncate(),
                                )
                                .child(text(status).text_color(MINT)),
                        ))
                },
            )),
    )
}

fn content(state: State, snapshot: Snapshot, review: Option<Review>) -> impl IntoElement {
    let date = snapshot.date;
    let current = state
        .data
        .with_untracked(|data| data.snapshot.as_ref() == Some(&snapshot));
    let mut body = view()
        .gap_3()
        .pb_4()
        .child(muted(format!("{date} · 收盘快照")))
        .child(crate::market::pulse::panel(state.session, None, Some(date)))
        .child(card(
            view()
                .gap_3()
                .child(breadth("A 股", &snapshot.stocks))
                .child(breadth("ETF", &snapshot.etfs)),
        ));
    if let Some(item) = &review {
        if let Some(report) = &item.report {
            body = body.child(analysis(report, &item.info.model));
        }
        if let Some(error) = &item.error {
            body = body.child(text(error.clone()).text_color(AMBER));
        }
    }
    if current {
        if state
            .session
            .health
            .with_untracked(|health| health.model.is_some())
        {
            let label = if review.is_some() {
                "重新生成"
            } else {
                "生成 AI 复盘"
            };
            body = body.child(primary(label, state.busy, move || {
                state.load(Action::Generate(date))
            }));
        } else {
            body = body.child(muted("请在管理端配置 AI 模型以生成复盘。"));
        }
    }
    let mut watch = view().gap_3().child(heading("自选表现"));
    if snapshot.watch.is_empty() && snapshot.missing.is_empty() {
        watch = watch.child(muted("在市场页添加自选后可查看表现。"));
    }
    for item in snapshot.watch {
        let mut details = item.symbol;
        if let Some(gap) = item.ma20_gap {
            details.push_str(&format!(" · 距 MA20 {gap:+.2}%"));
        }
        if let Some(rsi) = item.rsi14 {
            details.push_str(&format!(" · RSI14 {rsi:.1}"));
        }
        watch = watch.child(
            view()
                .gap_1()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(text(item.name).flex_1().truncate())
                        .child(text(format!("{:.3}", item.price)).tabular_nums())
                        .child(
                            text(format!("{:+.2}%", item.change))
                                .tabular_nums()
                                .text_color(trend(item.change)),
                        ),
                )
                .child(muted(details)),
        );
    }
    if !snapshot.missing.is_empty() {
        watch = watch.child(muted(format!(
            "缺少当日交易数据 · {}",
            snapshot.missing.join("、")
        )));
    }
    let mut signals = view()
        .gap_2()
        .child(heading("分钟信号"))
        .child(muted(format!(
            "买点 {} 次 · 卖点 {} 次",
            snapshot.buys, snapshot.sells
        )));
    if !snapshot.signals.is_empty() {
        signals = signals.child(muted("最近 30 条 · 涨跌按触发价至收盘价计算"));
    }
    for item in snapshot.signals {
        let (side, color) = if item.side == "buy" {
            ("买点", RISE)
        } else {
            ("卖点", FALL)
        };
        let change = item
            .to_close_pct
            .map_or_else(|| "缺收盘价".into(), |value| format!("{value:+.2}%"));
        let time = item.time.split_whitespace().last().unwrap_or_default();
        signals = signals.child(
            view()
                .gap_1()
                .child(
                    text(format!(
                        "{time}  {side}  {}  {:.3}  →  {change}",
                        item.symbol, item.price
                    ))
                    .text_color(color)
                    .text_size(px(14.0)),
                )
                .child(muted(format!(
                    "{} · 第 {} 版 · {} 分钟",
                    item.strategy, item.version, item.minutes
                ))),
        );
    }
    scroll()
        .flex_1()
        .child(body.child(card(watch)).child(card(signals)))
}

fn breadth(name: &str, data: &Breadth) -> impl IntoElement {
    let total = (data.up + data.flat + data.down).max(1) as f32;
    let mut bar = view().flex_row().h(px(6.0));
    let mut labels = view().flex_row().justify_between();
    for (label, count, color) in [
        ("涨", data.up, RISE),
        ("平", data.flat, MUTED),
        ("跌", data.down, FALL),
    ] {
        bar = bar.child(view().w(relative(count as f32 / total)).bg(color));
        labels = labels.child(
            text(format!("{label} {count}"))
                .text_color(color)
                .text_size(px(14.0))
                .tabular_nums(),
        );
    }
    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .child(text(name.to_owned()).font_weight(FontWeight::SEMIBOLD))
                .child(muted(format!("样本成交约 {:.1} 亿", data.amount_yi))),
        )
        .child(bar)
        .child(labels)
}

fn analysis(report: &Analysis, model: &str) -> impl IntoElement {
    let mut sections = view().gap_3().child(
        view()
            .flex_row()
            .justify_between()
            .items_center()
            .child(heading("AI 复盘"))
            .child(muted(model.to_owned())),
    );
    for (label, paragraph) in [
        ("市场结构", &report.market),
        ("自选解读", &report.watchlist),
        ("信号回看", &report.signals),
        ("风险", &report.risks),
        ("次日观察", &report.next_session),
    ] {
        sections = sections.child(
            view()
                .gap_1()
                .child(
                    text(label)
                        .text_color(MINT)
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(paragraph.clone())
                        .text_color(INK)
                        .text_size(px(15.0))
                        .line_height(px(23.0)),
                ),
        );
    }
    card(sections)
}
