use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{screener::ScreenRow, symbol::is_etf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Breadth {
    pub up: usize,
    pub flat: usize,
    pub down: usize,
    pub amount_yi: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WatchItem {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub change: f64,
    pub ma20_gap: Option<f64>,
    pub rsi14: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignalReview {
    pub symbol: String,
    pub strategy: String,
    pub version: i64,
    pub minutes: u8,
    pub time: String,
    pub side: String,
    pub price: f64,
    pub to_close_pct: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radar: Option<String>,
    pub date: NaiveDate,
    pub stocks: Breadth,
    pub etfs: Breadth,
    pub watch: Vec<WatchItem>,
    pub missing: Vec<String>,
    pub buys: usize,
    pub sells: usize,
    pub signals: Vec<SignalReview>,
}

impl Snapshot {
    pub fn new(
        date: NaiveDate,
        rows: &[ScreenRow],
        watchlist: &[String],
        mut signals: Vec<SignalReview>,
    ) -> Self {
        let mut stocks = Breadth::default();
        let mut etfs = Breadth::default();
        let mut traded = std::collections::HashMap::new();
        for row in rows.iter().filter(|row| row.amount > 0.0) {
            traded.insert(&row.symbol, row);
            let group = if is_etf(&row.symbol) {
                &mut etfs
            } else {
                &mut stocks
            };
            group.amount_yi += row.amount / 1e8;
            if row.change > 0.0 {
                group.up += 1;
            } else if row.change < 0.0 {
                group.down += 1;
            } else {
                group.flat += 1;
            }
        }
        let mut watch = Vec::new();
        let mut missing = Vec::new();
        for symbol in watchlist {
            if let Some(row) = traded.get(symbol) {
                watch.push(WatchItem {
                    symbol: symbol.clone(),
                    name: row.name.clone(),
                    price: row.price,
                    change: row.change,
                    ma20_gap: row.technicals.ma20_gap,
                    rsi14: row.technicals.rsi14,
                });
            } else {
                missing.push(symbol.clone());
            }
        }
        watch.sort_by(|left, right| right.change.total_cmp(&left.change));
        let buys = signals.iter().filter(|item| item.side == "buy").count();
        let sells = signals.len() - buys;
        signals.truncate(30);
        for item in &mut signals {
            item.to_close_pct = traded
                .get(&item.symbol)
                .filter(|_| item.price > 0.0)
                .map(|row| (row.price / item.price - 1.0) * 100.0);
        }
        Self {
            radar: None,
            date,
            stocks,
            etfs,
            watch,
            missing,
            buys,
            sells,
            signals,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Analysis {
    pub market: String,
    pub watchlist: String,
    pub signals: String,
    pub risks: String,
    pub next_session: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewInfo {
    pub id: i64,
    pub date: NaiveDate,
    pub model: String,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub info: ReviewInfo,
    pub snapshot: Snapshot,
    pub report: Option<Analysis>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReviewPage {
    pub snapshot: Option<Snapshot>,
    pub history: Vec<ReviewInfo>,
}
