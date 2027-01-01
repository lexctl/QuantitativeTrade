use super::{Store, invalid, parsed};
use crate::market::{Indication, Quote};
use chrono::NaiveDate;
use chrono::{Datelike, NaiveDateTime, NaiveTime, Timelike};
use quant_core::screener::{AuctionRanking, AuctionRow};
use quant_core::watch::{AuctionBoard, AuctionImbalance, AuctionStock, is_ths_index};
use quant_core::watch::{AuctionPoint, AuctionSeries};
use rusqlite::{Connection, OptionalExtension, Result, params};

pub(crate) fn cutoff() -> NaiveTime {
    NaiveTime::from_hms_opt(9, 28, 45).unwrap()
}

pub(crate) fn sampling(now: NaiveDateTime) -> bool {
    now.weekday().number_from_monday() <= 5 && now.hour() == 9 && (15..25).contains(&now.minute())
}

pub(crate) fn index(symbol: &str) -> bool {
    is_ths_index(symbol) || symbol.starts_with("sh000") || symbol.starts_with("sz399")
}

pub(crate) fn window(now: NaiveDateTime) -> bool {
    now.weekday().number_from_monday() <= 5 && now.hour() == 9 && (25..30).contains(&now.minute())
}

impl Store {
    pub(crate) fn record_indications(
        &self,
        now: NaiveDateTime,
        entries: &[Indication],
    ) -> Result<()> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let mut insert = tx.prepare(
            "INSERT OR REPLACE INTO watch_indications
            VALUES (?1,?2,?3,?4,?5,?6)",
        )?;
        for entry in entries {
            if !sampling(now.date().and_time(entry.time)) || entry.time > now.time() {
                continue;
            }
            insert.execute(params![
                now.date().to_string(),
                entry.symbol,
                entry.time.to_string(),
                entry.price,
                entry.matched,
                entry.unmatched
            ])?;
        }
        drop(insert);
        tx.commit()
    }

    pub(crate) fn auction_series(&self, date: NaiveDate, symbol: &str) -> Result<AuctionSeries> {
        let db = self.lock();
        let day = date.to_string();
        let mut query = db.prepare(
            "SELECT time,price,matched,unmatched FROM watch_indications
            WHERE date=?1 AND symbol=?2 AND time >= '09:15:00' AND time < '09:25:00' ORDER BY time",
        )?;
        let mut points = query
            .query_map(params![day, symbol], |row| {
                Ok(AuctionPoint {
                    time: parsed(0, &row.get::<_, String>(0)?)?,
                    price: row.get(1)?,
                    matched: row.get(2)?,
                    unmatched: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let confirmed_at = db
            .query_row(
                "SELECT time,open_price,open_volume FROM auction_quotes
            WHERE date=?1 AND symbol=?2 AND open_price>0",
                params![day, symbol],
                |row| {
                    points.push(AuctionPoint {
                        time: NaiveTime::from_hms_opt(9, 25, 0).unwrap(),
                        price: row.get(1)?,
                        matched: row.get(2)?,
                        unmatched: None,
                    });
                    parsed(0, &row.get::<_, String>(0)?)
                },
            )
            .optional()?;
        Ok(AuctionSeries {
            date,
            points,
            confirmed_at,
        })
    }

    pub(crate) fn watch_auction(&self, now: NaiveDateTime) -> Result<AuctionBoard> {
        let mut board = self
            .meta("watch_auction")?
            .map(|json| serde_json::from_str::<AuctionBoard>(&json).map_err(|err| invalid(0, err)))
            .transpose()?
            .filter(|board| board.date == now.date())
            .unwrap_or_else(|| empty_board(now.date()));
        board.locked = now.time() >= cutoff();
        if !board.rows.is_empty()
            && let Some(json) = self.meta("watch_auction_ai")?
        {
            let scores: AuctionBoard =
                serde_json::from_str(&json).map_err(|err| invalid(0, err))?;
            apply_scores(&mut board, scores);
        }
        Ok(board)
    }

    pub(crate) fn record_auction(&self, now: NaiveDateTime, quotes: &[Quote]) -> Result<()> {
        let date = now.date();
        let mut db = self.lock();
        let tx = db.transaction()?;
        let mut write = tx.prepare("INSERT OR IGNORE INTO auction_quotes(date,symbol,time,name,change_pct,amount,baseline,previous_amount,open_price,open_volume)
            SELECT ?1, ?2, ?3, ?4, ?5, ?6, s.date, json_extract(s.row,'$.amount'), ?7, ?8
            FROM (SELECT 1) LEFT JOIN screen_rows s ON s.symbol=?2 AND s.date < ?1")?;
        for quote in quotes {
            let Some(time) = quote.time else { continue };
            if quote.date != date
                || time > now.time()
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
                quote.amount,
                quote.open,
                quote.volume
            ])?;
        }
        drop(write);
        if window(now) && now.time() < cutoff() {
            let board = build_board(&tx, now)?;
            tx.execute(
                "INSERT OR REPLACE INTO meta VALUES ('watch_auction',?1)",
                [serde_json::to_string(&board).map_err(|err| invalid(0, err))?],
            )?;
        }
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

fn apply_scores(board: &mut AuctionBoard, scores: AuctionBoard) {
    if scores.date != board.date || scores.rows.len() != board.rows.len() {
        return;
    }
    let pairs = board.rows.iter().zip(&scores.rows);
    if !pairs.clone().all(|(current, saved)| {
        current.symbol == saved.symbol
            && current.open == saved.open
            && current.change_pct == saved.change_pct
            && current.amount == saved.amount
            && current.baseline == saved.baseline
            && current.amount_pct == saved.amount_pct
            && current.imbalance == saved.imbalance
            && current.lift_pct == saved.lift_pct
            && saved.ai_score.is_some()
    }) {
        return;
    }
    for (row, saved) in board.rows.iter_mut().zip(scores.rows) {
        row.ai_score = saved.ai_score;
    }
    board
        .rows
        .sort_by_key(|row| std::cmp::Reverse(row.ai_score));
}

fn empty_board(date: NaiveDate) -> AuctionBoard {
    AuctionBoard {
        date,
        updated: None,
        locked: false,
        rows: Vec::new(),
        missing: Vec::new(),
        indices: Vec::new(),
    }
}

fn build_board(db: &Connection, now: NaiveDateTime) -> Result<AuctionBoard> {
    let mut board = empty_board(now.date());
    board.updated = Some(now.time());
    let mut query = db.prepare(
        "SELECT w.symbol,q.name,q.time,q.open_price,q.change_pct,q.amount,q.baseline,q.previous_amount,
            (SELECT price FROM watch_indications WHERE date=q.date AND symbol=w.symbol
             AND time >= '09:24:00' AND time < '09:24:15' ORDER BY time LIMIT 1), tail.time,tail.matched,tail.unmatched
         FROM watchlist w LEFT JOIN auction_quotes q ON q.date=?1 AND w.symbol=q.symbol
         LEFT JOIN watch_indications tail ON tail.date=q.date AND tail.symbol=w.symbol
            AND tail.time=(SELECT max(time) FROM watch_indications
                WHERE date=q.date AND symbol=w.symbol AND time >= '09:24:45')
         ORDER BY w.position")?;
    let mut entries = query.query([now.date().to_string()])?;
    while let Some(entry) = entries.next()? {
        let symbol: String = entry.get(0)?;
        if index(&symbol) {
            board.indices.push(symbol);
            continue;
        }
        let Some(open) = entry.get::<_, Option<f64>>(3)? else {
            board.missing.push(symbol);
            continue;
        };
        let amount: f64 = entry.get(5)?;
        let amount_pct = entry
            .get::<_, Option<f64>>(7)?
            .filter(|value| *value > 0.0)
            .map(|previous| amount / previous * 100.0);
        let lift_pct = entry
            .get::<_, Option<f64>>(8)?
            .map(|price| (open / price - 1.0) * 100.0);
        let imbalance = match entry.get::<_, Option<i64>>(11)? {
            Some(unmatched) => Some(AuctionImbalance {
                time: parsed(9, &entry.get::<_, String>(9)?)?,
                matched: entry.get(10)?,
                unmatched,
            }),
            None => None,
        };
        let mut stock = AuctionStock {
            symbol,
            name: entry.get(1)?,
            time: parsed(2, &entry.get::<_, String>(2)?)?,
            open,
            change_pct: entry.get(4)?,
            amount,
            lift_pct,
            imbalance,
            baseline: entry
                .get::<_, Option<String>>(6)?
                .map(|date| parsed(6, &date))
                .transpose()?,
            amount_pct,
            score: 0.0,
            ai_score: None,
        };
        stock.score = stock.strength();
        board.rows.push(stock);
    }
    board.rows.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| right.amount.total_cmp(&left.amount))
            .then_with(|| left.symbol.cmp(&right.symbol))
    });
    Ok(board)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn auction_sampling_ends_at_the_matching_second() {
        let store = Store::in_memory().unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let at = |minute, second| date.and_hms_opt(9, minute, second).unwrap();
        let entries =
            [(14, 59), (15, 0), (20, 0), (24, 59), (25, 0), (25, 1)].map(|(minute, second)| {
                Indication {
                    symbol: "sh600001".into(),
                    time: at(minute, second).time(),
                    price: 9.8,
                    matched: Some(500),
                    unmatched: None,
                }
            });
        store.record_indications(at(24, 59), &entries).unwrap();
        let data = store.auction_series(date, "sh600001").unwrap();
        assert_eq!(data.points.len(), 3);
        assert_eq!(data.points[0].time, at(15, 0).time());
        assert_eq!(data.points[2].time, at(24, 59).time());
        assert!(!sampling(at(25, 0)));
        assert!(window(at(25, 0)));
        assert!(!window(at(24, 59)));
        assert!(!window(at(30, 0)));
    }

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
        let now = date.and_hms_opt(9, 25, 3).unwrap();
        store.record_auction(now, &quotes).unwrap();
        store.record_auction(now, &quotes).unwrap();
        store.publish_screen(date, &rows).unwrap();
        let result = store.auction_ranking(date).unwrap();
        assert_eq!(result.filtered, 2);
        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.rows[0].symbol, symbols[1]);
        assert_eq!(result.rows[0].strength_pct, 10.0);
        assert_eq!(result.rows[1].strength_pct, 2.0);
        assert_eq!(store.watchlist().unwrap(), symbols);

        let first = NaiveTime::from_hms_opt(9, 24, 3).unwrap();
        let last = NaiveTime::from_hms_opt(9, 24, 57).unwrap();
        let sample = |time, unmatched| Indication {
            symbol: symbols[0].clone(),
            time,
            price: 10.0,
            matched: Some(100),
            unmatched: Some(unmatched),
        };
        store
            .record_indications(date.and_time(last), &[sample(first, -80), sample(last, 50)])
            .unwrap();
        let mut watch = symbols.clone();
        watch.push("883900".to_owned());
        store.set_watchlist(&watch).unwrap();
        store.record_auction(now, &[]).unwrap();
        let board = store.watch_auction(now).unwrap();
        assert_eq!(board.rows.len(), 4);
        assert_eq!(board.rows[0].change_pct, 5.0);
        assert_eq!(board.rows[3].change_pct, -3.0);
        assert_eq!(board.rows[1].score, 6.04);
        assert_eq!(board.rows[1].imbalance.as_ref().unwrap().unmatched, 50);
        assert_eq!(board.missing, vec![symbols[4].clone()]);
        assert_eq!(board.indices, vec!["883900"]);
        assert!(!board.locked);
        let lock = date.and_time(cutoff());
        let mut later = quotes[0].clone();
        later.time = Some(lock.time());
        later.open = 11.0;
        store.record_auction(lock, &[later]).unwrap();
        let series = store.auction_series(date, &symbols[0]).unwrap();
        assert_eq!(series.points.len(), 3);
        assert_eq!(
            series.points[2].time,
            NaiveTime::from_hms_opt(9, 25, 0).unwrap()
        );
        assert_eq!(series.points[2].price, 10.1);
        assert_eq!(series.points[2].matched, Some(100));
        assert_eq!(series.confirmed_at, quotes[0].time);
        store.set_watchlist(&[]).unwrap();
        let locked = store.watch_auction(lock).unwrap();
        assert!(locked.locked);
        assert_eq!(locked.rows, board.rows);
        assert!(
            store
                .watch_auction(lock + chrono::Duration::days(1))
                .unwrap()
                .rows
                .is_empty()
        );
    }
}
