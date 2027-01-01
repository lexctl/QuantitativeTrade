//! Whole-market syncs against a fake source.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::{Datelike, Days, NaiveDate, Weekday};
use hc_server::{
    market::{Kind, Listing, Market, Quote, Urls},
    store::Store,
    sync::{Answer, Source, Syncer},
};
use quant_core::{
    adjust::Factor,
    bar::{Bar, PRICE_SCALE},
    screener::ScreenRow,
};
use serde_json::Value;

const COUNT: usize = 30;

fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

/// Beijing time on a day, in unix seconds.
fn at(day: &str, hour: i64) -> i64 {
    let midnight = date(day).and_hms_opt(0, 0, 0).unwrap().and_utc();
    midnight.timestamp() + (hour - 8) * 3600
}

/// The day number `i` of a security that loses a tenth in a dividend.
fn price(i: i64) -> i64 {
    10_000 + i % 7 * 100
}

/// A market of weekdays, open through `today`, that counts what it is asked.
struct Fake {
    today: NaiveDate,
    /// The price scale from this day on, for every security.
    dividend: Option<NaiveDate>,
    /// Whether the factor file knows the dividend already.
    factor_is_out: bool,
    halted: Option<&'static str>,
    broken: usize,
    asked_histories: Vec<String>,
    asked_factors: usize,
}

struct Shared(Mutex<Fake>);

impl Fake {
    fn days(&self) -> Vec<NaiveDate> {
        let first = date("2024-06-03");
        first
            .iter_days()
            .take_while(|day| *day <= self.today)
            .filter(|day| !matches!(day.weekday(), Weekday::Sat | Weekday::Sun))
            .collect()
    }

    fn price(&self, i: usize, day: NaiveDate) -> i64 {
        let price = price(i as i64);
        match self.dividend {
            Some(ex_date) if day >= ex_date => price * 9 / 10,
            _ => price,
        }
    }

    fn bars(&self, through: NaiveDate) -> Vec<Bar> {
        let bar = |(i, date): (usize, NaiveDate)| {
            let close = self.price(i, date);
            Bar {
                date,
                open: close,
                high: close,
                low: close,
                close,
                volume: 1_000,
            }
        };
        let days = self.days().into_iter().filter(|day| *day <= through);
        days.enumerate().map(bar).collect()
    }

    fn factors(&self) -> Vec<Factor> {
        let factor = |ex_date, f| Factor {
            ex_date,
            f,
            s: 1.0,
            u: 0.0,
        };
        let mut factors = vec![factor(date("1900-01-01"), 1.0)];
        if let Some(day) = self.dividend.filter(|_| self.factor_is_out) {
            factors.push(factor(day, 10.0 / 9.0));
        }
        factors
    }

    fn quote(&self, symbol: &str) -> Quote {
        let days = self.days();
        let i = days.len() - 1;
        let price = self.price(i, days[i]) as f64 / PRICE_SCALE;
        let halted = self.halted == Some(symbol);
        // The day before on today's scale, as the exchange gives it.
        let prev_close = match self.dividend == Some(days[i]) {
            true => self.price(i - 1, days[i]),
            false => self.price(i - 1, days[i - 1]),
        };
        Quote {
            bids: [None;5], asks: [None;5],
            time: None,
            symbol: symbol.to_owned(),
            name: symbol.to_owned(),
            date: days[i],
            price,
            prev_close: prev_close as f64 / PRICE_SCALE,
            change_pct: 1.5,
            open: price,
            high: price,
            low: price,
            volume: if halted { 0 } else { 1_000 },
            amount: if halted { 0.0 } else { 9_999.0 },
            turnover: Some(2.0),
            pe: Some(20.0),
            pb: None,
            market_cap: Some(1e9),
            limit_up: None,
            limit_down: None,
            volume_ratio: None,
        }
    }
}

fn symbol(i: usize) -> String {
    format!("sh{:06}", 600_000 + i)
}

impl Source for Shared {
    fn days(&self, now: i64) -> Answer<'_, Vec<NaiveDate>> {
        let settled = hc_server::market::settled_day(now);
        let mut days = self.0.lock().unwrap().days();
        days.retain(|day| *day <= settled);
        Box::pin(async move { Ok(days) })
    }

    fn universe(&self) -> Answer<'_, Vec<Listing>> {
        let listing = |i| Listing {
            symbol: symbol(i),
            name: format!("证券{i}"),
            kind: Kind::Stock,
        };
        Box::pin(async move { Ok((0..COUNT).map(listing).collect()) })
    }

    fn quotes<'a>(&'a self, symbols: &'a [String]) -> Answer<'a, Vec<Quote>> {
        let fake = self.0.lock().unwrap();
        let quotes = symbols.iter().map(|symbol| fake.quote(symbol)).collect();
        Box::pin(async move { Ok(quotes) })
    }

    fn history<'a>(&'a self, symbol: &'a str, now: i64) -> Answer<'a, (Vec<Bar>, Vec<Factor>)> {
        let mut fake = self.0.lock().unwrap();
        fake.asked_histories.push(symbol.to_owned());
        let settled = hc_server::market::settled_day(now);
        let number: usize = symbol[2..].parse().unwrap();
        let answer = match number - 600_000 < fake.broken {
            true => Err("坏了".to_owned()),
            false => Ok((fake.bars(settled), fake.factors())),
        };
        Box::pin(async move { answer })
    }

    fn factors<'a>(&'a self, _symbol: &'a str) -> Answer<'a, Vec<Factor>> {
        let mut fake = self.0.lock().unwrap();
        fake.asked_factors += 1;
        let factors = fake.factors();
        Box::pin(async move { Ok(factors) })
    }
}

struct Fixture {
    store: Store,
    source: Arc<Shared>,
    sync: Syncer,
}

impl Fixture {
    /// A market open through Friday 2025-02-28.
    fn new() -> Self {
        let store = Store::in_memory().unwrap();
        let source = Arc::new(Shared(Mutex::new(Fake {
            today: date("2025-02-28"),
            dividend: None,
            factor_is_out: true,
            halted: None,
            broken: 0,
            asked_histories: Vec::new(),
            asked_factors: 0,
        })));
        let sync = Syncer::new(store.clone(), source.clone(), Duration::ZERO);
        Self {
            store,
            source,
            sync,
        }
    }

    async fn synced() -> Self {
        let fixture = Self::new();
        fixture.sync.run(at("2025-02-28", 16)).await.unwrap();
        fixture.change(|fake| fake.asked_histories.clear());
        fixture
    }

    fn change<T>(&self, f: impl FnOnce(&mut Fake) -> T) -> T {
        f(&mut self.source.0.lock().unwrap())
    }

    /// Moves the market on to `day` and syncs after its close.
    async fn next(&self, day: &str) {
        self.change(|fake| fake.today = date(day));
        self.sync.run(at(day, 16)).await.unwrap();
    }

    fn dates(&self, i: usize) -> Vec<NaiveDate> {
        let history = self.store.history(&symbol(i)).unwrap().unwrap();
        history.bars.iter().map(|bar| bar.date).collect()
    }

    fn screened(&self) -> (NaiveDate, Vec<ScreenRow>) {
        let (day, _) = self.store.latest_screen().unwrap().unwrap();
        (day, self.store.screen_rows(day).unwrap())
    }

    async fn status(&self) -> Value {
        serde_json::to_value(self.sync.status().await.unwrap()).unwrap()
    }
}

#[tokio::test]
async fn the_first_sync_fetches_every_history_once() {
    let fixture = Fixture::synced().await;
    let (day, rows) = fixture.screened();
    assert_eq!((day, rows.len()), (date("2025-02-28"), COUNT));
    assert_eq!((rows[3].name.as_str(), rows[3].change), ("证券3", 1.5));
    assert_eq!((rows[3].amount, rows[3].pe), (9_999.0, Some(20.0)));
    assert_eq!(rows[3].days, fixture.change(|fake| fake.days().len()));
    let status = fixture.status().await;
    assert_eq!(status["running"], false);
    assert_eq!(status["failed"], 0);
    assert_eq!(status["as_of"], "2025-02-28");
    assert_eq!(
        (&status["rows"], &status["symbols"]),
        (&30.into(), &30.into())
    );

    fixture.sync.run(at("2025-02-28", 17)).await.unwrap();
    assert!(fixture.change(|fake| fake.asked_histories.is_empty()));
    assert_eq!(fixture.screened(), (day, rows));
}

#[tokio::test]
async fn the_next_day_comes_from_the_quotes() {
    let fixture = Fixture::synced().await;
    fixture.next("2025-03-03").await;
    assert!(fixture.change(|fake| fake.asked_histories.is_empty()));
    let expected = fixture.change(|fake| fake.days());
    assert_eq!(fixture.dates(0), expected);
    assert_eq!(fixture.screened().0, date("2025-03-03"));
}

#[tokio::test]
async fn a_missed_day_is_not_left_out() {
    let fixture = Fixture::synced().await;
    fixture.next("2025-03-03").await;
    // The PC was off on the 4th.
    fixture.next("2025-03-05").await;
    let expected = fixture.change(|fake| fake.days());
    assert!(expected.contains(&date("2025-03-04")));
    assert_eq!(fixture.dates(0), expected);
    assert_eq!(fixture.change(|fake| fake.asked_histories.len()), COUNT);
}

#[tokio::test]
async fn a_dividend_is_not_a_loss() {
    let fixture = Fixture::synced().await;
    fixture.change(|fake| fake.dividend = Some(date("2025-03-03")));
    let before = fixture.screened().1[0].technicals.clone();
    fixture.next("2025-03-03").await;
    assert_eq!(fixture.change(|fake| fake.asked_factors), COUNT);
    let after = fixture.screened().1[0].technicals.clone();
    // The prices only move within 6%; the tenth paid out must not show.
    let gap = |t: &quant_core::screener::Technicals| t.ma20_gap.unwrap();
    assert!(
        gap(&before).abs() < 4.0 && gap(&after).abs() < 4.0,
        "{after:?}"
    );
    assert!(after.drawdown.unwrap() > -6.0, "{after:?}");
}

#[tokio::test]
async fn a_late_factor_is_fetched_the_day_after() {
    let fixture = Fixture::synced().await;
    fixture.change(|fake| {
        fake.dividend = Some(date("2025-03-03"));
        fake.factor_is_out = false;
    });
    fixture.next("2025-03-03").await;
    fixture.change(|fake| fake.factor_is_out = true);
    fixture.next("2025-03-04").await;
    assert_eq!(fixture.change(|fake| fake.asked_histories.len()), COUNT);
    let drawdown = fixture.screened().1[0].technicals.drawdown.unwrap();
    assert!(drawdown > -6.0, "{drawdown}");
}

#[tokio::test]
async fn a_halted_security_gets_no_bar_and_is_not_fetched_again() {
    let fixture = Fixture::synced().await;
    fixture.change(|fake| fake.halted = Some("sh600001"));
    fixture.next("2025-03-03").await;
    fixture.next("2025-03-04").await;
    assert_eq!(fixture.dates(1).last(), Some(&date("2025-02-28")));
    assert_eq!(fixture.screened().1[1].amount, 0.0);
    let asked = fixture.change(|fake| std::mem::take(&mut fake.asked_histories));
    assert!(asked.is_empty(), "{asked:?}");
}

#[tokio::test]
async fn while_the_market_is_open_the_day_before_is_screened() {
    let fixture = Fixture::new();
    fixture.change(|fake| fake.today = date("2025-03-03"));
    fixture.sync.run(at("2025-03-03", 11)).await.unwrap();
    let (day, rows) = fixture.screened();
    assert_eq!(day, date("2025-02-28"));
    assert_eq!(fixture.dates(0).last(), Some(&day));
    let (last, before) = fixture.change(|fake| {
        let bars = fake.bars(day);
        (
            bars[bars.len() - 1].close as f64,
            bars[bars.len() - 2].close as f64,
        )
    });
    assert_eq!(rows[0].price, last / PRICE_SCALE);
    assert!((rows[0].change - (last / before - 1.0) * 100.0).abs() < 1e-9);
    assert!((rows[0].amount - last).abs() < 1e-6);
}

#[tokio::test]
async fn a_few_failures_are_reported_but_many_keep_the_old_results() {
    let fixture = Fixture::new();
    fixture.change(|fake| fake.broken = 3);
    fixture.sync.run(at("2025-02-28", 16)).await.unwrap();
    assert_eq!(fixture.screened().1.len(), COUNT - 3);
    let status = fixture.status().await;
    assert_eq!(status["failed"], 3);
    assert_eq!(status["errors"][0]["symbol"], "sh600000");

    // Later only what is missing is fetched.
    fixture.change(|fake| {
        fake.broken = 0;
        fake.asked_histories.clear();
    });
    fixture.sync.run(at("2025-02-28", 17)).await.unwrap();
    assert_eq!(fixture.change(|fake| fake.asked_histories.len()), 3);

    let fixture = Fixture::new();
    fixture.change(|fake| fake.broken = 10);
    let error = fixture.sync.run(at("2025-02-28", 16)).await.unwrap_err();
    assert!(error.contains("20 / 30"), "{error}");
    assert_eq!(fixture.store.latest_screen().unwrap(), None);

    let fixture = Fixture::new();
    fixture.change(|fake| fake.broken = COUNT);
    let error = fixture.sync.run(at("2025-02-28", 16)).await.unwrap_err();
    assert!(error.contains("已停止"), "{error}");
    assert_eq!(fixture.change(|fake| fake.asked_histories.len()), 20);
    assert_eq!(fixture.status().await["last_error"], error);
}

#[tokio::test]
async fn it_follows_the_market_once_a_sync_was_started() {
    let fixture = Fixture::new();
    let evening = at("2025-02-28", 18);
    assert_eq!(fixture.sync.catch_up(evening).await, Ok(false));
    assert!(fixture.sync.start().await.unwrap());
    while fixture.status().await["running"] == true {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(fixture.screened().0, date("2025-02-28"));
    // Nothing new on the weekend.
    assert_eq!(fixture.sync.catch_up(at("2025-03-01", 18)).await, Ok(false));
    fixture.change(|fake| fake.today = date("2025-03-03"));
    assert_eq!(fixture.sync.catch_up(at("2025-03-03", 11)).await, Ok(false));
    assert_eq!(fixture.sync.catch_up(at("2025-03-03", 16)).await, Ok(true));
    assert_eq!(fixture.screened().0, date("2025-03-03"));
}

/// Two pages of shares, each of which first comes back empty, and no ETFs.
#[tokio::test]
async fn an_empty_page_is_asked_for_again() {
    use axum::{Router, extract::Query, routing::get};
    use std::collections::{HashMap, HashSet};

    let seen = Arc::new(Mutex::new(HashSet::new()));
    let page = move |Query(query): Query<HashMap<String, String>>| {
        let first = seen.lock().unwrap().insert(query["page"].clone());
        let page: usize = query["page"].parse().unwrap();
        let rows = (0..if page == 1 { 100 } else { 50 }).map(|i| {
            let symbol = symbol(page * 100 + i);
            serde_json::json!({ "symbol": symbol, "code": symbol[2..], "name": "x" })
        });
        let body = Value::Array(rows.collect()).to_string();
        std::future::ready(if first { String::new() } else { body })
    };
    let count = |Query(query): Query<HashMap<String, String>>| {
        std::future::ready(if query["node"] == "hs_a" {
            "\"150\""
        } else {
            "\"0\""
        })
    };
    let base = "/quotes_service/api/json_v2.php/Market_Center";
    let router = Router::new()
        .route(&format!("{base}.getHQNodeStockCount"), get(count))
        .route(&format!("{base}.getHQNodeData"), get(page));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let urls = Urls {
        list: format!("http://{}", listener.local_addr().unwrap()),
        ..Urls::default()
    };
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let market = Market::with_pause(urls, Duration::ZERO).unwrap();
    assert_eq!(market.universe().await.unwrap().len(), 150);
}

/// The real list and calendar: 74 pages, half a minute. `-- --ignored`
#[tokio::test]
#[ignore = "uses the network"]
async fn the_real_market_is_listed() {
    let market = Market::new(Urls::default()).unwrap();
    let list = market.universe().await.unwrap();
    let etfs = list.iter().filter(|item| item.kind == Kind::Etf).count();
    assert!(list.len() - etfs > 5_000 && etfs > 1_500, "{}", list.len());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let days = Source::days(&market, now.as_secs() as i64).await.unwrap();
    let last = *days.last().unwrap();
    assert!(
        last + Days::new(15)
            > chrono::DateTime::UNIX_EPOCH.date_naive() + Days::new(now.as_secs() / 86_400)
    );
}
