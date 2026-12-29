use super::*;
use rusqlite::{OptionalExtension, params};
use serde_json::Value;

const DATA: &str = "https://datacenter-web.eastmoney.com/api/data/v1/get";
const COLUMNS: &str = "SECUCODE,SECURITY_NAME_ABBR,REPORT_DATE,NOTICE_DATE,UPDATE_DATE,TOTALOPERATEREVE,PARENTNETPROFIT,KCFJCXSYJLR,TOTALOPERATEREVETZ,PARENTNETPROFITTZ,MGJYXJJE,XSMLL,ROEJQ,NETCASH_OPERATE_PK,SECURITY_TYPE_CODE";

#[derive(Deserialize)]
struct Response {
    result: Option<Page>,
    message: Option<String>,
}
#[derive(Deserialize)]
struct Page {
    pages: usize,
    data: Vec<Value>,
}

fn symbol(row: &Value) -> Option<String> {
    let (code, market) = row["SECUCODE"].as_str()?.split_once('.')?;
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    match market {
        "SH" if code.starts_with('6') => Some(format!("sh{code}")),
        "SZ" if code.starts_with(['0', '3']) => Some(format!("sz{code}")),
        "BJ" => Some(format!("bj{code}")),
        _ => None,
    }
}

fn date(row: &Value, key: &str) -> Option<NaiveDate> {
    row[key].as_str()?.get(..10)?.parse().ok()
}
fn amount(number: Option<f64>) -> String {
    number.map_or_else(|| "缺失".into(), |value| format!("{:.2}亿", value / 1e8))
}
fn percent(number: Option<f64>) -> String {
    number.map_or_else(|| "缺失".into(), |value| format!("{value:.2}%"))
}
fn analyze(row: &Value) -> (bool, String) {
    let profit = row["PARENTNETPROFIT"].as_f64();
    let recurring = row["KCFJCXSYJLR"].as_f64();
    let cash = row["NETCASH_OPERATE_PK"].as_f64();
    let growth = row["PARENTNETPROFITTZ"].as_f64();
    let mut flags = Vec::new();
    if profit.is_some_and(|value| value < 0.) {
        flags.push("归母亏损")
    }
    if growth.is_some_and(|value| value <= -50.) {
        flags.push("归母同比降幅达50%，核对基数")
    }
    if profit.is_some_and(|value| value > 0.) {
        if recurring.is_some_and(|value| value < 0.) {
            flags.push("归母盈利但扣非亏损，关注非经常损益")
        }
        if cash.is_some_and(|value| value < 0.) {
            flags.push("经营现金净流出，核实回款、备货及行业特点")
        }
    }
    let important = !flags.is_empty();
    if !important {
        flags.push(
            if profit.is_none() || cash.is_none() || recurring.is_none() {
                "指标不全，待核实"
            } else {
                "未触发亏损或现金流背离规则"
            },
        )
    }
    let text = format!(
        "{}\n累计营收 {} · 同比 {}\n归母 {} · 同比 {} · 扣非 {}\n经营现金流 {} · 毛利率 {} · ROE {}",
        flags.join("；"),
        amount(row["TOTALOPERATEREVE"].as_f64()),
        percent(row["TOTALOPERATEREVETZ"].as_f64()),
        amount(profit),
        percent(growth),
        amount(recurring),
        amount(cash),
        percent(row["XSMLL"].as_f64()),
        percent(row["ROEJQ"].as_f64())
    );
    (important, text)
}

fn ingest(store: &Store, rows: Vec<Value>, industry: bool) -> Work {
    let now = local();
    let watch = store.watchlist()?;
    store.briefing_write(|db| {
        for row in rows {
            let Some(code) = symbol(&row) else { continue };
            if industry {
                if let Some(name) = row["BOARD_NAME"].as_str() {
                    db.execute(
                        "INSERT OR REPLACE INTO industries VALUES (?,?)",
                        params![code, name],
                    )?;
                }
                continue;
            }
            let (Some(period), Some(notice)) =
                (date(&row, "REPORT_DATE"), date(&row, "NOTICE_DATE"))
            else {
                continue;
            };
            let updated = date(&row, "UPDATE_DATE").unwrap_or(notice);
            let label = match period.month() {
                3 => "一季报",
                6 => "半年报",
                9 => "三季报",
                12 => "年报",
                _ => continue,
            };
            let previous: Option<(String, String)> = db
                .query_row(
                    "SELECT updated,payload FROM filings WHERE symbol=? AND period=?",
                    params![code, period.to_string()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let payload = row.to_string();
            if previous
                .as_ref()
                .is_some_and(|(day, old)| *day > updated.to_string() || *old == payload)
            {
                continue;
            }
            let (important, mut body) = analyze(&row);
            let name = row["SECURITY_NAME_ABBR"].as_str().unwrap_or(&code);
            let mut title = format!("{name} · {}年{label}", period.year());
            let mut published = notice;
            if let Some((_, old)) = previous {
                let old: Value = serde_json::from_str(&old).unwrap_or_default();
                body.push_str(&format!(
                    "\n上版归母 {} · 上版扣非 {}",
                    amount(old["PARENTNETPROFIT"].as_f64()),
                    amount(old["KCFJCXSYJLR"].as_f64())
                ));
                title.push_str(" · 数据更新");
                published = updated;
            }
            let key = format!("{period}/{updated}");
            let url = format!("https://data.eastmoney.com/bbsj/{}.html", &code[2..]);
            let unread =
                watch.contains(&code) && published >= now.date() - chrono::Duration::days(1);
            Item {
                symbol: code.clone(),
                published: published.to_string(),
                title,
                body,
                url,
                important,
                unread,
                ..Default::default()
            }
            .insert(db, "financial", &key, &now.to_string())?;
            db.execute(
                "INSERT OR REPLACE INTO filings VALUES (?,?,?,?)",
                params![code, period.to_string(), updated.to_string(), payload],
            )?;
        }
        Ok(())
    })?;
    Ok(())
}

async fn fetch(client: &Client, store: &Store, kind: &str, day: NaiveDate) -> Work {
    let industry = kind == "industry";
    let (report, columns, size, filter, sort, types) = match kind {
        "industry" => (
            "RPT_LICO_FN_CPD",
            "SECUCODE,BOARD_NAME",
            "500",
            format!("(REPORTDATE='{day}')"),
            "SECUCODE",
            "1",
        ),
        "history" => (
            "RPT_F10_FINANCE_MAINFINADATA",
            COLUMNS,
            "50",
            format!("(REPORT_DATE='{day}')"),
            "SECUCODE",
            "1",
        ),
        _ => (
            "RPT_F10_FINANCE_MAINFINADATA",
            COLUMNS,
            "50",
            format!("(UPDATE_DATE>='{day}')"),
            "UPDATE_DATE,SECUCODE,REPORT_DATE",
            "-1,1,-1",
        ),
    };
    let checkpoint = format!("{kind}/{day}");
    let mut page = if kind == "history" {
        store
            .briefing_state(&checkpoint)?
            .and_then(|value| value.parse().ok())
            .unwrap_or(1usize)
    } else {
        1
    };
    if page == 0 {
        return Ok(());
    }
    loop {
        let resp = client
            .get(DATA)
            .query(&[
                ("reportName", report),
                ("columns", columns),
                ("pageSize", size),
                ("pageNumber", &page.to_string()),
                ("sortColumns", sort),
                ("sortTypes", types),
                ("filter", &filter),
            ])
            .send()
            .await?
            .error_for_status()?
            .json::<Response>()
            .await?;
        let Some(result) = resp.result else {
            let error = resp.message.unwrap_or_default();
            if error.contains("返回数据为空") || error.contains("暂无数据") {
                return Ok(());
            }
            return Err(format!("财务源 {day} 第{page}页 {error}").into());
        };
        let saved = store.clone();
        blocking(move || ingest(&saved, result.data, industry)).await?;
        let done = page >= result.pages;
        if kind == "history" {
            store.set_briefing_state(&checkpoint, &if done { 0 } else { page + 1 }.to_string())?;
        }
        if done {
            break;
        }
        page += 1;
        pause().await;
    }
    Ok(())
}

fn periods(today: NaiveDate) -> Vec<NaiveDate> {
    let mut days = Vec::new();
    for year in (today.year() - 2..=today.year()).rev() {
        for (month, day) in [(12, 31), (9, 30), (6, 30), (3, 31)] {
            let date = NaiveDate::from_ymd_opt(year, month, day).unwrap();
            if date < today {
                days.push(date)
            }
        }
    }
    days.truncate(4);
    days
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_survive_retries_and_out_of_order_pages() {
        let store = Store::in_memory().unwrap();
        let mut row = json!({"SECUCODE":"920964.BJ","REPORT_DATE":"2026-06-30","NOTICE_DATE":"2026-08-22","PARENTNETPROFIT":20.0,"KCFJCXSYJLR":-10.0});
        let original = row.clone();
        ingest(&store, vec![row.clone(), row.clone()], false).unwrap();
        assert_eq!(store.briefing_counts().unwrap(), (1, 1));
        row["UPDATE_DATE"] = json!("2026-09-01");
        row["PARENTNETPROFIT"] = json!(-1.0);
        ingest(&store, vec![row, original], false).unwrap();
        let items = store.dispatches("financial", "920964", 0, 20).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items[0].body.contains("归母亏损"));
        assert!(items[1].body.contains("扣非亏损"));
        assert!(store.watchlist().unwrap().is_empty());
    }
}

async fn recent(client: &Client, store: &Store) -> Work {
    let today = local().date();
    let since = store
        .briefing_state("financial_day")?
        .and_then(|value| value.parse().ok())
        .unwrap_or(today);
    fetch(client, store, "updates", since - chrono::Duration::days(2)).await?;
    store.set_briefing_state("financial_day", &today.to_string())?;
    Ok(())
}

pub(super) async fn run(client: Client, store: Store) {
    loop {
        let result = recent(&client, &store).await;
        status(&store, "financial", result);
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

pub(super) async fn history(client: Client, store: Store) {
    loop {
        let dates = periods(local().date());
        let mut failed = false;
        for day in dates {
            let result = fetch(&client, &store, "history", day).await;
            if result.is_err() {
                status(&store, "history", result);
                failed = true;
                break;
            }
        }
        if !failed {
            status(&store, "history", Ok(()));
        }
        tokio::time::sleep(Duration::from_secs(if failed { 180 } else { 21600 })).await;
    }
}

pub(super) async fn industries(client: Client, store: Store) {
    loop {
        let day = periods(local().date() - chrono::Duration::days(65))[0];
        let result = fetch(&client, &store, "industry", day).await;
        let failed = result.is_err();
        status(&store, "industry", result);
        tokio::time::sleep(Duration::from_secs(if failed { 300 } else { 86400 })).await;
    }
}
