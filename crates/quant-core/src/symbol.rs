use chrono::NaiveDate;

/// ETFs pay no stamp duty.
pub fn is_etf(symbol: &str) -> bool {
    symbol.starts_with("sh5") || symbol.starts_with("sz15")
}

/// The STAR market, whose volume Tencent reports in shares and not in lots.
pub fn is_star(symbol: &str) -> bool {
    symbol.starts_with("sh68")
}

/// The smallest order and the step above it, in shares.
pub fn order_size(symbol: &str) -> (i64, i64) {
    if is_star(symbol) {
        (200, 1)
    } else {
        (100, 100)
    }
}

/// Stamp duty on a sale; halved on 2023-08-28.
pub fn stamp_duty(symbol: &str, date: NaiveDate) -> f64 {
    if is_etf(symbol) {
        0.0
    } else if date >= NaiveDate::from_ymd_opt(2023, 8, 28).expect("valid date") {
        0.0005
    } else {
        0.001
    }
}
