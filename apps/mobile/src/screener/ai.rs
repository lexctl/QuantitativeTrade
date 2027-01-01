use crate::theme::{AMBER, INK, card, field, heading, muted, secondary, title};
use nsh_base::{button, input};
use nsh_core::prelude::*;
use quant_core::screener::{Screen, ScreenDraft};
use serde_json::json;

use super::{
    KINDS, POLL, Session, Sheet, State, Task, apply, describe, direction, info, kind_index,
    main_button, notice,
};

const PATH: &str = "/screener/drafts";
const DEFAULT_REQUEST: &str = "结合收盘行情分析当前条件，在此基础上筛选流动性充足、趋势向好且波动适中的标的，说明阈值依据和失效条件。";

#[derive(Clone, Copy)]
pub(super) struct Assistant {
    idea: Signal<String>,
    preview: Signal<Option<ScreenDraft>>,
    saved: Signal<Vec<ScreenDraft>>,
    generation: Task,
    library: Task,
}

impl Assistant {
    pub(super) fn new() -> Self {
        Self {
            idea: signal(String::new()),
            preview: signal(None),
            saved: signal(Vec::new()),
            generation: Task::new(),
            library: Task::new(),
        }
    }
}

pub(super) fn open(session: Session, state: State) {
    state.sheet.set(Sheet::Ai);
    let ai = state.ai;
    let task = ai.library;
    session.act(task.busy, task.message, "读取策略中…", async move {
        ai.saved.set(session.server.get().get(PATH).await?);
        Ok(String::new())
    });
}

fn generate(session: Session, state: State, current: Screen) {
    let ai = state.ai;
    let task = ai.generation;
    let idea = ai.idea.get_untracked();
    let request = if idea.trim().is_empty() {
        DEFAULT_REQUEST
    } else {
        idea.trim()
    };
    let body = json!({"request": request, "current": current});
    session.act(
        task.busy,
        task.message,
        "正在分析收盘行情，可先返回选股页…",
        async move {
            let server = session.server.get();
            let mut draft: ScreenDraft = server.post(PATH, body).await?;
            while draft.status == "running" {
                timer(POLL).await;
                draft = server.get(&format!("{PATH}/{}", draft.id)).await?;
            }
            if draft.plan.is_none() {
                return Err(draft
                    .error
                    .unwrap_or_else(|| "未生成选股策略，请重试".into()));
            }
            ai.preview.set(Some(draft));
            Ok(String::new())
        },
    );
}

fn save(session: Session, ai: Assistant, id: i64, saved: bool) {
    let task = ai.library;
    session.act(task.busy, task.message, "更新中…", async move {
        let draft: ScreenDraft = session
            .server
            .get()
            .post(&format!("{PATH}/{id}"), json!({"saved": saved}))
            .await?;
        ai.saved.update(|list| {
            list.retain(|item| item.id != id);
            if draft.saved {
                list.insert(0, draft.clone());
            }
        });
        if ai
            .preview
            .with_untracked(|item| item.as_ref().is_some_and(|item| item.id == id))
        {
            ai.preview.set(Some(draft));
        }
        Ok(String::new())
    });
}

fn summary(screen: &Screen) -> String {
    let mut parts = vec![KINDS[kind_index(screen.kind)].to_owned()];
    parts.extend(screen.ranges.iter().map(describe));
    parts.push(format!(
        "按{}{}",
        info(screen.sort).name,
        direction(screen.ascending)
    ));
    parts.join(" · ")
}

pub(super) fn sheet(session: Session, state: State) -> impl IntoElement {
    let ai = state.ai;
    let task = ai.generation;
    view()
        .gap_4()
        .child(title("AI 选股"))
        .child(card(
            view()
                .gap_3()
                .child(heading("选股偏好"))
                .child(muted(move || {
                    format!("当前范围与条件 · {}", state.screen.with(summary))
                }))
                .child(field(
                    input()
                        .test_id("screen-idea")
                        .multiline(true)
                        .min_h(px(72.0))
                        .placeholder("例如：只看股票，成交额至少 5 亿，靠近 20 日均线")
                        .value(move || ai.idea.get())
                        .on_change(move |value: &str| ai.idea.set(value.to_owned())),
                ))
                .child(muted("留空按当前条件分析流动性、趋势和波动。"))
                .child(main_button(
                    "generate-screen",
                    "分析并生成策略",
                    task.busy,
                    move || generate(session, state, state.screen.get_untracked()),
                ))
                .child(when(
                    move || task.busy.get(),
                    move || muted(move || task.message.get()),
                ))
                .child(notice(task)),
        ))
        .child(notice(ai.library))
        .child(each(
            move || ai.preview.get().into_iter().collect::<Vec<_>>(),
            |draft| format!("{}-{}", draft.id, draft.saved),
            move |draft, _| preview(session, state, draft.get_untracked()),
        ))
        .child(when(
            move || ai.saved.with(|list| !list.is_empty()),
            move || {
                card(
                    view()
                        .gap_2()
                        .child(heading("已保存的选股策略"))
                        .child(each(
                            move || ai.saved.get(),
                            |draft| draft.id.to_string(),
                            move |draft, _| {
                                button()
                                    .min_h(px(48.0))
                                    .justify_center()
                                    .on_press(move || {
                                        let item = draft.get_untracked();
                                        ai.idea.set(item.request.clone());
                                        ai.preview.set(Some(item));
                                    })
                                    .child(
                                        text(move || {
                                            draft.with(|item| {
                                                item.plan
                                                    .as_ref()
                                                    .map(|plan| plan.name.clone())
                                                    .unwrap_or_default()
                                            })
                                        })
                                        .text_size(px(15.0))
                                        .text_color(INK),
                                    )
                                    .child(muted(move || {
                                        draft.with(|item| format!("{} · 查看策略", item.as_of))
                                    }))
                            },
                        )),
                )
            },
        ))
}

fn preview(session: Session, state: State, draft: ScreenDraft) -> impl IntoElement {
    let ai = state.ai;
    let plan = draft.plan.expect("only completed plans are previewed");
    let id = draft.id;
    let saved = draft.saved;
    let screen = plan.screen;
    let current = screen.clone();
    card(
        view()
            .gap_3()
            .child(
                text(plan.name)
                    .text_size(px(18.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(INK),
            )
            .child(muted(format!(
                "{} · {} · 当日命中 {} 只",
                draft.as_of, draft.model, plan.matches
            )))
            .child(muted(draft.request))
            .child(
                text(plan.analysis)
                    .text_size(px(14.0))
                    .line_height(px(21.0))
                    .text_color(INK),
            )
            .child(
                text(summary(&screen))
                    .text_size(px(14.0))
                    .line_height(px(21.0))
                    .text_color(INK),
            )
            .child(
                text(format!("风险 · {}", plan.risk))
                    .text_size(px(13.0))
                    .text_color(AMBER),
            )
            .child(secondary(
                "按输入要求修改此方案",
                ai.generation.busy,
                move || generate(session, state, current.clone()),
            ))
            .child(main_button(
                "apply-screen",
                "按最新数据筛选",
                state.idle,
                move || apply(session, state, screen.clone()),
            ))
            .child(secondary(
                if saved {
                    "取消保存"
                } else {
                    "保存策略"
                },
                ai.library.busy,
                move || save(session, ai, id, !saved),
            )),
    )
}
