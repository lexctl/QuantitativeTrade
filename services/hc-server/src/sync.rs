//! Keeps the history of the whole market and the table it is screened by. One
//! run at a time; an interrupted one goes on where it stopped, as every
//! history is stored once it is complete.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use chrono::NaiveDate;
use quant_core::{
    adjust::{Factor, adjustments},
    bar::{Bar, PRICE_SCALE},
    screener::{ScreenRow, Technicals},
    series::Series,
};
use serde::Serialize;

use crate::{
    api::unix_now,
    market::{Listing, Market, Quote, settled_day},
    store::{History, Store},
};

/// Its bars tell which days were trading days.
const INDEX: &str = "sh000001";
const QUOTE_BATCH: usize = 400;
/// Failures in a row after which the source is taken to refuse us.
const MAX_FAILURES_IN_A_ROW: usize = 20;
const MAX_ERRORS: usize = 10;
const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);
/// Leaves the sources time to finish a day before it is fetched unasked.
const SETTLE_MARGIN: i64 = 30 * 60;

const SYNCED_AT: &str = "synced_at";
/// Set by the first sync the user starts, which later ones follow by themselves.
const AUTOMATIC: &str = "sync_automatically";

pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// Where the data comes from; tests use a fake.
pub trait Source: Send + Sync {
    /// Settled trading days, oldest first.
    fn days(&self, now: i64) -> Answer<'_, Vec<NaiveDate>>;
    fn universe(&self) -> Answer<'_, Vec<Listing>>;
    fn quotes<'a>(&'a self, symbols: &'a [String]) -> Answer<'a, Vec<Quote>>;
    fn history<'a>(&'a self, symbol: &'a str, now: i64) -> Answer<'a, (Vec<Bar>, Vec<Factor>)>;
    fn factors<'a>(&'a self, symbol: &'a str) -> Answer<'a, Vec<Factor>>;
}

impl Source for Market {
    fn days(&self, now: i64) -> Answer<'_, Vec<NaiveDate>> {
        Box::pin(async move {
            let bars = self.bars(INDEX, now).await?;
            Ok(bars.iter().map(|bar| bar.date).collect())
        })
    }

    fn universe(&self) -> Answer<'_, Vec<Listing>> {
        Box::pin(Market::universe(self))
    }

    fn quotes<'a>(&'a self, symbols: &'a [String]) -> Answer<'a, Vec<Quote>> {
        Box::pin(Market::quotes(self, symbols))
    }

    fn history<'a>(&'a self, symbol: &'a str, now: i64) -> Answer<'a, (Vec<Bar>, Vec<Factor>)> {
        Box::pin(Market::history(self, symbol, now))
    }

    fn factors<'a>(&'a self, symbol: &'a str) -> Answer<'a, Vec<Factor>> {
        Box::pin(Market::factors(self, symbol))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Failure {
    /// `None` when it was not about one security.
    pub symbol: Option<String>,
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize)]
struct Progress {
    running: bool,
    /// `universe`, `quotes` or `history`.
    phase: Option<&'static str>,
    done: usize,
    total: usize,
    failed: usize,
    /// Why the last run stopped short.
    last_error: Option<String>,
    /// The first few failures.
    errors: Vec<Failure>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncStatus {
    #[serde(flatten)]
    progress: Progress,
    /// The day that is screened, and how many securities it has.
    as_of: Option<NaiveDate>,
    rows: usize,
    /// How many securities are listed.
    symbols: usize,
    last_success: Option<i64>,
}

#[derive(Clone)]
pub struct Syncer {
    store: Store,
    source: Arc<dyn Source>,
    /// Before each request but the first few: the sources are free.
    pause: Duration,
    progress: Arc<Mutex<Progress>>,
}

/// The days a run brings the market up to.
#[derive(Clone, Copy)]
struct Target {
    /// The last settled trading day, and the one before it.
    day: NaiveDate,
    before: NaiveDate,
    now: i64,
}

/// Ends the run however it ends, a panic included.
struct Running<'a>(&'a Syncer);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut progress = self.0.progress();
        progress.running = false;
        progress.phase = None;
    }
}

impl Syncer {
    pub fn new(store: Store, source: Arc<dyn Source>, pause: Duration) -> Self {
        Self {
            store,
            source,
            pause,
            progress: Arc::default(),
        }
    }

    fn progress(&self) -> MutexGuard<'_, Progress> {
        self.progress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub async fn status(&self) -> Result<SyncStatus, String> {
        let progress = self.progress().clone();
        self.db(move |store| {
            let (as_of, rows) = store.latest_screen()?.unzip();
            Ok(SyncStatus {
                progress,
                as_of,
                rows: rows.unwrap_or(0),
                symbols: store.instrument_count()?,
                last_success: store.meta(SYNCED_AT)?.and_then(|at| at.parse().ok()),
            })
        })
        .await
    }

    /// Starts a run and keeps the market current from then on. `false` if one
    /// is running already.
    pub async fn start(&self) -> Result<bool, String> {
        self.db(|store| store.set_meta(AUTOMATIC, "1")).await?;
        if !self.begin() {
            return Ok(false);
        }
        let this = self.clone();
        tokio::spawn(async move {
            let _ = this.finish(unix_now()).await;
        });
        Ok(true)
    }

    pub async fn run(&self, now: i64) -> Result<(), String> {
        if !self.begin() {
            return Err("同步正在进行中".to_owned());
        }
        self.finish(now).await
    }

    /// Fetches each new trading day after it has settled.
    pub fn keep_current(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                if let Err(error) = this.catch_up(unix_now()).await {
                    eprintln!("sync: {error}");
                }
                tokio::time::sleep(CHECK_EVERY).await;
            }
        });
    }

    /// Runs if there is a day to fetch, and tells whether it did.
    pub async fn catch_up(&self, now: i64) -> Result<bool, String> {
        let (wanted, screened) = self
            .db(|store| Ok((store.meta(AUTOMATIC)?.is_some(), store.latest_screen()?)))
            .await?;
        if !wanted
            || self.progress().running
            || settled_day(now) != settled_day(now - SETTLE_MARGIN)
        {
            return Ok(false);
        }
        let days = self.source.days(now).await?;
        if days.last().copied() == screened.map(|(day, _)| day) {
            return Ok(false);
        }
        self.run(now).await.map(|()| true)
    }

    fn begin(&self) -> bool {
        let mut progress = self.progress();
        if progress.running {
            return false;
        }
        *progress = Progress {
            running: true,
            ..Progress::default()
        };
        true
    }

    /// The run that [`Syncer::begin`] began.
    async fn finish(&self, now: i64) -> Result<(), String> {
        let _running = Running(self);
        let result = self.sync(now).await;
        self.progress().last_error = result.as_ref().err().cloned();
        result
    }

    async fn sync(&self, now: i64) -> Result<(), String> {
        let days = self.source.days(now).await?;
        let [.., before, day] = days[..] else {
            return Err("没有交易日数据".to_owned());
        };
        let target = Target { day, before, now };

        self.enter("universe", 0);
        let listings = self.listings().await?;
        self.enter("quotes", listings.len());
        let quotes = self.quotes(&listings).await?;
        self.enter("history", listings.len());
        let rows = self.rows(&listings, &quotes, target).await?;
        // A partial day would pass for the whole market.
        if rows.len() * 10 < listings.len() * 9 {
            return Err(format!(
                "只取到 {} / {} 只证券，选股结果没有更新",
                rows.len(),
                listings.len()
            ));
        }
        self.db(move |store| {
            store.publish_screen(day, &rows)?;
            store.set_meta(SYNCED_AT, &now.to_string())
        })
        .await
    }

    fn enter(&self, phase: &'static str, total: usize) {
        let mut progress = self.progress();
        progress.phase = Some(phase);
        progress.done = 0;
        progress.total = total;
    }

    fn fail(&self, symbol: Option<&str>, error: String) {
        eprintln!("sync: {}: {error}", symbol.unwrap_or("-"));
        let mut progress = self.progress();
        progress.failed += 1;
        if progress.errors.len() < MAX_ERRORS {
            progress.errors.push(Failure {
                symbol: symbol.map(str::to_owned),
                error,
            });
        }
    }

    /// The current list, or the stored one if it cannot be fetched.
    async fn listings(&self) -> Result<Vec<Listing>, String> {
        match self.source.universe().await {
            Ok(list) if !list.is_empty() => {
                self.db(move |store| store.save_instruments(&list)).await?;
            }
            Ok(_) => self.fail(None, "证券列表为空".to_owned()),
            Err(error) => self.fail(None, error),
        }
        let list = self.db(Store::instruments).await?;
        if list.is_empty() {
            return Err("没有取到证券列表".to_owned());
        }
        Ok(list)
    }

    async fn quotes(&self, listings: &[Listing]) -> Result<HashMap<String, Quote>, String> {
        let symbols: Vec<String> = listings.iter().map(|l| l.symbol.clone()).collect();
        let mut quotes = HashMap::with_capacity(symbols.len());
        for batch in symbols.chunks(QUOTE_BATCH) {
            for quote in self.source.quotes(batch).await? {
                quotes.insert(quote.symbol.clone(), quote);
            }
            self.progress().done += batch.len();
            tokio::time::sleep(self.pause).await;
        }
        Ok(quotes)
    }

    async fn rows(
        &self,
        listings: &[Listing],
        quotes: &HashMap<String, Quote>,
        target: Target,
    ) -> Result<Vec<ScreenRow>, String> {
        let mut rows = Vec::with_capacity(listings.len());
        let mut in_a_row = 0;
        for listing in listings {
            let row = match quotes.get(&listing.symbol) {
                Some(quote) => self.row(listing, quote, target).await,
                None => Err("没有报价".to_owned()),
            };
            match row {
                Ok(row) => {
                    rows.push(row);
                    in_a_row = 0;
                }
                Err(error) => {
                    in_a_row += 1;
                    self.fail(Some(&listing.symbol), error.clone());
                    if in_a_row == MAX_FAILURES_IN_A_ROW {
                        return Err(format!("连续 {in_a_row} 只取不到数据，已停止：{error}"));
                    }
                }
            }
            self.progress().done += 1;
        }
        Ok(rows)
    }

    async fn row(
        &self,
        listing: &Listing,
        quote: &Quote,
        target: Target,
    ) -> Result<ScreenRow, String> {
        let history = self.history(&listing.symbol, quote, target).await?;
        let (listing, quote) = (listing.clone(), quote.clone());
        blocking(move || screen_row(&listing, &history, &quote, target.day)).await
    }

    /// The history through the target day, from as little as is needed.
    async fn history(
        &self,
        symbol: &str,
        quote: &Quote,
        target: Target,
    ) -> Result<History, String> {
        let settled = quote.date == target.day;
        // A settled quote is the last day's bar; the days before must be there.
        let through = if settled { target.before } else { target.day };
        let key = symbol.to_owned();
        let stored = self.db(move |store| store.history(&key)).await?;
        let mut history = match stored {
            Some(history)
                if !history.bars.is_empty() && settled_day(history.fetched_at) >= through =>
            {
                history
            }
            _ => self.fetch(symbol, target.now).await?,
        };
        let last = history.bars.last().ok_or("没有日线数据")?;
        if !settled || last.date >= target.day {
            return Ok(history);
        }
        history.fetched_at = target.now;
        if quote.volume == 0 {
            // Halted: there is no bar to wait for.
            let update = History {
                bars: Vec::new(),
                ..history.clone()
            };
            self.save(symbol, update).await?;
            return Ok(history);
        }

        let bar = quote_bar(quote)?;
        // The exchange lowers the previous close for a dividend or a split.
        if milli(quote.prev_close) != last.close {
            tokio::time::sleep(self.pause).await;
            history.factors = self.source.factors(symbol).await?;
            let known = history.factors.iter().any(|f| f.ex_date == target.day);
            if !known {
                // The factor is late: have it all fetched again next time.
                history.fetched_at = 0;
            }
        }
        let update = History {
            bars: vec![bar.clone()],
            ..history.clone()
        };
        self.save(symbol, update).await?;
        history.bars.push(bar);
        Ok(history)
    }

    async fn fetch(&self, symbol: &str, now: i64) -> Result<History, String> {
        tokio::time::sleep(self.pause).await;
        let (bars, factors) = self.source.history(symbol, now).await?;
        let history = History {
            bars,
            factors,
            fetched_at: now,
        };
        self.save(symbol, history.clone()).await?;
        Ok(history)
    }

    async fn save(&self, symbol: &str, history: History) -> Result<(), String> {
        let key = symbol.to_owned();
        self.db(move |store| store.save_history(&key, &history))
            .await
    }

    async fn db<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, String> {
        let store = self.store.clone();
        blocking(move || work(&store))
            .await
            .map_err(|error| format!("数据库读写失败：{error}"))
    }
}

/// Runs database work and calculations off the async threads.
pub(crate) async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work)
        .await
        .expect("blocking work panicked")
}

fn milli(price: f64) -> i64 {
    (price * PRICE_SCALE).round() as i64
}

fn quote_bar(quote: &Quote) -> Result<Bar, String> {
    let bar = Bar {
        date: quote.date,
        open: milli(quote.open),
        high: milli(quote.high),
        low: milli(quote.low),
        close: milli(quote.price),
        volume: quote.volume,
    };
    bar.check()?;
    Ok(bar)
}

fn screen_row(
    listing: &Listing,
    history: &History,
    quote: &Quote,
    day: NaiveDate,
) -> Result<ScreenRow, String> {
    let bars = &history.bars;
    let last = bars.last().ok_or("没有日线数据")?;
    let closes = Series::new(bars, &adjustments(bars, &history.factors)?).close;
    let price = last.close as f64 / PRICE_SCALE;
    let mut row = ScreenRow {
        symbol: listing.symbol.clone(),
        name: listing.name.clone(),
        price,
        change: quote.change_pct,
        amount: quote.amount,
        turnover: quote.turnover,
        pe: quote.pe,
        pb: quote.pb,
        market_cap: quote.market_cap,
        technicals: Technicals::new(&closes),
        days: bars.len(),
    };
    if quote.date != day {
        // The market is open: what the quote says of today is put back to the
        // last close.
        let traded = last.date == day;
        let volume = if traded { last.volume as f64 } else { 0.0 };
        let back = |ratio: Option<f64>| ratio.map(|v| v * price / quote.price);
        row.change = match closes[..] {
            [.., before, close] if traded => (close / before - 1.0) * 100.0,
            _ => 0.0,
        };
        row.amount = price * volume;
        row.turnover = row
            .turnover
            .filter(|_| quote.volume > 0)
            .map(|v| v * volume / quote.volume as f64);
        (row.pe, row.pb, row.market_cap) = (back(row.pe), back(row.pb), back(row.market_cap));
    }
    Ok(row)
}
