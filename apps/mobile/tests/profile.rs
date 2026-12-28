#[allow(dead_code)]
mod common;

use common::{ADDRESS, connect, health};
use serde_json::json;

#[test]
fn shows_the_connection_the_model_and_where_the_data_comes_from() {
    let mut fixture = connect(vec![health()]);
    fixture.app.wait_for("id:tab-market").unwrap();
    fixture.app.press("id:tab-profile").unwrap();
    fixture.app.wait_for("服务器地址").unwrap();
    fixture.app.wait_for(&format!("text:{ADDRESS}")).unwrap();
    fixture.app.wait_for("0.1.0").unwrap();
    fixture.app.wait_for("test-model").unwrap();
    fixture.app.wait_for("已连接").unwrap();
    fixture
        .app
        .wait_for("新浪日线，腾讯报价；收盘后更新。")
        .unwrap();
    fixture
        .app
        .wait_for("访问令牌只保留到 App 关闭，不会保存到本机。")
        .unwrap();

    // Re-checking asks the server again and says how it went.
    fixture.app.press("重新检查").unwrap();
    fixture.app.wait_for("连接正常").unwrap();
    fixture.app.wait_for("已连接").unwrap();
    let checks = fixture
        .network
        .requests()
        .iter()
        .filter(|request| request.url.ends_with("/health"))
        .count();
    assert_eq!(checks, 2);

    // Disconnecting goes back to the connect screen with the address kept.
    fixture.app.press("id:disconnect").unwrap();
    fixture.app.wait_for("未连接").unwrap();
    fixture.app.wait_for("id:address").unwrap();
    fixture.app.wait_for(&format!("text:{ADDRESS}")).unwrap();
}

#[test]
fn says_when_no_ai_model_is_set() {
    let mut fixture = connect(vec![(
        "GET /health",
        200,
        json!({ "service": "hc-server", "version": "0.2.0", "model": null }),
    )]);
    fixture.app.wait_for("id:tab-market").unwrap();
    fixture.app.press("id:tab-profile").unwrap();
    fixture.app.wait_for("未配置").unwrap();
    fixture
        .app
        .wait_for("服务端还没有配置 AI 模型，请在电脑的管理端里配置。")
        .unwrap();
    fixture.app.wait_for("0.2.0").unwrap();
}
