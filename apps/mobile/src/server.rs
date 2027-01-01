//! The server's API, as the app uses it.

use chrono::{NaiveDate, NaiveTime};
use nsh_core::prelude::*;
use quant_core::{
    backtest::BacktestResult,
    review::{Review, ReviewPage},
    screener::{Screen, ScreenRow},
    strategy::StrategySpec,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    base: String,
    token: String,
    pub(crate) expired: Option<Signal<bool>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Health {
    #[serde(default)]
    pub briefing: bool,
    pub ticks: Option<TickStatus>,
    #[serde(default)]
    pub alert_push: bool,
    #[serde(default)]
    pub minute_alerts: bool,
    pub service: String,
    pub version: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TickStatus {
    pub trading: bool,
}

#[derive(Clone, PartialEq, Deserialize, Default)]
pub struct TickSeries {
    pub dates: Vec<NaiveDate>,
    pub date: Option<NaiveDate>,
    pub points: Vec<TickPoint>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
pub struct TickPoint {
    pub time: NaiveTime,
    pub price: f64,
    #[serde(default)]
    pub prev_close: f64,
    #[serde(default)]
    pub bids: [Option<(f64, i64)>; 5],
    #[serde(default)]
    pub asks: [Option<(f64, i64)>; 5],
    pub volume: Option<i64>,
    pub amount: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
pub struct Inbox {
    #[serde(default)]
    pub events: Vec<quant_core::watch::Event>,
    #[serde(default)]
    pub price_watches: Vec<PriceWatch>,
    pub alerts: Vec<Alert>,
    pub monitors: Vec<Monitor>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Monitor {
    pub delay_seconds: Option<i64>,
    pub strategy_id: i64,
    pub version: i64,
    pub minutes: u8,
    pub last_bar: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PriceWatch {
    pub strategy_id: i64,
    pub version: i64,
    pub above: bool,
    pub target: f64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Alert {
    pub id: i64,
    pub name: String,
    pub symbol: String,
    pub version: i64,
    pub minutes: u8,
    pub end_time: String,
    pub side: String,
    pub price: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Instrument {
    pub symbol: String,
    pub name: String,
}

/// The latest price of a share, an ETF or an index.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Quote {
    #[serde(default)]
    pub limit_state: quant_core::scan::LimitState,
    #[serde(default)]
    pub bids: [Option<(f64, i64)>; 5],
    #[serde(default)]
    pub asks: [Option<(f64, i64)>; 5],
    pub symbol: String,
    pub name: String,
    pub date: NaiveDate,
    pub time: Option<NaiveTime>,
    pub volume: Option<i64>,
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

/// Bars in columns, oldest first; volume in shares.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Chart {
    /// The data could not be brought up to date.
    pub stale: bool,
    pub dates: Vec<NaiveDate>,
    #[serde(default)]
    pub times: Vec<NaiveTime>,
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
    pub fund_effect: Option<quant_core::screener::FundEffect>,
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
            expired: None,
        })
    }

    pub async fn health(&self) -> Result<Health, String> {
        let health: Health = self
            .get("/health")
            .await
            .map_err(|error| match error.as_str() {
                UNREADABLE => "这个地址不是 QuantitativeTrade 服务".to_owned(),
                _ => error,
            })?;
        if health.service != "hc-server" {
            return Err("这个地址不是 QuantitativeTrade 服务".to_owned());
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

    pub async fn ticks(&self, symbol: &str, day: Option<NaiveDate>) -> Result<TickSeries, String> {
        let query = day.map(|date| format!("?date={date}")).unwrap_or_default();
        self.get(&format!("/ticks/{symbol}{query}")).await
    }

    /// `adjusted` history leads up to today's real price without gaps.
    pub async fn chart(
        &self,
        symbol: &str,
        adjusted: bool,
        minutes: Option<u8>,
    ) -> Result<Chart, String> {
        let mut path = format!("/charts/{symbol}?adjusted={adjusted}");
        if let Some(minutes) = minutes {
            path.push_str(&format!("&minutes={minutes}"));
        }
        let chart: Chart = self.get(&path).await?;
        let count = chart.dates.len();
        if minutes.is_some() && count > 0 && chart.times.is_empty() {
            return Err("当前服务未提供分钟线，请更新服务端".to_owned());
        }
        if chart.times.len() != if minutes.is_some() { count } else { 0 }
            || chart.open.len() != count
            || chart.high.len() != count
            || chart.low.len() != count
            || chart.close.len() != count
            || chart.volume.len() != count
        {
            return Err("K 线数据列长度不一致".to_owned());
        }
        Ok(chart)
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

    pub async fn reviews(&self) -> Result<ReviewPage, String> {
        self.get("/reviews").await
    }

    pub async fn start_review(&self, date: NaiveDate) -> Result<Review, String> {
        self.post("/reviews", json!({"date":date})).await
    }

    pub async fn review(&self, id: i64) -> Result<Review, String> {
        self.get(&format!("/reviews/{id}")).await
    }

    pub async fn inbox(&self) -> Result<Inbox, String> {
        self.get("/alerts").await
    }

    pub async fn price_watch(
        &self,
        key: (i64, i64),
        above: bool,
        target: Option<f64>,
    ) -> Result<Inbox, String> {
        self.post(
            "/alerts/price",
            json!({"strategy_id":key.0,"version":key.1,"above":above,"target":target}),
        )
        .await
    }

    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<Option<Inbox>> {
        use futures_util::StreamExt;
        use std::time::Duration;
        use tokio::time::timeout;
        use tokio_tungstenite::{
            connect_async,
            tungstenite::{Message, client::IntoClientRequest},
        };

        let (sender, receiver) = tokio::sync::watch::channel(None);
        let url = format!("{}/alerts/ws", self.base.replacen("http", "ws", 1));
        let auth = format!("Bearer {}", self.token);
        std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            let Ok(header) = auth.parse::<tokio_tungstenite::tungstenite::http::HeaderValue>()
            else {
                return;
            };
            runtime.block_on(async {
                loop {
                    let Ok(mut request) = url.as_str().into_client_request() else {
                        return;
                    };
                    request
                        .headers_mut()
                        .insert("Authorization", header.clone());
                    let connect = timeout(Duration::from_secs(5), connect_async(request));
                    let result = tokio::select! {
                        _ = sender.closed() => return,
                        result = connect => result,
                    };
                    if let Ok(Ok((mut stream, _))) = result {
                        loop {
                            let frame = tokio::select! {
                                _ = sender.closed() => return,
                                frame = timeout(Duration::from_secs(21),stream.next()) => frame,
                            };
                            let Ok(Some(Ok(Message::Text(text)))) = frame else {
                                break;
                            };
                            let Ok(inbox) = serde_json::from_str(&text) else {
                                break;
                            };
                            sender.send_replace(Some(inbox));
                        }
                    }
                    sender.send_replace(None);
                    tokio::select! {
                        _ = sender.closed() => return,
                        _ = tokio::time::sleep(Duration::from_secs(5)) => {},
                    }
                }
            });
        });
        receiver
    }

    pub async fn monitor(
        &self,
        strategy_id: i64,
        version: i64,
        minutes: u8,
    ) -> Result<Inbox, String> {
        self.post(
            "/alerts",
            json!({"strategy_id":strategy_id,"version":version,"minutes":minutes}),
        )
        .await
    }

    pub async fn acknowledge(&self, id: i64) -> Result<Inbox, String> {
        self.post(&format!("/alerts/{id}/ack"), json!({})).await
    }

    pub async fn strategies(&self) -> Result<Vec<Saved>, String> {
        self.get("/strategies").await
    }

    pub async fn delete_strategy(&self, id: i64) -> Result<(), String> {
        let request = HttpRequest::new("DELETE", format!("{}/strategies/{id}", self.base));
        let deleted: i64 = self.send(request).await?;
        if deleted != id {
            return Err(UNREADABLE.to_owned());
        }
        Ok(())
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
    pub async fn screen(&self, screen: &Screen, query: &str) -> Result<Option<ScreenReply>, String> {
        let request = HttpRequest::post(
            format!("{}/screener/query{query}", self.base),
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

    pub(crate) async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        self.send(HttpRequest::new("GET", format!("{}{path}", self.base)))
            .await
    }

    pub(crate) async fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T, String> {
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
        let response = fetch(request)
            .await
            .map_err(|error| format!("连不上服务器：{error}"))?;
        if response.status() == 401
            && let Some(expired) = self.expired
        {
            let _ = expired.try_set(true);
        }
        Ok(response)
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

pub(crate) fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
