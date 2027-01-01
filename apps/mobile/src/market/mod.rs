//! The market tab: the index strip, the watchlist, search and a security's
//! detail with its price chart.

mod chart;
mod analysis;
mod auction;
mod auction_chart;
mod intraday;
mod ths;
pub(crate) mod pulse;
pub(crate) mod groups;
mod replay;
mod radar;
mod popularity;

use chrono::{DateTime, Datelike, Timelike, Utc};
use crate::theme::{
    self, AMBER, BACKGROUND, INK, LINE, NAVY, SELECTED, MUTED, RAISED, card, field, heading, icon, muted,
    paint, primary, secondary, trend,
};
use nsh_base::{button, input};
use nsh_core::prelude::*;
use std::time::{Duration, SystemTime};

use crate::{
    home::{Session, Tab},
    server::{Chart, Instrument, Quote},
};

use self::chart::chart_card;

/// The indices at the top, in order: their symbols and names.
const INDICES: [(&str, &str); 3] = [
    ("sh000001", "上证指数"),
    ("sz399001", "深证成指"),
    ("sh000300", "沪深300"),
];

/// One part of the page and what it last loaded.
#[derive(Clone, PartialEq)]
enum Part<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// What the search panel shows; the watchlist shows while `Off`.
#[derive(Clone, PartialEq)]
enum Search {
    Off,
    /// Waiting for a query.
    Idle,
    Searching,
    Ready(Vec<Instrument>),
    Failed(String),
}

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

/// Kept while other tabs are open: everything async work writes lives here.
#[derive(Clone, Copy)]
pub struct State {
    analysis: analysis::Assistant,
    auction_open: Signal<bool>,
    auction: auction::Ranking,
    groups: groups::Groups,
    started: Signal<bool>,
    indices: Signal<Part<Vec<Quote>>>,
    pulse: Signal<Option<quant_core::watch::Pulse>>,
    index_task: Task,
    watch_symbols: Signal<Vec<String>>,
    /// Whether `watch_symbols` mirrors the server's list.
    watch_known: Signal<bool>,
    watch: Signal<Part<Vec<Quote>>>,
    watch_task: Task,
    query: Signal<String>,
    search: Signal<Search>,
    search_task: Task,
    detail: Signal<Option<Instrument>>,
    quote: Signal<Part<Quote>>,
    quote_stale: Signal<bool>,
    quote_task: Task,
    chart: Signal<Part<Chart>>,
    chart_task: Task,
    period: Signal<usize>,
    range: Signal<usize>,
    adjusted: Signal<bool>,
    hover: Signal<Option<usize>>,
    /// Never busy: the main button that switches tabs does no work.
    idle: Signal<bool>,
}

impl State {
    pub(crate) fn close_detail(self) {
        self.detail.set(None);
    }

    pub(crate) fn watched(self, symbol: &str) -> bool {
        self.watch_symbols.with(|symbols| symbols.iter().any(|item| item == symbol))
    }

    pub(crate) fn in_group(self, symbol: &str) -> bool {
        self.groups.includes(symbol)
    }

    pub fn new() -> Self {
        Self {
            analysis: analysis::Assistant::new(),
            auction_open: signal(false),
            auction: auction::Ranking::new(),
            groups: groups::Groups::new(),
            started: signal(false),
            indices: signal(Part::Loading),
            pulse: signal(None),
            index_task: Task::new(),
            watch_symbols: signal(Vec::new()),
            watch_known: signal(false),
            watch: signal(Part::Loading),
            watch_task: Task::new(),
            query: signal(String::new()),
            search: signal(Search::Off),
            search_task: Task::new(),
            detail: signal(None),
            quote: signal(Part::Loading),
            quote_stale: signal(false),
            quote_task: Task::new(),
            chart: signal(Part::Loading),
            chart_task: Task::new(),
            period: signal(0),
            range: signal(0),
            adjusted: signal(true),
            hover: signal(None),
            idle: signal(false),
        }
    }
}

pub fn page(session: Session, state: State) -> impl IntoElement {
    ensure_loaded(session, state);
    view()
        .flex_1()
        .child(when(move || session.tab.get() == Tab::Monitor, move || radar::page(session, state))
            .otherwise(move || when(move || session.tab.get() == Tab::Popularity, move || popularity::page(session, state))
                .otherwise(move || list_page(session, state))))
}

pub fn with_detail(session: Session, content: impl IntoElement) -> impl IntoElement {
    let state = session.market;
    let showing = move || state.detail.with(Option::is_some);
    view()
        .flex_1()
        .child(
            view()
                .flex_1()
                .style_with(move |style| if showing() { style.invisible() } else { style })
                .child(content),
        )
        .child(when(showing, move || detail_page(session, state)))
}

pub fn stock_press(
    session: Session,
    instrument: impl Fn() -> Instrument,
) -> impl Fn(&PressEvent) {
    move |event| {
        if event.clicks == 2 {
            let stock = instrument();
            if !stock.symbol.is_empty() {
                open(session, session.market, stock);
            }
        }
    }
}

/// Loads the index strip and the watchlist the first time the tab shows.
fn ensure_loaded(session: Session, state: State) {
    if state.started.get_untracked() {
        return;
    }
    // Not tracked: this runs while the page is built.
    untracked(|| {
        state.started.set(true);
        load_indices(session, state);
        ensure_watch(session, state);
    });
}

/// Reads the watchlist unless it is read already or on its way.
fn ensure_watch(session: Session, state: State) {
    if state.watch_known.get_untracked() || state.watch_task.busy.get_untracked() {
        return;
    }
    load_watch(session, state);
}

fn load_indices(session: Session, state: State) {
    let task = state.index_task;
    session.act(task.busy, task.message, "读取指数…", async move {
        let symbols: Vec<String> = INDICES
            .iter()
            .map(|(symbol, _)| (*symbol).to_owned())
            .collect();
        let outcome = session.server.get().quotes(&symbols).await;
        match outcome {
            Ok(quotes) => state.indices.set(Part::Ready(quotes)),
            Err(error) => state.indices.set(Part::Failed(error)),
        }
        Ok(String::new())
    });
}

/// Reads the watchlist and its quotes again.
fn load_watch(session: Session, state: State) {
    let task = state.watch_task;
    session.act(task.busy, task.message, "读取自选…", async move {
        let server = session.server.get();
        let loaded = async {
            let symbols = groups::load(session, state).await?;
            state.watch_symbols.set(symbols.clone());
            state.watch_known.set(true);
            if symbols.is_empty() {
                return Ok(Vec::new());
            }
            server.quotes(&symbols).await
        };
        match loaded.await {
            Ok(quotes) => state.watch.set(Part::Ready(quotes)),
            Err(error) => state.watch.set(Part::Failed(error)),
        }
        Ok(String::new())
    });
}

/// Adds or removes a security; keeps going until the server has the new list.
fn change_watch(session: Session, state: State, instrument: Instrument, add: bool) {
    if state.groups.available.get_untracked() {
        groups::change(session, state, instrument.symbol, add);
        return;
    }
    let task = state.watch_task;
    let doing = if add {
        "加入自选…"
    } else {
        "移出自选…"
    };
    session.act(task.busy, task.message, doing, async move {
        let server = session.server.get();
        let mut symbols = if state.watch_known.get_untracked() {
            state.watch_symbols.get_untracked()
        } else {
            server.watchlist().await?
        };
        if add {
            if !symbols.contains(&instrument.symbol) {
                symbols.push(instrument.symbol.clone());
            }
        } else {
            symbols.retain(|symbol| symbol != &instrument.symbol);
        }
        let kept = server.set_watchlist(&symbols).await?;
        state.groups.prune(&kept);
        state.watch_symbols.set(kept.clone());
        state.watch_known.set(true);
        let quotes = if kept.is_empty() {
            Vec::new()
        } else {
            server.quotes(&kept).await?
        };
        state.watch.set(Part::Ready(quotes));
        Ok(String::new())
    });
}

/// Loads the quote of the open detail. Re-aims when the detail changes while
/// the request is on its way.
fn load_quote(session: Session, state: State, symbol: String) {
    let task = state.quote_task;
    session.act(task.busy, task.message, "读取行情…", async move {
        let server = session.server.get();
        let mut wanted = symbol;
        loop {
            let result = server.quotes(std::slice::from_ref(&wanted)).await;
            let Some(current) = state.detail.get_untracked() else {
                return Ok(String::new());
            };
            if current.symbol != wanted {
                wanted = current.symbol;
                continue;
            }
            let result = result.and_then(|quotes| {
                quotes
                    .into_iter()
                    .find(|quote| quote.symbol == wanted)
                    .ok_or_else(|| "没有这只标的的行情".to_owned())
            });
            match result {
                Ok(quote) => {
                    let older = state.quote.with_untracked(|current| {
                        matches!(current, Part::Ready(previous)
                        if (previous.date,previous.time) > (quote.date,quote.time))
                    });
                    state.quote_stale.set(older);
                    if older {
                        return Ok(String::new());
                    }
                    if state.period.get_untracked() == 0 {
                        state.chart.update(|part| {
                            if let Part::Ready(chart) = part {
                                chart::update_daily(chart, &quote);
                            }
                        });
                    }
                    for list in [state.watch, state.indices] {
                        list.update(|part| {
                            if let Part::Ready(quotes) = part
                                && let Some(row) =
                                    quotes.iter_mut().find(|row| row.symbol == wanted)
                            {
                                *row = quote.clone();
                            }
                        });
                    }
                    state.quote.set(Part::Ready(quote));
                }
                Err(error) => {
                    if state
                        .quote
                        .with_untracked(|part| matches!(part, Part::Ready(_)))
                    {
                        state.quote_stale.set(true);
                    } else {
                        state.quote.set(Part::Failed(error));
                    }
                }
            }
            return Ok(String::new());
        }
    });
}

fn retry_quote(session: Session, state: State, symbol: &str) {
    if state.quote_task.busy.get() {
        return;
    }
    state.quote.set(Part::Loading);
    load_quote(session, state, symbol.to_owned());
}

fn request_chart(session: Session, state: State) {
    let task = state.chart_task;
    session.act(task.busy, task.message, "读取行情…", async move {
        let server = session.server.get();
        loop {
            let Some(Instrument { symbol, .. }) = state.detail.get_untracked() else {
                return Ok(String::new());
            };
            let adjusted = state.adjusted.get_untracked();
            let period = state.period.get_untracked();
            let minutes = chart::MINUTES[period];
            let result = if ths::is_code(&symbol) {
                ths::chart(&symbol, minutes).await
            } else {
                server.chart(&symbol, adjusted && period != chart::INTRADAY, minutes).await
            };
            let Some(current) = state.detail.get_untracked() else {
                return Ok(String::new());
            };
            if current.symbol != symbol
                || state.adjusted.get_untracked() != adjusted
                || state.period.get_untracked() != period
            {
                continue;
            }
            match result {
                Ok(mut chart) => {
                    if period == 0
                        && let Part::Ready(quote) = state.quote.get_untracked()
                    {
                        chart::update_daily(&mut chart, &quote);
                    }
                    state.chart.set(Part::Ready(chart));
                }
                Err(error) => state.chart.update(|part| match part {
                    Part::Ready(chart) => chart.stale = true,
                    _ => *part = Part::Failed(error),
                }),
            }
            return Ok(String::new());
        }
    });
}

fn retry_chart(session: Session, state: State) {
    if state.chart_task.busy.get() {
        return;
    }
    state.chart.set(Part::Loading);
    request_chart(session, state);
}

/// Searches the query in the field, again if it changed while searching.
fn search(session: Session, state: State) {
    if state.query.get_untracked().trim().is_empty() {
        state.search.set(Search::Idle);
        return;
    }
    state.search.set(Search::Searching);
    let task = state.search_task;
    session.act(task.busy, task.message, "搜索中…", async move {
        let server = session.server.get();
        loop {
            let query = state.query.get_untracked().trim().to_owned();
            if query.is_empty() || !matches!(state.search.get_untracked(), Search::Searching) {
                return Ok(String::new());
            }
            let result = ths::search(&server, &query).await;
            if !matches!(state.search.get_untracked(), Search::Searching) {
                return Ok(String::new());
            }
            if state.query.get_untracked().trim() != query {
                continue;
            }
            match result {
                Ok(found) => state.search.set(Search::Ready(found)),
                Err(error) => state.search.set(Search::Failed(error)),
            }
            return Ok(String::new());
        }
    });
}

/// The quote already loaded for `symbol`, if any.
fn cached_quote(state: State, symbol: &str) -> Option<Quote> {
    let find = |part: &Part<Vec<Quote>>| match part {
        Part::Ready(list) => list.iter().find(|quote| quote.symbol == symbol).cloned(),
        _ => None,
    };
    state
        .watch
        .with_untracked(find)
        .or_else(|| state.indices.with_untracked(find))
}

/// Shows a security's detail: its quote and its chart load from here.
pub fn open(session: Session, state: State, instrument: Instrument) {
    // The star reads the watchlist, which the market tab may never have
    // loaded.
    untracked(|| ensure_watch(session, state));
    state.detail.set(Some(instrument.clone()));
    state.period.set(0);
    state.hover.set(None);
    state.range.set(0);
    state.adjusted.set(!ths::is_code(&instrument.symbol));
    state.chart.set(Part::Loading);
    state.watch_task.message.set(String::new());
    state.quote_stale.set(false);
    state
        .quote
        .set(cached_quote(state, &instrument.symbol).map_or(Part::Loading, Part::Ready));
    load_quote(session, state, instrument.symbol);
    request_chart(session, state);
}

// The list: index strip, search and either the watchlist or search results.

fn list_page(session: Session, state: State) -> impl IntoElement {
    let query_ref = element_ref();
    let shortcuts = when(move || !session.wide.get(), move || {
        view()
            .flex_row()
            .gap_2()
            .child(theme::header_button("人气雷达", state.idle, move || {
                session.tab.set(Tab::Popularity)
            }))
            .child(theme::header_button("封板雷达", state.idle, move || {
                session.tab.set(Tab::Monitor)
            }))
    });
    view()
        .flex_1()
        .child(theme::header("市场", shortcuts))
        .child(scroll().flex_1().child(
            view()
                .px_4()
                .pt_3()
                .pb_8()
                .child(crate::home::columns(
                    session.wide,
                    view()
                        .gap_3()
                        .child(indices_strip(session, state))
                        .child(pulse::panel(session, Some(state), None)),
                    view()
                        .gap_3()
                        .child(search_row(session, state, query_ref))
                        .child(
                            when(
                                move || !matches!(state.search.get(), Search::Off),
                                move || search_panel(session, state, query_ref),
                            )
                            .otherwise(move || watch_panel(session, state, query_ref)),
                        ),
                )),
        ))
}

fn indices_strip(session: Session, state: State) -> impl IntoElement {
    card(
        when(
            move || matches!(state.indices.get(), Part::Failed(_)),
            move || {
                let error = state.indices.with(|part| match part {
                    Part::Failed(error) => error.clone(),
                    _ => String::new(),
                });
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        view()
                            .flex_1()
                            .gap(px(2.0))
                            .child(text("指数暂时无法读取").text_size(px(14.0)).text_color(INK))
                            .child(
                                text(error)
                                    .text_size(px(12.0))
                                    .text_color(MUTED)
                                    .number_of_lines(1),
                            ),
                    )
                    .child(retry("retry-indices", state.index_task.busy, move || {
                        load_indices(session, state)
                    }))
            },
        )
        .otherwise(move || {
            view()
                .flex_row()
                .child(index_cell(state, INDICES[0].0, INDICES[0].1))
                .child(view().w(px(1.0)).bg(LINE))
                .child(index_cell(state, INDICES[1].0, INDICES[1].1))
                .child(view().w(px(1.0)).bg(LINE))
                .child(index_cell(state, INDICES[2].0, INDICES[2].1))
        }),
    )
}

fn index_cell(state: State, symbol: &'static str, name: &'static str) -> impl IntoElement {
    let find = move || {
        state.indices.with(|part| match part {
            Part::Ready(list) => list.iter().find(|quote| quote.symbol == symbol).cloned(),
            _ => None,
        })
    };
    view()
        .flex_1()
        .items_center()
        .gap(px(1.0))
        .child(text(name).text_size(px(12.0)).text_color(MUTED))
        .child(
            text(move || {
                find().map_or_else(|| "—".to_owned(), |quote| format_price(symbol, quote.price))
            })
            .text_size(px(16.0))
            .font_weight(FontWeight::SEMIBOLD)
            .tabular_nums()
            .text_color(move || paint(if find().is_some() { INK } else { MUTED })),
        )
        .child(
            text(move || {
                find().map_or_else(|| "—".to_owned(), |quote| format_percent(quote.change_pct))
            })
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .tabular_nums()
            .text_color(move || paint(find().map_or(MUTED, |quote| trend(quote.change_pct)))),
        )
}

fn search_row(session: Session, state: State, query_ref: ElementRef) -> impl IntoElement {
    let submit = move || search(session, state);
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            view().flex_1().child(field(
                input()
                    .test_id("query")
                    .element_ref(&query_ref)
                    .placeholder("搜索代码或名称，如 510300")
                    .return_key_type(ReturnKeyType::Search)
                    .auto_capitalize(AutoCapitalize::None)
                    .auto_correct(false)
                    .value(move || state.query.get())
                    .on_change(move |text: &str| state.query.set(text.to_owned()))
                    .on_submit(move |_: &str| submit()),
            )),
        )
        .child(secondary("搜索", state.search_task.busy, submit))
}

fn watch_panel(session: Session, state: State, query_ref: ElementRef) -> impl IntoElement {
    auction::refresh(session, state.auction);
    spawn(async move {
        loop {
            timer(quote_interval()).await;
            if state.watch_task.busy.get_untracked() || state.detail.get_untracked().is_some() {
                continue;
            }
            let symbols = state.watch_symbols.get_untracked();
            if symbols.is_empty() { continue; }
            if let Ok(updates) = session.server.get().quotes(&symbols).await
                && state.watch_symbols.get_untracked() == symbols
            {
                state.watch.update(|part| {
                    if let Part::Ready(rows) = part {
                        for quote in updates {
                            if let Some(row) = rows.iter_mut().find(|row| row.symbol == quote.symbol) {
                                if (quote.date, quote.time) >= (row.date, row.time) {
                                    *row = quote;
                                }
                            } else {
                                rows.push(quote);
                            }
                        }
                    }
                });
            }
        }
    });
    view()
        .gap(px(8.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(heading("自选"))
                .child(
                    text(watch_date(state))
                        .text_size(px(12.0))
                        .text_color(MUTED)
                        .tabular_nums(),
                )
                .child(view().flex_1())
                .child(link_button("AI 分析", NAVY, "watch-ai", state.idle, move || {
                    state.analysis.open.update(|open| *open = !*open);
                }))
                .child(link_button(
                    "刷新",
                    NAVY,
                    "refresh",
                    state.watch_task.busy,
                    move || load_watch(session, state),
                )),
        )
        .child(when(move || state.analysis.open.get(), move || analysis::panel(session, state)))
        .child(groups::panel(session, state))
        .child(when(move || state.auction_open.get(), move || auction::panel(session, state.auction)))
        .child(notice(state.watch_task))
        .child(
            when(
                move || matches!(state.watch.get(), Part::Loading),
                move || loading_card("读取自选…"),
            )
            .otherwise(move || {
                when(
                    move || matches!(state.watch.get(), Part::Failed(_)),
                    move || {
                        let error = state.watch.with(|part| match part {
                            Part::Failed(error) => error.clone(),
                            _ => String::new(),
                        });
                        error_card(error, state.watch_task.busy, "retry-watch", move || {
                            load_watch(session, state)
                        })
                    },
                )
                .otherwise(move || {
                    when(
                        move || {
                            state.watch_symbols.with(Vec::is_empty)
                        },
                        move || empty_watch(state, query_ref),
                    )
                    .otherwise(move || when(
                        move || state.watch.with(|part| matches!(part, Part::Ready(list) if list.is_empty())),
                        || hint_card("暂无行情，可在自选管理中查看代码"),
                    ).otherwise(move || groups::list(session, state)))
                })
            }),
        )
}

fn watch_date(state: State) -> impl Fn() -> String + Copy {
    move || {
        state.watch.with(|part| match part {
            Part::Ready(list) => list
                .iter()
                .map(|quote| quote.date)
                .max()
                .map(|date| date.to_string())
                .unwrap_or_default(),
            _ => String::new(),
        })
    }
}

fn empty_watch(state: State, query_ref: ElementRef) -> impl IntoElement {
    card(
        view()
            .items_center()
            .gap(px(8.0))
            .py(px(12.0))
            .child(
                text("自选里还没有标的")
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(INK),
            )
            .child(
                text("搜索代码或名称，把常看的加入自选")
                    .text_size(px(13.0))
                    .text_color(MUTED)
                    .text_center(),
            )
            .child(view().mt(px(4.0)).w_full().child(primary(
                "搜索标的",
                state.search_task.busy,
                move || {
                    state.search.set(Search::Idle);
                    query_ref.focus();
                },
            ))),
    )
}

fn watch_row(session: Session, state: State, quote: ReadSignal<Quote>) -> impl IntoElement {
    let symbol = quote.with_untracked(|quote| quote.symbol.clone());
    let score = move || quote.with(|row| state.auction.score(&row.symbol));
    view()
        .test_id(&format!("row-{symbol}"))
        .role(AccessibilityRole::Button)
        .w_full()
        .py(px(10.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .active(|style| style.opacity(0.7))
        .on_press(move || {
            let instrument = quote.with_untracked(|quote| Instrument {
                symbol: quote.symbol.clone(),
                name: quote.name.clone(),
            });
            open(session, state, instrument);
        })
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(
                    text(move || quote.with(|quote| quote.name.clone()))
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(INK)
                        .number_of_lines(1),
                )
                .child(
                    text(move || quote.with(|quote| quote.symbol.clone()))
                        .text_size(px(12.0))
                        .text_color(MUTED)
                        .tabular_nums(),
                ),
        )
        .child(
            text(move || quote.with(|quote| format_price(&quote.symbol, quote.price)))
                .w(px(60.0))
                .text_right()
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .tabular_nums()
                .text_color(INK),
        )
        .child(
            text(move || quote.with(|quote| format_percent(quote.change_pct)))
                .w(px(58.0))
                .text_right()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .tabular_nums()
                .text_color(move || paint(quote.with(|quote| trend(quote.change_pct)))),
        )
        .child(
            text(move || score().map_or_else(|| "—".to_owned(), |value| value.0))
                .w(px(76.0))
                .text_right()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .tabular_nums()
                .text_color(move || paint(score().map_or(MUTED, |value| trend(value.1)))),
        )
}

fn search_panel(session: Session, state: State, query_ref: ElementRef) -> impl IntoElement {
    view()
        .gap(px(8.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(heading("搜索结果"))
                .child(view().flex_1())
                .child(back_to_watch(state)),
        )
        .child(notice(state.watch_task))
        .child(
            when(
                move || matches!(state.search.get(), Search::Idle),
                move || hint_card("在上方输入代码或名称，搜索后加入自选"),
            )
            .otherwise(move || {
                when(
                    move || matches!(state.search.get(), Search::Searching),
                    move || loading_card("搜索中…"),
                )
                .otherwise(move || {
                    when(
                        move || matches!(state.search.get(), Search::Failed(_)),
                        move || {
                            let error = state.search.with(|found| match found {
                                Search::Failed(error) => error.clone(),
                                _ => String::new(),
                            });
                            error_card(error, state.search_task.busy, "retry-search", move || {
                                search(session, state)
                            })
                        },
                    )
                    .otherwise(move || {
                        when(
                            move || {
                                state.search.with(
                                    |found| matches!(found, Search::Ready(list) if list.is_empty()),
                                )
                            },
                            move || hint_card("没有找到相关标的，换个代码或名称试试"),
                        )
                        .otherwise(move || search_results(session, state, query_ref))
                    })
                })
            }),
        )
}

fn back_to_watch(state: State) -> impl IntoElement {
    button()
        .test_id("back-to-watch")
        .h(px(44.0))
        .px(px(4.0))
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .rounded(px(8.0))
        .active(|style| style.opacity(0.7))
        .on_press(move || {
            state.search.set(Search::Off);
            state.query.set(String::new());
        })
        .child(icon::icon(icon::BACK, 16.0, NAVY))
        .child(
            text("返回自选")
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(NAVY),
        )
}

fn search_results(session: Session, state: State, query_ref: ElementRef) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    let rows = move || {
        let found = state.search.with(|found| match found {
            Search::Ready(list) => list.clone(),
            _ => Vec::new(),
        });
        sort.apply(found, |order, left, right| match order.column {
            0 => order.cmp(&left.name, &right.name),
            _ => order.cmp(&left.symbol, &right.symbol),
        })
    };
    card(view().child(sort.headings(&[("名称", false), ("代码", false)])).child(each(
        rows,
        |item: &Instrument| item.symbol.clone(),
        move |item, index| {
            let row = view().child(when(move || index.get() > 0, divider));
            let symbol = item.with_untracked(|item| item.symbol.clone());
            if !ths::is_code(&symbol) {
                return row.child(result_row(session, state, item, query_ref));
            }
            let content = view()
                .flex_1()
                .test_id(&format!("result-{symbol}"))
                .role(AccessibilityRole::Button)
                .on_press(move || {
                    query_ref.blur();
                    open(session, state, item.get_untracked());
                });
            let content = if symbol == "883900" {
                content.child(pulse::index_result(state.pulse))
            } else {
                content.py_2().gap_1()
                    .child(text(move || item.with(|item| item.name.clone())).text_color(INK))
                    .child(muted(format!("同花顺 {symbol}")))
            };
            row.child(
                view().flex_row().items_center().gap_2().child(content).child(star_button(
                    session, state, item.get_untracked(), &format!("add-{symbol}"),
                )),
            )
        },
    )))
}

fn result_row(
    session: Session,
    state: State,
    item: ReadSignal<Instrument>,
    query_ref: ElementRef,
) -> impl IntoElement {
    let symbol = item.with_untracked(|item| item.symbol.clone());
    let listed = symbol.clone();
    view()
        .test_id(&format!("result-{symbol}"))
        .role(AccessibilityRole::Button)
        .w_full()
        .py(px(6.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .active(|style| style.opacity(0.7))
        .on_press(move || {
            query_ref.blur();
            open(session, state, item.with_untracked(|item| item.clone()));
        })
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(
                    text(move || item.with(|item| item.name.clone()))
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(INK)
                        .number_of_lines(1),
                )
                .child(
                    text(move || item.with(|item| item.symbol.clone()))
                        .text_size(px(12.0))
                        .text_color(MUTED)
                        .tabular_nums(),
                ),
        )
        .child(
            when(
                move || {
                    state
                        .watch_symbols
                        .with(|list| list.iter().any(|item| *item == listed))
                },
                move || {
                    text("已加入")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(MUTED)
                },
            )
            .otherwise(move || add_button(session, state, item, symbol.clone())),
        )
}

fn add_button(
    session: Session,
    state: State,
    item: ReadSignal<Instrument>,
    symbol: String,
) -> impl IntoElement {
    button()
        .test_id(&format!("add-{symbol}"))
        .h(px(44.0))
        .px(px(12.0))
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .bg(SELECTED)
        .opacity(move || {
            if state.watch_task.busy.get() {
                0.5_f32
            } else {
                1.0
            }
        })
        .active(|style| style.opacity(0.8))
        .on_press(move || {
            if !state.watch_task.busy.get() {
                change_watch(
                    session,
                    state,
                    item.with_untracked(|item| item.clone()),
                    true,
                );
            }
        })
        .child(
            text("加自选")
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(NAVY),
        )
}

// The detail: quote, chart and the way to the strategy page.

fn quote_interval() -> Duration {
    let now = DateTime::<Utc>::from(SystemTime::now()) + chrono::Duration::hours(8);
    let trading = now.weekday().number_from_monday() <= 5
        && matches!(now.hour()*60 + now.minute(), 555..=691 | 780..=901);
    Duration::from_secs(if trading { 3 } else { 60 })
}

fn detail_page(session: Session, state: State) -> impl IntoElement {
    spawn(async move {
        let mut last_minute = None;
        loop {
            timer(quote_interval()).await;
            let Some(item) = state.detail.get_untracked() else {
                break;
            };
            let index = ths::is_code(&item.symbol);
            load_quote(session, state, item.symbol);
            let minute = DateTime::<Utc>::from(SystemTime::now()).timestamp() / 60;
            if last_minute.replace(minute) != Some(minute)
                && (state.period.get_untracked() != 0 || index)
            {
                request_chart(session, state);
            }
        }
    });
    let instrument = state.detail.get_untracked().unwrap_or_else(|| Instrument {
        symbol: String::new(),
        name: String::new(),
    });
    let strategy_instrument = instrument.clone();
    let index = ths::is_code(&instrument.symbol);
    let supports_strategy = !index && !instrument.symbol.starts_with("bj");
    let replay = replay::Replay::new();
    view()
        .absolute()
        .inset(px(0.0))
        .bg(BACKGROUND)
        .child(
            scroll().flex_1().child(
                view()
                    .px_4()
                    .pb_2()
                    .gap(px(10.0))
                    .child(view().flex_row().items_center().child(back_button(state)))
                    .child(crate::home::columns(
                        session.wide,
                        quote_card(session, state, &instrument),
                        chart_card(session, state, replay),
                    ))
                    .when(!index && !instrument.symbol.starts_with("sh000") && !instrument.symbol.starts_with("sz399"), |page| {
                        page.child(auction_chart::panel(session, instrument.symbol.clone()))
                    })
                    .child(when(
                        move || !index && state.period.get() != chart::INTRADAY,
                        move || order_book(state),
                    ))
                    .child(when(
                        move || supports_strategy && session.health.with(|health| health.ticks.is_some()),
                        move || replay::panel(session, state, replay),
                    )),
            ),
        )
        // Stays in view while the quote and chart scroll.
        .when(supports_strategy && session.tab.get_untracked() != Tab::Strategy, |page| page.child(
            view()
                .px_4()
                .pt_2()
                .pb_3()
                .border_t(px(1.0))
                .border_color(LINE)
                .child(primary("用它写策略", state.idle, move || {
                    session.write_strategy(strategy_instrument.clone())
                })),
        ))
}

fn back_button(state: State) -> impl IntoElement {
    button()
        .test_id("back")
        .h(px(44.0))
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .pr(px(8.0))
        .rounded(px(8.0))
        .active(|style| style.opacity(0.7))
        .on_press(move || state.close_detail())
        .child(icon::icon(icon::BACK, 20.0, NAVY))
        .child(
            text("返回")
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(NAVY),
        )
}

fn order_book(state: State) -> impl IntoElement {
    let columns = [true, false].map(|buy| {
        let labels = if buy {
            ["买一", "买二", "买三", "买四", "买五"]
        } else {
            ["卖一", "卖二", "卖三", "卖四", "卖五"]
        };
        let rows = labels
            .into_iter()
            .enumerate()
            .map(|(index, label)| {
                let level = move || {
                    state.quote.with(|part| {
                        let Part::Ready(quote) = part else {
                            return None;
                        };
                        let (price, size) = if buy {
                            quote.bids[index]
                        } else {
                            quote.asks[index]
                        }?;
                        Some((
                            format_price(&quote.symbol, price),
                            size,
                            trend(price - quote.prev_close),
                        ))
                    })
                };
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(text(label).text_size(px(12.0)).text_color(MUTED))
                    .child(
                        text(move || level().map(|entry| entry.0).unwrap_or_else(|| "—".into()))
                            .tabular_nums()
                            .text_size(px(13.0))
                            .text_color(move || paint(level().map_or(MUTED, |entry| entry.2))),
                    )
                    .child(
                        text(move || {
                            level()
                                .map(|entry| entry.1.to_string())
                                .unwrap_or_else(|| "—".into())
                        })
                        .tabular_nums()
                        .text_size(px(12.0))
                        .text_color(INK),
                    )
            })
            .collect::<Vec<_>>();
        view().flex_1().gap(px(7.0)).child(rows)
    });
    card(
        view()
            .gap(px(9.0))
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(heading("五档盘口"))
                    .child(
                        text(move || {
                            state.quote.with(|part| match part {
                                Part::Ready(_) if state.quote_stale.get() => {
                                    "报价暂未更新".to_owned()
                                }
                                Part::Ready(quote)
                                    if quote
                                        .bids
                                        .iter()
                                        .chain(&quote.asks)
                                        .all(Option::is_none) =>
                                {
                                    "暂无挂单数据".to_owned()
                                }
                                Part::Ready(quote) => quote.time.map_or_else(
                                    || quote.date.to_string(),
                                    |time| time.to_string(),
                                ),
                                _ => "暂无报价".to_owned(),
                            })
                        })
                        .text_size(px(12.0))
                        .text_color(MUTED),
                    ),
            )
            .child(view().flex_row().gap(px(14.0)).child(Vec::from(columns)))
            .child(
                text("价格 / 挂单量（行情源单位）")
                    .text_size(px(11.0))
                    .text_color(MUTED),
            ),
    )
}

fn quote_card(session: Session, state: State, instrument: &Instrument) -> impl IntoElement {
    let symbol = instrument.symbol.clone();
    let code = symbol.clone();
    let fallback_name = instrument.name.clone();
    let starred = instrument.clone();
    card(
        view()
            .gap(px(10.0))
            .child(
                view()
                    .flex_row()
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        view()
                            .flex_1()
                            .gap(px(2.0))
                            .child(
                                text(move || match state.quote.get() {
                                    Part::Ready(quote) => quote.name.clone(),
                                    _ => fallback_name.clone(),
                                })
                                .text_size(px(20.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(INK)
                                .number_of_lines(1),
                            )
                            .child(
                                text(symbol)
                                    .text_size(px(13.0))
                                    .text_color(MUTED)
                                    .tabular_nums(),
                            ),
                    )
                    .when(!starred.symbol.starts_with("bj"), |row| {
                        row.child(star_button(session, state, starred, "star"))
                    }),
            )
            .child(notice(state.watch_task))
            .child(quote_price(session, state, &code))
            .child(when(move || state.quote.with(|part|matches!(part, Part::Ready(quote) if quote.limit_state.label().is_some())), move || {
                muted(move || state.quote.with(|part|match part {
                    Part::Ready(quote) => quote.limit_state.label().unwrap_or_default(),
                    _ => "",
                }))
            }))
            .child(when(
                move || state.quote_stale.get(),
                || muted("报价更新失败，显示上次行情"),
            ))
            .child(when(
                move || matches!(state.quote.get(), Part::Ready(_)),
                move || {
                    view()
                        .gap(px(10.0))
                        .child(divider())
                        .child(quote_stats(state))
                },
            )),
    )
}

fn quote_price(session: Session, state: State, symbol: &str) -> impl IntoElement {
    let symbol = symbol.to_owned();
    let retry_symbol = symbol.clone();
    view()
        .gap(px(2.0))
        .child(
            text(move || match state.quote.get() {
                Part::Ready(quote) => format_price(&quote.symbol, quote.price),
                _ => "—".to_owned(),
            })
            .text_size(px(32.0))
            .font_weight(FontWeight::SEMIBOLD)
            .tabular_nums()
            .text_color(move || {
                paint(if matches!(state.quote.get(), Part::Ready(_)) {
                    INK
                } else {
                    MUTED
                })
            }),
        )
        .child(
            when(
                move || matches!(state.quote.get(), Part::Loading),
                move || muted("读取行情…"),
            )
            .otherwise(move || {
                let retry_symbol = retry_symbol.clone();
                let symbol = symbol.clone();
                when(
                    move || matches!(state.quote.get(), Part::Failed(_)),
                    move || {
                        let error = state.quote.with(|part| match part {
                            Part::Failed(error) => error.clone(),
                            _ => String::new(),
                        });
                        let retry_symbol = retry_symbol.clone();
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(text(error).text_size(px(13.0)).text_color(MUTED).flex_1())
                            .child(retry("retry-quote", state.quote_task.busy, move || {
                                retry_quote(session, state, &retry_symbol)
                            }))
                    },
                )
                .otherwise(move || trend_line(state, symbol.clone()))
            }),
        )
}

fn trend_line(state: State, symbol: String) -> impl IntoElement {
    let change = move || {
        state.quote.with(|part| match part {
            Part::Ready(quote) => Some(quote.price - quote.prev_close),
            _ => None,
        })
    };
    let color = move || paint(change().map_or(MUTED, trend));
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(
            text(move || change().map_or_else(String::new, |value| format_change(&symbol, value)))
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .tabular_nums()
                .text_color(color),
        )
        .child(
            text(move || {
                state.quote.with(|part| match part {
                    Part::Ready(quote) => format_percent(quote.change_pct),
                    _ => String::new(),
                })
            })
            .text_size(px(15.0))
            .font_weight(FontWeight::SEMIBOLD)
            .tabular_nums()
            .text_color(color),
        )
        .child(muted(move || {
            SharedString::from(state.quote.with(|part| match part {
                Part::Ready(quote) => match quote.time {
                    Some(time) => format!("{} {time}", quote.date),
                    None => quote.date.to_string(),
                },
                _ => String::new(),
            }))
        }))
}

#[derive(Clone, PartialEq)]
struct Stat {
    label: &'static str,
    value: String,
}

/// The quote's figures in display order, without the ones it does not have.
fn stats(quote: &Quote) -> Vec<Stat> {
    let mut stats = vec![
        Stat {
            label: "今开",
            value: format_price(&quote.symbol, quote.open),
        },
        Stat {
            label: "最高",
            value: format_price(&quote.symbol, quote.high),
        },
        Stat {
            label: "最低",
            value: format_price(&quote.symbol, quote.low),
        },
    ];
    if ths::is_code(&quote.symbol) {
        stats.push(Stat { label: "昨收", value: format_price(&quote.symbol, quote.prev_close) });
    } else {
        stats.push(Stat { label: "成交额", value: format_amount(quote.amount) });
    }
    if let Some(turnover) = quote.turnover {
        stats.push(Stat {
            label: "换手率",
            value: format!("{turnover:.2}%"),
        });
    }
    if let Some(pe) = quote.pe {
        stats.push(Stat {
            label: "市盈率",
            value: format!("{pe:.2}"),
        });
    }
    if let Some(pb) = quote.pb {
        stats.push(Stat {
            label: "市净率",
            value: format!("{pb:.2}"),
        });
    }
    if let Some(cap) = quote.market_cap {
        stats.push(Stat {
            label: "总市值",
            value: format_amount(cap),
        });
    }
    stats
}

fn quote_stats(state: State) -> impl IntoElement {
    view().flex_row().flex_wrap().gap_y(px(8.0)).child(each(
        move || {
            state.quote.with(|part| match part {
                Part::Ready(quote) => stats(quote),
                _ => Vec::new(),
            })
        },
        |stat: &Stat| stat.label,
        |stat, _| {
            view()
                .w(relative(1.0 / 3.0))
                .pr(px(8.0))
                .gap(px(2.0))
                .child(
                    text(stat.with_untracked(|stat| stat.label))
                        .text_size(px(11.5))
                        .text_color(MUTED),
                )
                .child(
                    text(move || stat.with(|stat| stat.value.clone()))
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(INK),
                )
        },
    ))
}

fn star_button(session: Session, state: State, instrument: Instrument, id: &str) -> impl IntoElement {
    let symbol: SharedString = instrument.symbol.clone().into();
    let in_watch = move || {
        state
            .watch_symbols
            .with(|list| list.iter().any(|item| item.as_str() == &*symbol))
    };
    let fill = in_watch.clone();
    let star = in_watch.clone();
    let label = in_watch.clone();
    let label_color = in_watch;
    button()
        .test_id(id)
        .h(px(44.0))
        .px(px(12.0))
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .rounded(px(10.0))
        .bg(move || paint(if fill() { SELECTED } else { RAISED }))
        .opacity(move || {
            if state.watch_task.busy.get() {
                0.5_f32
            } else {
                1.0
            }
        })
        .active(|style| style.opacity(0.8))
        .on_press(move || {
            if state.watch_task.busy.get() {
                return;
            }
            let listed = state
                .watch_symbols
                .with_untracked(|list| list.contains(&instrument.symbol));
            change_watch(session, state, instrument.clone(), !listed);
        })
        .child(icon::icon(icon::STAR, 16.0, move || {
            paint(if star() { AMBER } else { MUTED })
        }))
        .child(
            text(move || if label() { "已自选" } else { "加自选" })
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || paint(if label_color() { AMBER } else { INK })),
        )
}

// Pieces shared by the parts.

fn divider() -> impl IntoElement {
    view().w_full().h(px(1.0)).bg(LINE)
}

fn link_button(
    label: &'static str,
    color: Rgba,
    id: &str,
    busy: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(id)
        .h(px(44.0))
        .px(px(8.0))
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .opacity(move || if busy.get() { 0.5_f32 } else { 1.0 })
        .active(|style| style.opacity(0.7))
        .on_press(move || {
            if !busy.get() {
                on_press();
            }
        })
        .child(
            text(label)
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color),
        )
}

fn retry(id: &str, busy: Signal<bool>, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .test_id(id)
        .h(px(44.0))
        .px_4()
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .bg(RAISED)
        .opacity(move || if busy.get() { 0.5_f32 } else { 1.0 })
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

fn hint_card(label: &'static str) -> impl IntoElement {
    card(
        view().py(px(18.0)).items_center().justify_center().child(
            text(label)
                .text_size(px(13.5))
                .text_color(MUTED)
                .text_center(),
        ),
    )
}

fn error_card(
    error: String,
    busy: Signal<bool>,
    id: &str,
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
            .child(retry(id, busy, on_retry)),
    )
}

// Numbers as the market shows them.

/// Prices of ETFs have three decimals, those of shares and indices two.
fn symbol_decimals(symbol: &str) -> usize {
    if symbol.starts_with("sh5") || symbol.starts_with("sz15") || ths::is_code(symbol) {
        3
    } else {
        2
    }
}

fn format_price(symbol: &str, value: f64) -> String {
    format_number(value, symbol_decimals(symbol))
}

/// `1,435.20`: thousands grouped, with `decimals` places.
fn format_number(value: f64, decimals: usize) -> String {
    group_thousands(&format!("{:.*}", decimals, value))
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

/// `+0.052` in the symbol's decimals, signed.
fn format_change(symbol: &str, value: f64) -> String {
    let body = format_price(symbol, value.abs());
    if value > 0.0 {
        format!("+{body}")
    } else if value < 0.0 {
        format!("-{body}")
    } else {
        body
    }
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
    fn prices_show_etfs_with_three_decimals() {
        assert_eq!(symbol_decimals("sh510300"), 3);
        assert_eq!(symbol_decimals("sz159915"), 3);
        assert_eq!(symbol_decimals("sh600519"), 2);
        assert_eq!(symbol_decimals("sz000001"), 2);
        assert_eq!(symbol_decimals("sh000001"), 2);
        assert_eq!(format_price("sh510300", 4.182), "4.182");
        assert_eq!(format_price("sh600519", 1435.2), "1,435.20");
        assert_eq!(format_price("sh000001", 3342.01), "3,342.01");
        assert_eq!(format_price("sh510300", 1234.5), "1,234.500");
    }

    #[test]
    fn changes_keep_their_sign() {
        assert_eq!(format_percent(1.26), "+1.26%");
        assert_eq!(format_percent(-0.52), "-0.52%");
        assert_eq!(format_percent(0.0), "0.00%");
        assert_eq!(format_percent(-0.001), "0.00%");
        assert_eq!(format_change("sh510300", 0.052), "+0.052");
        assert_eq!(format_change("sh510300", -0.052), "-0.052");
        assert_eq!(format_change("sh600519", 0.0), "0.00");
        assert_eq!(format_change("sh600519", -12.5), "-12.50");
    }

    #[test]
    fn amounts_use_wan_and_yi() {
        assert_eq!(format_amount(500.0), "500");
        assert_eq!(format_amount(12_345.0), "1.23万");
        assert_eq!(format_amount(915_200.0), "91.52万");
        assert_eq!(format_amount(1_334_100_000.0), "13.34亿");
        assert_eq!(format_amount(255_776_000_000.0), "2557.76亿");
        assert_eq!(format_amount(1_800_000_000_000.0), "1.80万亿");
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(group_thousands("0.00"), "0.00");
        assert_eq!(group_thousands("999.999"), "999.999");
        assert_eq!(group_thousands("1000"), "1,000");
        assert_eq!(group_thousands("-1234567.5"), "-1,234,567.5");
    }
}
