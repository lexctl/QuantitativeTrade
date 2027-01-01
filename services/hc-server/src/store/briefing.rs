use super::Store;
use rusqlite::{Connection, OptionalExtension, Result, params};
use serde::Serialize;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS dispatches (
 id INTEGER PRIMARY KEY, kind TEXT NOT NULL, source TEXT NOT NULL,
 symbol TEXT NOT NULL, published TEXT NOT NULL, title TEXT NOT NULL,
 body TEXT NOT NULL, url TEXT NOT NULL, important INTEGER NOT NULL,
 unread INTEGER NOT NULL, seen TEXT NOT NULL,
 UNIQUE(kind,source,symbol)
);
CREATE INDEX IF NOT EXISTS dispatch_date ON dispatches(kind,published DESC,id DESC);
CREATE INDEX IF NOT EXISTS dispatch_unread ON dispatches(unread,id);
CREATE TABLE IF NOT EXISTS filings (
 symbol TEXT NOT NULL, period TEXT NOT NULL, updated TEXT NOT NULL,
 payload TEXT NOT NULL, PRIMARY KEY(symbol,period)
);
CREATE TABLE IF NOT EXISTS industries(symbol TEXT PRIMARY KEY, industry TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS briefing_state(key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

#[derive(Serialize, Default)]
pub(crate) struct Item {
    pub id: i64,
    pub symbol: String,
    pub published: String,
    pub title: String,
    pub body: String,
    pub url: String,
    pub important: bool,
    pub unread: bool,
}

impl Item {
    pub fn insert(&self, db: &Connection, kind: &str, source: &str, now: &str) -> Result<()> {
        db.execute("INSERT INTO dispatches(kind,source,symbol,published,title,body,url,important,unread,seen)
    VALUES(?,?,?,?,?,?,?,?,?,?) ON CONFLICT(kind,source,symbol) DO UPDATE SET
    title=excluded.title, body=excluded.body, important=excluded.important, unread=excluded.unread,
    published=excluded.published, seen=excluded.seen WHERE dispatches.title<>excluded.title OR dispatches.body<>excluded.body",
    params![kind,source,self.symbol,self.published,self.title,self.body,self.url,self.important,self.unread,now])?;
        Ok(())
    }
}

impl Store {
    pub(crate) fn briefing_state(&self, key: &str) -> Result<Option<String>> {
        self.lock()
            .query_row(
                "SELECT value FROM briefing_state WHERE key=?",
                [key],
                |row| row.get(0),
            )
            .optional()
    }
    pub(crate) fn set_briefing_state(&self, key: &str, value: &str) -> Result<()> {
        self.lock().execute(
            "INSERT OR REPLACE INTO briefing_state VALUES (?,?)",
            [key, value],
        )?;
        Ok(())
    }
    pub(crate) fn briefing_write(
        &self,
        work: impl FnOnce(&Connection) -> Result<()>,
    ) -> Result<()> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        work(&tx)?;
        tx.commit()
    }
    pub(crate) fn read_dispatch(&self, id: i64) -> Result<()> {
        self.lock()
            .execute("UPDATE dispatches SET unread=0 WHERE id=?", [id])?;
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn dispatches(
        &self,
        kind: &str,
        term: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<Item>> {
        self.ordered_dispatches(kind, term, offset, limit, None, true)
    }

    pub(crate) fn ordered_dispatches(
        &self,
        kind: &str,
        term: &str,
        offset: usize,
        limit: usize,
        column: Option<&str>,
        descending: bool,
    ) -> Result<Vec<Item>> {
        let field = match column {
            Some("symbol") => "symbol",
            Some("title") => "title",
            _ => "published",
        };
        let direction = if column.is_none() || descending { "DESC" } else { "ASC" };
        let db = self.lock();
        let filter = match kind {
            "alerts" => "unread=1",
            "watch" => "kind='notice' AND symbol IN (SELECT symbol FROM watchlist)",
            "important" => "important=1",
            "financial" => "kind='financial'",
            _ => "kind='daily'",
        };
        let sql=format!("SELECT id,symbol,published,title,body,url,important,unread FROM dispatches WHERE {filter}
        AND (?1='' OR instr(title,?1)>0 OR instr(symbol,?1)>0) ORDER BY {field} {direction},id DESC LIMIT ?2 OFFSET ?3");
        let mut items = db
            .prepare(&sql)?
            .query_map(params![term, limit, offset], |row| {
                Ok(Item {
                    id: row.get(0)?,
                    symbol: row.get(1)?,
                    published: row.get(2)?,
                    title: row.get(3)?,
                    body: row.get(4)?,
                    url: row.get(5)?,
                    important: row.get(6)?,
                    unread: row.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        if kind == "financial" || kind == "important" {
            for item in &mut items {
                let values:Option<(String,String)>=db.query_row("SELECT current.payload,previous.payload FROM dispatches event
                JOIN filings current ON current.symbol=event.symbol AND event.source=current.period||'/'||current.updated
                JOIN filings previous ON previous.symbol=current.symbol AND previous.period=date(current.period,'start of month','-2 months','-1 day')
                WHERE event.id=? AND event.kind='financial' AND substr(current.period,6,2)<>'03'",[item.id],|row|Ok((row.get(0)?,row.get(1)?))).optional()?;
                if let Some((current, previous)) = values {
                    let current: serde_json::Value =
                        serde_json::from_str(&current).unwrap_or_default();
                    let previous: serde_json::Value =
                        serde_json::from_str(&previous).unwrap_or_default();
                    let mut metrics = Vec::new();
                    for (key, label) in [
                        ("TOTALOPERATEREVE", "营收"),
                        ("PARENTNETPROFIT", "归母"),
                        ("KCFJCXSYJLR", "扣非"),
                        ("NETCASH_OPERATE_PK", "经营现金流"),
                    ] {
                        if let (Some(total), Some(prior)) =
                            (current[key].as_f64(), previous[key].as_f64())
                        {
                            metrics.push(format!("{label} {:.2}亿", (total - prior) / 1e8));
                        }
                    }
                    if !metrics.is_empty() {
                        item.body
                            .push_str(&format!("\n单季估算（累计差额） · {}", metrics.join(" · ")));
                    }
                }
            }
        }
        Ok(items)
    }
    pub(crate) fn briefing_counts(&self) -> Result<(usize, usize)> {
        self.lock().query_row(
            "SELECT COUNT(*),COUNT(DISTINCT symbol) FROM filings",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }
    pub(crate) fn industry_map(&self) -> Result<std::collections::HashMap<String, String>> {
        self.lock()
            .prepare("SELECT symbol,industry FROM industries")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }
    pub(crate) fn daily_events(
        &self,
        from: &str,
        to: &str,
    ) -> Result<Vec<(String, String, String, bool, String)>> {
        self.lock().prepare("SELECT kind,symbol,title,important,body FROM dispatches WHERE kind IN ('notice','financial')
    AND published>?1 AND published<=?2 ORDER BY important DESC,published DESC")?.query_map([from,to],|row|{
    let body:String=row.get(4)?;
    Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,body.lines().next().unwrap_or_default().to_string()))
    })?.collect()
    }
}
