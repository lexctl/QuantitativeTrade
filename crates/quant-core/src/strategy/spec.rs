use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StrategySpec {
    pub version: u32,
    pub name: String,
    pub symbol: String,
    #[serde(default)]
    pub params: Vec<Param>,
    pub entry: Condition,
    pub exit: Condition,
    #[serde(default)]
    pub position: Position,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub name: String,
    pub default: f64,
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Position {
    /// The most of the account one position may use, from 0 to 1.
    pub max: f64,
    /// Sells once the close is this fraction below the purchase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_loss: Option<f64>,
    /// Sells once the close is this fraction above the purchase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take_profit: Option<f64>,
}

impl Default for Position {
    fn default() -> Self {
        Self {
            max: 1.0,
            stop_loss: None,
            take_profit: None,
        }
    }
}

fn one() -> f64 {
    1.0
}

fn is_one(times: &f64) -> bool {
    *times == 1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Condition {
    All {
        of: Vec<Condition>,
    },
    Any {
        of: Vec<Condition>,
    },
    Not {
        of: Box<Condition>,
    },
    Compare {
        left: Operand,
        op: Operator,
        right: Operand,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operator {
    Gt,
    Ge,
    Lt,
    Le,
    Eq,
    CrossAbove,
    CrossBelow,
}

/// Prices and volumes are those of the day being judged, with history
/// adjusted to it, so a number means real yuan or shares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operand {
    Field {
        field: Field,
        /// How many trading days ago.
        #[serde(default)]
        offset: u32,
        /// Multiplies the value.
        #[serde(default = "one", skip_serializing_if = "is_one")]
        times: f64,
    },
    Indicator {
        indicator: IndicatorName,
        #[serde(default)]
        of: Field,
        /// Missing only for MACD, which is always (12, 26, 9).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<Window>,
        #[serde(default)]
        offset: u32,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        times: f64,
    },
    Number {
        value: f64,
    },
    Param {
        name: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    #[default]
    Close,
    Open,
    High,
    Low,
    Volume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorName {
    Ma,
    Ema,
    Rsi,
    Highest,
    Lowest,
    Std,
    Ret,
    Atr,
    MacdDif,
    MacdDea,
    BollUpper,
    BollLower,
}

impl IndicatorName {
    pub fn has_window(self) -> bool {
        !matches!(self, Self::MacdDif | Self::MacdDea)
    }
}

/// A number of trading days, or the parameter that holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Window {
    Bars(u32),
    Param { param: String },
}
