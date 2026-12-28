use chrono::{Days, NaiveDate};
use quant_core::{
    adjust::{Factor, adjustments, cumulative},
    backtest::{BacktestConfig, BacktestResult, Side, run},
    bar::{Bar, parse_price},
    indicator,
    series::Series,
    strategy::{self, Condition, Evaluator, Field, Operand, Operator, StrategySpec, Window},
    symbol, template,
};

fn day(offset: u64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 1, 1).unwrap() + Days::new(offset)
}

/// Days that open and close at each price, with a small range around it.
fn bars(prices: &[i64]) -> Vec<Bar> {
    prices
        .iter()
        .enumerate()
        .map(|(i, &price)| Bar {
            date: day(i as u64),
            open: price,
            high: price + 10,
            low: price - 10,
            close: price,
            volume: 100_000,
        })
        .collect()
}

fn factor(offset: u64, f: f64, s: f64, u: f64) -> Factor {
    Factor {
        ex_date: day(offset),
        f,
        s,
        u,
    }
}

fn close(op: Operator, value: f64) -> Condition {
    Condition::Compare {
        left: Operand::Field {
            field: Field::Close,
            offset: 0,
            times: 1.0,
        },
        op,
        right: Operand::Number { value },
    }
}

/// Buys above 10 yuan and sells below it.
fn around_ten() -> StrategySpec {
    StrategySpec {
        params: Vec::new(),
        entry: close(Operator::Gt, 10.0),
        exit: close(Operator::Lt, 10.0),
        ..template::dual_ma("sh600519")
    }
}

fn free() -> BacktestConfig {
    BacktestConfig {
        commission: 0.0,
        min_commission: 0.0,
        slippage: 0.0,
        ..BacktestConfig::default()
    }
}

fn wave(len: i64) -> Vec<i64> {
    (0..len)
        .map(|i| 10_000 + ((i as f64 / 7.0).sin() * 1_500.0) as i64 + i * 5)
        .collect()
}

fn backtest(spec: &StrategySpec, bars: &[Bar], config: &BacktestConfig) -> BacktestResult {
    run(spec, bars, &[], config).unwrap()
}

#[test]
fn prices_parse_exactly() {
    assert_eq!(parse_price("1518.750"), Ok(1_518_750));
    assert_eq!(parse_price("0.001"), Ok(1));
    assert_eq!(parse_price("4"), Ok(4_000));
    assert_eq!(parse_price("1.23000"), Ok(1_230));
    for bad in ["", "-1", ".5", "1.2345", "1e3", "abc"] {
        assert!(parse_price(bad).is_err(), "{bad}");
    }
}

#[test]
fn bad_bars_are_refused() {
    let good = bars(&[10_000]).remove(0);
    assert!(good.check().is_ok());
    let changes: [fn(&mut Bar); 3] = [|b| b.high = 9_000, |b| b.low = 0, |b| b.volume = -1];
    for change in changes {
        let mut bad = good.clone();
        change(&mut bad);
        assert!(bad.check().is_err(), "{bad:?}");
    }
}

#[test]
fn trading_rules_follow_the_board() {
    assert_eq!(symbol::order_size("sh600519"), (100, 100));
    assert_eq!(symbol::order_size("sh688981"), (200, 1));
    let halved = NaiveDate::from_ymd_opt(2023, 8, 28).unwrap();
    assert_eq!(symbol::stamp_duty("sh600519", halved), 0.0005);
    assert_eq!(symbol::stamp_duty("sh600519", halved - Days::new(1)), 0.001);
    assert_eq!(symbol::stamp_duty("sh510300", halved), 0.0);
}

/// Real rows of the sources: the day before and the day of each event.
#[test]
fn real_events_leave_only_the_market_move() {
    let cases = [
        // 510300 dividend, 159922 split with a dividend, 510310 merger.
        ([4_859, 4_738], [1.0, 1.0, 0.757], [1.0, 1.0, 0.88], 0.0004),
        (
            [6_159, 2_374],
            [1.0, 1.117385865, 0.0],
            [1.0, 2.7934646625, 0.1292],
            -0.0179,
        ),
        (
            [1_599, 3_213],
            [1.0, 1.0, 0.0],
            [1.0, 0.49977589, 0.0],
            0.0042,
        ),
        // 600519 cash dividend.
        (
            [1_212_100, 1_168_630],
            [8.6771454751862, 1.0, 0.0],
            [8.88251267102, 1.0, 0.0],
            -0.0130,
        ),
    ];
    for (prices, old, new, expected) in cases {
        let bars = bars(&prices);
        let factors = [
            factor(0, old[0], old[1], old[2]),
            factor(1, new[0], new[1], new[2]),
        ];
        let series = Series::new(&bars, &adjustments(&bars, &factors).unwrap());
        let change = series.close[1] / series.close[0] - 1.0;
        assert!((change - expected).abs() < 1e-4, "{prices:?}: {change}");
    }
}

#[test]
fn later_events_do_not_change_earlier_factors() {
    let bars = bars(&[10_000, 9_500, 9_500, 4_750]);
    let factors = [
        factor(0, 1.0, 1.0, 0.0),
        factor(1, 1.1, 1.0, 0.0),
        factor(3, 2.2, 1.0, 0.0),
    ];
    let all = cumulative(4, &adjustments(&bars, &factors).unwrap());
    let known = cumulative(3, &adjustments(&bars[..3], &factors[..2]).unwrap());
    assert_eq!(all[..3], known[..]);
    assert!((all[3] - 2.2).abs() < 1e-9);
}

#[test]
fn indicators_start_where_they_have_history() {
    let values = [1.0, 2.0, 3.0, 4.0, 5.0];
    assert_eq!(
        indicator::ma(&values, 3),
        [None, None, Some(2.0), Some(3.0), Some(4.0)]
    );
    assert_eq!(indicator::highest(&values, 2)[4], Some(5.0));
    assert_eq!(indicator::lowest(&values, 2)[4], Some(4.0));
    assert_eq!(indicator::rsi(&values, 2)[1..3], [None, Some(100.0)]);
    assert_eq!(indicator::change(&values, 4)[4], Some(4.0));
    let (dif, dea) = indicator::macd(&[1.0; 40]);
    assert_eq!((dif[24], dif[25]), (None, Some(0.0)));
    assert_eq!((dea[32], dea[33]), (None, Some(0.0)));
}

#[test]
fn templates_are_valid_and_survive_json() {
    for spec in template::all("sh510300") {
        let json = serde_json::to_string(&spec).unwrap();
        assert_eq!(strategy::parse(&json).unwrap(), spec);
        backtest(&spec, &bars(&wave(200)), &BacktestConfig::default());
    }
}

#[test]
fn strategies_explain_themselves() {
    let spec = template::dual_ma("sh510300");
    assert_eq!(
        strategy::describe(&spec.entry, &spec.params),
        "5 日收盘价均线 上穿 20 日收盘价均线"
    );
    let spec = template::breakout("sh510300");
    assert_eq!(
        strategy::describe(&spec.entry, &spec.params),
        "收盘价 大于 截至昨日的 20 日最高收盘价"
    );
}

#[test]
fn mistakes_are_reported_where_they_are() {
    let paths = |change: &dyn Fn(&mut StrategySpec)| -> Vec<String> {
        let mut spec = template::dual_ma("sh510300");
        change(&mut spec);
        strategy::validate(&spec)
            .into_iter()
            .map(|e| e.path)
            .collect()
    };
    let has = |paths: Vec<String>, path: &str| paths.iter().any(|p| p == path);
    assert!(paths(&|_| {}).is_empty());
    assert_eq!(paths(&|s| s.symbol = "600519".into()), ["symbol"]);
    assert_eq!(paths(&|s| s.position.max = 2.0), ["position.max"]);
    assert_eq!(
        paths(&|s| s.entry = Condition::All { of: vec![] }),
        ["entry"]
    );
    assert!(has(paths(&|s| s.params.clear()), "entry.left.window"));
    assert!(has(
        paths(&|s| s.params[1].max = 900.0),
        "entry.right.window"
    ));
    assert!(has(
        paths(&|s| s.params[0].default = f64::NAN),
        "params.fast"
    ));
    let average = |bars| Operand::Indicator {
        indicator: strategy::IndicatorName::Ma,
        of: Field::Close,
        window: Some(Window::Bars(bars)),
        offset: 0,
        times: 1.0,
    };
    for bad in [0, 501] {
        let found = paths(&|s| {
            s.exit = Condition::Compare {
                left: average(bad),
                op: Operator::Gt,
                right: average(5),
            }
        });
        assert_eq!(found, ["exit.left.window"]);
    }
}

#[test]
fn unknown_keys_and_indicators_are_refused() {
    let json = serde_json::to_string(&template::dual_ma("sh510300")).unwrap();
    assert!(strategy::parse(&json).is_ok());
    for (from, to) in [
        ("\"version\":1", "\"version\":1,\"code\":\"x\""),
        ("\"ma\"", "\"kdj\""),
        ("\"kind\":\"compare\"", "\"kind\":\"compare\",\"note\":1"),
    ] {
        assert!(json.contains(from), "{from}");
        assert!(
            strategy::parse(&json.replacen(from, to, 1)).is_err(),
            "{to}"
        );
    }
}

#[test]
fn numbers_mean_the_real_price_of_the_day() {
    // A two-for-one split: 12 yuan becomes 6, on the adjusted scale still 12.
    let bars = bars(&[12_000, 6_000]);
    let factors = [factor(0, 1.0, 1.0, 0.0), factor(1, 2.0, 1.0, 0.0)];
    let series = Series::new(&bars, &adjustments(&bars, &factors).unwrap());
    let spec = around_ten();
    let evaluator = Evaluator::new(&spec, &series).unwrap();
    assert_eq!(evaluator.eval(&spec.entry, 0), Some(true));
    assert_eq!(evaluator.eval(&spec.entry, 1), Some(false));
}

#[test]
fn a_signal_trades_at_the_next_open() {
    let bars = bars(&[9_800, 10_200, 10_400, 9_900, 9_700]);
    let result = backtest(&around_ten(), &bars, &free());
    let [trade] = &result.trades[..] else {
        panic!("{:?}", result.trades)
    };
    assert_eq!((trade.entry_date, trade.exit_date), (day(2), day(4)));
    assert_eq!((trade.entry_price, trade.exit_price), (10.4, 9.7));
    assert_eq!(trade.shares, 9_600);
    let duty = 9_600.0 * 9.7 * 0.0005;
    assert!((trade.profit - (9_600.0 * -0.7 - duty)).abs() < 1e-6);
    assert!((result.metrics.final_equity - 100_000.0 - trade.profit).abs() < 1e-6);
}

#[test]
fn a_split_while_holding_is_not_a_loss() {
    let bars = bars(&[10_200, 10_200, 5_100, 5_100]);
    let factors = [factor(0, 1.0, 1.0, 0.0), factor(2, 2.0, 1.0, 0.0)];
    let adjustments = adjustments(&bars, &factors).unwrap();
    let spec = StrategySpec {
        exit: close(Operator::Lt, 1.0),
        ..around_ten()
    };
    let metrics = run(&spec, &bars, &adjustments, &free()).unwrap().metrics;
    assert!(metrics.holding);
    assert!(metrics.total_return.abs() < 1e-9);
    assert!(metrics.max_drawdown < 1e-9);
    assert!(metrics.benchmark_return.abs() < 1e-9);
}

#[test]
fn locked_and_halted_days_do_not_trade() {
    let mut locked = bars(&[10_200, 11_220, 11_300]);
    (locked[1].high, locked[1].low) = (11_220, 11_220);
    let missed = &backtest(&around_ten(), &locked, &free()).skipped[0];
    assert_eq!((missed.side, missed.date), (Side::Buy, day(1)));
    assert_eq!(missed.reason, "一字涨停");

    let mut halted = bars(&[10_200, 10_200, 9_900, 9_900, 9_800]);
    halted[3].volume = 0;
    let result = backtest(&around_ten(), &halted, &free());
    assert_eq!(result.skipped[0].reason, "停牌或无成交");
    assert_eq!(result.trades[0].exit_date, day(4));
}

#[test]
fn results_repeat_and_ignore_the_future() {
    let spec = template::dual_ma("sh600519");
    let mut bars = bars(&wave(200));
    let config = BacktestConfig::default();
    let before = backtest(&spec, &bars, &config);
    assert!(before.trades.len() >= 2);
    assert_eq!(before, backtest(&spec, &bars, &config));
    for bar in &mut bars[150..] {
        (bar.open, bar.high, bar.low, bar.close) = (50_000, 50_010, 49_990, 50_000);
    }
    let after = backtest(&spec, &bars, &config);
    assert_eq!(before.equity[..150], after.equity[..150]);
}

#[test]
fn earlier_bars_only_warm_up() {
    let config = BacktestConfig {
        start: Some(day(100)),
        ..BacktestConfig::default()
    };
    let result = backtest(&template::dual_ma("sh600519"), &bars(&wave(200)), &config);
    assert_eq!(result.metrics.start, day(100));
    assert_eq!(result.equity.len(), 100);
    assert!(result.trades.iter().all(|t| t.entry_date > day(100)));
}

#[test]
fn stop_loss_and_take_profit_sell_the_next_day() {
    let limits = |stop_loss, take_profit| StrategySpec {
        exit: close(Operator::Lt, 1.0),
        position: strategy::Position {
            stop_loss,
            take_profit,
            ..Default::default()
        },
        ..around_ten()
    };
    let falling = bars(&[10_200, 10_200, 9_800, 9_600, 9_500]);
    let result = backtest(&limits(Some(0.05), None), &falling, &free());
    assert_eq!(result.trades[0].exit_date, day(4));
    let rising = bars(&[10_200, 10_200, 10_600, 11_300, 11_400]);
    let result = backtest(&limits(None, Some(0.1)), &rising, &free());
    assert_eq!(result.trades[0].exit_date, day(4));
    assert!(!strategy::validate(&limits(Some(5.0), None)).is_empty());
}

#[test]
fn a_multiple_scales_the_value() {
    let json = r#"{"version":1,"name":"放量","symbol":"sh600519",
        "entry":{"kind":"compare","left":{"kind":"field","field":"volume"},"op":"gt",
            "right":{"kind":"indicator","indicator":"ma","of":"volume","window":2,"times":1.5}},
        "exit":{"kind":"compare","left":{"kind":"field","field":"close"},"op":"lt",
            "right":{"kind":"number","value":1}},
        "position":{"stop_loss":0.05}}"#;
    let spec = strategy::parse(json).unwrap();
    assert_eq!(
        strategy::explain(&spec),
        [
            "买入：成交量 大于 2 日成交量均线 × 1.5",
            "卖出：收盘价 小于 1",
            "止损：收盘比买入价低 5%",
            "仓位：最多 100%",
        ]
    );
    let mut bars = bars(&[10_000, 10_000, 10_000]);
    (bars[1].volume, bars[2].volume) = (250_000, 1_000_000);
    let series = Series::new(&bars, &[]);
    let evaluator = Evaluator::new(&spec, &series).unwrap();
    // 250 against 1.5 x 175, then 1000 against 1.5 x 625.
    assert_eq!(evaluator.eval(&spec.entry, 0), None);
    assert_eq!(evaluator.eval(&spec.entry, 1), Some(false));
    assert_eq!(evaluator.eval(&spec.entry, 2), Some(true));
}
