use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stock {
    #[serde(default)]
    pub quote_time: Option<NaiveTime>,
    #[serde(default)]
    pub limit_state: crate::scan::LimitState,
    pub symbol: String,
    pub name: String,
    pub change: f64,
    pub price: f64,
    pub first: NaiveTime,
    pub last: Option<NaiveTime>,
    pub opens: u32,
    pub height: u32,
    pub fund: f64,
    pub floating: f64,
    pub industry: String,
    pub topics: Vec<String>,
    pub reversal: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Sample>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub time: NaiveTime,
    pub change: f64,
    pub sealed: bool,
    pub opens: u32,
}

impl Stock {
    pub fn sealed(&self) -> bool {
        match self.limit_state {
            crate::scan::LimitState::Sealed => true,
            crate::scan::LimitState::Broken | crate::scan::LimitState::Down => false,
            _ => self.last.is_some(),
        }
    }

    pub fn board(&self) -> &'static str {
        if self.symbol.starts_with("bj") {
            "北交所"
        } else if self.symbol.starts_with("sz30") {
            "创业板"
        } else if self.symbol.starts_with("sh68") {
            "科创板"
        } else {
            "主板"
        }
    }

    pub fn quality(&self) -> Option<u32> {
        if !self.sealed() {
            return None;
        }
        self.last?;
        if self.floating <= 0.0 {
            return None;
        }
        let reserve = (self.fund / self.floating * 4000.0).clamp(0.0, 40.0);
        let stable = 30u32.saturating_sub(self.opens.saturating_mul(10));
        let early = if self.first < NaiveTime::from_hms_opt(10, 0, 0)? {
            30
        } else if self.first < NaiveTime::from_hms_opt(11, 30, 0)? {
            20
        } else {
            10
        };
        Some(reserve.round() as u32 + stable + early)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub date: NaiveDate,
    pub time: NaiveTime,
    pub stocks: Vec<Stock>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub frame: Option<Frame>,
    pub dates: Vec<NaiveDate>,
    pub times: Vec<NaiveTime>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub sealed: usize,
    pub open: usize,
    pub multiple: usize,
    pub height: u32,
}

impl Stats {
    fn add(&mut self, stock: &Stock) {
        if stock.sealed() {
            self.sealed += 1;
            self.multiple += usize::from(stock.height > 1);
            self.height = self.height.max(stock.height);
        } else {
            self.open += 1;
        }
    }
    pub fn count(stocks: &[Stock]) -> Self {
        let mut stats = Self::default();
        for stock in stocks {
            stats.add(stock);
        }
        stats
    }
    pub fn rate(&self) -> String {
        let total = self.sealed + self.open;
        if total == 0 {
            return "—".into();
        }
        format!("{:.1}%", 100.0 * self.sealed as f64 / total as f64)
    }
}

pub fn ranking(stocks: &[Stock]) -> Vec<(String, Stats)> {
    let mut groups = BTreeMap::<String, Stats>::new();
    for stock in stocks {
        for topic in &stock.topics {
            groups.entry(topic.clone()).or_default().add(stock);
        }
    }
    let mut result = groups.into_iter().collect::<Vec<_>>();
    result.sort_by_key(|(_, stats)| std::cmp::Reverse((stats.sealed, stats.height, stats.open)));
    result
}
