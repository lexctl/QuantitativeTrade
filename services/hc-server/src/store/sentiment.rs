use super::{Store, invalid};
use chrono::NaiveDate;
use quant_core::screener::{FundEffect, Kind, Screen, ScreenRow};
use quant_core::screener::{SentimentEdit, SentimentProposal, SentimentRules};
use rusqlite::{OptionalExtension, Result, params};

const KEY: &str = "sentiment_rules";

impl Store {
    pub(crate) fn fund_effect(
        &self,
        date: NaiveDate,
        rows: &[ScreenRow],
    ) -> Result<Option<FundEffect>> {
        let volumes = self.lock().prepare(
            "SELECT s.symbol,b.volume FROM screen_rows s JOIN bars b ON b.symbol=s.symbol AND b.date=s.date WHERE s.date=?1 AND b.volume>0"
        )?.query_map([date.to_string()],|row|Ok((row.get::<_,String>(0)?,row.get::<_,i64>(1)?)))?
            .collect::<Result<std::collections::HashMap<_,_>>>()?;
        let stocks = Screen {
            kind: Kind::Stock,
            ..Screen::default()
        };
        let mut count = 0;
        let mut rising = 0;
        let mut above = 0.0;
        let mut amount = 0.0;
        let mut gap = 0.0;
        for row in rows.iter().filter(|row| stocks.matches(row)) {
            let Some(volume) = volumes.get(&row.symbol) else {
                continue;
            };
            let marked = row.price * *volume as f64;
            count += 1;
            rising += usize::from(row.change > 0.0);
            if marked > row.amount {
                above += row.amount;
            }
            gap += marked - row.amount;
            amount += row.amount;
        }
        if count == 0 {
            return Ok(None);
        }
        let percent = |ratio: f64| (ratio * 10000.0).round() / 100.0;
        Ok(Some(FundEffect {
            count,
            rising_pct: percent(rising as f64 / count as f64),
            above_vwap_amount_pct: percent(above / amount),
            weighted_gap_pct: percent(gap / amount),
        }))
    }

    pub(crate) fn sentiment_rules(&self) -> Result<SentimentRules> {
        match self.meta(KEY)? {
            Some(text) => serde_json::from_str(&text).map_err(|error| invalid(0, error)),
            None => Ok(SentimentRules::default()),
        }
    }

    pub(crate) fn apply_sentiment(
        &self,
        current: SentimentRules,
        next: SentimentRules,
    ) -> Result<bool> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let stored: Option<String> = tx
            .query_row("SELECT value FROM meta WHERE key=?1", [KEY], |row| {
                row.get(0)
            })
            .optional()?;
        let actual = stored
            .as_deref()
            .map(serde_json::from_str::<SentimentRules>)
            .transpose()
            .map_err(|error| invalid(0, error))?
            .unwrap_or_default();
        if actual != current && actual != next {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta VALUES(?1,?2)",
            params![KEY, serde_json::to_string(&next).expect("rules")],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn start_sentiment_edit(&self, current: SentimentRules) -> Result<i64> {
        let db = self.lock();
        db.execute(
            "INSERT INTO sentiment_edits(current) VALUES(?1)",
            [serde_json::to_string(&current).expect("rules")],
        )?;
        Ok(db.last_insert_rowid())
    }

    pub(crate) fn finish_sentiment_edit(
        &self,
        id: i64,
        result: Result<SentimentProposal, String>,
    ) -> Result<()> {
        let (proposal, error) = match result {
            Ok(value) => (Some(serde_json::to_string(&value).expect("proposal")), None),
            Err(message) => (None, Some(message)),
        };
        self.lock().execute(
            "UPDATE sentiment_edits SET proposal=?2,error=?3 WHERE id=?1",
            params![id, proposal, error],
        )?;
        Ok(())
    }

    pub(crate) fn sentiment_edit(&self, id: i64) -> Result<Option<SentimentEdit>> {
        self.lock()
            .query_row(
                "SELECT current,proposal,error FROM sentiment_edits WHERE id=?1",
                [id],
                |row| {
                    Ok(SentimentEdit {
                        id,
                        current: serde_json::from_str(&row.get::<_, String>(0)?)
                            .map_err(|error| invalid(0, error))?,
                        proposal: row
                            .get::<_, Option<String>>(1)?
                            .as_deref()
                            .map(serde_json::from_str)
                            .transpose()
                            .map_err(|error| invalid(1, error))?,
                        error: row.get(2)?,
                    })
                },
            )
            .optional()
    }
}
