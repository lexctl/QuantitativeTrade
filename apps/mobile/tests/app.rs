mod common;

use common::{ADDRESS, connect, health};
use hc_mobile::server::Server;
use serde_json::{Value, json};

#[test]
fn connects_and_keeps_only_the_address() {
    let mut fixture = connect(vec![health()]);
    fixture.app.wait_for("id:tab-market").unwrap();
    let requests = fixture.network.requests();
    assert!(requests[0].headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("authorization") && value == "Bearer secret-token"
    }));
    let entries = fixture.storage.entries();
    assert_eq!(
        entries.get("server.address").map(String::as_str),
        Some(ADDRESS)
    );
    assert!(!entries.values().any(|value| value.contains("secret-token")));
}

#[test]
fn explains_why_it_cannot_connect() {
    let mut wrong_token = connect(vec![("GET /health", 401, Value::Null)]);
    wrong_token.app.wait_for("令牌不正确").unwrap();
    assert!(wrong_token.storage.entries().is_empty());
    let mut other = connect(vec![("GET /health", 200, json!({ "service": "other" }))]);
    other.app.wait_for("这个地址不是 HcApp 服务").unwrap();
}

#[test]
fn only_allows_https_or_this_machine() {
    assert!(Server::new(" https://pc.example.com:3000/ ", "x").is_ok());
    assert!(Server::new("http://127.0.0.1:8787", "x").is_ok());
    for bad in [
        "",
        "pc.example.com",
        "http://pc.example.com:3000",
        "http://localhost.evil.com",
        "https://",
        "https://a@b",
        "https://a/b",
    ] {
        assert!(Server::new(bad, "x").is_err(), "{bad}");
    }
}
