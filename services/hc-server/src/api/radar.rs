use super::*;
use quant_core::radar::{Frame, Report, Stock};
use reqwest::Client;
use std::{
    collections::{BTreeMap, HashSet},
    sync::Weak,
};

type Outcome<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Deserialize)]
pub(super) struct Filter {
    date: Option<NaiveDate>,
    at: Option<NaiveTime>,
}

pub(super) async fn report(State(services): Shared, Query(filter): Query<Filter>) -> Reply<Report> {
    let store = services.store.clone();
    let mut report = tokio::task::spawn_blocking(move || {
        let mut report = store.radar(filter.date, filter.at)?;
        if let Some(frame) = &mut report.frame {
            store.radar_history(frame)?;
        }
        Ok::<_, rusqlite::Error>(report)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))??;
    if filter.date.is_none()
        && filter.at.is_none()
        && let Some(frame) = &mut report.frame
    {
        reconcile(&services.market, frame);
    }
    Ok(Json(report))
}

fn reconcile(market: &Market, frame: &mut Frame) {
    use quant_core::scan::LimitState;
    for stock in &mut frame.stocks {
        let minimum = stock.quote_time.unwrap_or(frame.time).max(frame.time);
        let Some(quote) = market.latest(&stock.symbol, frame.date, Some(minimum)) else {
            continue;
        };
        let state = quote.limit_state();
        if state == LimitState::Trading && quote.high < quote.limit_up.unwrap_or_default() {
            continue;
        }
        stock.quote_time = quote.time;
        stock.price = quote.price;
        stock.change = quote.change_pct;
        stock.limit_state = state;
        if !stock.sealed() {
            stock.fund = 0.;
            stock.height = 0;
        }
    }
}

#[derive(Deserialize)]
struct ResponseBody<T> {
    rc: i32,
    data: T,
}
#[derive(Deserialize)]
struct Pool {
    tc: usize,
    qdate: u32,
    pool: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "c")]
    code: String,
    #[serde(rename = "n")]
    name: String,
    #[serde(rename = "p")]
    price: f64,
    zdp: f64,
    fbt: u32,
    lbt: Option<u32>,
    zbc: u32,
    lbc: Option<u32>,
    fund: Option<f64>,
    ltsz: f64,
    hybk: String,
}
fn parse_time(value: u32) -> Outcome<NaiveTime> {
    Ok(NaiveTime::parse_from_str(&format!("{value:06}"), "%H%M%S")?)
}
fn frame(sealed: Pool, open: Pool, now: NaiveDateTime) -> Outcome<Frame> {
    let date = NaiveDate::parse_from_str(&sealed.qdate.to_string(), "%Y%m%d")?;
    if sealed.qdate != open.qdate || date > now.date() {
        return Err("双榜日期异常".into());
    }
    let close = NaiveTime::from_hms_opt(15, 0, 0).unwrap();
    let time = if date < now.date() {
        close
    } else {
        now.time().min(close)
    };
    let mut symbols = HashSet::new();
    let mut stocks = Vec::new();
    for (pool, is_sealed) in [(sealed, true), (open, false)] {
        if pool.tc != pool.pool.len() {
            return Err("榜单不完整".into());
        }
        for item in pool.pool {
            if item.code.len() != 6
                || !item.code.bytes().all(|digit| digit.is_ascii_digit())
                || item.price <= 0.0
                || !symbols.insert(item.code.clone())
            {
                return Err("无效或重复行情".into());
            }
            let prefix = match item.code.as_bytes()[0] {
                b'6' => "sh",
                b'0' | b'3' => "sz",
                b'4' | b'8' | b'9' => "bj",
                _ => return Err("未知证券".into()),
            };
            let first = parse_time(item.fbt)?;
            let (last, height, fund) = if is_sealed {
                let last = parse_time(item.lbt.ok_or("缺少末封时间")?)?;
                if last < first || last > time {
                    return Err("末封时间异常".into());
                }
                (
                    Some(last),
                    item.lbc.filter(|height| *height > 0).ok_or("连板数异常")?,
                    item.fund.ok_or("缺少封单金额")?,
                )
            } else {
                (None, 0, 0.0)
            };
            if first > time {
                return Err("首次触板时间异常".into());
            }
            stocks.push(Stock {
                quote_time: None,
                limit_state: Default::default(),
                symbol: format!("{prefix}{}", item.code),
                name: item.name,
                change: item.zdp,
                price: item.price / 1000.0,
                first,
                last,
                opens: item.zbc,
                height,
                fund,
                floating: item.ltsz,
                industry: item.hybk,
                topics: Vec::new(),
                reversal: false,
                history: Vec::new(),
            });
        }
    }
    Ok(Frame { date, time, stocks })
}
async fn pool(client: &Client, kind: &str, date: NaiveDate) -> Outcome<Pool> {
    let url = format!(
        "https://push2ex.eastmoney.com/getTopic{kind}Pool?ut=7eea3edcaed734bea9cbfc24409ed989&dpt=wz.ztzt&Pageindex=0&pagesize=1000&sort=fbt:asc&date={}",
        date.format("%Y%m%d")
    );
    let body = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json::<ResponseBody<Pool>>()
        .await?;
    if body.rc != 0 {
        return Err("榜单请求失败".into());
    }
    Ok(body.data)
}

async fn refresh(client: &Client, store: &Store) -> Outcome<()> {
    let today = beijing(unix_now()).date();
    let (sealed, open) = tokio::try_join!(pool(client, "ZT", today), pool(client, "ZB", today))?;
    let mut result = frame(sealed, open, beijing(unix_now()))?;
    if let Some(session) = store.reversal_session(result.date)? {
        for stock in &mut result.stocks {
            stock.reversal = session
                .rows
                .iter()
                .any(|row| row.candidate.symbol == stock.symbol && row.strong() == Some(true));
        }
    }
    store.save_radar(&result)?;
    Ok(())
}

#[derive(Deserialize)]
struct Boards {
    diff: BTreeMap<String, Board>,
}
#[derive(Deserialize)]
struct Board {
    f14: String,
}
async fn topics(client: &Client, symbol: &str) -> Outcome<Vec<String>> {
    let market = if symbol.starts_with("sh") { 1 } else { 0 };
    let url = format!(
        "https://push2.eastmoney.com/api/qt/slist/get?secid={market}.{}&fields=f12,f14&pi=0&pz=100&po=1&fid=f3&spt=3&fltt=2&invt=2",
        &symbol[2..]
    );
    let body = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json::<ResponseBody<Boards>>()
        .await?;
    if body.rc != 0 {
        return Err("题材请求失败".into());
    }
    let mut topics = body
        .data
        .diff
        .into_values()
        .map(|item| item.f14)
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    topics.sort();
    topics.dedup();
    Ok(topics)
}
async fn fill(client: &Client, store: &Store) -> Outcome<()> {
    let Some(frame) = store.radar(None, None)?.frame else {
        return Ok(());
    };
    for stock in frame
        .stocks
        .into_iter()
        .filter(|stock| stock.topics.is_empty())
    {
        let names = match topics(client, &stock.symbol).await {
            Ok(names) if !names.is_empty() => names,
            Ok(_) => continue,
            Err(error) => {
                eprintln!("板块 {}: {error}", stock.symbol);
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        let now = beijing(unix_now());
        let time = if now.date() == frame.date {
            now.time().min(NaiveTime::from_hms_opt(15, 0, 0).unwrap())
        } else {
            frame.time
        };
        store.radar_topics(frame.date, time, &stock.symbol, &names)?;
        tokio::time::sleep(Duration::from_millis(450)).await;
    }
    Ok(())
}

pub(super) fn start(weak: Weak<Services>) {
    let Ok(client) = Client::builder().timeout(Duration::from_secs(10)).build() else {
        return;
    };
    let enrich = weak.clone();
    let other = client.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(12)).await;
            let Some(store) = enrich.upgrade().map(|service| service.store.clone()) else {
                break;
            };
            if let Err(error) = fill(&other, &store).await {
                eprintln!("封板题材: {error}");
                tokio::time::sleep(Duration::from_secs(90)).await;
            }
        }
    });
    tokio::spawn(async move {
        let mut last = None;
        while let Some(store) = weak.upgrade().map(|service| service.store.clone()) {
            let now = beijing(unix_now());
            let active = now.weekday().number_from_monday() <= 5
                && matches!(now.hour()*60+now.minute(),565..=691|780..=905);
            if active || last != Some(now.date()) {
                match refresh(&client, &store).await {
                    Ok(()) => last = Some(now.date()),
                    Err(error) => eprintln!("封板雷达: {error}"),
                }
            }
            tokio::time::sleep(Duration::from_secs(if active { 30 } else { 60 })).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coherent_replay() {
        let now = NaiveDate::from_ymd_opt(2026, 12, 31)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let pool = |sealed: bool| Pool {
            tc: 1,
            qdate: 20261231,
            pool: vec![Entry {
                code: "600001".into(),
                name: "样本".into(),
                price: 11000.0,
                zdp: 10.0,
                fbt: 93000,
                lbt: sealed.then_some(93100),
                zbc: 1,
                lbc: Some(2),
                fund: Some(100.0),
                ltsz: 10000.0,
                hybk: "行业".into(),
            }],
        };
        let empty = || Pool {
            tc: 0,
            qdate: 20261231,
            pool: vec![],
        };
        assert!(frame(pool(true), pool(false), now).is_err());
        let store = Store::in_memory().unwrap();
        let opened = frame(empty(), pool(false), now).unwrap();
        store.save_radar(&opened).unwrap();
        let later = now + chrono::Duration::minutes(1);
        let mut resealed = pool(true);
        resealed.pool[0].lbt = 100100.into();
        let sealed = frame(resealed, empty(), later).unwrap();
        store.save_radar(&sealed).unwrap();
        let mut prior = sealed.clone();
        prior.date = now.date().pred_opt().unwrap();
        prior.time = NaiveTime::from_hms_opt(15, 0, 0).unwrap();
        prior.stocks[0].height = 1;
        store.save_radar(&prior).unwrap();
        let minutes = BTreeMap::from([(now.time(), 100.)]);
        let days = BTreeMap::from([(prior.date, minutes.clone()), (now.date(), minutes)]);
        store.save_turnover(&days, &days).unwrap();
        let snapshot = store.pulse(now.date()).unwrap().breadth;
        assert_eq!(snapshot.boards[0].broken, 1);
        assert_eq!(snapshot.boards[1].resealed, 1);
        let tiers = snapshot.promotion.unwrap();
        assert_eq!((tiers[0].advanced, tiers[0].eligible), (1, 1));
        assert_eq!(tiers[1].eligible, 0);
        store.save_radar(&sealed).unwrap();
        store
            .radar_topics(now.date(), later.time(), "sh600001", &["电力".into()])
            .unwrap();
        assert_eq!(
            store.radar(None, Some(now.time())).unwrap().frame,
            Some(opened)
        );
        let report = store.radar(None, None).unwrap();
        assert_eq!(report.times.len(), 2);
        let mut latest = report.frame.unwrap();
        store.radar_history(&mut latest).unwrap();
        let stocks = latest.stocks;
        assert_eq!(stocks[0].history.len(), 2);
        assert!(!stocks[0].history[0].sealed && stocks[0].history[1].sealed);
        assert_eq!(stocks[0].quality(), Some(90));
        assert_eq!(quant_core::radar::ranking(&stocks)[0].1.multiple, 1);
    }
    #[tokio::test]
    #[ignore = "live Eastmoney feed"]
    async fn live_radar() {
        let store = Store::in_memory().unwrap();
        let client = Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        refresh(&client, &store).await.unwrap();
        let result = store.radar(None, None).unwrap().frame.unwrap();
        println!(
            "{} {:?}",
            result.date,
            quant_core::radar::Stats::count(&result.stocks)
        );
        assert!(!topics(&client, "sh603138").await.unwrap().is_empty());
        use axum::{body::Body, http::Request};
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let token = "radar-in-process-only".repeat(2);
        let services = Services::new(
            store,
            Market::new(crate::market::Urls::default()).unwrap(),
            None,
        );
        let app = crate::app(&token, services).unwrap();
        let path = "/api/v1/market/radar";
        let request = Request::get(path).body(Body::empty()).unwrap();
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        for (time, available) in [("15:00:00", true), ("09:10:00", false)] {
            let request = Request::get(format!("{path}?date={}&at={time}", result.date))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let data: Report = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(data.frame.is_some(), available);
            if let Some(frame) = data.frame {
                assert_eq!(frame.stocks.len(), result.stocks.len());
                assert!(frame.stocks.iter().all(|stock| !stock.history.is_empty()));
            }
        }
    }
}
