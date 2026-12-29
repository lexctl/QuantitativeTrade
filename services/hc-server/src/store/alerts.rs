use quant_core::strategy::StrategySpec;
use rusqlite::{Result, params};
use serde::Serialize;

use super::{Store, from_json};

#[derive(Serialize)]
pub(crate) struct Monitor {
    #[serde(skip)]
    pub id: i64,
    pub strategy_id: i64,
    pub version: i64,
    pub minutes: u8,
    #[serde(skip)]
    pub spec: StrategySpec,
    #[serde(skip)]
    pub cursor: String,
    pub last_bar: Option<String>,
    pub delay_seconds: Option<i64>,
    pub error: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Alert {
    id: i64,
    name: String,
    symbol: String,
    version: i64,
    minutes: u8,
    end_time: String,
    side: String,
    price: f64,
}

#[derive(Serialize)]
pub(crate) struct PriceWatch {
    #[serde(skip)]
    pub id: i64,
    pub strategy_id: i64,
    pub version: i64,
    pub above: bool,
    pub target: f64,
    pub symbol: String,
    pub error: Option<String>,
    #[serde(skip)]
    pub since: String,
}

pub(crate) struct Trigger {
    pub end_time: String,
    pub side: &'static str,
    pub price: f64,
}

impl Store {
    pub(crate) fn set_price_watch(
        &self,
        strategy: i64,
        version: i64,
        above: bool,
        target: Option<f64>,
        since: &str,
    ) -> Result<bool> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let latest: Option<i64> = tx.query_row(
            "SELECT MAX(version) FROM active_strategy_versions WHERE strategy_id=?1",
            [strategy],
            |row| row.get(0),
        )?;
        if latest != Some(version) {
            return Ok(false);
        }
        tx.execute("DELETE FROM price_watches WHERE strategy_id=?1", [strategy])?;
        if let Some(price) = target {
            tx.execute("INSERT INTO price_watches(strategy_id,version,above,target,since) VALUES (?1,?2,?3,?4,?5)",
                params![strategy,version,above,price,since])?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn price_watches(&self) -> Result<Vec<PriceWatch>> {
        self.lock().prepare(
            "SELECT id,strategy_id,version,above,target,since,json_extract(spec,'$.symbol'),error
             FROM price_watches JOIN strategy_versions USING(strategy_id,version) ORDER BY id"
        )?.query_map([], |row| Ok(PriceWatch {
            id: row.get(0)?, strategy_id: row.get(1)?, version: row.get(2)?,
            above: row.get(3)?, target: row.get(4)?, since: row.get(5)?, symbol: row.get(6)?, error: row.get(7)?,
        }))?.collect()
    }

    pub(crate) fn price_error(&self, id: i64, error: Option<&str>) -> Result<usize> {
        self.lock().execute(
            "UPDATE price_watches SET error=?2 WHERE id=?1 AND error IS NOT ?2",
            params![id, error],
        )
    }

    pub(crate) fn trigger_price(&self, watch: &PriceWatch, time: &str, price: f64) -> Result<bool> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        if tx.execute("DELETE FROM price_watches WHERE id=?1", [watch.id])? == 0 {
            return Ok(false);
        }
        let side = if watch.above { "above" } else { "below" };
        tx.execute("INSERT INTO alerts(strategy_id,version,minutes,end_time,side,price) VALUES (?1,?2,0,?3,?4,?5)",
            params![watch.strategy_id,watch.version,time,side,price])?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn set_monitor(
        &self,
        strategy_id: i64,
        version: i64,
        minutes: Option<u8>,
        start: &str,
    ) -> Result<bool> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let latest: Option<i64> = tx.query_row(
            "SELECT MAX(version) FROM active_strategy_versions WHERE strategy_id = ?1",
            [strategy_id],
            |row| row.get(0),
        )?;
        if latest != Some(version) {
            return Ok(false);
        }
        if let Some(minutes) = minutes {
            tx.execute(
                "INSERT INTO monitors(strategy_id,version,minutes,cursor) VALUES (?1,?2,?3,?4)
                 ON CONFLICT(strategy_id) DO UPDATE SET id=excluded.id, version=excluded.version,
                 minutes=excluded.minutes, cursor=excluded.cursor, last_bar=NULL, error=NULL, delay_seconds=NULL
                 WHERE minutes != excluded.minutes OR version != excluded.version",
                params![strategy_id, version, minutes, start],
            )?;
        } else {
            tx.execute("DELETE FROM monitors WHERE strategy_id=?1", [strategy_id])?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn monitors(&self) -> Result<Vec<Monitor>> {
        self.lock()
            .prepare(
                "SELECT id, strategy_id, version, minutes, cursor, last_bar, error, spec, delay_seconds
             FROM monitors JOIN strategy_versions USING(strategy_id,version) ORDER BY id",
            )?
            .query_map([], |row| {
                Ok(Monitor {
                    id: row.get(0)?,
                    strategy_id: row.get(1)?,
                    version: row.get(2)?,
                    minutes: row.get(3)?,
                    cursor: row.get(4)?,
                    last_bar: row.get(5)?,
                    delay_seconds: row.get(8)?,
                    error: row.get(6)?,
                    spec: from_json(7, &row.get::<_, String>(7)?)?,
                })
            })?
            .collect()
    }

    pub(crate) fn monitor_error(&self, id: i64, error: &str) -> Result<usize> {
        self.lock().execute(
            "UPDATE monitors SET error=?2 WHERE id=?1",
            params![id, error],
        )
    }

    pub(crate) fn record_signals(
        &self,
        monitor: &Monitor,
        last: &str,
        signals: &[Trigger],
        delay_seconds: Option<i64>,
    ) -> Result<()> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let active = tx.execute(
            "UPDATE monitors SET cursor=max(cursor,?1),last_bar=?1,error=NULL,
             delay_seconds=CASE WHEN last_bar=?1 THEN delay_seconds ELSE ?4 END WHERE id=?2 AND cursor=?3",
            params![last, monitor.id, monitor.cursor, delay_seconds],
        )?;
        if active > 0 {
            for signal in signals {
                tx.execute(
                    "INSERT INTO alerts(strategy_id,version,minutes,end_time,side,price) VALUES (?1,?2,?3,?4,?5,?6)
                     ON CONFLICT DO NOTHING",
                    params![monitor.strategy_id, monitor.version, monitor.minutes, signal.end_time, signal.side, signal.price],
                )?;
            }
        }
        tx.commit()
    }

    pub(crate) fn unread_alerts(&self) -> Result<Vec<Alert>> {
        self.lock()
            .prepare(
                "SELECT id, spec, version, minutes, end_time, side, price FROM alerts
             JOIN strategy_versions USING(strategy_id,version)
             WHERE id NOT IN (SELECT id FROM read_alerts) ORDER BY id LIMIT 50",
            )?
            .query_map([], |row| {
                let spec = from_json(1, &row.get::<_, String>(1)?)?;
                Ok(Alert {
                    id: row.get(0)?,
                    name: spec.name,
                    symbol: spec.symbol,
                    version: row.get(2)?,
                    minutes: row.get(3)?,
                    end_time: row.get(4)?,
                    side: row.get(5)?,
                    price: row.get(6)?,
                })
            })?
            .collect()
    }

    pub(crate) fn acknowledge(&self, id: i64) -> Result<usize> {
        self.lock().execute(
            "INSERT OR IGNORE INTO read_alerts SELECT id FROM alerts WHERE id=?1",
            [id],
        )
    }
}
