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
            let quote = fetch_quote(keyword).await?;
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
struct IndexQuote {
    name: String,
    date: String,
    pre: String,
    data: String,
}

impl IndexQuote {
    fn parse(code: &str, body: &[u8]) -> Option<Self> {
        let json = std::str::from_utf8(body)
            .ok()?
            .trim()
            .trim_end_matches(';')
            .strip_prefix(&format!("quotebridge_v6_time_48_{code}_last("))?
            .strip_suffix(')')?;
        let mut quotes: std::collections::HashMap<String, Self> =
            serde_json::from_str(json).ok()?;
        let quote = quotes.remove(&format!("48_{code}"))?;
        (!quote.name.trim().is_empty()).then_some(quote)
    }

    fn summary(&self) -> Option<String> {
        let date = NaiveDate::parse_from_str(&self.date, "%Y%m%d").ok()?;
        let mut last = self.data.split_terminator(';').next_back()?.split(',');
        let time = NaiveTime::parse_from_str(last.next()?, "%H%M").ok()?;
        let price: f64 = last.next()?.parse().ok()?;
        let previous: f64 = self.pre.parse().ok()?;
        if !price.is_finite() || price <= 0.0 || !previous.is_finite() || previous <= 0.0 {
            return None;
        }
        let change = format_percent((price / previous - 1.0) * 100.0);
        Some(format!(
            "{price:.3}  {change}  ·  {date} {}",
            time.format("%H:%M")
        ))
    }
}

async fn fetch_quote(code: &str) -> Result<IndexQuote, String> {
    let url = format!("https://d.10jqka.com.cn/v6/time/48_{code}/last.js");
    let request = HttpRequest::new("GET", url).header(
        "Referer",
        format!("https://stockpage.10jqka.com.cn/{code}/"),
    );
    let response = fetch(request).await.map_err(|_| "同花顺行情暂时不可用")?;
    if response.status() != 200 {
        return Err(format!("同花顺暂无 {code} 的行情"));
    }
    IndexQuote::parse(code, &response.body).ok_or_else(|| format!("同花顺暂无 {code} 的行情"))
}

pub(super) fn result(item: ReadSignal<Instrument>, query_ref: ElementRef) -> impl IntoElement {
    let code = item.with_untracked(|item| item.symbol.clone());
    let message = signal(String::new());
    let busy = signal(false);
    view()
        .test_id(&format!("result-{code}"))
        .role(AccessibilityRole::Button)
        .py_2()
        .gap_1()
        .on_press(move || {
            query_ref.blur();
            if busy.get_untracked() {
                return;
            }
            busy.set(true);
            message.set("读取行情中…".to_owned());
            let symbol = code.clone();
            spawn(async move {
                let summary = match fetch_quote(&symbol).await {
                    Ok(quote) => quote.summary().unwrap_or_else(|| "暂无指数行情".to_owned()),
                    Err(error) => error,
                };
                message.set(summary);
                busy.set(false);
            });
        })
        .child(text(move || item.with(|item| item.name.clone())).text_color(INK))
        .child(muted(move || {
            item.with(|item| format!("同花顺 {}  ·  查看行情", item.symbol))
        }))
        .child(when(
            move || !message.get().is_empty(),
            move || muted(move || message.get()),
        ))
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
    fn reads_latest_tick_only_for_requested_index() {
        let body = r#"quotebridge_v6_time_48_881155_last({"48_881155":{"name":"银行","date":"20261231","pre":"100","data":"0930,101,0;1500,99,0;"}});"#;
        let quote = IndexQuote::parse("881155", body.as_bytes()).unwrap();
        assert_eq!(
            quote.summary().unwrap(),
            "99.000  -1.00%  ·  2026-12-31 15:00"
        );
        assert!(IndexQuote::parse("883900", body.as_bytes()).is_none());
    }
}
