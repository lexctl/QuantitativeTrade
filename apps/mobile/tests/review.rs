#[allow(dead_code)]
mod common;

use common::{connect, health};
use serde_json::json;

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
