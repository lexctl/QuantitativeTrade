use super::*;
use quant_core::scan::{Industry, Report, Status, Stock};
use quant_core::screener::ScreenPlan;
use std::{
    collections::{HashMap, VecDeque},
    sync::Weak,
    time::Instant,
};
use tokio::sync::RwLock;

pub(super) type Cache = RwLock<Report>;

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Filter {
    mode: usize,
    gap: Option<f64>,
    search: String,
    industry: String,
    offset: usize,
    sort: String,
    descending: bool,
    min_change: Option<f64>,
    min_amount: Option<f64>,
}
fn select(data: &Report, filter: &Filter) -> Report {
    let mut result = Report {
        status: data.status.clone(),
        plans: data.plans.clone(),
        plan_date: data.plan_date,
        ..Report::default()
    };
    let needle = filter.search.trim().to_uppercase();
    if filter.mode == 4 {
        result.industries = data
            .industries
            .iter()
            .filter(|sector| sector.name.to_uppercase().contains(&needle))
            .cloned()
            .collect();
        result.matches = result.industries.len();
        return result;
    }
    if filter.mode == 6 {
        result.missing = data.missing.clone();
        return result;
    }
    let mut rows = data
        .rows
        .iter()
        .filter(|stock| {
            if !filter.industry.is_empty() && stock.industry != filter.industry {
                return false;
            }
            if !needle.is_empty()
                && !stock.symbol.to_uppercase().contains(&needle)
                && !stock.name.to_uppercase().contains(&needle)
                && !stock.industry.to_uppercase().contains(&needle)
            {
                return false;
            }
            match filter.mode {
                1 => stock.unusual(),
                2 => {
                    stock.approaching()
                        && stock
                            .gap
                            .is_some_and(|gap| gap <= filter.gap.unwrap_or(3.0))
                }
                3 => stock.amount_1m.is_some() || stock.amount > 0.0,
                5 => {
                    let custom = filter.min_change.is_some() || filter.min_amount.is_some();
                    if custom {
                        filter.min_change.is_none_or(|min| stock.change >= min)
                            && filter.min_amount.is_none_or(|min| stock.amount >= min)
                    } else {
                        !stock.plans.is_empty()
                    }
                }
                _ => true,
            }
        })
        .collect::<Vec<_>>();
    let has_minute = rows.iter().any(|stock| stock.amount_1m.is_some());
    let rank = |stock: &Stock| match filter.mode {
        1 => stock.speed.unwrap_or_default().abs(),
        2 => -stock.gap.unwrap_or_default(),
        3 if has_minute => stock.amount_1m.unwrap_or(-1.0),
        3 => stock.amount,
        _ => stock.change,
    };
    rows.sort_by(|left, right| {
        let directed = |order: std::cmp::Ordering| {
            if filter.descending { order.reverse() } else { order }
        };
        let numeric = |first: Option<f64>, second: Option<f64>| match (first, second) {
            (Some(first), Some(second)) => directed(first.total_cmp(&second)),
            _ => second.is_some().cmp(&first.is_some()),
        };
        let order = match filter.sort.as_str() {
            "name" => directed(left.name.cmp(&right.name)),
            "symbol" => directed(left.symbol.cmp(&right.symbol)),
            "price" => directed(left.price.total_cmp(&right.price)),
            "change" => directed(left.change.total_cmp(&right.change)),
            "gap" => numeric(left.gap, right.gap),
            "speed" => numeric(left.speed, right.speed),
            "amount_1m" => numeric(left.amount_1m, right.amount_1m),
            "volume_ratio" => numeric(left.volume_ratio, right.volume_ratio),
            "amount" => directed(left.amount.total_cmp(&right.amount)),
            "industry" => directed(left.industry.cmp(&right.industry)),
            _ => rank(right).total_cmp(&rank(left)),
        };
        order.then_with(|| left.symbol.cmp(&right.symbol))
    });
    result.matches = rows.len();
    result.rows = rows
        .into_iter()
        .skip(filter.offset)
        .take(80)
        .cloned()
        .collect();
    result
}
pub(super) async fn report(State(services): Shared, Query(filter): Query<Filter>) -> Reply<Report> {
    let data = services.scan.read().await;
    Ok(Json(select(&data, &filter)))
}

#[derive(Clone, Copy)]
struct Point {
    at: NaiveDateTime,
    price: f64,
    amount: f64,
    volume: i64,
}
#[derive(Default)]
struct Window(VecDeque<Point>);
impl Window {
    fn update(&mut self, now: Point) -> (Option<f64>, Option<f64>, Option<f64>) {
        if let Some(previous) = self.0.back() {
            let gap = (now.at - previous.at).num_seconds();
            if gap < 0 {
                return (None, None, None);
            }
            if gap > 45 || now.volume < previous.volume || now.amount < previous.amount {
                self.0.clear();
            } else if gap == 0 {
                self.0.pop_back();
            }
        }
        self.0.push_back(now);
        while self
            .0
            .get(1)
            .is_some_and(|point| (now.at - point.at).num_seconds() >= 240)
        {
            self.0.pop_front();
        }
        let past = |seconds: i64| {
            self.0
                .iter()
                .rev()
                .find(|point| (now.at - point.at).num_seconds() >= seconds)
        };
        let Some(minute) = past(60) else {
            return (None, None, None);
        };
        let speed = 100.0 * (now.price / minute.price - 1.0);
        let amount = now.amount - minute.amount;
        let ratio = past(240).and_then(|base| {
            let prior = minute.volume - base.volume;
            if prior <= 0 {
                return None;
            }
            let duration = (minute.at - base.at).num_seconds() as f64;
            Some(
                (now.volume - minute.volume) as f64 * duration
                    / (prior as f64 * (now.at - minute.at).num_seconds() as f64),
            )
        });
        (Some(speed), Some(amount), ratio)
    }
}

#[derive(Default)]
struct Engine {
    symbols: Vec<String>,
    industry: HashMap<String, String>,
    windows: HashMap<String, Window>,
    baseline: HashMap<String, ScreenRow>,
    plan_date: Option<NaiveDate>,
    plans: Vec<ScreenPlan>,
    day: Option<NaiveDate>,
    hot: Vec<String>,
}
impl Engine {
    fn plans(&mut self, store: &Store) -> rusqlite::Result<()> {
        self.plans = store
            .saved_screens()?
            .into_iter()
            .filter_map(|draft| draft.plan)
            .collect();
        if !self.plans.is_empty()
            && let Some((date, _)) = store.latest_screen()?
            && Some(date) != self.plan_date
        {
            self.baseline = store
                .screen_rows(date)?
                .into_iter()
                .map(|row| (row.symbol.clone(), row))
                .collect();
            self.plan_date = Some(date);
        }
        Ok(())
    }
    fn stock(&mut self, quote: Quote, time: NaiveTime) -> Stock {
        let at = quote.date.and_time(time);
        let point = Point {
            at,
            price: quote.price,
            amount: quote.amount,
            volume: quote.volume,
        };
        let (speed, amount_1m, volume_ratio) = self
            .windows
            .entry(quote.symbol.clone())
            .or_default()
            .update(point);
        let sum = |levels: [Option<(f64, i64)>; 5]| {
            levels
                .iter()
                .flatten()
                .map(|(_, volume)| *volume as f64)
                .sum::<f64>()
        };
        let buy = sum(quote.bids);
        let sell = sum(quote.asks);
        let imbalance = (buy + sell > 0.0).then(|| 100.0 * (buy - sell) / (buy + sell));
        let gap = quote
            .limit_up
            .filter(|limit| *limit > quote.prev_close && *limit >= quote.price)
            .map(|limit| 100.0 * (limit - quote.price) / limit);
        let mut plans = Vec::new();
        if let Some(row) = self.baseline.get_mut(&quote.symbol) {
            row.price = quote.price;
            row.change = quote.change_pct;
            row.amount = quote.amount;
            row.pe = quote.pe;
            row.pb = quote.pb;
            row.turnover = quote.turnover;
            row.market_cap = quote.market_cap;
            for plan in &self.plans {
                if plan.screen.matches(row) {
                    plans.push(plan.name.clone());
                }
            }
        }
        Stock {
            limit_state: quote.limit_state(),
            industry: self
                .industry
                .get(&quote.symbol)
                .cloned()
                .unwrap_or_default(),
            symbol: quote.symbol,
            name: quote.name,
            time,
            price: quote.price,
            change: quote.change_pct,
            amount: quote.amount,
            gap,
            speed,
            amount_1m,
            volume_ratio,
            imbalance,
            plans,
        }
    }
}
fn sectors(rows: &[Stock]) -> Vec<Industry> {
    let mut groups = HashMap::<String, Industry>::new();
    for stock in rows.iter().filter(|stock| !stock.industry.is_empty()) {
        let group = groups.entry(stock.industry.clone()).or_default();
        group.name.clone_from(&stock.industry);
        group.members += 1;
        group.rising += usize::from(stock.change > 0.0);
        group.strong += usize::from(stock.change >= 5.0);
        group.average += stock.change;
        group.amount += stock.amount;
    }
    let mut groups = groups.into_values().collect::<Vec<_>>();
    for group in &mut groups {
        group.average /= group.members as f64;
    }
    groups.sort_by(|left, right| {
        right
            .strong
            .cmp(&left.strong)
            .then(right.average.total_cmp(&left.average))
    });
    groups
}

async fn batch(market: &Market, symbols: &[String]) -> Vec<Quote> {
    tokio::time::timeout(Duration::from_secs(4), market.scan_quotes(symbols))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}
async fn collect(market: &Market, symbols: &[String]) -> (HashMap<String, Quote>, usize) {
    let mut received = HashMap::new();
    let mut failed = 0;
    for group in symbols.chunks(MAX_SYMBOLS * 2) {
        let (first, second) = group.split_at(group.len().min(MAX_SYMBOLS));
        let (left, right) = tokio::join!(batch(market, first), async {
            if second.is_empty() {
                Vec::new()
            } else {
                batch(market, second).await
            }
        });
        for (requested, quotes) in [(first, left), (second, right)] {
            if !requested.is_empty() && quotes.is_empty() {
                failed += 1;
            }
            for quote in quotes {
                if requested.contains(&quote.symbol) && quote.time.is_some() {
                    received.insert(quote.symbol.clone(), quote);
                }
            }
        }
        if group.len() == 2 * MAX_SYMBOLS {
            tokio::time::sleep(Duration::from_millis(160)).await;
        }
    }
    (received, failed)
}

impl Engine {
    async fn sweep(&mut self, market: &Market) -> Result<Report, String> {
        let started = Instant::now();
        let (mut quotes, failed_batches) = collect(market, &self.symbols).await;
        let now = beijing(unix_now());
        let mut counts = HashMap::new();
        for quote in quotes.values().filter(|quote| quote.date <= now.date()) {
            *counts.entry(quote.date).or_insert(0usize) += 1;
        }
        let date = counts
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map(|(date, _)| date)
            .ok_or("行情源无有效日期")?;
        if self.day.is_some_and(|old| date < old) {
            return Err("报价交易日回退".into());
        }
        if self.day != Some(date) {
            self.windows.clear();
            self.day = Some(date);
        }
        let mut rows = Vec::new();
        let mut missing = Vec::new();
        let mut lag = None;
        let mut received = 0;
        for index in 0..self.symbols.len() {
            let symbol = &self.symbols[index];
            let Some(quote) = quotes.remove(symbol).filter(|quote| quote.date == date) else {
                missing.push(symbol.clone());
                continue;
            };
            received += 1;
            if quote.price <= 0.0 || quote.volume <= 0 || quote.prev_close <= 0.0 {
                continue;
            }
            let time = quote.time.unwrap();
            if date == now.date() && alerts::trading(now) {
                let age = (now - date.and_time(time)).num_seconds();
                lag = Some(lag.unwrap_or(0i64).max(age));
                if !(-5..=60).contains(&age) {
                    continue;
                }
            }
            rows.push(self.stock(quote, time));
        }
        let mut candidates = rows
            .iter()
            .filter(|stock| stock.unusual() || stock.approaching())
            .collect::<Vec<_>>();
        candidates.sort_by(|left, right| {
            right.unusual().cmp(&left.unusual()).then(
                left.gap
                    .unwrap_or(f64::MAX)
                    .total_cmp(&right.gap.unwrap_or(f64::MAX)),
            )
        });
        self.hot = candidates
            .into_iter()
            .take(MAX_SYMBOLS)
            .map(|stock| stock.symbol.clone())
            .collect();
        let status = Status {
            date: Some(date),
            completed: Some(now),
            elapsed_ms: started.elapsed().as_millis() as u64,
            expected: self.symbols.len(),
            received,
            trading: rows.len(),
            beijing: self
                .symbols
                .iter()
                .filter(|symbol| symbol.starts_with("bj"))
                .count(),
            failed_batches,
            max_lag: lag,
            accelerated: if lag.is_some() { self.hot.len() } else { 0 },
            note: String::new(),
        };
        Ok(Report {
            status,
            industries: sectors(&rows),
            rows,
            missing,
            plan_date: self.plan_date,
            plans: self.plans.iter().map(|plan| plan.name.clone()).collect(),
            ..Report::default()
        })
    }
    async fn accelerate(&mut self, services: &Services) {
        if self.hot.is_empty() {
            return;
        }
        collect(&services.market, &self.hot).await;
    }

    async fn sync_quotes(&mut self, services: &Services) {
        let now = beijing(unix_now());
        let mut data = services.scan.write().await;
        if data.status.date != Some(now.date()) {
            return;
        }
        let mut changed = false;
        for row in &mut data.rows {
            if let Some(quote) = services
                .market
                .latest(&row.symbol, now.date(), Some(row.time))
                && let Some(time) = quote.time
                && (time > row.time
                    || quote.amount != row.amount
                    || quote.price != row.price
                    || quote.limit_state() != row.limit_state)
                && (-5..=60).contains(&(now - quote.date.and_time(time)).num_seconds())
            {
                *row = self.stock((*quote).clone(), time);
                changed = true;
            }
        }
        if changed {
            data.industries = sectors(&data.rows);
        }
    }
}

pub(super) fn start(weak: Weak<Services>) {
    tokio::spawn(async move {
        let mut engine = Engine::default();
        let mut listed = None;
        let mut last_full = None;
        let mut refresh_list = Instant::now();
        while let Some(services) = weak.upgrade() {
            let now = beijing(unix_now());
            let active = alerts::trading(now);
            let due = last_full.is_none_or(|last: NaiveDateTime| {
                last.date() != now.date()
                    || active
                    || (now.hour() >= 15 && last.hour() < 15)
                    || (last.hour() < 9 && now.hour() >= 9)
            });
            if !due {
                drop(services);
                tokio::time::sleep(Duration::from_secs(15)).await;
                continue;
            }
            if (listed != Some(now.date())
                || last_full.is_some_and(|last| last.hour() < 9 && now.hour() >= 9))
                && Instant::now() >= refresh_list
            {
                services.scan.write().await.status.note = "正在同步沪深北股票名单".into();
                match services.market.scan_symbols().await {
                    Ok(symbols) => {
                        engine.symbols = symbols;
                        listed = Some(now.date());
                    }
                    Err(error) => {
                        eprintln!("全市场名单 {error}");
                        if engine.symbols.is_empty()
                            && let Ok(list) = services.store.instruments()
                        {
                            engine.symbols = list
                                .into_iter()
                                .filter(|item| item.kind == crate::market::Kind::Stock)
                                .map(|item| item.symbol)
                                .collect();
                        }
                        refresh_list = Instant::now() + Duration::from_secs(300);
                    }
                }
                engine.industry = services.store.industry_map().unwrap_or_default();
            }
            let started = Instant::now();
            if engine.industry.is_empty() {
                engine.industry = services.store.industry_map().unwrap_or_default();
            }
            if let Err(error) = engine.plans(&services.store) {
                eprintln!("全市场选股方案 {error}");
            }
            match engine.sweep(&services.market).await {
                Ok(mut data) => {
                    if listed != Some(now.date()) {
                        data.status.note = "名单同步失败，使用已有名单".into();
                    }
                    if data.status.received * 100 < data.status.expected * 95 {
                        data.status
                            .note
                            .push_str(" 行情覆盖不足 95%，统计仅含有效样本");
                    }
                    if listed == Some(now.date())
                        && data.status.received * 100 >= data.status.expected * 95
                    {
                        last_full = Some(now);
                    }
                    *services.scan.write().await = data;
                }
                Err(error) => {
                    services.scan.write().await.status.note =
                        format!("读取失败，等待重试 · {error}");
                }
            }
            let live = active && engine.day == Some(now.date());
            let period = Duration::from_secs(if live { 20 } else { 60 });
            let mut accelerated = Instant::now();
            while live && started.elapsed() + Duration::from_secs(1) < period {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if !alerts::trading(beijing(unix_now())) {
                    break;
                }
                if accelerated.elapsed() >= Duration::from_secs(4)
                    && started.elapsed() + Duration::from_secs(4) < period
                {
                    engine.accelerate(&services).await;
                    accelerated = Instant::now();
                }
                engine.sync_quotes(&services).await;
            }
            drop(services);
            tokio::time::sleep(
                period
                    .saturating_sub(started.elapsed())
                    .max(Duration::from_secs(1)),
            )
            .await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorting_precedes_pagination_and_keeps_missing_values_last() {
        let mut data = Report::default();
        for index in 0..82 {
            data.rows.push(serde_json::from_value(serde_json::json!({
                "symbol": format!("sh{index:06}"), "name": "样本", "industry": "银行",
                "time": "10:00:00", "price": 10.0, "amount": 1.0, "change": 0.0,
                "speed": (index > 0).then_some(index), "plans": []
            })).unwrap());
        }
        let mut filter = Filter { sort: "speed".into(), descending: true, ..Filter::default() };
        let first = select(&data, &filter);
        assert_eq!(first.rows[0].speed, Some(81.0));
        assert_eq!(first.rows.len(), 80);
        filter.offset = 80;
        let last = select(&data, &filter);
        assert_eq!(last.rows[0].speed, Some(1.0));
        assert_eq!(last.rows[1].speed, None);
        filter.descending = false;
        let last = select(&data, &filter);
        assert_eq!(last.rows[0].speed, Some(81.0));
        assert_eq!(last.rows[1].speed, None);
    }

    #[test]
    fn rolling_volume_resets_after_a_gap() {
        let mut window = Window::default();
        let start = NaiveDate::from_ymd_opt(2026, 12, 31)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let point = |seconds, volume| Point {
            at: start + chrono::Duration::seconds(seconds),
            price: if seconds >= 240 { 10.3 } else { 10.0 },
            amount: volume as f64 * 10.0,
            volume,
        };
        for step in 0..12 {
            window.update(point(step * 20, step * 100));
        }
        let (speed, amount, ratio) = window.update(point(240, 2100));
        assert!((speed.unwrap() - 3.0).abs() < 0.001);
        assert_eq!(amount, Some(12000.0));
        assert_eq!(ratio, Some(4.0));
        assert_eq!(window.update(point(400, 2300)), (None, None, None));
    }
    #[tokio::test]
    #[ignore = "live market data"]
    async fn live_scan() {
        let market = Market::new(crate::market::Urls::default()).unwrap();
        let mut engine = Engine {
            symbols: market.scan_symbols().await.unwrap(),
            ..Engine::default()
        };
        let result = engine.sweep(&market).await.unwrap();
        println!(
            "{:?}, missing {:?}",
            result.status,
            result.missing.iter().take(10).collect::<Vec<_>>()
        );
        assert!(
            result.status.beijing > 0
                && result.status.received * 100 >= result.status.expected * 95
        );
        assert!(
            result
                .rows
                .iter()
                .any(|stock| stock.symbol.starts_with("bj"))
        );
    }
}
