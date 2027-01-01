#[allow(dead_code)]
mod common;

use std::time::Duration;

use common::{Fixture, connect, health};
use quant_core::{strategy::explain, template};
use serde_json::{Value, json};

fn instruments() -> (&'static str, u16, Value) {
    (
        "GET /instruments?q=510300",
        200,
        json!([{ "symbol": "sh510300", "name": "沪深300ETF" }]),
    )
}

fn templates() -> (&'static str, u16, Value) {
    let list: Vec<Value> = template::all("sh510300")
        .into_iter()
        .map(|spec| {
            let rules = explain(&spec);
            json!({ "rules": rules, "spec": spec })
        })
        .collect();
    ("GET /templates?symbol=sh510300", 200, json!(list))
}

fn no_saved() -> (&'static str, u16, Value) {
    ("GET /strategies", 200, json!([]))
}

fn report() -> Value {
    json!({
        "rules": [],
        "as_of": "2026-12-28",
        "stale": false,
        "metrics": {
            "start": "2024-01-02", "end": "2026-12-28",
            "initial_cash": 100000.0, "final_equity": 112300.0,
            "total_return": 0.123, "benchmark_return": 0.2, "annualized_return": 0.04,
            "max_drawdown": 0.1, "sharpe": 0.5, "trades": 1, "wins": 1, "fees": 25.5,
            "holding": false,
        },
        "trades": [{
            "entry_date": "2024-03-01", "entry_price": 4.0,
            "exit_date": "2025-06-30", "exit_price": 4.5,
            "shares": 1000, "fees": 25.5, "profit": 478.0,
        }],
        "skipped": [],
        "equity": [
            { "date": "2024-01-02", "equity": 100000.0 },
            { "date": "2025-06-30", "equity": 106000.0 },
            { "date": "2026-12-28", "equity": 112300.0 },
        ],
    })
}

fn body(request: &nsh_core::element::HttpRequest) -> String {
    match &request.body {
        nsh_core::element::HttpBody::Bytes(bytes) => {
            String::from_utf8_lossy(bytes.as_slice()).into_owned()
        }
        _ => String::new(),
    }
}

#[test]
fn confirms_before_deleting_a_saved_strategy() {
    let mut fixture = connect(vec![
        health(),
        (
            "GET /strategies",
            200,
            json!([{"id":4,"version":1,"spec":template::macd("sh510300"),"created_at":2}]),
        ),
        ("DELETE /strategies/4", 200, json!(4)),
    ]);
    let app = &mut fixture.app;
    open_strategy_tab(app);
    app.wait_for("id:delete-4").unwrap();
    app.press("id:delete-4").unwrap();
    app.press("取消").unwrap();
    app.wait_for("id:saved-4").unwrap();
    app.press("id:delete-4").unwrap();
    app.press("确认删除").unwrap();
    app.wait_for("还没有保存的策略").unwrap();
    assert_eq!(
        fixture
            .network
            .requests()
            .iter()
            .filter(|request| request.method == "DELETE")
            .count(),
        1
    );
}

/// Tabs to the strategy page and waits for the saved list.
fn open_strategy_tab(app: &mut nsh_testing::Headless) {
    app.press("id:tab-strategy").unwrap();
    app.wait_for("我的策略").unwrap();
}

/// Starts a new strategy and chooses sh510300 by searching for it.
fn pick_510300(app: &mut nsh_testing::Headless) {
    app.press("新建策略").unwrap();
    app.wait_for("描述你的想法").unwrap();
    app.type_text("id:query", "510300").unwrap();
    app.press("搜索").unwrap();
    app.wait_for("sh510300").unwrap();
    app.press("sh510300").unwrap();
    app.wait_for("更换").unwrap();
}

#[test]
fn double_clicking_search_result_opens_market_without_selecting_it() {
    let mut fixture = connect(vec![health(), instruments(), templates(), no_saved()]);
    let app = &mut fixture.app;
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(app);
    app.press("新建策略").unwrap();
    app.type_text("id:query", "510300").unwrap();
    app.press("搜索").unwrap();
    app.wait_for("id:result-sh510300").unwrap();
    app.press("id:result-sh510300").unwrap();
    app.press("id:result-sh510300").unwrap();
    app.wait_for("返回").unwrap();
    app.wait_for("sh510300").unwrap();
    app.press("id:back").unwrap();
    app.wait_for("id:result-sh510300").unwrap();
}

#[test]
fn an_idea_becomes_a_backtested_and_saved_strategy() {
    let spec = template::dual_ma("sh510300");
    let rules = explain(&spec);
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        instruments(),
        templates(),
        no_saved(),
        (
            "POST /ai/drafts",
            202,
            json!({ "id": 7, "status": "running", "rules": [], "spec": null, "error": null }),
        ),
        (
            "GET /ai/drafts/7",
            200,
            json!({ "id": 7, "status": "done", "rules": rules, "spec": spec, "error": null }),
        ),
        ("POST /backtests", 200, report()),
        (
            "POST /strategies",
            200,
            json!({ "id": 3, "version": 1, "spec": spec, "created_at": 0 }),
        ),
    ]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    app.wait_for("还没有保存的策略").unwrap();

    pick_510300(&mut app);
    // Templates load once the security is chosen.
    app.wait_for("双均线").unwrap();
    app.type_text("id:idea", "均线上穿买入").unwrap();
    app.press("让 AI 生成策略").unwrap();

    // The strategy: name, security, rules as lines, parameters.
    app.wait_for(&rules[0]).unwrap();
    app.wait_for(&rules[1]).unwrap();
    app.wait_for("止损：不设").unwrap();
    app.wait_for("止盈：不设").unwrap();
    app.wait_for("仓位：最多 100%").unwrap();
    app.wait_for("沪深300ETF · sh510300").unwrap();
    app.wait_for("未保存").unwrap();
    app.wait_for("范围 2 – 60").unwrap();
    app.wait_for("起始资金（元）").unwrap();
    assert!(!app.shows("第 1 版"));
    assert!(!app.shows("查看回测结果"));

    // The result.
    app.press("运行回测").unwrap();
    app.wait_for("回测结果").unwrap();
    app.wait_for("+12.30%").unwrap();
    app.wait_for("+20.00%").unwrap();
    app.wait_for("-10.00%").unwrap();
    app.wait_for("0.50").unwrap();
    app.wait_for("1 笔").unwrap();
    app.wait_for("100%").unwrap();
    app.wait_for("¥25.50").unwrap();
    app.wait_for("共 1 笔").unwrap();
    app.wait_for("2024-03-01 → 2025-06-30").unwrap();
    app.wait_for("+478.00").unwrap();
    app.wait_for("双均线 · sh510300").unwrap();
    app.wait_for("2024-01-02 至 2026-12-28 · 起始资金 ¥100,000")
        .unwrap();
    app.wait_for("历史回测不代表未来收益。信号在次日开盘成交，已计入佣金、印花税和滑点。")
        .unwrap();

    // Back to the strategy, then save it.
    app.press("id:back").unwrap();
    app.wait_for("查看回测结果").unwrap();
    app.press("保存").unwrap();
    app.wait_for("已保存为第 1 版").unwrap();
    app.wait_for("第 1 版").unwrap();
    assert!(!app.shows("未保存"));

    // Back to where the strategy came from: the new screen, then the list.
    app.press("id:back").unwrap();
    app.wait_for("描述你的想法").unwrap();
    app.press("id:back").unwrap();
    app.wait_for("还没有保存的策略").unwrap();

    let posts: Vec<_> = network
        .requests()
        .into_iter()
        .filter(|request| request.method == "POST")
        .collect();
    assert_eq!(posts.len(), 3);
    assert!(posts[0].url.ends_with("/ai/drafts"));
    assert!(posts[1].url.ends_with("/backtests"));
    assert!(body(&posts[1]).contains("\"initial_cash\":100000.0"));
    assert!(posts[2].url.ends_with("/strategies"));
    assert!(body(&posts[2]).contains("\"id\":null"));
}

#[test]
fn asking_the_ai_to_change_a_saved_strategy_makes_it_unsaved_until_saved_again() {
    let spec = template::dual_ma("sh510300");
    let rules = explain(&spec);
    let mut changed = spec.clone();
    changed.position.stop_loss = Some(0.05);
    let changed_rules = explain(&changed);
    let Fixture {
        mut app, network, ..
    } = connect(vec![
        health(),
        (
            "GET /strategies",
            200,
            json!([{ "id": 3, "version": 1, "spec": spec, "created_at": 0 }]),
        ),
        (
            "POST /ai/drafts",
            202,
            json!({ "id": 8, "status": "running", "rules": [], "spec": null, "error": null }),
        ),
        (
            "GET /ai/drafts/8",
            200,
            json!({ "id": 8, "status": "done", "rules": changed_rules, "spec": changed, "error": null }),
        ),
        (
            "POST /strategies",
            200,
            json!({ "id": 3, "version": 2, "spec": changed, "created_at": 0 }),
        ),
    ]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    app.wait_for("sh510300 · 第 1 版").unwrap();
    app.press("双均线").unwrap();
    app.wait_for(&rules[0]).unwrap();
    app.wait_for("第 1 版").unwrap();
    app.wait_for("止损：不设").unwrap();
    assert!(!app.shows("未保存"));

    // Ask the AI for a change: the rules change and the strategy is unsaved.
    app.type_text("id:revise", "加 5% 止损").unwrap();
    app.press("请 AI 修改").unwrap();
    app.wait_for(&changed_rules[2]).unwrap();
    app.wait_for("未保存").unwrap();
    assert!(!app.shows("第 1 版"));
    assert!(!app.shows("止损：不设"));

    // Back asks first; staying keeps the change, leaving drops it.
    app.press("id:back").unwrap();
    app.wait_for("策略还没有保存").unwrap();
    app.press("继续编辑").unwrap();
    app.wait_for_gone("策略还没有保存", Duration::from_secs(2))
        .unwrap();
    app.wait_for(&changed_rules[2]).unwrap();
    app.press("id:back").unwrap();
    app.wait_for("策略还没有保存").unwrap();
    app.press("不保存，离开").unwrap();
    app.wait_for("新建策略").unwrap();

    // Opening the saved strategy again finds it unchanged.
    app.press("双均线").unwrap();
    app.wait_for("止损：不设").unwrap();
    assert!(!app.shows("未保存"));

    // The same change, saved this time: a new version.
    app.type_text("id:revise", "加 5% 止损").unwrap();
    app.press("请 AI 修改").unwrap();
    app.wait_for(&changed_rules[2]).unwrap();
    app.wait_for("未保存").unwrap();
    app.press("保存").unwrap();
    app.wait_for("已保存为第 2 版").unwrap();
    app.wait_for("第 2 版").unwrap();
    assert!(!app.shows("未保存"));

    // A saved strategy leaves without asking.
    app.press("id:back").unwrap();
    app.wait_for("新建策略").unwrap();
    assert!(!app.shows("策略还没有保存"));

    let posts: Vec<_> = network
        .requests()
        .into_iter()
        .filter(|request| request.method == "POST")
        .collect();
    let drafts: Vec<_> = posts
        .iter()
        .filter(|r| r.url.ends_with("/ai/drafts"))
        .collect();
    assert_eq!(drafts.len(), 2);
    assert!(body(drafts[0]).contains("\"current\":{"));
    assert!(body(drafts[0]).contains("\"version\":1"));
    assert!(body(drafts[0]).contains("\"request\":\"加 5% 止损\""));
    let saves: Vec<_> = posts
        .iter()
        .filter(|r| r.url.ends_with("/strategies"))
        .collect();
    assert_eq!(saves.len(), 1);
    assert!(body(saves[0]).contains("\"id\":3"));
    assert!(body(saves[0]).contains("\"stop_loss\":0.05"));
}

#[test]
fn a_draft_that_fails_shows_the_reason() {
    let Fixture { mut app, .. } = connect(vec![
        health(),
        instruments(),
        templates(),
        no_saved(),
        (
            "POST /ai/drafts",
            202,
            json!({ "id": 9, "status": "running", "rules": [], "spec": null, "error": null }),
        ),
        (
            "GET /ai/drafts/9",
            200,
            json!({
                "id": 9, "status": "failed", "rules": [], "spec": null,
                "error": "AI 模型返回 HTTP 500：额度不足",
            }),
        ),
    ]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    app.press("新建策略").unwrap();
    app.wait_for("描述你的想法").unwrap();

    // Before a security is chosen and an idea written, it says what is missing.
    app.press("让 AI 生成策略").unwrap();
    app.wait_for("请先选择标的").unwrap();
    app.type_text("id:query", "510300").unwrap();
    app.press("搜索").unwrap();
    app.wait_for("sh510300").unwrap();
    app.press("sh510300").unwrap();
    app.wait_for("更换").unwrap();
    app.press("让 AI 生成策略").unwrap();
    app.wait_for("请先写下你的想法").unwrap();

    app.type_text("id:idea", "均线上穿买入").unwrap();
    app.press("让 AI 生成策略").unwrap();
    app.wait_for("AI 模型返回 HTTP 500：额度不足").unwrap();
    // Still on the new screen, with the idea kept.
    app.wait_for("描述你的想法").unwrap();
    assert!(!app.shows("未保存"));
}

#[test]
fn a_draft_the_server_refuses_shows_why() {
    let Fixture { mut app, .. } = connect(vec![
        health(),
        instruments(),
        templates(),
        no_saved(),
        (
            "POST /ai/drafts",
            503,
            json!({ "error": "还没有配置 AI 模型" }),
        ),
    ]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    pick_510300(&mut app);
    app.type_text("id:idea", "均线上穿买入").unwrap();
    app.press("让 AI 生成策略").unwrap();
    app.wait_for("还没有配置 AI 模型").unwrap();
    app.wait_for("描述你的想法").unwrap();
}

#[test]
fn with_no_model_templates_lead_the_way() {
    let Fixture { mut app, .. } = connect(vec![
        (
            "GET /health",
            200,
            json!({ "service": "hc-server", "version": "0.1.0", "model": null }),
        ),
        instruments(),
        templates(),
        no_saved(),
    ]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    app.press("新建策略").unwrap();
    app.wait_for("服务端还没有配置 AI 模型").unwrap();
    assert!(!app.shows("让 AI 生成策略"));
    assert!(!app.shows("描述你的想法"));

    app.type_text("id:query", "510300").unwrap();
    app.press("搜索").unwrap();
    app.wait_for("sh510300").unwrap();
    app.press("sh510300").unwrap();
    app.wait_for("更换").unwrap();
    app.wait_for("通道突破").unwrap();
    app.press("通道突破").unwrap();
    app.wait_for("买入：收盘价 大于 截至昨日的 20 日最高收盘价")
        .unwrap();
    app.wait_for("止损：不设").unwrap();
    app.wait_for("范围 5 – 120").unwrap();

    // No AI on the strategy screen either, and it says where to set one up.
    assert!(!app.shows("请 AI 修改"));
    app.wait_for("服务端还没有配置 AI 模型，在电脑的管理端里配置后可以在这里修改。")
        .unwrap();
}

#[test]
fn templates_can_start_a_strategy() {
    let spec = template::breakout("sh510300");
    let rules = explain(&spec);
    let Fixture { mut app, .. } = connect(vec![health(), instruments(), templates(), no_saved()]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    pick_510300(&mut app);
    app.wait_for("通道突破").unwrap();
    app.wait_for("RSI 均值回归").unwrap();
    app.press("通道突破").unwrap();
    app.wait_for(&rules[0]).unwrap();
    app.wait_for(&rules[1]).unwrap();
    app.wait_for("沪深300ETF · sh510300").unwrap();
    app.wait_for("up").unwrap();
    app.wait_for("范围 3 – 120").unwrap();
    app.wait_for("未保存").unwrap();
}

#[test]
fn configures_a_price_watch_and_displays_price_alerts_separately() {
    let mut server = health();
    server.2["minute_alerts"] = json!(true);
    server.2["alert_push"] = json!(true);
    let mut fixture = connect(vec![
        server,
        (
            "GET /strategies",
            200,
            json!([{"id":4,"version":1,"spec":template::macd("sh510300"),"created_at":2}]),
        ),
        (
            "GET /alerts",
            200,
            json!({"monitors":[],"alerts":[{"id":5,"name":"MACD","symbol":"sh510300","version":1,"minutes":0,"side":"below","price":4.123,"end_time":"2026-12-25 09:55:00"}]}),
        ),
        (
            "POST /alerts/price",
            200,
            json!({"monitors":[],"alerts":[],"price_watches":[{"strategy_id":4,"version":1,"above":false,"target":3.8}]}),
        ),
    ]);
    let app = &mut fixture.app;
    app.wait_for("到价下限 · sh510300 · 4.123").unwrap();
    open_strategy_tab(app);
    app.press("id:saved-4").unwrap();
    app.wait_for("盘中价格预警").unwrap();
    app.press("跌到或低于").unwrap();
    app.type_text("id:target-price", "3.8").unwrap();
    app.press("设置预警").unwrap();
    app.wait_for("已开启 · 最新价 ≤ 3.8 元").unwrap();
    assert!(
        fixture
            .network
            .requests()
            .iter()
            .any(|request| body(request).contains("\"above\":false"))
    );
}

#[test]
fn minute_alerts_can_be_read_and_enabled_for_a_saved_version() {
    let mut server = health();
    server.2["minute_alerts"] = json!(true);
    let mut fixture = connect(vec![
        server,
        (
            "GET /strategies",
            200,
            json!([{"id":4,"version":1,"spec":template::macd("sh510300"),"created_at":2}]),
        ),
        (
            "GET /alerts",
            200,
            json!({"monitors":[],"alerts":[{"id":3,"name":"MACD","symbol":"sh510300","version":1,"minutes":5,"side":"buy","price":4.123,"end_time":"2026-12-25 09:55:00"}]}),
        ),
        (
            "POST /alerts/3/ack",
            200,
            json!({"monitors":[],"alerts":[]}),
        ),
        (
            "POST /alerts",
            200,
            json!({"monitors":[{"strategy_id":4,"version":1,"minutes":5}],"alerts":[]}),
        ),
    ]);
    let app = &mut fixture.app;
    app.wait_for("买点 · sh510300 · 5分 · 4.123").unwrap();
    app.press("已读").unwrap();
    open_strategy_tab(app);
    app.wait_for("id:saved-4").unwrap();
    app.press("id:saved-4").unwrap();
    app.wait_for("分钟买卖点提醒").unwrap();
    app.press("5分").unwrap();
    app.wait_for("已开启，等待行情").unwrap();
    assert!(!app.shows("已读"));
    assert!(
        fixture
            .network
            .requests()
            .iter()
            .any(|request| body(request).contains("\"minutes\":5"))
    );
}

#[test]
fn a_saved_strategy_opens_with_its_rules() {
    let dual = template::dual_ma("sh510300");
    let macd = template::macd("sh510300");
    let rules = explain(&macd);
    let Fixture { mut app, .. } = connect(vec![
        health(),
        (
            "GET /strategies",
            200,
            json!([
                { "id": 4, "version": 1, "spec": macd, "created_at": 2 },
                { "id": 3, "version": 2, "spec": dual, "created_at": 1 },
            ]),
        ),
    ]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    app.wait_for("sh510300 · 第 2 版").unwrap();
    app.wait_for("sh510300 · 第 1 版").unwrap();
    app.press("MACD").unwrap();
    app.wait_for(&rules[0]).unwrap();
    app.wait_for("第 1 版").unwrap();
    app.wait_for("这个策略没有可调参数").unwrap();
    assert!(!app.shows("未保存"));

    // Nothing was changed: back goes straight to the list.
    app.press("id:back").unwrap();
    app.wait_for("新建策略").unwrap();
    assert!(!app.shows("策略还没有保存"));
}

#[test]
fn the_model_keeps_working_while_other_tabs_are_open() {
    let spec = template::dual_ma("sh510300");
    let rules = explain(&spec);
    let Fixture { mut app, .. } = connect(vec![
        health(),
        instruments(),
        templates(),
        no_saved(),
        (
            "POST /ai/drafts",
            202,
            json!({ "id": 7, "status": "running", "rules": [], "spec": null, "error": null }),
        ),
        (
            "GET /ai/drafts/7",
            200,
            json!({ "id": 7, "status": "done", "rules": rules, "spec": spec, "error": null }),
        ),
    ]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    pick_510300(&mut app);
    app.type_text("id:idea", "均线上穿买入").unwrap();
    app.press("让 AI 生成策略").unwrap();
    app.wait_for("AI 正在编写策略，可能需要几分钟…").unwrap();
    app.wait_for("可以先切换别的页，回来就能看到结果。")
        .unwrap();

    // Leave the tab while the model works, and stay away past the first poll.
    app.press("id:tab-profile").unwrap();
    app.wait_for("行情数据").unwrap();
    let _ = app.wait_until(
        "the draft is still being written",
        Duration::from_millis(1600),
        |_| false,
    );
    assert!(app.shows("行情数据"));

    // Coming back, the strategy is there.
    app.press("id:tab-strategy").unwrap();
    app.wait_for(&rules[0]).unwrap();
    app.wait_for("未保存").unwrap();
}

#[test]
fn a_backtest_that_never_afforded_a_lot_says_so() {
    let spec = template::dual_ma("sh510300");
    let report = json!({
        "rules": [],
        "as_of": "2026-12-28",
        "stale": true,
        "metrics": {
            "start": "2024-01-02", "end": "2026-12-28",
            "initial_cash": 100000.0, "final_equity": 100000.0,
            "total_return": 0.0, "benchmark_return": 0.05, "annualized_return": 0.0,
            "max_drawdown": 0.0, "sharpe": 0.0, "trades": 0, "wins": 0, "fees": 0.0,
            "holding": false,
        },
        "trades": [],
        "skipped": [
            { "date": "2024-01-05", "side": "buy", "reason": "资金不足一手" },
            { "date": "2024-02-01", "side": "buy", "reason": "资金不足一手" },
            { "date": "2024-03-01", "side": "buy", "reason": "资金不足一手" },
            { "date": "2024-04-01", "side": "buy", "reason": "资金不足一手" },
        ],
        "equity": [
            { "date": "2024-01-02", "equity": 100000.0 },
            { "date": "2026-12-28", "equity": 100000.0 },
        ],
    });
    let Fixture { mut app, .. } = connect(vec![
        health(),
        (
            "GET /strategies",
            200,
            json!([{ "id": 3, "version": 1, "spec": spec, "created_at": 0 }]),
        ),
        ("POST /backtests", 200, report),
    ]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    app.press("双均线").unwrap();
    app.wait_for("运行回测").unwrap();
    app.press("运行回测").unwrap();
    app.wait_for("回测结果").unwrap();

    app.wait_for("行情更新失败，数据只到 2026-12-28。").unwrap();
    app.wait_for("+0.00%").unwrap();
    app.wait_for("+5.00%").unwrap();
    app.wait_for("0.00%").unwrap();
    app.wait_for("—").unwrap();
    app.wait_for("共 0 笔").unwrap();
    app.wait_for("起始资金 100,000 元不够买一手（100 股），所以一次也没有成交。")
        .unwrap();

    // Four signals, three shown until expanded.
    app.wait_for("未成交的信号").unwrap();
    app.wait_for("共 4 次").unwrap();
    app.wait_for("2024-01-05").unwrap();
    assert!(!app.shows("2024-04-01"));
    app.press("id:toggle-skipped").unwrap();
    app.wait_for("2024-04-01").unwrap();
}

#[test]
fn a_long_trade_list_is_limited_until_expanded() {
    let spec = template::dual_ma("sh510300");
    let trades: Vec<Value> = (0..5)
        .map(|i| {
            json!({
                "entry_date": format!("2024-0{}-01", i + 1),
                "entry_price": 4.0 + i as f64 * 0.1,
                "exit_date": format!("2024-0{}-15", i + 1),
                "exit_price": 4.2 + i as f64 * 0.1,
                "shares": 1000,
                "fees": 6.0,
                "profit": if i < 3 { 100.0 } else { -50.0 },
            })
        })
        .collect();
    let report = json!({
        "rules": [],
        "as_of": "2026-12-28",
        "stale": false,
        "metrics": {
            "start": "2024-01-02", "end": "2024-06-28",
            "initial_cash": 100000.0, "final_equity": 100050.0,
            "total_return": 0.0005, "benchmark_return": -0.03, "annualized_return": 0.001,
            "max_drawdown": 0.02, "sharpe": -0.1, "trades": 5, "wins": 3, "fees": 30.0,
            "holding": true,
        },
        "trades": trades,
        "skipped": [],
        "equity": [
            { "date": "2024-01-02", "equity": 100000.0 },
            { "date": "2024-03-15", "equity": 100200.0 },
            { "date": "2024-06-28", "equity": 100050.0 },
        ],
    });
    let Fixture { mut app, .. } = connect(vec![
        health(),
        (
            "GET /strategies",
            200,
            json!([{ "id": 3, "version": 1, "spec": spec, "created_at": 0 }]),
        ),
        ("POST /backtests", 200, report),
    ]);
    app.wait_for("id:tab-market").unwrap();
    open_strategy_tab(&mut app);
    app.press("双均线").unwrap();
    app.wait_for("运行回测").unwrap();
    app.press("运行回测").unwrap();
    app.wait_for("回测结果").unwrap();

    app.wait_for("+0.05%").unwrap();
    app.wait_for("-3.00%").unwrap();
    app.wait_for("60%").unwrap();
    app.wait_for("¥30.00").unwrap();
    app.wait_for("期末仍有持仓，按最后一天的收盘价计入。")
        .unwrap();
    app.wait_for("共 5 笔").unwrap();
    app.wait_for("2024-01-01 → 2024-01-15").unwrap();
    assert!(!app.shows("2024-04-01 → 2024-04-15"));
    assert!(!app.shows("-50.00"));
    app.press("id:toggle-trades").unwrap();
    app.wait_for("2024-04-01 → 2024-04-15").unwrap();
    app.wait_for("2024-05-01 → 2024-05-15").unwrap();
    app.wait_for("-50.00").unwrap();
}
