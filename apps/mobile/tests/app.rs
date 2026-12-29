mod common;

use common::{ADDRESS, connect, health};
use hc_mobile::server::Server;
use serde_json::{Value, json};

#[test]
fn keeps_only_the_address_in_plain_storage() {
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
fn restores_login_until_the_server_rejects_it() {
    use nsh_core::prelude::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_secure_storage::{MemoryBackend, SecureStorage};
    use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubResponse};
    use std::sync::{Arc, LazyLock};

    static VAULT: LazyLock<Arc<MemoryBackend>> = LazyLock::new(Default::default);
    #[component]
    fn RestartApp() -> impl IntoElement {
        hc_mobile::app_with_store(SecureStorage::with_backend(
            VAULT.clone(),
            Default::default(),
        ))
    }
    let storage = MemoryStorage::new([]);
    let launch = |status| {
        let mut response = StubResponse::default();
        response.status = status;
        response.body = health().2.to_string().into_bytes();
        let network = Arc::new(StubNetwork::new([(
            format!("GET {ADDRESS}/api/v1/health"),
            response,
        )]));
        let mut config = EngineConfig::new(Root::of::<RestartApp>());
        config.network = Some(network.clone());
        config.storage = Some(storage.clone());
        (Headless::start(config).unwrap(), network)
    };
    let (mut app, _) = launch(200);
    app.wait_for("未连接").unwrap();
    app.type_text("id:address", ADDRESS).unwrap();
    app.type_text("id:token", "first-token").unwrap();
    app.press("连接").unwrap();
    app.wait_for("id:tab-market").unwrap();
    drop(app);
    let (mut app, network) = launch(503);
    app.wait_for("服务器返回 HTTP 503").unwrap();
    app.press("连接").unwrap();
    app.wait_for("服务器返回 HTTP 503").unwrap();
    assert_eq!(network.requests().len(), 2);
    drop(app);
    let (mut app, network) = launch(200);
    app.wait_for("id:tab-market").unwrap();
    assert!(
        network.requests()[0]
            .headers
            .iter()
            .any(|(_, value)| value == "Bearer first-token")
    );
    drop(app);
    let (mut app, _) = launch(401);
    app.wait_for("访问令牌已失效，请输入新令牌").unwrap();
    drop(app);
    let (mut app, network) = launch(200);
    app.wait_for("未连接").unwrap();
    assert!(network.requests().is_empty());
    app.type_text("id:token", "new-token").unwrap();
    app.press("连接").unwrap();
    app.wait_for("id:tab-market").unwrap();
    drop(app);
    let (mut app, network) = launch(200);
    app.wait_for("id:tab-market").unwrap();
    assert!(
        network.requests()[0]
            .headers
            .iter()
            .any(|(_, value)| value == "Bearer new-token")
    );
}

#[test]
fn alert_stream_reconnects_and_reads_the_latest_snapshot() {
    use std::{net::TcpListener, time::Duration};
    use tokio_tungstenite::tungstenite::{Message, accept};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = Server::new(&address, "test-token").unwrap();
    let mut updates = server.subscribe();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let mut changed = || {
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), updates.changed())
                .await
                .unwrap()
                .unwrap();
            updates.borrow_and_update().clone()
        })
    };
    for minutes in [1, 5] {
        let mut stream = accept(listener.accept().unwrap().0).unwrap();
        let data =
            json!({"monitors":[{"strategy_id":1,"version":1,"minutes":minutes}],"alerts":[]});
        stream.send(Message::Text(data.to_string().into())).unwrap();
        assert_eq!(changed().unwrap().monitors[0].minutes, minutes);
        stream.close(None).unwrap();
        assert!(changed().is_none());
    }
}

#[test]
fn explains_why_it_cannot_connect() {
    let mut wrong_token = connect(vec![("GET /health", 401, Value::Null)]);
    wrong_token.app.wait_for("令牌不正确").unwrap();
    assert!(wrong_token.storage.entries().is_empty());
    let mut other = connect(vec![("GET /health", 200, json!({ "service": "other" }))]);
    other.app.wait_for("这个地址不是 QuantitativeTrade 服务").unwrap();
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
