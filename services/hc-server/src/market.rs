//! Free market data from Sina and symbol search from Tencent. None of it is an
//! official API, so every reply is checked before it is kept.

mod sentiment;
mod book;

use std::{collections::HashMap, time::Duration};

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
use quant_core::{
    adjust::Factor,
    bar::{Bar, parse_price},
    symbol::is_star,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};

pub(crate) const MAX_BARS: usize = 1023;

#[derive(Debug, PartialEq)]
pub struct MinuteBar {
    pub time: NaiveTime,
    pub bar: Bar,
}
/// The most the list endpoint gives per page.
const LIST_PAGE: u32 = 100;
const MAX_ATTEMPTS: u32 = 3;
/// The list answers one page per request; 74 pages took 15.7 s back to back.
const LIST_PAUSE: Duration = Duration::from_millis(200);

#[derive(Debug, Clone)]
pub struct Urls {
    pub sentiment: String,
    pub bars: String,
    pub factors: String,
    pub search: String,
    pub quotes: String,
    pub list: String,
}

impl Default for Urls {
    fn default() -> Self {
        Self {
            bars: "https://quotes.sina.cn".to_owned(),
            sentiment: "https://d.10jqka.com.cn/v6/time/48_883900/last.js".to_owned(),
            factors: "https://finance.sina.com.cn".to_owned(),
            search: "https://smartbox.gtimg.cn".to_owned(),
            quotes: "https://qt.gtimg.cn".to_owned(),
            list: "https://vip.stock.finance.sina.com.cn".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Instrument {
    pub symbol: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Stock,
    Etf,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Stock => "stock",
            Kind::Etf => "etf",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "stock" => Some(Kind::Stock),
            "etf" => Some(Kind::Etf),
            _ => None,
        }
    }
}

/// A security in the whole-market list: a Shanghai or Shenzhen share or ETF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub symbol: String,
    pub name: String,
    pub kind: Kind,
}

/// The latest price of a share, an ETF or an index.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Quote {
    pub bids: [Option<(f64, i64)>; 5],
    pub asks: [Option<(f64, i64)>; 5],
    pub time: Option<NaiveTime>,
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
    /// In shares; zero when it did not trade.
    pub volume: i64,
    /// In yuan.
    pub amount: f64,
    /// In percent.
    pub turnover: Option<f64>,
    pub pe: Option<f64>,
    pub pb: Option<f64>,
    /// In yuan.
    pub market_cap: Option<f64>,
    #[serde(skip)]
    pub limit_up: Option<f64>,
    #[serde(skip)]
    pub limit_down: Option<f64>,
    #[serde(skip)]
    pub volume_ratio: Option<f64>,
}

#[derive(Clone)]
pub struct Market {
    book: std::sync::Arc<book::Book>,
    sentiment: std::sync::Arc<sentiment::Cache>,
    client: Client,
    urls: Urls,
    pause: Duration,
}

impl Market {
    pub fn new(urls: Urls) -> Result<Self, String> {
        Self::with_pause(urls, LIST_PAUSE)
    }

    /// `pause` is the wait between list pages; tests set it to zero.
    pub fn with_pause(urls: Urls, pause: Duration) -> Result<Self, String> {
        let client = Client::builder()
            .user_agent("Mozilla/5.0")
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            client,
            sentiment: Default::default(),
            book: Default::default(),
            urls,
            pause,
        })
    }

    /// Every sh/sz share and ETF: the two Sina list nodes, page by page.
    pub async fn universe(&self) -> Result<Vec<Listing>, String> {
        self.listings(&[("hs_a",Kind::Stock),("etf_hq_fund",Kind::Etf)],false).await
    }

    pub(crate) async fn scan_symbols(&self) -> Result<Vec<String>,String> {
        let stocks = self.listings(&[("hs_a",Kind::Stock)],true).await?;
        let mut symbols = stocks.into_iter().map(|stock|stock.symbol).collect::<Vec<_>>();
        symbols.sort();
        symbols.dedup();
        if symbols.is_empty() {
            return Err("沪深北名单为空".into());
        }
        Ok(symbols)
    }

    async fn listings(&self,nodes:&[(&str,Kind)],include_beijing:bool) -> Result<Vec<Listing>,String> {
        let base = format!(
            "{}/quotes_service/api/json_v2.php/Market_Center",
            self.urls.list
        );
        let size = LIST_PAGE.to_string();
        let mut listings = Vec::new();
        for &(node,kind) in nodes {
            // Without the count a page that comes back empty would pass for
            // the end of the list.
            let count = self
                .get(&format!("{base}.getHQNodeStockCount"), &[("node", node)])
                .await?;
            let count: u32 = count
                .trim()
                .trim_matches('"')
                .parse()
                .map_err(|_| "标的数量格式已变化".to_owned())?;
            for page in 1..=count.div_ceil(LIST_PAGE) {
                tokio::time::sleep(self.pause).await;
                let page = page.to_string();
                let query = [
                    ("page", page.as_str()),
                    ("num", size.as_str()),
                    ("sort", "symbol"),
                    ("asc", "1"),
                    ("node", node),
                ];
                let bytes = self
                    .get_bytes(&format!("{base}.getHQNodeData"), &query)
                    .await?;
                let rows = parse_list(&encoding_rs::GBK.decode(&bytes).0)?;
                for row in rows {
                    if include_beijing && row.symbol.starts_with("bj92") && row.symbol.len()==8
                        && row.symbol[2..].bytes().all(|digit|digit.is_ascii_digit()) {
                        listings.push(Listing{symbol:row.symbol,name:row.name,kind});
                    } else if let Some(listing)=row.listing(kind) {
                        listings.push(listing);
                    }
                }
            }
            if include_beijing && listings.len()!=count as usize {
                return Err(format!("股票名单不完整，收到 {} / {count}",listings.len()));
            }
        }
        Ok(listings)
    }

    /// Bars and factors together, the pair every judgement of a security needs.
    pub async fn history(&self, symbol: &str, now: i64) -> Result<(Vec<Bar>, Vec<Factor>), String> {
        let (bars, factors) = tokio::join!(self.bars(symbol, now), self.factors(symbol));
        Ok((bars?, factors?))
    }

    async fn klines(&self, symbol: &str, scale: &str) -> Result<String, String> {
        let url = format!(
            "{}/cn/api/json_v2.php/CN_MarketDataService.getKLineData",
            self.urls.bars
        );
        let datalen = MAX_BARS.to_string();
        let query = [
            ("symbol", symbol),
            ("scale", scale),
            ("ma", "no"),
            ("datalen", &datalen),
        ];
        self.get(&url, &query).await
    }

    pub async fn minute_bars(
        &self,
        symbol: &str,
        minutes: u8,
        now: i64,
    ) -> Result<Vec<MinuteBar>, String> {
        let text = self.klines(symbol, &minutes.to_string()).await?;
        parse_minutes(&text, now)
    }

    pub async fn bars(&self, symbol: &str, now: i64) -> Result<Vec<Bar>, String> {
        let mut bars = parse_bars(&self.klines(symbol, "240").await?)?;
        let settled = settled_day(now);
        bars.retain(|bar| bar.date <= settled);
        if bars.is_empty() {
            return Err(format!("没有 {symbol} 的日线数据"));
        }
        Ok(bars)
    }

    pub async fn factors(&self, symbol: &str) -> Result<Vec<Factor>, String> {
        let url = format!("{}/realstock/company/{symbol}/hfq.js", self.urls.factors);
        parse_factors(&self.get(&url, &[]).await?)
    }

    pub async fn search(&self, query: &str) -> Result<Vec<Instrument>, String> {
        let url = format!("{}/s3/", self.urls.search);
        parse_search(
            &self
                .get(&url, &[("v", "2"), ("q", query), ("t", "all")])
                .await?,
        )
    }

    /// In the order asked for, without the symbols nobody knows.
    pub async fn quotes(&self, symbols: &[String]) -> Result<Vec<Quote>, String> {
        self.shared_quotes(symbols, false).await
    }

    pub(crate) async fn scan_quotes(&self, symbols:&[String]) -> Result<Vec<Quote>,String> {
        self.shared_quotes(symbols, true).await
    }

    pub(crate) async fn indications(&self, symbols:&[String],date:NaiveDate)->Result<Vec<Indication>,String>{
        let url=format!("{}/q={}",self.urls.quotes,symbols.join(","));
        let bytes=self.get_bytes(&url,&[]).await?;
        Ok(encoding_rs::GBK.decode(&bytes).0.lines().filter_map(|line|indicative(line,date)).collect())
    }

    async fn get(&self, url: &str, query: &[(&str, &str)]) -> Result<String, String> {
        let bytes = self.get_bytes(url, query).await?;
        String::from_utf8(bytes).map_err(|_| "行情源返回的内容无法识别".to_owned())
    }

    /// Tries again after an empty reply or a failure that may pass: with 7000
    /// requests in a row there are always a few.
    async fn get_bytes(&self, url: &str, query: &[(&str, &str)]) -> Result<Vec<u8>, String> {
        let mut attempt = 1;
        loop {
            let error = match self.try_get(url, query).await {
                Ok(bytes) if !bytes.is_empty() => return Ok(bytes),
                Ok(_) => "行情源返回了空内容".to_owned(),
                Err(error) => {
                    let refused = error.status().is_some_and(|s| s.is_client_error());
                    let error = format!("行情源请求失败：{}", error.without_url());
                    if refused {
                        return Err(error);
                    }
                    error
                }
            };
            if attempt == MAX_ATTEMPTS {
                return Err(error);
            }
            tokio::time::sleep(self.pause * 5 * attempt).await;
            attempt += 1;
        }
    }

    async fn try_get(&self, url: &str, query: &[(&str, &str)]) -> reqwest::Result<Vec<u8>> {
        let response = self.client.get(url).query(query).send().await?;
        let bytes = response.error_for_status()?.bytes().await?;
        Ok(bytes.to_vec())
    }
}

/// The latest day whose close is final: each day settles at 15:30 in Beijing.
pub fn settled_day(now: i64) -> NaiveDate {
    let shifted = now + 8 * 3600 - (15 * 3600 + 1800);
    DateTime::from_timestamp(shifted, 0)
        .expect("a time in range")
        .date_naive()
}

#[derive(Deserialize)]
struct KlineRow {
    day: String,
    open: String,
    high: String,
    low: String,
    close: String,
    volume: String,
}

impl KlineRow {
    fn bar(&self, date: NaiveDate) -> Result<Option<Bar>, String> {
        let volume: i64 = self
            .volume
            .parse()
            .map_err(|_| format!("{}: bad volume {:?}", self.day, self.volume))?;
        let open = parse_price(&self.open)?;
        if volume == 0 && open == 0 {
            return Ok(None);
        }
        let bar = Bar {
            date,
            open,
            high: parse_price(&self.high)?,
            low: parse_price(&self.low)?,
            close: parse_price(&self.close)?,
            volume,
        };
        bar.check()?;
        Ok(Some(bar))
    }
}

fn parse_minutes(text: &str, now: i64) -> Result<Vec<MinuteBar>, String> {
    let rows: Option<Vec<KlineRow>> =
        serde_json::from_str(text).map_err(|error| format!("分钟线格式已变化：{error}"))?;
    let mut bars = Vec::new();
    let mut previous = None;
    for row in rows.unwrap_or_default() {
        let end = NaiveDateTime::parse_from_str(&row.day, "%Y-%m-%d %H:%M:%S")
            .map_err(|_| format!("分钟线时间异常：{}", row.day))?;
        if previous.is_some_and(|last| last >= end) {
            return Err(format!("分钟线时间重复或乱序：{end}"));
        }
        previous = Some(end);
        if end.and_utc().timestamp() <= now + 8 * 3600
            && let Some(bar) = row.bar(end.date())?
        {
            bars.push(MinuteBar {
                time: end.time(),
                bar,
            });
        }
    }
    if bars.is_empty() {
        return Err("暂无已收盘的分钟线".to_owned());
    }
    Ok(bars)
}

fn parse_bars(text: &str) -> Result<Vec<Bar>, String> {
    let rows: Option<Vec<KlineRow>> =
        serde_json::from_str(text).map_err(|error| format!("日线格式已变化：{error}"))?;
    let mut bars: Vec<Bar> = Vec::new();
    for row in rows.unwrap_or_default() {
        let date = row
            .day
            .parse()
            .map_err(|_| format!("日线日期异常：{}", row.day))?;
        let Some(bar) = row.bar(date)? else { continue };
        if bars.last().is_some_and(|last| last.date >= bar.date) {
            return Err(format!("{}: days are out of order", bar.date));
        }
        bars.push(bar);
    }
    Ok(bars)
}

/// `var x={"total":2,"data":[{"d":..,"f":..}]}`, then a comment line. ETFs also
/// have `s` and `u`.
fn parse_factors(text: &str) -> Result<Vec<Factor>, String> {
    #[derive(Deserialize)]
    struct File {
        data: Vec<HashMap<String, String>>,
    }
    let bad = |detail: &str| format!("复权因子格式已变化：{detail}");
    let json = text
        .lines()
        .next()
        .and_then(|line| line.split_once('='))
        .ok_or_else(|| bad("no data"))?
        .1;
    let file: File =
        serde_json::from_str(json.trim_end_matches(';')).map_err(|e| bad(&e.to_string()))?;
    let mut factors = Vec::with_capacity(file.data.len());
    for row in &file.data {
        let number = |key: &str, missing: Option<f64>| match row.get(key) {
            Some(value) => value.parse::<f64>().ok().filter(|v| v.is_finite()),
            None => missing,
        };
        let factor = (|| {
            Some(Factor {
                ex_date: row.get("d")?.parse().ok()?,
                f: number("f", None).filter(|f| *f > 0.0)?,
                s: number("s", Some(1.0)).filter(|s| *s > 0.0)?,
                u: number("u", Some(0.0))?,
            })
        })();
        factors.push(factor.ok_or_else(|| bad(&format!("{row:?}")))?);
    }
    if factors.is_empty() {
        return Err(bad("empty"));
    }
    // The file has the newest first; equal dates keep their order in time.
    factors.reverse();
    factors.sort_by_key(|factor| factor.ex_date);
    Ok(factors)
}

/// `v_sh510300="1~name~510300~3.971~3.978~..";` on a line each.
pub(crate) struct Indication {
    pub symbol: String,
    pub time: NaiveTime,
    pub price: f64,
    pub matched: Option<i64>,
    pub unmatched: Option<i64>,
}

fn indicative(line:&str,date:NaiveDate)->Option<Indication> {
    let (key,value)=line.trim().split_once('=')?;
    let symbol=key.strip_prefix("v_")?;
    let fields:Vec<_>=value.trim_matches(['"',';']).split('~').collect();
    let stamp=NaiveDateTime::parse_from_str(fields.get(30)?,"%Y%m%d%H%M%S").ok()?;
    let bid=fields.get(9)?.parse::<f64>().ok()?;
    let ask=fields.get(19)?.parse::<f64>().ok()?;
    if stamp.date()!=date || bid!=ask || !bid.is_finite() || bid<=0.0 {return None;}
    let time = stamp.time();
    let shares = |index: usize| {
        let volume = fields.get(index)?.parse::<i64>().ok().filter(|value| *value >= 0)?;
        volume.checked_mul(if is_star(symbol) { 1 } else { 100 })
    };
    let matched = shares(10).filter(|volume| *volume > 0 && Some(*volume) == shares(20));
    let unpriced = [11, 21].iter().all(|index| fields[*index].parse::<f64>() == Ok(0.0));
    let unmatched = match (matched, unpriced, shares(12), shares(22)) {
        (Some(_), true, Some(buy), Some(0)) if buy > 0 => Some(buy),
        (Some(_), true, Some(0), Some(sell)) if sell > 0 => Some(-sell),
        _ => None,
    };
    Some(Indication { symbol: symbol.to_owned(), time, price: bid, matched, unmatched })
}

#[test]
fn auction_imbalance_requires_one_sided_unpriced_remainder() {
    let mut fields = ["0"; 31];
    fields[9] = "10";
    fields[19] = "10";
    fields[10] = "120";
    fields[20] = "120";
    fields[12] = "30";
    fields[30] = "20261229092457";
    let date = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
    let parse = |values: &[&str], symbol: &str| {
        indicative(&format!("v_{symbol}=\"{}\";", values.join("~")), date).unwrap()
    };
    let buy = parse(&fields, "sh600001");
    assert_eq!(buy.unmatched, Some(3000));
    assert_eq!(buy.matched, Some(12000));
    fields[22] = "60";
    assert!(parse(&fields, "sh600001").unmatched.is_none());
    fields[12] = "0";
    let sell = parse(&fields, "sh688001");
    assert_eq!(sell.unmatched, Some(-60));
    assert_eq!(sell.matched, Some(120));
    fields[21] = "10.01";
    assert!(parse(&fields, "sh688001").unmatched.is_none());
}

fn parse_quotes(text: &str) -> Result<Vec<Quote>, String> {
    let mut quotes = Vec::new();
    for line in text.lines().filter(|line| line.contains('~')) {
        let quote = (|| {
            let (key, value) = line.trim().split_once('=')?;
            let fields: Vec<&str> = value.trim_matches(['"', ';']).split('~').collect();
            let number = |i: usize| fields.get(i)?.parse::<f64>().ok().filter(|v| v.is_finite());
            // Ratios a security does not have are empty or zero.
            let ratio = |i: usize| number(i).filter(|v| *v != 0.0);
            let symbol = key.strip_prefix("v_")?;
            // Tencent counts lots (100 shares) everywhere except the STAR market.
            let reported = number(6)?;
            let volume = if is_star(symbol) {
                reported.round() as i64
            } else {
                (reported * 100.0).round() as i64
            };
            let level = |index: usize| {
                let price = number(index)?;
                let quantity = number(index + 1)?;
                (price > 0.0 && quantity > 0.0).then_some((price, quantity.round() as i64))
            };
            let amount = fields
                .get(35)?
                .split('/')
                .nth(2)
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .or_else(|| number(37).map(|value| value * 1e4))?;
            Some(Quote {
                bids: std::array::from_fn(|index| level(9 + 2 * index)),
                asks: std::array::from_fn(|index| level(19 + 2 * index)),
                symbol: symbol.to_owned(),
                name: fields.get(1)?.to_string(),
                date: NaiveDate::parse_from_str(fields.get(30)?.get(..8)?, "%Y%m%d").ok()?,
                time: NaiveTime::parse_from_str(
                    fields.get(30)?.get(8..).unwrap_or_default(),
                    "%H%M%S",
                )
                .ok(),
                price: number(3)?,
                prev_close: number(4)?,
                change_pct: number(32)?,
                open: number(5)?,
                high: number(33)?,
                low: number(34)?,
                volume,
                amount,
                turnover: ratio(38),
                pe: ratio(39),
                pb: ratio(46),
                market_cap: ratio(45).map(|v| v * 1e8),
                limit_up: number(47).filter(|price| *price > 0.0),
                limit_down: number(48).filter(|price| *price > 0.0),
                volume_ratio: number(49).filter(|ratio| *ratio > 0.0),
            })
        })();
        quotes.push(quote.ok_or("报价格式已变化")?);
    }
    Ok(quotes)
}

/// One row of the Sina list; only the three fields in use are read.
#[derive(Deserialize)]
struct ListRow {
    symbol: String,
    name: String,
}

impl ListRow {
    /// `None` for Beijing listings and anything malformed.
    fn listing(&self, kind: Kind) -> Option<Listing> {
        let code = self
            .symbol
            .strip_prefix("sh")
            .or_else(|| self.symbol.strip_prefix("sz"))?;
        (code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())).then(|| Listing {
            symbol: self.symbol.clone(),
            name: self.name.clone(),
            kind,
        })
    }
}

fn parse_list(text: &str) -> Result<Vec<ListRow>, String> {
    if text.trim() == "null" {
        return Ok(Vec::new());
    }
    serde_json::from_str(text).map_err(|error| format!("标的列表格式已变化：{error}"))
}

/// `v_hint="sh~510300~沪..~pinyin~ETF^.."`, or `N` for nothing.
fn parse_search(text: &str) -> Result<Vec<Instrument>, String> {
    let bad = || "搜索结果格式已变化".to_owned();
    let quoted = text
        .trim()
        .trim_end_matches(';')
        .split_once('=')
        .ok_or_else(bad)?
        .1;
    let list: String = serde_json::from_str(quoted).map_err(|_| bad())?;
    Ok(list
        .split('^')
        .filter_map(|item| {
            let parts: Vec<&str> = item.split('~').collect();
            let [market @ ("sh" | "sz"), code, name, _, kind] = parts[..] else {
                return None;
            };
            (kind.starts_with("GP-A") || kind == "ETF").then(|| Instrument {
                symbol: format!("{market}{code}"),
                name: name.to_owned(),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    #[test]
    fn a_day_settles_at_half_past_three_in_beijing() {
        // 2026-12-28 07:30 UTC is 15:30 in Beijing.
        let half_past_three = 1_798_443_000;
        assert_eq!(settled_day(half_past_three), date("2026-12-28"));
        assert_eq!(settled_day(half_past_three - 1), date("2026-12-27"));
    }

    #[test]
    fn bars_are_read_and_checked() {
        let row = |day: &str, high: &str| {
            format!(
                r#"{{"day":"{day}","open":"4.002","high":"{high}","low":"3.978","close":"3.978","volume":"936467332"}}"#
            )
        };
        let good = row("2026-12-25", "4.026");
        let first = row("2026-12-28 09:31:00", "4.026");
        let next = row("2026-12-28 09:32:00", "4.026");
        let now = 1_798_443_000 - (6 * 3600 - 60);
        assert_eq!(
            parse_minutes(&format!("[{first},{next}]"), now)
                .unwrap()
                .len(),
            1
        );
        assert!(parse_minutes(&format!("[{first},{first}]"), now).is_err());
        let bars = parse_bars(&format!("[{good}]")).unwrap();
        assert_eq!((bars[0].open, bars[0].volume), (4_002, 936_467_332));
        assert_eq!(parse_bars("null"), Ok(Vec::new()));
        // Real row of sh688089, halted.
        let halted = r#"{"day":"2026-12-28","open":"0.000","high":"0.000","low":"0.000","close":"20.920","volume":"0"}"#;
        assert_eq!(parse_bars(&format!("[{good},{halted}]")).unwrap(), bars);
        let broken = halted.replace("\"0\"", "\"5\"");
        assert!(parse_bars(&format!("[{good},{broken}]")).is_err());
        assert!(parse_bars(&format!("[{good},{good}]")).is_err());
        assert!(parse_bars(&format!("[{}]", row("2026-12-25", "4.000"))).is_err());
        assert!(parse_bars("<html>").is_err());
    }

    #[test]
    fn factors_are_read_oldest_first() {
        let text = "var sh510300hfq={\"total\":2,\"data\":[{\"d\":\"2012-12-18\", \"f\":\"1\", \
                    \"s\":\"1.0\", \"u\":\"0.0330\"},{\"d\":\"1900-01-01\", \"f\":\"1.5\"}]}\n/* x */";
        let factors = parse_factors(text).unwrap();
        assert_eq!(factors[0].ex_date, date("1900-01-01"));
        assert_eq!((factors[0].f, factors[0].s, factors[0].u), (1.5, 1.0, 0.0));
        assert_eq!(factors[1].u, 0.033);
        assert!(parse_factors("var x={\"data\":[{\"d\":\"2012-12-18\"}]}").is_err());
        assert!(parse_factors("<html>").is_err());
    }

    #[test]
    fn quotes_are_read_by_position() {
        // A real line, cut after the fields in use.
        let line = "v_sz002594=\"51~比亚迪~002594~73.35~74.70~74.30~180957~78443~102514~\
            73.34~30~73.33~65~73.32~42~73.31~68~73.30~227~73.35~55~73.36~61~73.37~844~73.38~\
            36~73.39~16~~20261228161427~-1.35~-1.81~74.98~73.11~73.35/180957/1334103897~\
            180957~133410~0.52~21.14~~74.98~73.11~2.50~2557.76~6687.46~2.69~82.17~67.23\";";
        let quotes = parse_quotes(&format!("{line}\nv_pv_none_match=\"1\";\n")).unwrap();
        let [quote] = &quotes[..] else {
            panic!("{quotes:?}")
        };
        assert_eq!((&*quote.symbol, &*quote.name), ("sz002594", "比亚迪"));
        assert_eq!((quote.price, quote.change_pct), (73.35, -1.81));
        assert_eq!((quote.high, quote.low), (74.98, 73.11));
        assert_eq!((quote.pe, quote.pb), (Some(21.14), Some(2.69)));
        assert_eq!(quote.limit_up, Some(82.17));
        assert_eq!(quote.limit_down, Some(67.23));
        use quant_core::scan::LimitState;
        let mut at_limit = quote.clone();
        at_limit.price = 82.17;
        at_limit.high = 82.17;
        at_limit.asks[0] = Some((82.17,240));
        assert_eq!(at_limit.limit_state(), LimitState::Broken);
        at_limit.asks = [None;5];
        assert_eq!(at_limit.limit_state(), LimitState::Unknown);
        at_limit.bids[0] = Some((82.17,100));
        assert_eq!(at_limit.limit_state(), LimitState::Sealed);
        assert_eq!(quote.amount, 1_334_103_897.0);
        assert_eq!(quote.volume, 18_095_700);
        assert_eq!(quote.date, date("2026-12-28"));
        assert_eq!(quote.time.unwrap().to_string(), "16:14:27");
        assert_eq!(quote.bids[0], Some((73.34, 30)));
        assert_eq!(quote.asks[0], Some((73.35, 55)));
        let fallback = line.replace("73.35/180957/1334103897", "");
        assert_eq!(parse_quotes(&fallback).unwrap()[0].amount, 1_334_100_000.0);
        assert!(parse_quotes("v_sh600519=\"1~x~600519\";").is_err());
    }

    #[test]
    fn volume_is_in_lots_except_on_the_star_market() {
        // A real line of 2026-12-28, cut after the fields in use.
        let star = "v_sh688981=\"1~中芯国际~688981~109.55~115.50~114.50~36941817~17385200~\
            19556617~109.53~2~109.51~2~109.50~15~109.48~4~109.45~20~109.55~21~109.56~15~109.58~\
            17~109.59~15~109.60~57~~20261228161452~-5.95~-5.15~115.50~109.11~\
            109.55/36941817/4109153015~36941817~410915~1.85~109.88~~115.50~109.11~5.53~2191.65~\
            9380.22~5.43~138.60~92.40~1.13~-82~111.23~96.19~186.09~~~2.01~410915.3015~255.8759~\
            23357~A RA~GP-A-KCB~-10.81~-6.57~0.00\";";
        let [quote] = &parse_quotes(star).unwrap()[..] else {
            panic!("the STAR line was dropped")
        };
        assert_eq!(quote.symbol, "sh688981");
        assert_eq!(quote.volume, 36_941_817);
        assert_eq!(quote.amount, 4_109_153_015.0);
        assert_eq!((quote.pe, quote.pb), (Some(109.88), Some(5.43)));
        // A share that did not trade reports zero lots.
        let halted = star
            .replace("~36941817~17385200~", "~0~17385200~")
            .replace("v_sh688981", "v_sh600519");
        let [quote] = &parse_quotes(&halted).unwrap()[..] else {
            panic!("the halted line was dropped")
        };
        assert_eq!(quote.volume, 0);
    }

    #[test]
    fn list_rows_drop_beijing_and_keep_shares_and_etfs() {
        // Recorded rows of 2026-12-28, cut to the fields read.
        let text = r#"[{"symbol":"bj920000","code":"920000","name":"安徽凤凰","trade":"8.880"},{"symbol":"sh600057","code":"600057","name":"厦门象屿","trade":"5.740"},{"symbol":"sh510010","code":"510010","name":"180治理ETF交银","trade":"1.767"}]"#;
        let rows = parse_list(text).unwrap();
        let stocks: Vec<Listing> = rows.iter().filter_map(|r| r.listing(Kind::Stock)).collect();
        let names: Vec<(&str, &str)> = stocks
            .iter()
            .map(|item| (&*item.symbol, &*item.name))
            .collect();
        assert_eq!(
            names,
            [("sh600057", "厦门象屿"), ("sh510010", "180治理ETF交银")]
        );
        let etfs: Vec<Listing> = rows.iter().filter_map(|r| r.listing(Kind::Etf)).collect();
        assert_eq!(etfs[1].kind, Kind::Etf);
        assert!(parse_list("null").unwrap().is_empty());
        assert!(parse_list("[{\"symbol\":").is_err());
    }

    #[test]
    fn search_keeps_shares_and_etfs() {
        let text =
            r#"v_hint="sh~000001~上证指数~szzs~ZS^sz~000001~平安银行~payh~GP-A^jj~000001~x~y~KJ""#;
        let found = parse_search(text).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].symbol, "sz000001");
        assert_eq!(found[0].name, "平安银行");
        assert!(parse_search("v_hint=\"N\";").unwrap().is_empty());
    }
}
