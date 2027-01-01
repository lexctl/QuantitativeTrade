use super::{Store, parsed};
use crate::market::Quote;
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use quant_core::screener::{AuctionRanking, AuctionRow};
use rusqlite::{Result, params};

pub(crate) fn window(now: NaiveDateTime) -> bool {
    now.weekday().number_from_monday() <= 5 && now.hour() == 9 && (25..30).contains(&now.minute())
}

impl Store {
    pub(crate) fn record_auction(&self, date: NaiveDate, quotes: &[Quote]) -> Result<()> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let mut write = tx.prepare("INSERT INTO auction_quotes(date,symbol,time,name,change_pct,amount,baseline,previous_amount)
            SELECT ?1, w.symbol, ?3, ?4, ?5, ?6, s.date, json_extract(s.row,'$.amount')
            FROM watchlist w LEFT JOIN screen_rows s ON s.symbol=w.symbol AND s.date < ?1
            WHERE w.symbol=?2
            ON CONFLICT(date,symbol) DO UPDATE SET time=excluded.time,name=excluded.name,
            change_pct=excluded.change_pct,amount=excluded.amount,
            baseline=excluded.baseline,previous_amount=excluded.previous_amount
            WHERE excluded.time>=auction_quotes.time")?;
        for quote in quotes {
            let Some(time) = quote.time else { continue };
            if quote.date != date
                || !window(date.and_time(time))
                || quote.open <= 0.0
                || quote.prev_close <= 0.0
                || quote.amount <= 0.0
                || quote.volume <= 0
            {
                continue;
            }
            let change = ((quote.open / quote.prev_close - 1.0) * 10000.0).round() / 100.0;
            write.execute(params![
                date.to_string(),
                quote.symbol,
                time.to_string(),
                quote.name,
                change,
                quote.amount
            ])?;
        }
        drop(write);
        tx.commit()
    }

    pub(crate) fn auction_ranking(&self, date: NaiveDate) -> Result<AuctionRanking> {
        let db = self.lock();
        let mut ranking = AuctionRanking {
            date,
            baseline: None,
            total: 0,
            filtered: 0,
            rows: Vec::new(),
        };
        let mut query = db.prepare(
            "SELECT w.symbol,q.name,q.change_pct,q.amount,q.baseline,q.previous_amount
            FROM watchlist w LEFT JOIN auction_quotes q ON w.symbol=q.symbol AND q.date=?1",
        )?;
        let mut quotes = query.query([date.to_string()])?;
        while let Some(row) = quotes.next()? {
            ranking.total += 1;
            let Some(change_pct) = row.get::<_, Option<f64>>(2)? else {
                continue;
            };
            if change_pct <= -3.0 || change_pct >= 5.0 {
                ranking.filtered += 1;
                continue;
            }
            let Some(previous) = row.get::<_, Option<f64>>(5)?.filter(|value| *value > 0.0) else {
                continue;
            };
            let baseline = parsed(4, &row.get::<_, String>(4)?)?;
            ranking.baseline = Some(baseline);
            let amount = row.get(3)?;
            ranking.rows.push(AuctionRow {
                symbol: row.get(0)?,
                name: row.get(1)?,
                change_pct,
                amount,
                strength_pct: amount / previous * 100.0,
            });
        }
        ranking.rows.sort_by(|left, right| {
            right
                .strength_pct
                .total_cmp(&left.strength_pct)
                .then_with(|| right.amount.total_cmp(&left.amount))
                .then_with(|| left.symbol.cmp(&right.symbol))
        });
        Ok(ranking)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ranks_only_valid_auction_prints_without_changing_watchlist() {
        let store = Store::in_memory().unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let symbols: Vec<_> = (1..=5).map(|index| format!("sh60000{index}")).collect();
        store.set_watchlist(&symbols).unwrap();
        let rows = symbols.iter().enumerate().map(|(index,symbol)| {
            serde_json::from_value(json!({"symbol":symbol,"name":symbol,"price":10.0,"amount":if index==1 {1000.0} else {10000.0},"change":0.0,"days":100})).unwrap()
        }).collect::<Vec<_>>();
        store
            .publish_screen(date.pred_opt().unwrap(), &rows)
            .unwrap();
        let quotes = [10.1, 10.0, 9.7, 10.5, 10.2]
            .into_iter()
            .enumerate()
            .map(|(index, open)| Quote {
                symbol: symbols[index].clone(),
                name: "样本".into(),
                date,
                time: chrono::NaiveTime::from_hms_opt(9, if index == 4 { 30 } else { 25 }, 0),
                amount: if index == 0 { 200.0 } else { 100.0 },
                open,
                prev_close: 10.0,
                price: open,
                volume: 100,
                high: open,
                low: open,
                change_pct: 0.0,
                bids: [None; 5],
                asks: [None; 5],
                pe: None,
                pb: None,
                market_cap: None,
                limit_up: None,
                limit_down: None,
                volume_ratio: None,
                turnover: None,
            })
            .collect::<Vec<_>>();
        store.record_auction(date, &quotes).unwrap();
        store.record_auction(date, &quotes).unwrap();
        store.publish_screen(date, &rows).unwrap();
        let result = store.auction_ranking(date).unwrap();
        assert_eq!(result.filtered, 2);
        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.rows[0].symbol, symbols[1]);
        assert_eq!(result.rows[0].strength_pct, 10.0);
        assert_eq!(result.rows[1].strength_pct, 2.0);
        assert_eq!(store.watchlist().unwrap(), symbols);
    }
}
