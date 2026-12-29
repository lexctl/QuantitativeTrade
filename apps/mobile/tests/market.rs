#[allow(dead_code)]
mod common;

use common::{connect, health};
use nsh_core::element::{HttpBody, HttpRequest};
use nsh_core::prelude::{point, px};
use nsh_testing::DragOptions;
use serde_json::{Value, json};

const INDICES_ROUTE: &str = "GET /quotes?symbols=sh000001,sz399001,sh000300";

fn etf_quote() -> Value {
    json!({
        "symbol": "sh510300",
        "name": "沪深300ETF",
        "date": "2026-12-28",
        "price": 4.182,
        "time": "10:15:19",
        "volume": 228925600,
        "prev_close": 4.13,
        "change_pct": 1.26,
        "open": 4.121,
        "high": 4.203,
        "low": 4.11,
        "amount": 1_334_100_000.0,
        "turnover": 1.23,
        "pe": null,
        "pb": null,
        "market_cap": null,
    })
}

fn bank_quote() -> Value {
    json!({
        "symbol": "sz000001",
        "name": "平安银行",
        "date": "2026-12-28",
        "price": 11.2,
        "prev_close": 11.3,
        "change_pct": -0.88,
        "open": 11.31,
        "high": 11.35,
        "low": 11.15,
        "amount": 2_150_000_000.0,
        "turnover": 0.45,
        "pe": 5.2,
        "pb": 0.6,
        "market_cap": 216_000_000_000.0,
    })
}

fn indices() -> Value {
    let index = |symbol: &str, name: &str, price: f64, prev_close: f64, change_pct: f64| {
        json!({
            "symbol": symbol,
            "name": name,
            "date": "2026-12-28",
            "price": price,
            "prev_close": prev_close,
            "change_pct": change_pct,
            "open": prev_close,
            "high": price * 1.01,
            "low": price * 0.99,
            "amount": 400_000_000_000.0,
            "turnover": null,
            "pe": null,
            "pb": null,
            "market_cap": null,
        })
    };
    json!([
        index("sh000001", "上证指数", 3342.01, 3328.0, 0.42),
        index("sz399001", "深证成指", 10512.34, 10545.0, -0.31),
        index("sh000300", "沪深300", 3912.05, 3905.0, 0.18),
    ])
}

fn chart(stale: bool) -> Value {
    json!({
        "stale": stale,
        "dates": ["2026-12-22", "2026-12-23", "2026-12-24", "2026-12-25", "2026-12-26"],
        "open": [4.10, 4.12, 4.15, 4.14, 4.17],
        "high": [4.16, 4.18, 4.20, 4.19, 4.24],
        "low": [4.08, 4.10, 4.13, 4.12, 4.15],
        "close": [4.13, 4.16, 4.17, 4.16, 4.13],
        "volume": [936467332_i64, 880000000, 910000000, 850000000, 990000000],
    })
}

fn body_text(request: &HttpRequest) -> String {
    match &request.body {
        HttpBody::Bytes(bytes) => String::from_utf8(bytes.clone()).unwrap(),
        _ => panic!("no body"),
    }
}

#[test]
fn opens_pulse_and_filters_watchlist_by_group() {
    let mut fixture = connect(vec![
        health(),
        (INDICES_ROUTE, 200, indices()),
        (
            "GET /watchlist/groups",
            200,
            json!({"symbols":["sh510300","sz000001"],"groups":{"银行":["sz000001"]}}),
        ),
        (
            "GET /quotes?symbols=sh510300,sz000001",
            200,
            json!([etf_quote(), bank_quote()]),
        ),
        (
            "GET /market/pulse",
            200,
            json!({"date":"2026-12-29","index":null,"events":[
                {"id":1,"date":"2026-12-29","time":"13:34:00","symbol":"sz000001","name":"平安银行","reason":"快速拉升","price":11.2,"close":11.3,"unread":false}
            ]}),
        ),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:group-false-银行").unwrap();
    app.wait_for("id:row-sz000001").unwrap();
    assert!(!app.screen().shows("沪深300ETF"));
    app.press("异动提醒").unwrap();
    app.wait_for("快速拉升 · 触发 11.200 · 至收盘 +0.89%")
        .unwrap();
}

#[test]
fn shows_indices_and_the_watchlist() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!(["sh510300", "sz000001"])),
        (
            "GET /quotes?symbols=sh510300,sz000001",
            200,
            json!([etf_quote(), bank_quote()]),
        ),
        (INDICES_ROUTE, 200, indices()),
    ]);
    let app = &mut fixture.app;
    app.wait_for("沪深300ETF").unwrap();
    app.wait_for("id:row-sh510300").unwrap();
    app.wait_for("id:row-sz000001").unwrap();
    app.wait_for("3,342.01").unwrap();
    app.wait_for("10,512.34").unwrap();
    app.wait_for("3,912.05").unwrap();
    app.wait_for("+0.42%").unwrap();
    app.wait_for("-0.31%").unwrap();
    assert!(app.screen().shows("上证指数"));
    assert!(app.screen().shows("深证成指"));
    assert!(app.screen().shows("沪深300"));
    assert!(app.screen().shows("4.182"));
    assert!(app.screen().shows("+1.26%"));
    assert!(app.screen().shows("平安银行"));
    assert!(app.screen().shows("11.20"));
    assert!(app.screen().shows("-0.88%"));
    // The trading date of the quotes.
    assert!(app.screen().shows("2026-12-28"));
}

#[test]
fn searches_then_adds_to_the_watchlist() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!([])),
        (INDICES_ROUTE, 200, indices()),
        (
            "GET /instruments?q=510300",
            200,
            json!([{ "symbol": "sh510300", "name": "沪深300ETF华泰柏瑞" }]),
        ),
        ("PUT /watchlist", 200, json!(["sh510300"])),
        ("GET /quotes?symbols=sh510300", 200, json!([etf_quote()])),
    ]);
    let app = &mut fixture.app;
    app.wait_for("自选里还没有标的").unwrap();
    assert!(!app.screen().matches("id:row-sh510300").unwrap());
    app.press("搜索标的").unwrap();
    app.wait_for("返回自选").unwrap();
    app.type_text("id:query", "510300").unwrap();
    app.press("搜索").unwrap();
    app.wait_for("沪深300ETF华泰柏瑞").unwrap();
    app.wait_for("id:add-sh510300").unwrap();
    // Results take the watchlist's place while searching.
    assert!(app.screen().shows("搜索结果"));
    assert!(!app.screen().shows("自选里还没有标的"));
    app.press("id:add-sh510300").unwrap();
    app.wait_for("已加入").unwrap();
    let put = fixture
        .network
        .requests()
        .into_iter()
        .find(|request| request.method == "PUT")
        .expect("PUT /watchlist");
    assert_eq!(body_text(&put), r#"["sh510300"]"#);
    app.press("id:back-to-watch").unwrap();
    app.wait_for("id:row-sh510300").unwrap();
    app.wait_for("4.182").unwrap();
    assert!(!app.screen().shows("搜索结果"));
    assert!(app.screen().shows("自选"));
}

#[test]
fn opens_a_detail_and_goes_back_to_the_list() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!(["sh510300"])),
        ("GET /quotes?symbols=sh510300", 200, json!([etf_quote()])),
        (INDICES_ROUTE, 200, indices()),
        ("GET /charts/sh510300?adjusted=true", 200, chart(false)),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:row-sh510300").unwrap();
    app.wait_for("用它写策略").unwrap();
    app.wait_for("日K线").unwrap();
    app.wait_for("2026-12-28").unwrap();
    app.wait_for("2026-12-28 10:15:19").unwrap();
    assert!(app.screen().shows("今开"));
    assert!(app.screen().shows("4.121"));
    assert!(app.screen().shows("4.203"));
    assert!(app.screen().shows("4.110"));
    assert!(app.screen().shows("13.34亿"));
    assert!(app.screen().shows("换手率"));
    assert!(app.screen().shows("1.23%"));
    // An ETF has no PE, so it is left out.
    assert!(!app.screen().shows("市盈率"));
    // The readout of the last bar.
    assert!(app.screen().shows("2.29亿"));
    assert!(app.screen().shows("+1.26%"));
    assert!(
        fixture
            .network
            .requests()
            .iter()
            .filter(|request| request.url.ends_with("/quotes?symbols=sh510300"))
            .count()
            >= 2
    );
    let chart_requested = fixture
        .network
        .requests()
        .iter()
        .any(|request| request.url.ends_with("/charts/sh510300?adjusted=true"));
    assert!(chart_requested);
    // The list is hidden under the detail.
    assert!(!app.screen().shows("自选"));
    app.press("id:back").unwrap();
    app.wait_for("id:row-sh510300").unwrap();
    assert!(app.screen().shows("自选"));
    assert!(!app.screen().shows("用它写策略"));
}

#[test]
fn intraday_and_five_levels_use_the_selected_security() {
    let mut quote = etf_quote();
    quote["bids"] = json!([[4.181, 456], null, null, null, [4.177, 789]]);
    quote["asks"] = json!([[4.183, 123], null, null, null, [4.187, 987]]);
    let mut minutes = chart(false);
    minutes["dates"] = json!([
        "2026-12-25",
        "2026-12-28",
        "2026-12-28",
        "2026-12-28",
        "2026-12-28"
    ]);
    minutes["times"] = json!(["15:00:00", "09:31:00", "09:32:00", "09:33:00", "09:34:00"]);
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!(["sh510300"])),
        ("GET /quotes?symbols=sh510300", 200, json!([quote])),
        (INDICES_ROUTE, 200, indices()),
        ("GET /charts/sh510300?adjusted=true", 200, chart(false)),
        (
            "GET /charts/sh510300?adjusted=false&minutes=1",
            200,
            minutes,
        ),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:row-sh510300").unwrap();
    app.wait_for("五档盘口").unwrap();
    for label in ["买一", "4.181", "卖五", "4.187", "987", "—"] {
        assert!(app.screen().shows(label), "{label}");
    }
    app.press("分时").unwrap();
    app.wait_for("id:intraday-chart").unwrap();
    app.wait_for("id:intraday-book").unwrap();
    for label in ["卖五", "4.187", "买五", "4.177", "委比 +5.73%"] {
        assert!(app.screen().shows(label), "{label}");
    }
    assert!(!app.screen().shows("五档盘口"));
    app.drag_and_hold(
        "id:intraday-chart",
        point(px(-200.0), px(0.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait_for("该时刻暂无五档").unwrap();
    app.drop_held().unwrap();
    app.wait_for("委比 +5.73%").unwrap();
    app.press("日K线").unwrap();
    app.wait_for("3月").unwrap();
}

#[test]
fn replays_earlier_snapshots() {
    let mut online = health();
    online.2["ticks"] = json!({"trading": true});
    let mut minutes = chart(false);
    minutes["dates"] = json!(vec!["2026-12-28"; 5]);
    minutes["times"] = json!(["09:30:00", "09:31:00", "09:32:00", "09:33:00", "09:34:00"]);
    let mut fixture = connect(vec![
        online,
        ("GET /watchlist", 200, json!(["sh510300"])),
        ("GET /quotes?symbols=sh510300", 200, json!([etf_quote()])),
        (INDICES_ROUTE, 200, indices()),
        ("GET /charts/sh510300?adjusted=true", 200, chart(false)),
        (
            "GET /charts/sh510300?adjusted=false&minutes=1",
            200,
            minutes,
        ),
        (
            "GET /ticks/sh510300",
            200,
            json!({
                "dates":["2026-12-28","2026-12-25"],"date":"2026-12-28",
                "points":[{"time":"09:30:00","price":4.001},{"time":"09:30:03","price":4.002,
                    "bids":[[4.001,30],null,null,null,null],"asks":[[4.003,10],null,null,null,null]}]
            }),
        ),
        (
            "GET /ticks/sh510300?date=2026-12-25",
            200,
            json!({
                "dates":["2026-12-28","2026-12-25"],"date":"2026-12-25",
                "points":[{"time":"14:56:00","price":3.999,
                    "bids":[[3.998,10],null,null,null,null],"asks":[[4.000,30],null,null,null,null]}]
            }),
        ),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:row-sh510300").unwrap();
    app.wait_for("id:tick-chart").unwrap();
    app.wait_for("委比 +50.00%").unwrap();
    app.press("分时").unwrap();
    app.wait_for("id:intraday-chart").unwrap();
    app.press("id:tick-play").unwrap();
    app.wait_for("id:tick-chart").unwrap();
    app.wait_for("09:30:03    4.002    2/2").unwrap();
    app.press("前日").unwrap();
    app.wait_for("14:56:00    3.999    1/1").unwrap();
    app.wait_for("委比 -50.00%").unwrap();
    assert!(app.screen().shows("3.998"));
    app.press("最新快照").unwrap();
    app.wait_for("id:intraday-chart").unwrap();
}

#[test]
fn removes_from_the_watchlist_with_the_star() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!(["sh510300"])),
        ("GET /quotes?symbols=sh510300", 200, json!([etf_quote()])),
        (INDICES_ROUTE, 200, indices()),
        ("GET /charts/sh510300?adjusted=true", 200, chart(false)),
        ("PUT /watchlist", 200, json!([])),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:row-sh510300").unwrap();
    app.wait_for("已自选").unwrap();
    app.press("id:star").unwrap();
    app.wait_for("加自选").unwrap();
    let put = fixture
        .network
        .requests()
        .into_iter()
        .find(|request| request.method == "PUT")
        .expect("PUT /watchlist");
    assert_eq!(body_text(&put), "[]");
    app.press("id:back").unwrap();
    app.wait_for("自选里还没有标的").unwrap();
    assert!(!app.screen().matches("id:row-sh510300").unwrap());
}

#[test]
fn a_failing_index_request_keeps_the_watchlist() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!(["sh510300"])),
        ("GET /quotes?symbols=sh510300", 200, json!([etf_quote()])),
        (INDICES_ROUTE, 502, json!({ "error": "行情源暂时不可用" })),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.wait_for("4.182").unwrap();
    app.wait_for("指数暂时无法读取").unwrap();
    assert!(app.screen().shows("行情源暂时不可用"));
    assert!(app.screen().shows("自选"));
    assert!(app.screen().matches("id:retry-indices").unwrap());
}

#[test]
fn a_failing_watchlist_keeps_the_indices() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 500, json!({ "error": "数据库读写失败" })),
        (INDICES_ROUTE, 200, indices()),
    ]);
    let app = &mut fixture.app;
    app.wait_for("3,342.01").unwrap();
    app.wait_for("读取失败").unwrap();
    assert!(app.screen().shows("数据库读写失败"));
    assert!(app.screen().shows("上证指数"));
    assert!(app.screen().matches("id:retry-watch").unwrap());
    assert!(app.screen().matches("id:refresh").unwrap());
}

#[test]
fn a_failing_chart_keeps_the_quote() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!(["sh510300"])),
        ("GET /quotes?symbols=sh510300", 200, json!([etf_quote()])),
        (INDICES_ROUTE, 200, indices()),
        (
            "GET /charts/sh510300?adjusted=true",
            502,
            json!({ "error": "没有 sh510300 的日线数据" }),
        ),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:row-sh510300").unwrap();
    app.wait_for("没有 sh510300 的日线数据").unwrap();
    assert!(app.screen().shows("4.182"));
    assert!(app.screen().shows("今开"));
    assert!(app.screen().matches("id:retry-chart").unwrap());
    assert!(app.screen().shows("用它写策略"));
}

#[test]
fn switching_periods_shows_exchange_times_and_returns_to_daily_ranges() {
    let mut minutes = chart(false);
    minutes["dates"] = json!(vec!["2026-12-25"; 5]);
    minutes["times"] = json!(["09:35:00", "09:40:00", "09:45:00", "09:50:00", "09:55:00"]);
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!(["sh510300"])),
        ("GET /quotes?symbols=sh510300", 200, json!([etf_quote()])),
        (INDICES_ROUTE, 200, indices()),
        ("GET /charts/sh510300?adjusted=true", 200, chart(false)),
        ("GET /charts/sh510300?adjusted=true&minutes=5", 200, minutes),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:row-sh510300").unwrap();
    app.wait_for("2026-12-28").unwrap();
    app.press("5分").unwrap();
    app.wait_for("12-25 09:55").unwrap();
    app.press("120根").unwrap();
    app.press("日K线").unwrap();
    app.wait_for("3月").unwrap();
}

#[test]
fn switching_to_raw_prices_asks_again_and_says_when_stale() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!(["sh510300"])),
        ("GET /quotes?symbols=sh510300", 200, json!([etf_quote()])),
        (INDICES_ROUTE, 200, indices()),
        ("GET /charts/sh510300?adjusted=true", 200, chart(false)),
        ("GET /charts/sh510300?adjusted=false", 200, chart(true)),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:row-sh510300").unwrap();
    app.wait_for("2026-12-28").unwrap();
    assert!(!app.screen().shows("行情暂未更新，显示的是已保存的数据"));
    app.press("不复权").unwrap();
    app.wait_for("行情暂未更新，显示的是已保存的数据").unwrap();
    app.wait_for("2026-12-28").unwrap();
    let raw_requested = fixture
        .network
        .requests()
        .iter()
        .any(|request| request.url.ends_with("/charts/sh510300?adjusted=false"));
    assert!(raw_requested);
}
