use chrono::NaiveDate;
use quant_core::review::{Analysis, Review, ReviewInfo, ReviewPage, SignalReview, Snapshot};
use rusqlite::{OptionalExtension, Result, Row, params};
use serde::de::DeserializeOwned;

use super::{Store, invalid, parsed};

fn read_json<T: DeserializeOwned>(index: usize, value: String) -> Result<T> {
    serde_json::from_str(&value).map_err(|error| invalid(index, error))
}

fn info(row: &Row<'_>) -> Result<ReviewInfo> {
    Ok(ReviewInfo {
        id: row.get(0)?,
        date: parsed(1, &row.get::<_, String>(1)?)?,
        model: row.get(2)?,
        status: row.get(3)?,
    })
}

impl Store {
    pub(crate) fn review_snapshot(&self) -> Result<Option<Snapshot>> {
        let (date, rows, watch, signals) = {
            let db = self.lock();
            let Some(value) = db.query_row("SELECT MAX(date) FROM screen_rows", [], |row| {
                row.get::<_, Option<String>>(0)
            })?
            else {
                return Ok(None);
            };
            let date: NaiveDate = parsed(0, &value)?;
            let rows = db
                .prepare("SELECT row FROM screen_rows WHERE date=?1 ORDER BY symbol")?
                .query_map([&value], |row| read_json(0, row.get(0)?))?
                .collect::<Result<Vec<_>>>()?;
            let watch = db
                .prepare("SELECT symbol FROM watchlist ORDER BY position")?
                .query_map([], |row| row.get(0))?
                .collect::<Result<Vec<_>>>()?;
            let signals = db
                .prepare(
                    "SELECT spec, version, minutes, end_time, side, price FROM alerts
                 JOIN strategy_versions USING(strategy_id,version)
                 WHERE minutes > 0 AND end_time >= ?1 AND end_time < ?2 ORDER BY end_time DESC, id DESC",
                )?
                .query_map(
                    params![value, date.succ_opt().unwrap().to_string()],
                    |row| {
                        let spec = super::from_json(0, &row.get::<_, String>(0)?)?;
                        Ok(SignalReview {
                            symbol: spec.symbol,
                            strategy: spec.name,
                            version: row.get(1)?,
                            minutes: row.get(2)?,
                            time: row.get(3)?,
                            side: row.get(4)?,
                            price: row.get(5)?,
                            to_close_pct: None,
                        })
                    },
                )?
                .collect::<Result<Vec<_>>>()?;
            (date, rows, watch, signals)
        };
        let mut snapshot = Snapshot::new(date, &rows, &watch, signals);
        if let Some(frame) = self.radar(Some(date), None)?.frame
            && frame.time >= chrono::NaiveTime::from_hms_opt(15, 0, 0).unwrap()
        {
            let stats = quant_core::radar::Stats::count(&frame.stocks);
            let topics = quant_core::radar::ranking(&frame.stocks).into_iter()
                .filter(|(_, group)| group.sealed > 0)
                .take(5)
                .map(|(name, group)| format!("{name} {} 家", group.sealed))
                .collect::<Vec<_>>();
            let covered = frame.stocks.iter().filter(|stock| !stock.topics.is_empty()).count();
            snapshot.radar = Some(format!(
                "东方财富收盘双榜 · 涨停 {} 炸板 {} 封板率 {} 连板 {} 最高 {} 板。题材涨停家数（可重叠，匹配 {covered}/{}）{}",
                stats.sealed, stats.open, stats.rate(), stats.multiple, stats.height,
                frame.stocks.len(), topics.join("、")
            ));
        }
        if let Some(frame) = self.popularity_at(date, None)? {
            let names = frame.rows.iter().take(5).map(|row| row.name.as_str()).collect::<Vec<_>>();
            let themes = frame.themes.iter().take(3).map(|theme| theme.name.as_str()).collect::<Vec<_>>();
            let dual = frame.rows.iter().filter(|row| row.dual()).count();
            let surge = frame.rows.iter().filter(|row| row.surge()).count();
            let summary = format!("同花顺及东财人气榜 {} · 双平台 {} 只，15 分钟上升至少 50 名 {} 只，人气前五 {}，热门题材 {}", frame.time, dual, surge, names.join("、"), themes.join("、"));
            snapshot.radar = Some(match snapshot.radar {
                Some(radar) => format!("{radar}\n{summary}"),
                None => summary,
            });
        }
        Ok(Some(snapshot))
    }

    pub(crate) fn review_page(&self) -> Result<ReviewPage> {
        let snapshot = self.review_snapshot()?;
        let history = self
            .lock()
            .prepare("SELECT id,date,model,status FROM reviews ORDER BY id DESC LIMIT 30")?
            .query_map([], info)?
            .collect::<Result<_>>()?;
        Ok(ReviewPage { snapshot, history })
    }

    pub(crate) fn start_review(&self, snapshot: &Snapshot, model: &str) -> Result<Option<i64>> {
        let db = self.lock();
        let data = serde_json::to_string(snapshot).expect("serializable snapshot");
        db.query_row(
            "INSERT INTO reviews(date,model,snapshot,status) VALUES (?1,?2,?3,'running')
                      ON CONFLICT DO NOTHING RETURNING id",
            params![snapshot.date.to_string(), model, data],
            |row| row.get(0),
        )
        .optional()
    }

    pub(crate) fn finish_review(&self, id: i64, outcome: Result<Analysis, String>) -> Result<()> {
        let (status, report, error) = match outcome {
            Ok(report) => (
                "done",
                Some(serde_json::to_string(&report).expect("serializable report")),
                None,
            ),
            Err(message) => ("failed", None, Some(message)),
        };
        self.lock().execute(
            "UPDATE reviews SET status=?2,report=?3,error=?4 WHERE id=?1 AND status='running'",
            params![id, status, report, error],
        )?;
        Ok(())
    }

    pub(crate) fn review(&self, id: i64) -> Result<Option<Review>> {
        self.lock()
            .query_row(
                "SELECT id,date,model,status,snapshot,report,error FROM reviews WHERE id=?1",
                [id],
                |row| {
                    Ok(Review {
                        info: info(row)?,
                        snapshot: read_json(4, row.get(4)?)?,
                        report: row
                            .get::<_, Option<String>>(5)?
                            .map(|text| read_json(5, text))
                            .transpose()?,
                        error: row.get(6)?,
                    })
                },
            )
            .optional()
    }
}
