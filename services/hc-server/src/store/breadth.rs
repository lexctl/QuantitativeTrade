use super::*;
use chrono::NaiveTime;
use quant_core::watch::{BoardPoint, Breadth, PopularFeedback, Promotion, Turnover};
use std::collections::BTreeMap;

type Minutes = BTreeMap<NaiveTime, f64>;

impl Store {
    pub(crate) fn save_turnover(
        &self,
        shanghai: &BTreeMap<NaiveDate, Minutes>,
        shenzhen: &BTreeMap<NaiveDate, Minutes>,
    ) -> Result<()> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        for (date, sh) in shanghai {
            let Some(sz) = shenzhen.get(date) else {
                continue;
            };
            let amounts: Minutes = sh
                .iter()
                .filter_map(|(time, amount)| Some((*time, amount + sz.get(time)?)))
                .collect();
            let Some(time) = amounts.keys().last() else {
                continue;
            };
            let prior = shanghai.range(..date).next_back().map(|(day, _)| day);
            let previous = prior.filter(|day| {
                Some(*day) == shenzhen.range(..date).next_back().map(|(date, _)| date)
            });
            transaction.execute(
                "INSERT INTO market_turnover VALUES(?1,?2,?3,?4)
                 ON CONFLICT(date) DO UPDATE SET previous=coalesce(excluded.previous,previous),
                 time=excluded.time, amounts=excluded.amounts
                 WHERE excluded.time >= time AND (amounts <> excluded.amounts OR
                    (excluded.previous IS NOT NULL AND previous IS NOT excluded.previous))",
                params![
                    date.to_string(),
                    previous.map(ToString::to_string),
                    time.to_string(),
                    serde_json::to_string(&amounts).map_err(|error| invalid(3, error))?
                ],
            )?;
        }
        transaction.commit()
    }

    pub(crate) fn latest_pulse_date(&self) -> Result<Option<NaiveDate>> {
        let date: Option<String> = self.lock().query_row(
            "SELECT max(day) FROM (SELECT max(date) day FROM market_turnover
              UNION ALL SELECT max(date) FROM radar_frames
              UNION ALL SELECT max(date) FROM popularity_frames
              UNION ALL SELECT max(date) FROM market_index)",
            [],
            |row| row.get(0),
        )?;
        date.map(|value| parsed(0, &value)).transpose()
    }
}

fn minutes(db: &Connection, date: NaiveDate) -> Result<(Option<NaiveDate>, Minutes)> {
    db.query_row(
        "SELECT previous,amounts FROM market_turnover WHERE date=?1",
        [date.to_string()],
        |row| {
            let previous = row
                .get::<_, Option<String>>(0)?
                .map(|value| parsed(0, &value))
                .transpose()?;
            let amounts = serde_json::from_str(&row.get::<_, String>(1)?)
                .map_err(|error| invalid(1, error))?;
            Ok((previous, amounts))
        },
    )
    .optional()
    .map(Option::unwrap_or_default)
}

fn feedback(db: &Connection, date: &str) -> Result<Option<PopularFeedback>> {
    let Some(frame) = db
        .query_row(
            "SELECT data FROM popularity_frames WHERE date=?1 ORDER BY time DESC LIMIT 1",
            [date],
            super::popularity::decode,
        )
        .optional()?
    else {
        return Ok(None);
    };
    let Some(previous) = frame.previous else {
        return Ok(None);
    };
    let Some(ranked_at) = db
        .query_row(
            "SELECT time FROM popularity_frames WHERE date=?1 ORDER BY time DESC LIMIT 1",
            [previous.to_string()],
            |row| parsed(0, &row.get::<_, String>(0)?),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let quotes: Vec<_> = frame
        .feedback
        .iter()
        .filter_map(|row| row.tape.as_ref())
        .collect();
    let openings: Vec<_> = quotes.iter().filter_map(|quote| quote.opening).collect();
    Ok(Some(PopularFeedback {
        date: previous,
        ranked_at,
        time: frame.time,
        total: frame.feedback.len(),
        quoted: quotes.len(),
        positive: quotes.iter().filter(|quote| quote.change > 0.0).count(),
        sealed: quotes.iter().filter(|quote| quote.sealed).count(),
        mean: (!quotes.is_empty())
            .then(|| quotes.iter().map(|quote| quote.change).sum::<f64>() / quotes.len() as f64),
        opening: (!openings.is_empty())
            .then(|| openings.iter().sum::<f64>() / openings.len() as f64),
        opened: openings.len(),
    }))
}

fn boards(db: &Connection, date: &str) -> Result<Vec<BoardPoint>> {
    let mut query = db.prepare(
        "WITH minutes AS (SELECT max(time) AS time FROM radar_frames WHERE date=?1 GROUP BY substr(time,1,5))
         SELECT minutes.time, count(*) FILTER (WHERE sealed), count(*) FILTER (WHERE NOT sealed),
             count(*) FILTER (WHERE sealed AND opens>0)
         FROM minutes LEFT JOIN radar_samples ON radar_samples.date=?1 AND radar_samples.time=minutes.time
         GROUP BY minutes.time ORDER BY minutes.time")?;
    query
        .query_map([date], |row| {
            Ok(BoardPoint {
                time: parsed(0, &row.get::<_, String>(0)?)?,
                sealed: row.get(1)?,
                broken: row.get(2)?,
                resealed: row.get(3)?,
            })
        })?
        .collect()
}

fn promotion(
    db: &Connection,
    previous: NaiveDate,
    date: &str,
    time: NaiveTime,
) -> Result<Option<[Promotion; 4]>> {
    let prior = previous.to_string();
    let Some(data) = db
        .query_row(
            "SELECT stocks FROM radar_frames WHERE date=?1 AND time='15:00:00'",
            [&prior],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let stocks: Vec<quant_core::radar::Stock> =
        serde_json::from_str(&data).map_err(|error| invalid(0, error))?;
    let mut query =
        db.prepare("SELECT symbol FROM radar_samples WHERE date=?1 AND time=?2 AND sealed")?;
    let sealed = query
        .query_map(params![date, time.to_string()], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<Result<std::collections::HashSet<_>>>()?;
    let mut tiers = [Promotion::default(); 4];
    for stock in stocks
        .iter()
        .filter(|stock| stock.sealed() && stock.height > 0)
    {
        let tier = &mut tiers[stock.height.min(4) as usize - 1];
        tier.eligible += 1;
        tier.advanced += usize::from(sealed.contains(&stock.symbol));
    }
    Ok(Some(tiers))
}

pub(super) fn read(db: &Connection, date: NaiveDate) -> Result<Breadth> {
    let (previous, amounts) = minutes(db, date)?;
    let prior = match previous {
        Some(day) => minutes(db, day)?.1,
        None => Minutes::new(),
    };
    let turnover = amounts
        .into_iter()
        .map(|(time, amount)| Turnover {
            time,
            amount,
            prior: prior.get(&time).copied(),
        })
        .collect();
    let key = date.to_string();
    let boards = boards(db, &key)?;
    let promotion = match (previous, boards.last()) {
        (Some(day), Some(point)) => promotion(db, day, &key, point.time)?,
        _ => None,
    };
    Ok(Breadth {
        previous,
        turnover,
        popular: feedback(db, &key)?,
        boards,
        promotion,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use quant_core::popularity::{Entry, Frame, Tape};

    #[test]
    fn same_minute_only_and_no_stale_overwrites() {
        let store = Store::in_memory().unwrap();
        let friday = "2026-12-25".parse().unwrap();
        let monday = "2026-12-28".parse().unwrap();
        let first = "09:35:00".parse().unwrap();
        let next = "09:36:00".parse().unwrap();
        let mut days = BTreeMap::from([
            (friday, Minutes::from([(first, 100.)])),
            (monday, Minutes::from([(first, 120.), (next, 150.)])),
        ]);
        let mut delayed = days.clone();
        delayed.get_mut(&monday).unwrap().remove(&next);
        store.save_turnover(&days, &delayed).unwrap();
        assert_eq!(store.pulse(monday).unwrap().breadth.turnover.len(), 1);
        store.save_turnover(&days, &days).unwrap();
        days.remove(&friday);
        store.save_turnover(&days, &delayed).unwrap();
        let snapshot = store.pulse(monday).unwrap().breadth;
        assert_eq!(snapshot.previous, Some(friday));
        assert_eq!(snapshot.turnover[0].amount, 240.);
        assert!((snapshot.turnover[0].change().unwrap() - 20.).abs() < 1e-8);
        assert_eq!(snapshot.turnover[1].change(), None);
        assert_eq!(store.pulse(friday).unwrap().breadth.turnover.len(), 1);
    }

    #[test]
    fn feedback_counts_dropped_stocks_and_skips_missing_quotes() {
        let store = Store::in_memory().unwrap();
        let date = "2026-12-28".parse().unwrap();
        let previous = "2026-12-25".parse().unwrap();
        let mut frame = Frame {
            date: previous,
            time: "14:55:00".parse().unwrap(),
            quote_date: previous,
            ..Frame::default()
        };
        store.save_popularity(&frame, &Default::default()).unwrap();
        frame.date = date;
        frame.quote_date = date;
        frame.time = "09:35:00".parse().unwrap();
        frame.previous = Some(previous);
        frame.feedback = vec![
            Entry {
                symbol: "sz000001".into(),
                tape: Some(Tape {
                    change: 2.5,
                    ..Tape::default()
                }),
                ..Entry::default()
            },
            Entry::default(),
        ];
        store.save_popularity(&frame, &Default::default()).unwrap();
        let sample = store.pulse(date).unwrap().breadth.popular.unwrap();
        assert_eq!((sample.total, sample.quoted, sample.positive), (2, 1, 1));
        assert_eq!(sample.mean, Some(2.5));
        assert_eq!(sample.opening, None);
    }
}
