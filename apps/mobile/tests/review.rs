#[allow(dead_code)]
mod common;

use common::{connect, health};
use serde_json::json;

#[test]
fn switches_between_watchlist_financials_and_daily() {
    let mut online = health();
    online.2["briefing"] = json!(true);
    let data = |title: &str| {
        json!({"more":false,"status":"已同步","items":[{
            "id":1,"title":title,"body":"分析","published":"2026-12-28","symbol":"bj920001","important":true,"url":""
        }]})
    };
    let mut fixture = connect(vec![
        online,
        ("GET /reviews", 200, json!({"snapshot":null,"history":[]})),
        (
            "GET /briefing?kind=alerts",
            200,
            json!({"status":"","items":[],"more":false}),
        ),
        (
            "GET /briefing?kind=watch&term=&offset=0",
            200,
            data("自选测试公告"),
        ),
        (
            "GET /briefing?kind=financial&term=&offset=0",
            200,
            data("测试三季报"),
        ),
        (
            "GET /briefing?kind=daily&term=&offset=0",
            200,
            data("测试晚报"),
        ),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:tab-review").unwrap();
    app.press("id:tab-review").unwrap();
    for (tab, expected) in [
        ("公告", "自选测试公告"),
        ("财报", "测试三季报"),
        ("晚报", "测试晚报"),
    ] {
        app.wait_for(tab).unwrap();
        app.press(tab).unwrap();
        app.wait_for(expected).unwrap();
        if tab == "财报" {
            app.press(expected).unwrap();
            app.press(expected).unwrap();
            app.wait_for("id:back").unwrap();
            app.wait_for("bj920001").unwrap();
            app.press("id:back").unwrap();
            app.wait_for(expected).unwrap();
        }
    }
}

#[test]
fn watch_and_signal_rows_return_to_the_same_review() {
    let snapshot = json!({
        "date":"2026-12-28", "stocks":{"up":2,"down":4,"flat":1,"amount_yi":55.0},
        "etfs":{"up":1,"down":0,"flat":0,"amount_yi":12.0},
        "watch":[{"symbol":"sh600000","name":"浦发银行","price":10.0,"change":1.0}],
        "missing":[], "buys":1, "sells":0,
        "signals":[{"symbol":"sz000001","strategy":"测试策略","version":1,"minutes":5,
            "time":"10:05:00","side":"buy","price":11.0,"to_close_pct":2.0}]
    });
    let mut fixture = connect(vec![
        health(),
        ("GET /reviews", 200, json!({"snapshot":snapshot,"history":[]})),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:tab-review").unwrap();
    app.press("id:tab-review").unwrap();
    for (row, symbol) in [("浦发银行", "sh600000"), ("测试策略 · 第 1 版 · 5 分钟", "sz000001")] {
        app.wait_for(row).unwrap();
        app.press(row).unwrap();
        app.press(row).unwrap();
        app.wait_for("id:back").unwrap();
        app.wait_for(symbol).unwrap();
        app.press("id:back").unwrap();
        app.wait_for(row).unwrap();
    }
}

#[test]
fn review_uses_the_preview_date_and_can_be_reopened() {
    let snapshot = json!({
        "date":"2026-12-28", "stocks":{"up":2,"down":4,"flat":1,"amount_yi":55.0},
        "etfs":{"up":1,"down":0,"flat":0,"amount_yi":12.0},
        "watch":[], "missing":[], "buys":0, "sells":0, "signals":[]
    });
    let info = json!({"id":2,"date":"2026-12-28","model":"test-model","status":"done"});
    let review = json!({"info":info,"snapshot":snapshot,"report":{
        "market":"下跌家数较多", "watchlist":"没有自选", "signals":"没有信号", "risks":"样本有限", "next_session":"观察上涨占比"
    }});
    let mut fixture = connect(vec![
        health(),
        (
            "GET /reviews",
            200,
            json!({"snapshot":snapshot,"history":[]}),
        ),
        ("POST /reviews", 202, review.clone()),
        ("GET /reviews/2", 200, review),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:tab-review").unwrap();
    app.press("id:tab-review").unwrap();
    app.wait_for("2026-12-28 · 收盘快照").unwrap();
    app.press("生成 AI 复盘").unwrap();
    app.wait_for("观察上涨占比").unwrap();
    app.press("历史").unwrap();
    app.wait_for("id:review-2").unwrap();
    app.press("id:review-2").unwrap();
    app.wait_for("下跌家数较多").unwrap();
}
