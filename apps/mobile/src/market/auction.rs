use super::*;
use quant_core::watch::{AuctionBoard, AuctionStock};

#[derive(Clone, Copy)]
pub(super) struct Ranking {
    board: Signal<Option<AuctionBoard>>,
    message: Signal<String>,
}

impl Ranking {
    pub(super) fn new() -> Self {
        Self {
            board: signal(None),
            message: signal("正在读取竞价行情…".to_owned()),
        }
    }

    pub(super) fn rank(self, symbol: &str) -> Option<usize> {
        self.board.with(|board| {
            board
                .as_ref()?
                .rows
                .iter()
                .position(|row| row.symbol == symbol)
        })
    }

    pub(super) fn score(self, symbol: &str) -> Option<(String, f64)> {
        self.board.with(|board| {
            let row = board
                .as_ref()?
                .rows
                .iter()
                .find(|row| row.symbol == symbol)?;
            Some(display_score(row))
        })
    }
}

fn display_score(row: &AuctionStock) -> (String, f64) {
    match row.ai_score {
        Some(score) => (format!("AI {score}"), f64::from(score) - 50.0),
        None => (format!("规则 {:+.2}", row.score), row.score),
    }
}

pub(super) fn refresh(session: Session, ranking: Ranking) {
    let Ranking { board, message } = ranking;
    spawn(async move {
        loop {
            match session
                .server
                .get()
                .get::<AuctionBoard>("/watchlist/auction")
                .await
            {
                Ok(snapshot) => {
                    message.set(summary(&snapshot));
                    board.set(Some(snapshot));
                }
                Err(error) => {
                    board.set(None);
                    message.set(format!("竞价榜读取失败 · {error}"));
                }
            }
            let delay = if board.with(|value| value.as_ref().is_some_and(|data| data.locked)) {
                Duration::from_secs(60)
            } else {
                quote_interval()
            };
            timer(delay).await;
        }
    });
}

pub(super) fn panel(session: Session, ranking: Ranking) -> impl IntoElement {
    let Ranking { board, message } = ranking;
    card(view().gap_2()
        .child(heading("全部自选 · 竞价强弱"))
        .child(muted(move || message.get()))
        .child(each(
            move || board.with(|value| value.as_ref().map(|data| {
                data.rows.iter().cloned().enumerate().collect::<Vec<_>>()
            }).unwrap_or_default()),
            |(_, row)| row.symbol.clone(),
            move |entry, _| {
                view().gap_1().py_2().border_t_1().border_color(LINE)
                    .role(AccessibilityRole::Button)
                    .on_press(stock_press(session, move || entry.with_untracked(|(_, row)| Instrument {
                        name: row.name.clone(), symbol: row.symbol.clone(),
                    })))
                    .child(view().flex_row().items_center().justify_between()
                        .child(text(move || entry.with(|(rank, row)| format!("{}. {}  {}",rank+1,row.name,row.symbol)))
                            .text_size(px(15.0)).text_color(INK))
                        .child(text(move || entry.with(|(_, row)| display_score(row).0))
                            .text_size(px(15.0)).tabular_nums()
                            .text_color(move || entry.with(|(_, row)| trend(display_score(row).1)))))
                    .child(muted(move || entry.with(|(_, row)| format!("开盘 {}  {} · 竞价 {}",
                        format_price(&row.symbol,row.open), format_percent(row.change_pct),format_amount(row.amount)))))
                    .child(muted(move || entry.with(|(_, row)| factors(row))))
                    .child(muted(move || entry.with(|(_, row)| pressure(row))))
            },
        ))
        .child(muted("09:15 开始采样 · 09:25:00 撮合 · 09:28:45 锁榜"))
        .child(muted("AI 评分 0–100，50 中性。未收到完整评分时按规则分排序。"))
        .child(muted("规则分 =（开盘涨幅 + 尾段涨幅 + 买卖余量比）×（1 + √竞价额占比）。涨幅和占比取百分数，余量比限 ±1，缺项跳过。")))
}

fn summary(board: &AuctionBoard) -> String {
    let Some(time) = board.updated else {
        let status = if board.locked {
            "今日无竞价快照"
        } else {
            "等待当日集合竞价"
        };
        return format!("{} · {status}", board.date);
    };
    let status = if board.locked {
        "已锁榜"
    } else {
        "更新中"
    };
    let mut label = format!(
        "{} {} · {status} · 已排 {} / {}",
        board.date,
        time,
        board.rows.len(),
        board.rows.len() + board.missing.len()
    );
    if !board.missing.is_empty() {
        label.push_str(&format!("\n缺竞价报价  {}", board.missing.join("、")));
    }
    if !board.indices.is_empty() {
        label.push_str(&format!("\n指数  {}", board.indices.join("、")));
    }
    label
}

fn factors(row: &AuctionStock) -> String {
    let activity = match (row.baseline, row.amount_pct) {
        (Some(date), Some(value)) => format!("占 {} 成交额 {:.2}%", date.format("%m-%d"), value),
        _ => "缺成交额基准".to_owned(),
    };
    let lift = row
        .lift_pct
        .map(format_percent)
        .unwrap_or_else(|| "缺样".to_owned());
    format!("尾段 {lift} · {activity}")
}

fn pressure(row: &AuctionStock) -> String {
    let Some(value) = &row.imbalance else {
        return "未匹配量缺样".to_owned();
    };
    let side = if value.unmatched > 0 { "买" } else { "卖" };
    format!(
        "{} 估算余{side} {} 股 · 占匹配量 {:.1}%",
        value.time,
        format_amount(value.unmatched.unsigned_abs() as f64),
        value.ratio().abs() * 100.0
    )
}
