use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{
    adjust::Adjustment,
    bar::Bar,
    series::Series,
    strategy::{Evaluator, StrategySpec},
    symbol::{order_size, stamp_duty},
};

/// A day with a single price this far from the last close is taken as locked
/// at its limit. It covers the 5% limit of ST shares as well as 10% and 20%.
const LOCKED_MOVE: f64 = 0.045;
const DAYS_PER_YEAR: f64 = 252.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BacktestConfig {
    pub initial_cash: f64,
    pub commission: f64,
    pub min_commission: f64,
    pub slippage: f64,
    /// Earlier bars only warm up the indicators.
    pub start: Option<NaiveDate>,
}

impl Default for BacktestConfig {
    fn default() -> Self {
        Self {
            initial_cash: 100_000.0,
            commission: 0.00025,
            min_commission: 5.0,
            slippage: 0.001,
            start: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Buy,
    Sell,
}

/// Prices are the real ones of the day, with slippage. The profit includes
/// dividends, taken as reinvested without tax.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trade {
    pub entry_date: NaiveDate,
    pub entry_price: f64,
    pub exit_date: NaiveDate,
    pub exit_price: f64,
    pub shares: i64,
    pub fees: f64,
    pub profit: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skipped {
    pub date: NaiveDate,
    pub side: Side,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub initial_cash: f64,
    pub final_equity: f64,
    pub total_return: f64,
    /// Buying on the first day and holding, dividends reinvested, no costs.
    pub benchmark_return: f64,
    pub annualized_return: f64,
    pub max_drawdown: f64,
    /// 252 days a year and a risk-free rate of zero.
    pub sharpe: f64,
    pub trades: usize,
    pub wins: usize,
    pub fees: f64,
    pub holding: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EquityPoint {
    pub date: NaiveDate,
    pub equity: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BacktestResult {
    pub metrics: Metrics,
    pub trades: Vec<Trade>,
    pub skipped: Vec<Skipped>,
    pub equity: Vec<EquityPoint>,
}

struct Holding {
    shares: i64,
    entry: usize,
    price: f64,
    cost: f64,
    fee: f64,
}

/// Decides on a day's close and trades at the next open.
pub fn run(
    spec: &StrategySpec,
    bars: &[Bar],
    adjustments: &[Adjustment],
    config: &BacktestConfig,
) -> Result<BacktestResult, String> {
    let rates = [config.commission, config.min_commission, config.slippage];
    if !(config.initial_cash.is_finite() && config.initial_cash > 0.0)
        || rates.iter().any(|rate| !rate.is_finite() || *rate < 0.0)
        || config.slippage >= 0.1
    {
        return Err("回测的资金或费用设置无效".to_owned());
    }
    let first = config
        .start
        .map_or(0, |start| bars.partition_point(|bar| bar.date < start));
    if bars.len() < first + 2 {
        return Err("所选区间至少需要两个交易日".to_owned());
    }

    let series = Series::new(bars, adjustments);
    let evaluator = Evaluator::new(spec, &series)?;
    let mut cash = config.initial_cash;
    let mut holding: Option<Holding> = None;
    let mut pending: Option<Side> = None;
    let mut trades = Vec::new();
    let mut skipped = Vec::new();
    let mut equity = Vec::with_capacity(bars.len() - first);
    let mut fees = 0.0;

    for i in first..bars.len() {
        let date = bars[i].date;
        if let Some(side) = pending.take() {
            if let Some(reason) = blocked(side, bars, &series, i) {
                skipped.push(Skipped {
                    date,
                    side,
                    reason: reason.to_owned(),
                });
                // A sale still has to happen; a missed purchase is dropped.
                pending = (side == Side::Sell).then_some(side);
            } else if side == Side::Buy {
                let price = series.raw_open[i] * (1.0 + config.slippage);
                let shares = affordable(&spec.symbol, cash, spec.position.max, price, config);
                if shares == 0 {
                    skipped.push(Skipped {
                        date,
                        side,
                        reason: "资金不足一手".to_owned(),
                    });
                } else {
                    let amount = shares as f64 * price;
                    let fee = commission(amount, config);
                    cash -= amount + fee;
                    fees += fee;
                    holding = Some(Holding {
                        shares,
                        entry: i,
                        price,
                        cost: amount + fee,
                        fee,
                    });
                }
            } else if let Some(held) = holding.take() {
                let price = series.raw_open[i] * (1.0 - config.slippage);
                let amount = held.shares as f64 * price * growth(&series, held.entry, i);
                let fee = commission(amount, config) + amount * stamp_duty(&spec.symbol, date);
                cash += amount - fee;
                fees += fee;
                trades.push(Trade {
                    entry_date: bars[held.entry].date,
                    entry_price: held.price,
                    exit_date: date,
                    exit_price: price,
                    shares: held.shares,
                    fees: held.fee + fee,
                    profit: amount - fee - held.cost,
                });
            }
        }

        if pending.is_none() {
            pending = match &holding {
                Some(held) => {
                    let gain =
                        series.raw_close[i] * growth(&series, held.entry, i) / held.price - 1.0;
                    let limit = spec.position.stop_loss.is_some_and(|loss| gain <= -loss)
                        || spec
                            .position
                            .take_profit
                            .is_some_and(|profit| gain >= profit);
                    (limit || evaluator.eval(&spec.exit, i) == Some(true)).then_some(Side::Sell)
                }
                None => (evaluator.eval(&spec.entry, i) == Some(true)).then_some(Side::Buy),
            };
        }

        let held = holding.as_ref().map_or(0.0, |held| {
            held.shares as f64 * series.raw_close[i] * growth(&series, held.entry, i)
        });
        equity.push(EquityPoint {
            date,
            equity: cash + held,
        });
    }

    let benchmark = series.close[bars.len() - 1] / series.open[first] - 1.0;
    Ok(BacktestResult {
        metrics: metrics(
            config.initial_cash,
            benchmark,
            &equity,
            &trades,
            fees,
            holding.is_some(),
        ),
        trades,
        skipped,
        equity,
    })
}

/// How many shares one share bought on `entry` has become by `now`.
fn growth(series: &Series, entry: usize, now: usize) -> f64 {
    series.factors[now] / series.factors[entry]
}

fn commission(amount: f64, config: &BacktestConfig) -> f64 {
    (amount * config.commission).max(config.min_commission)
}

/// The largest order that its costs and the position limit leave room for.
fn affordable(symbol: &str, cash: f64, max: f64, price: f64, config: &BacktestConfig) -> i64 {
    let (minimum, step) = order_size(symbol);
    let budget = cash * max;
    let mut shares = (budget / price) as i64 / step * step;
    while shares >= minimum {
        let amount = shares as f64 * price;
        if amount + commission(amount, config) <= budget {
            return shares;
        }
        shares -= step;
    }
    0
}

fn blocked(side: Side, bars: &[Bar], series: &Series, i: usize) -> Option<&'static str> {
    if bars[i].volume == 0 {
        return Some("停牌或无成交");
    }
    let change = series.open[i] / series.close[i.checked_sub(1)?] - 1.0;
    let one_price = bars[i].high == bars[i].low;
    match side {
        Side::Buy if one_price && change >= LOCKED_MOVE => Some("一字涨停"),
        Side::Sell if one_price && change <= -LOCKED_MOVE => Some("一字跌停"),
        _ => None,
    }
}

fn metrics(
    initial: f64,
    benchmark_return: f64,
    equity: &[EquityPoint],
    trades: &[Trade],
    fees: f64,
    holding: bool,
) -> Metrics {
    let (mut peak, mut previous, mut max_drawdown) = (initial, initial, 0.0_f64);
    let mut returns = Vec::with_capacity(equity.len());
    for point in equity {
        peak = peak.max(point.equity);
        max_drawdown = max_drawdown.max(1.0 - point.equity / peak);
        returns.push(point.equity / previous - 1.0);
        previous = point.equity;
    }
    let count = returns.len() as f64;
    let mean = returns.iter().sum::<f64>() / count;
    let deviation = (returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / count).sqrt();
    Metrics {
        start: equity[0].date,
        end: equity[equity.len() - 1].date,
        initial_cash: initial,
        final_equity: previous,
        total_return: previous / initial - 1.0,
        benchmark_return,
        annualized_return: (previous / initial).powf(DAYS_PER_YEAR / count) - 1.0,
        max_drawdown,
        sharpe: if deviation > 0.0 {
            mean / deviation * DAYS_PER_YEAR.sqrt()
        } else {
            0.0
        },
        trades: trades.len(),
        wins: trades.iter().filter(|trade| trade.profit > 0.0).count(),
        fees,
        holding,
    }
}
