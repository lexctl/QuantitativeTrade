use super::{Store, invalid, parsed};
use chrono::{NaiveDate, NaiveDateTime};
use quant_core::{
    screener::LimitUpIndex,
    watch::{Event, Pulse},
};
use rusqlite::{Connection, OptionalExtension, Result, params};

pub(super) fn settle(db: &Connection, date: NaiveDate) -> Result<()> {
    db.execute("UPDATE market_events SET close=(SELECT json_extract(row,'$.price') FROM screen_rows WHERE date=?1 AND symbol=market_events.symbol AND json_extract(row,'$.amount')>0) WHERE date=?1 AND price IS NOT NULL",[date.to_string()])?;
    Ok(())
}

fn events(db: &Connection, date: NaiveDate, unread: bool) -> Result<Vec<Event>> {
    db.prepare("SELECT id,time,symbol,name,reason,price,close,unread FROM market_events WHERE date=?1 AND (NOT ?2 OR unread) ORDER BY time DESC,id DESC")?.query_map(params![date.to_string(),unread],|row| Ok(Event{id:row.get(0)?,date,time:parsed(1,&row.get::<_,String>(1)?)?,symbol:row.get(2)?,name:row.get(3)?,reason:row.get(4)?,price:row.get(5)?,close:row.get(6)?,unread:row.get(7)?}))?.collect()
}

impl Store {
    pub(crate) fn pulse(&self, date: NaiveDate) -> Result<Pulse> {
        let db = self.lock();
        let index = db
            .query_row(
                "SELECT data FROM market_index WHERE date=?1",
                [date.to_string()],
                |row| {
                    serde_json::from_str(&row.get::<_, String>(0)?)
                        .map_err(|error| invalid(0, error))
                },
            )
            .optional()?;
        Ok(Pulse {
            date,
            index,
            events: events(&db, date, false)?,
            breadth: super::breadth::read(&db, date)?,
        })
    }
    pub(crate) fn unread_events(&self, date: NaiveDate) -> Result<Vec<Event>> {
        events(&self.lock(), date, true)
    }
    pub(crate) fn read_event(&self, id: i64) -> Result<()> {
        self.lock()
            .execute("UPDATE market_events SET unread=0 WHERE id=?1", [id])?;
        Ok(())
    }
    pub(crate) fn save_index(&self, index: &LimitUpIndex, now: NaiveDateTime) -> Result<bool> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let date = index.date.to_string();
        tx.execute("INSERT INTO market_index VALUES(?1,?2,?3) ON CONFLICT(date) DO UPDATE SET time=excluded.time,data=excluded.data WHERE time<=excluded.time AND data<>excluded.data",params![date,index.time.to_string(),serde_json::to_string(index).expect("index")])?;
        let mut notify = false;
        if let Some(sentiment) = &index.sentiment {
            for turn in &sentiment.reversals {
                let direction = if turn.to_score > turn.from_score {
                    "弱转强"
                } else {
                    "强转弱"
                };
                let reason = format!(
                    "情绪{direction} · {} → {} 分 · 5分钟 {:+.2}%",
                    turn.from_score, turn.to_score, turn.change_5m_pct
                );
                let fresh = (0..=120)
                    .contains(&(now - index.date.and_time(turn.confirmed_at)).num_seconds());
                let inserted=tx.execute("INSERT OR IGNORE INTO market_events(date,time,symbol,name,kind,reason,unread) VALUES(?1,?2,'883900','昨日涨停表现','turn',?3,?4)",params![date,turn.confirmed_at.to_string(),reason,fresh])?;
                notify |= fresh && inserted > 0;
            }
        }
        tx.commit()?;
        Ok(notify)
    }
    pub(crate) fn watch_event(
        &self,
        at: NaiveDateTime,
        symbol: &str,
        name: &str,
        kind: &str,
        price: f64,
        reason: &str,
    ) -> Result<bool> {
        let cooldown = if kind == "auction" { 86400 } else { 600 };
        let changed=self.lock().execute("INSERT OR IGNORE INTO market_events(date,time,symbol,name,kind,price,reason,unread)
 SELECT ?1,?2,?3,?4,?5,?6,?7,1 WHERE EXISTS (SELECT 1 FROM watchlist WHERE symbol=?3)
 AND NOT EXISTS (SELECT 1 FROM market_events WHERE date=?1 AND symbol=?3 AND kind=?5 AND unixepoch(?1||' '||?2)-unixepoch(date||' '||time)<?8)",params![at.date().to_string(),at.time().to_string(),symbol,name,kind,price,reason,cooldown])?;
        Ok(changed > 0)
    }
}

#[test]
fn watch_events_are_deduplicated_and_settle_on_the_matching_day() {
    let store = Store::in_memory().unwrap();
    let date = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
    let at = date.and_hms_opt(9, 45, 0).unwrap();
    let record = |seconds| {
        store
            .watch_event(
                at + chrono::Duration::seconds(seconds),
                "sh600000",
                "样本",
                "up",
                10.0,
                "拉升",
            )
            .unwrap()
    };
    assert!(!record(0));
    store.set_watchlist(&["sh600000".into()]).unwrap();
    assert!(record(0));
    assert!(!record(599));
    assert!(record(600));
    let id = store.unread_events(date).unwrap()[0].id;
    store.read_event(id).unwrap();
    assert_eq!(store.unread_events(date).unwrap().len(), 1);
    let row=serde_json::from_value(serde_json::json!({"symbol":"sh600000","name":"样本","price":11.0,"amount":123.0,"change":1.0,"days":100})).unwrap();
    store.publish_screen(date, &[row]).unwrap();
    let events = store.pulse(date).unwrap().events;
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].close, Some(11.0));
    assert!(
        store
            .pulse(date.succ_opt().unwrap())
            .unwrap()
            .events
            .is_empty()
    );
}
