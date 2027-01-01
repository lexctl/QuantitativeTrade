use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path as FilePath, PathBuf},
    process::Command,
    sync::{Mutex, Weak},
};

use super::*;
use rusqlite::{Connection, params};

mod research;
pub(super) use research::{batch, review};

type TickResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(super) struct Recorder {
    root: PathBuf,
    duckdb: PathBuf,
    db: Mutex<Connection>,
    state: Mutex<Status>,
    latest: Mutex<Option<quant_core::research::Batch>>,
    computing: Semaphore,
}

#[derive(Default, Clone, Serialize)]
pub(super) struct Status {
    pub targets: usize,
    pub trading: bool,
    pub rows_today: u64,
    pub last_quote: Option<NaiveDateTime>,
    pub delay_seconds: Option<i64>,
    pub bytes: u64,
    pub error: Option<String>,
    pub archive_error: Option<String>,
}

impl Recorder {
    pub(super) fn open(data: &FilePath) -> TickResult<Self> {
        let root = data.join("ticks");
        fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        let executable = format!("duckdb{}", std::env::consts::EXE_SUFFIX);
        let local = data.join("duckdb-runtime/duckdb_cli").join(&executable);
        let bundled = std::env::current_exe()?.with_file_name(&executable);
        let duckdb = if local.is_file() {
            local.canonicalize()?
        } else if bundled.is_file() {
            bundled
        } else {
            PathBuf::from(executable)
        };
        let db = Connection::open(root.join("pending.sqlite"))?;
        db.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS pending (
                trading_day TEXT, symbol TEXT, quote_time TEXT, received TEXT NOT NULL, payload TEXT NOT NULL,
                PRIMARY KEY(trading_day,symbol,quote_time)
            ) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS sessions (
                trading_day TEXT, symbol TEXT, samples INTEGER NOT NULL, latest TEXT NOT NULL,
                PRIMARY KEY(symbol,trading_day)
            ) WITHOUT ROWID;
            CREATE TRIGGER IF NOT EXISTS tally AFTER INSERT ON pending BEGIN
                INSERT INTO sessions VALUES (NEW.trading_day,NEW.symbol,1,NEW.quote_time)
                ON CONFLICT(symbol,trading_day) DO UPDATE SET samples=samples+1, latest=max(latest,NEW.quote_time);
            END;")?;
        Ok(Self {
            root,
            duckdb,
            db: Mutex::new(db),
            state: Mutex::new(Status::default()),
            latest: Mutex::new(None),
            computing: Semaphore::new(1),
        })
    }

    pub(super) fn targets(&self, targets: usize) {
        self.state.lock().unwrap().targets = targets;
    }

    pub(super) fn status(&self, now: NaiveDateTime) -> Status {
        let mut status = self.state.lock().unwrap().clone();
        status.trading = alerts::trading(now);
        let day = now.date().to_string();
        let summary = self.db.lock().unwrap().query_row(
            "SELECT coalesce(sum(samples),0),max(latest) FROM sessions WHERE trading_day=?1",
            [day],
            |row| Ok((row.get::<_, u64>(0)?, row.get::<_, Option<String>>(1)?)),
        );
        match summary {
            Ok((count, last)) => {
                status.rows_today = count;
                status.last_quote = last
                    .and_then(|time| time.parse::<NaiveTime>().ok())
                    .map(|time| now.date().and_time(time));
            }
            Err(error) => status.error = Some(error.to_string()),
        }
        status
    }

    pub(super) fn record(&self, quotes: &[(Quote, NaiveDateTime)]) {
        let result = self.insert(quotes);
        let mut state = self.state.lock().unwrap();
        match result {
            Ok((valid, delay)) => {
                state.error =
                    (valid < state.targets).then(|| format!("有效报价 {valid}/{}", state.targets));
                state.delay_seconds = delay;
            }
            Err(error) => state.error = Some(error.to_string()),
        }
    }

    fn insert(&self, quotes: &[(Quote, NaiveDateTime)]) -> TickResult<(usize, Option<i64>)> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let mut stmt =
            tx.prepare_cached("INSERT INTO pending VALUES(?1,?2,?3,?4,?5) ON CONFLICT DO NOTHING")?;
        let mut valid = 0;
        let mut delay = None;
        for (quote, now) in quotes {
            let Some(time) = quote.time else { continue };
            let at = quote.date.and_time(time);
            let age = (*now - at).num_seconds();
            if !alerts::trading(at)
                || quote.price <= 0.0
                || quote.volume < 0
                || quote.amount < 0.0
                || !strategy::is_symbol(&quote.symbol)
            {
                continue;
            }
            if !(0..=15).contains(&age) {
                continue;
            }
            valid += 1;
            delay = delay.max(Some(age));
            stmt.execute(params![
                quote.date.to_string(),
                quote.symbol,
                time.to_string(),
                now.to_string(),
                serde_json::to_string(quote)?
            ])?;
        }
        drop(stmt);
        tx.commit()?;
        Ok((valid, delay))
    }

    fn run_sql(&self, sql: &str) -> TickResult<Vec<u8>> {
        let mut command = Command::new(&self.duckdb);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let output = command
            .current_dir(&self.root)
            .args(["-batch", "-json", "-bail", "-c", sql])
            .output()?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
        }
        Ok(output.stdout)
    }

    fn archive(&self, now: NaiveDateTime) -> TickResult<()> {
        let cutoff = if (now.hour(), now.minute()) >= (15, 5) {
            now.date().succ_opt().unwrap()
        } else {
            now.date()
        };
        let guard = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.root.join("archive.lock"))?;
        guard.try_lock()?;
        let days = self.db.lock().unwrap()
            .prepare("SELECT DISTINCT trading_day FROM pending WHERE trading_day < ?1 ORDER BY trading_day")?
            .query_map([cutoff.to_string()], |row| row.get::<_,String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for day in days {
            self.publish(day.parse()?)?;
        }
        Ok(())
    }

    fn publish(&self, date: NaiveDate) -> TickResult<()> {
        let day = date.to_string();
        let partition = format!("trade_date={day}");
        fs::create_dir_all(self.root.join(&partition))?;
        let final_path = format!("{partition}/snapshots.parquet");
        let pending_path = format!("{partition}/snapshots.tmp");
        let input = self.root.join("export.ndjson");
        let result = self.export(&day, &input, &pending_path, &final_path);
        let _ = fs::remove_file(&input);
        if result.is_err() {
            let _ = fs::remove_file(self.root.join(&pending_path));
        }
        result
    }

    fn write_day(reader: &Connection, day: &str, output: &mut impl Write) -> TickResult<u64> {
        let mut query = reader.prepare(
            "SELECT received,payload FROM pending WHERE trading_day=?1 ORDER BY symbol,quote_time",
        )?;
        let mut rows = query.query([day])?;
        let mut count = 0u64;
        while let Some(row) = rows.next()? {
            writeln!(
                output,
                "{{\"received\":\"{}\",\"quote\":{}}}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            )?;
            count += 1;
        }
        Ok(count)
    }

    fn samples_sql(file: &str) -> String {
        let mut levels = String::new();
        for side in ["bid", "ask"] {
            for level in 1..=5 {
                levels.push_str(&format!(", book.{side}s[{level}][1]::DECIMAL(18,4) AS {side}_px_{level}, book.{side}s[{level}][2]::BIGINT AS {side}_qty_{level}"));
            }
        }
        format!(
            "SET threads=2; SET memory_limit='1GB';
            CREATE TEMP VIEW samples AS SELECT book.symbol,book.time AS quote_time,
                received AS received_at,book.price,book.prev_close,book.volume AS cum_volume,
                book.amount AS cum_amount,book.change_pct,book.turnover AS turnover_pct {levels}
            FROM read_json('{file}',format='newline_delimited',columns={{
                received:'TIMESTAMP',quote:'STRUCT(symbol VARCHAR, time TIME, price DECIMAL(18,4),
                prev_close DECIMAL(18,4), volume BIGINT, amount DECIMAL(22,2), change_pct DOUBLE,
                turnover DOUBLE, bids DOUBLE[][], asks DOUBLE[][])'}}) AS input(received,book);"
        )
    }

    fn export(
        &self,
        day: &str,
        input: &FilePath,
        pending_path: &str,
        final_path: &str,
    ) -> TickResult<()> {
        let reader = Connection::open(self.root.join("pending.sqlite"))?;
        let mut output = BufWriter::new(File::create(input)?);
        let count = Self::write_day(&reader, day, &mut output)?;
        output.flush()?;
        drop(output);
        let source = Self::samples_sql("export.ndjson");
        let published = self.root.join(final_path).exists();
        let path = if published { final_path } else { pending_path };
        let export = if published {
            String::new()
        } else {
            format!(
                "COPY (SELECT * FROM samples ORDER BY symbol,quote_time)
                TO '{pending_path}' (FORMAT PARQUET, COMPRESSION ZSTD, ROW_GROUP_SIZE 32768);"
            )
        };
        let result=self.run_sql(&format!("{source} {export}
            CREATE TEMP VIEW archived AS SELECT * FROM read_parquet('{path}', hive_partitioning=false);
            SELECT (SELECT count(*) FROM archived) AS total,
                NOT EXISTS (SELECT * FROM samples EXCEPT ALL SELECT * FROM archived) AS matches_source"))?;
        let totals: serde_json::Value = serde_json::from_slice(&result)?;
        if totals[0]["total"].as_u64() != Some(count) || totals[0]["matches_source"] != true {
            return Err("列存归档与采集数据不一致".into());
        }
        if !published {
            File::options()
                .write(true)
                .open(self.root.join(pending_path))?
                .sync_all()?;
            fs::rename(self.root.join(pending_path), self.root.join(final_path))?;
        }
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        if tx.execute("DELETE FROM pending WHERE trading_day=?1", [day])? as u64 != count {
            return Err("归档过程中采集行数变动".into());
        }
        tx.commit()?;
        Ok(())
    }
}

pub(super) fn start_archive(weak: Weak<Recorder>) {
    tokio::spawn(async move {
        while let Some(recorder) = weak.upgrade() {
            blocking(move || {
                let result = recorder.archive(beijing(unix_now()));
                let bytes = directory_bytes(&recorder.root);
                let mut state = recorder.state.lock().unwrap();
                state.bytes = bytes;
                state.archive_error = result.err().map(|error| {
                    eprintln!("ticks: {error}");
                    "归档失败，保留待归档数据".to_string()
                });
            })
            .await;
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

fn directory_bytes(path: &FilePath) -> u64 {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            if metadata.is_file() {
                Some(metadata.len())
            } else if metadata.is_dir() {
                Some(directory_bytes(&entry.path()))
            } else {
                None
            }
        })
        .sum()
}

#[derive(Deserialize)]
pub(super) struct Selection {
    date: Option<NaiveDate>,
}

pub(super) async fn series(
    State(services): Shared,
    Path(symbol): Path<String>,
    Query(selection): Query<Selection>,
) -> Reply<serde_json::Value> {
    check_symbol(&symbol)?;
    let recorder = services.ticks.clone().ok_or_else(ApiError::missing)?;
    blocking(move || recorder.series(&symbol, selection.date))
        .await
        .map(Json)
        .map_err(|error| {
            eprintln!("ticks: {error}");
            ApiError::internal("秒级数据读取失败".into())
        })
}

impl Recorder {
    fn book_sql(side: &str) -> String {
        let levels = (1..=5)
            .map(|level| {
                let price = format!("{side}_px_{level}");
                let size = format!("{side}_qty_{level}");
                format!("CASE WHEN {price} IS NOT NULL AND {size} IS NOT NULL THEN json_array({price}, {size}) END")
            })
            .collect::<Vec<_>>();
        format!("json_array({}) AS {side}s", levels.join(", "))
    }

    fn series(&self, symbol: &str, date: Option<NaiveDate>) -> TickResult<serde_json::Value> {
        let days = self
            .db
            .lock()
            .unwrap()
            .prepare("SELECT trading_day FROM sessions WHERE symbol=?1 ORDER BY trading_day DESC")?
            .query_map([symbol], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let selected = date
            .map(|day| day.to_string())
            .or_else(|| days.first().cloned());
        let mut points = Vec::new();
        if let Some(day) = &selected {
            let path = format!("trade_date={day}/snapshots.parquet");
            let db = self.db.lock().unwrap();
            if self.root.join(&path).exists()
                && !db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pending WHERE trading_day=?1)",
                    [day],
                    |row| row.get::<_, bool>(0),
                )?
            {
                drop(db);
                let output = self.run_sql(&format!(
                    "SELECT quote_time AS time, price::DOUBLE AS price, cum_volume AS volume,
                     cum_amount::DOUBLE AS amount, prev_close::DOUBLE AS prev_close,
                     {}, {} FROM read_parquet('{path}')
                     WHERE symbol='{symbol}' ORDER BY quote_time",
                    Self::book_sql("bid"),
                    Self::book_sql("ask")
                ))?;
                if !output.trim_ascii().is_empty() {
                    points = serde_json::from_slice(&output)?;
                }
            } else {
                let rows = db.prepare(
                    "SELECT payload FROM pending WHERE trading_day=?1 AND symbol=?2 ORDER BY quote_time"
                )?.query_map(params![day, symbol], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                drop(db);
                for payload in rows {
                    let mut point: serde_json::Map<String, serde_json::Value> =
                        serde_json::from_str(&payload)?;
                    point.retain(|key, _| {
                        matches!(
                            key.as_str(),
                            "time" | "price" | "volume" | "amount" | "prev_close" | "bids" | "asks"
                        )
                    });
                    points.push(serde_json::Value::Object(point));
                }
            }
        }
        let mut result = serde_json::json!({"dates":days,"date":selected});
        result["points"] = serde_json::Value::Array(points);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: &str) -> NaiveDateTime {
        format!("2026-12-28T{time}").parse().unwrap()
    }

    fn sample(symbol: &str, at: NaiveDateTime, price: f64, volume: i64) -> (Quote, NaiveDateTime) {
        let mut bids = [None; 5];
        bids[0] = Some((price, 30));
        let mut asks = [None; 5];
        asks[0] = Some(((price * 1000.0 + 1.0).round() / 1000.0, 10));
        (
            Quote {
                symbol: symbol.to_owned(),
                date: at.date(),
                time: Some(at.time()),
                name: "测试".into(),
                price,
                prev_close: 4.0,
                open: 4.0,
                high: price,
                low: 4.0,
                change_pct: 0.0,
                volume,
                amount: volume as f64 * 4.0,
                turnover: None,
                pe: None,
                pb: None,
                market_cap: None,
                limit_up: None,
                limit_down: None,
                volume_ratio: None,
                bids,
                asks,
            },
            at + chrono::Duration::seconds(1),
        )
    }

    fn fixture() -> (PathBuf, Recorder) {
        let dir = std::env::temp_dir().join(format!(
            "hc-ticks-{}-{}",
            std::process::id(),
            getrandom::u64().unwrap()
        ));
        let recorder = Recorder::open(&dir).unwrap();
        (dir, recorder)
    }

    #[test]
    fn pending_filters_and_recovers() -> TickResult<()> {
        let (dir, recorder) = fixture();
        let mut morning = sample("sh510300", at("10:12:00"), 4.001, 100);
        morning.0.asks[4] = Some((4.006, 123));
        let mut stale = morning.clone();
        stale.0.time = Some(at("10:11:44").time());
        let noon = sample("sh510300", at("12:03:01"), 4.002, 200);
        let late = sample("sh510300", at("13:01:03"), 4.003, 300);
        recorder.insert(&[late, morning.clone(), noon, stale, morning])?;
        assert_eq!(recorder.status(at("15:00:00")).rows_today, 2);
        let points = recorder.series("sh510300", None)?;
        assert_eq!(points["points"][0]["price"], 4.001);
        assert_eq!(points["points"][0]["prev_close"], 4.0);
        assert_eq!(
            points["points"][0]["bids"][0],
            serde_json::json!([4.001, 30])
        );
        assert_eq!(
            points["points"][0]["asks"][4],
            serde_json::json!([4.006, 123])
        );
        assert!(points["points"][0]["asks"][3].is_null());
        assert_eq!(points["points"][1]["volume"], 300);
        recorder.archive(at("15:04:59"))?;
        drop(recorder);
        let mut recorder = Recorder::open(&dir)?;
        recorder.duckdb = dir.join("missing-executable");
        assert!(recorder.archive(at("15:05:00")).is_err());
        assert!(!recorder.root.join("export.ndjson").exists());
        assert_eq!(points, recorder.series("sh510300", None)?);
        drop(recorder);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    #[ignore = "requires DuckDB CLI"]
    fn parquet_round_trip_and_batch() -> TickResult<()> {
        let (dir, mut recorder) = fixture();
        let local = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/duckdb-runtime/duckdb_cli")
            .join(&recorder.duckdb);
        if local.is_file() {
            recorder.duckdb = local.canonicalize()?;
        }
        let start = at("09:30:00");
        let second = start + chrono::Duration::days(1);
        let mut opening = sample("sh510300", start, 4.001, 100);
        opening.0.bids[4] = Some((3.997, 99));
        recorder.insert(&[
            opening,
            sample("sh510300", at("09:30:03"), 4.002, 300),
            sample("sh510300", at("09:30:24"), 4.003, 400),
            sample("sh510300", at("13:00:00"), 4.004, 500),
            sample("sh510300", second, 4.005, 20),
            sample("sh600057", start, 8.00, 500),
        ])?;
        let day = Some(start.date());
        let request = quant_core::research::Request {
            days: 5,
            end: None,
            kind: quant_core::screener::Kind::All,
            factor: quant_core::research::Factor::Imbalance,
            limit: 10,
            template: "双均线".to_owned(),
        };
        let live = recorder.compute(request.clone())?.unwrap();
        assert_eq!(
            (live.pending_days, live.samples, live.rows.len()),
            (2, 6, 1)
        );
        assert_eq!(live.rows[0].score, 0.5);
        assert_eq!(live.rows[0].gaps, 1);
        let before = recorder.series("sh510300", day)?;
        recorder.archive(second)?;
        let mixed = recorder.compute(request.clone())?.unwrap();
        assert_eq!(mixed.pending_days, 1);
        assert_eq!(mixed.rows, live.rows);
        assert_eq!(before, recorder.series("sh510300", day)?);
        recorder.archive(second + chrono::Duration::days(1))?;
        let archived = recorder.compute(request.clone())?.unwrap();
        assert_eq!(archived.pending_days, 0);
        assert_eq!(archived.rows, live.rows);
        let earlier = recorder
            .compute(quant_core::research::Request {
                end: day,
                factor: quant_core::research::Factor::Change,
                ..request
            })?
            .unwrap();
        assert_eq!(earlier.eligible, 2);
        assert_eq!(earlier.rows[0].symbol, "sh600057");
        let sql = include_str!("../../../../scripts/ticks.sql");
        let output=recorder.run_sql(&format!("{sql} SELECT * FROM tick_minutes('2026-12-28','2026-12-29') ORDER BY trade_date,symbol,minute_start"))?;
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&output)?;
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0]["volume"], 200);
        assert_eq!(rows[0]["gaps"], 1);
        assert_eq!(rows[0]["imbalance"], 0.5);
        assert_eq!(rows[1]["gaps"], 0);
        assert!(rows[1]["volume"].is_null());
        assert!(rows[3]["volume"].is_null());
        assert_eq!(
            recorder
                .db
                .lock()
                .unwrap()
                .query_row("SELECT count(*) FROM pending", [], |row| row
                    .get::<_, i64>(0))?,
            0
        );
        recorder.insert(&[sample("sh510300", second, 4.006, 20)])?;
        assert!(recorder.publish(second.date()).is_err());
        assert_eq!(
            recorder.series("sh510300", None)?["points"][0]["price"],
            4.006
        );
        drop(recorder);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
