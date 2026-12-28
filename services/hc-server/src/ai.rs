//! Turns a request in plain words into a strategy. The model only ever writes
//! the strategy document; the validator decides whether it is accepted.

use std::time::Duration;

use quant_core::{
    strategy::{self, StrategySpec},
    template,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The first answer and two corrections.
const MAX_ATTEMPTS: usize = 3;

/// A model behind an OpenAI-compatible API: Ollama, llama.cpp or a cloud one.
pub struct Model {
    client: Client,
    base_url: String,
    key: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
struct Message {
    role: &'static str,
    content: String,
}

/// What came of a request, with every raw reply for the record.
pub struct Draft {
    pub replies: Vec<String>,
    pub result: Result<StrategySpec, String>,
}

impl Model {
    pub fn new(base_url: &str, name: &str, key: Option<String>) -> Result<Self, String> {
        let client = Client::builder()
            // A local model may need minutes.
            .timeout(Duration::from_secs(300))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_owned(),
            key,
            name: name.to_owned(),
        })
    }

    async fn chat(&self, messages: &[Message]) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Completion {
            choices: Vec<Choice>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: Reply,
        }
        #[derive(Deserialize)]
        struct Reply {
            content: Option<String>,
        }
        let mut request = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .json(&json!({
                "model": self.name,
                "messages": messages,
                "response_format": { "type": "json_object" },
            }));
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let failed = |error: reqwest::Error| format!("AI 模型请求失败：{}", error.without_url());
        let response = request.send().await.map_err(failed)?;
        let status = response.status();
        let body = response.text().await.map_err(failed)?;
        if !status.is_success() {
            let detail: String = body.chars().take(200).collect();
            return Err(format!("AI 模型返回 HTTP {status}：{detail}"));
        }
        serde_json::from_str::<Completion>(&body)
            .ok()
            .and_then(|completion| completion.choices.into_iter().next())
            .and_then(|choice| choice.message.content)
            .filter(|content| !content.trim().is_empty())
            .ok_or_else(|| "AI 模型没有返回内容".to_owned())
    }

    /// Writes a new strategy, or changes `current`.
    pub async fn draft(
        &self,
        symbol: &str,
        request: &str,
        current: Option<&StrategySpec>,
    ) -> Draft {
        let mut messages = vec![
            Message {
                role: "system",
                content: instructions(),
            },
            Message {
                role: "user",
                content: question(symbol, request, current),
            },
        ];
        let mut replies = Vec::new();
        let mut problem = String::new();
        while replies.len() < MAX_ATTEMPTS {
            let reply = match self.chat(&messages).await {
                Ok(reply) => reply,
                Err(error) => {
                    return Draft {
                        replies,
                        result: Err(error),
                    };
                }
            };
            replies.push(reply.clone());
            match read(&reply, symbol) {
                Answer::Strategy(spec) => {
                    return Draft {
                        replies,
                        result: Ok(*spec),
                    };
                }
                Answer::Unsupported(reason) => {
                    return Draft {
                        replies,
                        result: Err(format!("这个想法暂时无法实现：{reason}")),
                    };
                }
                Answer::Invalid(errors) => problem = errors,
            }
            messages.push(Message {
                role: "assistant",
                content: reply,
            });
            messages.push(Message {
                role: "user",
                content: format!(
                    "这份策略没有通过校验：\n{problem}\n请修正后重新输出完整的 JSON 对象。"
                ),
            });
        }
        Draft {
            replies,
            result: Err(format!("AI 生成的策略未通过校验：{problem}")),
        }
    }
}

enum Answer {
    Strategy(Box<StrategySpec>),
    Unsupported(String),
    Invalid(String),
}

fn read(reply: &str, symbol: &str) -> Answer {
    // Reasoning models may think aloud first, and some wrap JSON in a fence.
    let reply = reply.rsplit("</think>").next().unwrap_or(reply);
    let json = match (reply.find('{'), reply.rfind('}')) {
        (Some(start), Some(end)) if start < end => &reply[start..=end],
        _ => return Answer::Invalid("没有找到 JSON 对象".to_owned()),
    };
    let mut object: Map<String, Value> = match serde_json::from_str(json) {
        Ok(object) => object,
        Err(error) => return Answer::Invalid(format!("JSON 格式不正确：{error}")),
    };
    if let Some(reason) = object.get("unsupported").and_then(Value::as_str) {
        return Answer::Unsupported(reason.to_owned());
    }
    // The user chose the symbol; the model has no say in it.
    object.insert("symbol".to_owned(), symbol.into());
    object.insert("version".to_owned(), strategy::VERSION.into());
    match strategy::parse(&Value::Object(object).to_string()) {
        Ok(spec) => Answer::Strategy(Box::new(spec)),
        Err(errors) => {
            let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
            Answer::Invalid(lines.join("\n"))
        }
    }
}

fn question(symbol: &str, request: &str, current: Option<&StrategySpec>) -> String {
    match current {
        None => format!("标的：{symbol}\n需求：{request}"),
        Some(spec) => format!(
            "标的：{symbol}\n现有策略：\n{}\n修改要求：{request}\n\
             没有提到的部分保持不变，输出修改后的完整策略。",
            serde_json::to_string(spec).expect("a strategy is valid JSON")
        ),
    }
}

fn instructions() -> String {
    let example = serde_json::to_string(&template::dual_ma("sh510300")).expect("valid JSON");
    format!(
        r#"你把用户的交易想法翻译成一份 JSON 策略，用于 A 股和 ETF 的日线回测。只输出一个 JSON 对象，不要输出解释、代码或 Markdown。

顶层字段：version 固定为 1；name 是简短的中文名称；symbol 是标的代码；params 是可调参数；entry 是买入条件；exit 是卖出条件；position 是仓位和风控。

params 每项：{{"name":"英文名","default":数值,"min":数值,"max":数值}}，必须满足 min <= default <= max。用作周期的参数必须是 1 到 500 的整数。

条件是以下四种之一，可以嵌套：
{{"kind":"all","of":[条件,...]}} 全部满足
{{"kind":"any","of":[条件,...]}} 任一满足
{{"kind":"not","of":条件}} 不满足
{{"kind":"compare","left":值,"op":运算符,"right":值}}
运算符：gt 大于，ge 大于等于，lt 小于，le 小于等于，eq 等于，cross_above 上穿，cross_below 下穿。

值是以下四种之一：
{{"kind":"field","field":"close"}} 行情，field 可选 open、high、low、close、volume
{{"kind":"indicator","indicator":"ma","of":"close","window":20}} 指标，of 与 field 的可选值相同，window 可写整数或 {{"param":"参数名"}}
{{"kind":"number","value":30}} 常数
{{"kind":"param","name":"参数名"}} 参数
行情和指标可加 "offset":N 表示 N 个交易日前的值，加 "times":1.5 表示乘以 1.5。

指标：ma 均线，ema 指数均线，rsi（0 到 100），highest 区间最高，lowest 区间最低，std 标准差，ret 区间涨跌幅（小数，5% 是 0.05），atr，boll_upper 和 boll_lower 布林上下轨（2 倍标准差），macd_dif 和 macd_dea（固定 12/26/9，不能写 window）。均量用 ma 并设 "of":"volume"。

注意：highest 和 lowest 包含当天，写“突破前 20 日高点”时必须加 "offset":1。

position：{{"max":1}} 是最大仓位比例，可加 "stop_loss":0.05 表示亏损 5% 卖出，"take_profit":0.2 表示盈利 20% 卖出。用户没有提到就不要加。

entry 和 exit 都必须有。用户只说了买入时，用与买入相反的信号作为 exit。

如果想法需要这里没有的数据或功能（例如新闻、财务数据、分钟线、做空、分批加仓、多只股票轮动），不要用别的条件代替，只输出：{{"unsupported":"一句话说明缺少什么"}}

示例，“5 日均线上穿 20 日均线买入，下穿卖出”：
{example}"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid() -> String {
        serde_json::to_string(&template::dual_ma("sh510300")).unwrap()
    }

    #[test]
    fn reads_json_among_other_text() {
        for reply in [
            valid(),
            format!("```json\n{}\n```", valid()),
            format!("<think>也许 {{\"a\":1}}</think>{}", valid()),
        ] {
            let Answer::Strategy(spec) = read(&reply, "sh600519") else {
                panic!("{reply}")
            };
            assert_eq!(*spec, template::dual_ma("sh600519"));
        }
    }

    #[test]
    fn refuses_what_the_format_does_not_have() {
        let unknown = valid().replacen("\"ma\"", "\"kdj\"", 1);
        assert!(matches!(read(&unknown, "sh600519"), Answer::Invalid(_)));
        assert!(matches!(read("好的", "sh600519"), Answer::Invalid(_)));
        assert!(matches!(
            read(r#"{"unsupported":"缺少新闻数据"}"#, "sh600519"),
            Answer::Unsupported(reason) if reason == "缺少新闻数据"
        ));
    }
}
