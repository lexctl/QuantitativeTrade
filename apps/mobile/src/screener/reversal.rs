use super::*;
use market::groups;
use quant_core::screener::auction_reversal::{
    Candidate, LOOKBACK, MIN_LIFT, MIN_STRENGTH, Monitor, Report,
};

pub(super) fn sheet(session: Session, state: State, market: market::State) -> impl IntoElement {
    let report = signal(Report {
        pool: None,
        today: None,
    });
    let message = signal("正在读取盘后候选…".to_owned());
    spawn(async move {
        loop {
            match session
                .server
                .get()
                .get::<Report>("/screener/auction-reversal")
                .await
            {
                Ok(data) => {
                    if data.pool != report.get_untracked().pool {
                        state.candidates.set(Vec::new());
                    }
                    message.set(if data.pool.is_none() && data.today.is_none() {
                        "请先同步收盘行情".into()
                    } else {
                        String::new()
                    });
                    report.set(data);
                }
                Err(error) => message.set(error),
            }
            timer(Duration::from_secs(5)).await;
        }
    });
    let candidate_sort = crate::sorting::Sort::new();
    let monitor_sort = crate::sorting::Sort::new();
    let compare = |order: crate::sorting::Order, left: &Candidate, right: &Candidate| {
        match order.column {
            0 => order.cmp(&left.name, &right.name),
            1 => order.cmp(&left.symbol, &right.symbol),
            2 => order.cmp(&left.cap, &right.cap),
            3 => order.cmp(&left.last_limit, &right.last_limit),
            _ => order.cmp(&left.broken_limit, &right.broken_limit),
        }
    };
    let candidates = move || {
        let rows = report.with(|data| {
            data.pool
                .as_ref()
                .map(|pool| pool.rows.clone())
                .unwrap_or_default()
        });
        candidate_sort.apply(rows, compare)
    };
    let monitors = move || {
        let rows = report.with(|data| {
            data.today
                .as_ref()
                .map(|today| {
                    today
                        .rows
                        .iter()
                        .filter(|row| market.in_group(&row.candidate.symbol))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        });
        monitor_sort.apply(rows, |order, left, right| match order.column {
            5 => order.optional(left.strong(), right.strong()),
            6 => order.optional(left.lift(), right.lift()),
            7 => order.optional(left.strength(), right.strength()),
            8 => order.optional(left.latest.as_ref().map(|row| row.price), right.latest.as_ref().map(|row| row.price)),
            _ => compare(order, &left.candidate, &right.candidate),
        })
    };
    view().gap_3().child(title("次日弱转强"))
 .child(muted(format!("此前 {LOOKBACK} 个交易日内收盘涨停，基准日触板未封，总市值超过 300 亿。请在下个交易日 09:20 前加入自选。")))
 .child(text(move ||message.get()).text_color(AMBER))
 .child(when(move ||report.with(|data|data.pool.is_some()),move ||card(view().gap_2()
 .child(text(move ||report.with(|data|data.pool.as_ref().map(|pool|format!("{} 盘后候选 · {} 只",pool.baseline,pool.rows.len())).unwrap_or_default())).text_color(INK))
 .child(when(move ||candidates().is_empty(),||muted("本期没有符合条件的股票。")))
 .child(when(move ||!candidates().is_empty(),move ||groups::batch(session,market,state.candidates,move ||candidates().into_iter().map(|item|item.symbol).collect(),false)))
    .child(when(move || !candidates().is_empty(), move || candidate_sort.headings(&[
        ("名称", false), ("代码", false), ("市值", true), ("上次涨停", true), ("触板价", true),
    ])))
 .child(each(candidates,|item:&Candidate|item.symbol.clone(),move |item,_|view().flex_row().items_center().child(groups::check(state.candidates,item.get_untracked().symbol)).child(candidate(session,market,item.get_untracked())))))))
 .child(card(view().gap_2().child(heading("09:20–09:25 自选竞价"))
 .child(muted(format!("09:25 撮合价较 09:20 首次有效指示价抬升 ≥ {MIN_LIFT}%，竞价成交额占昨成交额 ≥ {MIN_STRENGTH}% 判为强。强股优先，同档按成交额占比降序。")))
 .child(groups::selector(market,false))
 .child(muted(move ||report.with(|data|data.today.as_ref().map(|today|format!("{} 竞价 · {} 入选",today.date,today.baseline)).unwrap_or_else(||"等待下一交易日竞价采集".into()))))
 .child(when(move ||report.with(|data|data.today.is_some()) && monitors().is_empty(),||muted("当前范围暂无候选。")))
    .child(when(move || !monitors().is_empty(), move || monitor_sort.headings(&[
        ("名称", false), ("代码", false), ("市值", true), ("上次涨停", true), ("触板价", true),
        ("强弱", true), ("抬升", true), ("强度", true), ("最新价", true),
    ])))
 .child(each(monitors,|row:&Monitor|row.candidate.symbol.clone(),move |row,_|view().gap_2().child(divider()).child(view().flex_row().child(candidate(session,market,row.get_untracked().candidate))).child(text(move ||row.with(|item|summary(item,market))).text_color(NAVY).text_size(px(14.0)))))))
}
fn candidate(session: Session, market: market::State, item: Candidate) -> impl IntoElement {
    let symbol = item.symbol.clone();
    let name = item.name.clone();
    view()
        .flex_1()
        .gap_1()
        .py_2()
        .on_press(move || {
            market::open(
                session,
                market,
                Instrument {
                    symbol: item.symbol.clone(),
                    name: name.clone(),
                },
            )
        })
        .child(
            text(format!(
                "{} · {} · {:.1} 亿",
                item.name,
                symbol,
                item.cap / 1e8
            ))
            .text_color(INK),
        )
        .child(muted(move || {
            format!(
                "{} 涨停 · 炸板价 {:.2} · {}",
                item.last_limit,
                item.broken_limit,
                if market.watched(&symbol) {
                    "已自选"
                } else {
                    "未自选"
                }
            )
        }))
}
fn summary(row: &Monitor, market: market::State) -> String {
    let label = match row.strong() {
        Some(true) => "强",
        Some(false) => "一般",
        None if !market.watched(&row.candidate.symbol) => "未监测",
        None if row.opening.is_some() => "缺 09:20 报价",
        None => "等待撮合或缺数据",
    };
    let mut lines = vec![label.to_string()];
    if let Some(first) = &row.first {
        lines.push(format!("{} {:.2}", first.time, first.price));
    }
    if let Some(last) = row.opening.as_ref().or(row.indicative.as_ref()) {
        lines.push(format!("{} {:.2}", last.time, last.price));
    }
    if let Some(lift) = row.lift() {
        lines.push(format!("抬升 {lift:+.2}%"));
    }
    if let Some(strength) = row.strength() {
        lines.push(format!("强度 {strength:.2}%"));
    }
    if let Some(latest) = &row.latest {
        lines.push(format!("{} 最新 {:.2}", latest.time, latest.price));
    }
    lines.join(" · ")
}
