use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitState {
    #[default]
    Unknown,
    Trading,
    Sealed,
    Down,
    Broken,
}

impl LimitState {
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Sealed => Some("封板"),
            Self::Down => Some("跌停"),
            Self::Broken => Some("炸板"),
            _ => None,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub date: Option<NaiveDate>,
    pub completed: Option<NaiveDateTime>,
    pub elapsed_ms: u64,
    pub expected: usize,
    pub received: usize,
    pub trading: usize,
    pub beijing: usize,
    pub failed_batches: usize,
    pub max_lag: Option<i64>,
    pub accelerated: usize,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stock {
    #[serde(default)]
    pub limit_state: LimitState,
    pub symbol: String,
    pub name: String,
    pub industry: String,
    pub time: NaiveTime,
    pub price: f64,
    pub change: f64,
    pub amount: f64,
    pub gap: Option<f64>,
    pub speed: Option<f64>,
    pub amount_1m: Option<f64>,
    pub volume_ratio: Option<f64>,
    pub imbalance: Option<f64>,
    pub plans: Vec<String>,
}
impl Stock {
    pub fn approaching(&self) -> bool {
        self.gap.is_some_and(|gap| gap > 0.0 && gap <= 3.0)
    }
    pub fn surge(&self) -> bool {
        self.speed.is_some_and(|value| value.abs() >= 2.0)
    }
    pub fn volume_spike(&self) -> bool {
        self.volume_ratio.is_some_and(|value| value >= 3.0)
            && self.amount_1m.is_some_and(|value| value >= 5_000_000.0)
    }
    pub fn unusual(&self) -> bool {
        self.surge() || self.volume_spike() || self.gap.is_some_and(|gap| gap > 0.0 && gap <= 1.0)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Industry {
    pub name: String,
    pub members: usize,
    pub rising: usize,
    pub strong: usize,
    pub average: f64,
    pub amount: f64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub status: Status,
    pub matches: usize,
    pub rows: Vec<Stock>,
    pub industries: Vec<Industry>,
    pub missing: Vec<String>,
    pub plans: Vec<String>,
    pub plan_date: Option<NaiveDate>,
}
