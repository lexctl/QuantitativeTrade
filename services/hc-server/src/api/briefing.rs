mod financial;
mod notices;
use super::*;
use crate::store::briefing::Item;
use reqwest::Client;
use serde_json::json;
use std::collections::BTreeMap;
type Work = Result<(), Box<dyn std::error::Error + Send + Sync>>;

fn local() -> NaiveDateTime {
    beijing(unix_now())
}
async fn pause() {
    tokio::time::sleep(Duration::from_millis(450)).await;
}
fn status(store: &Store, key: &str, result: Work) {
    let now = local().format("%m-%d %H:%M");
    let value = match result {
        Ok(()) => format!("{now} 正常"),
        Err(error) => {
            eprintln!("{key}: {error}");
            format!("{now} 同步失败，等待重试")
        }
    };
    if let Err(error) = store.set_briefing_state(key, &value) {
        eprintln!("{key}: {error}")
    }
}
pub(super) fn start(store: Store) {
    let client = Client::builder()
        .user_agent("QuantitativeTrade/0.1")
        .timeout(Duration::from_secs(20))
        .build();
    match client {
        Ok(client) => {
            tokio::spawn(notices::run(client.clone(), store.clone()));
            tokio::spawn(financial::run(client.clone(), store.clone()));
            tokio::spawn(financial::history(client.clone(), store.clone()));
            tokio::spawn(financial::industries(client.clone(), store.clone()));
            tokio::spawn(themes(client, store.clone()));
        }
        Err(error) => eprintln!("公告财报请求初始化失败 {error}"),
    }
    tokio::spawn(async move {
        loop {
            let now = local();
            let cutoff = now.date().and_hms_opt(20, 30, 0).unwrap();
            let due = if now < cutoff {
                cutoff - chrono::Duration::days(1)
            } else {
                cutoff
            };
            let saved = store.clone();
            let result = blocking(move || {
                let day = due.date().to_string();
                if saved
                    .briefing_state("daily_date")?
                    .as_deref()
                    .is_none_or(|last| last < day.as_str())
                    && saved.briefing_state("notices")?.is_some()
                    && saved.briefing_state("financial")?.is_some()
                {
                    daily(&saved, due, true)?;
                    saved.set_briefing_state("daily_date", &day)?;
                }
                Ok::<_, rusqlite::Error>(())
            })
            .await;
            if let Err(error) = result {
                eprintln!("晚报生成失败 {error}")
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

#[derive(Deserialize)]
pub(super) struct SearchPage {
    kind: String,
    column: Option<String>,
    #[serde(default)]
    descending: bool,
    #[serde(default)]
    term: String,
    #[serde(default)]
    offset: usize,
}

pub(super) async fn list(
    State(services): Shared,
    Query(query): Query<SearchPage>,
) -> Reply<serde_json::Value> {
    if !matches!(
        query.kind.as_str(),
        "watch" | "important" | "daily" | "financial" | "alerts"
    ) || query.term.len() > 120
        || query.offset > 10000000
    {
        return Err(ApiError::bad("查询参数无效"));
    }
    blocking(move || {
        let store = &services.store;
        let limit = if query.kind == "alerts" { 1 } else { 20 };
        let mut items =
            store.ordered_dispatches(&query.kind, query.term.trim(), query.offset, limit + 1,
                query.column.as_deref(), query.descending)?;
        let more = items.len() > limit;
        items.truncate(limit);
        let mut status = String::new();
        if query.kind != "alerts" {
            let (count, companies) = store.briefing_counts()?;
            status = format!("东方财富 · 已收录 {companies} 家 / {count} 份财报");
            for (key, label) in [
                ("notices", "自选公告"),
                ("financial", "财报更新"),
                ("history", "历史回补"),
                ("industry", "行业"),
                ("themes", "题材资金"),
            ] {
                let progress = store
                    .briefing_state(key)?
                    .unwrap_or_else(|| "同步中".into());
                status.push_str(&format!("\n{label}  {progress}"));
            }
        }
        Ok(Json(json!({"items":items,"more":more,"status":status})))
    })
    .await
}

pub(super) async fn ack(State(services): Shared, Path(id): Path<i64>) -> Reply<bool> {
    services.store.read_dispatch(id)?;
    Ok(Json(true))
}

pub(super) async fn generate(State(services): Shared) -> Reply<bool> {
    blocking(move || daily(&services.store, local(), false)).await?;
    Ok(Json(true))
}

async fn themes(client: Client, store: Store) {
    loop {
        let result = match fetch_themes(&client, &store).await {
            Ok(()) => Ok(()),
            Err(_) => alternate_themes(&client, &store).await,
        };
        let failed = result.is_err();
        status(&store, "themes", result);
        tokio::time::sleep(Duration::from_secs(if failed { 300 } else { 900 })).await;
    }
}

async fn alternate_themes(client: &Client, store: &Store) -> Work {
    let now = local();
    if now.hour() < 15 || now.weekday().number_from_monday() > 5 {
        return Ok(());
    }
    let bytes = client.get("https://data.10jqka.com.cn/funds/gnzjl/").send().await?.error_for_status()?.bytes().await?;
    let fields = theme_rows(&bytes).ok_or("题材表格不可用")?;
    let mut lines = Vec::new();
    for row in fields.into_iter().take(5) {
        lines.push(format!("{}  {}  {}亿", row[1], row[3], row[6]));
    }
    if lines.is_empty() {
        return Err("题材表格格式变化".into());
    }
    store.set_briefing_state(
        &format!("flows/{}", now.date()),
        &format!(
            "同花顺概念板块资金净额 · {} 采集，页面未标交易日\n{}",
            now.format("%H:%M"),
            lines.join("\n")
        ),
    )?;
    Ok(())
}

pub(super) fn theme_rows(bytes:&[u8])->Option<Vec<Vec<String>>> {
    let html = match std::str::from_utf8(bytes) {
        Ok(text) => std::borrow::Cow::Borrowed(text),
        Err(_) => encoding_rs::GBK.decode(bytes).0,
    };
    let (header, body) = html.split_once("<tbody>")?;
    if !header.contains("净额(亿)") {
        return None;
    }
    let mut rows = Vec::new();
    for row in body.split("</tbody>").next()?.split("</tr>") {
        let fields = row
            .split("<td")
            .skip(1)
            .filter_map(|cell| {
                let (_, text) = cell.split_once('>')?;
                let value = text.split_once("</td>")?.0;
                Some(
                    value
                        .split('<')
                        .filter_map(|fragment| fragment.split('>').next_back())
                        .collect::<String>(),
                )
            })
            .collect::<Vec<_>>();
        if fields.len() == 11 && fields[3].ends_with('%') && fields[6].parse::<f64>().is_ok() {
            rows.push(fields);
        }
    }
    Some(rows)
}

async fn fetch_themes(client: &Client, store: &Store) -> Work {
    let mut rows = Vec::new();
    let mut date = None;
    for direction in [1, 0] {
        let url = format!(
            "https://push2.eastmoney.com/api/qt/clist/get?pn=1&pz=3&po={direction}&np=1&fltt=2&fid=f62&fs=m:90+t:3&fields=f14,f3,f62,f124"
        );
        let response = client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;
        for row in response["data"]["diff"]
            .as_array()
            .ok_or("缺少题材资金数据")?
        {
            let (Some(name), Some(flow), Some(change), Some(time)) = (
                row["f14"].as_str(),
                row["f62"].as_f64(),
                row["f3"].as_f64(),
                row["f124"].as_i64(),
            ) else {
                continue;
            };
            let Some(timestamp) = DateTime::from_timestamp(time, 0) else {
                continue;
            };
            let observed = timestamp.naive_utc() + chrono::Duration::hours(8);
            if observed.hour() < 15 || observed.date() != local().date() {
                continue;
            }
            date = Some(observed.date());
            rows.push(format!("{name}  {change:+.2}%  {:+.2}亿", flow / 1e8));
        }
    }
    if let Some(day) = date {
        store.set_briefing_state(
            &format!("flows/{day}"),
            &format!("东方财富主力净流入排名两端\n{}", rows.join("\n")),
        )?;
    }
    Ok(())
}

fn daily(store: &Store, now: NaiveDateTime, scheduled: bool) -> rusqlite::Result<()> {
    let day = now.date().to_string();
    let cutoff = now.to_string();
    let from = (now - chrono::Duration::days(1)).to_string();
    let mut parts = vec![format!("截至 {cutoff} 北京时间 · 东方财富及本地收盘快照")];
    if let Some(snapshot) = store
        .review_snapshot()?
        .filter(|snapshot| snapshot.date <= now.date())
    {
        let stocks = snapshot.stocks;
        parts.push(format!("盘面 · {}\n股票上涨 {} / 平盘 {} / 下跌 {}，样本成交 {:.1} 亿元，ETF {:.1} 亿元。成交额不代表净流入。",snapshot.date,stocks.up,stocks.flat,stocks.down,stocks.amount_yi,snapshot.etfs.amount_yi));
        let mut watch = snapshot
            .watch
            .iter()
            .map(|item| format!("{}  {:.3}  {:+.2}%", item.name, item.price, item.change))
            .collect::<Vec<_>>();
        if !snapshot.missing.is_empty() {
            watch.push(format!("缺少行情 {}", snapshot.missing.join("、")))
        }
        parts.push(format!(
            "自选 · 策略买点 {} / 卖点 {}\n{}",
            snapshot.buys,
            snapshot.sells,
            watch.join("\n")
        ));
        if let Some(radar) = snapshot.radar {
            parts.push(radar);
        }
        let industry = store.industry_map()?;
        let mut sectors = BTreeMap::new();
        for row in store.screen_rows(snapshot.date)? {
            if row.amount <= 0. {
                continue;
            }
            if let Some(name) = industry.get(&row.symbol) {
                let (amount, change, count) = sectors.entry(name).or_insert((0.0, 0.0, 0usize));
                *amount += row.amount;
                *change += row.change;
                *count += 1;
            }
        }
        let mut leaders = sectors.into_iter().collect::<Vec<_>>();
        leaders.sort_by(|left, right| right.1.0.total_cmp(&left.1.0));
        let rows = leaders
            .iter()
            .take(5)
            .map(|(name, (amount, change, count))| {
                format!(
                    "{name} {:.1}亿 · 等权 {:+.2}%（{count}家）",
                    amount / 1e8,
                    change / *count as f64
                )
            })
            .collect::<Vec<_>>();
        if !rows.is_empty() {
            parts.push(format!("成交活跃行业\n{}", rows.join("\n")))
        }
    } else {
        parts.push("缺少当期收盘快照，请在选股页同步行情。".into())
    }
    let flows = store
        .briefing_state(&format!("flows/{day}"))?
        .unwrap_or_else(|| "暂无当日收盘数据".into());
    parts.push(format!("题材资金（板块重叠，勿加总）\n{flows}"));
    let events = store.daily_events(&from, &cutoff)?;
    let watch = store.watchlist()?;
    for (kind, label) in [("notice", "自选公告"), ("financial", "全市场财报")] {
        let rows = events
            .iter()
            .filter(|event| event.0 == kind && (kind != "notice" || watch.contains(&event.1)))
            .collect::<Vec<_>>();
        let flagged = rows.iter().filter(|event| event.3).count();
        let titles = rows
            .iter()
            .take(6)
            .map(|entry| format!("{} · {}", entry.2, entry.4))
            .collect::<Vec<_>>()
            .join("\n");
        parts.push(format!(
            "{label} · 近24小时收录 {} 条，重点 {flagged} 条\n{titles}",
            rows.len()
        ));
    }
    for key in ["notices", "financial", "history", "industry"] {
        if !store
            .briefing_state(key)?
            .is_some_and(|value| value.ends_with("正常"))
        {
            parts.push("部分来源同步中或暂不可用，报告仅覆盖已入库数据。".into());
            break;
        }
    }
    let item = Item {
        published: cutoff.clone(),
        title: format!("{day} 盘后报告"),
        body: parts.join("\n\n"),
        unread: scheduled,
        ..Default::default()
    };
    store.briefing_write(|db| item.insert(db, "daily", &day, &cutoff))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_keeps_one_report_and_acknowledged_alerts_do_not_reappear() {
        let store = Store::in_memory().unwrap();
        let now = NaiveDate::from_ymd_opt(2026, 12, 29)
            .unwrap()
            .and_hms_opt(20, 30, 0)
            .unwrap();
        let item = Item {
            symbol: "sz000001".into(),
            title: "停牌公告".into(),
            published: "2026-12-29 17:30:00".into(),
            important: true,
            unread: true,
            ..Default::default()
        };
        store.set_watchlist(&[item.symbol.clone()]).unwrap();
        let insert = || {
            store
                .briefing_write(|db| item.insert(db, "notice", "AN1", &now.to_string()))
                .unwrap()
        };
        insert();
        let alerts = store.dispatches("alerts", "", 0, 20).unwrap();
        store.read_dispatch(alerts[0].id).unwrap();
        insert();
        assert!(store.dispatches("alerts", "", 0, 20).unwrap().is_empty());
        daily(&store, now, false).unwrap();
        daily(&store, now, true).unwrap();
        let reports = store.dispatches("daily", "", 0, 20).unwrap();
        assert_eq!(reports.len(), 1);
        assert!(reports[0].body.contains("停牌公告"));
    }
}
