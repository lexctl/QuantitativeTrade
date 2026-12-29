use super::*;
use quant_core::symbol::is_etf;

#[derive(Deserialize)]
struct Response {
    data: Page,
}
#[derive(Deserialize)]
struct Page {
    total_hits: usize,
    list: Vec<Notice>,
}
#[derive(Deserialize)]
struct Notice {
    art_code: String,
    title: String,
    display_time: Option<String>,
    notice_date: String,
    codes: Vec<Code>,
}
#[derive(Deserialize)]
struct Code {
    stock_code: String,
    short_name: String,
}

fn impact(title: &str) -> (bool, &'static str) {
    let rules = [
        (
            "退市|终止上市|风险警示|立案|处罚|非标审计|无法表示意见|否定意见|清盘|终止基金合同",
            "重大风险 · 核对监管结论、生效日期与交易安排。",
        ),
        (
            "异常波动|停牌|复牌|暂停申购|暂停赎回|溢价风险",
            "交易安排 · 确认生效时点和流动性风险。",
        ),
        (
            "业绩|季度报告|年度报告|中期报告|半年报|更正|修正",
            "业绩披露 · 对照前期预告、扣非利润和现金流，注意修订范围。",
        ),
        (
            "减持|增持|回购|解禁|增发|配股|质押",
            "股本变化 · 核对规模占比、实施进度和潜在供给压力。",
        ),
        (
            "诉讼|仲裁|违约|减值|冻结|重整|担保",
            "财务风险 · 核对涉及金额、净资产占比与现金流影响。",
        ),
        (
            "中标|重大合同|重组|收购|并购",
            "业务变化 · 关注交付条件、确认收入的时点和回款风险。",
        ),
        (
            "分红|分派|派息|指数调整",
            "权益变动 · 核对登记日、实施日和调整范围。",
        ),
    ];
    for (words, body) in rules {
        if words.split('|').any(|word| title.contains(word)) {
            return (true, body);
        }
    }
    (false, "常规披露 · 点击原文核对事项和实施日期。")
}

async fn collect(client: &Client, store: &Store) -> Work {
    let watch = store.watchlist()?;
    let today = local().date();
    let previous = store
        .briefing_state("notice_day")?
        .and_then(|value| value.parse().ok())
        .unwrap_or(today);
    let from = (previous - chrono::Duration::days(7)).to_string();
    let end = (today + chrono::Duration::days(2)).to_string();
    for (fund, kind) in [(false, "A"), (true, "FUND")] {
        let symbols: Vec<_> = watch
            .iter()
            .filter(|symbol| is_etf(symbol) == fund)
            .collect();
        for batch in symbols.chunks(10) {
            let codes = batch
                .iter()
                .map(|symbol| &symbol[2..])
                .collect::<Vec<_>>()
                .join(",");
            for page in 1usize.. {
                let response = client
                    .get("https://np-anotice-stock.eastmoney.com/api/security/ann")
                    .query(&[
                        ("client_source", "web"),
                        ("ann_type", kind),
                        ("page_size", "100"),
                        ("page_index", &page.to_string()),
                        ("sr", "-1"),
                        ("begin_time", &from),
                        ("end_time", &end),
                        ("stock_list", &codes),
                    ])
                    .send()
                    .await?
                    .error_for_status()?
                    .json::<Response>()
                    .await?
                    .data;
                if response.list.is_empty() && response.total_hits > 0 {
                    return Err("公告列表分页不完整".into());
                }
                let now = local();
                store.briefing_write(|db| {
                    for notice in response.list {
                        let date = notice
                            .display_time
                            .as_deref()
                            .unwrap_or(&notice.notice_date);
                        let published = date.get(..19).unwrap_or(date);
                        let (important, body) = impact(&notice.title);
                        for code in &notice.codes {
                            let Some(symbol) =
                                batch.iter().find(|symbol| symbol[2..] == code.stock_code)
                            else {
                                continue;
                            };
                            let url = if fund {
                                format!(
                                    "https://fund.eastmoney.com/gonggao/{},{}.html",
                                    code.stock_code, notice.art_code
                                )
                            } else {
                                format!(
                                    "https://data.eastmoney.com/notices/detail/{}/{}.html",
                                    code.stock_code, notice.art_code
                                )
                            };
                            let item = Item {
                                symbol: symbol.to_string(),
                                published: published.into(),
                                title: format!(
                                    "{} · {}",
                                    code.short_name,
                                    notice
                                        .title
                                        .trim_start_matches(&format!("{}:", code.short_name))
                                ),
                                body: body.into(),
                                url,
                                important,
                                unread: important && published >= previous.to_string().as_str(),
                                ..Default::default()
                            };
                            item.insert(db, "notice", &notice.art_code, &now.to_string())?;
                        }
                    }
                    Ok(())
                })?;
                if page * 100 >= response.total_hits {
                    break;
                }
                pause().await;
            }
            pause().await;
        }
    }
    store.set_briefing_state("notice_day", &today.to_string())?;
    Ok(())
}

pub(super) async fn run(client: Client, store: Store) {
    loop {
        let result = collect(&client, &store).await;
        status(&store, "notices", result);
        tokio::time::sleep(Duration::from_secs(120)).await;
    }
}
