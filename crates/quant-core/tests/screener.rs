use quant_core::screener::{Kind, Metric, Range, Screen, ScreenRow, Technicals};

fn row(symbol: &str, pe: Option<f64>, change: f64) -> ScreenRow {
    ScreenRow {
        symbol: symbol.to_owned(),
        name: symbol.to_owned(),
        price: 10.0,
        change,
        amount: 1e8,
        turnover: None,
        pe,
        pb: None,
        market_cap: None,
        technicals: Technicals::default(),
        days: 500,
    }
}

fn found(screen: &Screen, rows: &[ScreenRow]) -> Vec<String> {
    let (_, found) = screen.run(rows);
    found.iter().map(|row| row.symbol.clone()).collect()
}

fn pe_up_to(max: f64) -> Vec<Range> {
    vec![Range {
        metric: Metric::Pe,
        min: Some(0.0),
        max: Some(max),
    }]
}

#[test]
fn broken_board_requires_a_prior_limit_and_more_than_30_billion() {
    use quant_core::{bar::Bar, series::Series, screener::auction_reversal::{Candidate, MIN_CAP}};
    let mut stock = row("sh600001", None, 1.0);
    let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
    let mut bars: Vec<_> = (0..7).map(|index| Bar {
        date: date - chrono::Duration::days(6-index), open:10000, low:10000, high:11000,
        close: if index==1 {11000} else {10000}, volume:1000,
    }).collect();
    stock.market_cap = Some(MIN_CAP);
    assert!(Candidate::check(&stock, &Series::new(&bars,&[]), date).is_none());
    stock.market_cap = Some(MIN_CAP+1.0);
    let hit=Candidate::check(&stock,&Series::new(&bars,&[]),date).unwrap();
    assert_eq!(hit.last_limit, bars[1].date);
    bars[6].close=11000;
    assert!(Candidate::check(&stock,&Series::new(&bars,&[]),date).is_none());
    bars[6].close=10000;
    bars[1].close=10000;
    assert!(Candidate::check(&stock,&Series::new(&bars,&[]),date).is_none());
}

#[test]
fn deep_reversal_needs_a_main_board_gap_down_and_volume_confirmation() {
    use quant_core::{bar::Bar, series::Series};
    let stock = row("sz002086", None, 6.93);
    let bars = [
        Bar {
            date: "2026-12-28".parse().unwrap(),
            open: 7200,
            high: 7380,
            low: 6350,
            close: 6350,
            volume: 514755380,
        },
        Bar {
            date: "2026-12-29".parse().unwrap(),
            open: 5720,
            high: 6980,
            low: 5720,
            close: 6790,
            volume: 689110000,
        },
    ];
    let series = Series::new(&bars, &[]);
    assert!((stock.deep_reversal(&series).unwrap() - 18.7063).abs() < 0.001);
    assert!(row("sz300001", None, 6.93).deep_reversal(&series).is_none());
    assert!(row("sh600001", None, 2.99).deep_reversal(&series).is_none());
    assert!(stock.deep_reversal(&Series::new(&bars[1..], &[])).is_none());
    let mut candidate = series.clone();
    candidate.volume[1] = series.volume[0] * 1.2;
    assert!(stock.deep_reversal(&candidate).is_some());
    candidate.volume[1] -= 1.0;
    assert!(stock.deep_reversal(&candidate).is_none());
    let mut candidate = series.clone();
    candidate.open[1] = 6.0;
    assert!(stock.deep_reversal(&candidate).is_none());
    candidate.open[1] = series.open[1];
    candidate.high[1] = 7.01;
    assert!(stock.deep_reversal(&candidate).is_none());
}

#[test]
fn weak_reclaim_requires_two_red_bodies_and_a_prior_board_limit() {
    use quant_core::{bar::Bar, series::Series};
    let stock = row("sz002017", None, 3.72);
    let prices = [
        11830, 13010, 13890, 14170, 13050, 14360, 15800, 17380, 17410, 15670, 16160, 16780, 18460,
        17250, 18980, 20880, 21000, 20410, 21170,
    ];
    let mut bars: Vec<_> = std::iter::once(11420)
        .chain(prices)
        .enumerate()
        .map(|(index, close)| Bar {
            date: chrono::NaiveDate::from_ymd_opt(2026, 12, index as u32 + 1).unwrap(),
            open: close,
            high: close,
            low: close,
            close,
            volume: 1000,
        })
        .collect();
    bars[17].open = 22940;
    bars[18].open = 20900;
    bars[19].open = 19800;
    bars[19].low = 19530;
    let mut series = Series::new(&bars, &[]);
    assert!((stock.weak_reclaim(&series).unwrap() - 8.3973).abs() < 0.001);
    assert!(row("sz300001", None, 3.72).weak_reclaim(&series).is_none());
    for gap in [-0.03, 0.05] {
        series.open[19] = series.close[18] * (1.0 + gap);
        assert!(stock.weak_reclaim(&series).is_none());
    }
    series.open[19] = 19.8;
    series.open[17] = 20.0;
    assert!(stock.weak_reclaim(&series).is_none());
}

#[test]
fn every_range_must_hold() {
    let rows = [
        row("sh600001", Some(10.0), 1.0),
        row("sh600002", Some(30.0), 5.0),
        row("sh600003", Some(20.0), 2.0),
        row("sh600004", None, 9.0),
        row("sh600005", Some(-5.0), 9.0),
    ];
    let mut screen = Screen {
        ranges: pe_up_to(20.0),
        sort: Metric::Change,
        ..Screen::default()
    };
    assert_eq!(found(&screen, &rows), ["sh600003", "sh600001"]);
    screen.ranges.push(Range {
        metric: Metric::Change,
        min: None,
        max: Some(1.5),
    });
    assert_eq!(found(&screen, &rows), ["sh600001"]);
}

#[test]
fn risky_halted_and_new_ones_are_left_out_unless_asked_for() {
    let mut rows = [
        row("sh600001", None, 0.0),
        row("sh600002", None, 0.0),
        row("sh600003", None, 0.0),
        row("sh600004", None, 0.0),
    ];
    rows[1].name = "*ST某某".to_owned();
    rows[2].amount = 0.0;
    rows[3].days = 59;
    assert_eq!(found(&Screen::default(), &rows), ["sh600001"]);
    let all = Screen {
        include_risky: true,
        include_halted: true,
        min_days: 0,
        ..Screen::default()
    };
    assert_eq!(found(&all, &rows).len(), 4);
}

#[test]
fn stocks_and_etfs_can_be_told_apart() {
    let rows = [row("sh600001", None, 0.0), row("sh510300", None, 0.0)];
    let of = |kind| {
        let screen = Screen {
            kind,
            ..Screen::default()
        };
        found(&screen, &rows)
    };
    assert_eq!(of(Kind::Stock), ["sh600001"]);
    assert_eq!(of(Kind::Etf), ["sh510300"]);
    assert_eq!(of(Kind::All).len(), 2);
}

#[test]
fn missing_values_sort_last_both_ways_and_the_total_counts_all() {
    let rows = [
        row("sh600001", None, 0.0),
        row("sh600002", Some(5.0), 0.0),
        row("sh600003", Some(9.0), 0.0),
    ];
    let mut screen = Screen {
        sort: Metric::Pe,
        ..Screen::default()
    };
    assert_eq!(found(&screen, &rows), ["sh600003", "sh600002", "sh600001"]);
    screen.ascending = true;
    assert_eq!(found(&screen, &rows), ["sh600002", "sh600003", "sh600001"]);
    screen.limit = 1;
    let (total, found) = screen.run(&rows);
    assert_eq!((total, found.len()), (3, 1));
}

#[test]
fn technicals_wait_for_enough_history() {
    let rising: Vec<f64> = (1..=61).map(f64::from).collect();
    let near = |value: Option<f64>, expected: f64| {
        assert!((value.unwrap() - expected).abs() < 1e-9, "{value:?}");
    };
    let full = Technicals::new(&rising);
    // The averages of the last 20 and 60 are 51.5 and 31.5.
    near(full.ma20_gap, (61.0 / 51.5 - 1.0) * 100.0);
    near(full.ma60_gap, (61.0 / 31.5 - 1.0) * 100.0);
    near(full.return20, (61.0 / 41.0 - 1.0) * 100.0);
    near(full.return60, 6000.0);
    near(full.rsi14, 100.0);
    near(full.drawdown, 0.0);

    let short = Technicals::new(&rising[..20]);
    assert!(short.ma20_gap.is_some() && short.return20.is_none());
    assert_eq!(short.volatility20, None);
    assert_eq!(Technicals::new(&[]), Technicals::default());

    near(Technicals::new(&[10.0, 8.0]).drawdown, -20.0);
}

#[test]
fn requests_are_read_strictly() {
    let screen: Screen = serde_json::from_str(
        r#"{"kind":"stock","ranges":[{"metric":"ma20_gap","min":0}],"sort":"return20"}"#,
    )
    .unwrap();
    assert_eq!(screen.sort, Metric::Return20);
    assert_eq!(screen.limit, 100);
    for bad in [
        r#"{"sort":"kdj"}"#,
        r#"{"range":[]}"#,
        r#"{"ranges":[{"metric":"pe","above":1}]}"#,
    ] {
        assert!(serde_json::from_str::<Screen>(bad).is_err(), "{bad}");
    }
}
