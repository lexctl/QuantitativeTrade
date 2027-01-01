use super::Market;
use chrono::{NaiveDate, NaiveTime};
use quant_core::screener::{LimitUpIndex, Reversal, SentimentRules};
use serde::Deserialize;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub(super) type Cache = Mutex<Option<(Instant, Option<String>)>>;

impl Market {
    pub(crate) async fn limit_up_index(&self, rules: SentimentRules) -> Option<LimitUpIndex> {
        let mut cache = self.sentiment.lock().await;
        if cache
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(60))
        {
            *cache = Some((Instant::now(), self.fetch_index("883900").await));
        }
        parse(cache.as_ref()?.1.as_deref()?, rules)
    }

    async fn fetch_index(&self, code: &str) -> Option<String> {
        let url = self.urls.sentiment.replace("48_883900", &format!("48_{code}"));
        let body = self
            .client
            .get(url)
            .header("Referer", format!("https://stockpage.10jqka.com.cn/{code}/"))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .text()
            .await
            .ok()?;
        Some(body)
    }

    pub(super) async fn index_quote(&self, code: &str) -> Option<super::Quote> {
        let body = self.fetch_index(code).await?;
        let quote = decode(&body, code)?;
        let date = NaiveDate::parse_from_str(&quote.date, "%Y%m%d").ok()?;
        let prev_close = points(&quote.pre)?;
        let mut ticks = quote.ticks();
        let (mut time, open) = ticks.next()??;
        let (mut price, mut high, mut low) = (open, open, open);
        for tick in ticks {
            let (next, value) = tick?;
            if next <= time {
                return None;
            }
            time = next;
            price = value;
            high = high.max(price);
            low = low.min(price);
        }
        Some(super::Quote {
            symbol: code.to_owned(),
            name: quote.name.clone(),
            date,
            time: Some(time),
            price,
            prev_close,
            change_pct: ((price / prev_close - 1.0) * 10000.0).round() / 100.0,
            open,
            high,
            low,
            bids: [None; 5],
            asks: [None; 5],
            volume: 0,
            amount: 0.0,
            turnover: None,
            pe: None,
            pb: None,
            market_cap: None,
            limit_up: None,
            limit_down: None,
            volume_ratio: None,
        })
    }
}

#[derive(Deserialize)]
struct Quote {
    name: String,
    date: String,
    pre: String,
    data: String,
}

fn points(text: &str) -> Option<f64> {
    text.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn decode(body: &str, code: &str) -> Option<Quote> {
    let json = body
        .trim()
        .trim_end_matches(';')
        .strip_prefix(&format!("quotebridge_v6_time_48_{code}_last("))?
        .strip_suffix(')')?;
    let mut quotes: std::collections::HashMap<String, Quote> = serde_json::from_str(json).ok()?;
    quotes.remove(&format!("48_{code}")).filter(|quote| !quote.name.trim().is_empty())
}

impl Quote {
    fn ticks(&self) -> impl Iterator<Item = Option<(NaiveTime, f64)>> + '_ {
        self.data.split_terminator(';').map(|tick| {
            let mut fields = tick.split(',');
            let time = NaiveTime::parse_from_str(fields.next()?, "%H%M").ok()?;
            Some((time, points(fields.next()?)?))
        })
    }
}

fn parse(body: &str, rules: SentimentRules) -> Option<LimitUpIndex> {
    let quote = decode(body, "883900")?;
    if quote.name != "昨日涨停表现" {
        return None;
    }
    let date = NaiveDate::parse_from_str(&quote.date, "%Y%m%d").ok()?;
    let previous = points(&quote.pre)?;
    let mut ticks = quote.ticks();
    let (open, start) = ticks.next()??;
    if open != NaiveTime::from_hms_opt(9, 30, 0)? {
        return None;
    }
    let morning_end = NaiveTime::from_hms_opt(11, 30, 0)?;
    let afternoon = NaiveTime::from_hms_opt(13, 0, 0)?;
    let close = NaiveTime::from_hms_opt(15, 0, 0)?;
    let mut series = vec![(open, start, start)];
    for tick in ticks {
        let (next, value) = tick?;
        let &(last, _, high) = series.last()?;
        if next <= last || next > close || (next > morning_end && next < afternoon) {
            return None;
        }
        series.push((next, value, high.max(value)));
    }
    let change = |value: f64, base: f64| ((value / base - 1.0) * 10000.0).round() / 100.0;
    let earlier = |time: NaiveTime| {
        let target = time - chrono::Duration::minutes(5);
        series
            .iter()
            .rev()
            .find(|(stamp, _, _)| *stamp == target)
            .copied()
    };
    let score_at = |(time, value, high)| {
        let momentum = earlier(time).map(|(_, base, _)| change(value, base));
        rules.evaluate(
            change(value, previous),
            change(value, start),
            change(value, high),
            momentum,
        )
    };
    let &(time, latest, high) = series.last()?;
    let mut sentiment = score_at((time, latest, high));
    sentiment.delta_5m =
        earlier(time).map(|sample| i16::from(sentiment.score) - i16::from(score_at(sample).score));
    let scores: Vec<_> = series
        .iter()
        .map(|&sample| {
            let reading = score_at(sample);
            (sample.0, reading.score, reading.change_5m_pct)
        })
        .collect();
    sentiment.reversals = reversals(&scores, rules);
    sentiment.last_reversal = sentiment.reversals.last().cloned();
    sentiment.curve = scores.iter().map(|&(time, score, _)| (time, score)).collect();
    Some(LimitUpIndex {
        date,
        time,
        previous,
        latest,
        change_pct: change(latest, previous),
        from_0930_pct: change(latest, start),
        from_high_pct: change(latest, high),
        sentiment: Some(sentiment),
    })
}

fn reversals(
    scores: &[(NaiveTime, u8, Option<f64>)],
    rules: SentimentRules,
) -> Vec<Reversal> {
    let [_, weak_end, strong_start, _] = rules.thresholds;
    let mut confirmed = Vec::new();
    let mut previous_direction = 0;
    for window in scores.windows(7) {
        let (confirmed_at, to_score, change) = window[6];
        if confirmed_at - window[0].0 != chrono::Duration::minutes(6) {
            previous_direction = 0;
            continue;
        }
        let direction = |index: usize| {
            let (_, before, _) = window[index - 5];
            let (_, now, momentum) = window[index];
            let delta = i16::from(now) - i16::from(before);
            if before < weak_end
                && now >= weak_end
                && delta >= 15
                && momentum.is_some_and(|pct| pct >= 0.3)
            {
                1
            } else if before >= strong_start
                && now < strong_start
                && delta <= -15
                && momentum.is_some_and(|pct| pct <= -0.3)
            {
                -1
            } else {
                0
            }
        };
        let current = direction(6);
        if current != 0 && current == direction(5) && previous_direction != current && let Some(change_5m_pct) = change {
            confirmed.push(Reversal {
                confirmed_at,
                from_score: window[1].1,
                to_score,
                change_5m_pct,
            });
            previous_direction = current;
        } else if current == 0 {
            previous_direction = 0;
        }
    }
    confirmed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(data: &str) -> quant_core::screener::Sentiment {
        let body = format!(
            r#"quotebridge_v6_time_48_883900_last({{"48_883900":{{"name":"昨日涨停表现","date":"20261229","pre":"100","data":"{data}"}}}})"#
        );
        parse(&body, SentimentRules::default())
            .unwrap()
            .sentiment
            .unwrap()
    }

    #[test]
    fn score_tracks_five_minutes_without_crossing_lunch_or_using_future_highs() {
        let flat = sample("0930,100");
        assert_eq!(
            (flat.score, flat.delta_5m, flat.change_5m_pct),
            (50, None, None)
        );
        let rising = sample("0930,100;0935,101;0940,102");
        assert_eq!(
            (rising.score, rising.delta_5m, rising.change_5m_pct),
            (90, Some(15), Some(0.99))
        );
        let falling = sample("0930,100;0935,105;0940,95");
        assert_eq!((falling.score, falling.delta_5m), (0, Some(-100)));
        let noon = sample("0930,100;1130,100;1300,101;1301,102");
        assert_eq!((noon.change_5m_pct, noon.delta_5m), (None, None));
    }

    #[tokio::test]
    #[ignore = "uses the public THS feed"]
    async fn live_index() {
        let market = Market::new(super::super::Urls::default()).unwrap();
        let index = market
            .limit_up_index(SentimentRules::default())
            .await
            .unwrap();
        println!("{index:?}");
        assert!(index.from_high_pct <= 0.0);
    }

    #[test]
    fn reversals_require_two_consecutive_crossings_and_continuous_quotes() {
        let repair =
            sample("0930,100;0931,98;0932,98;0933,98;0934,98;0935,98;0936,101;0937,101;0938,101");
        let signal = repair.last_reversal.unwrap();
        assert_eq!(signal.confirmed_at.to_string(), "09:37:00");
        assert!(signal.from_score < 45 && signal.to_score >= 45);
        let fading =
            sample("0930,100;0931,102;0932,102;0933,102;0934,102;0935,102;0936,99;0937,99");
        assert!(fading.last_reversal.unwrap().change_5m_pct < 0.0);
        for data in [
            "0930,100;0931,98;0932,98;0933,98;0934,98;0935,98;0936,101",
            "0930,100;0931,98;0932,98;0934,98;0935,98;0936,101;0937,101",
            "0930,100;1129,98;1130,98;1300,98;1301,101;1302,101;1303,101",
        ] {
            assert!(sample(data).last_reversal.is_none());
        }
    }
}
