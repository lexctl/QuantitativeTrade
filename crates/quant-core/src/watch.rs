use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuctionSeries {
    pub date: NaiveDate,
    pub points: Vec<AuctionPoint>,
    pub confirmed_at: Option<NaiveTime>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuctionPoint {
    pub time: NaiveTime,
    pub price: f64,
    pub matched: Option<i64>,
    pub unmatched: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuctionBoard {
    pub date: NaiveDate,
    pub updated: Option<NaiveTime>,
    pub locked: bool,
    pub rows: Vec<AuctionStock>,
    pub missing: Vec<String>,
    pub indices: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuctionStock {
    pub symbol: String,
    pub name: String,
    pub time: NaiveTime,
    pub open: f64,
    pub change_pct: f64,
    pub amount: f64,
    pub lift_pct: Option<f64>,
    pub imbalance: Option<AuctionImbalance>,
    pub baseline: Option<NaiveDate>,
    pub amount_pct: Option<f64>,
    pub score: f64,
    pub ai_score: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuctionImbalance {
    pub time: NaiveTime,
    pub matched: i64,
    pub unmatched: i64,
}

impl AuctionImbalance {
    pub fn ratio(&self) -> f64 {
        self.unmatched as f64 / self.matched as f64
    }
}

impl AuctionStock {
    pub fn strength(&self) -> f64 {
        let pressure = self.imbalance.as_ref().map_or(0.0, |value| value.ratio().clamp(-1.0, 1.0));
        let direction = self.change_pct + self.lift_pct.unwrap_or_default() + pressure;
        let activity = 1.0 + self.amount_pct.unwrap_or_default().sqrt();
        (direction * activity * 100.0).round() / 100.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WatchAnalysis {
    pub id: u64,
    pub symbols: Vec<String>,
    pub model: String,
    pub missing: Vec<String>,
    pub report: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: i64,
    pub date: NaiveDate,
    pub time: NaiveTime,
    pub symbol: String,
    pub name: String,
    pub reason: String,
    pub price: Option<f64>,
    pub close: Option<f64>,
    pub unread: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pulse {
    pub date: NaiveDate,
    pub index: Option<crate::screener::LimitUpIndex>,
    pub events: Vec<Event>,
    #[serde(default)]
    pub breadth: Breadth,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Breadth {
    pub previous: Option<NaiveDate>,
    pub turnover: Vec<Turnover>,
    pub popular: Option<PopularFeedback>,
    pub boards: Vec<BoardPoint>,
    pub promotion: Option<[Promotion; 4]>,
}

impl Breadth {
    pub fn is_empty(&self) -> bool {
        self.turnover.is_empty() && self.popular.is_none() && self.boards.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turnover {
    pub time: NaiveTime,
    pub amount: f64,
    pub prior: Option<f64>,
}

impl Turnover {
    pub fn change(&self) -> Option<f64> {
        self.prior
            .filter(|amount| *amount > 0.0)
            .map(|amount| (self.amount / amount - 1.0) * 100.0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PopularFeedback {
    pub date: NaiveDate,
    pub ranked_at: NaiveTime,
    pub time: NaiveTime,
    pub total: usize,
    pub quoted: usize,
    pub positive: usize,
    pub sealed: usize,
    pub mean: Option<f64>,
    pub opening: Option<f64>,
    pub opened: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardPoint {
    pub time: NaiveTime,
    pub sealed: usize,
    pub broken: usize,
    pub resealed: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Promotion {
    pub eligible: usize,
    pub advanced: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub symbols: Vec<String>,
    pub groups: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    Add {
        symbols: Vec<String>,
        group: Option<String>,
    },
    Create {
        name: String,
    },
    Rename {
        name: String,
        next: String,
    },
    Delete {
        name: String,
    },
    Remove {
        name: String,
        symbols: Vec<String>,
    },
    Unwatch {
        symbols: Vec<String>,
    },
}

pub fn is_ths_index(code: &str) -> bool {
    code.len() == 6 && code.starts_with("88") && code.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn is_watch_symbol(symbol: &str) -> bool {
    crate::strategy::is_symbol(symbol) || is_ths_index(symbol)
}

impl Book {
    pub fn edit(&mut self, edit: Edit, max: usize) -> Result<(), String> {
        if let Edit::Add { symbols, .. } | Edit::Unwatch { symbols } = &edit
            && (symbols.is_empty()
                || symbols.len() > max
                || !symbols
                    .iter()
                    .all(|symbol| is_watch_symbol(symbol)))
        {
            return Err("请选择有效的股票、ETF 或同花顺指数".into());
        }
        let new_name = |name: String| {
            let name = name.trim().to_owned();
            if name.is_empty()
                || name.chars().count() > 20
                || name.chars().any(char::is_control)
                || name == "全部自选"
            {
                Err("请填写 1 到 20 个字的分组名".to_owned())
            } else if self.groups.contains_key(&name) {
                Err("分组已存在".to_owned())
            } else {
                Ok(name)
            }
        };
        let missing = || "分组已变更，请刷新".to_owned();
        match edit {
            Edit::Create { name } => {
                let key = new_name(name)?;
                self.groups.insert(key, Vec::new());
            }
            Edit::Rename { name, next } => {
                let key = new_name(next)?;
                let members = self.groups.remove(&name).ok_or_else(missing)?;
                self.groups.insert(key, members);
            }
            Edit::Delete { name } => {
                self.groups.remove(&name).ok_or_else(missing)?;
            }
            Edit::Remove { name, symbols } => self
                .groups
                .get_mut(&name)
                .ok_or_else(missing)?
                .retain(|member| !symbols.contains(member)),
            Edit::Unwatch { symbols } => {
                self.symbols.retain(|symbol| !symbols.contains(symbol));
                for members in self.groups.values_mut() {
                    members.retain(|symbol| !symbols.contains(symbol));
                }
            }
            Edit::Add { symbols, group } => {
                let mut ordered = self.symbols.clone();
                for symbol in &symbols {
                    if !ordered.contains(symbol) {
                        ordered.push(symbol.clone());
                    }
                }
                if ordered.len() > max {
                    return Err(format!("自选最多 {max} 只，请减少勾选数量"));
                }
                if let Some(name) = group {
                    let members = self.groups.get_mut(&name).ok_or_else(missing)?;
                    for symbol in symbols {
                        if !members.contains(&symbol) {
                            members.push(symbol);
                        }
                    }
                }
                self.symbols = ordered;
            }
        }
        Ok(())
    }
}
