use super::{Market, Quote, parse_quotes};
use chrono::{NaiveDate, NaiveTime};
use quant_core::scan::LimitState;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const REUSE: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Slot {
    gate: Arc<tokio::sync::Mutex<()>>,
    value: Option<(Instant, Arc<Quote>)>,
}
#[derive(Default)]
pub(super) struct Book(Mutex<HashMap<String, Slot>>);

impl Quote {
    pub(crate) fn limit_state(&self) -> LimitState {
        if self.volume > 0
            && self.price > 0.0
            && self.limit_down == Some(self.price)
            && self.price < self.prev_close
            && self.bids[0].is_none()
            && self.asks[0].is_some_and(|(price, size)| price == self.price && size > 0)
        {
            return LimitState::Down;
        }
        let Some(limit) = self.limit_up.filter(|limit| *limit > self.prev_close) else {
            return LimitState::Unknown;
        };
        if self.volume <= 0 || self.price <= 0.0 || self.prev_close <= 0.0 || self.price > limit {
            return LimitState::Unknown;
        }
        if self.price == limit {
            if self.asks[0].is_some() {
                return LimitState::Broken;
            }
            if self.bids[0].is_some_and(|(price, size)| price == limit && size > 0) {
                return LimitState::Sealed;
            }
            return LimitState::Unknown;
        }
        if self.high >= limit {
            LimitState::Broken
        } else {
            LimitState::Trading
        }
    }
}

impl Market {
    pub(crate) fn latest(
        &self,
        symbol: &str,
        date: NaiveDate,
        minimum: Option<NaiveTime>,
    ) -> Option<Arc<Quote>> {
        let slots = self.book.0.lock().unwrap();
        let (received, quote) = slots.get(symbol)?.value.as_ref()?;
        let time = quote.time?;
        if quote.date != date
            || minimum.is_some_and(|cutoff| time < cutoff)
            || quote.price <= 0.0
            || quote.volume <= 0
        {
            return None;
        }
        if received.elapsed() > Duration::from_secs(60)
            && time < NaiveTime::from_hms_opt(15, 0, 0).unwrap()
        {
            return None;
        }
        Some(quote.clone())
    }

    pub(super) async fn shared_quotes(
        &self,
        symbols: &[String],
        partial: bool,
    ) -> Result<Vec<Quote>, String> {
        let mut keys = symbols.to_vec();
        keys.sort_unstable();
        keys.dedup();
        let gates = {
            let mut slots = self.book.0.lock().unwrap();
            if slots.len() > 12000 {
                slots.retain(|_, slot| {
                    Arc::strong_count(&slot.gate) > 1
                        || slot
                            .value
                            .as_ref()
                            .is_some_and(|(time, _)| time.elapsed() < Duration::from_secs(300))
                });
            }
            keys.iter()
                .map(|key| slots.entry(key.clone()).or_default().gate.clone())
                .collect::<Vec<_>>()
        };
        let mut guards = Vec::with_capacity(keys.len());
        for gate in gates {
            guards.push(gate.lock_owned().await);
        }
        let mut result = HashMap::new();
        let mut missing = Vec::new();
        {
            let slots = self.book.0.lock().unwrap();
            for key in keys {
                if let Some((received, quote)) = &slots[&key].value
                    && received.elapsed() < REUSE
                {
                    result.insert(key, quote.clone());
                } else {
                    missing.push(key);
                }
            }
        }
        if !missing.is_empty() {
            let (indices, stocks): (Vec<_>, Vec<_>) = missing.iter().cloned()
                .partition(|symbol| quant_core::watch::is_ths_index(symbol));
            let (stock_result, mut quotes) = tokio::join!(
                self.stock_quotes(&stocks, partial),
                self.index_quotes(indices),
            );
            match stock_result {
                Ok(rows) => quotes.extend(rows),
                Err(error) if quotes.is_empty() => return Err(error),
                Err(_) => {}
            }
            let mut slots = self.book.0.lock().unwrap();
            for quote in quotes {
                if missing.binary_search(&quote.symbol).is_err() {
                    continue;
                }
                let slot = slots.get_mut(&quote.symbol).unwrap();
                let quote = Arc::new(quote);
                if let Some((_, prior)) = &slot.value
                    && (quote.date, quote.time) < (prior.date, prior.time)
                {
                    if let Some((received, prior)) = &slot.value
                        && received.elapsed() < Duration::from_secs(30)
                    {
                        result.insert(prior.symbol.clone(), prior.clone());
                    }
                    continue;
                }
                if quote.time.is_some() {
                    slot.value = Some((Instant::now(), quote.clone()));
                }
                result.insert(quote.symbol.clone(), quote);
            }
        }
        Ok(symbols
            .iter()
            .filter_map(|key| result.get(key).map(|quote| quote.as_ref().clone()))
            .collect())
    }

    async fn stock_quotes(&self, symbols: &[String], partial: bool) -> Result<Vec<Quote>, String> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }
        let url = format!("{}/q={}", self.urls.quotes, symbols.join(","));
        let bytes = self.get_bytes(&url, &[]).await?;
        let text = encoding_rs::GBK.decode(&bytes).0;
        if partial {
            Ok(text.lines().filter_map(|line| parse_quotes(line).ok()?.pop()).collect())
        } else {
            parse_quotes(&text)
        }
    }

    async fn index_quotes(&self, indices: Vec<String>) -> Vec<Quote> {
        let mut jobs = tokio::task::JoinSet::new();
        let mut quotes = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        let mut remaining = indices.into_iter();
        loop {
            while jobs.len() < 8 {
                let Some(code) = remaining.next() else { break };
                let market = self.clone();
                jobs.spawn(async move { market.index_quote(&code).await });
            }
            let Ok(Some(result)) = tokio::time::timeout_at(deadline, jobs.join_next()).await else {
                break;
            };
            if let Ok(Some(quote)) = result {
                quotes.push(quote);
            }
        }
        quotes
    }
}
