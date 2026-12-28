//! The app against a running server and real market data:
//! `HC_TOKEN=.. cargo test --test live -- --ignored`

#[allow(dead_code)]
mod common;

use std::{env, sync::Arc, time::Duration};

use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, MemoryStorage, UreqNetwork};

#[test]
#[ignore = "needs a running server"]
fn backtests_a_template_on_real_data() {
    let slow = Duration::from_secs(60);
    let mut config = EngineConfig::new(Root::of::<common::TestApp>());
    config.network = Some(Arc::new(UreqNetwork::new()));
    config.storage = Some(MemoryStorage::new([]));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("未连接").unwrap();
    app.type_text("id:address", "http://127.0.0.1:8787")
        .unwrap();
    app.type_text("id:token", &env::var("HC_TOKEN").expect("HC_TOKEN"))
        .unwrap();
    app.press("连接").unwrap();
    app.wait_for_within("id:tab-market", slow).unwrap();
    app.press("id:tab-strategy").unwrap();
    app.wait_for_within("我的策略", slow).unwrap();
    app.press("新建策略").unwrap();
    app.wait_for_within("标的", slow).unwrap();
    app.type_text("id:query", "510300").unwrap();
    app.press("搜索").unwrap();
    app.wait_for_within("sh510300", slow).unwrap();
    app.press("sh510300").unwrap();
    app.wait_for_within("双均线", slow).unwrap();
    app.press("双均线").unwrap();
    app.wait_for("买入：5 日收盘价均线 上穿 20 日收盘价均线")
        .unwrap();
    app.press("运行回测").unwrap();
    app.wait_for_within("回测结果", slow).unwrap();
    println!("{:#?}", app.screen().texts());
}
