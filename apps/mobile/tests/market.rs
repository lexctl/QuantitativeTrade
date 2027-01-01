#[allow(dead_code)]
mod common;

use common::{connect, health};
use nsh_core::element::{HttpBody, HttpRequest};
use nsh_core::prelude::{point, px, size};
use nsh_testing::DragOptions;
use serde_json::{Value, json};

const INDICES_ROUTE: &str = "GET /quotes?symbols=sh000001,sz399001,sh000300";

#[test]
fn popularity_opens_from_market_and_filters_themes() {
    use quant_core::popularity::{Entry, Frame, Plate, Report, Theme};
    let day = "2026-12-28".parse().unwrap();
    let time = "10:05:00".parse().unwrap();
    let report = Report {
        dates: vec![day],
        times: vec![time],
        frame: Some(Frame {
            date: day, quote_date: day, time,
            plates: vec![
                Plate { name: "银行".into(), order: 1, change: Some(-1.2), ..Plate::default() },
                Plate { name: "科技".into(), order: 2, change: Some(3.5), ..Plate::default() },
            ],
            rows: vec![Entry {
                symbol: "sz000001".into(), name: "平安银行".into(), rank: 1,
                themes: vec!["金融".into()], ..Entry::default()
            }],
            themes: vec![Theme { name: "金融".into(), members: 1, ..Theme::default() }],
            ..Frame::default()
        }),
        ..Report::default()
    };
    let mut fixture = connect(vec![
        health(), ("GET /watchlist", 200, json!([])),
        (INDICES_ROUTE, 200, indices()),
        ("GET /market/popularity", 200, json!(report)),
    ]);
    let app = &mut fixture.app;
    app.wait_for("人气雷达").unwrap();
    app.press("人气雷达").unwrap();
    app.wait_for("1  平安银行  sz000001").unwrap();
    app.press("题材").unwrap();
    app.wait_for("题材热度").unwrap();
    app.press("金融   0.0 分").unwrap();
    app.wait_for("1  平安银行  sz000001").unwrap();
    app.press("回测").unwrap();
    app.wait_for("等待盘中信号样本").unwrap();
    app.press("返回市场").unwrap();
    app.wait_for("人气雷达").unwrap();
    app.set_viewport(size(px(1440.0), px(900.0))).unwrap();
    app.wait_for("id:tab-popularity").unwrap();
    app.press("id:tab-popularity").unwrap();
    app.wait_for("综合热度榜").unwrap();
    app.wait_for("平安银行").unwrap();
    app.press("平安银行").unwrap();
    app.wait_for("查看行情  ›").unwrap();
    app.press("平安银行").unwrap();
    app.wait_for("id:back").unwrap();
    app.wait_for("sz000001").unwrap();
    app.press("id:back").unwrap();
    app.wait_for("综合热度榜").unwrap();
    app.press("分榜明细").unwrap();
    app.wait_for("雪球 (0)").unwrap();
    app.press("说明").unwrap();
    app.wait_for("数据来源与指标口径").unwrap();
    app.press("回放与回测").unwrap();
    app.wait_for("平均涨跌幅").unwrap();
    app.wait_for("等待盘中信号样本").unwrap();
    app.press("题材").unwrap();
    app.press("金融").unwrap();
    app.wait_for("SZ000001  平安银行").unwrap();
    app.press("SZ000001  平安银行").unwrap();
    app.wait_for("查看行情  ›").unwrap();
    app.press("SZ000001  平安银行").unwrap();
    app.wait_for("id:back").unwrap();
    app.wait_for("sz000001").unwrap();
    app.press("id:back").unwrap();
    app.wait_for("SZ000001  平安银行").unwrap();
    app.press("反馈").unwrap();
    app.wait_for("开盘涨跌幅").unwrap();
    app.press("退潮").unwrap();
    app.wait_for("原名次").unwrap();
    app.press("概念板块").unwrap();
    app.wait_for("板块涨幅 ↕").unwrap();
    app.press("板块涨幅 ↕").unwrap();
    app.wait_for("板块涨幅 ▼").unwrap();
    app.press("下跌").unwrap();
    app.wait_for("共 1 个板块").unwrap();
    assert!(app.screen().shows("涨幅第 2"));
    assert!(app.screen().shows("-1.20%"));
}

#[test]
fn opens_watch_auction_with_estimated_imbalance() {
    let mut fixture = connect(vec![
        health(), ("GET /watchlist", 200, json!([])),
        (INDICES_ROUTE, 200, indices()),
        ("GET /watchlist/auction", 200, json!({
            "date":"2026-12-28", "updated":"09:28:43", "locked":true,
            "indices":[], "missing":["sz000001"],
            "rows":[{"name":"浦发银行", "symbol":"sh600000", "time":"09:25:01",
                "open":10.2, "change_pct":2.0, "amount":1000000, "score":4.6,
                "imbalance":{"time":"09:24:57", "matched":10000, "unmatched":3000}}]
        })),
    ]);
    let app = &mut fixture.app;
    app.wait_for("竞价明细").unwrap();
    app.press("竞价明细").unwrap();
    app.wait_for("规则 +4.60").unwrap();
    app.wait_for("09:24:57 估算余买 3000 股 · 占匹配量 30.0%").unwrap();
    app.wait_for("2026-12-28 09:28:43 · 已锁榜 · 已排 1 / 2\n缺竞价报价  sz000001").unwrap();
}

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
fn opens_market_scan_and_checks_coverage() {
    let mut report = quant_core::scan::Report::default();
    report.status.expected = 100;
    report.status.received = 99;
    report.status.date = Some("2026-12-31".parse().unwrap());
    report.rows.push(serde_json::from_value(json!({
        "symbol":"bj920000", "name":"安徽凤凰", "time":"15:00:00", "industry":"汽车",
        "price":8.89, "change":1.48, "amount":1000000, "plans":[]
    })).unwrap());
    let mut fixture = connect(vec![
        health(),
        (INDICES_ROUTE, 200, indices()),
        ("GET /watchlist", 200, json!([])),
        ("GET /market/radar", 200, json!({"dates":[],"times":[],"frame":null})),
        ("GET /market/scan?mode=0&gap=3&offset=0&search=&industry=", 200, json!(report)),
        ("GET /market/scan?mode=6&gap=3&offset=0&search=&industry=", 200, json!(report)),
    ]);
    let app = &mut fixture.app;
    app.set_viewport(size(px(1440.0), px(900.0))).unwrap();
    app.wait_for("id:tab-monitor").unwrap();
    app.press("id:tab-monitor").unwrap();
    app.press("全市场监控").unwrap();
    app.wait_for("2026-12-31   ·   收到 99/100   ·   有效 0   ·   0.0 秒").unwrap();
    app.press("安徽凤凰").unwrap();
    app.wait_for("个股详情").unwrap();
    app.press("安徽凤凰").unwrap();
    app.wait_for("id:back").unwrap();
    app.wait_for("bj920000").unwrap();
    assert!(!app.screen().shows("用它写策略"));
    app.press("id:back").unwrap();
    app.wait_for("安徽凤凰").unwrap();
    app.press("状态").unwrap();
    app.wait_for("采集状态").unwrap();
    app.press("封板雷达").unwrap();
    app.wait_for("最新封板").unwrap();
}

#[test]
fn radar_switches_lists_and_drills_into_topics() {
    let mut fixture = connect(vec![
        health(),
        (INDICES_ROUTE, 200, indices()),
        ("GET /watchlist", 200, json!([])),
        ("GET /market/radar", 200, json!({
            "dates":["2026-12-31"],"times":["14:40:00"],
            "frame":{"date":"2026-12-31","time":"14:40:00","stocks":[
                {"symbol":"sh600001","name":"样本甲","change":10.0,"price":11.0,"first":"09:30:00","last":"10:00:00","opens":1,"height":2,"fund":100.0,"floating":10000.0,"industry":"装备","topics":["机器人"],"reversal":true},
                {"symbol":"sz000002","name":"样本乙","change":7.0,"price":10.7,"first":"09:32:00","last":null,"opens":1,"height":0,"fund":0.0,"floating":10000.0,"industry":"制造","topics":[],"reversal":false}
            ]}
        })),
    ]);
    let app = &mut fixture.app;
    app.wait_for("封板雷达").unwrap();
    app.set_viewport(size(px(1440.0), px(900.0))).unwrap();
    app.wait_for("id:tab-monitor").unwrap();
    assert!(!app.screen().shows("封板雷达"));
    app.press("id:tab-monitor").unwrap();
    app.wait_for("样本甲").unwrap();
    app.press("末封时间").unwrap();
    app.wait_for("▼").unwrap();
    app.press("末封时间").unwrap();
    app.wait_for("▲").unwrap();
    let name = "id:radar-stock-sh600001";
    app.press_at(name, point(px(12.0), px(18.0))).unwrap();
    app.wait_for("个股详情").unwrap();
    app.press_at(name, point(px(12.0), px(18.0))).unwrap();
    app.wait_for("id:back").unwrap();
    app.press("id:back").unwrap();
    app.wait_for("最新封板").unwrap();
    app.press("连板梯队").unwrap();
    app.wait_for("2连板").unwrap();
    assert!(!app.screen().shows("样本乙"));
    let bounds = |label| app.screen().layout(label).unwrap().unwrap().bounds;
    assert_eq!(bounds("末封时间").origin.x, bounds("10:00:00").origin.x);
    assert_eq!(bounds("质量分").origin.x, bounds("90").origin.x);
    app.press("题材排行").unwrap();
    app.wait_for("题材名称").unwrap();
    let bounds = |label| app.screen().layout(label).unwrap().unwrap().bounds;
    assert_eq!(bounds("题材名称").origin.x, bounds("机器人").origin.x);
    assert!(bounds("100.0%").origin.x > bounds("机器人").origin.x);
    app.press("机器人").unwrap();
    app.wait_for("最新封板").unwrap();
    assert!(!app.screen().shows("样本乙"));
    app.press("重置").unwrap();
    app.set_viewport(size(px(393.0), px(852.0))).unwrap();
    app.wait_for("样本甲  600001").unwrap();
    app.press("梯队").unwrap();
    app.wait_for("2连板").unwrap();
    app.press("双榜").unwrap();
    app.press("炸板股").unwrap();
    app.wait_for("样本乙  000002").unwrap();
    app.press("题材").unwrap();
    app.wait_for("题材名称").unwrap();
    app.wait_for("机器人").unwrap();
    app.press("机器人").unwrap();
    app.wait_for("样本甲  600001").unwrap();
    for width in [1920.0, 1440.0, 1200.0, 960.0] {
        app.set_viewport(size(px(width), px(900.0))).unwrap();
        app.wait_for("最新封板").unwrap();
        app.press("重置").unwrap();
        app.wait_for("样本乙").unwrap();
        let bounds = |label| app.screen().layout(label).unwrap().unwrap().bounds;
        let left = bounds("样本甲");
        let right = bounds("样本乙");
        let footer = bounds("回放时间");
        assert!(left.origin.y.0 < 390.0, "{left:?}");
        assert!(right.origin.x.0 > width / 2.0, "{right:?}");
        assert_eq!(left.origin.y, right.origin.y);
        assert!(footer.origin.y.0 > 790.0, "{footer:?}");
        app.press("开板最多").unwrap();
        app.press("连板优先").unwrap();
    }
    app.set_viewport(size(px(393.0), px(852.0))).unwrap();
    app.wait_for("样本甲  600001").unwrap();
    app.press("返回市场").unwrap();
    app.wait_for("封板雷达").unwrap();
}

#[test]
fn watch_management_can_cancel_then_delete_all_including_missing_quotes() {
    let mut fixture = connect(vec![
        health(),
        (INDICES_ROUTE, 200, indices()),
        (
            "GET /watchlist/groups",
            200,
            json!({"symbols":["sh510300","sz000001"],"groups":{}}),
        ),
        (
            "GET /quotes?symbols=sh510300,sz000001",
            200,
            json!([etf_quote()]),
        ),
        (
            "POST /watchlist/groups",
            200,
            json!({"symbols":[],"groups":{}}),
        ),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("自选管理").unwrap();
    app.wait_for("id:pick-sz000001").unwrap();
    app.press("全选当前").unwrap();
    app.wait_for("已选 2 只").unwrap();
    app.press("删除自选").unwrap();
    app.press("取消").unwrap();
    assert!(
        !fixture
            .network
            .requests()
            .iter()
            .any(|request| request.method == "POST")
    );
    app.press("删除自选").unwrap();
    app.press("确认删除").unwrap();
    app.wait_for("自选里还没有标的").unwrap();
    let post = fixture
        .network
        .requests()
        .into_iter()
        .find(|request| request.method == "POST")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body_text(&post)).unwrap(),
        json!({"action":"unwatch","symbols":["sh510300","sz000001"]})
    );
}

#[test]
fn watch_analysis_in_a_group_submits_custom_prompt_for_whole_list() {
    let mut run =
        json!({"id":7,"model":"test-model","symbols":["sh510300","sz000001"],"missing":[]});
    let started = run.clone();
    run["report"] = json!("两只标的的强弱对比");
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
        ("POST /watchlist/analysis", 202, started),
        ("GET /watchlist/analysis/7", 200, run),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:group-false-银行").unwrap();
    app.press("AI 分析").unwrap();
    app.wait_for("全部自选 · 2 只 · 最新行情").unwrap();
    app.clear("id:watch-prompt").unwrap();
    app.type_text("id:watch-prompt", "比较换手率").unwrap();
    app.press("分析全部自选").unwrap();
    app.wait_for("两只标的的强弱对比").unwrap();
    let post = fixture
        .network
        .requests()
        .into_iter()
        .find(|request| request.method == "POST")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body_text(&post)).unwrap(),
        json!({"prompt":"比较换手率"})
    );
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
            json!({"date":"2026-12-29","index":null,"breadth":{
                "previous":"2026-12-28",
                "turnover":[{"time":"09:35:00","amount":1200000000.,"prior":1000000000.}],
                "popular":{"date":"2026-12-28","ranked_at":"15:00:00","time":"09:35:00",
                    "total":20,"quoted":18,"positive":12,"sealed":1,"mean":1.25,"opening":0.5,"opened":17},
                "boards":[{"time":"09:35:15","sealed":7,"broken":3,"resealed":2}]
            },"events":[
                {"id":1,"date":"2026-12-29","time":"13:34:00","symbol":"sz000001","name":"平安银行","reason":"快速拉升","price":11.2,"close":11.3,"unread":false}
            ]}),
        ),
    ]);
    let app = &mut fixture.app;
    app.wait_for("id:row-sh510300").unwrap();
    app.press("id:group-false-银行").unwrap();
    app.wait_for("id:row-sz000001").unwrap();
    assert!(!app.screen().shows("沪深300ETF"));
    app.press("沪深同期增幅").unwrap();
    app.wait_for("09:35  沪深累计 12.0 亿\n12-28 同期 10.0 亿  ·  +2.0 亿\n09:35 +20.00%").unwrap();
    app.press("人气前20反馈").unwrap();
    app.wait_for("2026-12-28 15:00 榜单  ·  09:35 行情\n平均涨跌 +1.25%（18/20）  ·  上涨 12  涨停 1\n开盘平均 +0.50%（17 只）").unwrap();
    app.press("封板率").unwrap();
    app.wait_for("09:35  涨停 7  ·  炸板 3  ·  回封 2\n缺前一交易日收盘榜，晋级率待补").unwrap();
    app.press("封板率").unwrap();
    app.press("异动提醒").unwrap();
    app.wait_for("快速拉升 · 触发 11.200 · 至收盘 +0.89%")
        .unwrap();
}

#[test]
fn resizing_reflows_navigation_and_market_without_losing_the_query() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!([])),
        (INDICES_ROUTE, 200, indices()),
    ]);
    let app = &mut fixture.app;
    app.wait_for("3,342.01").unwrap();
    app.type_text("id:query", "510300").unwrap();
    for (width, height, wide) in [
        (1200.0, 760.0, true),
        (393.0, 852.0, false),
        (960.0, 600.0, true),
    ] {
        app.set_viewport(size(px(width), px(height))).unwrap();
        app.wait_for("510300").unwrap();
        let bounds = |selector| app.screen().layout(selector).unwrap().unwrap().bounds;
        let market = bounds("id:tab-market");
        let profile = bounds("id:tab-profile");
        let index = bounds("上证指数");
        let query = bounds("id:query");
        if wide {
            assert!(market.origin.y < profile.origin.y);
            assert!(market.origin.x + market.size.width <= index.origin.x);
            assert!(index.origin.x + index.size.width < query.origin.x);
        } else {
            assert!(market.origin.x < profile.origin.x);
            assert!(market.origin.y > query.origin.y);
            assert!(index.origin.y + index.size.height < query.origin.y);
        }
    }
}

#[test]
fn shows_indices_and_the_watchlist() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist/auction", 200, json!({
            "date":"2026-12-28", "updated":"09:28:43", "locked":true,
            "indices":[], "missing":[],
            "rows":[
                {"name":"平安银行", "symbol":"sz000001", "time":"09:25:00",
                 "open":11.2, "change_pct":1.0, "amount":1000000, "score":2.5, "ai_score":86},
                {"name":"沪深300ETF", "symbol":"sh510300", "time":"09:25:03",
                 "open":4.1, "change_pct":-1.0, "amount":2000000, "score":-1.7, "ai_score":32}
            ]
        })),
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
    app.wait_for("AI 86").unwrap();
    app.wait_for("AI 32").unwrap();
    app.wait_for("▼").unwrap();
    let top = |label| app.screen().layout(label).unwrap().unwrap().bounds.origin.y;
    assert!(top("平安银行") < top("沪深300ETF"));
    app.press("竞价强弱").unwrap();
    app.wait_for("▲").unwrap();
    let top = |label| app.screen().layout(label).unwrap().unwrap().bounds.origin.y;
    assert!(top("沪深300ETF") < top("平安银行"));
    app.press("现价").unwrap();
    app.wait_for("▼").unwrap();
    let top = |label| app.screen().layout(label).unwrap().unwrap().bounds.origin.y;
    assert!(top("平安银行") < top("沪深300ETF"));
    app.press("现价").unwrap();
    app.wait_for("▲").unwrap();
    let top = |label| app.screen().layout(label).unwrap().unwrap().bounds.origin.y;
    assert!(top("沪深300ETF") < top("平安银行"));
    // The trading date of the quotes.
    assert!(app.screen().shows("2026-12-28"));
}

#[test]
fn finds_limit_up_index_by_code_and_name() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!([])),
        (INDICES_ROUTE, 200, indices()),
        (
            "GET /market/pulse",
            200,
            json!({"date":"2026-12-29", "events":[], "index":{
                "date":"2026-12-29", "time":"10:15:00", "previous":100.0,
                "latest":102.0, "change_pct":2.0, "from_0930_pct":1.0, "from_high_pct":0.0
            }}),
        ),
    ]);
    let app = &mut fixture.app;
    for query in ["883900", "昨日涨停表现", "昨日涨停"] {
        app.wait_for("搜索标的").unwrap();
        app.press("搜索标的").unwrap();
        app.type_text("id:query", query).unwrap();
        app.press("搜索").unwrap();
        app.wait_for("昨日涨停表现").unwrap();
        app.wait_for("同花顺 883900").unwrap();
        app.wait_for("102.000  +2.00%  ·  2026-12-29 10:15").unwrap();
        app.wait_for("id:add-883900").unwrap();
        app.press("id:back-to-watch").unwrap();
    }
}

#[test]
fn adds_ths_index_and_reopens_it_from_watchlist() {
    let mut fixture = connect(vec![
        health(),
        ("GET https://d.10jqka.com.cn/v6/line/48_883900/00/all.js", 200,
            json!(r#"quotebridge_v6_line_48_883900_00_all({"sortYear":[[2026,1]],"priceFactor":1,"price":"100,1,5,2","volumn":"3000","dates":"1229"})"#)),
        ("GET https://d.10jqka.com.cn/v6/line/48_883900/60/all.js", 200,
            json!(r#"quotebridge_v6_line_48_883900_60_all({"sortYear":[[2026,1]],"priceFactor":1,"price":"100,1,5,2","volumn":"3000","dates":"12291015"})"#)),
        (INDICES_ROUTE, 200, indices()),
        ("GET /watchlist/groups", 200, json!({"symbols":[],"groups":{}})),
        ("POST /watchlist/groups", 200, json!({"symbols":["883900"],"groups":{}})),
        ("GET /quotes?symbols=883900", 200, json!([{
            "symbol":"883900", "name":"昨日涨停表现", "date":"2026-12-29",
            "price":102.0, "prev_close":100.0, "change_pct":2.0, "time":"10:15:00",
            "open":101.0, "high":105.0, "low":101.0, "amount":0.0
        }])),
    ]);
    let app = &mut fixture.app;
    app.wait_for("搜索标的").unwrap();
    app.press("搜索标的").unwrap();
    app.type_text("id:query", "883900").unwrap();
    app.press("搜索").unwrap();
    app.wait_for("id:add-883900").unwrap();
    app.press("id:result-883900").unwrap();
    app.wait_for("id:chart").unwrap();
    app.press("id:back").unwrap();
    app.press("id:add-883900").unwrap();
    app.wait_for("已自选").unwrap();
    app.press("id:back-to-watch").unwrap();
    app.wait_for("id:row-883900").unwrap();
    app.wait_for("102.000").unwrap();
    app.press("id:row-883900").unwrap();
    app.wait_for("已自选").unwrap();
    app.wait_for("日K线").unwrap();
    app.wait_for("id:chart").unwrap();
    app.press("分时").unwrap();
    app.wait_for("id:intraday-chart").unwrap();
    app.press("id:star").unwrap();
    app.wait_for("已从自选和所有分组中删除").unwrap();
    let edits: Vec<Value> = fixture.network.requests().iter()
        .filter(|request| request.method == "POST")
        .map(|request| serde_json::from_str(&body_text(request)).unwrap())
        .collect();
    assert_eq!(edits[0]["action"], "add");
    assert_eq!(edits[1], json!({"action":"unwatch", "symbols":["883900"]}));
}

#[test]
fn searches_ths_indices_alongside_shares() {
    let mut fixture = connect(vec![
        health(),
        ("GET /watchlist", 200, json!([])),
        (INDICES_ROUTE, 200, indices()),
        (
            "GET /instruments?q=*",
            200,
            json!([{"symbol":"sz000001", "name":"平安银行"}]),
        ),
    ]);
    let app = &mut fixture.app;
    for (query, name, code) in [
        ("883958", "昨日连板", "883958"),
        ("同花顺 883918", "昨日炸板股", "883918"),
        ("银行", "银行", "881155"),
        ("机器人", "人形机器人", "886069"),
    ] {
        app.wait_for("搜索标的").unwrap();
        app.press("搜索标的").unwrap();
        app.type_text("id:query", query).unwrap();
        app.press("搜索").unwrap();
        app.wait_for(name).unwrap();
        app.wait_for(&format!("id:result-{code}")).unwrap();
        app.wait_for(&format!("id:add-{code}")).unwrap();
        if query == "银行" {
            app.wait_for("id:add-sz000001").unwrap();
        }
        app.press("id:back-to-watch").unwrap();
    }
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
        ("GET /charts/sh510300/auction", 200, json!({
            "date":"2026-12-28", "confirmed_at":"09:25:03", "points":[
                {"time":"09:24:57", "price":4.118,"matched":2300,"unmatched":-200},
                {"time":"09:25:00", "price":4.121,"matched":2600}
            ]
        })),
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
    app.wait_for("集合竞价分时").unwrap();
    app.wait_for("id:auction-chart").unwrap();
    app.wait_for("09:25:00  开盘 4.121 · 成交 2600 股").unwrap();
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
