//! The 选股 page in front of a stub server.

#[allow(dead_code)]
mod common;

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use common::{ADDRESS, Fixture, connect, health};
use nsh_core::element::{HttpBody, HttpRequest};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};

// --- A stub server's answers ---

fn response(status: u16, body: Value) -> StubResponse {
    let mut response = StubResponse::default();
    response.status = status;
    response.body = body.to_string().into_bytes();
    response
}

fn at(route: &str, answer: StubRoute) -> (String, StubRoute) {
    let (method, path) = route.split_once(' ').expect("METHOD /path");
    (format!("{method} {ADDRESS}/api/v1{path}"), answer)
}

fn api(routes: Vec<(&str, u16, Value)>) -> Vec<(String, StubRoute)> {
    routes
        .into_iter()
        .map(|(route, status, body)| at(route, StubRoute::Response(response(status, body))))
        .collect()
}

fn handler(f: impl Fn(HttpRequest, StubReply) + Send + Sync + 'static) -> StubRoute {
    StubRoute::Handler(Arc::new(f))
}

/// Like [`common::connect`], for routes a function answers.
fn connect_routes(routes: Vec<(String, StubRoute)>) -> Fixture {
    let network = Arc::new(StubNetwork::new(routes));
    let storage = MemoryStorage::new([]);
    let mut config = EngineConfig::new(Root::of::<common::TestApp>());
    config.network = Some(network.clone());
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for("未连接").unwrap();
    app.type_text("id:address", ADDRESS).unwrap();
    app.type_text("id:token", "secret-token").unwrap();
    app.press("连接").unwrap();
    Fixture {
        app,
        network,
        storage,
    }
}

fn status_json() -> Value {
    json!({
        "running": false,
        "phase": null,
        "done": 0,
        "total": 0,
        "failed": 0,
        "last_error": null,
        "errors": [],
        "as_of": "2026-12-28",
        "rows": 2,
        "symbols": 2,
        "last_success": 1_767_000_000_i64,
    })
}

fn row(symbol: &str, name: &str, price: f64, change: f64, pe: Option<f64>) -> Value {
    json!({
        "symbol": symbol,
        "name": name,
        "price": price,
        "change": change,
        "amount": 1_334_100_000.0,
        "turnover": 1.23,
        "pe": pe,
        "pb": 0.6,
        "market_cap": 216_000_000_000.0,
        "ma20_gap": 1.5,
        "ma60_gap": 0.8,
        "return20": 3.2,
        "return60": 5.1,
        "rsi14": 55.5,
        "volatility20": 1.1,
        "drawdown": -2.5,
        "days": 300,
    })
}

/// Two rows: a share with a PE, and an ETF without one.
fn reply_with(total: usize, rows: Vec<Value>) -> Value {
    json!({ "as_of": "2026-12-28", "total": total, "rows": rows })
}

fn reply() -> Value {
    reply_with(
        2,
        vec![
            row("sh600000", "浦发银行", 11.2, -0.88, Some(5.2)),
            row("sh510300", "沪深300ETF", 4.182, 1.26, None),
        ],
    )
}

fn body_text(request: &HttpRequest) -> String {
    match &request.body {
        HttpBody::Bytes(bytes) => String::from_utf8(bytes.clone()).unwrap(),
        _ => panic!("no body"),
    }
}

/// The screens the app has asked for, in order.
fn screens(network: &StubNetwork) -> Vec<Value> {
    let requests = network.requests();
    requests
        .iter()
        .filter(|request| request.method == "POST" && request.url.ends_with("/screener/query"))
        .map(|request| serde_json::from_str(&body_text(request)).expect("a JSON screen"))
        .collect()
}

/// Opens the 选股 tab and waits for the rows of the first screen.
fn open(app: &mut Headless) {
    app.wait_for("id:tab-screener").unwrap();
    app.press("id:tab-screener").unwrap();
    app.wait_for("共 2 只").unwrap();
}

// --- Tests ---

#[test]
fn batches_selected_symbols_into_a_group_and_opens_the_next_session() {
    let Fixture { mut app, network, .. } = connect(vec![
        health(),
        ("GET /watchlist/groups", 200, json!({"symbols":[],"groups":{"反转":[]}})),
        ("POST /watchlist/groups", 200, json!({"symbols":["sh600000"],"groups":{"反转":["sh600000"]}})),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
        ("GET /screener/auction-reversal", 200, json!({"pool":{"baseline":"2026-12-28","rows":[]},"today":null})),
    ]);
    open(&mut app);
    app.press("id:pick-sh600000").unwrap();
    app.wait_for("已选 1 只").unwrap();
    app.press("id:group-true-反转").unwrap();
    app.press("批量加入自选").unwrap();
    app.wait_for("已加入反转 · 1 只").unwrap();
    let calls = network.requests();
    let call = calls.iter().find(|request| request.method=="POST" && request.url.ends_with("/watchlist/groups")).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&body_text(call)).unwrap(),json!({"action":"add","symbols":["sh600000"],"group":"反转"}));
    app.press("次日弱转强").unwrap();
    app.wait_for("本期没有符合条件的股票。").unwrap();
}

#[test]
fn deep_reversal_sorts_main_board_rebounds() {
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
    ]);
    open(&mut app);
    app.press("id:preset-deep-reversal").unwrap();
    app.wait_for("id:chip-deep_reversal").unwrap();
    let asked = screens(&network);
    assert_eq!(asked[1]["kind"], "stock");
    assert_eq!(asked[1]["sort"], "deep_reversal");
    assert_eq!(asked[1]["ascending"], false);
    assert_eq!(
        asked[1]["ranges"],
        json!([
            {"metric":"deep_reversal","min":12.0,"max":null},
            {"metric":"return20","min":25.0,"max":null},
            {"metric":"turnover","min":15.0,"max":null}
        ])
    );
}

#[test]
fn weak_reclaim_uses_rebound_turnover_and_trend() {
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
    ]);
    open(&mut app);
    app.press("id:preset-weak-reclaim").unwrap();
    app.wait_for("id:chip-weak_reclaim").unwrap();
    let asked = screens(&network);
    assert_eq!(asked[1]["kind"], "stock");
    assert_eq!(asked[1]["sort"], "weak_reclaim");
    assert_eq!(asked[1]["ascending"], false);
    assert_eq!(
        asked[1]["ranges"],
        json!([
            {"metric":"weak_reclaim","min":5.0,"max":null},
            {"metric":"return20","min":30.0,"max":null},
            {"metric":"turnover","min":5.0,"max":null}
        ])
    );
}

#[test]
fn auction_sheet_displays_ranked_watchlist() {
    let Fixture { mut app, .. } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
        (
            "GET /screener/auction",
            200,
            json!({
                "date":"2026-12-29","baseline":"2026-12-28","total":3,"filtered":2,
                "rows":[{"symbol":"sh600000","name":"浦发银行","change_pct":1.0,"amount":1000000,"strength_pct":2.5}]
            }),
        ),
    ]);
    open(&mut app);
    app.press("竞价排名").unwrap();
    app.wait_for("1. 浦发银行").unwrap();
    app.wait_for("强度 2.500%").unwrap();
    app.press("强度 2.500%").unwrap();
    app.press("强度 2.500%").unwrap();
    app.wait_for("id:back").unwrap();
    app.wait_for("sh600000").unwrap();
    app.press("id:back").unwrap();
    app.wait_for("1. 浦发银行").unwrap();
}

#[test]
fn ai_screen_is_previewed_saved_and_applied_explicitly() {
    let mut draft = json!({
        "id":7,"request":"筛选高成交额股票","as_of":"2026-12-28","status":"running",
        "model":"test-model","saved":false
    });
    let running = draft.clone();
    draft["status"] = json!("done");
    draft["plan"] = json!({
        "name":"高成交额股票","analysis":"按成交额排序","risk":"关注波动","matches":1,
        "screen":{"kind":"stock","ranges":[{"metric":"amount","min":500000000}]}
    });
    let mut saved = draft.clone();
    saved["saved"] = json!(true);
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
        ("GET /screener/drafts", 200, json!([])),
        (
            "GET /screener/sentiment",
            200,
            json!({
                "date":"2026-12-28", "time":"15:00:00", "previous":100.0, "latest":102.0,
                "change_pct":2.0, "from_0930_pct":0.99, "from_high_pct":-2.86,
                "sentiment":{"score":60,"level":"分化","delta_5m":0,"change_5m_pct":0,
                "last_reversal":{"confirmed_at":"10:12:00","from_score":32,"to_score":56,"change_5m_pct":0.65},
                "rules":{"day":5,"since_open":10,"momentum":20,"drawdown":5,"thresholds":[30,45,65,80]}}
            }),
        ),
        ("POST /screener/drafts", 202, running),
        ("GET /screener/drafts/7", 200, draft),
        ("POST /screener/drafts/7", 200, saved),
    ]);
    open(&mut app);
    app.wait_for("昨日涨停表现").unwrap();
    app.wait_for("102.000  +2.00%").unwrap();
    app.wait_for("短线情绪 60 分 · 分化").unwrap();
    app.wait_for("最近反转 10:12 · 弱转强 · 32 → 56 分")
        .unwrap();
    app.press("AI 调整").unwrap();
    app.wait_for("调整情绪指标").unwrap();
    app.press("id:close-sheet").unwrap();
    app.press("AI 选股").unwrap();
    app.wait_for("id:screen-idea").unwrap();
    app.type_text("id:screen-idea", "筛选高成交额股票").unwrap();
    app.press("id:generate-screen").unwrap();
    app.wait_for("风险 · 关注波动").unwrap();
    assert_eq!(screens(&network).len(), 1);
    app.press("保存策略").unwrap();
    app.wait_for("已保存的选股策略").unwrap();
    app.press("id:apply-screen").unwrap();
    app.wait_for("id:chip-amount").unwrap();
    let asked = screens(&network);
    assert_eq!(asked[1]["kind"], "stock");
    assert_eq!(asked[1]["ranges"][0]["min"], 5e8);
}

#[test]
fn a_ready_made_screen_asks_for_its_rows() {
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
    ]);
    open(&mut app);

    // The rows: name, code, price, change and the value sorted by (成交额).
    assert!(app.screen().shows("2026-12-28"));
    assert!(app.screen().shows("浦发银行"));
    assert!(app.screen().shows("sh600000"));
    assert!(app.screen().shows("11.20"));
    assert!(app.screen().shows("-0.88%"));
    assert!(app.screen().shows("沪深300ETF"));
    assert!(app.screen().shows("sh510300"));
    assert!(app.screen().shows("4.182"));
    assert!(app.screen().shows("+1.26%"));
    assert!(app.screen().shows("成交额"));
    assert!(app.screen().shows("13.34亿"));
    assert!(
        app.screen()
            .shows("不含 ST、停牌和上市不足 60 个交易日的标的")
    );

    // The first screen asks for nothing but an order.
    let asked = screens(&network);
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0],
        json!({
            "kind": "all",
            "ranges": [],
            "sort": "amount",
            "ascending": false,
            "limit": 100,
            "include_risky": false,
            "include_halted": false,
            "min_days": 60,
        })
    );

    // One tap on 低估值 sends exactly its conditions.
    app.press("id:preset-cheap").unwrap();
    app.wait_for("id:chip-pe").unwrap();
    let asked = screens(&network);
    assert_eq!(asked.len(), 2);
    assert_eq!(
        asked[1],
        json!({
            "kind": "stock",
            "ranges": [
                { "metric": "pe", "min": 0.0, "max": 15.0 },
                { "metric": "pb", "min": 0.0, "max": 1.5 },
            ],
            "sort": "pe",
            "ascending": true,
            "limit": 100,
            "include_risky": false,
            "include_halted": false,
            "min_days": 60,
        })
    );
    app.wait_for("市盈率 0–15").unwrap();
    app.wait_for("市净率 0–1.5").unwrap();
    app.wait_for("市盈率 · 从低到高").unwrap();
    app.wait_for("5.20").unwrap();
    app.wait_for("—").unwrap();
}

#[test]
fn an_own_condition_is_sent_in_yi() {
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
    ]);
    open(&mut app);

    app.press("id:add-condition").unwrap();
    app.wait_for("id:metric-market_cap").unwrap();
    app.press("id:metric-market_cap").unwrap();
    app.wait_for("最低（亿）").unwrap();
    app.type_text("id:low", "100").unwrap();
    app.type_text("id:high", "500").unwrap();
    app.press("id:save-condition").unwrap();

    app.wait_for("总市值 100–500亿").unwrap();
    let asked = screens(&network);
    assert_eq!(asked.len(), 2);
    assert_eq!(
        asked[1]["ranges"],
        json!([{ "metric": "market_cap", "min": 1e10, "max": 5e10 }])
    );
    // The other conditions are still the defaults.
    assert_eq!(asked[1]["sort"], json!("amount"));
    assert_eq!(asked[1]["limit"], json!(100));
}

#[test]
fn a_refused_value_is_not_sent() {
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
    ]);
    open(&mut app);

    app.press("id:add-condition").unwrap();
    app.wait_for("id:metric-pe").unwrap();
    app.press("id:metric-pe").unwrap();
    app.type_text("id:low", "20").unwrap();
    app.type_text("id:high", "10").unwrap();
    app.press("id:save-condition").unwrap();
    app.wait_for("最低不能高于最高").unwrap();
    assert_eq!(screens(&network).len(), 1);

    // Not a number either.
    app.clear("id:low").unwrap();
    app.type_text("id:low", "abc").unwrap();
    app.press("id:save-condition").unwrap();
    app.wait_for("最低要填数字").unwrap();
    assert_eq!(screens(&network).len(), 1);

    // Empty on both sides.
    app.clear("id:low").unwrap();
    app.clear("id:high").unwrap();
    app.press("id:save-condition").unwrap();
    app.wait_for("最低和最高至少填一个").unwrap();
    assert_eq!(screens(&network).len(), 1);

    // Fixed, it goes through.
    app.type_text("id:low", "0").unwrap();
    app.type_text("id:high", "15").unwrap();
    app.press("id:save-condition").unwrap();
    app.wait_for("市盈率 0–15").unwrap();
    let asked = screens(&network);
    assert_eq!(asked.len(), 2);
    assert_eq!(
        asked[1]["ranges"],
        json!([{ "metric": "pe", "min": 0.0, "max": 15.0 }])
    );
}

#[test]
fn removing_a_condition_asks_again_without_it() {
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
    ]);
    open(&mut app);

    app.press("id:preset-cheap").unwrap();
    app.wait_for("id:chip-pe").unwrap();
    app.wait_for("id:chip-pb").unwrap();

    app.press("id:chip-pe").unwrap();
    app.wait_for_gone("id:chip-pe", Duration::from_secs(5))
        .unwrap();
    let asked = screens(&network);
    let last = asked.last().unwrap();
    assert_eq!(
        last["ranges"],
        json!([{ "metric": "pb", "min": 0.0, "max": 1.5 }])
    );
    assert!(app.screen().shows("市净率 0–1.5"));
    assert!(!app.screen().shows("市盈率 0–15"));
}

#[test]
fn opening_a_detail_and_coming_back_to_the_same_results() {
    let quote = json!({
        "symbol": "sh510300",
        "name": "沪深300ETF",
        "date": "2026-12-28",
        "price": 4.182,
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
    });
    let chart = json!({
        "stale": false,
        "dates": ["2026-12-24", "2026-12-25", "2026-12-26"],
        "open": [4.15, 4.14, 4.17],
        "high": [4.20, 4.19, 4.24],
        "low": [4.13, 4.12, 4.15],
        "close": [4.17, 4.16, 4.182],
        "volume": [910_000_000_i64, 850_000_000, 990_000_000],
    });
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
        ("GET /watchlist", 200, json!([])),
        ("GET /quotes?symbols=sh510300", 200, json!([quote])),
        ("GET /charts/sh510300?adjusted=true", 200, chart),
    ]);
    open(&mut app);
    let before = screens(&network).len();

    app.press("id:row-sh510300").unwrap();
    app.wait_for("用它写策略").unwrap();
    app.wait_for("日K线").unwrap();
    app.wait_for("4.182").unwrap();

    app.press("id:back").unwrap();
    app.wait_for("共 2 只").unwrap();
    app.wait_for("id:row-sh510300").unwrap();
    app.wait_for("id:row-sh600000").unwrap();
    assert!(app.screen().shows("浦发银行"));
    assert!(app.screen().shows("13.34亿"));
    // Back to the same rows: nothing was asked again.
    assert_eq!(screens(&network).len(), before);
}

#[test]
fn no_data_then_a_sync_shows_its_progress() {
    // 1: nothing synced yet; 2-3: running; 4: done, the rows are there.
    let polls = Arc::new(AtomicUsize::new(0));
    let counter = polls.clone();
    let status = handler(move |_request, answer: StubReply| {
        let poll = counter.fetch_add(1, Ordering::SeqCst);
        let body = match poll {
            0 => json!({
                "running": false, "phase": null, "done": 0, "total": 0, "failed": 0,
                "last_error": null, "errors": [], "as_of": null, "rows": 0, "symbols": 0,
                "last_success": null,
            }),
            1 => json!({
                "running": true, "phase": "history", "done": 1_200, "total": 7_000,
                "failed": 3, "last_error": null,
                "errors": [{ "symbol": "sh600000", "error": "连接超时" }],
                "as_of": null, "rows": 0, "symbols": 0, "last_success": null,
            }),
            2 => json!({
                "running": true, "phase": "history", "done": 3_400, "total": 7_000,
                "failed": 3, "last_error": null,
                "errors": [{ "symbol": "sh600000", "error": "连接超时" }],
                "as_of": null, "rows": 0, "symbols": 0, "last_success": null,
            }),
            _ => status_json(),
        };
        answer.send(response(200, body));
    });
    // The first screen finds nothing; the one after the sync finds rows.
    let asked = Arc::new(AtomicUsize::new(0));
    let queries = asked.clone();
    let query = handler(move |_request, answer: StubReply| {
        if queries.fetch_add(1, Ordering::SeqCst) == 0 {
            answer.send(response(404, json!({ "error": "还没有全市场数据" })));
        } else {
            answer.send(response(200, reply()));
        }
    });
    let sync = json!({
        "running": true, "phase": "history", "done": 0, "total": 7_000, "failed": 0,
        "last_error": null, "errors": [], "as_of": null, "rows": 0, "symbols": 0,
        "last_success": null,
    });
    let mut routes = api(vec![health(), ("POST /screener/sync", 202, sync)]);
    routes.push(at("GET /screener/status", status));
    routes.push(at("POST /screener/query", query));
    let Fixture { mut app, .. } = connect_routes(routes);

    app.wait_for("id:tab-screener").unwrap();
    app.press("id:tab-screener").unwrap();
    app.wait_for("还没有全市场数据").unwrap();
    app.wait_for("开始同步").unwrap();
    app.press("id:start-sync").unwrap();

    // The progress of the sync as it runs.
    app.wait_for_within("1,200 / 7,000", Duration::from_secs(10))
        .unwrap();
    app.wait_for("下载历史行情").unwrap();
    app.wait_for("失败 3 只").unwrap();
    app.wait_for("sh600000：连接超时").unwrap();
    app.wait_for_within("3,400 / 7,000", Duration::from_secs(10))
        .unwrap();

    // Once it is done, the rows it brought are read.
    app.wait_for_within("共 2 只", Duration::from_secs(15))
        .unwrap();
    app.wait_for("浦发银行").unwrap();
}

#[test]
fn a_failed_sync_shows_its_reason_and_can_be_tried_again() {
    let polls = Arc::new(AtomicUsize::new(0));
    let counter = polls.clone();
    let status = handler(move |_request, answer: StubReply| {
        let poll = counter.fetch_add(1, Ordering::SeqCst);
        let body = match poll {
            0 => json!({
                "running": false, "phase": null, "done": 0, "total": 0, "failed": 0,
                "last_error": null, "errors": [], "as_of": null, "rows": 0, "symbols": 0,
                "last_success": null,
            }),
            _ => json!({
                "running": false, "phase": "history", "done": 0, "total": 7_000,
                "failed": 0, "last_error": "行情源连不上：qt.gtimg.cn",
                "errors": [], "as_of": null, "rows": 0, "symbols": 0, "last_success": null,
            }),
        };
        answer.send(response(200, body));
    });
    let sync = json!({
        "running": true, "phase": "quotes", "done": 0, "total": 7_000, "failed": 0,
        "last_error": null, "errors": [], "as_of": null, "rows": 0, "symbols": 0,
        "last_success": null,
    });
    let mut routes = api(vec![
        health(),
        (
            "POST /screener/query",
            404,
            json!({ "error": "还没有全市场数据" }),
        ),
        ("POST /screener/sync", 202, sync),
    ]);
    routes.push(at("GET /screener/status", status));
    let Fixture { mut app, .. } = connect_routes(routes);

    app.wait_for("id:tab-screener").unwrap();
    app.press("id:tab-screener").unwrap();
    app.wait_for("开始同步").unwrap();
    app.press("id:start-sync").unwrap();
    app.wait_for("读取最新行情").unwrap();

    // The sync stops without finishing: the reason and a way to retry show.
    app.wait_for_within("上次同步没有完成", Duration::from_secs(15))
        .unwrap();
    app.wait_for("行情源连不上：qt.gtimg.cn").unwrap();
    app.wait_for("id:start-sync").unwrap();
    app.press("id:start-sync").unwrap();
    app.wait_for_within("正在同步", Duration::from_secs(5))
        .unwrap();
}

#[test]
fn a_failed_query_shows_its_reason_and_retries() {
    let asked = Arc::new(AtomicUsize::new(0));
    let queries = asked.clone();
    let query = handler(move |_request, answer: StubReply| {
        if queries.fetch_add(1, Ordering::SeqCst) == 0 {
            answer.send(response(500, json!({ "error": "数据库读写失败" })));
        } else {
            answer.send(response(200, reply()));
        }
    });
    let mut routes = api(vec![health(), ("GET /screener/status", 200, status_json())]);
    routes.push(at("POST /screener/query", query));
    let Fixture { mut app, .. } = connect_routes(routes);

    app.wait_for("id:tab-screener").unwrap();
    app.press("id:tab-screener").unwrap();
    app.wait_for("读取失败").unwrap();
    app.wait_for("数据库读写失败").unwrap();
    app.press("id:retry-query").unwrap();
    app.wait_for("共 2 只").unwrap();
    app.wait_for("浦发银行").unwrap();
}

#[test]
fn no_match_and_more_than_a_hundred_each_say_so() {
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply_with(0, Vec::new())),
    ]);
    app.wait_for("id:tab-screener").unwrap();
    app.press("id:tab-screener").unwrap();
    app.wait_for("没有符合条件的").unwrap();
    assert!(app.screen().shows("放宽一个条件，或换一个快捷方案试试"));
    assert!(app.screen().shows("共 0 只"));
    assert!(app.screen().shows("2026-12-28"));
    assert!(!app.screen().shows("只显示前"));
    // The conditions are still at hand.
    app.press("id:preset-cheap").unwrap();
    app.wait_for("id:chip-pe").unwrap();
    assert_eq!(screens(&network).len(), 2);
}

#[test]
fn more_rows_than_show_are_counted() {
    let Fixture { mut app, .. } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        (
            "POST /screener/query",
            200,
            reply_with(
                123,
                vec![
                    row("sh600000", "浦发银行", 11.2, -0.88, Some(5.2)),
                    row("sh510300", "沪深300ETF", 4.182, 1.26, None),
                ],
            ),
        ),
    ]);
    app.wait_for("id:tab-screener").unwrap();
    app.press("id:tab-screener").unwrap();
    app.wait_for("共 123 只").unwrap();
    app.wait_for("只显示前 2 只，还有 121 只").unwrap();
}

#[test]
fn the_sync_is_followed_only_while_the_page_shows() {
    let polls = Arc::new(AtomicUsize::new(0));
    let counter = polls.clone();
    let status = handler(move |_request, answer: StubReply| {
        counter.fetch_add(1, Ordering::SeqCst);
        answer.send(response(
            200,
            json!({
                "running": true, "phase": "history", "done": 2_100, "total": 7_000,
                "failed": 0, "last_error": null, "errors": [],
                "as_of": null, "rows": 0, "symbols": 0, "last_success": null,
            }),
        ));
    });
    let mut routes = api(vec![
        health(),
        (
            "POST /screener/query",
            404,
            json!({ "error": "还没有全市场数据" }),
        ),
        ("GET /watchlist", 200, json!([])),
        (
            "GET /quotes?symbols=sh000001,sz399001,sh000300",
            200,
            json!([]),
        ),
    ]);
    routes.push(at("GET /screener/status", status));
    let Fixture { mut app, .. } = connect_routes(routes);

    app.wait_for("id:tab-screener").unwrap();
    app.press("id:tab-screener").unwrap();
    app.wait_for("正在同步").unwrap();
    let opened = polls.load(Ordering::SeqCst);
    app.wait(Duration::from_millis(2_500)).unwrap();
    let showing = polls.load(Ordering::SeqCst);
    assert!(showing > opened, "read again while the page shows");

    // Away from the page, nothing is asked.
    app.press("id:tab-market").unwrap();
    app.wait_for("搜索标的").unwrap();
    let away = polls.load(Ordering::SeqCst);
    app.wait(Duration::from_millis(2_500)).unwrap();
    assert_eq!(polls.load(Ordering::SeqCst), away);

    // Back on it, the sync is followed again.
    app.press("id:tab-screener").unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    assert!(polls.load(Ordering::SeqCst) > away);
}

#[test]
fn conditions_and_results_survive_changing_tabs() {
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        ("GET /screener/status", 200, status_json()),
        ("POST /screener/query", 200, reply()),
        ("GET /watchlist", 200, json!([])),
        (
            "GET /quotes?symbols=sh000001,sz399001,sh000300",
            200,
            json!([]),
        ),
    ]);
    open(&mut app);
    app.press("id:preset-cheap").unwrap();
    app.wait_for("id:chip-pe").unwrap();
    let asked = screens(&network).len();

    app.press("id:tab-market").unwrap();
    app.wait_for("搜索标的").unwrap();
    app.press("id:tab-screener").unwrap();
    app.wait_for("id:chip-pe").unwrap();
    app.wait_for("id:chip-pb").unwrap();
    app.wait_for("共 2 只").unwrap();
    // Back on the tab, the rows are those already read.
    assert_eq!(screens(&network).len(), asked);
}

#[test]
fn a_condition_added_again_replaces_the_old_one() {
    let mut routes = api(vec![health(), ("GET /screener/status", 200, status_json())]);
    routes.extend(api(vec![("POST /screener/query", 200, reply())]));
    let Fixture {
        mut app, network, ..
    } = connect_routes(routes);
    open(&mut app);
    for max in ["15", "20"] {
        app.press("id:add-condition").unwrap();
        app.press("id:metric-pe").unwrap();
        app.type_text("id:high", max).unwrap();
        app.press("id:save-condition").unwrap();
        app.wait_for(&format!("市盈率 ≤ {max}")).unwrap();
    }
    let last = screens(&network).pop().unwrap();
    assert_eq!(
        last["ranges"],
        json!([{ "metric": "pe", "min": null, "max": 20.0 }])
    );
}
