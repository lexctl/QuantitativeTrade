use super::ScreenRow;
use crate::{
    series::Series,
    symbol::{is_etf, is_star},
};
use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};

pub const LOOKBACK: usize = 5;
pub const MIN_CAP: f64 = 30_000_000_000.0;
pub const MIN_LIFT: f64 = 0.5;
pub const MIN_STRENGTH: f64 = 1.0;

pub(super) fn limit_cents(symbol: &str, series: &Series, day: usize) -> i64 {
    let scale = if is_star(symbol) || symbol.starts_with("sz30") {
        120
    } else {
        110
    };
    let reference = (series.close[day - 1] / series.factors[day] * 100.0).round() as i64;
    (reference * scale + 50) / 100
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub symbol: String,
    pub name: String,
    pub cap: f64,
    pub amount: f64,
    pub last_limit: NaiveDate,
    pub broken_limit: f64,
    pub close: f64,
}

impl Candidate {
    pub fn eligible(row: &ScreenRow) -> bool {
        !is_etf(&row.symbol)
            && !row.is_risky()
            && row.amount > 0.0
            && row.market_cap.is_some_and(|cap| cap > MIN_CAP)
    }

    pub fn check(row: &ScreenRow, series: &Series, date: NaiveDate) -> Option<Self> {
        if !Self::eligible(row) || series.len() < LOOKBACK + 2 || series.dates.last() != Some(&date)
        {
            return None;
        }
        let day = series.len() - 1;
        let ceiling = limit_cents(&row.symbol, series, day);
        let high = (series.high[day] / series.factors[day] * 100.0).round() as i64;
        let close = (series.raw_close[day] * 100.0).round() as i64;
        if high != ceiling || close >= ceiling || series.volume[day] <= 0.0 {
            return None;
        }
        let prior = (day - LOOKBACK..day).rev().find(|&index| {
            series.volume[index] > 0.0
                && (series.raw_close[index] * 100.0).round() as i64
                    == limit_cents(&row.symbol, series, index)
        })?;
        Some(Self {
            symbol: row.symbol.clone(),
            name: row.name.clone(),
            cap: row.market_cap?,
            amount: row.amount,
            last_limit: series.dates[prior],
            broken_limit: ceiling as f64 / 100.0,
            close: series.raw_close[day],
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pool {
    pub baseline: NaiveDate,
    pub rows: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub time: NaiveTime,
    pub price: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    pub candidate: Candidate,
    pub first: Option<Observation>,
    pub indicative: Option<Observation>,
    pub opening: Option<Observation>,
    pub auction_amount: Option<f64>,
    pub latest: Option<Observation>,
}

impl Monitor {
    pub fn lift(&self) -> Option<f64> {
        let start = self.first.as_ref()?.price;
        let end = self.opening.as_ref().or(self.indicative.as_ref())?.price;
        Some(((end / start - 1.0) * 10000.0).round() / 100.0)
    }

    pub fn strength(&self) -> Option<f64> {
        Some(self.auction_amount? / self.candidate.amount * 100.0)
    }

    pub fn strong(&self) -> Option<bool> {
        self.opening.as_ref()?;
        let lift = self.lift()?;
        let strength = self.strength()?;
        Some(lift >= MIN_LIFT && strength >= MIN_STRENGTH)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub date: NaiveDate,
    pub baseline: NaiveDate,
    pub rows: Vec<Monitor>,
}

impl Session {
    pub fn new(date: NaiveDate, pool: Pool) -> Self {
        Self {
            date,
            baseline: pool.baseline,
            rows: pool
                .rows
                .into_iter()
                .map(|candidate| Monitor {
                    candidate,
                    first: None,
                    indicative: None,
                    opening: None,
                    auction_amount: None,
                    latest: None,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub pool: Option<Pool>,
    pub today: Option<Session>,
}
