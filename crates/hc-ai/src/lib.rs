use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    ChatCompletions,
    #[default]
    Responses,
    #[serde(alias = "anthropic_messages")]
    Anthropic,
}

#[derive(Serialize)]
pub struct Message {
    pub role: &'static str,
    pub content: String,
}

impl Protocol {
    pub fn is_chat(&self) -> bool {
        *self == Self::ChatCompletions
    }

    pub fn headers(self, key: &str) -> Vec<(&'static str, String)> {
        let mut headers = Vec::new();
        if self == Self::Anthropic {
            headers.push(("anthropic-version", "2023-06-01".to_owned()));
            if !key.is_empty() {
                headers.push(("x-api-key", key.to_owned()));
            }
        } else if !key.is_empty() {
            headers.push(("Authorization", format!("Bearer {key}")));
        }
        headers
    }

    pub fn endpoint(self, base_url: &str) -> String {
        let path = match self {
            Self::ChatCompletions => "chat/completions",
            Self::Responses => "responses",
            Self::Anthropic => "messages",
        };
        format!("{}/{path}", base_url.trim_end_matches('/'))
    }

    pub fn request(self, model: &str, instructions: &str, messages: &[Message]) -> Value {
        match self {
            Self::ChatCompletions => {
                let mut conversation = vec![json!({"role":"system", "content":instructions})];
                conversation.extend(messages.iter().map(|message| json!(message)));
                json!({"model":model, "messages":conversation, "response_format":{"type":"json_object"}})
            }
            Self::Responses => json!({
                "model":model, "instructions":instructions, "input":messages,
                "store":false, "stream":true,
            }),
            Self::Anthropic => json!({
                "model":model, "system":instructions, "messages":messages,
                "max_tokens":4096, "stream":false,
            }),
        }
    }

    pub fn reply(self, body: &str) -> Result<String, String> {
        let parsed = serde_json::from_str::<Value>(body);
        if self == Self::Responses
            && parsed.is_err()
            && body.lines().any(|line| line.starts_with("data:"))
        {
            return streamed_reply(body);
        }
        let value = parsed.map_err(|_| "AI 服务返回格式异常，请检查地址和协议")?;
        let text = match self {
            Self::ChatCompletions => value["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            Self::Responses => response_text(&value)?,
            Self::Anthropic => {
                if let Some(message) = value["error"]["message"].as_str() {
                    return Err(message.chars().take(160).collect());
                }
                if let Some(reason) = value["stop_reason"].as_str()
                    && !matches!(reason, "end_turn" | "stop_sequence")
                {
                    return Err(format!("AI 响应未完成（{reason}）"));
                }
                value["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|part| part["type"] == "text")
                    .filter_map(|part| part["text"].as_str())
                    .collect()
            }
        };
        require_text(text)
    }
}

fn require_text(text: String) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("AI 模型没有返回内容".to_owned());
    }
    Ok(text)
}

fn response_text(value: &Value) -> Result<String, String> {
    if let Some(message) = value["error"]["message"].as_str() {
        return Err(message.chars().take(160).collect());
    }
    if let Some(status) = value["status"].as_str()
        && status != "completed"
    {
        return Err(format!("AI 响应未完成（{status}）"));
    }
    if let Some(text) = value["output_text"].as_str() {
        return Ok(text.to_owned());
    }
    Ok(value["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "message")
        .flat_map(|item| item["content"].as_array().into_iter().flatten())
        .filter(|part| part["type"] == "output_text")
        .filter_map(|part| part["text"].as_str())
        .collect())
}

fn streamed_reply(body: &str) -> Result<String, String> {
    let mut text = String::new();
    for data in body
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim))
    {
        if data == "[DONE]" {
            return require_text(text);
        }
        if data.is_empty() {
            continue;
        }
        let event: Value = serde_json::from_str(data).map_err(|_| "AI 返回了无效的流事件")?;
        match event["type"].as_str() {
            Some("response.output_text.delta") => {
                text.push_str(event["delta"].as_str().unwrap_or_default())
            }
            Some("response.completed") => {
                let complete = response_text(&event["response"])?;
                return require_text(if complete.is_empty() { text } else { complete });
            }
            Some("error" | "response.failed" | "response.incomplete") => {
                let reason = event["response"]["error"]["message"]
                    .as_str()
                    .or_else(|| event["message"].as_str())
                    .unwrap_or("AI 响应未完成");
                return Err(reason.chars().take(160).collect());
            }
            _ => {}
        }
    }
    Err("AI 响应流提前结束".to_owned())
}
