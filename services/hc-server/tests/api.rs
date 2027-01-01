use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, Request, StatusCode},
    routing::{get, post},
};
use chrono::{Days, NaiveDate};
use hc_server::{
    ai::Model,
    api::Services,
    auth::MAX_FAILURES,
    market::{Market, Urls},
    store::Store,
    sync::Syncer,
};
use http_body_util::BodyExt;
use quant_core::template;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "test-token-test-token-test-token-0";

/// Stands in for the market sources and the model.
#[derive(Default)]
struct Upstream {
    quote_requests: Mutex<Vec<String>>,
    /// The model's next replies, in order.
    replies: Mutex<Vec<String>>,
    /// What the model was sent.
    prompts: Mutex<Vec<Value>>,
    market_requests: Mutex<usize>,
}

async fn market_bars(
    State(upstream): State<Arc<Upstream>>,
    Query(params): Query<HashMap<String, String>>,
) -> Json<Value> {
    *upstream.market_requests.lock().unwrap() += 1;
    if params["scale"] != "240" {
        return Json(json!(["2024-05-31 15:00:00", "2024-06-03 10:30:00", "2024-06-03 11:30:00"].map(|day| json!({
            "day":day, "open":"4.001", "high":"4.1", "low":"3.98", "close":"4.002", "volume":params["scale"]
        }))));
    }
    let first = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let rows = (0..300u64).map(|i| {
        let close = 4.0 + (i as f64 / 9.0).sin() * 0.5;
        json!({
            "day": (first + Days::new(i)).to_string(),
            "open": format!("{close:.3}"),
            "high": format!("{:.3}", close + 0.01),
            "low": format!("{:.3}", close - 0.01),
            "close": format!("{close:.3}"),
            "volume": "1000000",
        })
    });
    Json(rows.collect())
}

async fn chat(State(upstream): State<Arc<Upstream>>, Json(body): Json<Value>) -> Json<Value> {
    upstream.prompts.lock().unwrap().push(body);
    let reply = upstream.replies.lock().unwrap().remove(0);
    Json(json!({ "choices": [{ "message": { "role": "assistant", "content": reply } }] }))
}

#[tokio::test]
async fn responses_stream_drafts_a_valid_strategy() {
    let upstream = Arc::new(Upstream::default());
    let router = Router::new().route("/v1/responses", post(|State(upstream): State<Arc<Upstream>>, Json(body): Json<Value>| async move {
        upstream.prompts.lock().unwrap().push(body);
        let delta = json!({"type":"response.output_text.delta", "delta": dual_ma().to_string()});
        let done = json!({"type":"response.completed","response":{"status":"completed"}});
        format!("event: response.output_text.delta\ndata: {delta}\n\ndata: {done}\n\n")
    })).with_state(upstream.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let model = Model::new(&base, "gpt-6.2-sol", None).unwrap();
    let draft = model.draft("sh510300", "双均线", None).await;
    assert_eq!(draft.result.unwrap().symbol, "sh510300");
    let prompts = upstream.prompts.lock().unwrap();
    assert_eq!(prompts[0]["model"], "gpt-6.2-sol");
    assert_eq!(prompts[0]["input"][0]["role"], "user");
    assert!(prompts[0]["instructions"].is_string());
    assert_eq!(prompts[0]["store"], false);
}

#[tokio::test]
async fn anthropic_messages_drafts_a_valid_strategy() {
    async fn messages(headers: HeaderMap, Json(body): Json<Value>) -> Json<Value> {
        assert_eq!(headers["x-api-key"], "test-key");
        assert_eq!(headers["anthropic-version"], "2023-06-01");
        assert!(!headers.contains_key("authorization"));
        assert_eq!(body["model"], "test-claude");
        assert!(body["system"].is_string());
        assert_eq!(body["messages"][0]["role"], "user");
        assert!(body["max_tokens"].as_u64().unwrap() > 0);
        assert_eq!(body["stream"], false);
        Json(json!({"stop_reason":"end_turn", "content":[
            {"type":"thinking", "thinking":"ignored"},
            {"type":"text", "text":dual_ma().to_string()}
        ]}))
    }
    let router = Router::new().route("/v1/messages", post(messages));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let model = Model::new(&base, "test-claude", Some("test-key".to_owned()))
        .unwrap()
        .with_protocol(hc_ai::Protocol::Anthropic);
    let draft = model.draft("sh510300", "双均线", None).await;
    assert_eq!(draft.result.unwrap().symbol, "sh510300");
}

/// A line per symbol asked for, with the fields the server reads.
async fn quote_lines(State(source):State<Arc<Upstream>>,Path(query): Path<String>) -> String {
    source.quote_requests.lock().unwrap().push(query.clone());
    let line = |symbol: &str| {
        let mut fields = vec!["1"; 50];
        (fields[1], fields[30]) = ("ETF", "20261228161435");
        format!("v_{symbol}=\"{}\";\n", fields.join("~"))
    };
    query["q=".len()..].split(',').map(line).collect()
}

struct Fixture {
    store: Store,
    app: Router,
    upstream: Arc<Upstream>,
}

impl Fixture {
    async fn new(replies: &[String]) -> Self {
        let upstream = Arc::new(Upstream {
            replies: Mutex::new(replies.to_vec()),
            ..Upstream::default()
        });
        let factors = "var x={\"total\":2,\"data\":[{\"d\":\"2024-06-01\",\"f\":\"2\"},{\"d\":\"1900-01-01\",\"f\":\"1\"}]}\n";
        let search = r#"v_hint="sh~510300~沪深300ETF~hs300etf~ETF""#;
        let router = Router::new()
            .route(
                "/cn/api/json_v2.php/CN_MarketDataService.getKLineData",
                get(market_bars),
            )
            .route(
                "/realstock/company/{*file}",
                get(move || async move { factors }),
            )
            .route("/s3/", get(move || async move { search }))
            .route("/{quotes}", get(quote_lines))
            .route("/v1/chat/completions", post(chat))
            .route("/sentiment", get(|| async {
                r#"quotebridge_v6_time_48_883900_last({"48_883900":{"name":"昨日涨停表现","pre":"100","date":"20261229","data":"0930,101,0;1010,105,0;1500,102,0"}})"#
            }))
            .with_state(upstream.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let market = Market::new(Urls {
            sentiment: format!("{url}/sentiment"),
            bars: url.clone(),
            factors: url.clone(),
            search: url.clone(),
            quotes: url.clone(),
            list: url.clone(),
        })
        .unwrap();
        let model = (!replies.is_empty()).then(|| {
            Model::new(&format!("{url}/v1/"), "test-model", None)
                .unwrap()
                .with_protocol(hc_ai::Protocol::ChatCompletions)
        });
        let store = Store::in_memory().unwrap();
        let services = Services::new(store.clone(), market, model);
        Self {
            store,
            app: hc_server::app(TOKEN, services).unwrap(),
            upstream,
        }
    }

    async fn send(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.send(TOKEN, Method::GET, path, Value::Null).await
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.send(TOKEN, Method::POST, path, body).await
    }

    /// Asks the model and waits for the run to end.
    async fn draft(&self, body: Value) -> Value {
        let (status, run) = self.post("/api/v1/ai/drafts", body).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{run}");
        assert_eq!(run["status"], "running");
        for _ in 0..500 {
            let (_, run) = self.get(&format!("/api/v1/ai/drafts/{}", run["id"])).await;
            if run["status"] != "running" {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the run did not end");
    }
}

fn dual_ma() -> Value {
    serde_json::to_value(template::dual_ma("sh510300")).unwrap()
}

#[tokio::test]
async fn watchlist_keeps_ths_indices_in_groups_and_quotes_them_in_order() {
    let fixture = Fixture::new(&[]).await;
    let path = "/api/v1/watchlist/groups";
    let symbols = json!(["883900", "sh600519"]);
    fixture.post(path, json!({"action":"create","name":"关注"})).await;
    let edit = json!({"action":"add", "group":"关注", "symbols":symbols});
    assert_eq!(fixture.post(path, edit).await.1["groups"]["关注"], symbols);
    assert_eq!(fixture.get("/api/v1/watchlist").await.1, symbols);
    let (status, rows) = fixture.get("/api/v1/quotes?symbols=883900,sh600519").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rows[0]["symbol"], "883900");
    assert_eq!(rows[0]["price"], 102.0);
    assert_eq!(rows[0]["change_pct"], 2.0);
    assert_eq!(rows[1]["symbol"], "sh600519");
    let remove = json!({"action":"unwatch","symbols":["883900"]});
    assert_eq!(fixture.post(path, remove).await.1["groups"]["关注"], json!(["sh600519"]));
    let put = |list: Value| fixture.send(TOKEN, Method::PUT, "/api/v1/watchlist", list);
    assert_eq!(put(json!(["883958"])).await.1, json!(["883958"]));
    assert_eq!(put(json!(["88abcd"])).await.0, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn unwatch_removes_only_selected_symbols_from_every_group() {
    let fixture = Fixture::new(&[]).await;
    let path = "/api/v1/watchlist/groups";
    for name in ["关注", "银行"] {
        fixture
            .post(path, json!({"action":"create","name":name}))
            .await;
        fixture
            .post(
                path,
                json!({"action":"add","group":name,"symbols":["sh600000","sz000001","sh510300"]}),
            )
            .await;
    }
    let remove = json!({"action":"unwatch","symbols":["sh600000","sh510300"]});
    let expected =
        json!({"symbols":["sz000001"],"groups":{"关注":["sz000001"],"银行":["sz000001"]}});
    assert_eq!(fixture.post(path, remove.clone()).await.1, expected);
    assert_eq!(fixture.post(path, remove).await.1, expected);
    assert_eq!(fixture.get(path).await.1, expected);
    fixture
        .post(path, json!({"action":"unwatch","symbols":["sz000001"]}))
        .await;
    assert_eq!(
        fixture.get(path).await.1,
        json!({"symbols":[],"groups":{"关注":[],"银行":[]}})
    );
}

#[tokio::test]
async fn watch_analysis_uses_all_symbols_and_the_custom_prompt() {
    let fixture = Fixture::new(&["<think>内部</think>强弱分析".into()]).await;
    let path = "/api/v1/watchlist/analysis";
    let body = json!({"prompt":"按换手率比较"});
    assert_eq!(
        fixture.post(path, body.clone()).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let symbols = ["sh600000".to_string(), "sz000001".to_string()];
    fixture.store.set_watchlist(&symbols).unwrap();
    for prompt in [" ".to_owned(), "字".repeat(2001)] {
        assert_eq!(
            fixture.post(path, json!({"prompt":prompt})).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let (status, run) = fixture.post(path, body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{run}");
    assert_eq!(run["symbols"], json!(symbols));
    fixture.store.set_watchlist(&[]).unwrap();
    for _ in 0..500 {
        let (_, result) = fixture.get(&format!("{path}/{}", run["id"])).await;
        assert!(result["error"].is_null(), "{result}");
        if !result["report"].is_null() {
            assert_eq!(result["report"], "强弱分析");
            let prompts = fixture.upstream.prompts.lock().unwrap();
            let content = prompts[0]["messages"][1]["content"].as_str().unwrap();
            for expected in [
                "按换手率比较",
                "sh600000",
                "sz000001",
                "成交额",
                "2026-12-28",
            ] {
                assert!(content.contains(expected), "{content}");
            }
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("watch analysis did not finish");
}

#[tokio::test]
async fn watch_groups_are_atomic_and_legacy_removal_prunes_members() {
    let fixture = Fixture::new(&[]).await;
    let path="/api/v1/watchlist/groups";
    let edit=|body|fixture.post(path,body);
    assert_eq!(edit(json!({"action":"create","name":"候选"})).await.0,StatusCode::OK);
    let add=json!({"action":"add","symbols":["sh600000","sh600000","sz000001"],"group":"候选"});
    let first=edit(add.clone()).await.1;
    assert_eq!(edit(add).await.1,first);
    assert_eq!(first["symbols"],json!(["sh600000","sz000001"]));
    assert_eq!(edit(json!({"action":"add","symbols":["sh600001"],"group":"失效"})).await.0,StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(fixture.get(path).await.1,first);
    edit(json!({"action":"rename","name":"候选","next":"持仓"})).await;
    fixture.store.set_watchlist(&["sh600000".into()]).unwrap();
    assert_eq!(fixture.get(path).await.1["groups"]["持仓"],json!(["sh600000"]));
    assert_eq!(edit(json!({"action":"delete","name":"持仓"})).await.1,json!({"symbols":["sh600000"],"groups":{}}));
}

#[tokio::test]
async fn sentiment_changes_are_previewed_before_applying() {
    let next =
        json!({"day":5,"since_open":10,"momentum":20,"drawdown":8,"thresholds":[30,45,70,80]});
    let fixture = Fixture::new(&[json!({"rules":next,"reason":"提高回撤扣分"}).to_string()]).await;
    let rules = "/api/v1/screener/sentiment/rules";
    let edits = "/api/v1/screener/sentiment/edits";
    let (_, current) = fixture.get(rules).await;
    let (status, task) = fixture
        .post(edits, json!({"request":"回撤系数改为8，强势起点70"}))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let job = format!("{edits}/{}", task["id"]);
    let edit = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (_, edit) = fixture.get(&job).await;
            if !edit["proposal"].is_null() || !edit["error"].is_null() {
                break edit;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(edit["proposal"]["rules"], next);
    assert_eq!(fixture.get(rules).await.1, current);
    let update = json!({"current":current,"next":next});
    assert_eq!(fixture.post(rules, update).await.1, next);
    assert_eq!(fixture.get(rules).await.1, next);
    assert_eq!(
        fixture
            .post(rules, json!({"current":current,"next":current}))
            .await
            .0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn screen_drafts_correct_bad_ranges_and_count_on_the_snapshot() {
    let mut proposal = json!({
        "name":"动量","analysis":"关注流动性","risk":"短期波动","kind":"stock",
        "ranges":[{"metric":"amount","min":500000000}],"sort":"amount","ascending":false
    });
    let valid = proposal.to_string();
    proposal["ranges"][0]["max"] = json!(1);
    let fixture =
        Fixture::new(&[proposal.to_string(), format!("<think>{{}}</think>{valid}")]).await;
    let path = "/api/v1/screener/drafts";
    let input = json!({"request":"成交额至少5亿"});
    assert_eq!(
        fixture.post(path, input.clone()).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let rows = [("sh600000", 5e8), ("sh600001", 1e8), ("sh510300", 1e9)].map(|(symbol, amount)| {
        serde_json::from_value(
            json!({"symbol":symbol,"name":"测试","amount":amount,"days":100,"price":10,"change":1}),
        )
        .unwrap()
    });
    fixture
        .store
        .publish_screen("2026-12-29".parse().unwrap(), &rows)
        .unwrap();
    let (status, task) = fixture.post(path, input).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let job = format!("{path}/{}", task["id"]);
    let draft = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (_, draft) = fixture.get(&job).await;
            if draft["status"] != "running" {
                break draft;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(draft["plan"]["matches"], 1, "{draft}");
    assert_eq!(draft["plan"]["screen"]["include_risky"], false);
    assert_eq!(fixture.get(path).await.1, json!([]));
    fixture.post(&job, json!({"saved":true})).await;
    assert_eq!(fixture.get(path).await.1[0]["plan"], draft["plan"]);
    fixture.post(&job, json!({"saved":false})).await;
    assert_eq!(fixture.get(path).await.1, json!([]));
    let prompts = fixture.upstream.prompts.lock().unwrap();
    assert_eq!(prompts.len(), 2);
    let stats: Value =
        serde_json::from_str(prompts[0]["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(stats["stock"]["count"], 2);
    assert_eq!(stats["etf"]["count"], 1);
    assert_eq!(stats["ths_883900"]["change_pct"], 2.0);
    assert_eq!(stats["ths_883900"]["from_0930_pct"], 0.99);
    assert_eq!(stats["ths_883900"]["from_high_pct"], -2.86);
}

#[tokio::test]
async fn ai_reviews_use_the_published_snapshot_and_retain_their_inputs() {
    use quant_core::screener::{ScreenRow, Technicals};
    let analysis = json!({"market":"市场", "watchlist":"自选", "signals":"信号", "risks":"风险", "next_session":"明日观察"});
    let fixture = Fixture::new(&[analysis.to_string(), "{}".into()]).await;
    let request = json!({"date":"2026-12-28"});
    assert_eq!(
        fixture.post("/api/v1/reviews", request.clone()).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let row = ScreenRow {
        symbol: "sh510300".into(),
        name: "沪深300ETF".into(),
        price: 4.0,
        change: 1.2,
        amount: 1e8,
        turnover: None,
        pe: None,
        pb: None,
        market_cap: None,
        technicals: Technicals::default(),
        days: 10,
    };
    fixture
        .store
        .publish_screen("2026-12-28".parse().unwrap(), &[row])
        .unwrap();
    fixture.store.set_watchlist(&["sh510300".into()]).unwrap();
    let (_, page) = fixture.get("/api/v1/reviews").await;
    assert_eq!(page["snapshot"]["etfs"]["up"], 1);
    assert_eq!(page["snapshot"]["etfs"]["amount_yi"], 1.0);
    assert_eq!(
        fixture
            .post("/api/v1/reviews", json!({"date":"2026-12-27"}))
            .await
            .0,
        StatusCode::CONFLICT
    );
    for expected in ["done", "failed"] {
        let (status, run) = fixture.post("/api/v1/reviews", request.clone()).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{run}");
        let path = format!("/api/v1/reviews/{}", run["info"]["id"]);
        fixture.store.set_watchlist(&[]).unwrap();
        let mut result = run;
        for _ in 0..100 {
            result = fixture.get(&path).await.1;
            if result["info"]["status"] != "running" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(result["info"]["status"], expected, "{result}");
        if expected == "done" {
            assert_eq!(result["report"], analysis);
            assert_eq!(result["snapshot"], page["snapshot"]);
        } else {
            assert!(result["error"].is_string());
        }
    }
    assert_eq!(
        fixture.get("/api/v1/reviews").await.1["history"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn deleting_a_strategy_retires_its_id_and_monitor() {
    let fixture = Fixture::new(&[]).await;
    let create = json!({"spec":dual_ma()});
    let setting = json!({"strategy_id":1,"version":1,"minutes":5});
    fixture.post("/api/v1/strategies", create.clone()).await;
    let (_, inbox) = fixture.post("/api/v1/alerts", setting.clone()).await;
    assert_eq!(inbox["monitors"][0]["strategy_id"], 1);
    let delete = || fixture.send(TOKEN, Method::DELETE, "/api/v1/strategies/1", Value::Null);
    assert_eq!(delete().await, (StatusCode::OK, json!(1)));
    assert_eq!(delete().await.0, StatusCode::NOT_FOUND);
    assert_eq!(fixture.get("/api/v1/strategies").await.1, json!([]));
    assert_eq!(fixture.get("/api/v1/alerts").await.1["monitors"], json!([]));
    assert_ne!(
        fixture.post("/api/v1/alerts", setting).await.0,
        StatusCode::OK
    );
    assert_eq!(
        fixture
            .post("/api/v1/strategies", json!({"id":1,"spec":dual_ma()}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(fixture.post("/api/v1/strategies", create).await.1["id"], 2);
}

#[tokio::test]
async fn every_route_needs_the_token() {
    let fixture = Fixture::new(&[]).await;
    for path in ["/api/v1/health", "/api/v1/strategies", "/nothing"] {
        let (status, _) = fixture.send("wrong", Method::GET, path, Value::Null).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
    let (status, health) = fixture.get("/api/v1/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["service"], "hc-server");
    assert_eq!(health["model"], Value::Null);
}

#[tokio::test]
async fn limits_wrong_tokens_but_never_the_right_one() {
    let fixture = Fixture::new(&[]).await;
    let wrong = || fixture.send("wrong", Method::GET, "/api/v1/health", Value::Null);
    for _ in 0..MAX_FAILURES {
        assert_eq!(wrong().await.0, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(wrong().await.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(fixture.get("/api/v1/health").await.0, StatusCode::OK);
}

#[tokio::test]
async fn refuses_a_short_token() {
    let market = Market::new(Urls::default()).unwrap();
    let services = Services::new(Store::in_memory().unwrap(), market, None);
    assert!(hc_server::app("short", services).is_err());
}

#[tokio::test]
async fn finds_instruments_and_templates() {
    let fixture = Fixture::new(&[]).await;
    let (_, found) = fixture.get("/api/v1/instruments?q=510300").await;
    assert_eq!(
        found,
        json!([{ "symbol": "sh510300", "name": "沪深300ETF" }])
    );
    let (_, templates) = fixture.get("/api/v1/templates?symbol=sh510300").await;
    assert_eq!(templates.as_array().unwrap().len(), 4);
    let (_, stocks) = fixture.get("/api/v1/templates?symbol=sh603926").await;
    assert!(
        stocks
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["spec"]["name"] == "强势反包")
    );
    let (status, _) = fixture.get("/api/v1/templates?symbol=510300").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn backtests_and_fetches_the_market_once() {
    let fixture = Fixture::new(&[]).await;
    let request = json!({ "spec": dual_ma(), "start": "2024-03-01" });
    let (status, first) = fixture.post("/api/v1/backtests", request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["metrics"]["start"], "2024-03-01");
    assert_eq!(first["as_of"], "2024-10-26");
    assert_eq!(first["stale"], false);
    assert!(!first["trades"].as_array().unwrap().is_empty());
    let (_, second) = fixture.post("/api/v1/backtests", request).await;
    assert_eq!(first, second);
    assert_eq!(*fixture.upstream.market_requests.lock().unwrap(), 1);
}

#[tokio::test]
async fn an_invalid_strategy_is_not_run_or_saved() {
    let fixture = Fixture::new(&[]).await;
    let mut spec = dual_ma();
    spec["position"]["max"] = json!(5);
    for path in ["/api/v1/backtests", "/api/v1/strategies"] {
        let (status, body) = fixture.post(path, json!({ "spec": spec })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(body["error"].as_str().unwrap().contains("position.max"));
    }
}

#[tokio::test]
async fn saving_again_adds_a_version() {
    let fixture = Fixture::new(&[]).await;
    let mut spec = dual_ma();
    let (_, first) = fixture
        .post("/api/v1/strategies", json!({ "spec": spec }))
        .await;
    assert_eq!((&first["id"], &first["version"]), (&json!(1), &json!(1)));
    spec["name"] = json!("改名");
    let (_, second) = fixture
        .post("/api/v1/strategies", json!({ "id": 1, "spec": spec }))
        .await;
    assert_eq!((&second["id"], &second["version"]), (&json!(1), &json!(2)));
    let (_, all) = fixture.get("/api/v1/strategies").await;
    assert_eq!(all.as_array().unwrap().len(), 1);
    assert_eq!(all[0]["spec"]["name"], "改名");
    let (status, _) = fixture
        .post("/api/v1/strategies", json!({ "id": 9, "spec": spec }))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_rejected_draft_is_corrected_and_not_saved() {
    let good = dual_ma().to_string();
    let bad = good.replacen("\"ma\"", "\"kdj\"", 1);
    let fixture = Fixture::new(&[bad, good]).await;
    let run = fixture
        .draft(json!({ "symbol": "sh600519", "request": "5 日均线上穿 20 日均线买入" }))
        .await;
    assert_eq!(run["status"], "done", "{run}");
    assert_eq!(run["spec"]["symbol"], "sh600519");
    assert_eq!(run["rules"][0], "买入：5 日收盘价均线 上穿 20 日收盘价均线");
    {
        let prompts = fixture.upstream.prompts.lock().unwrap();
        assert_eq!(prompts.len(), 2);
        let correction = prompts[1]["messages"][3]["content"].as_str().unwrap();
        assert!(correction.contains("kdj"), "{correction}");
    }
    let (_, saved) = fixture.get("/api/v1/strategies").await;
    assert_eq!(saved, json!([]));
}

#[tokio::test]
async fn a_change_sends_the_current_strategy() {
    let mut changed = dual_ma();
    changed["params"][0]["default"] = json!(10);
    let fixture = Fixture::new(&[changed.to_string()]).await;
    let run = fixture
        .draft(json!({
            "symbol": "sh510300",
            "request": "快线改成 10 日",
            "current": dual_ma(),
        }))
        .await;
    assert_eq!(run["spec"]["params"][0]["default"], 10.0);
    let prompts = fixture.upstream.prompts.lock().unwrap();
    let question = prompts[0]["messages"][1]["content"].as_str().unwrap();
    assert!(question.contains("现有策略") && question.contains("快线改成 10 日"));
}

#[tokio::test]
async fn drafts_fail_with_a_reason() {
    let bad = "不是 JSON".to_owned();
    let fixture = Fixture::new(&[bad.clone(), bad.clone(), bad]).await;
    let request = json!({ "symbol": "sh510300", "request": "随便" });
    let run = fixture.draft(request.clone()).await;
    assert_eq!(run["status"], "failed");
    assert!(run["error"].as_str().unwrap().contains("未通过校验"));
    assert_eq!(fixture.upstream.prompts.lock().unwrap().len(), 3);

    let fixture = Fixture::new(&[r#"{"unsupported":"缺少新闻数据"}"#.to_owned()]).await;
    let run = fixture.draft(request.clone()).await;
    assert_eq!(run["error"], "这个想法暂时无法实现：缺少新闻数据");

    let fixture = Fixture::new(&[]).await;
    let (status, _) = fixture.post("/api/v1/ai/drafts", request).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn concurrent_quotes_share_the_same_symbol() {
    let fixture=Fixture::new(&[]).await;
    let first=fixture.get("/api/v1/quotes?symbols=sh600519,sz000001");
    let second=fixture.get("/api/v1/quotes?symbols=sz000001,sh600519");
    let ((_,left),(_,right))=tokio::join!(first,second);
    assert_eq!(left[0]["symbol"],"sh600519");
    assert_eq!(right[0]["symbol"],"sz000001");
    assert_eq!(left[0],right[1]);
    let (_,partial)=fixture.get("/api/v1/quotes?symbols=sh600519,sz000002").await;
    assert_eq!(partial[0],left[0]);
    let requests=fixture.upstream.quote_requests.lock().unwrap();
    assert_eq!(requests.iter().filter(|query|query.contains("sh600519")).count(),1);
    assert!(requests.iter().any(|query|query=="q=sz000002"));
}

#[tokio::test]
async fn quotes_come_in_the_order_asked_for() {
    let fixture = Fixture::new(&[]).await;
    let (status, quotes) = fixture
        .get("/api/v1/quotes?symbols=sh600519,sh510300")
        .await;
    assert_eq!(status, StatusCode::OK, "{quotes}");
    assert_eq!(quotes[0]["symbol"], "sh600519");
    assert_eq!(quotes[1]["symbol"], "sh510300");
    let (status, _) = fixture.get("/api/v1/quotes?symbols=sh600519,x/../y").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn beijing_quotes_and_charts_are_read_only() {
    let fixture = Fixture::new(&[]).await;
    let (status, quotes) = fixture.get("/api/v1/quotes?symbols=bj920000").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(quotes[0]["symbol"], "bj920000");
    assert_eq!(fixture.get("/api/v1/charts/bj920000").await.0, StatusCode::OK);
    assert_eq!(fixture.get("/api/v1/quotes?symbols=bj92abcd").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = fixture.send(TOKEN, Method::PUT, "/api/v1/watchlist", json!(["bj920000"])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_watchlist_keeps_its_order_and_can_be_emptied() {
    let fixture = Fixture::new(&[]).await;
    let put = |list: Value| fixture.send(TOKEN, Method::PUT, "/api/v1/watchlist", list);
    let list = json!(["sh600519", "sh510300"]);
    assert_eq!(put(list.clone()).await, (StatusCode::OK, list.clone()));
    assert_eq!(fixture.get("/api/v1/watchlist").await.1, list);
    assert_eq!(
        put(json!(["600519"])).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(put(json!([])).await, (StatusCode::OK, json!([])));
}

#[tokio::test]
async fn minute_charts_and_monitor_settings_follow_the_selected_period() {
    let fixture = Fixture::new(&[]).await;
    for period in [1, 5, 15, 30, 60] {
        let (status, chart) = fixture
            .get(&format!(
                "/api/v1/charts/sh510300?minutes={period}&adjusted=true"
            ))
            .await;
        assert_eq!(status, StatusCode::OK, "{chart}");
        assert_eq!(chart["times"], json!(["15:00:00", "10:30:00", "11:30:00"]));
        assert_eq!(chart["volume"][1], period);
        assert_eq!(chart["close"], json!([2.001, 4.002, 4.002]));
    }
    assert_eq!(
        fixture.get("/api/v1/charts/sh510300?minutes=2").await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    fixture
        .post("/api/v1/strategies", json!({"spec":dual_ma()}))
        .await;
    let setting = |minutes| json!({"strategy_id":1,"version":1,"minutes":minutes});
    let (_, inbox) = fixture.post("/api/v1/alerts", setting(5)).await;
    assert_eq!(inbox["monitors"][0]["minutes"], 5, "{inbox}");
    assert_eq!(
        fixture.post("/api/v1/alerts", setting(3)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        fixture.post("/api/v1/alerts", setting(0)).await.1["monitors"],
        json!([])
    );
}

#[tokio::test]
async fn an_adjusted_chart_ends_at_the_real_price() {
    let fixture = Fixture::new(&[]).await;
    let (status, raw) = fixture.get("/api/v1/charts/sh510300").await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    assert_eq!(raw["dates"].as_array().unwrap().len(), 300);
    let (_, adjusted) = fixture.get("/api/v1/charts/sh510300?adjusted=true").await;
    // The fixture halves the price scale halfway through.
    assert_eq!(adjusted["close"][299], raw["close"][299]);
    let ratio = adjusted["close"][0].as_f64().unwrap() / raw["close"][0].as_f64().unwrap();
    assert!((ratio - 0.5).abs() < 1e-3, "{ratio}");
}

/// The fake market behind the screener tests: five securities whose bars end
/// on 2025-02-28 and whose quotes are of 2025-03-03, so the daily update
/// appends one bar whenever the tests run.
struct Listed {
    symbol: &'static str,
    name: &'static str,
    etf: bool,
    base: f64,
    shares: i64,
    pe: f64,
}

const LISTED: [Listed; 5] = [
    Listed {
        symbol: "sh600519",
        name: "贵州茅台",
        etf: false,
        base: 1500.0,
        shares: 2_000_000,
        pe: 20.0,
    },
    Listed {
        symbol: "sh688981",
        name: "中芯国际",
        etf: false,
        base: 100.0,
        shares: 36_000_000,
        pe: 50.0,
    },
    Listed {
        symbol: "sz002507",
        name: "涪陵榨菜",
        etf: false,
        base: 12.0,
        shares: 8_000_000,
        pe: 10.0,
    },
    Listed {
        symbol: "sh510300",
        name: "沪深300ETF",
        etf: true,
        base: 4.0,
        shares: 70_000_000,
        pe: 0.0,
    },
    Listed {
        symbol: "sz159922",
        name: "中证500ETF",
        etf: true,
        base: 2.5,
        shares: 29_000_000,
        pe: 0.0,
    },
];

fn yuan(milli: i64) -> String {
    format!("{}.{:03}", milli / 1000, milli % 1000)
}

fn listed_bars(base: f64) -> Vec<quant_core::bar::Bar> {
    let last = NaiveDate::from_ymd_opt(2025, 2, 28).unwrap();
    let mut bars = Vec::new();
    let mut previous = (base * 1000.0).round() as i64;
    for i in 0..120u64 {
        let wave = (i as f64 * 0.17).sin() * 120.0;
        let close = (base * 1000.0).round() as i64 + wave.round() as i64;
        bars.push(quant_core::bar::Bar {
            date: last - Days::new(119 - i),
            open: previous,
            high: previous.max(close) + 15,
            low: previous.min(close) - 15,
            close,
            volume: 1_000_000 + i as i64 * 1_000,
        });
        previous = close;
    }
    bars
}

struct SyncData {
    bars: HashMap<String, Vec<quant_core::bar::Bar>>,
    lines: HashMap<String, String>,
}

impl SyncData {
    fn new() -> Self {
        let mut bars = HashMap::new();
        let mut lines = HashMap::new();
        for listed in LISTED {
            let series = listed_bars(listed.base);
            let previous = series.last().unwrap().close;
            let price = previous + 10;
            let open = previous;
            let high = open.max(price) + 10;
            let low = open.min(price) - 10;
            let volume = listed.shares;
            // Tencent reports lots except on the STAR market.
            let reported = if listed.symbol.starts_with("sh68") {
                volume
            } else {
                volume / 100
            };
            let amount = price as f64 / 1000.0 * volume as f64;
            let change = (price as f64 / previous as f64 - 1.0) * 100.0;
            let mut fields = vec![String::new(); 50];
            fields[0] = "1".to_owned();
            fields[1] = listed.name.to_owned();
            fields[3] = yuan(price);
            fields[4] = yuan(previous);
            fields[5] = yuan(open);
            fields[6] = reported.to_string();
            fields[30] = "20250303150000".to_owned();
            fields[32] = format!("{change:.2}");
            fields[33] = yuan(high);
            fields[34] = yuan(low);
            fields[37] = format!("{:.2}", amount / 1e4);
            fields[38] = "1.50".to_owned();
            fields[39] = if listed.pe > 0.0 {
                format!("{:.2}", listed.pe)
            } else {
                String::new()
            };
            fields[45] = if listed.pe > 0.0 {
                "100.00".to_owned()
            } else {
                "10.00".to_owned()
            };
            fields[46] = if listed.pe > 0.0 {
                "2.00".to_owned()
            } else {
                "0.00".to_owned()
            };
            lines.insert(
                listed.symbol.to_owned(),
                format!("v_{}=\"{}\";\n", listed.symbol, fields.join("~")),
            );
            bars.insert(listed.symbol.to_owned(), series);
        }
        // The index has traded on the day of the quotes as well.
        let mut index = listed_bars(3300.0);
        let quoted = NaiveDate::from_ymd_opt(2025, 3, 3).unwrap();
        index.push(quant_core::bar::Bar {
            date: quoted,
            ..index.last().unwrap().clone()
        });
        bars.insert("sh000001".to_owned(), index);
        Self { bars, lines }
    }
}

async fn sync_count(Query(query): Query<HashMap<String, String>>) -> String {
    let etf = query["node"] == "etf_hq_fund";
    let listed = LISTED.iter().filter(|listed| listed.etf == etf).count();
    format!("\"{listed}\"")
}

async fn sync_list(Query(query): Query<HashMap<String, String>>) -> Vec<u8> {
    let mut rows = Vec::new();
    if query["page"] == "1" {
        let etf_node = query["node"] == "etf_hq_fund";
        if !etf_node {
            // Beijing listings are in the node too and must be left out.
            rows.push(json!({"symbol": "bj920000", "code": "920000", "name": "安徽凤凰"}));
        }
        for listed in LISTED.iter().filter(|listed| listed.etf == etf_node) {
            rows.push(json!({
                "symbol": listed.symbol,
                "code": &listed.symbol[2..],
                "name": listed.name,
            }));
        }
    }
    encoding_rs::GBK
        .encode(&Value::Array(rows).to_string())
        .0
        .into_owned()
}

async fn sync_bars(
    State(data): State<Arc<SyncData>>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let rows: Vec<Value> = data
        .bars
        .get(&query["symbol"])
        .map(|bars| {
            bars.iter()
                .map(|bar| {
                    json!({
                        "day": bar.date.to_string(),
                        "open": yuan(bar.open),
                        "high": yuan(bar.high),
                        "low": yuan(bar.low),
                        "close": yuan(bar.close),
                        "volume": bar.volume.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Json(Value::Array(rows))
}

async fn sync_factors() -> &'static str {
    "var x={\"total\":1,\"data\":[{\"d\":\"1900-01-01\",\"f\":\"1\",\"s\":\"1\",\"u\":\"0\"}]}\n"
}

async fn sync_quotes(State(data): State<Arc<SyncData>>, Path(query): Path<String>) -> Vec<u8> {
    let asked = &query["q=".len()..];
    let lines: String = asked
        .split(',')
        .filter_map(|symbol| data.lines.get(symbol))
        .cloned()
        .collect();
    // Tencent answers in GBK.
    encoding_rs::GBK.encode(&lines).0.into_owned()
}

struct SyncFixture {
    app: Router,
}

impl SyncFixture {
    async fn new() -> Self {
        let data = Arc::new(SyncData::new());
        let router = Router::new()
            .route(
                "/quotes_service/api/json_v2.php/Market_Center.getHQNodeStockCount",
                get(sync_count),
            )
            .route(
                "/quotes_service/api/json_v2.php/Market_Center.getHQNodeData",
                get(sync_list),
            )
            .route(
                "/cn/api/json_v2.php/CN_MarketDataService.getKLineData",
                get(sync_bars),
            )
            .route("/realstock/company/{*file}", get(sync_factors))
            .route("/{quotes}", get(sync_quotes))
            .with_state(data);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let market = Market::with_pause(
            Urls {
                sentiment: format!("{url}/sentiment"),
                bars: url.clone(),
                factors: url.clone(),
                search: url.clone(),
                quotes: url.clone(),
                list: url,
            },
            Duration::ZERO,
        )
        .unwrap();
        let store = Store::in_memory().unwrap();
        let sync = Syncer::new(store.clone(), Arc::new(market.clone()), Duration::ZERO);
        let services = Services::with_sync(store, market, sync, None);
        Self {
            app: hc_server::app(TOKEN, services).unwrap(),
        }
    }

    async fn request(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("Authorization", format!("Bearer {token}"));
        let body = match body {
            Some(body) => {
                builder = builder.header("Content-Type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = self
            .app
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.request(TOKEN, Method::POST, path, Some(body)).await
    }

    /// Starts a sync and waits until the background run ends.
    async fn sync(&self) -> Value {
        let (status, started) = self
            .request(TOKEN, Method::POST, "/api/v1/screener/sync", None)
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{started}");
        assert!(started.get("running").is_some(), "{started}");
        for _ in 0..1000 {
            let (_, status) = self
                .request(TOKEN, Method::GET, "/api/v1/screener/status", None)
                .await;
            if status["running"] == false {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the sync did not end");
    }
}

#[tokio::test]
async fn screener_query_needs_data_and_explains_bad_requests() {
    let fixture = SyncFixture::new().await;
    for (method, path) in [
        (Method::GET, "/api/v1/screener/status"),
        (Method::POST, "/api/v1/screener/query"),
        (Method::POST, "/api/v1/screener/sync"),
    ] {
        let (status, _) = fixture
            .request("wrong", method, path, Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }

    let (status, body) = fixture.post("/api/v1/screener/query", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body["error"].as_str().unwrap().contains("同步"), "{body}");

    let (status, body) = fixture
        .post("/api/v1/screener/query", json!({ "limit": 5, "bogus": 1 }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let error = body["error"].as_str().unwrap();
    assert!(
        error.contains("查询条件有误") && error.contains("bogus"),
        "{error}"
    );

    let (status, body) = fixture
        .post("/api/v1/screener/query", json!({ "kind": "bond" }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body["error"].as_str().unwrap().contains("查询条件有误"),
        "{body}"
    );

    let (status, body) = fixture
        .post(
            "/api/v1/screener/query",
            json!({ "ranges": [{ "metric": "pe", "operator": ">" }] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body["error"].as_str().unwrap().contains("查询条件有误"),
        "{body}"
    );

    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/screener/query")
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("Content-Type", "application/json")
        .body(Body::from("{"))
        .unwrap();
    let response = fixture.app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        body["error"].as_str().unwrap().contains("查询条件有误"),
        "{body}"
    );
}

#[tokio::test]
async fn screening_sync_backfills_then_queries_and_repeats_cleanly() {
    let fixture = SyncFixture::new().await;
    let status = fixture.sync().await;
    assert_eq!(status["failed"], 0, "{status}");
    assert_eq!(status["errors"], json!([]));
    assert_eq!(status["last_error"], Value::Null);
    assert_eq!(status["as_of"], "2025-03-03");
    assert_eq!(
        (&status["rows"], &status["symbols"]),
        (&json!(5), &json!(5))
    );
    assert!(status["last_success"].as_i64().unwrap() > 0);

    let (code, result) = fixture.post("/api/v1/screener/query", json!({})).await;
    assert_eq!(code, StatusCode::OK, "{result}");
    assert_eq!(result["as_of"], "2025-03-03");
    assert_eq!(result["total"], 5);
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    // Biggest amount first.
    let symbols: Vec<&str> = rows
        .iter()
        .map(|row| row["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(
        symbols,
        ["sh688981", "sh600519", "sh510300", "sz002507", "sz159922"]
    );
    for row in rows {
        assert_eq!(row["days"], 121, "{row}");
        for key in [
            "name",
            "price",
            "change",
            "amount",
            "ma20_gap",
            "ma60_gap",
            "return20",
            "return60",
            "rsi14",
            "volatility20",
            "drawdown",
        ] {
            assert!(row.get(key).is_some(), "{key} missing in {row}");
        }
    }
    let star = &rows[0];
    assert_eq!(star["name"], "中芯国际");
    assert_eq!(star["pe"], 50.0);
    assert_eq!(star["pb"], 2.0);
    let cap = star["market_cap"].as_f64().unwrap();
    assert!((cap - 1e10).abs() < 1.0, "{cap}");
    let etf = rows.iter().find(|row| row["symbol"] == "sh510300").unwrap();
    assert_eq!(etf["pe"], Value::Null);
    assert_eq!(etf["pb"], Value::Null);
    assert_eq!(etf["turnover"], 1.5);

    let (_, etfs) = fixture
        .post("/api/v1/screener/query", json!({ "kind": "etf" }))
        .await;
    assert_eq!(etfs["total"], 2);
    let (_, stocks) = fixture
        .post("/api/v1/screener/query", json!({ "kind": "stock" }))
        .await;
    assert_eq!(stocks["total"], 3);
    let (_, cheap) = fixture
        .post(
            "/api/v1/screener/query",
            json!({ "ranges": [{ "metric": "pe", "max": 15 }], "sort": "pe", "ascending": true }),
        )
        .await;
    let cheap: Vec<&str> = cheap["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(cheap, ["sz002507"]);
    let (_, top) = fixture
        .post(
            "/api/v1/screener/query",
            json!({ "sort": "ma20_gap", "ascending": true, "limit": 2 }),
        )
        .await;
    assert_eq!(top["total"], 5);
    let top_rows = top["rows"].as_array().unwrap();
    assert_eq!(top_rows.len(), 2);
    let first = top_rows[0]["ma20_gap"].as_f64().unwrap();
    let second = top_rows[1]["ma20_gap"].as_f64().unwrap();
    assert!(first <= second, "{first} {second}");
    let (_, none) = fixture
        .post(
            "/api/v1/screener/query",
            json!({ "ranges": [{ "metric": "amount", "min": 1e12 }] }),
        )
        .await;
    assert_eq!(none["total"], 0);
    assert_eq!(none["rows"], json!([]));

    // The same sync again appends nothing and leaves the rows as they are.
    let status = fixture.sync().await;
    assert_eq!(status["failed"], 0, "{status}");
    let (_, again) = fixture.post("/api/v1/screener/query", json!({})).await;
    assert_eq!(again, result);
}
