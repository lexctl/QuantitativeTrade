use super::*;
use quant_core::watch::WatchAnalysis;

const PATH: &str = "/watchlist/analysis";
const DEFAULT_PROMPT: &str =
    "比较全部自选的涨跌幅、成交额和换手率，逐只简述强弱与风险，最后列出值得跟踪的标的和观察条件。";

#[derive(Clone, Copy)]
pub(super) struct Assistant {
    pub(super) open: Signal<bool>,
    prompt: Signal<String>,
    result: Signal<Option<WatchAnalysis>>,
    task: Task,
}

impl Assistant {
    pub(super) fn new() -> Self {
        Self {
            open: signal(false),
            prompt: signal(DEFAULT_PROMPT.to_owned()),
            result: signal(None),
            task: Task::new(),
        }
    }

    fn analyze(self, session: Session) {
        let task = self.task;
        let prompt = self.prompt.get_untracked();
        session.act(
            task.busy,
            task.message,
            "正在分析全部自选，可切换页面…",
            async move {
                if prompt.trim().is_empty() || prompt.trim().chars().count() > 2000 {
                    return Err("提示词请填写 1 到 2000 个字".into());
                }
                self.result.set(None);
                let server = session.server.get();
                let mut run: WatchAnalysis = server
                    .post(PATH, serde_json::json!({"prompt": prompt.trim()}))
                    .await?;
                while run.report.is_none() && run.error.is_none() {
                    timer(Duration::from_secs(1)).await;
                    run = server.get(&format!("{PATH}/{}", run.id)).await?;
                }
                if let Some(error) = run.error {
                    return Err(error);
                }
                self.result.set(Some(run));
                Ok(String::new())
            },
        );
    }
}

pub(super) fn panel(session: Session, state: State) -> impl IntoElement {
    let ai = state.analysis;
    let task = ai.task;
    card(
        view()
            .gap_2()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .child(heading("分析提示词"))
                    .child(view().flex_1())
                    .child(link_button(
                        "恢复默认",
                        NAVY,
                        "reset-watch-prompt",
                        task.busy,
                        move || {
                            ai.prompt.set(DEFAULT_PROMPT.to_owned());
                        },
                    )),
            )
            .child(field(
                input()
                    .test_id("watch-prompt")
                    .multiline(true)
                    .min_h(px(72.0))
                    .placeholder("输入分析要求，最多 2000 字")
                    .value(move || ai.prompt.get())
                    .on_change(move |value: &str| ai.prompt.set(value.to_owned())),
            ))
            .child(
                when(
                    move || session.health.with(|health| health.model.is_none()),
                    || muted("请先在电脑管理端配置 AI 模型"),
                )
                .otherwise(move || {
                    when(
                        move || state.watch_symbols.with(Vec::is_empty),
                        || muted("请先添加自选"),
                    )
                    .otherwise(move || {
                        view()
                            .gap_2()
                            .child(muted(move || {
                                format!(
                                    "全部自选 · {} 只 · 最新行情",
                                    state.watch_symbols.with(Vec::len)
                                )
                            }))
                            .child(primary("分析全部自选", task.busy, move || {
                                ai.analyze(session)
                            }))
                    })
                }),
            )
            .child(when(
                move || task.busy.get(),
                move || muted(move || task.message.get()),
            ))
            .child(notice(task))
            .child(each(
                move || ai.result.get().into_iter().collect::<Vec<_>>(),
                |run| run.id.to_string(),
                move |run, _| {
                    let report = run.get_untracked();
                    let count = report.symbols.len();
                    let coverage = count - report.missing.len();
                    let mut result = view().gap_2().child(divider()).child(muted(format!(
                        "{} · 行情覆盖 {coverage}/{count} 只",
                        report.model
                    )));
                    if !report.missing.is_empty() {
                        result =
                            result.child(muted(format!("缺少行情：{}", report.missing.join("、"))));
                    }
                    result
                        .child(when(
                            move || {
                                state
                                    .watch_symbols
                                    .with(|symbols| *symbols != report.symbols)
                            },
                            || muted("自选已变更，以下为变更前的分析。"),
                        ))
                        .child(
                            text(report.report.unwrap_or_default())
                                .text_color(INK)
                                .text_size(px(14.0)),
                        )
                },
            )),
    )
}
