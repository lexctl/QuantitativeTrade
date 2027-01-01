//! Starts the app in front of a stub server.

use std::sync::Arc;

use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_secure_storage::SecureStorage;
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubResponse};
use serde_json::{Value, json};

pub const ADDRESS: &str = "https://pc.example.com:3000";

#[component]
pub fn TestApp() -> impl IntoElement {
    hc_mobile::app_with_store(SecureStorage::memory())
}

pub struct Fixture {
    pub app: Headless,
    pub network: Arc<StubNetwork>,
    pub storage: Arc<MemoryStorage>,
}

/// Presses connect in front of a server with `routes`: `"GET /health"`, the
/// status and the body. The path is matched with its query; `*` is a wildcard.
pub fn connect(routes: Vec<(&str, u16, Value)>) -> Fixture {
    let network = Arc::new(StubNetwork::new(routes.into_iter().map(
        |(route, status, body)| {
            let (method, path) = route.split_once(' ').unwrap();
            let mut response = StubResponse::default();
            response.status = status;
            if path.starts_with("https://") {
                response.body = body.as_str().unwrap().as_bytes().to_vec();
                (route.to_owned(), response)
            } else {
                response.body = body.to_string().into_bytes();
                (format!("{method} {ADDRESS}/api/v1{path}"), response)
            }
        },
    )));
    let storage = MemoryStorage::new([]);
    let mut config = EngineConfig::new(Root::of::<TestApp>());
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

pub fn health() -> (&'static str, u16, Value) {
    let body = json!({ "service": "hc-server", "version": "0.1.0", "model": "test-model" });
    ("GET /health", 200, body)
}
