mod alerts;
mod auction_ai;
mod pulse;
mod turnover;
mod popularity;
mod radar;
mod scan;
mod reversal;
mod briefing;
mod screen_drafts;
mod sentiment;
mod ticks;
mod watch_analysis;

use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use quant_core::{
    adjust::{adjustments, cumulative},
    backtest::{self, BacktestConfig, BacktestResult},
    bar::{Bar, PRICE_SCALE},
    review::{Review, ReviewPage},
    screener::{Screen, ScreenRow},
    strategy::{self, StrategySpec},
    template,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::{
    ai::Model,
    market::{Instrument, Market, MinuteBar, Quote, settled_day},
    store::{AiRun, History, SavedStrategy, Store},
    sync::{SyncStatus, Syncer, blocking},
};

const MAX_REQUEST: usize = 2_000;
const MAX_SYMBOLS: usize = 200;
/// Between a sync's requests; the first one takes about an hour with it.
const SYNC_PAUSE: Duration = Duration::from_millis(300);

pub struct Services {
    pub store: Store,
    pub market: Market,
    pub model: Option<Model>,
    pub sync: Syncer,
    /// One model request at a time: a home GPU cannot serve more.
    ai_turn: Arc<Semaphore>,
    watch_analyses: watch_analysis::Runs,
    changes: tokio::sync::watch::Sender<()>,
    ticks: Option<Arc<ticks::Recorder>>,
    scan: scan::Cache,
}

impl Services {
    pub fn with_ticks(
        mut self,
        data: &std::path::Path,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        self.ticks = Some(Arc::new(
            ticks::Recorder::open(data).map_err(std::io::Error::other)?,
        ));
        Ok(self)
    }
    pub fn new(store: Store, market: Market, model: Option<Model>) -> Self {
        let sync = Syncer::new(store.clone(), Arc::new(market.clone()), SYNC_PAUSE);
        Self::with_sync(store, market, sync, model)
    }

    /// Takes the syncer as built, so tests can give it a fake source.
    pub fn with_sync(store: Store, market: Market, sync: Syncer, model: Option<Model>) -> Self {
        Self {
            store,
            market,
            model,
            sync,
            ai_turn: Arc::new(Semaphore::new(1)),
            watch_analyses: watch_analysis::Runs::default(),
            changes: tokio::sync::watch::channel(()).0,
            ticks: None,
            scan: scan::Cache::default(),
        }
    }

    async fn minutes(
        &self,
        symbol: &str,
        minutes: u8,
        now: i64,
    ) -> Result<(Vec<MinuteBar>, bool), ApiError> {
        let expected = expected_end(beijing(now), minutes);
        let fetched = self.store.minute_fetch(symbol, minutes)?;
        let fresh = fetched.is_some_and(|(last, end)| {
            last / 60 == now / 60 && (now - last < 2 || expected.is_none_or(|due| end >= due))
        });
        let mut stale = false;
        let mut update = None;
        if !fresh {
            match self.market.minute_bars(symbol, minutes, now).await {
                Ok(bars) => update = Some(bars),
                Err(error) if fetched.is_some() => {
                    eprintln!("{symbol} {minutes}m: keeping old data: {error}");
                    stale = true;
                }
                Err(error) => return Err(ApiError(StatusCode::BAD_GATEWAY, error)),
            }
        }
        let store = self.store.clone();
        let symbol = symbol.to_owned();
        let bars = blocking(move || {
            if let Some(rows) = update {
                store.save_minutes(&symbol, minutes, &rows, now)?;
            }
            store.minute_bars(&symbol, minutes)
        })
        .await?;
        let late = expected.is_some_and(|due| {
            bars.last()
                .is_none_or(|row| row.bar.date.and_time(row.time) < due)
        });
        Ok((bars, stale || late))
    }

    /// Stored history, fetched again once a new trading day has settled.
    /// The flag tells that this failed and the data is old.
    async fn history(&self, symbol: &str) -> Result<(History, bool), ApiError> {
        let now = unix_now();
        let stored = self.store.history(symbol)?;
        if let Some(history) = &stored
            && settled_day(history.fetched_at) == settled_day(now)
        {
            return Ok((stored.expect("checked above"), false));
        }
        let fetched = async {
            Ok::<_, String>(History {
                bars: self.market.bars(symbol, now).await?,
                factors: self.market.factors(symbol).await?,
                fetched_at: now,
            })
        };
        match (fetched.await, stored) {
            (Ok(history), _) => {
                self.store.save_history(symbol, &history)?;
                // Read back, as older bars may be stored than were fetched.
                let history = self.store.history(symbol)?.unwrap_or(history);
                Ok((history, false))
            }
            (Err(error), Some(stored)) => {
                eprintln!("{symbol}: keeping old data: {error}");
                Ok((stored, true))
            }
            (Err(error), None) => Err(ApiError(StatusCode::BAD_GATEWAY, error)),
        }
    }
}

type Shared = State<Arc<Services>>;
type Reply<T> = Result<Json<T>, ApiError>;

pub struct ApiError(StatusCode, String);

impl ApiError {
    fn bad(message: impl Into<String>) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, message.into())
    }

    fn internal(message: String) -> Self {
        eprintln!("{message}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, message)
    }

    fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "没有找到".to_owned())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(error: rusqlite::Error) -> Self {
        eprintln!("database: {error}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "数据库读写失败，请查看服务日志".to_owned(),
        )
    }
}

pub fn routes(services: Arc<Services>) -> Router {
    if let Some(recorder) = &services.ticks {
        briefing::start(services.store.clone());
        radar::start(Arc::downgrade(&services));
        scan::start(Arc::downgrade(&services));
        popularity::start(Arc::downgrade(&services));
        turnover::start(Arc::downgrade(&services));
        ticks::start_archive(Arc::downgrade(recorder));
    }
    alerts::start(Arc::downgrade(&services));
    auction_ai::start(Arc::downgrade(&services));
    reversal::start(Arc::downgrade(&services));
    pulse::start(Arc::downgrade(&services));
    Router::new()
        .route("/api/v1/briefing", get(briefing::list))
        .route("/api/v1/briefing/{id}/ack", post(briefing::ack))
        .route("/api/v1/briefing/daily",post(briefing::generate))
        .route("/api/v1/alerts", get(alerts::list).post(alerts::configure))
        .route("/api/v1/alerts/ws", get(alerts::subscribe))
        .route("/api/v1/market/pulse", get(pulse::report))
        .route("/api/v1/market/radar", get(radar::report))
        .route("/api/v1/market/scan", get(scan::report))
        .route("/api/v1/market/popularity", get(popularity::report).post(popularity::refresh))
        .route("/api/v1/market/events/{id}/ack", post(alerts::read_event))
        .route("/api/v1/alerts/price", post(alerts::price))
        .route("/api/v1/alerts/{id}/ack", post(alerts::ack))
        .route("/api/v1/health", get(health))
        .route("/api/v1/reviews", get(reviews).post(start_review))
        .route("/api/v1/reviews/{id}", get(review))
        .route("/api/v1/instruments", get(instruments))
        .route("/api/v1/quotes", get(quotes))
        .route("/api/v1/ticks/{symbol}", get(ticks::series))
        .route("/api/v1/research/batch", post(ticks::batch))
        .route("/api/v1/research/review", post(ticks::review))
        .route("/api/v1/charts/{symbol}", get(chart))
        .route("/api/v1/charts/{symbol}/auction", get(auction_series))
        .route("/api/v1/watchlist", get(watchlist).put(set_watchlist))
        .route("/api/v1/watchlist/auction", get(watch_auction))
        .route("/api/v1/watchlist/groups", get(groups).post(edit_groups))
        .route("/api/v1/watchlist/analysis", post(watch_analysis::start))
        .route("/api/v1/watchlist/analysis/{id}", get(watch_analysis::get))
        .route("/api/v1/templates", get(templates))
        .route("/api/v1/strategies", get(strategies).post(save_strategy))
        .route("/api/v1/strategies/{id}", delete(delete_strategy))
        .route("/api/v1/backtests", post(run_backtest))
        .route("/api/v1/screener/query", post(screen_query))
        .route("/api/v1/screener/sentiment", get(sentiment))
        .route("/api/v1/screener/sentiment/rules", get(sentiment::rules).post(sentiment::apply))
        .route("/api/v1/screener/sentiment/edits", post(sentiment::start))
        .route("/api/v1/screener/sentiment/edits/{id}", get(sentiment::edit))
        .route("/api/v1/screener/auction", get(auction))
        .route("/api/v1/screener/auction-reversal", get(reversal::report))
        .route("/api/v1/screener/drafts", post(screen_drafts::start).get(screen_drafts::saved))
        .route("/api/v1/screener/drafts/{id}", get(screen_drafts::get).post(screen_drafts::save))
        .route("/api/v1/screener/sync", post(start_sync))
        .route("/api/v1/screener/status", get(sync_status))
        .route("/api/v1/ai/drafts", post(start_draft))
        .route("/api/v1/ai/drafts/{id}", get(draft))
        .fallback(async || ApiError::missing())
        .with_state(services)
}

#[derive(Serialize)]
struct Health {
    briefing: bool,
    ticks: Option<ticks::Status>,
    minute_alerts: bool,
    alert_push: bool,
    service: &'static str,
    version: &'static str,
    /// The AI model in use, if one is set up.
    model: Option<String>,
    protocol: Option<hc_ai::Protocol>,
}

async fn health(State(services): Shared) -> Json<Health> {
    Json(Health {
        briefing: services.ticks.is_some(),
        ticks: services
            .ticks
            .as_ref()
            .map(|recorder| recorder.status(beijing(unix_now()))),
        minute_alerts: true,
        alert_push: true,
        service: "hc-server",
        version: env!("CARGO_PKG_VERSION"),
        model: services.model.as_ref().map(|model| model.name.clone()),
        protocol: services.model.as_ref().map(|model| model.protocol),
    })
}

#[derive(Deserialize)]
struct Search {
    q: String,
}

async fn instruments(
    State(services): Shared,
    Query(search): Query<Search>,
) -> Reply<Vec<Instrument>> {
    let query = search.q.trim();
    if query.is_empty() || query.chars().count() > 20 {
        return Err(ApiError::bad("请输入 1 到 20 个字的代码或名称"));
    }
    services
        .market
        .search(query)
        .await
        .map(Json)
        .map_err(|error| ApiError(StatusCode::BAD_GATEWAY, error))
}

#[derive(Deserialize)]
struct Symbols {
    /// Separated by commas.
    symbols: String,
}

#[derive(Serialize)]
struct LiveQuote {
    #[serde(flatten)]
    quote: Quote,
    limit_state: quant_core::scan::LimitState,
}

async fn quotes(State(services): Shared, Query(query): Query<Symbols>) -> Reply<Vec<LiveQuote>> {
    let symbols: Vec<String> = query.symbols.split(',').map(str::to_owned).collect();
    check_symbols(&symbols, |symbol| {
        if quant_core::watch::is_ths_index(symbol) {
            return Ok(());
        }
        check_market_symbol(symbol)
    })?;
    services
        .market
        .quotes(&symbols)
        .await
        .map(|quotes| Json(quotes.into_iter().map(|quote| LiveQuote {
            limit_state: quote.limit_state(), quote,
        }).collect()))
        .map_err(|error| ApiError(StatusCode::BAD_GATEWAY, error))
}

async fn watch_auction(State(services): Shared) -> Reply<quant_core::watch::AuctionBoard> {
    Ok(Json(services.store.watch_auction(beijing(unix_now()))?))
}

async fn watchlist(State(services): Shared) -> Reply<Vec<String>> {
    Ok(Json(services.store.watchlist()?))
}

async fn groups(State(services):Shared)->Reply<quant_core::watch::Book>{
    Ok(Json(services.store.watch_book()?))
}

async fn edit_groups(State(services):Shared,Json(edit):Json<quant_core::watch::Edit>)->Reply<quant_core::watch::Book>{
    Ok(Json(services.store.edit_groups(edit, MAX_SYMBOLS)?.map_err(ApiError::bad)?))
}

async fn set_watchlist(
    State(services): Shared,
    Json(symbols): Json<Vec<String>>,
) -> Reply<Vec<String>> {
    check_symbols(&symbols, check_watch_symbol)?;
    services.store.set_watchlist(&symbols)?;
    Ok(Json(services.store.watchlist()?))
}

#[derive(Deserialize)]
struct ChartQuery {
    minutes: Option<u8>,
    /// Adjusts history to today's price, which stays the real one.
    #[serde(default)]
    adjusted: bool,
}

/// Columns, oldest first.
#[derive(Serialize)]
struct Chart {
    stale: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    times: Vec<NaiveTime>,
    dates: Vec<NaiveDate>,
    open: Vec<f64>,
    high: Vec<f64>,
    low: Vec<f64>,
    close: Vec<f64>,
    volume: Vec<i64>,
}

async fn auction_series(State(services): Shared, Path(symbol): Path<String>) -> Reply<quant_core::watch::AuctionSeries> {
    use crate::store::auction;
    check_market_symbol(&symbol)?;
    let now = beijing(unix_now());
    if (auction::sampling(now) || auction::window(now) && now.time() < auction::cutoff())
        && !auction::index(&symbol) && !services.store.watchlist()?.contains(&symbol)
    {
        alerts::collect_auction(&services, now, std::slice::from_ref(&symbol)).await?;
    }
    Ok(Json(services.store.auction_series(now.date(), &symbol)?))
}

async fn chart(
    State(services): Shared,
    Path(symbol): Path<String>,
    Query(query): Query<ChartQuery>,
) -> Reply<Chart> {
    check_market_symbol(&symbol)?;
    let (bars, times, factors, stale) = if let Some(minutes) = query.minutes {
        check_minutes(minutes)?;
        let (rows, mut stale) = services.minutes(&symbol, minutes, unix_now()).await?;
        let (bars, times): (Vec<_>, Vec<_>) =
            rows.into_iter().map(|row| (row.bar, row.time)).unzip();
        let factors = if query.adjusted {
            let (history, old) = services.history(&symbol).await?;
            stale |= old;
            history.factors
        } else {
            Vec::new()
        };
        (bars, times, factors, stale)
    } else {
        let (history, stale) = services.history(&symbol).await?;
        (history.bars, Vec::new(), history.factors, stale)
    };
    let factors = if query.adjusted {
        let adjustments = adjustments(&bars, &factors).map_err(ApiError::bad)?;
        cumulative(bars.len(), &adjustments)
    } else {
        vec![1.0; bars.len()]
    };
    let last = factors.last().copied().unwrap_or(1.0);
    let prices = |price: fn(&Bar) -> i64| {
        bars.iter()
            .zip(&factors)
            .map(|(bar, factor)| {
                let value = price(bar) as f64 * factor / last;
                value.round() / PRICE_SCALE
            })
            .collect()
    };
    Ok(Json(Chart {
        stale,
        times,
        dates: bars.iter().map(|bar| bar.date).collect(),
        open: prices(|bar| bar.open),
        high: prices(|bar| bar.high),
        low: prices(|bar| bar.low),
        close: prices(|bar| bar.close),
        volume: bars.iter().map(|bar| bar.volume).collect(),
    }))
}

fn beijing(now: i64) -> NaiveDateTime {
    DateTime::from_timestamp(now + 8 * 3600, 0)
        .unwrap()
        .naive_utc()
}

fn expected_end(now: NaiveDateTime, minutes: u8) -> Option<NaiveDateTime> {
    if now.weekday().number_from_monday() > 5 {
        return None;
    }
    let clock = now.hour() * 60 + now.minute();
    let period = u32::from(minutes);
    let end = match clock {
        571..=700 if clock >= 570 + period => 570 + (clock.min(690) - 570) / period * period,
        781..=915 if clock >= 780 + period => 780 + (clock.min(900) - 780) / period * period,
        _ => return None,
    };
    now.date().and_hms_opt(end / 60, end % 60, 0)
}

fn check_minutes(minutes: u8) -> Result<(), ApiError> {
    if matches!(minutes, 1 | 5 | 15 | 30 | 60) {
        Ok(())
    } else {
        Err(ApiError::bad("分钟周期仅支持 1、5、15、30、60"))
    }
}

/// A strategy with its rules in words.
#[derive(Serialize)]
struct Explained {
    rules: Vec<String>,
    spec: StrategySpec,
}

#[derive(Deserialize)]
struct Symbol {
    symbol: String,
}

async fn templates(Query(Symbol { symbol }): Query<Symbol>) -> Reply<Vec<Explained>> {
    check_symbol(&symbol)?;
    Ok(Json(
        template::all(&symbol)
            .into_iter()
            .map(|spec| Explained {
                rules: strategy::explain(&spec),
                spec,
            })
            .collect(),
    ))
}

async fn strategies(State(services): Shared) -> Reply<Vec<SavedStrategy>> {
    Ok(Json(services.store.strategies()?))
}

async fn delete_strategy(State(services): Shared, Path(id): Path<i64>) -> Reply<i64> {
    if !services.store.delete_strategy(id)? {
        return Err(ApiError::missing());
    }
    services.changes.send_replace(());
    Ok(Json(id))
}

#[derive(Deserialize)]
struct SaveStrategy {
    /// Adds a version to this strategy instead of making a new one.
    id: Option<i64>,
    spec: StrategySpec,
}

async fn save_strategy(
    State(services): Shared,
    Json(request): Json<SaveStrategy>,
) -> Reply<SavedStrategy> {
    check_spec(&request.spec)?;
    let saved = services
        .store
        .save_strategy(request.id, &request.spec, unix_now())?
        .ok_or_else(ApiError::missing)?;
    services.changes.send_replace(());
    Ok(Json(saved))
}

#[derive(Deserialize)]
struct BacktestRequest {
    spec: StrategySpec,
    start: Option<NaiveDate>,
    initial_cash: Option<f64>,
}

#[derive(Serialize)]
struct BacktestReport {
    rules: Vec<String>,
    /// The last trading day in the data.
    as_of: NaiveDate,
    /// The data could not be brought up to date.
    stale: bool,
    #[serde(flatten)]
    result: BacktestResult,
}

async fn run_backtest(
    State(services): Shared,
    Json(request): Json<BacktestRequest>,
) -> Reply<BacktestReport> {
    let BacktestRequest {
        spec,
        start,
        initial_cash,
    } = request;
    check_spec(&spec)?;
    let (history, stale) = services.history(&spec.symbol).await?;
    let mut config = BacktestConfig {
        start,
        ..BacktestConfig::default()
    };
    if let Some(cash) = initial_cash {
        config.initial_cash = cash;
    }
    let adjustments = adjustments(&history.bars, &history.factors).map_err(ApiError::bad)?;
    let result =
        backtest::run(&spec, &history.bars, &adjustments, &config).map_err(ApiError::bad)?;
    Ok(Json(BacktestReport {
        rules: strategy::explain(&spec),
        as_of: history.bars.last().expect("a backtest has bars").date,
        stale,
        result,
    }))
}

/// Rows of the newest screening day, filtered and sorted by the request.
#[derive(Serialize)]
struct ScreenReply {
    fund_effect: Option<quant_core::screener::FundEffect>,
    as_of: NaiveDate,
    /// How many rows match, before the limit.
    total: usize,
    rows: Vec<ScreenRow>,
}

async fn auction(State(services): Shared) -> Reply<quant_core::screener::AuctionRanking> {
    Ok(Json(services.store.auction_ranking(beijing(unix_now()).date())?))
}

async fn sentiment(State(services): Shared) -> Reply<quant_core::screener::LimitUpIndex> {
    pulse::collect(&services).await?.map(Json).ok_or_else(|| {
        ApiError(StatusCode::BAD_GATEWAY, "同花顺昨日涨停表现暂时不可用".into())
    })
}

#[derive(Deserialize, Default)]
struct ScreenOrder {
    column: Option<String>,
    #[serde(default)]
    descending: bool,
}

async fn screen_query(
    State(services): Shared,
    Query(order): Query<ScreenOrder>,
    request: Result<Json<Screen>, JsonRejection>,
) -> Reply<ScreenReply> {
    let Json(screen) = request
        .map_err(|rejection| ApiError::bad(format!("查询条件有误：{}", rejection.body_text())))?;
    let store = services.store.clone();
    let found = blocking(move || -> rusqlite::Result<Option<ScreenReply>> {
        let Some((date, _)) = store.latest_screen()? else {
            return Ok(None);
        };
        use quant_core::screener::Metric;
        let mut rows = store.screen_rows(date)?;
        let uses = |metric| screen.sort == metric || screen.ranges.iter().any(|range| range.metric == metric);
        let include_reversals = uses(Metric::WeakReclaim) || uses(Metric::DeepReversal);
        if uses(Metric::Reclaim) || include_reversals {
            store.add_reclaims(date, &mut rows, include_reversals)?;
        }
        let (total, top) = match order.column.as_deref() {
            Some(column) => screen.run_by(&rows, |left, right| {
                let comparison = match column {
                    "name" => left.name.cmp(&right.name),
                    "symbol" => left.symbol.cmp(&right.symbol),
                    "price" => left.price.total_cmp(&right.price),
                    _ => left.change.total_cmp(&right.change),
                };
                if order.descending { comparison.reverse() } else { comparison }
            }),
            None => screen.run(&rows),
        };
        Ok(Some(ScreenReply {
            fund_effect:store.fund_effect(date,&rows)?,
            as_of: date,
            total,
            rows: top.into_iter().cloned().collect(),
        }))
    })
    .await?;
    found.map(Json).ok_or_else(|| {
        ApiError(
            StatusCode::NOT_FOUND,
            "还没有选股数据，请先运行一次同步".to_owned(),
        )
    })
}

/// Answers at once; the status tells how the sync gets on.
async fn start_sync(State(services): Shared) -> Result<(StatusCode, Json<SyncStatus>), ApiError> {
    if !services.sync.start().await.map_err(ApiError::internal)? {
        return Err(ApiError(StatusCode::CONFLICT, "同步正在进行中".to_owned()));
    }
    let Json(status) = sync_status(State(services)).await?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}

async fn sync_status(State(services): Shared) -> Reply<SyncStatus> {
    services
        .sync
        .status()
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

async fn reviews(State(services): Shared) -> Reply<ReviewPage> {
    Ok(Json(blocking(move || services.store.review_page()).await?))
}

async fn review(State(services): Shared, Path(id): Path<i64>) -> Reply<Review> {
    services
        .store
        .review(id)?
        .map(Json)
        .ok_or_else(ApiError::missing)
}

#[derive(Deserialize)]
struct ReviewRequest {
    date: NaiveDate,
}

async fn start_review(
    State(services): Shared,
    Json(request): Json<ReviewRequest>,
) -> Result<(StatusCode, Json<Review>), ApiError> {
    let model = services.model.as_ref().ok_or_else(|| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "请先在管理端配置 AI 模型".into(),
        )
    })?;
    let store = services.store.clone();
    let snapshot = blocking(move || store.review_snapshot())
        .await?
        .ok_or_else(|| ApiError::bad("请先在选股页同步收盘数据"))?;
    if snapshot.date != request.date {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "收盘快照已更新，请刷新复盘页".into(),
        ));
    }
    let id = services
        .store
        .start_review(&snapshot, &model.name)?
        .ok_or_else(|| ApiError(StatusCode::CONFLICT, "当天复盘正在生成，请刷新查看".into()))?;
    let job = services.store.review(id)?.ok_or_else(ApiError::missing)?;
    tokio::spawn(async move {
        let _turn = services.ai_turn.acquire().await;
        let outcome = services
            .model
            .as_ref()
            .expect("model checked")
            .review(&snapshot)
            .await;
        if let Err(error) = services.store.finish_review(id, outcome) {
            eprintln!("review {id}: {error}");
        }
    });
    Ok((StatusCode::ACCEPTED, Json(job)))
}

#[derive(Deserialize)]
struct DraftRequest {
    symbol: String,
    request: String,
    /// The strategy to change; without it a new one is written.
    current: Option<StrategySpec>,
}

#[derive(Serialize)]
struct DraftReply {
    rules: Vec<String>,
    #[serde(flatten)]
    run: AiRun,
}

/// Answers at once with a run to ask about: a model can take longer than a
/// phone waits for a response.
async fn start_draft(
    State(services): Shared,
    Json(request): Json<DraftRequest>,
) -> Result<(StatusCode, Json<DraftReply>), ApiError> {
    let DraftRequest {
        symbol,
        request,
        current,
    } = request;
    check_symbol(&symbol)?;
    if let Some(spec) = &current {
        check_spec(spec)?;
    }
    let request = request.trim().to_owned();
    if request.is_empty() || request.chars().count() > MAX_REQUEST {
        return Err(ApiError::bad(format!(
            "请用 1 到 {MAX_REQUEST} 个字描述想法"
        )));
    }
    let Some(model) = &services.model else {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "还没有配置 AI 模型".to_owned(),
        ));
    };
    let id = services.store.start_ai_run(
        &symbol,
        &request,
        current.as_ref(),
        &model.name,
        unix_now(),
    )?;
    let run = services.store.ai_run(id)?.ok_or_else(ApiError::missing)?;
    let services = services.clone();
    tokio::spawn(async move {
        let _turn = services.ai_turn.acquire().await;
        let model = services.model.as_ref().expect("checked above");
        let draft = model.draft(&symbol, &request, current.as_ref()).await;
        let result = draft.result.as_ref().map_err(String::as_str);
        if let Err(error) = services
            .store
            .finish_ai_run(id, &draft.replies, result, unix_now())
        {
            eprintln!("AI run {id} not saved: {error}");
        }
    });
    Ok((StatusCode::ACCEPTED, Json(explained(run))))
}

async fn draft(State(services): Shared, Path(id): Path<i64>) -> Reply<DraftReply> {
    let run = services.store.ai_run(id)?.ok_or_else(ApiError::missing)?;
    Ok(Json(explained(run)))
}

fn explained(run: AiRun) -> DraftReply {
    DraftReply {
        rules: run.spec.as_ref().map(strategy::explain).unwrap_or_default(),
        run,
    }
}

fn check_symbol(symbol: &str) -> Result<(), ApiError> {
    strategy::is_symbol(symbol)
        .then_some(())
        .ok_or_else(|| ApiError::bad("代码应为 sh 或 sz 加 6 位数字"))
}

fn check_watch_symbol(symbol: &str) -> Result<(), ApiError> {
    quant_core::watch::is_watch_symbol(symbol)
        .then_some(())
        .ok_or_else(|| ApiError::bad("请输入有效的股票、ETF 或同花顺指数代码"))
}

fn check_market_symbol(symbol: &str) -> Result<(), ApiError> {
    if symbol.strip_prefix("bj92").is_some_and(|suffix| {
        suffix.len() == 4 && suffix.bytes().all(|digit| digit.is_ascii_digit())
    }) {
        return Ok(());
    }
    check_symbol(symbol)
}

fn check_symbols(
    symbols: &[String],
    validate: fn(&str) -> Result<(), ApiError>,
) -> Result<(), ApiError> {
    if symbols.len() > MAX_SYMBOLS {
        return Err(ApiError::bad(format!("最多 {MAX_SYMBOLS} 个代码")));
    }
    symbols.iter().try_for_each(|symbol| validate(symbol))
}

fn check_spec(spec: &StrategySpec) -> Result<(), ApiError> {
    let errors: Vec<String> = strategy::validate(spec)
        .iter()
        .map(ToString::to_string)
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(ApiError::bad(errors.join("\n")))
    }
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_secs() as i64
}
