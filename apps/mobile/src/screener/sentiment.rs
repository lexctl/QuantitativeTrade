use super::{Answer, POLL, Session, Sheet, State, Task, format_percent, main_button, notice};
use crate::theme::{INK, NAVY, card, field, heading, muted, secondary, title};
use nsh_base::input;
use nsh_core::prelude::*;
use quant_core::screener::{SentimentEdit, SentimentRules};
use serde_json::json;

const RULES: &str = "/screener/sentiment/rules";
const EDITS: &str = "/screener/sentiment/edits";

#[derive(Clone, Copy)]
pub(super) struct Editor {
    request: Signal<String>,
    current: Signal<SentimentRules>,
    edit: Signal<Option<SentimentEdit>>,
    task: Task,
}

impl Editor {
    pub(super) fn new() -> Self {
        Self {
            request: signal(String::new()),
            current: signal(SentimentRules::default()),
            edit: signal(None),
            task: Task::new(),
        }
    }
}

pub(super) fn score(state: State) -> impl IntoElement {
    view().gap_2().child(each(
        move || {
            state.sentiment.with(|quote| {
                quote
                    .as_ref()
                    .and_then(|index| index.sentiment.clone())
                    .into_iter()
                    .collect::<Vec<_>>()
            })
        },
        |_| "score".to_owned(),
        move |sentiment, _| {
            view()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .child(
                            text(move || {
                                sentiment.with(|item| {
                                    format!("短线情绪 {} 分 · {}", item.score, item.level)
                                })
                            })
                            .text_color(INK)
                            .text_size(px(16.0)),
                        )
                        .child(secondary("AI 调整", state.idle, move || {
                            state.editor.current.set(sentiment.get_untracked().rules);
                            state.sheet.set(Sheet::Sentiment);
                        })),
                )
                .child(muted(move || {
                    sentiment.with(|item| match (item.change_5m_pct, item.delta_5m) {
                        (Some(pct), Some(delta)) => {
                            format!("近 5 分钟 {} · 情绪 {delta:+} 分", format_percent(pct))
                        }
                        _ => "近 5 分钟数据不足".into(),
                    })
                }))
                .child(muted(move || {
                    sentiment.with(|item| {
                        let Some(signal) = &item.last_reversal else {
                            return "当日暂无确认的情绪反转".to_owned();
                        };
                        let label = if signal.to_score > signal.from_score {
                            "弱转强"
                        } else {
                            "强转弱"
                        };
                        format!(
                            "最近反转 {} · {} · {} → {} 分",
                            signal.confirmed_at.format("%H:%M"),
                            label,
                            signal.from_score,
                            signal.to_score
                        )
                    })
                }))
        },
    ))
}

pub(super) fn funds(state: State) -> impl IntoElement {
    each(
        move || {
            state.answer.with(|answer| match answer {
                Answer::Rows(reply) => reply
                    .fund_effect
                    .clone()
                    .map(|effect| (reply.as_of, effect))
                    .into_iter()
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            })
        },
        |(date, _)| date.to_string(),
        move |sample, _| {
            card(
                view()
                    .gap_2()
                    .child(heading("资金赚钱效应"))
                    .child(
                        text(move || {
                            sample.with(|(_, effect)| {
                                format!(
                                    "收盘高于均价的股票占成交额 {:.2}%",
                                    effect.above_vwap_amount_pct
                                )
                            })
                        })
                        .text_size(px(15.0))
                        .text_color(INK),
                    )
                    .child(muted(move || {
                        sample.with(|(_, effect)| {
                            format!(
                                "加权均价偏离 {} · 上涨家数占比 {:.2}%",
                                format_percent(effect.weighted_gap_pct),
                                effect.rising_pct
                            )
                        })
                    }))
                    .child(muted(move || {
                        sample
                            .with(|(date, effect)| format!("{date} 收盘 · {} 只股票", effect.count))
                    })),
            )
        },
    )
}

fn describe(rules: SentimentRules) -> String {
    let [cool, flat, strong, hot] = rules.thresholds;
    format!(
        "日涨幅 ×{} · 开盘后 ×{} · 5 分钟 ×{} · 回撤 ×{}\n退潮 {cool} · 分化 {flat} · 强势 {strong} · 高潮 {hot}",
        rules.day, rules.since_open, rules.momentum, rules.drawdown
    )
}

fn generate(session: Session, editor: Editor) {
    let request = editor.request.get_untracked();
    let task = editor.task;
    editor.edit.set(None);
    session.act(task.busy, task.message, "正在生成修改方案…", async move {
        let server = session.server.get();
        let mut edit: SentimentEdit = server.post(EDITS, json!({"request":request})).await?;
        while edit.proposal.is_none() && edit.error.is_none() {
            timer(POLL).await;
            edit = server.get(&format!("{EDITS}/{}", edit.id)).await?;
        }
        if let Some(message) = edit.error {
            return Err(message);
        }
        editor.current.set(edit.current);
        editor.edit.set(Some(edit));
        Ok(String::new())
    });
}

fn apply(session: Session, state: State, current: SentimentRules, next: SentimentRules) {
    let editor = state.editor;
    let task = editor.task;
    session.act(task.busy, task.message, "正在应用参数…", async move {
        let server = session.server.get();
        let saved = server
            .post(RULES, json!({"current":current,"next":next}))
            .await?;
        editor.current.set(saved);
        editor.edit.set(None);
        editor.request.set(String::new());
        state
            .sentiment
            .set(Some(server.get("/screener/sentiment").await?));
        if state.sheet.get_untracked() == Sheet::Sentiment {
            state.sheet.set(Sheet::None);
        }
        Ok(String::new())
    });
}

pub(super) fn sheet(session: Session, state: State) -> impl IntoElement {
    let editor = state.editor;
    let task = editor.task;
    view().gap_4().child(title("调整情绪指标"))
        .child(card(view().gap_3().child(heading("当前参数"))
            .child(muted(move ||describe(editor.current.get())))
            .child(muted("以 50 分起算，前两项各限 ±20 分，5 分钟动量限 ±10 分，回撤最多扣 10 分。应用后对连接此服务的设备生效。"))
            .child(field(input().test_id("sentiment-request").multiline(true).min_h(px(60.0)).placeholder("例如：把回撤系数调到 8，强势起点改为 70 分")
                .value(move ||editor.request.get()).on_change(move |value:&str|editor.request.set(value.to_owned()))))
            .child(main_button("edit-sentiment","AI 生成修改方案",task.busy,move ||generate(session,editor)))
            .child(when(move ||task.busy.get(),move ||muted(move ||task.message.get())))
            .child(notice(task))))
        .child(each(move ||editor.edit.get().into_iter().collect::<Vec<_>>(),|edit|edit.id.to_string(),move |edit,_|{
            let edit=edit.get_untracked();
            let proposal=edit.proposal.expect("preview is ready");
            let next=proposal.rules;
            card(view().gap_3().child(heading("修改预览"))
                .child(muted(describe(next)))
                .child(text(proposal.reason).text_size(px(14.0)).text_color(INK))
                .child(text(move ||state.sentiment.with(|quote|{
                    let Some(index)=quote else {return String::new()};
                    let momentum=index.sentiment.as_ref().and_then(|item|item.change_5m_pct);
                    let evaluate=|rules:SentimentRules|rules.evaluate(index.change_pct,index.from_0930_pct,index.from_high_pct,momentum);
                    let old=evaluate(edit.current);
                    let new=evaluate(next);
                    format!("同一行情 · {} 分 {} → {} 分 {}",old.score,old.level,new.score,new.level)
                })).text_color(NAVY).text_size(px(15.0)))
                .child(main_button("apply-sentiment","应用修改",task.busy,move ||apply(session,state,edit.current,next))))
        }))
        .child(secondary("恢复默认参数",task.busy,move ||apply(session,state,editor.current.get_untracked(),SentimentRules::default())))
}
