use chrono::NaiveDate;

use crate::{
    adjust::{Adjustment, cumulative},
    bar::{Bar, PRICE_SCALE},
};

/// Bars in the adjusted space: prices carry the cumulative factor, volume is
/// divided by it. Backtests run here, so dividends compound and splits keep
/// the share count meaningful.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub dates: Vec<NaiveDate>,
    pub open: Vec<f64>,
    pub high: Vec<f64>,
    pub low: Vec<f64>,
    pub close: Vec<f64>,
    pub volume: Vec<f64>,
    /// Unadjusted prices and factors, for limit checks and lot sizes.
    pub raw_open: Vec<f64>,
    pub raw_close: Vec<f64>,
    pub factors: Vec<f64>,
}

impl Series {
    pub fn new(bars: &[Bar], adjustments: &[Adjustment]) -> Self {
        let factors = cumulative(bars.len(), adjustments);
        let scale = |value: i64| value as f64 / PRICE_SCALE;
        Series {
            dates: bars.iter().map(|bar| bar.date).collect(),
            open: bars
                .iter()
                .zip(&factors)
                .map(|(bar, factor)| scale(bar.open) * factor)
                .collect(),
            high: bars
                .iter()
                .zip(&factors)
                .map(|(bar, factor)| scale(bar.high) * factor)
                .collect(),
            low: bars
                .iter()
                .zip(&factors)
                .map(|(bar, factor)| scale(bar.low) * factor)
                .collect(),
            close: bars
                .iter()
                .zip(&factors)
                .map(|(bar, factor)| scale(bar.close) * factor)
                .collect(),
            volume: bars
                .iter()
                .zip(&factors)
                .map(|(bar, factor)| bar.volume as f64 / factor)
                .collect(),
            raw_open: bars.iter().map(|bar| scale(bar.open)).collect(),
            raw_close: bars.iter().map(|bar| scale(bar.close)).collect(),
            factors,
        }
    }

    pub fn len(&self) -> usize {
        self.dates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.dates.is_empty()
    }

    pub fn closes(&self) -> &[f64] {
        &self.close
    }
}
