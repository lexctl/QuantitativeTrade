//! 我的策略: saved strategies, writing one with the model or from a template,
//! then backtesting and saving it.

mod result;

use std::time::Duration;

use crate::theme::{
    AMBER, INK, LINE, NAVY, SELECTED, MUTED, RAISED, card, field, heading, icon, muted, paint,
    self, primary, secondary,
};
use nsh_base::{button, input};
use nsh_core::prelude::*;
use quant_core::strategy::{Param, StrategySpec, explain};

use crate::{
    home::Session,
    server::{Explained, Instrument, Report, Saved, Server},
};

/// Ideas to start from; tapping one fills the box.
const EXAMPLES: [&str; 3] = [
    "5 日均线上穿 20 日均线买入，下穿卖出",
    "MACD 金叉买入，死叉卖出",
    "RSI 低于 30 买入，高于 70 卖出",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    /// The saved strategies, and the way to write a new one.
    Saved,
    /// Choose the security, then describe the idea or pick a template.
    New,
    /// The strategy itself.
    Strategy,
    /// The backtest of the strategy.
    Result,
}

/// The strategy on screen; `id` and `version` once it has been saved.
#[derive(Debug, Clone, PartialEq)]
struct Current {
    id: Option<i64>,
    version: Option<i64>,
    rules: Vec<String>,
    spec: StrategySpec,
    /// The spec as last saved or opened: any other change is unsaved.
    saved: Option<StrategySpec>,
}

impl Current {
    fn unsaved(&self) -> bool {
        self.saved.as_ref() != Some(&self.spec)
    }
}

/// A backtest and the strategy and starting cash it was run for.
#[derive(Debug, Clone, PartialEq)]
struct Outcome {
    spec: StrategySpec,
    cash: String,
    report: Report,
}

/// Kept while other tabs are open: everything is here that async work writes,
/// because the page and its signals go when another tab is chosen.
#[derive(Clone, Copy)]
pub struct State {
    screen: Signal<Screen>,
    /// The one scroll view; each screen starts at its top.
    scroll: ElementRef,
    /// Where Back goes from the strategy on screen.
    from: Signal<Screen>,
    /// Asks before leaving a strategy with unsaved changes.
    asking: Signal<bool>,
    current: Signal<Option<Current>>,
    outcome: Signal<Option<Outcome>>,
    /// Counts what the user started; a slow answer for something since
    /// replaced is dropped.
    flow: Signal<u64>,
    // The saved strategies.
    saved: Signal<Option<Vec<Saved>>>,
    busy_list: Signal<bool>,
    list_msg: Signal<String>,
    // Choosing a security and describing the idea.
    taken: Signal<Option<Instrument>>,
    pick: Signal<Option<Instrument>>,
    query: Signal<String>,
    found: Signal<Vec<Instrument>>,
    busy_search: Signal<bool>,
    search_msg: Signal<String>,
    templates: Signal<Vec<Explained>>,
    busy_templates: Signal<bool>,
    template_msg: Signal<String>,
    idea: Signal<String>,
    busy_ai: Signal<bool>,
    ai_msg: Signal<String>,
    // Working on the strategy.
    revise: Signal<String>,
    busy_revise: Signal<bool>,
    revise_msg: Signal<String>,
    cash: Signal<String>,
    busy_backtest: Signal<bool>,
    backtest_msg: Signal<String>,
    busy_save: Signal<bool>,
    save_msg: Signal<String>,
    all_trades: Signal<bool>,
    all_skipped: Signal<bool>,
}

impl State {
    pub fn new() -> Self {
        Self {
            screen: signal(Screen::Saved),
            scroll: element_ref(),
            from: signal(Screen::Saved),
            asking: signal(false),
            current: signal(None),
            outcome: signal(None),
            flow: signal(0_u64),
            saved: signal(None),
            busy_list: signal(false),
            list_msg: signal(String::new()),
            taken: signal(None),
            pick: signal(None),
            query: signal(String::new()),
            found: signal(Vec::new()),
            busy_search: signal(false),
            search_msg: signal(String::new()),
            templates: signal(Vec::new()),
            busy_templates: signal(false),
            template_msg: signal(String::new()),
            idea: signal(String::new()),
            busy_ai: signal(false),
            ai_msg: signal(String::new()),
            revise: signal(String::new()),
            busy_revise: signal(false),
            revise_msg: signal(String::new()),
            cash: signal("100000".to_owned()),
            busy_backtest: signal(false),
            backtest_msg: signal(String::new()),
            busy_save: signal(false),
            save_msg: signal(String::new()),
            all_trades: signal(false),
            all_skipped: signal(false),
        }
    }
}

pub fn page(session: Session, state: State) -> impl IntoElement {
    // "用它写策略" on the market page hands over a security: start a new
    // strategy with it already chosen.
    if let Some(instrument) = session.symbol.get_untracked()
        && state
            .taken
            .with_untracked(|taken| taken.as_ref().map(|t| t.symbol.clone()))
            != Some(instrument.symbol.clone())
    {
        state.taken.set(Some(instrument.clone()));
        start_new(session, state, Some(instrument));
    }
    // The saved list is read again whenever its screen comes up.
    effect(move || {
        if state.screen.get() == Screen::Saved {
            load_saved(session, state);
        }
    });
    // However the screen before was scrolled, the next one starts at the top.
    effect(move || {
        let _ = state.screen.get();
        state
            .scroll
            .scroll_to(point(Points(0.0), Points(0.0)), false);
    });
    let idle = signal(false);
    let content = scroll()
        .flex_1()
        .element_ref(&state.scroll)
        .child(when(
            move || state.screen.get() == Screen::Saved,
            move || view().px_4().py_3().child(saved_card(session, state)),
        ))
        .child(when(
            move || state.screen.get() == Screen::New,
            move || new_screen(session, state),
        ))
        .child(when(
            move || state.screen.get() == Screen::Strategy,
            move || strategy_screen(session, state),
        ))
        .child(when(
            move || state.screen.get() == Screen::Result,
            move || result::screen(state, session.wide),
        ));
    view()
        .flex_1()
        .child(when(
            move || state.screen.get() == Screen::Saved,
            move || {
                theme::header(
                    "我的策略",
                    theme::header_primary("新建策略", idle, move || start_new(session, state, None)),
                )
            },
        ))
        .child(when(
            move || state.screen.get() == Screen::New,
            move || theme::header("新建策略", back_button(state, "我的策略")),
        ))
        .child(when(
            move || state.screen.get() == Screen::Strategy,
            move || strategy_header(state),
        ))
        .child(when(
            move || state.screen.get() == Screen::Result,
            move || theme::header("回测结果", back_button(state, "策略")),
        ))
        .child(content)
}

// --- Nodes shared with `result` ---

fn divider() -> impl IntoElement {
    view().h(px(1.0)).bg(LINE)
}

/// A small label such as "未保存": text in `color` on `fill`.
fn tag(label: impl IntoReactive<SharedString>, color: Rgba, fill: Rgba) -> impl IntoElement {
    view().px_2().py(px(3.0)).rounded(px(6.0)).bg(fill).child(
        text(label)
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .tabular_nums()
            .text_color(color),
    )
}

/// Working messages end with an ellipsis; a save that went through is good news.
fn tone(text: &str) -> Rgba {
    if text.ends_with('…') || text.starts_with("已保存") {
        NAVY
    } else if text == "没有找到" {
        MUTED
    } else {
        AMBER
    }
}

/// `msg` when it is not empty, in the color `color` picks for it.
fn note(msg: Signal<String>, color: impl Fn(&str) -> Rgba + Copy + 'static) -> impl IntoElement {
    when(
        move || msg.with(|text| !text.is_empty()),
        move || {
            text(move || SharedString::from(msg.get()))
                .text_size(px(13.0))
                .line_height(px(19.0))
                .text_color(move || paint(color(&msg.get())))
        },
    )
}

/// A long wait: that it is going on, that it may take minutes, and that
/// leaving the tab is fine.
fn working_box(msg: Signal<String>) -> impl IntoElement {
    view()
        .p_3()
        .gap_1()
        .rounded(px(10.0))
        .bg(NAVY.alpha(0.10))
        .child(
            text(move || SharedString::from(msg.get()))
                .text_size(px(14.0))
                .line_height(px(21.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(NAVY),
        )
        .child(muted("可以先切换别的页，回来就能看到结果。"))
}

/// A 44 pt row that only reads as a mint word.
fn link_button(
    id: &'static str,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(id)
        .h(px(44.0))
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .active(|s| s.opacity(0.8))
        .on_press(move || on_press())
        .child(
            text(label)
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(NAVY),
        )
}

fn has_model(session: Session) -> bool {
    session.health.with(|health| health.model.is_some())
}

fn is_unsaved(state: State) -> bool {
    state
        .current
        .with(|current| current.as_ref().is_some_and(Current::unsaved))
}

fn back_button(state: State, label: &'static str) -> impl IntoElement {
    button()
        .test_id("back")
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .h(px(30.0))
        .px_2()
        .on_press(move || go_back(state))
        .child(icon::icon(icon::BACK, 18.0, paint(theme::CARD)))
        .child(text(label).text_size(px(13.0)).text_color(theme::CARD))
}

// --- 我的策略: the saved list ---

fn saved_card(session: Session, state: State) -> impl IntoElement {
    let idle = signal(false);
    card(
        view()
            .gap_1()
            .child(when(
                move || {
                    state
                        .saved
                        .with(|saved| saved.as_ref().is_some_and(|list| !list.is_empty()))
                },
                move || saved_rows(session, state),
            ))
            .child(when(
                move || {
                    state
                        .saved
                        .with(|saved| saved.as_ref().is_some_and(Vec::is_empty))
                },
                empty_saved,
            ))
            .child(when(
                move || state.saved.with(Option::is_none) && state.list_msg.with(String::is_empty),
                || view().py(px(12.0)).items_center().child(muted("读取中…")),
            ))
            .child(when(
                move || {
                    state
                        .list_msg
                        .with(|text| !text.is_empty() && !text.ends_with('…'))
                },
                move || {
                    view()
                        .py(px(8.0))
                        .gap_3()
                        .items_center()
                        .child(note(state.list_msg, tone))
                        .child(when(
                            move || state.saved.with(Option::is_none),
                            move || secondary("重试", idle, move || load_saved(session, state)),
                        ))
                },
            )),
    )
}

fn empty_saved() -> impl IntoElement {
    view()
        .py(px(24.0))
        .items_center()
        .gap_2()
        .child(
            text("还没有保存的策略")
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(INK),
        )
        .child(muted("让 AI 写一个，或者从模板开始"))
}

fn strategy_row_press(
    session: Session,
    pending: Signal<u64>,
    instrument: impl Fn() -> Instrument,
    select: impl Fn() + Copy + 'static,
) -> impl Fn(&PressEvent) {
    move |event| {
        let ticket = pending.get_untracked() + 1;
        pending.set(ticket);
        if event.clicks == 2 {
            crate::market::open(session, session.market, instrument());
        } else if event.clicks == 0 {
            select();
        } else {
            spawn(async move {
                timer(Duration::from_millis(500)).await;
                if pending.get_untracked() == ticket {
                    select();
                }
            });
        }
    }
}

fn saved_rows(session: Session, state: State) -> impl IntoElement {
    let pending = signal(0);
    let confirming = signal(None::<i64>);
    let sort = crate::sorting::Sort::new();
    view().child(sort.headings(&[("策略名称", false), ("股票代码", false), ("版本", true)])).child(each(
        move || {
            let saved = state.saved.with(|saved| saved.clone().unwrap_or_default());
            sort.apply(saved, |order, left, right| match order.column {
                0 => order.cmp(&left.spec.name, &right.spec.name),
                1 => order.cmp(&left.spec.symbol, &right.spec.symbol),
                _ => order.cmp(&left.version, &right.version),
            })
        },
        |item: &Saved| item.id,
        move |item, index| {
            let saved = item.get();
            let detail = format!("{} · 第 {} 版", saved.spec.symbol, saved.version);
            let chosen = saved.spec.name.clone();
            let id = format!("saved-{}", saved.id);
            let strategy_id = saved.id;
            let open = view()
                .role(AccessibilityRole::Button)
                .test_id(&id)
                .flex_1()
                .flex_row()
                .items_center()
                .gap_3()
                .py(px(12.0))
                .on_press(strategy_row_press(
                    session,
                    pending,
                    move || {
                        let symbol = item.with_untracked(|saved| saved.spec.symbol.clone());
                        Instrument { name: symbol.clone(), symbol }
                    },
                    move || open_saved(state, item.get_untracked()),
                ))
                .child(
                    view()
                        .flex_1()
                        .gap(px(2.0))
                        .child(
                            text(chosen)
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(INK)
                                .truncate(),
                        )
                        .child(
                            text(detail)
                                .text_size(px(13.0))
                                .text_color(MUTED)
                                .tabular_nums(),
                        ),
                )
                .child(icon::icon(icon::FORWARD, 16.0, paint(MUTED)));
            let remove = button()
                .test_id(&format!("delete-{strategy_id}"))
                .p_2()
                .child(text("删除").text_color(crate::theme::RISE))
                .on_press(move || {
                    pending.update(|ticket| *ticket += 1);
                    confirming.set(Some(strategy_id));
                });
            view()
                .when(index.get() > 0, |row| {
                    row.border_t(px(1.0)).border_color(LINE)
                })
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(open)
                        .child(remove),
                )
                .child(when(
                    move || confirming.get() == Some(strategy_id),
                    move || {
                        view()
                            .gap_2()
                            .pb(px(12.0))
                            .child(muted("删除此策略并停止提醒？历史信号和复盘会保留。"))
                            .child(
                                view()
                                    .flex_row()
                                    .gap_2()
                                    .child(secondary("取消", state.busy_list, move || {
                                        confirming.set(None)
                                    }))
                                    .child(primary("确认删除", state.busy_list, move || {
                                        session.act(
                                            state.busy_list,
                                            state.list_msg,
                                            "删除中…",
                                            async move {
                                                session
                                                    .server
                                                    .get()
                                                    .delete_strategy(strategy_id)
                                                    .await?;
                                                state.saved.update(|saved| {
                                                    if let Some(list) = saved {
                                                        list.retain(|entry| {
                                                            entry.id != strategy_id
                                                        });
                                                    }
                                                });
                                                Ok(String::new())
                                            },
                                        );
                                    })),
                            )
                    },
                ))
        },
    ))
}

// --- 新建策略: security, idea and templates ---

fn new_screen(session: Session, state: State) -> impl IntoElement {
    view()
        .px_4()
        .py_3()
        .gap_3()
        .child(crate::home::columns(
            session.wide,
            security_card(session, state),
            when(move || has_model(session), move || ai_card(session, state))
                .otherwise(no_model_card),
        ))
        .child(when(
            move || state.pick.with(Option::is_some),
            move || templates_card(state),
        ))
}

fn security_card(session: Session, state: State) -> impl IntoElement {
    card(
        view()
            .gap_3()
            .child(heading("标的"))
            .child(when(
                move || state.pick.with(Option::is_none),
                move || search_part(session, state),
            ))
            .child(when(
                move || state.pick.with(Option::is_some),
                move || picked_part(state),
            )),
    )
}

fn search_part(session: Session, state: State) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    let pending = signal(0);
    view()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view().flex_1().child(field(
                        input()
                            .test_id("query")
                            .placeholder("代码或名称，如 510300")
                            .auto_correct(false)
                            .value(move || state.query.get())
                            .on_change(move |text: &str| state.query.set(text.to_owned()))
                            .on_submit(move |_: &str| search(session, state)),
                    )),
                )
                .child(view().child(secondary("搜索", state.busy_search, move || {
                    search(session, state)
                }))),
        )
        .child(note(state.search_msg, tone))
        .child(when(
            move || state.found.with(|rows| !rows.is_empty()),
            move || sort.headings(&[("代码", false), ("名称", false)]),
        ))
        .child(each(
            move || sort.apply(state.found.get(), |order, left, right| match order.column {
                0 => order.cmp(&left.symbol, &right.symbol),
                _ => order.cmp(&left.name, &right.name),
            }),
            |item: &Instrument| item.symbol.clone(),
            move |item, index| {
                let instrument = item.get();
                let name = instrument.name.clone();
                let id = format!("result-{}", instrument.symbol);
                view()
                    .role(AccessibilityRole::Button)
                    .test_id(&id)
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .py(px(12.0))
                    .when(index.get() > 0, |row| {
                        row.border_t(px(1.0)).border_color(LINE)
                    })
                    .on_press(strategy_row_press(
                        session,
                        pending,
                        move || item.get_untracked(),
                        move || choose(session, state, item.get_untracked()),
                    ))
                    .child(
                        view()
                            .flex_1()
                            .gap(px(2.0))
                            .child(
                                text(instrument.symbol)
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .tabular_nums()
                                    .text_color(INK),
                            )
                            .child(text(name).text_size(px(13.0)).text_color(MUTED).truncate()),
                    )
                    .child(icon::icon(icon::FORWARD, 16.0, paint(MUTED)))
            },
        ))
}

fn picked_part(state: State) -> impl IntoElement {
    let idle = signal(false);
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(
                    text(move || {
                        SharedString::from(state.pick.with(|pick| {
                            pick.as_ref()
                                .map(|pick| {
                                    if pick.name.is_empty() {
                                        pick.symbol.clone()
                                    } else {
                                        pick.name.clone()
                                    }
                                })
                                .unwrap_or_default()
                        }))
                    })
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(INK)
                    .truncate(),
                )
                .child(when(
                    move || {
                        state
                            .pick
                            .with(|pick| pick.as_ref().is_some_and(|p| !p.name.is_empty()))
                    },
                    move || {
                        text(move || {
                            SharedString::from(state.pick.with(|pick| {
                                pick.as_ref().map(|p| p.symbol.clone()).unwrap_or_default()
                            }))
                        })
                        .text_size(px(13.0))
                        .text_color(MUTED)
                        .tabular_nums()
                    },
                )),
        )
        .child(secondary("更换", idle, move || {
            state.pick.set(None);
            state.templates.set(Vec::new());
            state.template_msg.set(String::new());
        }))
}

fn idea_chip(label: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .h(px(44.0))
        .px_3()
        .items_center()
        .justify_center()
        .rounded(px(22.0))
        .bg(RAISED)
        .active(|s| s.opacity(0.8))
        .on_press(move || on_press())
        .child(text(label).text_size(px(13.0)).text_color(INK))
}

fn ai_card(session: Session, state: State) -> impl IntoElement {
    let mut chips = view().flex_row().flex_wrap().gap_2();
    for example in EXAMPLES {
        chips = chips.child(idea_chip(example, move || {
            state.idea.set(example.to_owned())
        }));
    }
    card(
        view()
            .gap_3()
            .child(heading("描述你的想法"))
            .child(muted("用一句话说清怎么买卖，AI 会写成能回测的规则。"))
            .child(field(
                input()
                    .test_id("idea")
                    .placeholder("例如：5 日均线上穿 20 日均线买入，下穿卖出，亏损 5% 止损")
                    .multiline(true)
                    .min_h(px(76.0))
                    .value(move || state.idea.get())
                    .on_change(move |text: &str| state.idea.set(text.to_owned())),
            ))
            .child(chips)
            .child(primary("让 AI 生成策略", state.busy_ai, move || {
                generate(session, state)
            }))
            .child(when(
                move || state.busy_ai.get(),
                move || working_box(state.ai_msg),
            ))
            .child(when(
                move || !state.busy_ai.get(),
                move || note(state.ai_msg, tone),
            )),
    )
}

fn no_model_card() -> impl IntoElement {
    card(
        view()
            .gap_1()
            .child(
                text("服务端还没有配置 AI 模型")
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(AMBER),
            )
            .child(muted(
                "在电脑的管理端里配置后，就能让 AI 写策略。现在可以先用下面的模板。",
            )),
    )
}

fn templates_card(state: State) -> impl IntoElement {
    card(
        view()
            .gap_2()
            .child(heading("从模板开始"))
            .child(muted("选一个现成的规则，保存前可以先回测。"))
            .child(each(
                move || state.templates.get(),
                |template: &Explained| template.spec.name.clone(),
                move |item, index| {
                    let template = item.get();
                    let summary = template.rules.first().cloned().unwrap_or_default();
                    let chosen = template.clone();
                    let position = index.get();
                    let id = format!("template-{position}");
                    button()
                        .test_id(&id)
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .py(px(12.0))
                        .when(position > 0, |row| row.border_t(px(1.0)).border_color(LINE))
                        .on_press(move || use_template(state, chosen.clone()))
                        .child(
                            view()
                                .flex_1()
                                .gap(px(2.0))
                                .child(
                                    text(template.spec.name.clone())
                                        .text_size(px(16.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(INK),
                                )
                                .child(
                                    text(summary)
                                        .text_size(px(13.0))
                                        .text_color(MUTED)
                                        .truncate(),
                                ),
                        )
                        .child(icon::icon(icon::FORWARD, 16.0, paint(MUTED)))
                },
            ))
            .child(when(
                move || state.templates.with(Vec::is_empty),
                move || {
                    view()
                        .py(px(4.0))
                        .child(note(state.template_msg, tone))
                        .child(when(
                            move || state.template_msg.with(String::is_empty),
                            || muted("这个标的暂时没有模板"),
                        ))
                },
            )),
    )
}

// --- The strategy: rules, parameters, a change and the cash ---

fn strategy_header(state: State) -> impl IntoElement {
    let back = if state.from.get_untracked() == Screen::Saved {
        "我的策略"
    } else {
        "新建策略"
    };
    let name = move || {
        state.current.with(|current| {
            current.as_ref().map(|item| item.spec.name.clone()).unwrap_or_default()
        })
    };
    let actions = view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(when(
            move || is_unsaved(state),
            || tag("未保存", INK, theme::GOLD),
        ).otherwise(move || {
            tag(
                move || state.current.with(|current| {
                    current.as_ref().and_then(|item| item.version)
                        .map(|version| format!("第 {version} 版"))
                        .unwrap_or_default()
                }),
                NAVY,
                SELECTED,
            )
        }))
        .child(back_button(state, back));
    theme::header(name, actions)
}

fn strategy_screen(session: Session, state: State) -> impl IntoElement {
    view()
        .px_4()
        .py_3()
        .gap_3()
        .child(when(
            move || state.asking.get(),
            move || confirm_leave(state),
        ))
        .child(when(
            move || state.current.with(Option::is_some),
            move || strategy_body(session, state),
        ))
}

fn confirm_leave(state: State) -> impl IntoElement {
    let idle = signal(false);
    view()
        .p_3()
        .gap_3()
        .rounded(px(12.0))
        .bg(AMBER.alpha(0.14))
        .child(
            text("策略还没有保存")
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(AMBER),
        )
        .child(
            text("离开后，这次的修改会丢失。")
                .text_size(px(13.0))
                .text_color(INK),
        )
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(view().flex_1().child(primary("继续编辑", idle, move || {
                    state.asking.set(false)
                })))
                .child(
                    view()
                        .flex_1()
                        .child(danger_button("不保存，离开", move || leave(state))),
                ),
        )
}

fn strategy_body(session: Session, state: State) -> impl IntoElement {
    view()
        .gap_4()
        .child(
            text(move || {
                SharedString::from(state.current.with(|current| {
                    let Some(current) = current else {
                        return String::new();
                    };
                    let symbol = &current.spec.symbol;
                    let name = state.pick.with(|pick| {
                        pick.as_ref()
                            .filter(|p| &p.symbol == symbol && !p.name.is_empty())
                            .map(|p| p.name.clone())
                    });
                    match name {
                        Some(name) => format!("{name} · {symbol}"),
                        None => symbol.clone(),
                    }
                }))
            })
            .text_size(px(14.0))
            .text_color(MUTED)
            .tabular_nums(),
        )
        .child(when(
            move || session.health.with(|health| health.minute_alerts) && !is_unsaved(state),
            move || {
                session.alerts.settings(session, move || {
                    state.current.with(|current| {
                        let current = current.as_ref()?;
                        Some((current.id?, current.version?))
                    })
                })
            },
        ))
        .child(crate::home::columns(
            session.wide,
            view()
                .gap_4()
                .child(rules_card(state))
                .child(params_card(state)),
            view()
                .gap_4()
                .child(revise_card(session, state))
                .child(actions_card(session, state)),
        ))
}

fn rules_card(state: State) -> impl IntoElement {
    card(view().gap_3().child(heading("规则")).child(each(
        move || {
            state.current.with(|current| {
                current
                    .as_ref()
                    .map(|c| c.rules.clone())
                    .unwrap_or_default()
            })
        },
        |rule: &String| rule.clone(),
        |rule, _| rule_line(rule.get()),
    )))
}

/// A rule as a muted label ("买入：") and its words in ink.
fn rule_line(rule: String) -> impl IntoElement {
    let (label, body) = match rule.split_once('：') {
        Some((label, body)) => (format!("{label}："), body.to_owned()),
        None => (String::new(), rule),
    };
    text(label)
        .text_size(px(15.0))
        .line_height(px(23.0))
        .text_color(MUTED)
        .child(text(body).text_color(INK))
}

fn number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{}", (value * 1e4).round() / 1e4)
    }
}

fn params_card(state: State) -> impl IntoElement {
    card(
        view()
            .gap_1()
            .child(heading("参数"))
            .child(each(
                move || {
                    state.current.with(|current| {
                        current
                            .as_ref()
                            .map(|c| c.spec.params.clone())
                            .unwrap_or_default()
                    })
                },
                |param: &Param| param.name.clone(),
                |param, index| {
                    let param = param.get();
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .py(px(10.0))
                        .when(index.get() > 0, |row| {
                            row.border_t(px(1.0)).border_color(LINE)
                        })
                        .child(
                            view()
                                .flex_1()
                                .gap(px(2.0))
                                .child(text(param.name.clone()).text_size(px(14.0)).text_color(INK))
                                .child(
                                    text(format!(
                                        "范围 {} – {}",
                                        number(param.min),
                                        number(param.max)
                                    ))
                                    .text_size(px(12.0))
                                    .text_color(MUTED)
                                    .tabular_nums(),
                                ),
                        )
                        .child(
                            text(number(param.default))
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .text_color(INK),
                        )
                },
            ))
            .child(when(
                move || {
                    state
                        .current
                        .with(|current| current.as_ref().is_some_and(|c| c.spec.params.is_empty()))
                },
                || view().py(px(8.0)).child(muted("这个策略没有可调参数")),
            )),
    )
}

fn revise_card(session: Session, state: State) -> impl IntoElement {
    card(
        view()
            .gap_3()
            .child(heading("让 AI 修改"))
            .child(when(
                move || has_model(session),
                move || {
                    view()
                        .gap_3()
                        .child(field(
                            input()
                                .test_id("revise")
                                .placeholder("例如：亏损 5% 止损，或把快线改成 10 日")
                                .auto_correct(false)
                                .value(move || state.revise.get())
                                .on_change(move |text: &str| state.revise.set(text.to_owned()))
                                .on_submit(move |_: &str| revise(session, state)),
                        ))
                        .child(secondary("请 AI 修改", state.busy_revise, move || {
                            revise(session, state)
                        }))
                        .child(when(
                            move || state.busy_revise.get(),
                            move || working_box(state.revise_msg),
                        ))
                        .child(when(
                            move || !state.busy_revise.get(),
                            move || note(state.revise_msg, tone),
                        ))
                },
            ))
            .child(when(
                move || !has_model(session),
                || muted("服务端还没有配置 AI 模型，在电脑的管理端里配置后可以在这里修改。"),
            )),
    )
}

fn actions_card(session: Session, state: State) -> impl IntoElement {
    card(
        view()
            .gap_3()
            .child(
                view()
                    .gap_1()
                    .child(text("起始资金（元）").text_size(px(13.0)).text_color(MUTED))
                    .child(field(
                        input()
                            .test_id("cash")
                            .placeholder("100000")
                            .keyboard_type(KeyboardType::Numeric)
                            .auto_correct(false)
                            .value(move || state.cash.get())
                            .on_change(move |text: &str| state.cash.set(text.to_owned())),
                    )),
            )
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(
                        view()
                            .flex_1()
                            .child(secondary("保存", state.busy_save, move || {
                                save(session, state)
                            })),
                    )
                    .child(view().flex_1().child(primary(
                        "运行回测",
                        state.busy_backtest,
                        move || backtest(session, state),
                    ))),
            )
            .child(when(
                move || outcome_matches(state),
                move || {
                    view().child(link_button(
                        "open-result",
                        "查看回测结果",
                        move || state.screen.set(Screen::Result),
                    ))
                },
            ))
            .child(note(state.backtest_msg, tone))
            .child(note(state.save_msg, tone)),
    )
}

fn outcome_matches(state: State) -> bool {
    let cash = state.cash.get();
    let current = state.current.get();
    state
        .outcome
        .with(|outcome| match (outcome.as_ref(), current.as_ref()) {
            (Some(outcome), Some(current)) => {
                current.spec == outcome.spec && cash.trim() == outcome.cash
            }
            _ => false,
        })
}

/// Looks like a secondary button, in the color of a loss: for leaving
/// without saving.
fn danger_button(label: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .h(px(44.0))
        .px_4()
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .bg(RAISED)
        .active(|s| s.opacity(0.8))
        .on_press(move || on_press())
        .child(
            text(label)
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(AMBER),
        )
}

// --- Work ---

fn load_saved(session: Session, state: State) {
    session.act(state.busy_list, state.list_msg, "读取中…", async move {
        let list = session.server.get().strategies().await?;
        state.saved.set(Some(list));
        Ok(String::new())
    });
}

/// Goes to the new-strategy screen, with `instrument` already chosen.
fn start_new(session: Session, state: State, instrument: Option<Instrument>) {
    state.flow.update(|flow| *flow += 1);
    state.query.set(String::new());
    state.found.set(Vec::new());
    state.search_msg.set(String::new());
    state.idea.set(String::new());
    state.ai_msg.set(String::new());
    state.templates.set(Vec::new());
    state.template_msg.set(String::new());
    state.pick.set(instrument.clone());
    state.asking.set(false);
    state.screen.set(Screen::New);
    if instrument.is_some() {
        load_templates(session, state);
    }
}

fn search(session: Session, state: State) {
    let query = state.query.get_untracked().trim().to_owned();
    if query.is_empty() {
        state.search_msg.set("请输入代码或名称".to_owned());
        return;
    }
    if state.busy_search.get_untracked() {
        return;
    }
    state.found.set(Vec::new());
    session.act(state.busy_search, state.search_msg, "搜索中…", async move {
        let list = session.server.get().search(&query).await?;
        let empty = list.is_empty();
        state.found.set(list);
        Ok(if empty {
            "没有找到".to_owned()
        } else {
            String::new()
        })
    });
}

fn choose(session: Session, state: State, instrument: Instrument) {
    state.pick.set(Some(instrument));
    state.found.set(Vec::new());
    state.search_msg.set(String::new());
    load_templates(session, state);
}

fn load_templates(session: Session, state: State) {
    state.templates.set(Vec::new());
    state.template_msg.set(String::new());
    session.act(
        state.busy_templates,
        state.template_msg,
        "读取中…",
        async move {
            // Picking another security while one is loading runs on to that one.
            loop {
                let Some(chosen) = state.pick.get_untracked() else {
                    return Ok(String::new());
                };
                let list = session.server.get().templates(&chosen.symbol).await?;
                let same = state.pick.with_untracked(|pick| {
                    pick.as_ref().map(|pick| &pick.symbol) == Some(&chosen.symbol)
                });
                if same {
                    state.templates.set(list);
                    return Ok(String::new());
                }
            }
        },
    );
}

fn use_template(state: State, template: Explained) {
    state.flow.update(|flow| *flow += 1);
    let rules = rule_lines(&template.rules, &template.spec);
    open_current(
        state,
        Current {
            id: None,
            version: None,
            rules,
            spec: template.spec,
            saved: None,
        },
        Screen::New,
    );
}

fn open_saved(state: State, saved: Saved) {
    state.flow.update(|flow| *flow += 1);
    let Saved { id, version, spec } = saved;
    let rules = rule_lines(&explain(&spec), &spec);
    open_current(
        state,
        Current {
            id: Some(id),
            version: Some(version),
            rules,
            saved: Some(spec.clone()),
            spec,
        },
        Screen::Saved,
    );
}

/// Shows `current` on the strategy screen, fresh for a backtest and a save.
fn open_current(state: State, current: Current, from: Screen) {
    state.outcome.set(None);
    state.current.set(Some(current));
    state.from.set(from);
    state.asking.set(false);
    state.revise.set(String::new());
    state.revise_msg.set(String::new());
    state.backtest_msg.set(String::new());
    state.save_msg.set(String::new());
    state.all_trades.set(false);
    state.all_skipped.set(false);
    state.screen.set(Screen::Strategy);
}

fn generate(session: Session, state: State) {
    let Some(chosen) = state.pick.get_untracked() else {
        state.ai_msg.set("请先选择标的".to_owned());
        return;
    };
    let request = state.idea.get_untracked().trim().to_owned();
    if request.is_empty() {
        state.ai_msg.set("请先写下你的想法".to_owned());
        return;
    }
    if state.busy_ai.get_untracked() {
        return;
    }
    state.flow.update(|flow| *flow += 1);
    let token = state.flow.get_untracked();
    let symbol = chosen.symbol.clone();
    session.act(
        state.busy_ai,
        state.ai_msg,
        "AI 正在编写策略，可能需要几分钟…",
        async move {
            let (rules, spec) = draft(&session.server.get(), &symbol, &request, None).await?;
            if state.flow.get_untracked() != token {
                return Ok(String::new());
            }
            let rules = rule_lines(&rules, &spec);
            open_current(
                state,
                Current {
                    id: None,
                    version: None,
                    rules,
                    spec,
                    saved: None,
                },
                Screen::New,
            );
            state.idea.set(String::new());
            Ok(String::new())
        },
    );
}

fn revise(session: Session, state: State) {
    let request = state.revise.get_untracked().trim().to_owned();
    let Some(current) = state.current.get_untracked() else {
        return;
    };
    if request.is_empty() {
        state.revise_msg.set("请先写下要怎么改".to_owned());
        return;
    }
    if state.busy_revise.get_untracked() {
        return;
    }
    let token = state.flow.get_untracked();
    let symbol = current.spec.symbol.clone();
    let base = current.spec.clone();
    session.act(
        state.busy_revise,
        state.revise_msg,
        "AI 正在修改策略，可能需要几分钟…",
        async move {
            let (rules, spec) =
                draft(&session.server.get(), &symbol, &request, Some(&base)).await?;
            if state.flow.get_untracked() != token {
                return Ok(String::new());
            }
            let rules = rule_lines(&rules, &spec);
            state.current.update(|current| {
                if let Some(current) = current {
                    current.rules = rules;
                    current.spec = spec;
                }
            });
            // The result at hand belongs to the old rules.
            state.outcome.set(None);
            state.revise.set(String::new());
            state.save_msg.set(String::new());
            Ok(String::new())
        },
    );
}

/// Asks the server for a strategy, waiting while the model writes it.
async fn draft(
    server: &Server,
    symbol: &str,
    request: &str,
    current: Option<&StrategySpec>,
) -> Result<(Vec<String>, StrategySpec), String> {
    let mut draft = server.start_draft(symbol, request, current).await?;
    while draft.status == "running" {
        timer(Duration::from_secs(1)).await;
        draft = server.draft(draft.id).await?;
    }
    match draft.spec {
        Some(spec) => Ok((draft.rules, spec)),
        None => Err(draft.error.unwrap_or_else(|| "生成失败".to_owned())),
    }
}

fn parse_cash(text: &str) -> Option<f64> {
    let amount: f64 = text.trim().replace(',', "").parse().ok()?;
    (amount.is_finite() && amount > 0.0).then_some(amount)
}

fn backtest(session: Session, state: State) {
    let Some(current) = state.current.get_untracked() else {
        return;
    };
    let Some(amount) = parse_cash(&state.cash.get_untracked()) else {
        state
            .backtest_msg
            .set("起始资金要填大于 0 的数字".to_owned());
        return;
    };
    if state.busy_backtest.get_untracked() {
        return;
    }
    let spec = current.spec.clone();
    let cash = state.cash.get_untracked().trim().to_owned();
    session.act(
        state.busy_backtest,
        state.backtest_msg,
        "回测中…",
        async move {
            let report = session.server.get().backtest(&spec, amount).await?;
            let same = state
                .current
                .with_untracked(|current| current.as_ref().map(|c| &c.spec) == Some(&spec))
                && state
                    .cash
                    .with_untracked(|text| text.trim() == cash.as_str());
            if !same {
                return Err("策略或起始资金改过了，请重新运行回测".to_owned());
            }
            state.outcome.set(Some(Outcome { spec, cash, report }));
            state.all_trades.set(false);
            state.all_skipped.set(false);
            state.screen.set(Screen::Result);
            Ok(String::new())
        },
    );
}

fn save(session: Session, state: State) {
    let Some(current) = state.current.get_untracked() else {
        return;
    };
    if state.busy_save.get_untracked() {
        return;
    }
    let token = state.flow.get_untracked();
    let id = current.id;
    let spec = current.spec.clone();
    session.act(state.busy_save, state.save_msg, "保存中…", async move {
        let kept = session.server.get().save(id, &spec).await?;
        let Saved {
            id: kept_id,
            version,
            spec: kept_spec,
        } = kept;
        if state.flow.get_untracked() == token {
            state.current.update(|current| {
                if let Some(current) = current
                    && current.spec == spec
                {
                    current.id = Some(kept_id);
                    current.version = Some(version);
                    current.saved = Some(kept_spec);
                }
            });
        }
        Ok(format!("已保存为第 {version} 版"))
    });
}

fn go_back(state: State) {
    match state.screen.get_untracked() {
        Screen::Saved => {}
        Screen::New => state.screen.set(Screen::Saved),
        Screen::Strategy => {
            if is_unsaved(state) {
                state.asking.set(true);
            } else {
                leave(state);
            }
        }
        Screen::Result => state.screen.set(Screen::Strategy),
    }
}

fn leave(state: State) {
    state.asking.set(false);
    state.screen.set(state.from.get_untracked());
}

/// The server's rules, with 止损 and 止盈 shown as "不设" when there are none.
fn rule_lines(rules: &[String], spec: &StrategySpec) -> Vec<String> {
    let mut lines = if rules.is_empty() {
        explain(spec)
    } else {
        rules.to_vec()
    };
    let at = lines
        .iter()
        .position(|line| line.starts_with("仓位"))
        .unwrap_or(lines.len());
    for label in ["止盈", "止损"] {
        if !lines.iter().any(|line| line.starts_with(label)) {
            lines.insert(at, format!("{label}：不设"));
        }
    }
    lines
}
