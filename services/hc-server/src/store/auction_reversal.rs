use super::{Store, invalid};
use chrono::NaiveDate;
use quant_core::{
    adjust::adjustments,
    screener::auction_reversal::{Candidate, LOOKBACK, Pool, Session},
    series::Series,
};
use rusqlite::{OptionalExtension, Result, params};

impl Store {
    pub(crate) fn reversal_pool(&self) -> Result<Option<Pool>> {
        if let Some(text) = self.meta("auction_reversal_pool")? {
            return serde_json::from_str(&text)
                .map(Some)
                .map_err(|error| invalid(0, error));
        }
        let Some((baseline, _)) = self.latest_screen()? else {
            return Ok(None);
        };
        let mut rows = Vec::new();
        for row in self
            .screen_rows(baseline)?
            .iter()
            .filter(|row| Candidate::eligible(row))
        {
            let Some(history) = self.history(&row.symbol)? else {
                continue;
            };
            let end = history.bars.partition_point(|bar| bar.date <= baseline);
            let bars = &history.bars[end.saturating_sub(LOOKBACK + 2)..end];
            let Ok(factors) = adjustments(bars, &history.factors) else {
                continue;
            };
            if let Some(candidate) = Candidate::check(row, &Series::new(bars, &factors), baseline) {
                rows.push(candidate);
            }
        }
        rows.sort_by(|left, right| right.cap.total_cmp(&left.cap));
        let pool = Pool { baseline, rows };
        let db = self.lock();
        let saved=db.execute("INSERT OR REPLACE INTO meta(key,value) SELECT 'auction_reversal_pool',?1 WHERE (SELECT MAX(date) FROM screen_rows)=?2",
            params![serde_json::to_string(&pool).expect("pool"),baseline.to_string()])?;
        Ok((saved == 1).then_some(pool))
    }

    pub(crate) fn reversal_session(&self, date: NaiveDate) -> Result<Option<Session>> {
        self.lock()
            .query_row(
                "SELECT session FROM auction_reversals WHERE date=?1",
                [date.to_string()],
                |row| {
                    serde_json::from_str(&row.get::<_, String>(0)?)
                        .map_err(|error| invalid(0, error))
                },
            )
            .optional()
    }

    pub(crate) fn save_reversal_session(&self, session: &Session) -> Result<()> {
        self.lock().execute(
            "INSERT OR REPLACE INTO auction_reversals VALUES(?1,?2)",
            params![
                session.date.to_string(),
                serde_json::to_string(session).expect("session")
            ],
        )?;
        Ok(())
    }
}
