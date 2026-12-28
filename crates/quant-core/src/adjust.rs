use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::bar::{Bar, PRICE_SCALE};

/// A row of Sina's backward adjustment file, as published.
///
/// For stocks the adjusted price is `raw * f`. For ETFs it is `raw * s + u`,
/// which distorts returns, so [`adjustments`] turns both into ratios.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Factor {
    pub ex_date: NaiveDate,
    pub f: f64,
    pub s: f64,
    pub u: f64,
}

/// On the first bar at or after an ex-date, one old share is worth `ratio`
/// new ones, its dividend reinvested.
#[derive(Debug, Clone, PartialEq)]
pub struct Adjustment {
    pub index: usize,
    pub ratio: f64,
}

/// Both `bars` and `factors` are in date order.
pub fn adjustments(bars: &[Bar], factors: &[Factor]) -> Result<Vec<Adjustment>, String> {
    let mut found: Vec<Adjustment> = Vec::new();
    for pair in factors.windows(2) {
        let (old, new) = (&pair[0], &pair[1]);
        let index = bars.partition_point(|bar| bar.date < new.ex_date);
        if index == 0 || index == bars.len() {
            continue;
        }
        let earlier = match found.last() {
            Some(last) if last.index == index => last.ratio,
            _ => 1.0,
        };
        let close = bars[index - 1].close as f64 / PRICE_SCALE / earlier;
        let reference = (close * old.s + old.u - new.u) / new.s;
        let ratio = new.f / old.f * close / reference;
        if !ratio.is_finite() || ratio <= 0.0 {
            return Err(format!("bad adjustment factor on {}", new.ex_date));
        }
        match found.last_mut() {
            Some(last) if last.index == index => last.ratio *= ratio,
            _ => found.push(Adjustment { index, ratio }),
        }
    }
    Ok(found)
}

/// The cumulative factor of each bar: 1 on the first, and changed only by
/// ex-dates that bar has already seen.
pub fn cumulative(len: usize, adjustments: &[Adjustment]) -> Vec<f64> {
    let mut factors = vec![1.0; len];
    let mut current = 1.0;
    let mut next = adjustments.iter().peekable();
    for (index, factor) in factors.iter_mut().enumerate() {
        while let Some(adjustment) = next.next_if(|a| a.index == index) {
            current *= adjustment.ratio;
        }
        *factor = current;
    }
    factors
}
