//! The admin's HTTP calls to the local service and the AI provider.

use std::{future::Future, pin::pin, task::Poll, time::Duration};

use nsh_core::prelude::*;
use quant_core::{
    backtest::Metrics,
    screener::{Screen, ScreenRow},
    strategy::StrategySpec,
};
use serde::Deserialize;
use serde_json::{Value, json};

const HEALTH_WAIT: Duration = Duration::from_millis(1500);
/// A local model may be loading; a cloud one answers in a second or two.
const AI_WAIT: Duration = Duration::from_secs(30);
const MAX_DETAIL: usize = 80;

/// What the running server reports about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub version: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Health {
    Ok(Info),
    /// The server answered, but not to this token.
    Unauthorized,
    /// No usable answer.
    Unreachable,
}

#[derive(Deserialize)]
struct Body {
    service: String,
    version: String,
    model: Option<String>,
}

pub async fn health(port: u16, token: &str) -> Health {
    let request = HttpRequest::get(format!("http://127.0.0.1:{port}/api/v1/health"))
        .header("Authorization", format!("Bearer {token}"));
    let Some(Ok(response)) = within(fetch(request), HEALTH_WAIT).await else {
        return Health::Unreachable;
    };
    if response.status() == 401 {
        return Health::Unauthorized;
    }
    if !response.ok() {
        return Health::Unreachable;
    }
    match serde_json::from_slice::<Body>(&response.body) {
        Ok(body) if body.service == "hc-server" => Health::Ok(Info {
            version: body.version,
            model: body.model,
        }),
        _ => Health::Unreachable,
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct Client {
    pub port: u16,
    pub token: String,
}

#[derive(Deserialize)]
pub(crate) struct SyncStatus {
    pub running: bool,
    pub phase: Option<String>,
    pub done: usize,
    pub total: usize,
    pub failed: usize,
    pub last_error: Option<String>,
    pub as_of: Option<String>,
    pub rows: usize,
    pub symbols: usize,
}

#[derive(Deserialize)]
pub(crate) struct Matches {
    pub as_of: String,
    pub total: usize,
    pub rows: Vec<ScreenRow>,
}

#[derive(Deserialize)]
struct Template {
    spec: StrategySpec,
}

#[derive(Deserialize)]
pub(crate) struct Report {
    pub as_of: String,
    pub stale: bool,
    pub metrics: Metrics,
    pub rules: Vec<String>,
}

impl Client {
    async fn request<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, String> {
        let url = format!("http://127.0.0.1:{}/api/v1/{path}", self.port);
        let request = match body {
            None => HttpRequest::get(url),
            Some(body) => {
                HttpRequest::post(url, body.to_string()).header("Content-Type", "application/json")
            }
        }
        .header("Authorization", format!("Bearer {}", self.token));
        let response = within(fetch(request), Duration::from_secs(60))
            .await
            .ok_or("服务请求超时，请检查服务状态")?
            .map_err(|error| format!("连接失败：{}", short(&error)))?;
        if !response.ok() {
            let detail = serde_json::from_slice::<Value>(&response.body)
                .ok()
                .and_then(|body| error_text(&body))
                .unwrap_or_else(|| format!("请求失败（HTTP {}）", response.status()));
            return Err(detail);
        }
        serde_json::from_slice(&response.body).map_err(|_| format!("服务返回格式异常，接口 {path}"))
    }

    pub async fn sync(&self, start: bool) -> Result<SyncStatus, String> {
        if start {
            self.request("screener/sync", Some(json!({}))).await
        } else {
            self.request("screener/status", None).await
        }
    }

    pub async fn screen(&self, screen: &Screen) -> Result<Matches, String> {
        self.request("screener/query", Some(json!(screen))).await
    }

    pub async fn backtest(&self, symbol: &str, name: &str) -> Result<Report, String> {
        let templates: Vec<Template> = self
            .request(&format!("templates?symbol={symbol}"), None)
            .await?;
        let chosen = templates
            .into_iter()
            .find(|item| item.spec.name == name && item.spec.symbol == symbol)
            .ok_or("服务未提供该标的的策略模板")?;
        self.request("backtests", Some(json!({"spec": chosen.spec})))
            .await
    }
}

/// Asks the model for a one-token reply to see that the address, model and
/// key work. The answer is one line for the window, key never included.
pub async fn test_ai(base_url: &str, model: &str, key: &str) -> Result<String, String> {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": "ping" }],
        "max_tokens": 1,
        "stream": false,
    });
    let mut request =
        HttpRequest::post(url, body.to_string()).header("Content-Type", "application/json");
    if !key.is_empty() {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let response = within(fetch(request), AI_WAIT)
        .await
        .ok_or_else(|| "连接失败：等待超时".to_owned())?
        .map_err(|error| format!("连接失败：{}", short(&error)))?;
    let status = response.status();
    let text = response.text();
    if response.ok() {
        return match serde_json::from_str::<Value>(&text) {
            Ok(value) if value.get("choices").is_some() => Ok(format!("连接成功：{model} 已回复")),
            Ok(value) => Err(format!(
                "连接失败：{}",
                error_text(&value).unwrap_or_else(|| "AI 服务返回了意外的内容".to_owned())
            )),
            Err(_) => {
                Err("连接失败：AI 服务返回的不是 JSON，请检查地址是否为 OpenAI 兼容接口".to_owned())
            }
        };
    }
    let detail = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| error_text(&value));
    let reason = match status {
        401 => "密钥无效（HTTP 401）".to_owned(),
        403 => "没有访问权限（HTTP 403）".to_owned(),
        404 => "接口不存在（HTTP 404），请检查地址和模型名称".to_owned(),
        _ => match detail {
            Some(detail) => format!("AI 服务返回 HTTP {status}：{detail}"),
            None => format!("AI 服务返回 HTTP {status}"),
        },
    };
    Err(format!("连接失败：{reason}"))
}

/// The `error` message of an OpenAI-style answer, short enough for a line.
fn error_text(value: &Value) -> Option<String> {
    let error = value.get("error")?;
    let text = error
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| error.as_str())?
        .trim();
    (!text.is_empty()).then(|| short(text))
}

fn short(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() > MAX_DETAIL {
        let cut: String = one_line.chars().take(MAX_DETAIL).collect();
        format!("{cut}…")
    } else {
        one_line
    }
}

/// Runs `future`, or gives `None` once `wait` passes first; the request is
/// dropped (and with it cancelled) then.
async fn within<F: Future>(future: F, wait: Duration) -> Option<F::Output> {
    let mut future = pin!(future);
    let mut deadline = pin!(timer(wait));
    std::future::poll_fn(move |cx| {
        if let Poll::Ready(output) = future.as_mut().poll(cx) {
            return Poll::Ready(Some(output));
        }
        if deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}
