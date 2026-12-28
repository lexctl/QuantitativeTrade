//! Indicators give `None` until they have enough history.

pub type Values = Vec<Option<f64>>;

fn rolling(values: &[f64], window: usize, f: impl Fn(&[f64]) -> f64) -> Values {
    (0..values.len())
        .map(|i| (window > 0 && i + 1 >= window).then(|| f(&values[i + 1 - window..=i])))
        .collect()
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// The population standard deviation, as charting software uses.
fn deviation(values: &[f64]) -> f64 {
    let mean = mean(values);
    (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64).sqrt()
}

pub fn ma(values: &[f64], window: usize) -> Values {
    rolling(values, window, mean)
}

pub fn highest(values: &[f64], window: usize) -> Values {
    rolling(values, window, |v| {
        v.iter().copied().fold(f64::MIN, f64::max)
    })
}

pub fn lowest(values: &[f64], window: usize) -> Values {
    rolling(values, window, |v| {
        v.iter().copied().fold(f64::MAX, f64::min)
    })
}

/// The population standard deviation over the window, as Bollinger does.
pub fn stddev(values: &[f64], window: usize) -> Values {
    rolling(values, window, deviation)
}

/// Seeded with the first value, as Chinese charting software does.
pub fn ema(values: &[f64], window: usize) -> Values {
    let weight = 2.0 / (window as f64 + 1.0);
    let mut current = None;
    values
        .iter()
        .enumerate()
        .map(|(i, value)| {
            let next = current.map_or(*value, |c: f64| c + weight * (value - c));
            current = Some(next);
            (i + 1 >= window).then_some(next)
        })
        .collect()
}

/// The change over `window` bars, as a fraction.
pub fn change(values: &[f64], window: usize) -> Values {
    (0..values.len())
        .map(|i| (window > 0 && i >= window).then(|| values[i] / values[i - window] - 1.0))
        .collect()
}

/// The standard deviation of daily returns over `window` bars.
pub fn volatility(values: &[f64], window: usize) -> Values {
    let returns: Vec<f64> = values.windows(2).map(|v| v[1] / v[0] - 1.0).collect();
    let mut result = vec![None; values.len().min(1)];
    result.extend(rolling(&returns, window, deviation));
    result
}

/// Wilder's smoothing over changes, from 0 to 100.
pub fn rsi(values: &[f64], window: usize) -> Values {
    let mut result = vec![None; values.len()];
    if window == 0 {
        return result;
    }
    let (mut gain, mut loss) = (0.0, 0.0);
    let n = window as f64;
    for i in 1..values.len() {
        let delta = values[i] - values[i - 1];
        let (up, down) = (delta.max(0.0), (-delta).max(0.0));
        if i <= window {
            gain += up / n;
            loss += down / n;
        } else {
            gain = (gain * (n - 1.0) + up) / n;
            loss = (loss * (n - 1.0) + down) / n;
        }
        if i >= window {
            let total = gain + loss;
            result[i] = Some(if total == 0.0 {
                50.0
            } else {
                100.0 * gain / total
            });
        }
    }
    result
}

/// Wilder's average true range.
pub fn atr(high: &[f64], low: &[f64], close: &[f64], window: usize) -> Values {
    let mut result = vec![None; close.len()];
    let mut average = 0.0;
    let n = window as f64;
    for i in 1..close.len() {
        let before = close[i - 1];
        let range = high[i].max(before) - low[i].min(before);
        if i <= window {
            average += range / n;
        } else {
            average = (average * (n - 1.0) + range) / n;
        }
        if window > 0 && i >= window {
            result[i] = Some(average);
        }
    }
    result
}

/// The DIF and DEA lines of MACD(12, 26, 9).
pub fn macd(values: &[f64]) -> (Values, Values) {
    let (fast, slow) = (ema(values, 12), ema(values, 26));
    let dif: Values = fast
        .iter()
        .zip(&slow)
        .map(|(fast, slow)| Some((*fast)? - (*slow)?))
        .collect();
    let known: Vec<f64> = dif.iter().flatten().copied().collect();
    let mut dea = vec![None; values.len() - known.len()];
    dea.extend(ema(&known, 9));
    (dif, dea)
}

/// The upper and lower Bollinger bands, two deviations from the average.
pub fn bollinger(values: &[f64], window: usize) -> (Values, Values) {
    (
        rolling(values, window, |v| mean(v) + 2.0 * deviation(v)),
        rolling(values, window, |v| mean(v) - 2.0 * deviation(v)),
    )
}
