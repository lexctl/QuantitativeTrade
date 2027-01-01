use super::*;
use crate::server::Server;
use chrono::{NaiveDate, NaiveTime};

const INDICES: &str = include_str!("ths_indices.txt");

pub(super) use quant_core::watch::is_ths_index as is_code;

fn matches(query: &str) -> Vec<Instrument> {
    let query = query.to_ascii_lowercase();
    let mut indices: Vec<_> = INDICES
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(code, name)| {
            (query.len() >= 3 && code.starts_with(&query))
                || name.to_ascii_lowercase().contains(&query)
        })
        .map(|(code, name)| Instrument {
            symbol: code.to_owned(),
            name: name.to_owned(),
        })
        .collect();
    indices.sort_by_key(|index| !index.name.eq_ignore_ascii_case(&query));
    indices
}

pub(super) async fn search(server: &Server, query: &str) -> Result<Vec<Instrument>, String> {
    let keyword = query
        .strip_prefix("同花顺")
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .unwrap_or(query);
    let mut indices = matches(keyword);
    if is_code(keyword) {
        if indices.is_empty() {
            let quote = server
                .quotes(&[keyword.to_owned()])
                .await?
                .into_iter()
                .find(|quote| quote.symbol == keyword)
                .ok_or_else(|| format!("同花顺暂无 {keyword} 的行情"))?;
            indices.push(Instrument {
                symbol: keyword.to_owned(),
                name: quote.name,
            });
        }
        return Ok(indices);
    }
    match server.search(query).await {
        Ok(mut shares) => {
            shares.append(&mut indices);
            Ok(shares)
        }
        Err(_) if !indices.is_empty() => Ok(indices),
        Err(error) => Err(error),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct History {
    sort_year: Vec<(i32, usize)>,
    price_factor: f64,
    price: String,
    volumn: String,
    dates: String,
}

pub(super) async fn chart(code: &str, minutes: Option<u8>) -> Result<Chart, String> {
    let period = match minutes {
        None => "00",
        Some(1) => "60",
        Some(5 | 15) => "30",
        Some(30) => "40",
        Some(60) => "50",
        _ => return Err("不支持的指数周期".into()),
    };
    let url = format!("https://d.10jqka.com.cn/v6/line/48_{code}/{period}/all.js");
    let request = HttpRequest::new("GET", url).header(
        "Referer",
        format!("https://stockpage.10jqka.com.cn/{code}/"),
    );
    let response = fetch(request).await.map_err(|_| "同花顺行情暂时不可用")?;
    if response.status() != 200 {
        return Err(format!("同花顺暂无 {code} 的该周期行情"));
    }
    let prefix = format!("quotebridge_v6_line_48_{code}_{period}_all(");
    decode(&response.body, &prefix, minutes).ok_or_else(|| "同花顺指数 K 线数据不完整".into())
}

fn decode(body: &[u8], prefix: &str, minutes: Option<u8>) -> Option<Chart> {
    let json = std::str::from_utf8(body)
        .ok()?
        .trim()
        .trim_end_matches(';')
        .strip_prefix(prefix)?
        .strip_suffix(')')?;
    let history: History = serde_json::from_str(json).ok()?;
    let scale = history.price_factor;
    if scale <= 0.0 || !scale.is_finite() {
        return None;
    }
    let mut prices = history.price.split_terminator(',');
    let mut volumes = history.volumn.split_terminator(',');
    let mut stamps = history.dates.split_terminator(',');
    let mut chart = Chart::default();
    let mut previous = None;
    for (year, count) in history.sort_year {
        for _ in 0..count {
            let stamp = stamps.next()?;
            let date =
                NaiveDate::parse_from_str(&format!("{year}{}", stamp.get(..4)?), "%Y%m%d").ok()?;
            let time = if minutes.is_some() {
                NaiveTime::parse_from_str(stamp.get(4..)?, "%H%M").ok()?
            } else {
                NaiveTime::MIN
            };
            if previous.is_some_and(|last| last >= (date, time)) {
                return None;
            }
            previous = Some((date, time));
            let mut price = || prices.next()?.parse::<i64>().ok();
            let low = price()?;
            let open = low.checked_add(price()?)?;
            let high = low.checked_add(price()?)?;
            let close = low.checked_add(price()?)?;
            let volume = volumes.next()?.parse::<i64>().ok()?;
            if low <= 0 || low > open.min(close) || high < open.max(close) || volume < 0 {
                return None;
            }
            let high = high as f64 / scale;
            let low = low as f64 / scale;
            let close = close as f64 / scale;
            if minutes == Some(15)
                && chart.dates.last() == Some(&date)
                && chart
                    .times
                    .last()
                    .is_some_and(|last| quarter(*last) == quarter(time))
            {
                let index = chart.times.len() - 1;
                chart.times[index] = time;
                chart.high[index] = chart.high[index].max(high);
                chart.low[index] = chart.low[index].min(low);
                chart.close[index] = close;
                chart.volume[index] = chart.volume[index].checked_add(volume)?;
                continue;
            }
            chart.dates.push(date);
            if minutes.is_some() {
                chart.times.push(time);
            }
            chart.open.push(open as f64 / scale);
            chart.high.push(high);
            chart.low.push(low);
            chart.close.push(close);
            chart.volume.push(volume);
        }
    }
    if chart.dates.is_empty()
        || stamps.next().is_some()
        || prices.next().is_some()
        || volumes.next().is_some()
    {
        return None;
    }
    Some(chart)
}

fn quarter(time: NaiveTime) -> u32 {
    (time.hour() * 60 + time.minute()).div_ceil(15)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_unique_index_codes() {
        let mut codes = std::collections::HashSet::new();
        for line in INDICES.lines() {
            let (code, name) = line.split_once(' ').unwrap();
            assert!(
                is_code(code) && !name.is_empty() && codes.insert(code),
                "{line}"
            );
        }
        assert!(matches("8839").len() > 1);
        assert_eq!(matches("cpo")[0].symbol, "886033");
    }

    #[test]
    fn daily_and_quarter_hour_prices() {
        let body = br#"data({"sortYear":[[2026,1]],"priceFactor":1000,"price":"8697780,110427,173787,161440","volumn":"3862698000","dates":"1231"})"#;
        let day = decode(body, "data(", None).unwrap();
        assert_eq!(day.open, [8808.207]);
        assert_eq!(day.high, [8871.567]);
        assert_eq!(day.low, [8697.780]);
        assert_eq!(day.close, [8859.220]);
        assert!(day.times.is_empty());
        let body = br#"data({"sortYear":[[2026,4]],"priceFactor":1,"price":"100,1,3,2,101,1,5,4,99,6,6,1,105,2,2,1","volumn":"10,20,30,40","dates":"12310935,12310940,12310945,12310950"})"#;
        let chart = decode(body, "data(", Some(15)).unwrap();
        assert_eq!(chart.open, [101., 107.]);
        assert_eq!(chart.close, [100., 106.]);
        assert_eq!(chart.low, [99., 105.]);
        assert_eq!(chart.high, [106., 107.]);
        assert_eq!(chart.volume, [60, 40]);
    }
}
