//! The HTTP calls the admin makes: the server's health and the AI model's
//! connection test.

use std::{future::Future, pin::pin, task::Poll, time::Duration};

use nsh_core::prelude::*;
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
