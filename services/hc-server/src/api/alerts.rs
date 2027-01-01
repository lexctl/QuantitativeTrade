use std::sync::Weak;

use axum::extract::ws::{Message, WebSocketUpgrade};
use quant_core::{series::Series, strategy::Evaluator};

use super::*;
use crate::store::alerts::{Alert, Monitor, PriceWatch, Trigger};
use crate::store::auction;

#[derive(Serialize)]
pub(super) struct Inbox {
    monitors: Vec<Monitor>,
    alerts: Vec<Alert>,
    events: Vec<quant_core::watch::Event>,
    price_watches: Vec<PriceWatch>,
}

#[derive(Deserialize)]
pub(super) struct Setting {
    strategy_id: i64,
    version: i64,
    minutes: u8,
}

pub(super) async fn list(State(services): Shared) -> Reply<Inbox> {
    Ok(Json(Inbox {
        monitors: services.store.monitors()?,
        alerts: services.store.unread_alerts()?,
        events: services.store.unread_events(beijing(unix_now()).date())?,
        price_watches: services.store.price_watches()?,
    }))
}

pub(super) async fn subscribe(State(services): Shared, upgrade: WebSocketUpgrade) -> Response {
    upgrade.max_message_size(1024).on_upgrade(move |mut socket| async move {
        let mut changes = services.changes.subscribe();
        loop {
            let Ok(Json(inbox)) = list(State(services.clone())).await else { break };
            let Ok(text) = serde_json::to_string(&inbox) else { break };
            let send = socket.send(Message::Text(text.into()));
            if !matches!(tokio::time::timeout(Duration::from_secs(5), send).await, Ok(Ok(()))) {
                break;
            }
            tokio::select! {
                _ = changes.changed() => {},
                _ = tokio::time::sleep(Duration::from_secs(15)) => {},
                frame = socket.recv() => {
                    if !matches!(frame, Some(Ok(Message::Pong(_) | Message::Ping(_)))) { break; }
                }
            }
        }
    })
}

#[derive(Deserialize)]
pub(super) struct PriceSetting {
    strategy_id: i64,
    version: i64,
    above: bool,
    target: Option<f64>,
}

pub(super) async fn price(
    State(services): Shared,
    Json(setting): Json<PriceSetting>,
) -> Reply<Inbox> {
    if setting
        .target
        .is_some_and(|value| !value.is_finite() || value <= 0.0)
    {
        return Err(ApiError::bad("请输入有效的正数价格"));
    }
    if !services.store.set_price_watch(
        setting.strategy_id,
        setting.version,
        setting.above,
        setting.target,
        &beijing(unix_now()).to_string(),
    )? {
        return Err(ApiError::bad("请重新打开策略的最新版本"));
    }
    services.changes.send_replace(());
    list(State(services)).await
}

pub(super) async fn configure(
    State(services): Shared,
    Json(setting): Json<Setting>,
) -> Reply<Inbox> {
    let minutes = (setting.minutes != 0).then_some(setting.minutes);
    if let Some(period) = minutes {
        check_minutes(period)?;
    }
    let start = beijing(unix_now()).to_string();
    if !services
        .store
        .set_monitor(setting.strategy_id, setting.version, minutes, &start)?
    {
        return Err(ApiError::bad("请重新打开策略的最新版本"));
    }
    services.changes.send_replace(());
    list(State(services)).await
}

pub(super) async fn ack(State(services): Shared, Path(id): Path<i64>) -> Reply<Inbox> {
    services.store.acknowledge(id)?;
    services.changes.send_replace(());
    list(State(services)).await
}

pub(super) async fn read_event(State(services): Shared, Path(id): Path<i64>) -> Reply<Inbox> {
    services.store.read_event(id)?;
    services.changes.send_replace(());
    list(State(services)).await
}

pub(super) fn start(weak: Weak<Services>) {
    let auctions = weak.clone();
    tokio::spawn(async move {
        loop {
            let Some(services) = auctions.upgrade() else { break };
            let now = beijing(unix_now());
            if (auction::sampling(now) || auction::window(now) && now.time() < auction::cutoff())
                && let Err(error) = scan_auction(&services, now).await
            {
                eprintln!("auction: {error}");
            }
            drop(services);
            let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
            let step = if auction::sampling(now) && now.minute() == 24 && now.second() >= 45 { 1 } else { 3 };
            let delay = Duration::from_secs(step - elapsed.as_secs() % step)
                - Duration::from_nanos(elapsed.subsec_nanos().into());
            tokio::time::sleep(delay).await;
        }
    });
    let prices = weak.clone();
    tokio::spawn(async move {
        let mut clock = tokio::time::interval(Duration::from_secs(3));
        let mut tracker = pulse::Tracker::default();
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            clock.tick().await;
            let Some(services) = prices.upgrade() else {
                break;
            };
            let now = beijing(unix_now());
            if trading(now)
                && let Err(error) = scan_prices(&services, &mut tracker).await
            {
                eprintln!("price alerts: {error}");
            }
        }
    });
    tokio::spawn(async move {
        let mut first = true;
        while let Some(services) = weak.upgrade() {
            if let Err(error) = scan(&services, unix_now(), first).await {
                eprintln!("minute alerts: {error}");
            }
            first = false;
            drop(services);
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let second = now.as_secs() % 60;
            let interval = if second < 11 { 2 } else { 5 };
            let next = if second == 0 {
                1
            } else {
                1 + ((second - 1) / interval + 1) * interval
            };
            let delay = Duration::from_secs(next - second)
                - Duration::from_nanos(now.subsec_nanos() as u64);
            tokio::time::sleep(delay).await;
        }
    });
}

pub(super) fn trading(now: NaiveDateTime) -> bool {
    now.weekday().number_from_monday() <= 5
        && matches!(now.hour()*60+now.minute(),570..=690 | 780..=900)
}

async fn scan_auction(services: &Services, now: NaiveDateTime) -> rusqlite::Result<()> {
    let mut symbols = services.store.watchlist()?;
    symbols.retain(|symbol| !auction::index(symbol));
    collect_auction(services, now, &symbols).await
}

pub(super) async fn collect_auction(services: &Services, now: NaiveDateTime, symbols: &[String]) -> rusqlite::Result<()> {
    let timeout = Duration::from_secs(4);
    for batch in symbols.chunks(MAX_SYMBOLS) {
        if auction::sampling(now) {
            let end = now.date().and_hms_opt(9,25,0).unwrap().and_utc().timestamp() - 8 * 3600;
            let until_match = (UNIX_EPOCH + Duration::from_secs(end as u64))
                .duration_since(SystemTime::now()).unwrap_or_default();
            let timeout = timeout.min(until_match.saturating_sub(Duration::from_millis(50)));
            let request = services.market.indications(batch, now.date());
            if let Ok(Ok(entries)) = tokio::time::timeout(timeout, request).await {
                let received = beijing(unix_now());
                if auction::sampling(received) {
                    services.store.record_indications(received, &entries)?;
                }
            }
        } else {
            let quotes = tokio::time::timeout(timeout, services.market.scan_quotes(batch))
                .await.ok().and_then(Result::ok).unwrap_or_default();
            services.store.record_auction(beijing(unix_now()), &quotes)?;
        }
    }
    if symbols.is_empty() && auction::window(now) {
        services.store.record_auction(now, &[])?;
    }
    Ok(())
}

async fn scan_prices(services: &Services, tracker: &mut pulse::Tracker) -> rusqlite::Result<()> {
    let watches = services.store.price_watches()?;
    let mut symbols: Vec<_> = watches.iter().map(|watch| watch.symbol.clone()).collect();
    let watchlist = services.store.watchlist()?;
    symbols.extend(watchlist.iter().cloned());
    if services.ticks.is_some() {
        symbols.extend(
            services
                .store
                .monitors()?
                .into_iter()
                .map(|monitor| monitor.spec.symbol),
        );
    }
    symbols.sort();
    symbols.dedup();
    let active = trading(beijing(unix_now()));
    if let Some(ticks) = &services.ticks {
        ticks.targets(symbols.len());
    }
    if !active {
        return Ok(());
    }
    let mut samples = Vec::new();
    for batch in symbols.chunks(MAX_SYMBOLS) {
        let quotes = tokio::time::timeout(Duration::from_secs(5), services.market.quotes(batch))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let now = beijing(unix_now());
        for watch in watches.iter().filter(|watch| batch.contains(&watch.symbol)) {
            let quote = quotes.iter().find(|quote| quote.symbol == watch.symbol);
            if apply_quote(&services.store, watch, quote, now)? {
                services.changes.send_replace(());
            }
        }
        samples.extend(
            quotes
                .into_iter()
                .filter(|quote| batch.contains(&quote.symbol))
                .map(|quote| (quote, now)),
        );
    }
    tracker.scan(services, &watchlist, &samples)?;
    if let Some(ticks) = &services.ticks {
        let recorder = ticks.clone();
        blocking(move || recorder.record(&samples)).await;
    }
    Ok(())
}

fn apply_quote(
    store: &Store,
    watch: &PriceWatch,
    quote: Option<&Quote>,
    now: NaiveDateTime,
) -> rusqlite::Result<bool> {
    let sample = quote
        .and_then(|quote| Some((quote.date.and_time(quote.time?), quote.price)))
        .filter(|(at, price)| {
            trading(*at)
                && *price > 0.0
                && at.to_string() > watch.since
                && (0..=15).contains(&(now - *at).num_seconds())
        });
    let Some((at, price)) = sample else {
        return Ok(store.price_error(watch.id, Some("等待最新报价"))? > 0);
    };
    if (watch.above && price >= watch.target) || (!watch.above && price <= watch.target) {
        return store.trigger_price(watch, &at.to_string(), price);
    }
    Ok(store.price_error(watch.id, None)? > 0)
}

async fn scan(services: &Services, now: i64, first: bool) -> rusqlite::Result<()> {
    for monitor in services.store.monitors()? {
        let due = expected_end(beijing(now), monitor.minutes);
        if !first
            && let Some(last) = &monitor.last_bar
            && due.is_none_or(|end| last >= &end.to_string())
        {
            continue;
        }
        match check(services, &monitor, now).await {
            Ok((last, signals)) => {
                let delay = due
                    .filter(|end| end.to_string() == last && last > monitor.cursor)
                    .map(|end| (beijing(unix_now()) - end).num_seconds().max(0));
                services
                    .store
                    .record_signals(&monitor, &last, &signals, delay)?;
            }
            Err(ApiError(_, error)) => {
                if monitor.error.as_ref() == Some(&error) {
                    continue;
                }
                services.store.monitor_error(monitor.id, &error)?;
            }
        }
        services.changes.send_replace(());
    }
    Ok(())
}

async fn check(
    services: &Services,
    monitor: &Monitor,
    now: i64,
) -> Result<(String, Vec<Trigger>), ApiError> {
    let symbol = &monitor.spec.symbol;
    let (rows, stale) = services.minutes(symbol, monitor.minutes, now).await?;
    if stale {
        if let Some(end) = expected_end(beijing(now), monitor.minutes) {
            let last = rows
                .last()
                .map(|row| row.bar.date.and_time(row.time).to_string())
                .unwrap_or_default();
            return Err(ApiError::bad(format!(
                "等待 {} 行情 · 当前截至 {last}",
                end.format("%H:%M")
            )));
        }
        return Err(ApiError::bad("分钟行情更新失败，等待重试"));
    }
    let (history, stale) = services.history(symbol).await?;
    if stale {
        return Err(ApiError::bad("复权因子更新失败，等待重试"));
    }
    let (bars, ends): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .map(|row| {
            let end = row.bar.date.and_time(row.time).to_string();
            (row.bar, end)
        })
        .unzip();
    let last = ends
        .last()
        .ok_or_else(|| ApiError::bad("等待分钟线"))?
        .clone();
    let adjustments = adjustments(&bars, &history.factors).map_err(ApiError::bad)?;
    let series = Series::new(&bars, &adjustments);
    let spec = &monitor.spec;
    let evaluator = Evaluator::new(spec, &series).map_err(ApiError::bad)?;
    let mut signals = Vec::new();
    for (index, end) in ends.iter().enumerate().skip(1) {
        if end <= &monitor.cursor {
            continue;
        }
        for (side, condition) in [("buy", &spec.entry), ("sell", &spec.exit)] {
            if evaluator.eval(condition, index) == Some(true)
                && evaluator.eval(condition, index - 1) == Some(false)
            {
                signals.push(Trigger {
                    end_time: end.clone(),
                    side,
                    price: series.raw_close[index],
                });
            }
        }
    }
    Ok((last, signals))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::market::Urls;
    use quant_core::strategy::{Condition, Field, Operand, Operator};

    #[test]
    fn prices_require_a_fresh_quote_and_only_fire_once() {
        let store = Store::in_memory().unwrap();
        let spec = template::dual_ma("sh510300");
        store.save_strategy(None, &spec, 0).unwrap();
        let since = "2026-12-28 09:45:00";
        let now =
            NaiveDateTime::parse_from_str("2026-12-28 09:46:01", "%Y-%m-%d %H:%M:%S").unwrap();
        let mut quote = Quote {
            bids: [None; 5],
            asks: [None; 5],
            symbol: spec.symbol.clone(),
            name: "ETF".into(),
            date: now.date(),
            time: Some(now.time()),
            price: 4.0,
            prev_close: 3.9,
            change_pct: 0.0,
            open: 4.0,
            high: 4.0,
            low: 4.0,
            volume: 10,
            amount: 40.0,
            turnover: None,
            pe: None,
            pb: None,
            market_cap: None,
            limit_up: None,
            limit_down: None,
            volume_ratio: None,
        };
        store.set_price_watch(1, 1, true, Some(4.0), since).unwrap();
        let watch = store.price_watches().unwrap().remove(0);
        apply_quote(
            &store,
            &watch,
            Some(&quote),
            now + chrono::Duration::seconds(16),
        )
        .unwrap();
        assert!(store.unread_alerts().unwrap().is_empty());
        assert!(apply_quote(&store, &watch, Some(&quote), now).unwrap());
        assert!(!apply_quote(&store, &watch, Some(&quote), now).unwrap());
        assert!(store.price_watches().unwrap().is_empty());
        store
            .set_price_watch(1, 1, false, Some(3.8), since)
            .unwrap();
        let watch = store.price_watches().unwrap().remove(0);
        assert!(!apply_quote(&store, &watch, Some(&quote), now).unwrap());
        quote.price = 3.7;
        assert!(apply_quote(&store, &watch, Some(&quote), now).unwrap());
        assert_eq!(store.unread_alerts().unwrap().len(), 2);
        store.set_price_watch(1, 1, true, Some(3.7), since).unwrap();
        store.delete_strategy(1).unwrap();
        assert!(store.price_watches().unwrap().is_empty());
    }

    #[test]
    fn exchange_sessions_only_expect_completed_intervals() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let at = |hour, minute| date.and_hms_opt(hour, minute, 0).unwrap();
        assert_eq!(expected_end(at(9, 30), 1), None);
        assert_eq!(expected_end(at(9, 31), 1), Some(at(9, 31)));
        assert_eq!(expected_end(at(9, 34), 5), None);
        assert_eq!(expected_end(at(9, 39), 5), Some(at(9, 35)));
        assert_eq!(expected_end(at(11, 32), 15), Some(at(11, 30)));
        assert_eq!(expected_end(at(12, 30), 1), None);
        assert_eq!(expected_end(at(13, 29), 30), None);
        assert_eq!(expected_end(at(13, 30), 30), Some(at(13, 30)));
        assert_eq!(expected_end(at(14, 59), 60), Some(at(14, 0)));
        assert_eq!(expected_end(at(15, 1), 1), Some(at(15, 0)));
        assert_eq!(expected_end(at(15, 16), 1), None);
        assert_eq!(expected_end(at(10, 0) - chrono::Duration::days(1), 1), None);
    }

    #[tokio::test]
    async fn only_new_edges_are_delivered_even_after_ack_or_reconfiguration() {
        let store = Store::in_memory().unwrap();
        let services = Services::new(store.clone(), Market::new(Urls::default()).unwrap(), None);
        let mut spec = template::dual_ma("sh510300");
        let rule = |op| Condition::Compare {
            left: Operand::Field {
                field: Field::Close,
                offset: 0,
                times: 1.0,
            },
            op,
            right: Operand::Number { value: 4.0 },
        };
        spec.entry = rule(Operator::Gt);
        spec.exit = rule(Operator::Lt);
        store.save_strategy(None, &spec, 0).unwrap();
        let rows: Vec<_> = [5000, 3000, 5000, 5000, 3000]
            .into_iter()
            .enumerate()
            .map(|(index, price)| MinuteBar {
                time: NaiveTime::from_hms_opt(9, 31 + index as u32, 0).unwrap(),
                bar: Bar {
                    date: "2024-06-03".parse().unwrap(),
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    volume: 100,
                },
            })
            .collect();
        let now = rows[4]
            .bar
            .date
            .and_time(rows[4].time)
            .and_utc()
            .timestamp()
            - 8 * 3600
            + 3;
        store
            .save_minutes(&spec.symbol, 1, &rows[..4], now)
            .unwrap();
        store
            .save_history(
                &spec.symbol,
                &History {
                    bars: vec![rows[0].bar.clone()],
                    factors: vec![],
                    fetched_at: unix_now(),
                },
            )
            .unwrap();
        assert!(
            store
                .set_monitor(1, 1, Some(1), "2024-06-03 09:32:00")
                .unwrap()
        );
        scan(&services, now, false).await.unwrap();
        let waiting = store.monitors().unwrap().remove(0);
        assert!(waiting.error.unwrap().contains("等待 09:35"));
        assert_eq!(waiting.cursor, "2024-06-03 09:32:00");
        assert!(store.unread_alerts().unwrap().is_empty());
        store
            .save_minutes(&spec.symbol, 1, &rows, now + 15)
            .unwrap();
        scan(&services, now + 15, false).await.unwrap();
        assert!(store.monitors().unwrap()[0].error.is_none());
        let alerts = serde_json::to_value(store.unread_alerts().unwrap()).unwrap();
        assert_eq!(alerts.as_array().unwrap().len(), 2);
        assert_eq!(alerts[0]["side"], "buy");
        assert_eq!(alerts[0]["end_time"], "2024-06-03 09:33:00");
        assert_eq!(alerts[1]["side"], "sell");
        store.acknowledge(1).unwrap();
        let day = rows[0].bar.date;
        store
            .publish_screen(
                day,
                &[ScreenRow {
                    symbol: spec.symbol.clone(),
                    name: "ETF".into(),
                    price: 4.0,
                    change: 1.0,
                    amount: 2e8,
                    turnover: None,
                    pe: None,
                    pb: None,
                    market_cap: None,
                    technicals: Default::default(),
                    days: 10,
                }],
            )
            .unwrap();
        let review = store.review_snapshot().unwrap().unwrap();
        assert_eq!((review.buys, review.sells), (1, 1));
        assert!((review.signals[1].to_close_pct.unwrap() + 20.0).abs() < 1e-6);
        scan(&services, now + 30, true).await.unwrap();
        assert_eq!(store.unread_alerts().unwrap().len(), 1);
        let old = store.monitors().unwrap().remove(0);
        store
            .set_monitor(1, 1, Some(5), "2024-06-03 09:36:00")
            .unwrap();
        assert_ne!(store.monitors().unwrap()[0].id, old.id);
        store
            .record_signals(
                &old,
                "2024-06-03 09:37:00",
                &[Trigger {
                    end_time: "2024-06-03 09:37:00".into(),
                    side: "buy",
                    price: 5.0,
                }],
                None,
            )
            .unwrap();
        assert_eq!(store.unread_alerts().unwrap().len(), 1);
        store.save_strategy(Some(1), &spec, 1).unwrap();
        assert!(store.monitors().unwrap().is_empty());
    }
}
