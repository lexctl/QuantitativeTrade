use super::{
    Duration, Json, MAX_SYMBOLS, Reply, Services, Shared, State, beijing, blocking, unix_now,
};
use crate::{market::Quote, sync::Source};
use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};
use quant_core::screener::auction_reversal::{Observation, Report, Session};
use std::sync::Weak;

pub(super) async fn report(State(services): Shared) -> Reply<Report> {
    let date = beijing(unix_now()).date();
    let mut report = blocking(move || -> rusqlite::Result<Report> {
        Ok(Report {
            pool: services.store.reversal_pool()?,
            today: services.store.reversal_session(date)?,
        })
    })
    .await?;
    if let Some(today) = &mut report.today {
        today.rows.sort_by(|left, right| {
            right
                .strong()
                .cmp(&left.strong())
                .then_with(|| {
                    right
                        .strength()
                        .partial_cmp(&left.strength())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| {
                    right
                        .lift()
                        .partial_cmp(&left.lift())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        if report
            .pool
            .as_ref()
            .is_some_and(|pool| pool.baseline == today.baseline)
        {
            report.pool = None;
        }
    }
    Ok(Json(report))
}

pub(super) fn start(weak: Weak<Services>) {
    tokio::spawn(async move {
        loop {
            let Some(services) = weak.upgrade() else {
                break;
            };
            let now = beijing(unix_now());
            let mut pause = 30;
            if now.weekday().number_from_monday() <= 5
                && now.hour() == 9
                && (19..30).contains(&now.minute())
            {
                pause = 3;
                if let Err(error) = poll(&services, now.date()).await {
                    eprintln!("auction reversal: {error}");
                    pause = 10;
                }
            }
            drop(services);
            tokio::time::sleep(Duration::from_secs(pause)).await;
        }
    });
}

async fn poll(services: &Services, date: NaiveDate) -> Result<(), String> {
    let db_error = |error: rusqlite::Error| error.to_string();
    let mut session = match services.store.reversal_session(date).map_err(db_error)? {
        Some(session) => session,
        None => {
            let store = services.store.clone();
            let Some(pool) = blocking(move || store.reversal_pool())
                .await
                .map_err(db_error)?
            else {
                return Ok(());
            };
            let days = services.market.days(unix_now()).await?;
            if pool.baseline >= date || days.last() != Some(&pool.baseline) {
                return Err("请先同步上一交易日收盘行情".into());
            }
            let session = Session::new(date, pool);
            services
                .store
                .save_reversal_session(&session)
                .map_err(db_error)?;
            session
        }
    };
    let now = beijing(unix_now());
    if now.date() != date || now.hour() != 9 || !(20..30).contains(&now.minute()) {
        return Ok(());
    }
    let watch = services.store.watchlist().map_err(db_error)?;
    let symbols: Vec<_> = session
        .rows
        .iter()
        .filter(|row| row.opening.is_none() && watch.contains(&row.candidate.symbol))
        .map(|row| row.candidate.symbol.clone())
        .collect();
    for batch in symbols.chunks(MAX_SYMBOLS) {
        if now.minute() < 25 {
            let entries = tokio::time::timeout(
                Duration::from_secs(4),
                services.market.indications(batch, date),
            )
            .await
            .map_err(|_| "竞价报价超时")??;
            for entry in entries {
                record_indication(&mut session, &entry.symbol, entry.time, entry.price);
            }
        } else {
            let quotes =
                tokio::time::timeout(Duration::from_secs(4), services.market.quotes(batch))
                    .await
                    .map_err(|_| "开盘报价超时")??;
            for quote in quotes {
                record_open(&mut session, &quote);
            }
            for row in &session.rows {
                if let (Some(true), Some(opening), Some(lift), Some(strength)) =
                    (row.strong(), &row.opening, row.lift(), row.strength())
                {
                    let reason = format!("竞价弱转强 · 抬升 {lift:+.2}% · 强度 {strength:.2}%");
                    if services
                        .store
                        .watch_event(
                            date.and_time(opening.time),
                            &row.candidate.symbol,
                            &row.candidate.name,
                            "auction",
                            opening.price,
                            &reason,
                        )
                        .map_err(db_error)?
                    {
                        services.changes.send_replace(());
                    }
                }
            }
        }
        if beijing(unix_now()).hour() != 9 || beijing(unix_now()).minute() >= 30 {
            break;
        }
        services
            .store
            .save_reversal_session(&session)
            .map_err(db_error)?;
    }
    Ok(())
}

fn record_indication(session: &mut Session, symbol: &str, time: NaiveTime, price: f64) {
    if time.hour() != 9 || !(20..25).contains(&time.minute()) {
        return;
    }
    if let Some(row) = session
        .rows
        .iter_mut()
        .find(|row| row.candidate.symbol == symbol)
    {
        if time.minute() == 20 && row.first.as_ref().is_none_or(|first| time < first.time) {
            row.first = Some(Observation { time, price });
        }
        if row.indicative.as_ref().is_none_or(|last| time > last.time) {
            row.indicative = Some(Observation { time, price });
        }
    }
}

fn record_open(session: &mut Session, quote: &Quote) {
    let Some(time) = quote.time else { return };
    if quote.date != session.date
        || !crate::store::auction::window(quote.date.and_time(time))
        || quote.open <= 0.0
        || quote.amount <= 0.0
        || quote.volume <= 0
    {
        return;
    }
    if let Some(row) = session
        .rows
        .iter_mut()
        .find(|row| row.candidate.symbol == quote.symbol && row.opening.is_none())
    {
        row.opening = Some(Observation {
            time,
            price: quote.open,
        });
        row.auction_amount = Some(quote.amount);
    }
}

#[test]
fn opening_requires_the_first_minute_and_is_frozen() {
    use quant_core::screener::auction_reversal::{Candidate, Pool};
    let date = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
    let symbol = "sh600000";
    let candidate = Candidate {
        symbol: symbol.into(),
        name: "样本".into(),
        cap: 4e10,
        amount: 1e8,
        last_limit: date - chrono::Duration::days(2),
        broken_limit: 11.0,
        close: 10.0,
    };
    let mut session = Session::new(
        date,
        Pool {
            baseline: date.pred_opt().unwrap(),
            rows: vec![candidate],
        },
    );
    let time = |minute| NaiveTime::from_hms_opt(9, minute, 0).unwrap();
    record_indication(&mut session, symbol, time(19), 9.5);
    record_indication(&mut session, symbol, time(21), 10.2);
    assert!(session.rows[0].first.is_none());
    record_indication(&mut session, symbol, time(20), 10.0);
    assert!(session.rows[0].strong().is_none());
    let mut quote = Quote {
        symbol: symbol.into(),
        name: "样本".into(),
        date,
        time: Some(time(25)),
        amount: 1e6,
        open: 10.05,
        price: 10.05,
        prev_close: 10.0,
        volume: 1000,
        high: 10.05,
        low: 10.05,
        change_pct: 0.5,
        turnover: None,
        pe: None,
        pb: None,
        market_cap: None,
        limit_up: None,
        limit_down: None,
        volume_ratio: None,
        bids: [None; 5],
        asks: [None; 5],
    };
    record_open(&mut session, &quote);
    quote.amount = 1.0;
    record_open(&mut session, &quote);
    assert_eq!(session.rows[0].strong(), Some(true));
    let store = crate::store::Store::in_memory().unwrap();
    store.save_reversal_session(&session).unwrap();
    assert_eq!(store.reversal_session(date).unwrap(), Some(session));
}
