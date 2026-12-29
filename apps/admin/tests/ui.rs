//! The admin window, headless: a scripted machine through the engine context
//! and a stub network in place of the server and the AI provider.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use hc_admin::{
    config::masked,
    system::{FakeSystem, Paths, System},
};
use nsh_core::{
    clipboard::{ClipboardBackend, MemoryClipboard},
    element::{EngineContext, HttpBody},
    prelude::*,
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, StubNetwork, StubReply, StubResponse, StubRoute};
use serde_json::{Value, json};

const PORT: u16 = 18787;
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const AI_URL: &str = "http://127.0.0.1:11434/v1";
const AI_MODEL: &str = "qwen2.5:7b";
const KEY: &str = "sk-file-key-0001";

/// What the stub health endpoint answers.
#[derive(Clone)]
struct HealthState {
    /// The answer: `None` fails like a server that is not there.
    answer: Option<(u16, String)>,
    /// Answer only while the fake machine reports a running server.
    follows_pid: bool,
}

/// Answers `/api/v1/health`.
#[derive(Clone)]
struct HealthStub {
    state: Arc<Mutex<HealthState>>,
}

impl HealthStub {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(HealthState {
                answer: None,
                follows_pid: false,
            })),
        }
    }

    /// Answers as a healthy server while the fake machine has one running.
    fn ok(&self, version: &str, model: Option<&str>) {
        let body = json!({ "service": "hc-server", "version": version, "model": model });
        *self.state.lock().unwrap() = HealthState {
            answer: Some((200, body.to_string())),
            follows_pid: true,
        };
    }

    fn route(&self, fake: Arc<FakeSystem>) -> StubRoute {
        let state = self.state.clone();
        StubRoute::Handler(Arc::new(move |_, reply: StubReply| {
            let current = state.lock().unwrap().clone();
            let alive = fake.probe().ok().flatten().is_some();
            let mut response = StubResponse::default();
            match current.answer {
                Some((status, body)) if !current.follows_pid || alive => {
                    response.status = status;
                    response.body = body.into_bytes();
                }
                _ => response.error = Some("connection refused".to_owned()),
            }
            reply.send(response);
        }))
    }
}

/// Answers the AI provider's `/chat/completions`.
#[derive(Clone)]
struct AiStub {
    state: Arc<Mutex<Option<(u16, String)>>>,
}

impl AiStub {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(None)),
        }
    }

    fn replies(&self, status: u16, body: Value) {
        *self.state.lock().unwrap() = Some((status, body.to_string()));
    }

    fn fail(&self) {
        *self.state.lock().unwrap() = None;
    }

    fn route(&self) -> StubRoute {
        let state = self.state.clone();
        StubRoute::Handler(Arc::new(move |_, reply: StubReply| {
            let mut response = StubResponse::default();
            match state.lock().unwrap().clone() {
                Some((status, body)) => {
                    response.status = status;
                    response.body = body.into_bytes();
                }
                None => response.error = Some("connection refused".to_owned()),
            }
            reply.send(response);
        }))
    }
}

struct Fixture {
    app: Headless,
    dir: PathBuf,
    fake: Arc<FakeSystem>,
    ai: AiStub,
    clipboard: Arc<MemoryClipboard>,
    network: Arc<StubNetwork>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    /// Starts the window over a temporary directory. `setup` prepares the
    /// files and the fake machine before the first frame.
    fn start(name: &str, setup: impl FnOnce(&Path, &FakeSystem, &HealthStub, &AiStub)) -> Fixture {
        Self::with_routes(name, setup, Vec::new())
    }

    fn with_routes(
        name: &str,
        setup: impl FnOnce(&Path, &FakeSystem, &HealthStub, &AiStub),
        mut routes: Vec<(String, StubRoute)>,
    ) -> Fixture {
        let dir = std::env::temp_dir().join(format!("hc-admin-ui-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let paths = Paths {
            home: dir.clone(),
            server_exe: dir.join("QuantitativeTradeServer.exe"),
            data: dir.join("data"),
        };
        let fake = Arc::new(FakeSystem::new(paths));
        let health = HealthStub::new();
        let ai = AiStub::new();
        setup(&dir, &fake, &health, &ai);
        routes.extend([
            (
                format!("GET http://127.0.0.1:{PORT}/api/v1/health"),
                health.route(fake.clone()),
            ),
            (format!("POST {AI_URL}/chat/completions"), ai.route()),
        ]);
        let network = Arc::new(StubNetwork::new(routes));
        let clipboard = Arc::new(MemoryClipboard::new(None));
        let system: Arc<dyn System> = fake.clone();
        let mut config = EngineConfig::new(Root::of::<hc_admin::App>());
        config.viewport = size(Points(1060.0), Points(780.0));
        config.network = Some(network.clone());
        config.context = EngineContext::default().with(system);
        config.clipboard = Some(clipboard.clone());
        let app = Headless::start(config).unwrap();
        Fixture {
            app,
            dir,
            fake,
            ai,
            clipboard,
            network,
        }
    }

    fn data(&self) -> PathBuf {
        self.dir.join("data")
    }

    fn config_text(&self) -> String {
        fs::read_to_string(self.data().join("config.json")).unwrap()
    }

    fn config_json(&self) -> Value {
        serde_json::from_str(&self.config_text()).unwrap()
    }

    fn token_text(&self) -> String {
        fs::read_to_string(self.data().join("token.txt")).unwrap()
    }

    fn shows(&self, text: &str) -> bool {
        self.app.screen().shows(text)
    }

    /// Whether any text on screen contains `needle`.
    fn shows_part(&self, needle: &str) -> bool {
        self.app
            .screen()
            .texts()
            .iter()
            .any(|text| text.contains(needle))
    }

    fn wait_for(&mut self, selector: &str) {
        self.app.wait_for(selector).unwrap();
    }
}

fn write_config_raw(dir: &Path, text: &str) {
    let data = dir.join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("config.json"), text).unwrap();
}

fn write_config(dir: &Path, port: u16, base_url: &str, model: &str, key: &str) {
    let config = json!({
        "port": port,
        "ai": { "base_url": base_url, "model": model, "key": key },
    });
    write_config_raw(
        dir,
        &(serde_json::to_string_pretty(&config).unwrap() + "\n"),
    );
}

fn write_token(dir: &Path, token: &str) {
    let data = dir.join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("token.txt"), token).unwrap();
}

fn set_text(app: &mut Headless, id: &str, text: &str) {
    let selector = format!("id:{id}");
    app.clear(&selector).unwrap();
    if !text.is_empty() {
        app.type_text(&selector, text).unwrap();
    }
}

fn research_fixture(name: &str, replies: Vec<(&str, u16, Value)>) -> Fixture {
    let routes = replies
        .into_iter()
        .map(|(route, status, body)| {
            let (method, path) = route.split_once(' ').unwrap();
            let mut response = StubResponse::default();
            response.status = status;
            response.body = body.to_string().into_bytes();
            (
                format!("{method} http://127.0.0.1:{PORT}/api/v1/{path}"),
                StubRoute::Response(response),
            )
        })
        .collect();
    let mut fx = Fixture::with_routes(
        name,
        |dir, fake, health, _| {
            write_config(dir, PORT, AI_URL, AI_MODEL, "");
            write_token(dir, TOKEN);
            health.ok("0.1.0", None);
            fake.set_pid(Some(4242));
        },
        routes,
    );
    fx.wait_for("运行中");
    fx.app.press("量化研究").unwrap();
    fx
}

#[test]
fn research_screens_then_backtests_the_selected_symbol() {
    let spec = quant_core::template::macd("sz159915");
    let mut fx = research_fixture(
        "research",
        vec![
            (
                "GET screener/status",
                200,
                json!({"as_of":"2026-01-09", "rows":21, "symbols":22, "running":false, "done":0, "total":0, "failed":0}),
            ),
            (
                "POST screener/query",
                200,
                json!({"as_of":"2026-01-09", "total":1, "rows":[{
                    "symbol":"sz159915", "name":"创业板ETF", "price":2.468, "change":1.25, "amount":230000000, "days":900, "return20":4.2
                }]}),
            ),
            ("GET templates?symbol=sz159915", 200, json!([{"spec":spec}])),
            (
                "POST backtests",
                200,
                json!({"as_of":"2026-01-09", "stale":true, "rules":["日线交叉"], "metrics":{
                    "start":"2025-01-03", "end":"2026-01-09", "initial_cash":100000, "final_equity":112500,
                    "total_return":0.125, "benchmark_return":0.05, "annualized_return":0.12, "max_drawdown":0.08,
                    "sharpe":1.3, "trades":5, "wins":3, "holding":true, "fees":120
                }}),
            ),
        ],
    );
    fx.wait_for("2026-01-09   ·   可筛选 21 / 22 只");
    fx.app.press("ETF").unwrap();
    fx.app.press("20 日涨幅").unwrap();
    fx.app.press("筛选前 10 只").unwrap();
    fx.wait_for("创业板ETF");
    assert!(fx.shows("+1.25%"));
    assert!(fx.shows("20日 +4.20%"));
    fx.app.press("创业板ETF").unwrap();
    fx.app.press("MACD").unwrap();
    fx.app.press("运行回测").unwrap();
    fx.wait_for("+12.50%");
    assert!(fx.shows_part("更新失败，使用缓存"));
    assert!(fx.shows("8.00%"));
    let requests = fx.network.requests();
    for request in &requests {
        assert!(
            request
                .headers
                .iter()
                .any(|(key, value)| key.eq_ignore_ascii_case("authorization")
                    && value == &format!("Bearer {TOKEN}"))
        );
        assert!(!request.url.ends_with("/sync"));
    }
    let posted = |path: &str| -> Value {
        let request = requests
            .iter()
            .find(|request| request.url.ends_with(path))
            .unwrap();
        let HttpBody::Bytes(bytes) = &request.body else {
            panic!("missing JSON")
        };
        serde_json::from_slice(bytes).unwrap()
    };
    assert_eq!(posted("/query")["sort"], "return20");
    assert_eq!(posted("/query")["kind"], "etf");
    assert_eq!(posted("/backtests")["spec"], json!(spec));
    fx.app.press("服务管理").unwrap();
    fx.wait_for("运行中");
}

#[test]
fn research_handles_empty_history_sync_and_invalid_symbols() {
    let mut fx = research_fixture(
        "empty-history",
        vec![
            (
                "GET screener/status",
                200,
                json!({"rows":0, "symbols":0, "running":false, "done":0, "total":0, "failed":0}),
            ),
            (
                "POST screener/query",
                404,
                json!({"error":"还没有选股数据，请先运行一次同步"}),
            ),
            (
                "POST screener/sync",
                202,
                json!({"rows":0, "symbols":22, "running":true, "phase":"history", "done":5, "total":22, "failed":1}),
            ),
        ],
    );
    fx.wait_for("暂无日线快照，请先同步");
    fx.app.press("筛选前 10 只").unwrap();
    fx.wait_for("还没有选股数据，请先运行一次同步");
    set_text(&mut fx.app, "research-symbol", "123");
    fx.app.press("运行回测").unwrap();
    fx.wait_for("请输入 sh 或 sz 加 6 位数字，如 sh510300");
    fx.app.press("同步并开启自动补数").unwrap();
    fx.wait_for("补齐日线   5/22   失败 1");
    assert!(!fx.shows("同步并开启自动补数"));
}

#[test]
fn starts_a_stopped_server_and_shows_it_running() {
    let mut fx = Fixture::start("start", |dir, _, health, _| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
        health.ok("0.1.0", Some(AI_MODEL));
    });
    fx.wait_for("已停止");
    assert!(fx.shows("http://127.0.0.1:18787"));
    assert!(!fx.shows("未配置"));

    fx.app.press("启动").unwrap();
    fx.wait_for("启动中…");
    assert_eq!(fx.fake.calls(), ["start 18787"]);

    fx.app
        .wait_for_within("运行中", Duration::from_secs(5))
        .unwrap();
    assert!(fx.shows("0.1.0"));
    assert!(fx.shows(AI_MODEL));
    assert!(fx.shows("4243"));

    // Every health check carries the bearer token, and the window never shows it.
    let requests = fx.network.requests();
    let checks: Vec<_> = requests
        .iter()
        .filter(|request| request.url.ends_with("/api/v1/health"))
        .collect();
    assert!(!checks.is_empty());
    let expected = format!("Bearer {TOKEN}");
    for check in checks {
        assert!(check.headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("authorization") && value == &expected
        }));
    }
    assert!(
        fx.app
            .screen()
            .texts()
            .iter()
            .all(|text| !text.contains(TOKEN))
    );
}

#[test]
fn stops_a_running_server() {
    let mut fx = Fixture::start("stop", |dir, fake, health, _| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
        health.ok("0.1.0", Some(AI_MODEL));
        fake.set_pid(Some(4242));
    });
    fx.wait_for("运行中");
    assert!(fx.shows("4242"));

    // The start button is inert while the server runs.
    fx.app.press("启动").unwrap();
    assert!(fx.fake.calls().is_empty());

    fx.app.press("停止").unwrap();
    fx.wait_for("已停止");
    assert_eq!(fx.fake.calls(), ["stop"]);
    assert!(!fx.shows("4242"));
}

#[test]
fn reports_a_server_that_does_not_answer() {
    let mut fx = Fixture::start("silent", |dir, fake, _, _| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
        fake.set_pid(Some(4242));
    });
    fx.wait_for("无响应");
    assert!(fx.shows("4242"));
    assert!(fx.shows("停止"));
    assert!(fx.shows("重启"));
}

#[test]
fn a_start_that_never_answers_becomes_not_responding() {
    let mut fx = Fixture::start("grace", |dir, fake, _, _| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
        fake.set_start_timeout(Duration::from_millis(1500));
    });
    fx.wait_for("已停止");
    fx.app.press("启动").unwrap();
    fx.wait_for("启动中…");
    fx.wait_for("无响应");
    fx.wait_for("服务没有响应，可以重启试试");
    assert_eq!(fx.fake.calls(), ["start 18787"]);
}

#[test]
fn reports_a_start_that_fails() {
    let mut fx = Fixture::start("fail", |dir, fake, _, _| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
        fake.fail_start("端口 18787 已被其他程序占用");
    });
    fx.wait_for("已停止");
    fx.app.press("启动").unwrap();
    fx.wait_for("端口 18787 已被其他程序占用");
    assert!(fx.shows("已停止"));
}

#[test]
fn checks_and_saves_the_config_and_offers_a_restart() {
    let raw = "{\n  \"port\": 18787,\n  \"ai\": {\n    \"base_url\": \"http://127.0.0.1:11434/v1\",\n    \"model\": \"qwen2.5:7b\",\n    \"key\": \"sk-file-key-0001\",\n    \"temperature\": 0.2\n  },\n  \"theme\": \"dark\"\n}\n";
    let mut fx = Fixture::start("config", |dir, fake, health, _| {
        write_config_raw(dir, raw);
        write_token(dir, TOKEN);
        health.ok("0.1.0", Some(AI_MODEL));
        fake.set_pid(Some(4242));
    });
    fx.wait_for("运行中");
    // The stored key shows only as "set".
    assert!(fx.shows("已设置"));
    assert!(!fx.shows_part(KEY));

    // A bad port is refused before anything is written.
    set_text(&mut fx.app, "port", "abc");
    fx.app.press("保存配置").unwrap();
    fx.wait_for("端口应为 1 到 65535 之间的整数");
    assert_eq!(fx.config_text(), raw);

    set_text(&mut fx.app, "port", "18787");
    set_text(&mut fx.app, "ai-url", "not-a-url");
    fx.app.press("保存配置").unwrap();
    fx.wait_for("AI 地址应以 http:// 或 https:// 开头，并包含主机名");
    assert_eq!(fx.config_text(), raw);

    // A good change is saved; unknown fields and the key stay.
    set_text(&mut fx.app, "ai-url", AI_URL);
    set_text(&mut fx.app, "ai-model", "qwen2.5:14b");
    fx.app.press("保存配置").unwrap();
    fx.wait_for("已保存，重启服务后生效");
    fx.wait_for("配置已更改，重启服务后生效");
    assert!(fx.shows("立即重启"));
    let config = fx.config_json();
    assert_eq!(config["port"], 18787);
    assert_eq!(config["ai"]["model"], "qwen2.5:14b");
    assert_eq!(config["ai"]["key"], KEY);
    assert_eq!(config["ai"]["temperature"], 0.2);
    assert_eq!(config["theme"], "dark");
    assert!(!fx.shows_part(KEY));

    // The offered restart stops and starts the server; the hint goes away.
    fx.app.press("立即重启").unwrap();
    fx.app
        .wait_for_gone("立即重启", Duration::from_secs(5))
        .unwrap();
    fx.wait_for("运行中");
    assert_eq!(fx.fake.calls(), ["stop", "start 18787"]);
    assert!(!fx.shows("配置已更改，重启服务后生效"));
    assert!(!fx.shows_part(KEY));
}

#[test]
fn first_run_shows_defaults_and_makes_a_token() {
    let mut fx = Fixture::start("fresh", |_, _, _, _| {});
    fx.wait_for("已停止");
    fx.wait_for("text:8787");
    assert!(fx.shows("首次启动服务时自动生成"));
    assert!(fx.shows("未设置"));
    assert!(fx.shows("暂无日志"));
    assert!(!fx.shows("复制"));
    // The admin writes nothing until asked; the server makes the config.
    assert!(!fx.data().join("config.json").exists());

    fx.app.press("生成令牌").unwrap();
    fx.wait_for("令牌已生成，请用新令牌连接手机");
    let token = fx.token_text();
    assert_eq!(token.len(), 64);
    assert!(fx.shows(&masked(&token)));
    assert!(fx.shows("重新生成"));
    assert!(
        fx.app
            .screen()
            .texts()
            .iter()
            .all(|text| !text.contains(&token))
    );
}

#[test]
fn copies_and_regenerates_the_token_after_asking() {
    let mut fx = Fixture::start("token", |dir, _, _, _| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
    });
    fx.wait_for("已停止");
    assert!(fx.shows("0123••••••••cdef"));
    assert!(
        fx.app
            .screen()
            .texts()
            .iter()
            .all(|text| !text.contains(TOKEN))
    );

    fx.app.press("复制").unwrap();
    fx.wait_for("已复制到剪贴板");
    assert_eq!(fx.clipboard.text().as_deref(), Some(TOKEN));

    // Regenerating asks first, and cancelling changes nothing.
    fx.app.press("重新生成").unwrap();
    fx.wait_for("重新生成后，手机需要用新令牌重新连接。");
    assert_eq!(fx.token_text(), TOKEN);
    fx.app.press("取消").unwrap();
    fx.app
        .wait_for_gone(
            "重新生成后，手机需要用新令牌重新连接。",
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(fx.token_text(), TOKEN);

    fx.app.press("重新生成").unwrap();
    fx.wait_for("确认重新生成");
    fx.app.press("确认重新生成").unwrap();
    fx.wait_for("令牌已更新，请用新令牌连接手机");
    let token = fx.token_text();
    assert_ne!(token, TOKEN);
    assert_eq!(token.len(), 64);
    assert!(fx.shows(&masked(&token)));
    assert!(
        fx.app
            .screen()
            .texts()
            .iter()
            .all(|text| !text.contains(&token))
    );
    assert!(!fx.shows("0123••••••••cdef"));
}

#[test]
fn selects_a_model_and_tests_responses() {
    let reply = |body: Value| {
        let mut response = StubResponse::default();
        response.body = body.to_string().into_bytes();
        response.status = 200;
        StubRoute::Response(response)
    };
    let routes = vec![
        (
            format!("GET {AI_URL}/models"),
            reply(json!({"data":[{"id":"gpt-6.2-sol"}]})),
        ),
        (
            format!("POST {AI_URL}/responses"),
            reply(
                json!({"status":"completed", "output":[{"type":"message","content":[{"type":"output_text","text":"OK"}]}]}),
            ),
        ),
    ];
    let mut fx = Fixture::with_routes(
        "responses",
        |dir, _, _, _| {
            write_config(dir, PORT, AI_URL, AI_MODEL, KEY);
        },
        routes,
    );
    fx.wait_for("已停止");
    fx.app.press("获取模型").unwrap();
    fx.wait_for("gpt-6.2-sol");
    fx.app.press("gpt-6.2-sol").unwrap();
    fx.app.press("测试 AI 连接").unwrap();
    fx.wait_for("连接成功：gpt-6.2-sol 已回复");
    fx.app.press("保存配置").unwrap();
    fx.wait_for("已保存");
    assert_eq!(fx.config_json()["ai"]["protocol"], "responses");
    assert_eq!(fx.config_json()["ai"]["model"], "gpt-6.2-sol");
    assert!(!fx.shows_part(KEY));
}

#[test]
fn saves_and_tests_anthropic_messages() {
    let reply = |body: Value| {
        let mut response = StubResponse::default();
        response.body = body.to_string().into_bytes();
        response.status = 200;
        StubRoute::Response(response)
    };
    let routes = vec![
        (
            format!("GET {AI_URL}/models"),
            reply(json!({"data":[{"id":"test-claude"}]})),
        ),
        (
            format!("POST {AI_URL}/messages"),
            reply(json!({"content":[{"type":"text","text":"OK"}],"stop_reason":"end_turn"})),
        ),
    ];
    let mut fx = Fixture::with_routes(
        "anthropic",
        |dir, _, _, _| write_config(dir, PORT, AI_URL, AI_MODEL, KEY),
        routes,
    );
    fx.wait_for("已停止");
    fx.app.press("Anthropic Messages").unwrap();
    fx.app.press("获取模型").unwrap();
    fx.wait_for("test-claude");
    fx.app.press("test-claude").unwrap();
    fx.app.press("测试 AI 连接").unwrap();
    fx.wait_for("连接成功：test-claude 已回复");
    for request in fx
        .network
        .requests()
        .iter()
        .filter(|request| request.url.starts_with(AI_URL))
    {
        assert!(
            request
                .headers
                .iter()
                .any(|(name, value)| name.eq_ignore_ascii_case("x-api-key") && value == KEY)
        );
        assert!(request.headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("anthropic-version") && value == "2023-06-01"
        }));
        assert!(
            !request
                .headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        );
    }
    fx.app.press("保存配置").unwrap();
    fx.wait_for("已保存");
    assert_eq!(fx.config_json()["ai"]["protocol"], "anthropic");
}

#[test]
fn prompt_suggestions_require_acceptance_and_save() {
    let mut fx = Fixture::start("prompt", |dir, _, _, ai| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
        let reply = json!({ "prompt": "优先分析现金流" }).to_string();
        ai.replies(200, json!({"choices":[{"message":{"content":reply}}]}));
    });
    fx.wait_for("已停止");
    fx.app.press("Chat Completions").unwrap();
    let path = fx.dir.join("data/analysis-prompt.txt");
    set_text(&mut fx.app, "analysis-prompt", "原始分析要求");
    fx.app.press("保存提示词").unwrap();
    set_text(&mut fx.app, "prompt-request", "关注现金流");
    fx.app.press("AI 帮我修改").unwrap();
    fx.wait_for("采用建议");
    fx.app.press("采用建议").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "原始分析要求");
    fx.app.press("保存提示词").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "优先分析现金流");
    fx.app.press("恢复默认").unwrap();
    fx.app.press("保存提示词").unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        include_str!("../src/ui/analysis-default.txt").trim()
    );
}

#[test]
fn tests_the_ai_connection() {
    let mut fx = Fixture::start("ai", |dir, _, _, ai| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "sk-ai-secret-1234");
        write_token(dir, TOKEN);
        ai.replies(
            200,
            json!({ "choices": [{ "message": { "role": "assistant", "content": "ok" } }] }),
        );
    });
    fx.wait_for("已停止");
    fx.app.press("Chat Completions").unwrap();
    fx.app.press("测试 AI 连接").unwrap();
    fx.wait_for("连接成功：qwen2.5:7b 已回复");
    let requests = fx.network.requests();
    let ask = requests
        .iter()
        .find(|request| request.url == format!("{AI_URL}/chat/completions"))
        .unwrap();
    assert_eq!(ask.method, "POST");
    assert!(ask.headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("authorization") && value == "Bearer sk-ai-secret-1234"
    }));
    assert!(!fx.shows_part("sk-ai-secret-1234"));

    fx.ai.replies(
        401,
        json!({ "error": { "message": "Incorrect API key provided" } }),
    );
    fx.app.press("测试 AI 连接").unwrap();
    fx.wait_for("连接失败：密钥无效（HTTP 401）");

    fx.ai.fail();
    fx.app.press("测试 AI 连接").unwrap();
    fx.app
        .wait_for("text:/连接失败：connection refused/")
        .unwrap();

    // Nothing to test without an address and a model.
    set_text(&mut fx.app, "ai-url", "");
    set_text(&mut fx.app, "ai-model", "");
    fx.app.press("测试 AI 连接").unwrap();
    fx.wait_for("请先填写 AI 地址和模型名称");
}

#[test]
fn saves_replaces_and_deletes_the_ai_key() {
    let mut fx = Fixture::start("key", |dir, _, _, _| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
    });
    fx.wait_for("已停止");
    assert!(fx.shows("未设置"));

    set_text(&mut fx.app, "ai-key", "sk-first-key-0001");
    fx.app.press("保存密钥").unwrap();
    fx.wait_for("密钥已保存");
    assert_eq!(fx.config_json()["ai"]["key"], "sk-first-key-0001");
    assert!(fx.shows("已设置"));
    fx.wait_for("替换");
    fx.app
        .wait_for_gone("id:ai-key", Duration::from_secs(5))
        .unwrap();
    assert!(!fx.shows_part("sk-first-key-0001"));

    fx.app.press("替换").unwrap();
    fx.wait_for("id:ai-key");
    set_text(&mut fx.app, "ai-key", "sk-second-key-0002");
    fx.app.press("保存密钥").unwrap();
    fx.wait_for("密钥已保存");
    assert_eq!(fx.config_json()["ai"]["key"], "sk-second-key-0002");

    fx.app.press("删除").unwrap();
    fx.wait_for("密钥已删除");
    let config = fx.config_json();
    assert_eq!(config["ai"]["key"], "");
    assert_eq!(config["port"], PORT);
    assert_eq!(config["ai"]["model"], AI_MODEL);
    assert!(fx.shows("未设置"));
    fx.wait_for("id:ai-key");
}

#[test]
fn a_new_key_while_running_needs_a_restart() {
    let mut fx = Fixture::start("key-live", |dir, fake, health, _| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
        health.ok("0.1.0", Some(AI_MODEL));
        fake.set_pid(Some(4242));
    });
    fx.wait_for("运行中");
    set_text(&mut fx.app, "ai-key", "sk-live-key-0003");
    fx.app.press("保存密钥").unwrap();
    fx.wait_for("密钥已保存，重启服务后生效");
    assert!(fx.shows("立即重启"));
    assert_eq!(fx.config_json()["ai"]["key"], "sk-live-key-0003");
    assert!(!fx.shows_part("sk-live-key-0003"));
}

#[test]
fn a_malformed_config_is_reported_and_can_be_saved_over() {
    let mut fx = Fixture::start("broken", |dir, _, _, _| {
        write_config_raw(dir, "{ \"port\": ");
        write_token(dir, TOKEN);
    });
    fx.wait_for("已停止");
    fx.app.wait_for("text:/config\\.json 格式不正确/").unwrap();
    fx.app.press("保存配置").unwrap();
    fx.wait_for("已保存");
    let config = fx.config_json();
    assert_eq!(config["port"], 8787);
    assert_eq!(config["ai"]["model"], "");
}

#[test]
fn shows_the_recent_log_and_refreshes_it() {
    let mut fx = Fixture::start("log", |dir, _, _, _| {
        write_config(dir, PORT, AI_URL, AI_MODEL, "");
        write_token(dir, TOKEN);
        let logs = dir.join("data").join("logs");
        fs::create_dir_all(&logs).unwrap();
        let text: String = (1..=20).map(|i| format!("line {i}\n")).collect();
        fs::write(logs.join("server.log"), text).unwrap();
    });
    fx.wait_for("已停止");
    fx.wait_for("line 20");
    assert!(fx.shows("line 10"));
    assert!(!fx.shows("line 9"));

    let log = fx.data().join("logs").join("server.log");
    let mut text = fs::read_to_string(&log).unwrap();
    text.push_str("new line\n");
    fs::write(&log, text).unwrap();
    fx.app.press("刷新").unwrap();
    fx.wait_for("new line");
    assert!(!fx.shows("line 10"));
}
