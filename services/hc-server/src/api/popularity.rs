use super::*;
use crate::store::popularity::shift;
use quant_core::popularity::{Entry, Frame, Report, Tape, analyze};
use reqwest::Client;
use std::{
    collections::{HashMap, HashSet},
    sync::Weak,
};

type Outcome<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
static COLLECTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) async fn refresh(State(services): Shared) -> Reply<Report> {
    let _guard = COLLECTING
        .try_lock()
        .map_err(|_| ApiError(StatusCode::CONFLICT, "榜单正在刷新".into()))?;
    let client = Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let frame = collect(&client, &services, beijing(unix_now()), true)
        .await
        .map_err(|error| {
            eprintln!("人气榜刷新失败 {error}");
            ApiError(StatusCode::BAD_GATEWAY, "源站暂不可用，请稍后重试".into())
        })?;
    let mut data = services.store.popularity(None, None)?;
    if frame.preview {
        data.frame = Some(frame);
    }
    Ok(Json(data))
}

#[derive(Deserialize)]
pub(super) struct Filter {
    date: Option<NaiveDate>,
    at: Option<NaiveTime>,
}

pub(super) async fn report(State(services): Shared, Query(filter): Query<Filter>) -> Reply<Report> {
    let store = services.store.clone();
    let mut data = tokio::task::spawn_blocking(move || store.popularity(filter.date, filter.at))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))??;
    if filter.date.is_none()
        && filter.at.is_none()
        && let Some(frame) = &mut data.frame
    {
        for row in frame
            .rows
            .iter_mut()
            .chain(&mut frame.feedback)
            .chain(&mut frame.dropped)
        {
            let minimum = row
                .tape
                .as_ref()
                .and_then(|tape| tape.time)
                .or_else(|| (!frame.preview).then_some(frame.time));
            if let Some(quote) = services
                .market
                .latest(&row.symbol, frame.quote_date, minimum)
            {
                row.changes[2] = Some(quote.change_pct);
                row.tape = Some(tape(&quote));
            }
        }
    }
    Ok(Json(data))
}

#[derive(Deserialize)]
struct Ths {
    status_code: i32,
    data: List,
}
#[derive(Deserialize)]
struct List {
    stock_list: Vec<Stock>,
}
#[derive(Deserialize)]
struct Stock {
    order: u16,
    code: String,
    name: String,
    tag: Option<Tag>,
}
#[derive(Deserialize)]
struct Tag {
    concept_tag: Option<Vec<String>>,
    popularity_tag: Option<String>,
}
#[derive(Deserialize)]
struct East {
    code: i32,
    data: Vec<Position>,
}
#[derive(Deserialize)]
struct Position {
    sc: String,
    rk: u16,
}

async fn ths(client: &Client, period: &str) -> Outcome<Vec<Stock>> {
    let url =
        format!("https://eq.10jqka.com.cn/open/api/hot_list/v1/hot_stock/a/{period}/data.txt");
    let response = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json::<Ths>()
        .await?;
    if response.status_code != 0 {
        return Err("同花顺榜单异常".into());
    }
    Ok(response.data.stock_list)
}

async fn east(client: &Client) -> Outcome<Vec<Position>> {
    let response=client.post("https://emappdata.eastmoney.com/stockrank/getAllCurrentList")
        .json(&serde_json::json!({"appId":"appId01","globalId":"786e4c21-70dc-435a-93bb-38","marketType":"","pageNo":1,"pageSize":100}))
        .send().await?.error_for_status()?.json::<East>().await?;
    if response.code != 0 {
        return Err("东财榜单异常".into());
    }
    Ok(response.data)
}

#[derive(Deserialize)]
struct SnowStock {
    symbol: String,
    name: String,
    percent: Option<f64>,
}

async fn snow(client: &Client) -> Outcome<Vec<SnowStock>> {
    let response = client
        .get("https://stock.xueqiu.com/v5/stock/hot_stock/list.json?size=8&type=10")
        .send()
        .await?
        .error_for_status()?
        .json::<serde_json::Value>()
        .await?;
    let items = response
        .pointer("/data/items")
        .or_else(|| response.get("items"))
        .or_else(|| response.get("data"))
        .ok_or("雪球未返回榜单")?;
    Ok(serde_json::from_value(items.clone())?)
}

async fn changes(client: &Client, entries: &mut HashMap<String, Entry>) -> Outcome<()> {
    let codes = entries
        .keys()
        .map(|key| format!("{}.{}", u8::from(key.starts_with("sh")), &key[2..]))
        .collect::<Vec<_>>();
    for group in codes.chunks(80) {
        let url = format!(
            "https://push2.eastmoney.com/api/qt/ulist.np/get?fltt=2&invt=2&fields=f12,f14,f3&secids={}",
            group.join(",")
        );
        let response = client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;
        for quote in response
            .pointer("/data/diff")
            .and_then(|value| value.as_array())
            .ok_or("缺少东财报价")?
        {
            if let Some(code) = quote["f12"].as_str()
                && let Some(row) = entries.get_mut(&symbol(code)?)
            {
                row.changes[0] = quote["f3"].as_f64();
                if let Some(name) = quote["f14"].as_str() {
                    row.name = name.to_owned();
                }
            }
        }
    }
    Ok(())
}

fn symbol(code: &str) -> Outcome<String> {
    if code.len() != 6 || !code.bytes().all(|digit| digit.is_ascii_digit()) {
        return Err("人气榜代码异常".into());
    }
    let market = match code.as_bytes()[0] {
        b'6' => "sh",
        b'0' | b'3' => "sz",
        b'4' | b'8' | b'9' => "bj",
        _ => return Err("未知市场".into()),
    };
    Ok(format!("{market}{code}"))
}

fn merge(
    hour: Vec<Stock>,
    day: Vec<Stock>,
    east: Vec<Position>,
) -> Outcome<HashMap<String, Entry>> {
    let mut entries = HashMap::<String, Entry>::new();
    for (hourly, mut list) in [(true, hour), (false, day)] {
        list.sort_by_key(|stock| stock.order);
        if list.len() != 100 {
            return Err("同花顺榜单不完整".into());
        }
        for (index, stock) in list.into_iter().enumerate() {
            let key = symbol(&stock.code)?;
            let row = entries.entry(key.clone()).or_default();
            let field = if hourly { &mut row.hour } else { &mut row.day };
            if stock.order as usize != index + 1 || field.replace(stock.order).is_some() {
                return Err("同花顺名次或标的重复".into());
            }
            row.symbol = key;
            row.name = stock.name;
            if let Some(tag) = stock
                .tag
                .as_ref()
                .and_then(|tag| tag.popularity_tag.as_ref())
                && !tag.is_empty()
                && !row.tags.contains(tag)
            {
                row.tags.push(tag.clone());
            }
            for name in stock
                .tag
                .and_then(|tag| tag.concept_tag)
                .unwrap_or_default()
            {
                if !name.is_empty() && !row.themes.contains(&name) {
                    row.themes.push(name);
                }
            }
        }
    }
    let mut ranks = HashSet::new();
    for position in east {
        let key = position.sc.to_ascii_lowercase();
        if symbol(key.get(2..).ok_or("东财代码异常")?)? != key
            || !(1..=100).contains(&position.rk)
            || !ranks.insert(position.rk)
        {
            return Err("东财名次或标的异常".into());
        }
        let row = entries.entry(key.clone()).or_default();
        row.symbol = key;
        row.east = Some(row.east.unwrap_or(position.rk).min(position.rk));
    }
    if ranks.len() != 100 {
        return Err("东财榜单不完整".into());
    }
    Ok(entries)
}

fn tape(quote: &Quote) -> Tape {
    let state = quote.limit_state();
    Tape {
        time: quote.time,
        price: quote.price,
        change: quote.change_pct,
        opening: (quote.open > 0. && quote.prev_close > 0.)
            .then(|| (quote.open / quote.prev_close - 1.) * 100.),
        ratio: quote.volume_ratio,
        amount: quote.amount,
        high: quote.high,
        sealed: state == quant_core::scan::LimitState::Sealed,
        down: state == quant_core::scan::LimitState::Down,
        broken: state == quant_core::scan::LimitState::Broken,
    }
}

fn scheduled(now: NaiveDateTime) -> bool {
    alerts::trading(now)
        && now.minute().is_multiple_of(5)
        && !(now.hour() == 13 && now.minute() == 0)
}

async fn collect(
    client: &Client,
    services: &Services,
    now: NaiveDateTime,
    manual: bool,
) -> Outcome<Frame> {
    let store = &services.store;
    let date = now.date();
    let slot = now
        .time()
        .with_second(0)
        .unwrap()
        .with_nanosecond(0)
        .unwrap();
    let live = scheduled(now) && !manual;
    if live && let Some(saved) = store.popularity_at(date, Some(slot))? {
        return Ok(saved);
    }
    let (hour, day, east, sample, themes) = tokio::join!(
        ths(client, "hour"),
        ths(client, "day"),
        east(client),
        snow(client),
        plates(client)
    );
    let mut rows = merge(hour?, day?, east?)?;
    for (index, stock) in sample.unwrap_or_default().into_iter().take(8).enumerate() {
        let key = stock.symbol.to_ascii_lowercase();
        if key.get(2..).and_then(|code| symbol(code).ok()).as_ref() != Some(&key) {
            continue;
        }
        let row = rows.entry(key.clone()).or_default();
        row.symbol = key;
        row.name = stock.name;
        row.snow.get_or_insert(index as u16 + 1);
        row.changes[1] = stock.percent;
    }
    if let Err(error) = changes(client, &mut rows).await {
        eprintln!("人气榜东财涨幅 {error}");
    }
    let prior = |minutes| match shift(slot, minutes).filter(|_| live) {
        Some(time) => store.popularity_at(date, Some(time)),
        None => Ok(None),
    };
    let history = [prior(-5)?, prior(-15)?, prior(-30)?];
    let previous = store.prior_popularity(date)?;
    let mut symbols: HashSet<_> = rows.keys().cloned().collect();
    for old in history.iter().flatten() {
        symbols.extend(
            old.rows
                .iter()
                .filter(|row| row.rank <= 20 || !row.signals.is_empty())
                .map(|row| row.symbol.clone()),
        );
    }
    if let Some(last) = &previous {
        symbols.extend(last.rows.iter().take(20).map(|row| row.symbol.clone()));
    }
    let mut symbols: Vec<_> = symbols.into_iter().collect();
    symbols.sort();
    let mut quotes = Vec::new();
    for group in symbols.chunks(80) {
        quotes.extend(services.market.quotes(group).await?);
    }
    let quote_date = quotes
        .iter()
        .map(|quote| quote.date)
        .max()
        .ok_or("人气榜行情为空")?;
    let preview = !live || quote_date != date;
    let mut tapes = HashMap::new();
    for quote in quotes {
        if let Some(row) = rows.get_mut(&quote.symbol)
            && row.name.is_empty()
        {
            row.name = quote.name.clone();
        }
        if quote.date != quote_date || quote.price <= 0. || quote.volume <= 0 {
            continue;
        }
        if !preview
            && !quote
                .time
                .is_some_and(|time| (time - slot).num_seconds().abs() < 120)
        {
            continue;
        }
        tapes.insert(quote.symbol.clone(), tape(&quote));
    }
    if tapes.is_empty() {
        return Err("缺少有效人气行情".into());
    }
    let mut frame = Frame {
        plates: themes.unwrap_or_default(),
        date,
        time: slot,
        quote_date,
        preview,
        rows: rows.into_values().collect(),
        ..Frame::default()
    };
    let radar = store
        .radar(
            Some(quote_date),
            Some(if preview {
                NaiveTime::from_hms_opt(15, 0, 0).unwrap()
            } else {
                slot
            }),
        )?
        .frame;
    for row in &mut frame.rows {
        row.tape = tapes.get(&row.symbol).cloned();
        row.changes[2] = row.tape.as_ref().map(|tape| tape.change);
        if let Some(stock) = radar
            .as_ref()
            .and_then(|frame| frame.stocks.iter().find(|stock| stock.symbol == row.symbol))
        {
            row.height = Some(stock.height);
            row.reversal = stock.reversal;
        }
    }
    if !preview {
        if let Some(last) = previous {
            frame.previous = Some(last.date);
            frame.feedback = last.rows.into_iter().take(20).collect();
        }
        if let Some(old) = &history[1] {
            frame.dropped = old
                .rows
                .iter()
                .take(20)
                .filter(|old| !frame.rows.iter().any(|row| row.symbol == old.symbol))
                .cloned()
                .collect();
        }
        for row in frame.feedback.iter_mut().chain(&mut frame.dropped) {
            row.tape = tapes.get(&row.symbol).cloned();
        }
    }
    analyze(
        &mut frame,
        history.each_ref().map(Option::as_ref),
        &store.popularity_best(date)?,
    );
    if store.save_popularity(&frame, &tapes)? {
        services.changes.send_replace(());
    }
    Ok(frame)
}

async fn plates(client: &Client) -> Outcome<Vec<quant_core::popularity::Plate>> {
    let response = client
        .get("https://eq.10jqka.com.cn/open/api/hot_list/v1/hot_plate/concept/data.txt")
        .send()
        .await?
        .error_for_status()?
        .json::<serde_json::Value>()
        .await?;
    let mut plates: Vec<quant_core::popularity::Plate> =
        serde_json::from_value(response["data"]["plate_list"].clone())?;
    let _ = tokio::time::timeout(Duration::from_secs(6), fill_changes(client, &mut plates)).await;
    Ok(plates)
}

async fn fill_changes(
    client: &Client,
    plates: &mut [quant_core::popularity::Plate],
) -> Outcome<()> {
    for page in 1..=12 {
        let url = format!("https://data.10jqka.com.cn/funds/gnzjl/page/{page}/");
        let bytes = client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        let rows = briefing::theme_rows(&bytes).ok_or("缺少同花顺板块报价")?;
        for row in &rows {
            if let Some(plate) = plates.iter_mut().find(|plate| plate.name == row[1].trim()) {
                plate.change = row[3]
                    .trim_end_matches('%')
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite());
            }
        }
        if rows.len() < 50 || plates.iter().all(|plate| plate.change.is_some()) {
            break;
        }
    }
    Ok(())
}

pub(super) fn start(weak: Weak<Services>) {
    tokio::spawn(async move {
        let Ok(client) = Client::builder().timeout(Duration::from_secs(10)).build() else {
            return;
        };
        let mut first = true;
        while let Some(services) = weak.upgrade() {
            let now = beijing(unix_now());
            if first || scheduled(now) {
                let _guard = COLLECTING.lock().await;
                if let Err(error) = collect(&client, &services, beijing(unix_now()), false).await {
                    eprintln!("人气雷达: {error}");
                }
            }
            first = false;
            drop(services);
            let now = unix_now() as u64;
            tokio::time::sleep(Duration::from_secs(300 - now % 300 + 5)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "live popularity feeds"]
    async fn live_popularity() {
        let services = Services::new(
            Store::in_memory().unwrap(),
            Market::new(crate::market::Urls::default()).unwrap(),
            None,
        );
        collect(&Client::new(), &services, beijing(unix_now()), false)
            .await
            .unwrap();
        let frame = services
            .store
            .popularity(None, None)
            .unwrap()
            .frame
            .unwrap();
        let covered = frame.rows.iter().filter(|row| row.tape.is_some()).count();
        println!(
            "{} ranked, {covered} quotes, {} themes, preview {}",
            frame.rows.len(),
            frame.themes.len(),
            frame.preview
        );
        assert!(covered > 80 && !frame.themes.is_empty());
        let missing: Vec<_> = frame
            .plates
            .iter()
            .filter(|plate| plate.change.is_none())
            .map(|plate| plate.name.as_str())
            .collect();
        println!("{} plates, missing {missing:?}", frame.plates.len());
        assert!(frame.plates.iter().any(|plate| plate.change.is_some()));
    }
}
