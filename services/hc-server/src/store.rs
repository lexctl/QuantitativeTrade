pub(crate) mod alerts;
pub(crate) mod reviews;
mod screen_drafts;
mod sentiment;
pub(crate) mod auction;
mod auction_reversal;
mod groups;
mod pulse;
mod breadth;
pub(crate) mod popularity;
mod radar;
pub(crate) mod briefing;

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};

use chrono::{NaiveDate, NaiveDateTime};
use quant_core::{adjust::Factor, bar::Bar, screener::ScreenRow, strategy::StrategySpec};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, params, types::Type};
use serde::Serialize;

use crate::market::{Kind, Listing, MAX_BARS, MinuteBar};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS market_turnover (
    date TEXT PRIMARY KEY, previous TEXT, time TEXT NOT NULL, amounts TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS bars (
    symbol TEXT NOT NULL, date TEXT NOT NULL,
    open INTEGER NOT NULL, high INTEGER NOT NULL, low INTEGER NOT NULL,
    close INTEGER NOT NULL, volume INTEGER NOT NULL,
    PRIMARY KEY (symbol, date)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS minute_bars (
    symbol TEXT NOT NULL, minutes INTEGER NOT NULL, end_time TEXT NOT NULL,
    open INTEGER NOT NULL, high INTEGER NOT NULL, low INTEGER NOT NULL,
    close INTEGER NOT NULL, volume INTEGER NOT NULL,
    PRIMARY KEY (symbol, minutes, end_time)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS minute_fetches (
    symbol TEXT NOT NULL, minutes INTEGER NOT NULL, fetched_at INTEGER NOT NULL,
    PRIMARY KEY (symbol, minutes)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS factors (
    symbol TEXT NOT NULL, position INTEGER NOT NULL, ex_date TEXT NOT NULL,
    f REAL NOT NULL, s REAL NOT NULL, u REAL NOT NULL,
    PRIMARY KEY (symbol, position)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS fetches (
    symbol TEXT PRIMARY KEY, fetched_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS instruments (
    symbol TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS screen_rows (
    date TEXT NOT NULL, symbol TEXT NOT NULL, row TEXT NOT NULL,
    PRIMARY KEY (date, symbol)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY, value TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS strategy_versions (
    strategy_id INTEGER NOT NULL, version INTEGER NOT NULL,
    spec TEXT NOT NULL, created_at INTEGER NOT NULL,
    PRIMARY KEY (strategy_id, version)
);
CREATE TABLE IF NOT EXISTS deleted_strategies (strategy_id INTEGER PRIMARY KEY);
CREATE VIEW IF NOT EXISTS active_strategy_versions AS
    SELECT * FROM strategy_versions WHERE strategy_id NOT IN (SELECT strategy_id FROM deleted_strategies);
CREATE TABLE IF NOT EXISTS monitors (
    id INTEGER PRIMARY KEY AUTOINCREMENT, strategy_id INTEGER UNIQUE NOT NULL,
    version INTEGER NOT NULL, minutes INTEGER NOT NULL, cursor TEXT NOT NULL,
    last_bar TEXT, error TEXT
);
CREATE TABLE IF NOT EXISTS price_watches (
    id INTEGER PRIMARY KEY AUTOINCREMENT, strategy_id INTEGER UNIQUE NOT NULL,
    version INTEGER NOT NULL, above INTEGER NOT NULL, target REAL NOT NULL, since TEXT NOT NULL,
    error TEXT
);
CREATE TABLE IF NOT EXISTS alerts (
    id INTEGER PRIMARY KEY AUTOINCREMENT, strategy_id INTEGER NOT NULL, version INTEGER NOT NULL,
    minutes INTEGER NOT NULL, end_time TEXT NOT NULL, side TEXT NOT NULL, price REAL NOT NULL,
    UNIQUE(strategy_id, version, minutes, end_time, side)
);
CREATE TABLE IF NOT EXISTS read_alerts (id INTEGER PRIMARY KEY);
CREATE INDEX IF NOT EXISTS alert_times ON alerts(end_time);
CREATE TABLE IF NOT EXISTS reviews (
    id INTEGER PRIMARY KEY, date TEXT NOT NULL, model TEXT NOT NULL,
    snapshot TEXT NOT NULL, status TEXT NOT NULL, report TEXT, error TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS active_review ON reviews(date) WHERE status='running';
CREATE TABLE IF NOT EXISTS watchlist (
    symbol TEXT PRIMARY KEY, position INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS auction_quotes (
    date TEXT NOT NULL, symbol TEXT NOT NULL, time TEXT NOT NULL,
    name TEXT NOT NULL, change_pct REAL NOT NULL, amount REAL NOT NULL,
    baseline TEXT, previous_amount REAL, PRIMARY KEY(date, symbol)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS auction_reversals (
    date TEXT PRIMARY KEY, session TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS watch_indications (
    date TEXT NOT NULL, symbol TEXT NOT NULL, time TEXT NOT NULL, price REAL NOT NULL,
    matched INTEGER, unmatched INTEGER, PRIMARY KEY(date,symbol,time)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS market_index (
    date TEXT PRIMARY KEY, time TEXT NOT NULL, data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS market_events (
    id INTEGER PRIMARY KEY, date TEXT NOT NULL, time TEXT NOT NULL,
    symbol TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL, reason TEXT NOT NULL,
    price REAL, close REAL, unread INTEGER NOT NULL, UNIQUE(date,symbol,kind,time)
);
CREATE TABLE IF NOT EXISTS ai_runs (
    id INTEGER PRIMARY KEY, symbol TEXT NOT NULL, request TEXT NOT NULL,
    current TEXT, model TEXT NOT NULL, status TEXT NOT NULL,
    replies TEXT, spec TEXT, error TEXT,
    created_at INTEGER NOT NULL, finished_at INTEGER
);
CREATE TABLE IF NOT EXISTS screen_drafts (
    id INTEGER PRIMARY KEY, as_of TEXT NOT NULL, request TEXT NOT NULL,
    model TEXT NOT NULL, status TEXT NOT NULL, plan TEXT, error TEXT,
    saved INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sentiment_edits (
    id INTEGER PRIMARY KEY, current TEXT NOT NULL, proposal TEXT, error TEXT
);
";

/// The connection is shared so background sync work can write while the
/// handlers read; SQLite serializes on its own lock anyway.
#[derive(Clone)]
pub struct Store(Arc<Mutex<Connection>>);

#[derive(Debug, Clone, PartialEq)]
pub struct History {
    pub bars: Vec<Bar>,
    pub factors: Vec<Factor>,
    pub fetched_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SavedStrategy {
    pub id: i64,
    pub version: i64,
    pub spec: StrategySpec,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AiRun {
    pub id: i64,
    /// `running`, `done` or `failed`.
    pub status: String,
    pub model: String,
    pub spec: Option<StrategySpec>,
    pub error: Option<String>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::prepare(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(connection: Connection) -> Result<Self> {
        connection.pragma_update(None, "journal_mode", "WAL")?;
        // Safe with WAL, and saves a disk flush for each of 7000 histories.
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.execute_batch(SCHEMA)?;
        if !connection.column_exists(None, "auction_quotes", "open_price")? {
            connection.execute_batch("ALTER TABLE auction_quotes ADD COLUMN open_price REAL")?;
        }
        connection.execute_batch(briefing::SCHEMA)?;
        connection.execute_batch(radar::SCHEMA)?;
        connection.execute_batch(popularity::SCHEMA)?;
        connection.execute("UPDATE sentiment_edits SET error='服务重启，请重试' WHERE proposal IS NULL AND error IS NULL", [])?;
        connection.execute(
            "UPDATE screen_drafts SET status='failed', error='服务重启，请重试' WHERE status='running'",
            [],
        )?;
        if !connection.column_exists(None, "auction_quotes", "open_volume")? {
            connection.execute_batch("ALTER TABLE auction_quotes ADD COLUMN open_volume INTEGER")?;
        }
        if !connection.column_exists(None, "monitors", "delay_seconds")? {
            connection.execute_batch("ALTER TABLE monitors ADD COLUMN delay_seconds INTEGER")?;
        }
        connection.execute(
            "UPDATE reviews SET status='failed', error='服务重启，请重试' WHERE status='running'",
            [],
        )?;
        connection.execute(
            "UPDATE ai_runs SET status = 'failed', error = '服务重启，生成已中断'
             WHERE status = 'running'",
            [],
        )?;
        Ok(Self(Arc::new(Mutex::new(connection))))
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A transaction dropped by a panic has rolled back.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn history(&self, symbol: &str) -> Result<Option<History>> {
        let db = self.lock();
        let Some(fetched_at) = db
            .query_row(
                "SELECT fetched_at FROM fetches WHERE symbol = ?1",
                [symbol],
                |row| row.get(0),
            )
            .optional()?
        else {
            return Ok(None);
        };
        let bars = db
            .prepare(
                "SELECT date, open, high, low, close, volume FROM bars
                 WHERE symbol = ?1 ORDER BY date",
            )?
            .query_map([symbol], |row| {
                Ok(Bar {
                    date: parsed(0, &row.get::<_, String>(0)?)?,
                    open: row.get(1)?,
                    high: row.get(2)?,
                    low: row.get(3)?,
                    close: row.get(4)?,
                    volume: row.get(5)?,
                })
            })?
            .collect::<Result<_>>()?;
        let factors = db
            .prepare("SELECT ex_date, f, s, u FROM factors WHERE symbol = ?1 ORDER BY position")?
            .query_map([symbol], |row| {
                Ok(Factor {
                    ex_date: parsed(0, &row.get::<_, String>(0)?)?,
                    f: row.get(1)?,
                    s: row.get(2)?,
                    u: row.get(3)?,
                })
            })?
            .collect::<Result<_>>()?;
        Ok(Some(History {
            bars,
            factors,
            fetched_at,
        }))
    }

    /// Adds or replaces the bars given and replaces the factors, together or
    /// not at all.
    pub fn save_history(&self, symbol: &str, history: &History) -> Result<()> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        {
            let mut insert =
                tx.prepare("INSERT OR REPLACE INTO bars VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
            for bar in &history.bars {
                insert.execute(params![
                    symbol,
                    bar.date.to_string(),
                    bar.open,
                    bar.high,
                    bar.low,
                    bar.close,
                    bar.volume
                ])?;
            }
            tx.execute("DELETE FROM factors WHERE symbol = ?1", [symbol])?;
            write_factors(&tx, symbol, &history.factors)?;
            tx.execute(
                "INSERT OR REPLACE INTO fetches VALUES (?1, ?2)",
                params![symbol, history.fetched_at],
            )?;
        }
        tx.commit()
    }

    pub fn minute_fetch(&self, symbol: &str, minutes: u8) -> Result<Option<(i64, NaiveDateTime)>> {
        self.lock()
            .query_row(
                "SELECT fetched_at, end_time FROM minute_fetches JOIN minute_bars USING(symbol, minutes)
                 WHERE symbol = ?1 AND minutes = ?2 ORDER BY end_time DESC LIMIT 1",
                params![symbol, minutes],
                |row| Ok((row.get(0)?, parsed(1, &row.get::<_, String>(1)?)?)),
            )
            .optional()
    }

    pub fn minute_bars(&self, symbol: &str, minutes: u8) -> Result<Vec<MinuteBar>> {
        let db = self.lock();
        let mut rows = db
            .prepare(
                "SELECT end_time, open, high, low, close, volume FROM minute_bars
             WHERE symbol = ?1 AND minutes = ?2 ORDER BY end_time DESC LIMIT ?3",
            )?
            .query_map(params![symbol, minutes, MAX_BARS], |row| {
                let end: NaiveDateTime = parsed(0, &row.get::<_, String>(0)?)?;
                Ok(MinuteBar {
                    time: end.time(),
                    bar: Bar {
                        date: end.date(),
                        open: row.get(1)?,
                        high: row.get(2)?,
                        low: row.get(3)?,
                        close: row.get(4)?,
                        volume: row.get(5)?,
                    },
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        rows.reverse();
        Ok(rows)
    }

    pub fn save_minutes(
        &self,
        symbol: &str,
        minutes: u8,
        bars: &[MinuteBar],
        fetched_at: i64,
    ) -> Result<()> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let updated = tx.execute(
            "INSERT INTO minute_fetches VALUES (?1, ?2, ?3)
             ON CONFLICT(symbol, minutes) DO UPDATE SET fetched_at = excluded.fetched_at
             WHERE excluded.fetched_at > minute_fetches.fetched_at",
            params![symbol, minutes, fetched_at],
        )?;
        if updated > 0 {
            let mut insert = tx.prepare(
                "INSERT INTO minute_bars VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(symbol, minutes, end_time) DO UPDATE SET
                 open = excluded.open, high = excluded.high, low = excluded.low,
                 close = excluded.close, volume = excluded.volume
                 WHERE (open, high, low, close, volume) IS NOT
                 (excluded.open, excluded.high, excluded.low, excluded.close, excluded.volume)",
            )?;
            for MinuteBar { time, bar } in bars {
                let end = bar
                    .date
                    .and_time(*time)
                    .format("%Y-%m-%dT%H:%M:%S")
                    .to_string();
                insert.execute(params![
                    symbol, minutes, end, bar.open, bar.high, bar.low, bar.close, bar.volume
                ])?;
            }
        }
        tx.commit()
    }

    pub fn save_instruments(&self, list: &[Listing]) -> Result<()> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM instruments", [])?;
        {
            let mut insert =
                tx.prepare("INSERT OR REPLACE INTO instruments VALUES (?1, ?2, ?3)")?;
            for item in list {
                insert.execute(params![item.symbol, item.name, item.kind.as_str()])?;
            }
        }
        tx.commit()
    }

    pub fn instruments(&self) -> Result<Vec<Listing>> {
        let db = self.lock();
        let rows = db
            .prepare("SELECT symbol, name, kind FROM instruments ORDER BY symbol")?
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(symbol, name, kind)| {
                let parsed = Kind::parse(&kind).ok_or_else(|| {
                    rusqlite::Error::FromSqlConversionFailure(
                        2,
                        Type::Text,
                        Box::new(std::io::Error::other(format!("unknown kind {kind}"))),
                    )
                })?;
                Ok(Listing {
                    symbol,
                    name,
                    kind: parsed,
                })
            })
            .collect()
    }

    pub fn instrument_count(&self) -> Result<usize> {
        let count: i64 = self
            .lock()
            .query_row("SELECT COUNT(*) FROM instruments", [], |row| row.get(0))?;
        Ok(count as usize)
    }

    /// Replaces the table that is screened, all at once.
    pub fn publish_screen(&self, date: NaiveDate, rows: &[ScreenRow]) -> Result<()> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM screen_rows", [])?;
        tx.execute("DELETE FROM meta WHERE key='auction_reversal_pool'", [])?;
        {
            let mut insert = tx.prepare("INSERT INTO screen_rows VALUES (?1, ?2, ?3)")?;
            for row in rows {
                let json = serde_json::to_string(row).expect("a screening row is valid JSON");
                insert.execute(params![date.to_string(), row.symbol, json])?;
            }
        }
        pulse::settle(&tx, date)?;
        tx.commit()
    }

    pub(crate) fn add_reclaims(&self, date: NaiveDate, rows: &mut [ScreenRow], include_reversals: bool) -> Result<()> {
        use quant_core::{adjust::adjustments, series::Series, strategy::Evaluator, symbol::is_etf, template};
        let min_change = if include_reversals { 3.0 } else { 4.99 };
        for row in rows.iter_mut().filter(|row| row.change >= min_change && !is_etf(&row.symbol)) {
            let Some(history) = self.history(&row.symbol)? else { continue };
            let end = history.bars.partition_point(|bar| bar.date <= date);
            let bars = &history.bars[end.saturating_sub(20)..end];
            if bars.len() < 20 || bars.last().is_none_or(|bar| bar.date != date) {
                continue;
            }
            let Ok(factors) = adjustments(bars, &history.factors) else { continue };
            let series = Series::new(bars, &factors);
            if include_reversals {
                row.technicals.weak_reclaim = row.weak_reclaim(&series);
                row.technicals.deep_reversal = row.deep_reversal(&series);
            }
            if row.change < 4.99 { continue; }
            let spec = template::reclaim(&row.symbol);
            let evaluator = Evaluator::new(&spec, &series).expect("valid reclaim template");
            let today = series.len() - 1;
            if evaluator.eval(&spec.entry, today) == Some(true) {
                row.technicals.reclaim = Some((series.close[today] / series.high[today - 1] - 1.0) * 100.0);
            }
        }
        Ok(())
    }

    pub fn screen_rows(&self, date: NaiveDate) -> Result<Vec<ScreenRow>> {
        self.lock()
            .prepare("SELECT row FROM screen_rows WHERE date = ?1 ORDER BY symbol")?
            .query_map([date.to_string()], |row| {
                let json: String = row.get(0)?;
                serde_json::from_str(&json).map_err(|error| invalid(0, error))
            })?
            .collect()
    }

    /// The newest day with screening rows and how many rows it has.
    pub fn latest_screen(&self) -> Result<Option<(NaiveDate, usize)>> {
        let db = self.lock();
        let date: Option<String> =
            db.query_row("SELECT MAX(date) FROM screen_rows", [], |row| row.get(0))?;
        let Some(text) = date else {
            return Ok(None);
        };
        let count: i64 = db.query_row(
            "SELECT COUNT(*) FROM screen_rows WHERE date = ?1",
            [&text],
            |row| row.get(0),
        )?;
        Ok(Some((parsed(0, &text)?, count as usize)))
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        self.lock()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.lock().execute(
            "INSERT OR REPLACE INTO meta VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn watchlist(&self) -> Result<Vec<String>> {
        self.lock()
            .prepare("SELECT symbol FROM watchlist ORDER BY position")?
            .query_map([], |row| row.get(0))?
            .collect()
    }

    pub fn set_watchlist(&self, symbols: &[String]) -> Result<()> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM watchlist", [])?;
        for (position, symbol) in symbols.iter().enumerate() {
            tx.execute(
                "INSERT OR IGNORE INTO watchlist VALUES (?1, ?2)",
                params![symbol, position as i64],
            )?;
        }
        groups::prune(&tx)?;
        tx.commit()
    }

    /// Adds a version to `id`, or a new strategy. `None` if `id` is unknown.
    pub fn save_strategy(
        &self,
        id: Option<i64>,
        spec: &StrategySpec,
        now: i64,
    ) -> Result<Option<SavedStrategy>> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let (id, version) = match id {
            Some(id) => {
                let last: Option<i64> = tx.query_row(
                    "SELECT MAX(version) FROM active_strategy_versions WHERE strategy_id = ?1",
                    [id],
                    |row| row.get(0),
                )?;
                match last {
                    Some(last) => (id, last + 1),
                    None => return Ok(None),
                }
            }
            None => {
                let last: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(strategy_id), 0) FROM strategy_versions",
                    [],
                    |row| row.get(0),
                )?;
                (last + 1, 1)
            }
        };
        tx.execute(
            "INSERT INTO strategy_versions VALUES (?1, ?2, ?3, ?4)",
            params![id, version, to_json(spec), now],
        )?;
        tx.execute("DELETE FROM monitors WHERE strategy_id = ?1", [id])?;
        tx.execute("DELETE FROM price_watches WHERE strategy_id = ?1", [id])?;
        tx.commit()?;
        Ok(Some(SavedStrategy {
            id,
            version,
            spec: spec.clone(),
            created_at: now,
        }))
    }

    pub fn delete_strategy(&self, id: i64) -> Result<bool> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let deleted = tx.execute(
            "INSERT INTO deleted_strategies SELECT DISTINCT strategy_id FROM active_strategy_versions WHERE strategy_id = ?1",
            [id],
        )?;
        tx.execute("DELETE FROM monitors WHERE strategy_id = ?1", [id])?;
        tx.execute("DELETE FROM price_watches WHERE strategy_id = ?1", [id])?;
        tx.commit()?;
        Ok(deleted > 0)
    }

    /// The latest version of each strategy, newest first.
    pub fn strategies(&self) -> Result<Vec<SavedStrategy>> {
        self.lock()
            .prepare(
                "SELECT strategy_id, MAX(version), spec, created_at FROM active_strategy_versions
                 GROUP BY strategy_id ORDER BY created_at DESC, strategy_id DESC",
            )?
            .query_map([], |row| {
                Ok(SavedStrategy {
                    id: row.get(0)?,
                    version: row.get(1)?,
                    spec: from_json(2, &row.get::<_, String>(2)?)?,
                    created_at: row.get(3)?,
                })
            })?
            .collect()
    }

    pub fn start_ai_run(
        &self,
        symbol: &str,
        request: &str,
        current: Option<&StrategySpec>,
        model: &str,
        now: i64,
    ) -> Result<i64> {
        let db = self.lock();
        db.execute(
            "INSERT INTO ai_runs (symbol, request, current, model, status, created_at)
             VALUES (?1, ?2, ?3, ?4, 'running', ?5)",
            params![symbol, request, current.map(to_json), model, now],
        )?;
        Ok(db.last_insert_rowid())
    }

    /// Keeps the model's raw replies as well, to judge models by later.
    pub fn finish_ai_run(
        &self,
        id: i64,
        replies: &[String],
        result: std::result::Result<&StrategySpec, &str>,
        now: i64,
    ) -> Result<()> {
        let status = if result.is_ok() { "done" } else { "failed" };
        self.lock().execute(
            "UPDATE ai_runs SET status = ?2, replies = ?3, spec = ?4, error = ?5, finished_at = ?6
             WHERE id = ?1",
            params![
                id,
                status,
                serde_json::to_string(replies).expect("strings"),
                result.ok().map(to_json),
                result.err(),
                now
            ],
        )?;
        Ok(())
    }

    pub fn ai_run(&self, id: i64) -> Result<Option<AiRun>> {
        self.lock()
            .query_row(
                "SELECT id, status, model, spec, error FROM ai_runs WHERE id = ?1",
                [id],
                |row| {
                    Ok(AiRun {
                        id: row.get(0)?,
                        status: row.get(1)?,
                        model: row.get(2)?,
                        spec: row
                            .get::<_, Option<String>>(3)?
                            .map(|json| from_json(3, &json))
                            .transpose()?,
                        error: row.get(4)?,
                    })
                },
            )
            .optional()
    }
}

fn write_factors(tx: &Transaction<'_>, symbol: &str, factors: &[Factor]) -> Result<()> {
    let mut insert = tx.prepare("INSERT INTO factors VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    for (position, factor) in factors.iter().enumerate() {
        insert.execute(params![
            symbol,
            position as i64,
            factor.ex_date.to_string(),
            factor.f,
            factor.s,
            factor.u
        ])?;
    }
    Ok(())
}

fn to_json(spec: &StrategySpec) -> String {
    serde_json::to_string(spec).expect("a strategy is valid JSON")
}

fn from_json(column: usize, json: &str) -> Result<StrategySpec> {
    serde_json::from_str(json).map_err(|error| invalid(column, error))
}

fn parsed<T: std::str::FromStr>(column: usize, text: &str) -> Result<T>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    text.parse().map_err(|error| invalid(column, error))
}

fn invalid(
    column: usize,
    error: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(error))
}
