//! Picks securities out of the whole market by their latest day.

use serde::{Deserialize, Serialize};

use crate::indicator;

pub mod auction_reversal;

const YEAR: usize = 250;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FundEffect {
    pub count: usize,
    pub rising_pct: f64,
    pub above_vwap_amount_pct: f64,
    pub weighted_gap_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuctionRow {
    pub symbol: String,
    pub name: String,
    pub change_pct: f64,
    pub amount: f64,
    pub strength_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuctionRanking {
    pub date: chrono::NaiveDate,
    pub baseline: Option<chrono::NaiveDate>,
    pub total: usize,
    pub filtered: usize,
    pub rows: Vec<AuctionRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitUpIndex {
    pub date: chrono::NaiveDate,
    pub time: chrono::NaiveTime,
    pub previous: f64,
    pub latest: f64,
    pub change_pct: f64,
    pub from_0930_pct: f64,
    pub from_high_pct: f64,
    #[serde(default)]
    pub sentiment: Option<Sentiment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sentiment {
    pub rules: SentimentRules,
    pub score: u8,
    pub level: String,
    pub change_5m_pct: Option<f64>,
    pub delta_5m: Option<i16>,
    #[serde(default)]
    pub last_reversal: Option<Reversal>,
    #[serde(default)]
    pub reversals: Vec<Reversal>,
    #[serde(default)]
    pub curve: Vec<(chrono::NaiveTime, u8)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reversal {
    pub confirmed_at: chrono::NaiveTime,
    pub from_score: u8,
    pub to_score: u8,
    pub change_5m_pct: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentimentRules {
    pub day: u8,
    pub since_open: u8,
    pub momentum: u8,
    pub drawdown: u8,
    pub thresholds: [u8; 4],
}

impl Default for SentimentRules {
    fn default() -> Self {
        Self {
            day: 5,
            since_open: 10,
            momentum: 20,
            drawdown: 5,
            thresholds: [30, 45, 65, 80],
        }
    }
}

impl SentimentRules {
    pub fn validate(&self) -> Result<(), String> {
        let weights = [self.day, self.since_open, self.momentum, self.drawdown];
        if weights.iter().any(|weight| *weight > 50) || weights == [0; 4] {
            return Err("每项系数应在 0 到 50 之间，且不能全部为 0".into());
        }
        if self.thresholds[0] == 0
            || self.thresholds[3] > 100
            || self.thresholds.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err("四个分档起点须在 1 到 100 之间且严格递增".into());
        }
        Ok(())
    }

    pub fn evaluate(
        self,
        day: f64,
        since_open: f64,
        drawdown: f64,
        change_5m_pct: Option<f64>,
    ) -> Sentiment {
        let score = 50.0
            + (day * f64::from(self.day)).clamp(-20.0, 20.0)
            + (since_open * f64::from(self.since_open)).clamp(-20.0, 20.0)
            + (change_5m_pct.unwrap_or_default() * f64::from(self.momentum)).clamp(-10.0, 10.0)
            + (drawdown * f64::from(self.drawdown)).clamp(-10.0, 0.0);
        let score = score.round().clamp(0.0, 100.0) as u8;
        let levels = ["冰点", "退潮", "分化", "强势", "高潮"];
        let level = levels[self
            .thresholds
            .partition_point(|threshold| score >= *threshold)];
        Sentiment {
            rules: self,
            score,
            level: level.to_owned(),
            change_5m_pct,
            delta_5m: None,
            last_reversal: None,
            reversals: Vec::new(),
            curve: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentimentProposal {
    pub rules: SentimentRules,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SentimentEdit {
    pub id: i64,
    pub current: SentimentRules,
    pub proposal: Option<SentimentProposal>,
    pub error: Option<String>,
}

/// What a security can be judged and sorted by. Changes and ratios of prices
/// are in percent, amounts in yuan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Reclaim,
    WeakReclaim,
    DeepReversal,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reclaim: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weak_reclaim: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep_reversal: Option<f64>,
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
            reclaim: None,
            weak_reclaim: None,
            deep_reversal: None,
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
    pub fn deep_reversal(&self, series: &crate::series::Series) -> Option<f64> {
        let main_board = self.symbol.starts_with("sh60") || self.symbol.starts_with("sz00");
        if !main_board || series.len() < 2 || self.change < 3.0 {
            return None;
        }
        let today = series.len() - 1;
        let yesterday = today - 1;
        let close = series.close[today];
        let low = series.low[today];
        if series.close[yesterday] >= series.open[yesterday]
            || series.open[today] > series.close[yesterday] * 0.93
            || series.volume[yesterday] <= 0.0
            || series.volume[today] < series.volume[yesterday] * 1.2
            || close < series.high[today] * 0.97
            || low <= 0.0
        {
            return None;
        }
        Some(((close / low - 1.0) * 1e10).round() / 1e8)
    }

    pub fn weak_reclaim(&self, series: &crate::series::Series) -> Option<f64> {
        if series.len() < 20 || self.change < 3.0 || crate::symbol::is_etf(&self.symbol) {
            return None;
        }
        let today = series.len() - 1;
        let close = series.close[today];
        let open = series.open[today];
        let low = series.low[today];
        let opening_pct = ((open / series.close[today - 1] - 1.0) * 10000.0).round() / 100.0;
        if opening_pct <= -3.0
            || opening_pct >= 5.0
            || low <= 0.0
            || close <= open
            || close <= series.open[today - 1]
            || (today - 2..today).any(|day| series.close[day] >= series.open[day])
        {
            return None;
        }
        let mean =
            |days: usize| series.close[series.len() - days..].iter().sum::<f64>() / days as f64;
        let fast = mean(5);
        let middle = mean(10);
        if close <= fast || fast <= middle || middle <= mean(20) {
            return None;
        }
        let hit_limit = (today - 10..today).any(|day| {
            (series.raw_close[day] * 100.0).round() as i64 == auction_reversal::limit_cents(&self.symbol, series, day)
        });
        hit_limit.then(|| (close - low) * 100.0 / low)
    }

    pub fn value(&self, metric: Metric) -> Option<f64> {
        let technicals = &self.technicals;
        match metric {
            Metric::Reclaim => technicals.reclaim,
            Metric::WeakReclaim => technicals.weak_reclaim,
            Metric::DeepReversal => technicals.deep_reversal,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenPlan {
    pub name: String,
    pub analysis: String,
    pub risk: String,
    pub screen: Screen,
    pub matches: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenDraft {
    pub id: i64,
    pub as_of: chrono::NaiveDate,
    pub request: String,
    pub model: String,
    pub status: String,
    pub plan: Option<ScreenPlan>,
    pub error: Option<String>,
    pub saved: bool,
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
    pub fn matches(&self, row: &ScreenRow) -> bool {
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
        let key = |row: &ScreenRow| match (row.value(self.sort), self.ascending) {
            (Some(value), true) => value,
            (Some(value), false) => -value,
            (None, _) => f64::INFINITY,
        };
        self.run_by(rows, |left, right| key(left).total_cmp(&key(right)))
    }

    pub fn run_by<'a>(
        &self,
        rows: &'a [ScreenRow],
        compare: impl Fn(&ScreenRow, &ScreenRow) -> std::cmp::Ordering,
    ) -> (usize, Vec<&'a ScreenRow>) {
        let mut found: Vec<_> = rows.iter().filter(|row| self.matches(row)).collect();
        found.sort_by(|left, right| {
            compare(left, right).then_with(|| left.symbol.cmp(&right.symbol))
        });
        let total = found.len();
        found.truncate(self.limit);
        (total, found)
    }
}
