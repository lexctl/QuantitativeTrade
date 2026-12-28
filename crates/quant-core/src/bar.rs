use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

/// Prices are stored in thousandths of a yuan, the smallest tick of an ETF.
pub const PRICE_SCALE: f64 = 1000.0;

/// One unadjusted trading day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    pub date: NaiveDate,
    pub open: i64,
    pub high: i64,
    pub low: i64,
    pub close: i64,
    /// In shares, never in lots.
    pub volume: i64,
}

impl Bar {
    pub fn check(&self) -> Result<(), String> {
        let Bar {
            date,
            open,
            high,
            low,
            close,
            volume,
        } = *self;
        if low <= 0 {
            return Err(format!("{date}: price is not positive"));
        }
        if high < open.max(close) || low > open.min(close) {
            return Err(format!(
                "{date}: high and low do not enclose open and close"
            ));
        }
        if volume < 0 {
            return Err(format!("{date}: volume is negative"));
        }
        Ok(())
    }
}

/// Reads a decimal price exactly, without going through a float.
pub fn parse_price(text: &str) -> Result<i64, String> {
    let bad = || format!("bad price: {text:?}");
    let (whole, fraction) = text.trim().split_once('.').unwrap_or((text.trim(), ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !digits(whole) || !digits(fraction) {
        return Err(bad());
    }
    let (kept, rest) = fraction.split_at(fraction.len().min(3));
    if rest.bytes().any(|b| b != b'0') {
        return Err(bad());
    }
    let whole: i64 = whole.parse().map_err(|_| bad())?;
    let kept: i64 = format!("{kept:0<3}").parse().map_err(|_| bad())?;
    whole
        .checked_mul(1000)
        .and_then(|value| value.checked_add(kept))
        .ok_or_else(bad)
}
