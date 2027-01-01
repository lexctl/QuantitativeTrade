//! 选股: screens the whole market by the latest day's figures.

mod ai;
mod auction;
mod reversal;
mod sentiment;

use std::time::Duration;

use crate::theme::{
    AMBER, BACKGROUND, INK, LINE, NAVY, SELECTED, MUTED, CARD, RAISED, card, field, heading,
    self, icon, muted, paint, segmented, title, trend,
};
use nsh_base::{button, input};
use nsh_core::prelude::*;
use quant_core::screener::{Kind, LimitUpIndex, Metric, Range, Screen, ScreenRow};

use crate::{
    home::Session,
    market,
    server::{Instrument, ScreenReply, SyncStatus},
};

/// How often a running sync's status is read again while the page shows.
const POLL: Duration = Duration::from_secs(2);

const KINDS: [&str; 3] = ["全部", "股票", "ETF"];
const DIRECTIONS: [&str; 2] = ["从高到低", "从低到高"];

// --- What a metric is called, and in what unit people give it ---

struct Info {
    metric: Metric,
    /// Its serde name, for test ids and keys.
    key: &'static str,
    name: &'static str,
    /// The unit its numbers are typed in: "%", "亿", or none.
    unit: &'static str,
    /// What one typed unit is worth in the metric's own unit.
    scale: f64,
}

const METRICS: [Info; 16] = [
    Info {
        metric: Metric::Change,
        key: "change",
        name: "涨跌幅",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::Amount,
        key: "amount",
        name: "成交额",
        unit: "亿",
        scale: 1e8,
    },
    Info {
        metric: Metric::Turnover,
        key: "turnover",
        name: "换手率",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::Pe,
        key: "pe",
        name: "市盈率",
        unit: "",
        scale: 1.0,
    },
    Info {
        metric: Metric::Pb,
        key: "pb",
        name: "市净率",
        unit: "",
        scale: 1.0,
    },
    Info {
        metric: Metric::MarketCap,
        key: "market_cap",
        name: "总市值",
        unit: "亿",
        scale: 1e8,
    },
    Info {
        metric: Metric::Return20,
        key: "return20",
        name: "20日涨幅",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::Return60,
        key: "return60",
        name: "60日涨幅",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::Ma20Gap,
        key: "ma20_gap",
        name: "离20日线",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::Ma60Gap,
        key: "ma60_gap",
        name: "离60日线",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::Rsi14,
        key: "rsi14",
        name: "RSI(14)",
        unit: "",
        scale: 1.0,
    },
    Info {
        metric: Metric::Volatility20,
        key: "volatility20",
        name: "20日波动",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::Drawdown,
        key: "drawdown",
        name: "距一年高点",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::Reclaim,
        key: "reclaim",
        name: "反包越昨高",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::WeakReclaim,
        key: "weak_reclaim",
        name: "弱转强反弹幅",
        unit: "%",
        scale: 1.0,
    },
    Info {
        metric: Metric::DeepReversal,
        key: "deep_reversal",
        name: "深水反核反弹幅",
        unit: "%",
        scale: 1.0,
    },
];

fn info(metric: Metric) -> &'static Info {
    METRICS
        .iter()
        .find(|info| info.metric == metric)
        .expect("every metric has its row")
}

// --- Ready-made screens ---

struct Preset {
    id: &'static str,
    name: &'static str,
    /// What it checks, in plain words.
    note: &'static str,
    screen: fn() -> Screen,
}

fn preset(
    kind: Kind,
    ranges: &[(Metric, Option<f64>, Option<f64>)],
    sort: Metric,
    ascending: bool,
) -> Screen {
    Screen {
        kind,
        ranges: ranges
            .iter()
            .map(|&(metric, min, max)| Range { metric, min, max })
            .collect(),
        sort,
        ascending,
        ..Screen::default()
    }
}

fn surge() -> Screen {
    preset(
        Kind::All,
        &[
            (Metric::Change, Some(3.0), None),
            (Metric::Amount, Some(5e8), None),
        ],
        Metric::Amount,
        false,
    )
}

fn cheap() -> Screen {
    preset(
        Kind::Stock,
        &[
            (Metric::Pe, Some(0.0), Some(15.0)),
            (Metric::Pb, Some(0.0), Some(1.5)),
        ],
        Metric::Pe,
        true,
    )
}

fn strong() -> Screen {
    preset(
        Kind::Stock,
        &[
            (Metric::Ma20Gap, Some(0.0), None),
            (Metric::Ma60Gap, Some(0.0), None),
            (Metric::Return20, Some(10.0), None),
        ],
        Metric::Return20,
        false,
    )
}

fn oversold() -> Screen {
    preset(
        Kind::Stock,
        &[(Metric::Rsi14, None, Some(30.0))],
        Metric::Rsi14,
        true,
    )
}

fn etf_momentum() -> Screen {
    preset(
        Kind::Etf,
        &[(Metric::Return20, Some(5.0), None)],
        Metric::Return20,
        false,
    )
}

fn trend_near_ma() -> Screen {
    preset(
        Kind::Stock,
        &[
            (Metric::Amount, Some(5e8), None),
            (Metric::Return20, Some(5.0), Some(20.0)),
            (Metric::Ma20Gap, Some(0.0), Some(3.0)),
            (Metric::Ma60Gap, Some(5.0), None),
            (Metric::Volatility20, None, Some(3.0)),
            (Metric::Change, Some(-2.0), Some(1.0)),
        ],
        Metric::Return20,
        false,
    )
}

fn value_low_vol() -> Screen {
    preset(
        Kind::Stock,
        &[
            (Metric::Amount, Some(3e8), None),
            (Metric::MarketCap, Some(100e8), None),
            (Metric::Pe, Some(3.0), Some(20.0)),
            (Metric::Pb, Some(0.3), Some(2.0)),
            (Metric::Ma60Gap, Some(0.0), None),
            (Metric::Volatility20, None, Some(1.5)),
        ],
        Metric::Volatility20,
        true,
    )
}

const PRESETS: [Preset; 10] = [
    Preset {
        id: "deep-reversal",
        name: "深水反核",
        note: "主板低开 ≥7%，放量反弹 ≥12%",
        screen: || {
            preset(
                Kind::Stock,
                &[
                    (Metric::DeepReversal, Some(12.0), None),
                    (Metric::Return20, Some(25.0), None),
                    (Metric::Turnover, Some(15.0), None),
                ],
                Metric::DeepReversal,
                false,
            )
        },
    },
    Preset {
        id: "weak-reclaim",
        name: "弱转强反包",
        note: "两阴后收复昨开，低点反弹 ≥5%",
        screen: || {
            preset(
                Kind::Stock,
                &[
                    (Metric::WeakReclaim, Some(5.0), None),
                    (Metric::Return20, Some(30.0), None),
                    (Metric::Turnover, Some(5.0), None),
                ],
                Metric::WeakReclaim,
                false,
            )
        },
    },
    Preset {
        id: "reclaim",
        name: "强势反包",
        note: "昨阴或低开，涨幅 ≥5%，收盘突破昨高",
        screen: || {
            preset(
                Kind::Stock,
                &[(Metric::Reclaim, Some(0.0), None)],
                Metric::Reclaim,
                false,
            )
        },
    },
    Preset {
        id: "trend-near-ma",
        name: "趋势贴线",
        note: "20 日涨幅 5%–20%，高于 20 日线 0%–3%",
        screen: trend_near_ma,
    },
    Preset {
        id: "value-low-vol",
        name: "低估低波",
        note: "市盈率 3–20，20 日波动不超过 1.5%",
        screen: value_low_vol,
    },
    Preset {
        id: "surge",
        name: "放量上涨",
        note: "涨幅 3% 以上，成交额 5 亿以上",
        screen: surge,
    },
    Preset {
        id: "cheap",
        name: "低估值",
        note: "市盈率 0–15，市净率 0–1.5",
        screen: cheap,
    },
    Preset {
        id: "strong",
        name: "强势",
        note: "站上 20、60 日均线，20 日涨幅 10% 以上",
        screen: strong,
    },
    Preset {
        id: "oversold",
        name: "超跌",
        note: "RSI(14) 低于 30",
        screen: oversold,
    },
    Preset {
        id: "etf",
        name: "ETF 动量",
        note: "只选 ETF，20 日涨幅 5% 以上",
        screen: etf_momentum,
    },
];

// --- State ---

/// The busy flag and notice of one piece of work.
#[derive(Clone, Copy)]
struct Task {
    busy: Signal<bool>,
    message: Signal<String>,
}

impl Task {
    fn new() -> Self {
        Self {
            busy: signal(false),
            message: signal(String::new()),
        }
    }
}

/// What the server said about the last screen asked for.
#[derive(Clone, PartialEq)]
enum Answer {
    Loading,
    Rows(ScreenReply),
    /// No market data has been synced yet.
    NoData,
    Failed(String),
}

/// What the page knows about the server's sync.
#[derive(Clone, PartialEq)]
enum Sync {
    /// Not read yet.
    Unknown,
    Known(SyncStatus),
    Failed(String),
}

/// The sheet over the page, while one is open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sheet {
    None,
    Ai,
    Auction,
    Reversal,
    Sentiment,
    Condition,
    Sort,
}

/// The condition the editor has filled in.
#[derive(Clone, PartialEq)]
struct Draft {
    metric: Metric,
    low: String,
    high: String,
}

/// Kept while other tabs are open: everything async work writes lives here.
#[derive(Clone, Copy)]
pub struct State {
    started: Signal<bool>,
    /// The page's one scroll view.
    scroll: ElementRef,
    /// The screen the user built: conditions, kind and order.
    screen: Signal<Screen>,
    result_sort: crate::sorting::Sort,
    ai: ai::Assistant,
    sentiment: Signal<Option<LimitUpIndex>>,
    editor: sentiment::Editor,
    answer: Signal<Answer>,
    picks: market::groups::Picks,
    candidates: market::groups::Picks,
    query_task: Task,
    /// The sheet over the list, and what the editor holds.
    sheet: Signal<Sheet>,
    draft: Signal<Draft>,
    error: Signal<String>,
    /// The server's sync.
    sync: Signal<Sync>,
    sync_task: Task,
    /// Never busy: buttons that only open a sheet do no work.
    idle: Signal<bool>,
}

impl State {
    pub fn new() -> Self {
        Self {
            started: signal(false),
            scroll: element_ref(),
            screen: signal(Screen::default()),
            result_sort: crate::sorting::Sort::new(),
            ai: ai::Assistant::new(),
            sentiment: signal(None),
            editor: sentiment::Editor::new(),
            answer: signal(Answer::Loading),
            picks: signal(Vec::new()),
            candidates: signal(Vec::new()),
            query_task: Task::new(),
            sheet: signal(Sheet::None),
            draft: signal(Draft {
                metric: Metric::Change,
                low: String::new(),
                high: String::new(),
            }),
            error: signal(String::new()),
            sync: signal(Sync::Unknown),
            sync_task: Task::new(),
            idle: signal(false),
        }
    }
}

pub fn page(session: Session, market: market::State, state: State) -> impl IntoElement {
    ensure_loaded(session, state);
    watch(session, state);
    // The sync card takes the results' place and back: it starts at the top.
    effect(move || {
        if matches!(state.answer.get(), Answer::NoData) {
            state
                .scroll
                .scroll_to(point(Points(0.0), Points(0.0)), false);
        }
    });
    view()
        .flex_1()
        .child(list_page(session, state, market))
        .child(sheet_page(session, state, market))
}

/// Asks for the rows of the default screen the first time the tab shows.
fn ensure_loaded(session: Session, state: State) {
    if state.started.get_untracked() {
        return;
    }
    // Not tracked: this runs while the page is built.
    untracked(|| {
        state.started.set(true);
        run(session, state);
    });
}

/// Asks the server for the rows of the screen as it is now; asks again when
/// the conditions changed while the answer was on its way.
fn run(session: Session, state: State) {
    state.picks.set(Vec::new());
    state.answer.set(Answer::Loading);
    let task = state.query_task;
    session.act(task.busy, task.message, "筛选中…", async move {
        let server = session.server.get();
        loop {
            let screen = state.screen.get_untracked();
            let order = state.result_sort.0.get_untracked();
            let query = order.map_or_else(String::new, |order| {
                let column = ["name", "symbol", "price", "change"][order.column];
                format!("?column={column}&descending={}", order.descending)
            });
            let outcome = server.screen(&screen, &query).await;
            if state.screen.get_untracked() != screen || state.result_sort.0.get_untracked() != order {
                continue;
            }
            state.answer.set(match outcome {
                Ok(Some(reply)) => Answer::Rows(reply),
                Ok(None) => Answer::NoData,
                Err(error) => Answer::Failed(error),
            });
            return Ok(String::new());
        }
    });
}

/// Follows the server's sync while the page shows: reads its status every
/// couple of seconds while one runs, and the rows again once it has
/// finished. The task is the page's, so leaving the tab stops it.
fn watch(session: Session, state: State) {
    spawn(async move {
        loop {
            let index = session.server.get().get("/screener/sentiment").await.ok();
            state.sentiment.set(index);
            timer(Duration::from_secs(60)).await;
        }
    });
    spawn(async move {
        loop {
            let before = running(state);
            let unknown = state
                .sync
                .with_untracked(|sync| matches!(sync, Sync::Unknown));
            if before || unknown {
                match session.server.get().sync_status().await {
                    Ok(status) => state.sync.set(Sync::Known(status)),
                    Err(error) => state.sync.set(Sync::Failed(error)),
                }
                if before && !running(state) {
                    // The sync has just finished: the rows it brought are there.
                    run(session, state);
                }
            }
            timer(POLL).await;
        }
    });
}

fn running(state: State) -> bool {
    state
        .sync
        .with(|sync| matches!(sync, Sync::Known(status) if status.running))
}

/// Starts fetching the whole market; the server says where it is.
fn start_sync(session: Session, state: State) {
    let task = state.sync_task;
    session.act(task.busy, task.message, "开始同步…", async move {
        let status = session.server.get().start_sync().await?;
        state.sync.set(Sync::Known(status));
        Ok(String::new())
    });
}

/// Uses `screen` as the conditions and asks for its rows.
fn apply(session: Session, state: State, screen: Screen) {
    state.sheet.set(Sheet::None);
    state.result_sort.0.set(None);
    state.screen.set(screen);
    run(session, state);
}

fn set_kind(session: Session, state: State, index: usize) {
    let kind = match index {
        0 => Kind::All,
        1 => Kind::Stock,
        _ => Kind::Etf,
    };
    if state.screen.with_untracked(|screen| screen.kind) == kind {
        return;
    }
    state.screen.update(|screen| screen.kind = kind);
    run(session, state);
}

fn set_sort(session: Session, state: State, metric: Metric) {
    state.sheet.set(Sheet::None);
    if state.result_sort.0.get_untracked().is_none() && state.screen.with_untracked(|screen| screen.sort) == metric {
        return;
    }
    state.result_sort.0.set(None);
    state.screen.update(|screen| screen.sort = metric);
    run(session, state);
}

fn set_ascending(session: Session, state: State, ascending: bool) {
    if state.result_sort.0.get_untracked().is_none() && state.screen.with_untracked(|screen| screen.ascending) == ascending {
        return;
    }
    state.result_sort.0.set(None);
    state.screen.update(|screen| screen.ascending = ascending);
    run(session, state);
}

fn remove_range(session: Session, state: State, metric: Metric) {
    state
        .screen
        .update(|screen| screen.ranges.retain(|range| range.metric != metric));
    run(session, state);
}

// --- The page ---

fn list_page(session: Session, state: State, market: market::State) -> impl IntoElement {
    let actions = view()
        .flex_row()
        .gap_2()
        .child(theme::header_button("竞价排名", state.idle, move || {
            state.sheet.set(Sheet::Auction)
        }))
        .child(when(
            move || !matches!(state.answer.get(), Answer::NoData),
            move || theme::header_primary("AI 选股", state.idle, move || ai::open(session, state)),
        ));
    let content = when(
        move || matches!(state.answer.get(), Answer::NoData),
        move || sync_card(session, state),
    )
    .otherwise(move || {
        crate::home::columns(
            session.wide,
            view()
                .gap_3()
                .child(theme::secondary("次日弱转强", state.idle, move || {
                    state.candidates.set(Vec::new());
                    state.sheet.set(Sheet::Reversal);
                }))
                .child(sentiment_card(state))
                .child(sentiment::funds(state))
                .child(presets_card(session, state))
                .child(conditions_card(session, state)),
            results_card(session, state, market),
        )
    });
    view()
        .flex_1()
        .child(theme::header("选股", actions))
        .child(scroll().flex_1().element_ref(&state.scroll).child(
            view().px_4().pt_3().pb_8().child(content),
        ))
}

// --- Ready-made screens ---

fn sentiment_card(state: State) -> impl IntoElement {
    when(
        move || state.sentiment.with(Option::is_some),
        move || {
            card(
                view()
                    .gap_2()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(heading("昨日涨停表现"))
                            .child(
                                text(move || {
                                    state.sentiment.with(|item| {
                                        item.as_ref()
                                            .map(|index| {
                                                format!(
                                                    "{:.3}  {}",
                                                    index.latest,
                                                    format_percent(index.change_pct)
                                                )
                                            })
                                            .unwrap_or_default()
                                    })
                                })
                                .text_size(px(15.0))
                                .tabular_nums()
                                .text_color(move || {
                                    paint(state.sentiment.with(|item| {
                                        item.as_ref().map_or(MUTED, |index| trend(index.change_pct))
                                    }))
                                }),
                            ),
                    )
                    .child(sentiment::score(state))
                    .child(muted(move || {
                        state.sentiment.with(|item| {
                            item.as_ref()
                                .map(|index| {
                                    format!(
                                        "较 09:30 {}  ·  距盘中高点 {}",
                                        format_percent(index.from_0930_pct),
                                        format_percent(index.from_high_pct)
                                    )
                                })
                                .unwrap_or_default()
                        })
                    }))
                    .child(muted(move || {
                        state.sentiment.with(|item| {
                            item.as_ref()
                                .map(|index| {
                                    format!(
                                        "同花顺 883900  ·  {} {}",
                                        index.date,
                                        index.time.format("%H:%M")
                                    )
                                })
                                .unwrap_or_default()
                        })
                    })),
            )
        },
    )
}

fn presets_card(session: Session, state: State) -> impl IntoElement {
    let mut cards = view().flex_row().gap_2();
    for preset in PRESETS.iter() {
        cards = cards.child(preset_card(session, state, preset));
    }
    card(
        view()
            .gap(px(8.0))
            .child(heading("快捷方案"))
            .child(scroll().horizontal().scrollbar(false).child(cards)),
    )
}

fn preset_card(session: Session, state: State, preset: &'static Preset) -> impl IntoElement {
    let screen = preset.screen;
    button()
        .test_id(&format!("preset-{}", preset.id))
        .w(px(168.0))
        .h(px(80.0))
        .p_3()
        .gap(px(4.0))
        .rounded(px(12.0))
        .bg(RAISED)
        .active(|style| style.opacity(0.8))
        .on_press(move || apply(session, state, screen()))
        .child(
            text(preset.name)
                .text_size(px(14.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(INK),
        )
        .child(
            text(preset.note)
                .text_size(px(11.5))
                .line_height(px(16.0))
                .text_color(MUTED)
                .number_of_lines(2),
        )
}

// --- Own conditions ---

fn conditions_card(session: Session, state: State) -> impl IntoElement {
    card(
        view()
            .gap(px(8.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(heading("条件"))
                    .child(add_button(state)),
            )
            .child(chips(session, state))
            .child(divider())
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(label("范围"))
                    .child(view().flex_1().child(segmented(
                        &KINDS,
                        move || kind_index(state.screen.get().kind),
                        move |index| set_kind(session, state, index),
                    ))),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(label("排序"))
                    .child(view().flex_1().child(sort_button(state))),
            ),
    )
}

fn add_button(state: State) -> impl IntoElement {
    button()
        .test_id("add-condition")
        .h(px(44.0))
        .pl(px(12.0))
        .items_center()
        .justify_center()
        .active(|style| style.opacity(0.7))
        .on_press(move || open_condition(state))
        .child(
            text("添加条件")
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(NAVY),
        )
}

fn chips(session: Session, state: State) -> impl IntoElement {
    when(
        move || state.screen.with(|screen| screen.ranges.is_empty()),
        || muted("还没有条件，符合全部标的"),
    )
    .otherwise(move || {
        view().flex_row().flex_wrap().gap_2().child(each(
            move || state.screen.with(|screen| screen.ranges.clone()),
            describe,
            move |range, _| {
                let metric = range.with_untracked(|range| range.metric);
                let caption = range.with_untracked(describe);
                button()
                    .test_id(&format!("chip-{}", info(metric).key))
                    .h(px(44.0))
                    .pl(px(12.0))
                    .pr(px(10.0))
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(22.0))
                    .bg(RAISED)
                    .active(|style| style.opacity(0.8))
                    .on_press(move || remove_range(session, state, metric))
                    .child(
                        text(caption)
                            .text_size(px(13.0))
                            .text_color(INK)
                            .tabular_nums(),
                    )
                    .child(icon::icon(icon::CLOSE, 12.0, paint(MUTED)))
            },
        ))
    })
}

fn sort_button(state: State) -> impl IntoElement {
    button()
        .test_id("sort-metric")
        .h(px(44.0))
        .w_full()
        .px_3()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .rounded(px(10.0))
        .bg(RAISED)
        .active(|style| style.opacity(0.8))
        .on_press(move || state.sheet.set(Sheet::Sort))
        .child(
            text(move || {
                    if let Some(order) = state.result_sort.0.get() {
                        let label = ["名称", "代码", "现价", "涨跌幅"][order.column];
                        return format!("{label} · {}", direction(!order.descending));
                    }
                    let screen = state.screen.get();
                format!(
                    "{} · {}",
                    info(screen.sort).name,
                    direction(screen.ascending)
                )
            })
            .text_size(px(14.0))
            .text_color(INK),
        )
        .child(icon::icon(icon::FORWARD, 14.0, paint(MUTED)))
}

fn kind_index(kind: Kind) -> usize {
    match kind {
        Kind::All => 0,
        Kind::Stock => 1,
        Kind::Etf => 2,
    }
}

fn direction(ascending: bool) -> &'static str {
    if ascending {
        "从低到高"
    } else {
        "从高到低"
    }
}

fn label(text_label: &'static str) -> impl IntoElement {
    text(text_label)
        .w(px(32.0))
        .text_size(px(13.0))
        .text_color(MUTED)
}

// --- Results ---

fn results_card(session: Session, state: State, market: market::State) -> impl IntoElement {
    when(
        move || matches!(state.answer.get(), Answer::Loading),
        || loading_card("筛选中…"),
    )
    .otherwise(move || {
        when(
            move || matches!(state.answer.get(), Answer::Failed(_)),
            move || {
                let error = state.answer.with(|answer| match answer {
                    Answer::Failed(error) => error.clone(),
                    _ => String::new(),
                });
                error_card(error, state.query_task.busy, move || run(session, state))
            },
        )
        .otherwise(move || rows_card(session, state, market))
    })
}

fn result_headings(session: Session, state: State) -> impl IntoElement {
    let mut header = view().flex_row().items_center().gap_3().min_w(relative(1.0)).justify_between();
    for (index, name) in ["名称", "代码", "现价", "涨跌幅"].into_iter().enumerate() {
        header = header.child(state.result_sort.heading_with(index, name, index >= 2, move || run(session, state)));
    }
    let metric = state.screen.get_untracked().sort;
    if metric != Metric::Change {
        header = header.child(button().h(px(32.0)).justify_center()
            .on_press(move || set_ascending(session, state, !state.screen.get_untracked().ascending))
            .child(text(move || {
                let arrow = if state.result_sort.0.get().is_some() { "↕" }
                    else if state.screen.get().ascending { "▲" } else { "▼" };
                format!("{} {arrow}", info(metric).name)
            }).text_size(px(12.0)).text_color(MUTED)));
    }
    scroll().horizontal().h(px(32.0)).child(header)
}

fn rows_card(session: Session, state: State, market: market::State) -> impl IntoElement {
    let total = move || {
        state.answer.with(|answer| match answer {
            Answer::Rows(reply) => reply.total,
            _ => 0,
        })
    };
    let shown = move || {
        state.answer.with(|answer| match answer {
            Answer::Rows(reply) => reply.rows.len(),
            _ => 0,
        })
    };
    let date = move || {
        state.answer.with(|answer| match answer {
            Answer::Rows(reply) => reply.as_of.to_string(),
            _ => String::new(),
        })
    };
    card(
        view()
            .gap(px(10.0))
            .child(sync_strip(state))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        text(move || format!("共 {} 只", total()))
                            .text_size(px(17.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(INK)
                            .tabular_nums(),
                    )
                    .child(view().flex_1())
                    .child(
                        text(date)
                            .text_size(px(12.0))
                            .text_color(MUTED)
                            .tabular_nums(),
                    ),
            )
            .child(muted("不含 ST、停牌和上市不足 60 个交易日的标的"))
            .child(when(move || shown() > 0, move || {
                market::groups::batch(session, market, state.picks, move || {
                    state.answer.with(|answer| match answer {
                        Answer::Rows(reply) => reply.rows.iter().map(|row| row.symbol.clone()).collect(),
                        _ => Vec::new(),
                    })
                }, false)
            }))
            .child(divider())
            .child(when(move || total() == 0, empty_hint))
            .child(when(move || shown() > 0, move || result_headings(session, state)))
            .child(each(
                move || {
                    state.answer.with(|answer| match answer {
                        Answer::Rows(reply) => reply.rows.clone(),
                        _ => Vec::new(),
                    })
                },
                |row: &ScreenRow| row.symbol.clone(),
                move |row, index| {
                    view()
                        .child(when(move || index.get() > 0, divider))
                        .child(view().flex_row().items_center()
                            .child(market::groups::check(state.picks, row.get_untracked().symbol))
                            .child(view().flex_1().child(result_row(session, state, market, row))))
                },
            ))
            .child(when(
                move || total() > shown(),
                move || {
                    text(move || format!("只显示前 {} 只，还有 {} 只", shown(), total() - shown()))
                        .w_full()
                        .text_center()
                        .text_size(px(12.0))
                        .text_color(MUTED)
                        .tabular_nums()
                },
            )),
    )
}

fn result_row(
    session: Session,
    state: State,
    market: market::State,
    row: ReadSignal<ScreenRow>,
) -> impl IntoElement {
    let symbol = row.with_untracked(|row| row.symbol.clone());
    view()
        .test_id(&format!("row-{symbol}"))
        .role(AccessibilityRole::Button)
        .w_full()
        .py(px(10.0))
        .gap(px(2.0))
        .active(|style| style.opacity(0.7))
        .on_press(move || {
            let instrument = row.with_untracked(|row| Instrument {
                symbol: row.symbol.clone(),
                name: row.name.clone(),
            });
            market::open(session, market, instrument);
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    text(move || row.with(|row| row.name.clone()))
                        .flex_1()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(INK)
                        .number_of_lines(1)
                        .truncate(),
                )
                .child(
                    text(move || row.with(|row| format_price(&row.symbol, row.price)))
                        .w(px(74.0))
                        .text_right()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(INK),
                )
                .child(
                    text(move || format_percent(row.with(|row| row.change)))
                        .w(px(62.0))
                        .text_right()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(move || paint(row.with(|row| trend(row.change)))),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    text(move || row.with(|row| row.symbol.clone()))
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(MUTED)
                        .tabular_nums(),
                )
                .child(
                    text(move || info(state.screen.with(|screen| screen.sort)).name)
                        .text_size(px(11.5))
                        .text_color(MUTED),
                )
                .child(
                    text(move || {
                        let metric = state.screen.with(|screen| screen.sort);
                        row.with(|row| format_value(metric, row.value(metric)))
                    })
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .tabular_nums()
                    .text_color(INK),
                ),
        )
}

/// A line over the rows while a sync updates them in the background.
fn sync_strip(state: State) -> impl IntoElement {
    when(
        move || running(state),
        move || {
            view()
                .gap(px(6.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            text("正在同步更新")
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(NAVY),
                        )
                        .child(view().flex_1())
                        .child(
                            text(move || progress_text(state))
                                .text_size(px(12.0))
                                .text_color(MUTED)
                                .tabular_nums(),
                        ),
                )
                .child(progress_bar(state))
        },
    )
}

// --- No data yet: the sync ---

fn sync_card(session: Session, state: State) -> impl IntoElement {
    card(
        when(move || running(state), move || syncing_view(state)).otherwise(move || {
            when(
                move || last_error(state).is_some(),
                move || failed_sync_view(session, state),
            )
            .otherwise(move || start_sync_view(session, state))
        }),
    )
}

fn last_error(state: State) -> Option<String> {
    state.sync.with(|sync| match sync {
        Sync::Known(status) if !status.running => status.last_error.clone(),
        _ => None,
    })
}

fn progress_text(state: State) -> String {
    state.sync.with(|sync| match sync {
        Sync::Known(status) => format!(
            "{} / {}",
            group_thousands(&status.done.to_string()),
            group_thousands(&status.total.to_string())
        ),
        _ => String::new(),
    })
}

fn phase_text(state: State) -> &'static str {
    state.sync.with(|sync| match sync {
        Sync::Known(status) => match status.phase.as_deref() {
            Some("universe") => "获取标的列表",
            Some("quotes") => "读取最新行情",
            Some("history") => "下载历史行情",
            _ => "准备中",
        },
        _ => "",
    })
}

fn progress_bar(state: State) -> impl IntoElement {
    view().h(px(8.0)).w_full().rounded(px(4.0)).bg(LINE).child(
        view().h(px(8.0)).rounded(px(4.0)).bg(NAVY).w(move || {
            let fraction = state.sync.with(|sync| match sync {
                Sync::Known(status) if status.total > 0 => {
                    (status.done as f32 / status.total as f32).clamp(0.0, 1.0)
                }
                _ => 0.0,
            });
            relative(fraction)
        }),
    )
}

fn syncing_view(state: State) -> impl IntoElement {
    view()
        .gap(px(12.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(heading("正在同步"))
                .child(view().flex_1())
                .child(
                    text(move || phase_text(state))
                        .text_size(px(13.0))
                        .text_color(MUTED),
                ),
        )
        .child(progress_bar(state))
        .child(
            text(move || progress_text(state))
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .tabular_nums()
                .text_color(INK),
        )
        .child(when(
            move || failures(state) > 0,
            move || {
                view()
                    .gap(px(2.0))
                    .child(
                        text(move || format!("失败 {} 只", failures(state)))
                            .text_size(px(13.0))
                            .text_color(AMBER)
                            .tabular_nums(),
                    )
                    .child(
                        text(move || first_error(state))
                            .text_size(px(12.0))
                            .text_color(MUTED)
                            .number_of_lines(1)
                            .truncate(),
                    )
            },
        ))
        .child(muted(
            "服务端正在后台同步，完成后这里会自动更新。",
        ))
}

fn failures(state: State) -> usize {
    state.sync.with(|sync| match sync {
        Sync::Known(status) => status.failed,
        _ => 0,
    })
}

fn first_error(state: State) -> String {
    state.sync.with(|sync| match sync {
        Sync::Known(status) => status
            .errors
            .first()
            .map(|error| match &error.symbol {
                Some(symbol) => format!("{symbol}：{}", error.error),
                None => error.error.clone(),
            })
            .unwrap_or_default(),
        _ => String::new(),
    })
}

fn start_sync_view(session: Session, state: State) -> impl IntoElement {
    view()
        .gap(px(12.0))
        .child(heading("还没有全市场数据"))
        .child(
            text("选股需要先同步全市场数据，首次同步约需 1 到 2 小时，之后每个交易日收盘后自动更新。同步期间可以离开此页面。")
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(INK),
        )
        .child(main_button(
            "start-sync",
            "开始同步",
            state.sync_task.busy,
            move || start_sync(session, state),
        ))
        .child(notice(state.sync_task))
}

fn failed_sync_view(session: Session, state: State) -> impl IntoElement {
    view()
        .gap(px(12.0))
        .child(heading("上次同步没有完成"))
        .child(
            text(move || last_error(state).unwrap_or_default())
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(INK),
        )
        .child(main_button(
            "start-sync",
            "再试一次",
            state.sync_task.busy,
            move || start_sync(session, state),
        ))
        .child(notice(state.sync_task))
}

// --- The sheets: adding a condition, choosing the sort ---

fn sheet_page(session: Session, state: State, market: market::State) -> impl IntoElement {
    when(
        move || state.sheet.get() != Sheet::None,
        move || {
            view().absolute().inset(px(0.0)).bg(BACKGROUND).child(
                scroll().flex_1().child(
                    view()
                        .px_4()
                        .pt_2()
                        .pb_8()
                        .gap_4()
                        .child(back_button(state))
                        .child(when(
                            move || state.sheet.get() == Sheet::Reversal,
                            move || reversal::sheet(session, state, market),
                        ))
                        .child(when(
                            move || state.sheet.get() == Sheet::Sentiment,
                            move || sentiment::sheet(session, state),
                        ))
                        .child(when(
                            move || state.sheet.get() == Sheet::Auction,
                            move || auction::sheet(session),
                        ))
                        .child(when(
                            move || state.sheet.get() == Sheet::Ai,
                            move || ai::sheet(session, state),
                        ))
                        .child(when(
                            move || state.sheet.get() == Sheet::Condition,
                            move || condition_sheet(session, state),
                        ))
                        .child(when(
                            move || state.sheet.get() == Sheet::Sort,
                            move || sort_sheet(session, state),
                        )),
                ),
            )
        },
    )
}

fn back_button(state: State) -> impl IntoElement {
    button()
        .test_id("close-sheet")
        .h(px(44.0))
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .pr(px(8.0))
        .rounded(px(8.0))
        .active(|style| style.opacity(0.7))
        .on_press(move || state.sheet.set(Sheet::None))
        .child(icon::icon(icon::BACK, 20.0, paint(NAVY)))
        .child(
            text("返回")
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(NAVY),
        )
}

fn open_condition(state: State) {
    state.draft.set(Draft {
        metric: Metric::Change,
        low: String::new(),
        high: String::new(),
    });
    state.error.set(String::new());
    state.sheet.set(Sheet::Condition);
}

fn pick_metric(state: State, metric: Metric) {
    state.draft.update(|draft| {
        if draft.metric != metric {
            draft.metric = metric;
            draft.low.clear();
            draft.high.clear();
        }
    });
    state.error.set(String::new());
}

fn condition_sheet(session: Session, state: State) -> impl IntoElement {
    view()
        .gap_4()
        .child(title("添加条件"))
        .child(card(
            view()
                .gap_3()
                .child(heading("指标"))
                .child(metric_grid(state)),
        ))
        .child(card(
            view()
                .gap(px(10.0))
                .child(
                    view()
                        .flex_row()
                        .gap_2()
                        .child(bound_field(state, "low", "最低"))
                        .child(bound_field(state, "high", "最高")),
                )
                .child(muted("至少填一个，不填表示不限。"))
                .child(when(
                    move || state.error.with(|error| !error.is_empty()),
                    move || {
                        text(move || state.error.get())
                            .text_size(px(13.0))
                            .text_color(AMBER)
                    },
                ))
                .child(main_button(
                    "save-condition",
                    "添加条件",
                    state.idle,
                    move || save_condition(session, state),
                )),
        ))
}

fn metric_grid(state: State) -> impl IntoElement {
    let mut grid = view().flex_row().flex_wrap().gap_2();
    for info in &METRICS {
        let metric = info.metric;
        let selected = move || state.draft.with(|draft| draft.metric == metric);
        grid = grid.child(
            button()
                .test_id(&format!("metric-{}", info.key))
                .h(px(44.0))
                .px_3()
                .items_center()
                .justify_center()
                .rounded(px(10.0))
                .bg(move || paint(if selected() { SELECTED } else { RAISED }))
                .active(|style| style.opacity(0.8))
                .on_press(move || pick_metric(state, metric))
                .child(
                    text(info.name)
                        .text_size(px(14.0))
                        .text_color(move || paint(if selected() { NAVY } else { INK })),
                ),
        );
    }
    grid
}

fn bound_field(state: State, id: &'static str, label: &'static str) -> impl IntoElement {
    view()
        .flex_1()
        .gap(px(4.0))
        .child(
            text(move || {
                let unit = info(state.draft.with(|draft| draft.metric)).unit;
                if unit.is_empty() {
                    label.to_owned()
                } else {
                    format!("{label}（{unit}）")
                }
            })
            .text_size(px(12.0))
            .text_color(MUTED),
        )
        .child(field(
            input()
                .test_id(id)
                .placeholder("不限")
                .keyboard_type(KeyboardType::NumbersAndPunctuation)
                .auto_capitalize(AutoCapitalize::None)
                .auto_correct(false)
                .value(move || {
                    state.draft.with(|draft| {
                        if id == "low" {
                            draft.low.clone()
                        } else {
                            draft.high.clone()
                        }
                    })
                })
                .on_change(move |text: &str| {
                    state.draft.update(|draft| {
                        if id == "low" {
                            draft.low = text.to_owned();
                        } else {
                            draft.high = text.to_owned();
                        }
                    });
                    state.error.set(String::new());
                }),
        ))
}

/// Reads a bound typed in the metric's unit; `None` when left empty.
fn bound(text: &str, which: &str, scale: f64) -> Result<Option<f64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<f64>() {
        Ok(value) if value.is_finite() => Ok(Some(value * scale)),
        _ => Err(format!("{which}要填数字")),
    }
}

fn save_condition(session: Session, state: State) {
    let draft = state.draft.get_untracked();
    let scale = info(draft.metric).scale;
    let low = match bound(&draft.low, "最低", scale) {
        Ok(value) => value,
        Err(error) => return state.error.set(error),
    };
    let high = match bound(&draft.high, "最高", scale) {
        Ok(value) => value,
        Err(error) => return state.error.set(error),
    };
    if low.is_none() && high.is_none() {
        return state.error.set("最低和最高至少填一个".to_owned());
    }
    if let (Some(min), Some(max)) = (low, high)
        && min > max
    {
        return state.error.set("最低不能高于最高".to_owned());
    }
    let range = Range {
        metric: draft.metric,
        min: low,
        max: high,
    };
    state.screen.update(|screen| {
        let same = |other: &&mut Range| other.metric == range.metric;
        match screen.ranges.iter_mut().find(same) {
            Some(old) => *old = range.clone(),
            None => screen.ranges.push(range.clone()),
        }
    });
    state.error.set(String::new());
    state.sheet.set(Sheet::None);
    run(session, state);
}

fn sort_sheet(session: Session, state: State) -> impl IntoElement {
    let mut rows = view().gap(px(0.0));
    for (index, info) in METRICS.iter().enumerate() {
        let metric = info.metric;
        let name = info.name;
        let selected = move || state.screen.with(|screen| screen.sort == metric);
        rows = rows.child(when(move || index > 0, divider)).child(
            button()
                .test_id(&format!("sort-{}", info.key))
                .w_full()
                .h(px(44.0))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .active(|style| style.opacity(0.7))
                .on_press(move || set_sort(session, state, metric))
                .child(
                    text(name)
                        .text_size(px(15.0))
                        .text_color(move || paint(if selected() { NAVY } else { INK })),
                )
                .child(view().flex_1())
                .child(when(
                    move || selected(),
                    || view().size(px(6.0)).rounded(px(3.0)).bg(NAVY),
                )),
        );
    }
    view()
        .gap_4()
        .child(title("排序"))
        .child(card(view().gap(px(8.0)).child(heading("方向")).child(
            segmented(
                &DIRECTIONS,
                move || usize::from(state.screen.get().ascending),
                move |index| set_ascending(session, state, index == 1),
            ),
        )))
        .child(card(rows))
}

// --- Pieces shared by the parts ---

fn divider() -> impl IntoElement {
    view().w_full().h(px(1.0)).bg(LINE)
}

/// The one main button of a screen: mint and 44 pt high.
fn main_button(
    id: &'static str,
    label: &'static str,
    busy: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(id)
        .h(px(44.0))
        .w_full()
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .bg(NAVY)
        .opacity(move || if busy.get() { 0.5_f32 } else { 1.0_f32 })
        .active(|style| style.opacity(0.8))
        .on_press(move || {
            if !busy.get() {
                on_press();
            }
        })
        .child(
            text(label)
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(CARD),
        )
}

fn retry_button(
    id: &'static str,
    busy: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(id)
        .h(px(44.0))
        .px_4()
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .bg(RAISED)
        .opacity(move || if busy.get() { 0.5_f32 } else { 1.0_f32 })
        .active(|style| style.opacity(0.8))
        .on_press(move || {
            if !busy.get() {
                on_press();
            }
        })
        .child(
            text("重试")
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(INK),
        )
}

/// The error of the last action that failed, once it is done.
fn notice(task: Task) -> impl IntoElement {
    when(
        move || !task.busy.get() && task.message.with(|message| !message.is_empty()),
        move || {
            text(move || task.message.get())
                .test_id("notice")
                .text_size(px(13.0))
                .text_color(AMBER)
        },
    )
}

fn loading_card(label: &'static str) -> impl IntoElement {
    card(
        view()
            .h(px(96.0))
            .items_center()
            .justify_center()
            .child(muted(label)),
    )
}

fn error_card(
    error: String,
    busy: Signal<bool>,
    on_retry: impl Fn() + 'static,
) -> impl IntoElement {
    card(
        view()
            .items_center()
            .gap(px(8.0))
            .py(px(6.0))
            .child(
                text("读取失败")
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(INK),
            )
            .child(
                text(error)
                    .text_size(px(13.0))
                    .text_color(MUTED)
                    .text_center(),
            )
            .child(retry_button("retry-query", busy, on_retry)),
    )
}

fn empty_hint() -> impl IntoElement {
    view()
        .items_center()
        .gap(px(4.0))
        .py(px(16.0))
        .child(
            text("没有符合条件的")
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(INK),
        )
        .child(
            text("放宽一个条件，或换一个快捷方案试试")
                .text_size(px(13.0))
                .text_color(MUTED)
                .text_center(),
        )
}

// --- Words and numbers ---

/// `市盈率 0–15`, `成交额 ≥ 5亿`, `RSI(14) ≤ 30`: a range in the unit people type.
fn describe(range: &Range) -> String {
    let info = info(range.metric);
    let show = |value: f64| short(value / info.scale);
    match (range.min, range.max) {
        (Some(min), Some(max)) => format!("{} {}–{}{}", info.name, show(min), show(max), info.unit),
        (Some(min), None) => format!("{} ≥ {}{}", info.name, show(min), info.unit),
        (None, Some(max)) => format!("{} ≤ {}{}", info.name, show(max), info.unit),
        (None, None) => info.name.to_owned(),
    }
}

/// A number with at most two decimals and no trailing zeros: `15`, `1.5`.
fn short(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

/// The sorted metric's value, as its column shows it.
fn format_value(metric: Metric, value: Option<f64>) -> String {
    let Some(value) = value else {
        return "—".to_owned();
    };
    match metric {
        Metric::Amount | Metric::MarketCap => format_amount(value),
        Metric::Pe | Metric::Pb => format!("{value:.2}"),
        Metric::Rsi14 => format!("{value:.1}"),
        Metric::Turnover | Metric::Volatility20 => format!("{value:.2}%"),
        Metric::Change
        | Metric::Ma20Gap
        | Metric::Ma60Gap
        | Metric::Return20
        | Metric::Return60
        | Metric::Reclaim
        | Metric::WeakReclaim
        | Metric::DeepReversal
        | Metric::Drawdown => format_percent(value),
    }
}

/// Prices of ETFs have three decimals, those of shares two.
fn symbol_decimals(symbol: &str) -> usize {
    if symbol.starts_with("sh5") || symbol.starts_with("sz15") {
        3
    } else {
        2
    }
}

fn format_price(symbol: &str, value: f64) -> String {
    group_thousands(&format!("{:.*}", symbol_decimals(symbol), value))
}

fn group_thousands(fixed: &str) -> String {
    let (sign, rest) = match fixed.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", fixed),
    };
    let (whole, fraction) = match rest.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (rest, None),
    };
    let mut out = String::with_capacity(fixed.len() + whole.len() / 3 + 1);
    out.push_str(sign);
    for (i, ch) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if let Some(fraction) = fraction {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

/// `+1.26%` for `1.26`; `0.00%` when unchanged.
fn format_percent(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded > 0.0 {
        format!("+{rounded:.2}%")
    } else if rounded < 0.0 {
        format!("{rounded:.2}%")
    } else {
        "0.00%".to_owned()
    }
}

/// Amounts in 万, 亿 and 万亿.
fn format_amount(value: f64) -> String {
    let abs = value.abs();
    if abs >= 1e12 {
        format!("{:.2}万亿", value / 1e12)
    } else if abs >= 1e8 {
        format!("{:.2}亿", value / 1e8)
    } else if abs >= 1e4 {
        format!("{:.2}万", value / 1e4)
    } else {
        format!("{value:.0}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_read_in_the_unit_people_type() {
        assert_eq!(
            describe(&Range {
                metric: Metric::Pe,
                min: Some(0.0),
                max: Some(15.0),
            }),
            "市盈率 0–15"
        );
        assert_eq!(
            describe(&Range {
                metric: Metric::Amount,
                min: Some(5e8),
                max: None,
            }),
            "成交额 ≥ 5亿"
        );
        assert_eq!(
            describe(&Range {
                metric: Metric::Rsi14,
                min: None,
                max: Some(30.0),
            }),
            "RSI(14) ≤ 30"
        );
        assert_eq!(
            describe(&Range {
                metric: Metric::Return20,
                min: Some(10.0),
                max: None,
            }),
            "20日涨幅 ≥ 10%"
        );
    }

    #[test]
    fn values_read_as_the_market_shows_them() {
        assert_eq!(format_value(Metric::Pe, Some(5.2)), "5.20");
        assert_eq!(format_value(Metric::Pe, None), "—");
        assert_eq!(format_value(Metric::Rsi14, Some(45.67)), "45.7");
        assert_eq!(format_value(Metric::Change, Some(1.26)), "+1.26%");
        assert_eq!(format_value(Metric::Change, Some(-0.52)), "-0.52%");
        assert_eq!(format_value(Metric::Turnover, Some(1.23)), "1.23%");
        assert_eq!(format_value(Metric::Amount, Some(1.3341e9)), "13.34亿");
        assert_eq!(format_value(Metric::MarketCap, Some(2.16e11)), "2160.00亿");
        assert_eq!(format_price("sh510300", 4.182), "4.182");
        assert_eq!(format_price("sz000001", 11.2), "11.20");
    }

    #[test]
    fn bounds_take_yi_for_amounts() {
        assert_eq!(bound("5", "最低", 1e8), Ok(Some(5e8)));
        assert_eq!(bound(" 1.5 ", "最高", 1.0), Ok(Some(1.5)));
        assert_eq!(bound("", "最低", 1e8), Ok(None));
        assert!(bound("abc", "最低", 1.0).is_err());
    }
}
