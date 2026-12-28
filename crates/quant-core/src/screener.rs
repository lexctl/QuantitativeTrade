//! Picks securities out of the whole market by their latest day.

use serde::{Deserialize, Serialize};

use crate::indicator;

const YEAR: usize = 250;

/// What a security can be judged and sorted by. Changes and ratios of prices
/// are in percent, amounts in yuan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Change,
    Amount,
    Turnover,
    Pe,
    Pb,
    MarketCap,
    /// The close above (or below) its 20-day average.
    Ma20Gap,
    Ma60Gap,
    Return20,
    Return60,
    Rsi14,
    /// The deviation of 20 daily returns.
    Volatility20,
    /// The close below the highest close of a year; never above 0.
    Drawdown,
}

/// What the price history says; `None` where it is too short.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Technicals {
    pub ma20_gap: Option<f64>,
    pub ma60_gap: Option<f64>,
    pub return20: Option<f64>,
    pub return60: Option<f64>,
    pub rsi14: Option<f64>,
    pub volatility20: Option<f64>,
    pub drawdown: Option<f64>,
}

impl Technicals {
    /// From adjusted closes, oldest first.
    pub fn new(closes: &[f64]) -> Self {
        let Some(&close) = closes.last() else {
            return Self::default();
        };
        let recent = |days: usize| &closes[closes.len().saturating_sub(days)..];
        let last = |values: indicator::Values| values.last().copied().flatten();
        let gap =
            |days| last(indicator::ma(recent(days), days)).map(|ma| (close / ma - 1.0) * 100.0);
        let change = |days| last(indicator::change(recent(days + 1), days)).map(|v| v * 100.0);
        let high = recent(YEAR).iter().copied().fold(close, f64::max);
        Self {
            ma20_gap: gap(20),
            ma60_gap: gap(60),
            return20: change(20),
            return60: change(60),
            rsi14: last(indicator::rsi(closes, 14)),
            volatility20: last(indicator::volatility(recent(21), 20)).map(|v| v * 100.0),
            drawdown: Some((close / high - 1.0) * 100.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenRow {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub change: f64,
    pub amount: f64,
    pub turnover: Option<f64>,
    pub pe: Option<f64>,
    pub pb: Option<f64>,
    pub market_cap: Option<f64>,
    #[serde(flatten)]
    pub technicals: Technicals,
    /// Trading days of history, as far back as it is kept.
    pub days: usize,
}

impl ScreenRow {
    pub fn value(&self, metric: Metric) -> Option<f64> {
        let technicals = &self.technicals;
        match metric {
            Metric::Change => Some(self.change),
            Metric::Amount => Some(self.amount),
            Metric::Turnover => self.turnover,
            Metric::Pe => self.pe,
            Metric::Pb => self.pb,
            Metric::MarketCap => self.market_cap,
            Metric::Ma20Gap => technicals.ma20_gap,
            Metric::Ma60Gap => technicals.ma60_gap,
            Metric::Return20 => technicals.return20,
            Metric::Return60 => technicals.return60,
            Metric::Rsi14 => technicals.rsi14,
            Metric::Volatility20 => technicals.volatility20,
            Metric::Drawdown => technicals.drawdown,
        }
    }

    /// Special treatment or about to be delisted, which only the name tells.
    fn is_risky(&self) -> bool {
        self.name.contains("ST") || self.name.contains('退')
    }
}

/// Both ends are included; a security without the value never matches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub metric: Metric,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    All,
    Stock,
    Etf,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Screen {
    pub kind: Kind,
    /// All of them must hold.
    pub ranges: Vec<Range>,
    pub sort: Metric,
    pub ascending: bool,
    pub limit: usize,
    pub include_risky: bool,
    /// Securities that did not trade on the day.
    pub include_halted: bool,
    /// Leaves out new listings.
    pub min_days: usize,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            kind: Kind::All,
            ranges: Vec::new(),
            sort: Metric::Amount,
            ascending: false,
            limit: 100,
            include_risky: false,
            include_halted: false,
            min_days: 60,
        }
    }
}

impl Screen {
    fn matches(&self, row: &ScreenRow) -> bool {
        let etf = crate::symbol::is_etf(&row.symbol);
        let kind = match self.kind {
            Kind::All => true,
            Kind::Stock => !etf,
            Kind::Etf => etf,
        };
        kind && (self.include_risky || !row.is_risky())
            && (self.include_halted || row.amount > 0.0)
            && row.days >= self.min_days
            && self.ranges.iter().all(|range| {
                row.value(range.metric).is_some_and(|value| {
                    range.min.is_none_or(|min| value >= min)
                        && range.max.is_none_or(|max| value <= max)
                })
            })
    }

    /// How many match, and the first of them. Rows without the value sorted
    /// by come last either way; equal ones are in the order of their symbols.
    pub fn run<'a>(&self, rows: &'a [ScreenRow]) -> (usize, Vec<&'a ScreenRow>) {
        let mut found: Vec<&ScreenRow> = rows.iter().filter(|row| self.matches(row)).collect();
        let key = |row: &ScreenRow| match (row.value(self.sort), self.ascending) {
            (Some(value), true) => value,
            (Some(value), false) => -value,
            (None, _) => f64::INFINITY,
        };
        found.sort_by(|a, b| {
            key(a)
                .total_cmp(&key(b))
                .then_with(|| a.symbol.cmp(&b.symbol))
        });
        let total = found.len();
        found.truncate(self.limit);
        (total, found)
    }
}
