use super::*;
use quant_core::watch::Pulse;
use std::collections::{HashMap, VecDeque};

#[derive(Deserialize)]
pub(super) struct Filter {
    date: Option<NaiveDate>,
}

pub(super) async fn report(State(services): Shared, Query(filter): Query<Filter>) -> Reply<Pulse> {
    let today = beijing(unix_now()).date();
    let date = filter.date.unwrap_or(today);
    let mut result = services.store.pulse(date)?;
    if filter.date.is_none()
        && result.events.is_empty()
        && result.index.is_none()
        && result.breadth.is_empty()
        && let Some(baseline) = services.store.latest_screen()?.map(|(day, _)| day).max(services.store.latest_pulse_date()?)
        && baseline < date
    {
        result = services.store.pulse(baseline)?;
    }
    Ok(Json(result))
}

pub(super) async fn collect(
    services: &Services,
) -> rusqlite::Result<Option<quant_core::screener::LimitUpIndex>> {
    let index = services
        .market
        .limit_up_index(services.store.sentiment_rules()?)
        .await;
    if let Some(value) = &index
        && services.store.save_index(value, beijing(unix_now()))?
    {
        services.changes.send_replace(());
    }
    Ok(index)
}

pub(super) fn start(weak: std::sync::Weak<Services>) {
    tokio::spawn(async move {
        let mut first = true;
        while let Some(services) = weak.upgrade() {
            let now = beijing(unix_now());
            if (first || alerts::trading(now) || (now.hour() == 15 && now.minute() <= 3))
                && let Err(error) = collect(&services).await
            {
                eprintln!("market index: {error}");
            }
            first = false;
            drop(services);
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

#[derive(Default)]
pub(super) struct Tracker(HashMap<String, VecDeque<(NaiveDateTime, f64)>>);

#[cfg(test)]
#[test]
fn momentum_starts_over_after_a_gap() {
    let mut tracker = Tracker::default();
    let start = NaiveDate::from_ymd_opt(2026, 12, 29)
        .unwrap()
        .and_hms_opt(11, 27, 0)
        .unwrap();
    let symbol = "sh600000";
    for step in 0..60 {
        assert!(
            tracker
                .change(symbol, start + chrono::Duration::seconds(step * 3), 10.0)
                .is_none()
        );
    }
    assert!(
        tracker
            .change(symbol, start + chrono::Duration::minutes(3), 10.4)
            .unwrap()
            > 3.0
    );
    assert!(
        tracker
            .change(symbol, start + chrono::Duration::minutes(93), 11.0)
            .is_none()
    );
}
impl Tracker {
    fn change(&mut self, symbol: &str, at: NaiveDateTime, price: f64) -> Option<f64> {
        let window = self.0.entry(symbol.to_owned()).or_default();
        if let Some(&(last, _)) = window.back() {
            if at <= last {
                return None;
            }
            if (at - last).num_seconds() > 15 {
                window.clear();
            }
        }
        window.push_back((at, price));
        while window
            .get(1)
            .is_some_and(|(time, _)| (at - *time).num_seconds() >= 180)
        {
            window.pop_front();
        }
        let &(start, base) = window.front()?;
        if (at - start).num_seconds() < 180 {
            return None;
        }
        Some((price / base - 1.0) * 100.0)
    }
    pub(super) fn scan(
        &mut self,
        services: &Services,
        watch: &[String],
        samples: &[(Quote, NaiveDateTime)],
    ) -> rusqlite::Result<()> {
        self.0.retain(|symbol, _| watch.contains(symbol));
        let date = beijing(unix_now()).date();
        let mut session = services.store.reversal_session(date)?;
        let mut updated = false;
        for (quote, now) in samples {
            let Some(time) = quote.time else { continue };
            let at = quote.date.and_time(time);
            if !watch.contains(&quote.symbol)
                || quote.date != date
                || !alerts::trading(at)
                || quote.volume <= 0
                || quote.price <= 0.0
                || !(0..=15).contains(&(*now - at).num_seconds())
            {
                continue;
            }
            if let Some(row) = session.as_mut().and_then(|session| {
                session
                    .rows
                    .iter_mut()
                    .find(|row| row.candidate.symbol == quote.symbol)
            }) && row.latest.as_ref().is_none_or(|last| last.time < time)
            {
                row.latest = Some(quant_core::screener::auction_reversal::Observation {
                    time,
                    price: quote.price,
                });
                updated = true;
            }
            if let Some(limit) = quote.limit_up
                && !quant_core::symbol::is_etf(&quote.symbol)
                && quote.high < limit
                && quote.price < limit
                && quote.price >= limit * 0.98
                && services.store.watch_event(
                    at, &quote.symbol, &quote.name, "near_limit", quote.price,
                    &format!("临近涨停 · 距涨停价 {limit:.2} 还差 {:.2}%", (limit - quote.price) / limit * 100.0),
                )?
            {
                services.changes.send_replace(());
            }
            if let Some(change) = self.change(&quote.symbol, at, quote.price)
                && change.abs() >= 3.0
            {
                let kind = if change > 0.0 {
                    "快速拉升"
                } else {
                    "快速下跌"
                };
                if services.store.watch_event(
                    at,
                    &quote.symbol,
                    &quote.name,
                    kind,
                    quote.price,
                    &format!("{kind} · 3分钟 {change:+.2}%"),
                )? {
                    services.changes.send_replace(());
                }
            }
        }
        if updated && let Some(session) = session {
            services.store.save_reversal_session(&session)?;
        }
        Ok(())
    }
}
