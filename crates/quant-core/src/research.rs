use crate::{backtest::Metrics, screener::Kind};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Factor {
    Change,
    Imbalance,
    Amount,
    Amplitude,
}

impl Factor {
    pub const ALL: [Self; 4] = [Self::Change, Self::Imbalance, Self::Amount, Self::Amplitude];

    pub fn label(self) -> &'static str {
        match self {
            Self::Change => "涨跌幅",
            Self::Imbalance => "盘口失衡",
            Self::Amount => "成交额",
            Self::Amplitude => "采样振幅",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub days: usize,
    pub end: Option<NaiveDate>,
    pub kind: Kind,
    pub factor: Factor,
    pub limit: usize,
    pub template: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Batch {
    pub id: String,
    pub request: Request,
    pub first: NaiveDate,
    pub last: NaiveDate,
    pub days: usize,
    pub pending_days: usize,
    pub eligible: usize,
    pub samples: u64,
    pub rank_ic: Option<f64>,
    pub ic_days: usize,
    pub rows: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub symbol: String,
    pub name: String,
    pub days: usize,
    pub score: f64,
    pub last_time: String,
    pub price: f64,
    pub change_pct: Option<f64>,
    pub imbalance: Option<f64>,
    pub amount: f64,
    pub amplitude_pct: Option<f64>,
    pub samples: u64,
    pub gaps: u64,
    pub metrics: Option<Metrics>,
    pub error: Option<String>,
}
