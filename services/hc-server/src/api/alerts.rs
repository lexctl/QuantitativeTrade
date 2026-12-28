use std::sync::Weak;

use quant_core::{series::Series, strategy::Evaluator};

use super::*;
use crate::store::alerts::{Alert, Monitor, Trigger};

#[derive(Serialize)]
pub(super) struct Inbox {
    monitors: Vec<Monitor>,
    alerts: Vec<Alert>,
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
    }))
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
    list(State(services)).await
}

pub(super) async fn ack(State(services): Shared, Path(id): Path<i64>) -> Reply<Inbox> {
    services.store.acknowledge(id)?;
    list(State(services)).await
}

pub(super) fn start(weak: Weak<Services>) {
    tokio::spawn(async move {
        let mut first = true;
        while let Some(services) = weak.upgrade() {
            if let Err(error) = scan(&services, unix_now(), first).await {
                eprintln!("minute alerts: {error}");
            }
            first = false;
            drop(services);
            let delay = 15 - (unix_now() - 3).rem_euclid(15);
            tokio::time::sleep(Duration::from_secs(delay as u64)).await;
        }
    });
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
            Ok((last, signals)) => services.store.record_signals(&monitor, &last, &signals)?,
            Err(ApiError(_, error)) => {
                services.store.monitor_error(monitor.id, &error)?;
            }
        }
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
            )
            .unwrap();
        assert_eq!(store.unread_alerts().unwrap().len(), 1);
        store.save_strategy(Some(1), &spec, 1).unwrap();
        assert!(store.monitors().unwrap().is_empty());
    }
}
