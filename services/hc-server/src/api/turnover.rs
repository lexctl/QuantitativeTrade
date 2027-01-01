use super::*;
use reqwest::Client;
use std::collections::BTreeMap;
use std::sync::Weak;

type Outcome<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Days = BTreeMap<NaiveDate, BTreeMap<NaiveTime, f64>>;

#[derive(Deserialize)]
struct ResponseBody {
    code: i32,
    data: BTreeMap<String, Series>,
}

#[derive(Deserialize)]
struct Series {
    data: Vec<Day>,
}

#[derive(Deserialize)]
struct Day {
    date: String,
    data: Vec<String>,
}

fn parse(series: Series, now: NaiveDateTime) -> Outcome<Days> {
    let mut days = Days::new();
    for day in series.data {
        let date = NaiveDate::parse_from_str(&day.date, "%Y%m%d")?;
        let mut minutes = BTreeMap::new();
        for line in day.data {
            let mut fields = line.split_whitespace();
            let time = NaiveTime::parse_from_str(fields.next().ok_or("缺少时间")?, "%H%M")?;
            let at = date.and_time(time);
            if at > now || !alerts::trading(at) {
                continue;
            }
            let amount: f64 = fields.nth(2).ok_or("缺少成交额")?.parse()?;
            if !amount.is_finite() || amount <= 0.0 || minutes.insert(time, amount).is_some() {
                return Err("指数分钟成交额异常".into());
            }
        }
        if !minutes.values().is_sorted() || days.insert(date, minutes).is_some() {
            return Err("指数分时顺序异常".into());
        }
    }
    Ok(days)
}

async fn fetch(client: &Client, symbol: &str) -> Outcome<Days> {
    let mut response = client
        .get("https://web.ifzq.gtimg.cn/appstock/app/day/query")
        .query(&[("code", symbol)])
        .send()
        .await?
        .error_for_status()?
        .json::<ResponseBody>()
        .await?;
    if response.code != 0 {
        return Err("指数分时请求失败".into());
    }
    let series = response.data.remove(symbol).ok_or("指数分时缺失")?;
    parse(series, beijing(unix_now()))
}

async fn refresh(client: &Client, store: &Store) -> Outcome<()> {
    let (shanghai, shenzhen) =
        tokio::try_join!(fetch(client, "sh000001"), fetch(client, "sz399001"))?;
    store.save_turnover(&shanghai, &shenzhen)?;
    Ok(())
}

pub(super) fn start(weak: Weak<Services>) {
    tokio::spawn(async move {
        let Ok(client) = Client::builder().timeout(Duration::from_secs(10)).build() else {
            return;
        };
        let mut initialized = false;
        while let Some(store) = weak.upgrade().map(|services| services.store.clone()) {
            let now = beijing(unix_now());
            let closing =
                now.weekday().number_from_monday() <= 5 && now.hour() == 15 && now.minute() <= 5;
            if !initialized || alerts::trading(now) || closing {
                match refresh(&client, &store).await {
                    Ok(()) => initialized = true,
                    Err(error) => eprintln!("沪深成交额: {error}"),
                }
            }
            let delay = 60 - (unix_now() - 6).rem_euclid(60);
            tokio::time::sleep(Duration::from_secs(delay as u64)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_lunch_and_future_minutes_and_rejects_regressions() {
        let now = "2026-12-31T13:00:00".parse().unwrap();
        let series = |rows: &[&str]| Series {
            data: vec![Day {
                date: "20261231".into(),
                data: rows.iter().map(|row| row.to_string()).collect(),
            }],
        };
        let days = parse(series(&["1130 1 2 3", "1200 1 2 4", "1301 1 2 5"]), now).unwrap();
        assert_eq!(
            days[&now.date()].values().copied().collect::<Vec<_>>(),
            vec![3.0]
        );
        assert!(parse(series(&["0930 1 2 4", "0931 1 2 3"]), now).is_err());
    }

    #[tokio::test]
    #[ignore = "live index feeds"]
    async fn live_turnover() {
        let store = Store::in_memory().unwrap();
        refresh(
            &Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap(),
            &store,
        )
        .await
        .unwrap();
        let day = store.latest_pulse_date().unwrap().unwrap();
        let snapshot = store.pulse(day).unwrap().breadth;
        assert!(snapshot.previous.is_some());
        assert!(
            snapshot
                .turnover
                .iter()
                .any(|point| point.change().is_some())
        );
        println!("{day} {:?}", snapshot.turnover.last());
    }
}
