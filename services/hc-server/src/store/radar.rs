use super::*;
use chrono::NaiveTime;
use quant_core::radar::{Frame, Report, Sample};

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS radar_frames (
    date TEXT NOT NULL, time TEXT NOT NULL, stocks TEXT NOT NULL,
    PRIMARY KEY(date,time)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS radar_topics (
    date TEXT NOT NULL, symbol TEXT NOT NULL, time TEXT NOT NULL, topics TEXT NOT NULL,
    PRIMARY KEY(date,symbol)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS radar_samples (
    date TEXT NOT NULL, time TEXT NOT NULL, symbol TEXT NOT NULL,
    change REAL NOT NULL, sealed INTEGER NOT NULL, opens INTEGER NOT NULL,
    PRIMARY KEY(date,time,symbol)
) WITHOUT ROWID;";

impl Store {
    pub(crate) fn save_radar(&self, frame: &Frame) -> Result<()> {
        let stocks = serde_json::to_string(&frame.stocks).map_err(|error| invalid(2, error))?;
        let mut db = self.lock();
        let transaction = db.transaction()?;
        let date = frame.date.to_string();
        let time = frame.time.to_string();
        transaction.execute(
            "INSERT INTO radar_frames(date,time,stocks) VALUES(?1,?2,?3)
            ON CONFLICT(date,time) DO UPDATE SET stocks=excluded.stocks",
            params![date, time, stocks],
        )?;
        transaction.execute(
            "DELETE FROM radar_samples WHERE date=?1 AND time=?2",
            params![date, time],
        )?;
        let mut insert =
            transaction.prepare("INSERT INTO radar_samples VALUES(?1,?2,?3,?4,?5,?6)")?;
        for stock in &frame.stocks {
            insert.execute(params![
                date,
                time,
                stock.symbol,
                stock.change,
                stock.sealed(),
                stock.opens
            ])?;
        }
        drop(insert);
        transaction.commit()
    }

    pub(crate) fn radar_history(&self, frame: &mut Frame) -> Result<()> {
        let mut positions = frame
            .stocks
            .iter_mut()
            .map(|stock| (stock.symbol.clone(), &mut stock.history))
            .collect::<std::collections::HashMap<_, _>>();
        let db = self.lock();
        let mut query=db.prepare("SELECT time,symbol,change,sealed,opens FROM radar_samples WHERE date=?1 AND time<=?2 ORDER BY time")?;
        let mut rows = query.query(params![frame.date.to_string(), frame.time.to_string()])?;
        while let Some(row) = rows.next()? {
            if let Some(history) = positions.get_mut(&row.get::<_, String>(1)?) {
                history.push(Sample {
                    time: parsed(0, &row.get::<_, String>(0)?)?,
                    change: row.get(2)?,
                    sealed: row.get(3)?,
                    opens: row.get(4)?,
                });
            }
        }
        Ok(())
    }

    pub(crate) fn radar_topics(
        &self,
        date: NaiveDate,
        time: NaiveTime,
        symbol: &str,
        topics: &[String],
    ) -> Result<()> {
        self.lock().execute(
            "INSERT OR IGNORE INTO radar_topics VALUES(?1,?2,?3,?4)",
            params![
                date.to_string(),
                symbol,
                time.to_string(),
                serde_json::to_string(topics).map_err(|error| invalid(3, error))?
            ],
        )?;
        Ok(())
    }

    pub(crate) fn radar(&self, date: Option<NaiveDate>, at: Option<NaiveTime>) -> Result<Report> {
        let db = self.lock();
        let dates = db
            .prepare("SELECT DISTINCT date FROM radar_frames ORDER BY date DESC")?
            .query_map([], |row| parsed(0, &row.get::<_, String>(0)?))?
            .collect::<Result<Vec<NaiveDate>>>()?;
        let Some(day) = date.or_else(|| dates.first().copied()) else {
            return Ok(Report::default());
        };
        let key = day.to_string();
        let times = db
            .prepare("SELECT time FROM radar_frames WHERE date=?1 ORDER BY time")?
            .query_map([&key], |row| parsed(0, &row.get::<_, String>(0)?))?
            .collect::<Result<Vec<NaiveTime>>>()?;
        let mut report = Report {
            dates,
            times,
            frame: None,
        };
        let Some(&time) = report
            .times
            .iter()
            .rev()
            .find(|&&time| at.is_none_or(|cut| time <= cut))
        else {
            return Ok(report);
        };
        let data: String = db.query_row(
            "SELECT stocks FROM radar_frames WHERE date=?1 AND time=?2",
            params![key, time.to_string()],
            |row| row.get(0),
        )?;
        let mut frame = Frame {
            date: day,
            time,
            stocks: serde_json::from_str(&data).map_err(|error| invalid(0, error))?,
        };
        let mut query = db.prepare(
            "SELECT symbol,topics FROM radar_topics WHERE date=?1 AND (?2 IS NULL OR time<=?2)",
        )?;
        let mut tags = query
            .query_map(params![key, at.map(|value| value.to_string())], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<std::collections::HashMap<_, _>>>()?;
        for stock in &mut frame.stocks {
            if let Some(raw) = tags.remove(&stock.symbol) {
                stock.topics = serde_json::from_str(&raw).map_err(|error| invalid(1, error))?;
            }
        }
        report.frame = Some(frame);
        Ok(report)
    }
}
