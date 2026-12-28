//! The server's API, as the app uses it.

use chrono::NaiveDate;
use nsh_core::prelude::*;
use quant_core::{
    backtest::BacktestResult,
    screener::{Screen, ScreenRow},
    strategy::StrategySpec,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    base: String,
    token: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Health {
    pub service: String,
    pub version: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Instrument {
    pub symbol: String,
    pub name: String,
}

/// The latest price of a share, an ETF or an index.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Quote {
    pub symbol: String,
    pub name: String,
    pub date: NaiveDate,
    pub price: f64,
    pub prev_close: f64,
    /// In percent.
    pub change_pct: f64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    /// In yuan.
    pub amount: f64,
    /// In percent.
    pub turnover: Option<f64>,
    pub pe: Option<f64>,
    pub pb: Option<f64>,
    /// In yuan.
    pub market_cap: Option<f64>,
}

/// Daily bars in columns, oldest first; volume in shares.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Chart {
    /// The data could not be brought up to date.
    pub stale: bool,
    pub dates: Vec<NaiveDate>,
    pub open: Vec<f64>,
    pub high: Vec<f64>,
    pub low: Vec<f64>,
    pub close: Vec<f64>,
    pub volume: Vec<i64>,
}

/// A strategy with its rules in words.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Explained {
    pub rules: Vec<String>,
    pub spec: StrategySpec,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Draft {
    pub id: i64,
    pub status: String,
    pub rules: Vec<String>,
    pub spec: Option<StrategySpec>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Saved {
    pub id: i64,
    pub version: i64,
    pub spec: StrategySpec,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Report {
    pub as_of: NaiveDate,
    pub stale: bool,
    #[serde(flatten)]
    pub result: BacktestResult,
}

/// The rows a screen matched, and the day they are from.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ScreenReply {
    pub as_of: NaiveDate,
    pub total: usize,
    pub rows: Vec<ScreenRow>,
}

/// What the server's whole-market sync is doing.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SyncStatus {
    pub running: bool,
    /// `"universe"`, `"quotes"` or `"history"` while a phase runs.
    pub phase: Option<String>,
    pub done: usize,
    pub total: usize,
    pub failed: usize,
    pub last_error: Option<String>,
    pub errors: Vec<SyncError>,
    pub as_of: Option<NaiveDate>,
    pub rows: usize,
    pub symbols: usize,
    /// Unix seconds.
    pub last_success: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SyncError {
    pub symbol: Option<String>,
    pub error: String,
}

impl Server {
    /// Accepts HTTPS addresses, and plain HTTP only for this machine.
    pub fn new(address: &str, token: &str) -> Result<Self, String> {
        let address = address.trim().trim_end_matches('/');
        let (scheme, host) = address.split_once("://").unwrap_or_default();
        let name = host.split(':').next().unwrap_or_default();
        let allowed = match scheme {
            "https" => !name.is_empty(),
            "http" => matches!(name, "127.0.0.1" | "localhost"),
            _ => false,
        };
        if !allowed || host.contains(['/', '?', '#', '@']) {
            return Err("地址应为 https://主机名".to_owned());
        }
        Ok(Self {
            base: format!("{scheme}://{host}/api/v1"),
            token: token.trim().to_owned(),
        })
    }

    pub async fn health(&self) -> Result<Health, String> {
        let health: Health = self
            .get("/health")
            .await
            .map_err(|error| match error.as_str() {
                UNREADABLE => "这个地址不是 HcApp 服务".to_owned(),
                _ => error,
            })?;
        if health.service != "hc-server" {
            return Err("这个地址不是 HcApp 服务".to_owned());
        }
        Ok(health)
    }

    pub async fn search(&self, query: &str) -> Result<Vec<Instrument>, String> {
        self.get(&format!("/instruments?q={}", encode(query))).await
    }

    /// In the order asked for, without unknown symbols.
    pub async fn quotes(&self, symbols: &[String]) -> Result<Vec<Quote>, String> {
        self.get(&format!("/quotes?symbols={}", symbols.join(",")))
            .await
    }

    /// `adjusted` history leads up to today's real price without gaps.
    pub async fn chart(&self, symbol: &str, adjusted: bool) -> Result<Chart, String> {
        self.get(&format!("/charts/{symbol}?adjusted={adjusted}"))
            .await
    }

    pub async fn watchlist(&self) -> Result<Vec<String>, String> {
        self.get("/watchlist").await
    }

    /// Replaces the list and gives the one kept.
    pub async fn set_watchlist(&self, symbols: &[String]) -> Result<Vec<String>, String> {
        let request = HttpRequest::new("PUT", format!("{}/watchlist", self.base))
            .header("Content-Type", "application/json")
            .body(json!(symbols).to_string());
        self.send(request).await
    }

    pub async fn templates(&self, symbol: &str) -> Result<Vec<Explained>, String> {
        self.get(&format!("/templates?symbol={symbol}")).await
    }

    pub async fn strategies(&self) -> Result<Vec<Saved>, String> {
        self.get("/strategies").await
    }

    pub async fn save(&self, id: Option<i64>, spec: &StrategySpec) -> Result<Saved, String> {
        self.post("/strategies", json!({ "id": id, "spec": spec }))
            .await
    }

    pub async fn backtest(&self, spec: &StrategySpec, cash: f64) -> Result<Report, String> {
        self.post("/backtests", json!({ "spec": spec, "initial_cash": cash }))
            .await
    }

    pub async fn start_draft(
        &self,
        symbol: &str,
        request: &str,
        current: Option<&StrategySpec>,
    ) -> Result<Draft, String> {
        self.post(
            "/ai/drafts",
            json!({ "symbol": symbol, "request": request, "current": current }),
        )
        .await
    }

    pub async fn draft(&self, id: i64) -> Result<Draft, String> {
        self.get(&format!("/ai/drafts/{id}")).await
    }

    /// The rows `screen` matches; `None` while nothing has been synced yet.
    pub async fn screen(&self, screen: &Screen) -> Result<Option<ScreenReply>, String> {
        let request = HttpRequest::post(
            format!("{}/screener/query", self.base),
            json!(screen).to_string(),
        )
        .header("Content-Type", "application/json");
        let response = self.send_raw(request).await?;
        if response.ok() {
            return serde_json::from_slice(&response.body)
                .map(Some)
                .map_err(|_| UNREADABLE.to_owned());
        }
        if response.status() == 404 {
            return Ok(None);
        }
        Err(explain(&response))
    }

    /// Asks the server to fetch the whole market; answers with where it is.
    pub async fn start_sync(&self) -> Result<SyncStatus, String> {
        let request = HttpRequest::new("POST", format!("{}/screener/sync", self.base));
        self.send(request).await
    }

    pub async fn sync_status(&self) -> Result<SyncStatus, String> {
        self.get("/screener/status").await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        self.send(HttpRequest::new("GET", format!("{}{path}", self.base)))
            .await
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T, String> {
        let request = HttpRequest::post(format!("{}{path}", self.base), body.to_string())
            .header("Content-Type", "application/json");
        self.send(request).await
    }

    async fn send<T: DeserializeOwned>(&self, request: HttpRequest) -> Result<T, String> {
        let response = self.send_raw(request).await?;
        if response.ok() {
            return serde_json::from_slice(&response.body).map_err(|_| UNREADABLE.to_owned());
        }
        Err(explain(&response))
    }

    /// Sends `request` with the token, whatever its answer.
    async fn send_raw(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        let request = request.header("Authorization", format!("Bearer {}", self.token));
        fetch(request)
            .await
            .map_err(|error| format!("连不上服务器：{error}"))
    }
}

/// The server's own words for a failed request, or what its status says.
fn explain(response: &HttpResponse) -> String {
    if response.status() == 401 {
        return "令牌不正确".to_owned();
    }
    let explained = serde_json::from_slice::<Value>(&response.body)
        .ok()
        .and_then(|body| Some(body["error"].as_str()?.to_owned()));
    explained.unwrap_or_else(|| format!("服务器返回 HTTP {}", response.status()))
}

const UNREADABLE: &str = "服务器返回的内容无法识别";

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
