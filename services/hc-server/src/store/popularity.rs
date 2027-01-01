use super::*;
use chrono::NaiveTime;
use quant_core::popularity::{Frame, Report, Study, Tape};
use std::collections::HashMap;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS popularity_frames (
 date TEXT NOT NULL, time TEXT NOT NULL, data TEXT NOT NULL,
 PRIMARY KEY(date,time)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS popularity_best (
 date TEXT NOT NULL, symbol TEXT NOT NULL, rank INTEGER NOT NULL,
 PRIMARY KEY(date,symbol)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS popularity_events (
 date TEXT NOT NULL, symbol TEXT NOT NULL, signal TEXT NOT NULL,
 time TEXT NOT NULL, due TEXT, price REAL, result REAL,
 PRIMARY KEY(date,symbol,signal)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS popularity_preview (id INTEGER PRIMARY KEY, data TEXT NOT NULL);";

pub(crate) fn shift(time: NaiveTime, minutes: i64) -> Option<NaiveTime> {
    let at = |hour, minute| NaiveTime::from_hms_opt(hour, minute, 0).unwrap();
    let noon = at(11, 30);
    let trading = if time > noon {
        time - chrono::Duration::minutes(90)
    } else {
        time
    };
    let next = trading + chrono::Duration::minutes(minutes);
    if next < at(9, 30) || next > at(13, 30) {
        return None;
    }
    Some(if next > noon {
        next + chrono::Duration::minutes(90)
    } else {
        next
    })
}

pub(super) fn decode(row: &rusqlite::Row<'_>) -> Result<Frame> {
    serde_json::from_str(&row.get::<_, String>(0)?).map_err(|error| invalid(0, error))
}

impl Store {
    pub(crate) fn popularity_at(
        &self,
        day: NaiveDate,
        time: Option<NaiveTime>,
    ) -> Result<Option<Frame>> {
        self.lock().query_row("SELECT data FROM popularity_frames WHERE date=?1 AND (?2 IS NULL OR time=?2) ORDER BY time DESC LIMIT 1",params![day.to_string(),time.map(|value|value.to_string())],decode).optional()
    }

    pub(crate) fn prior_popularity(&self, day: NaiveDate) -> Result<Option<Frame>> {
        self.lock().query_row("SELECT data FROM popularity_frames WHERE date<?1 ORDER BY date DESC,time DESC LIMIT 1",[day.to_string()],decode).optional()
    }

    pub(crate) fn popularity_best(&self, day: NaiveDate) -> Result<HashMap<String, u16>> {
        self.lock()
            .prepare("SELECT symbol,rank FROM popularity_best WHERE date=?1")?
            .query_map([day.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    pub(crate) fn save_popularity(
        &self,
        frame: &Frame,
        quotes: &HashMap<String, Tape>,
    ) -> Result<bool> {
        let data = serde_json::to_string(frame).map_err(|error| invalid(2, error))?;
        let mut db = self.lock();
        if frame.preview {
            db.execute(
                "INSERT OR REPLACE INTO popularity_preview VALUES(1,?1)",
                [data],
            )?;
            return Ok(false);
        }
        let tx = db.transaction()?;
        let date = frame.date.to_string();
        let time = frame.time.to_string();
        let due = shift(frame.time, 30).map(|value| value.to_string());
        if tx.execute("INSERT INTO popularity_frames SELECT ?1,?2,?3 WHERE NOT EXISTS (SELECT 1 FROM popularity_frames WHERE date=?1 AND time>=?2)",params![date,time,data])? == 0 { return Ok(false); }
        let mut notify = false;
        for row in &frame.rows {
            tx.execute("INSERT INTO popularity_best VALUES(?1,?2,?3) ON CONFLICT(date,symbol) DO UPDATE SET rank=min(rank,excluded.rank)",params![date,row.symbol,row.rank])?;
            let price = row.tape.as_ref().map(|tape| tape.price);
            for signal in &row.signals {
                let fresh = tx.execute("INSERT OR IGNORE INTO popularity_events(date,symbol,signal,time,due,price) VALUES(?1,?2,?3,?4,?5,?6)",params![date,row.symbol,signal,time,due,price])?;
                if fresh > 0
                    && matches!(
                        signal.as_str(),
                        "低位异动" | "强势共振" | "首板关注" | "高位风险"
                    )
                {
                    let reason = format!("人气雷达 · {signal} · 综合第{}名", row.rank);
                    tx.execute("INSERT OR IGNORE INTO market_events(date,time,symbol,name,kind,reason,price,unread) VALUES(?1,?2,?3,?4,?5,?6,?7,1)",params![date,time,row.symbol,row.name,signal,reason,price])?;
                    notify = true;
                }
            }
        }
        let pending = tx.prepare("SELECT DISTINCT symbol FROM popularity_events WHERE date=?1 AND due=?2 AND price>0")?.query_map(params![date,time], |row| row.get(0))?.collect::<Result<Vec<String>>>()?;
        for symbol in pending {
            if let Some(tape) = quotes.get(&symbol) {
                tx.execute("UPDATE popularity_events SET result=(?4/price-1)*100 WHERE date=?1 AND due=?2 AND symbol=?3 AND price>0",params![date,time,symbol,tape.price])?;
            }
        }
        tx.commit()?;
        Ok(notify)
    }

    pub(crate) fn popularity(
        &self,
        day: Option<NaiveDate>,
        at: Option<NaiveTime>,
    ) -> Result<Report> {
        let db = self.lock();
        let dates = db
            .prepare("SELECT DISTINCT date FROM popularity_frames ORDER BY date DESC")?
            .query_map([], |row| parsed(0, &row.get::<_, String>(0)?))?
            .collect::<Result<Vec<NaiveDate>>>()?;
        let Some(date) = day.or_else(|| dates.first().copied()) else {
            let frame = if at.is_none() {
                db.query_row("SELECT data FROM popularity_preview WHERE id=1", [], decode)
                    .optional()?
            } else {
                None
            };
            return Ok(Report {
                frame,
                ..Report::default()
            });
        };
        let key = date.to_string();
        let times = db
            .prepare("SELECT time FROM popularity_frames WHERE date=?1 ORDER BY time")?
            .query_map([&key], |row| parsed(0, &row.get::<_, String>(0)?))?
            .collect::<Result<Vec<NaiveTime>>>()?;
        let mut report = Report {
            dates,
            times,
            ..Report::default()
        };
        let Some(time) = report
            .times
            .iter()
            .rev()
            .find(|&&time| at.is_none_or(|cutoff| time <= cutoff))
            .copied()
        else {
            return Ok(report);
        };
        report.frame = Some(db.query_row(
            "SELECT data FROM popularity_frames WHERE date=?1 AND time=?2",
            params![key, time.to_string()],
            decode,
        )?);
        let start = report
            .dates
            .iter()
            .filter(|&&day| day <= date)
            .take(20)
            .last()
            .unwrap_or(&date);
        report.studies = db.prepare("WITH samples AS (
          SELECT signal,CASE WHEN date<?2 OR due<=?3 THEN result END AS gain FROM popularity_events
          WHERE date BETWEEN ?1 AND ?2 AND (date<?2 OR time<=?3)
        ) SELECT signal,count(*),count(gain),coalesce(sum(gain>0),0),coalesce(avg(gain),0) FROM samples GROUP BY signal ORDER BY count(*) DESC,signal")?
            .query_map(params![start.to_string(),key,time.to_string()],|row| Ok(Study{ signal:row.get(0)?, count:row.get(1)?, settled:row.get(2)?, positive:row.get(3)?, mean:row.get(4)? }))?.collect::<Result<_>>()?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quant_core::popularity::Entry;

    #[test]
    fn dropped_stock_settles_once_across_lunch_without_future_leakage() {
        let store = Store::in_memory().unwrap();
        let date = "2026-12-28".parse().unwrap();
        let start = "11:20:00".parse().unwrap();
        let end = "13:20:00".parse().unwrap();
        assert_eq!(shift(start, 30), Some(end));
        assert_eq!(shift(end, -30), Some(start));
        assert_eq!(shift("14:35:00".parse().unwrap(), 30), None);
        let mut frame = Frame {
            date,
            time: start,
            quote_date: date,
            rows: vec![Entry {
                symbol: "sz000001".into(),
                rank: 1,
                signals: vec!["低位异动".into()],
                tape: Some(Tape {
                    price: 10.,
                    ..Tape::default()
                }),
                ..Entry::default()
            }],
            ..Frame::default()
        };
        let quotes = HashMap::from([(
            "sz000001".into(),
            Tape {
                price: 11.,
                ..Tape::default()
            },
        )]);
        assert!(store.save_popularity(&frame, &quotes).unwrap());
        assert!(!store.save_popularity(&frame, &quotes).unwrap());
        frame.time = shift(start, 5).unwrap();
        assert!(!store.save_popularity(&frame, &quotes).unwrap());
        frame.time = end;
        frame.rows.clear();
        store.save_popularity(&frame, &quotes).unwrap();
        let replay = store.popularity(Some(date), Some(start)).unwrap();
        assert_eq!(replay.studies[0].settled, 0);
        let report = store.popularity(None, None).unwrap();
        assert_eq!(report.times.len(), 3);
        assert_eq!(report.studies[0].count, 1);
        assert_eq!(report.studies[0].positive, 1);
        assert!((report.studies[0].mean - 10.).abs() < 1e-7);
        assert_eq!(store.unread_events(date).unwrap().len(), 1);
    }
}
