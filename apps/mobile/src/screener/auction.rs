use super::{Session, format_amount, format_percent};
use crate::theme::{AMBER, INK, NAVY, card, heading, muted, title};
use nsh_core::prelude::*;
use quant_core::screener::AuctionRanking;
use std::time::Duration;

pub(super) fn sheet(session: Session) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    let result = signal(None::<AuctionRanking>);
    let message = signal(String::from("正在读取竞价行情…"));
    spawn(async move {
        loop {
            match session
                .server
                .get()
                .get::<AuctionRanking>("/screener/auction")
                .await
            {
                Ok(ranking) => {
                    let missing = ranking
                        .total
                        .saturating_sub(ranking.filtered + ranking.rows.len());
                    let mut summary = format!(
                        "{} · 自选 {} · 剔除 {} · 缺数据 {}",
                        ranking.date, ranking.total, ranking.filtered, missing
                    );
                    if let Some(date) = ranking.baseline {
                        summary.push_str(&format!("\n成交额基准日 {date}"));
                    }
                    message.set(summary);
                    result.set(Some(ranking));
                }
                Err(error) => {
                    result.set(None);
                    message.set(error);
                }
            }
            timer(Duration::from_secs(5)).await;
        }
    });
    view()
        .gap_4()
        .child(title("自选竞价排名"))
        .child(card(
            view()
                .gap_2()
                .child(heading("−3% < 开盘涨跌幅 < +5%"))
                .child(muted(
                    "强度 = 竞价成交额 ÷ 上次收盘成交额，按强度从高到低排列。",
                ))
                .child(muted(move || message.get())),
        ))
        .child(when(
            move || {
                result.with(|value| {
                    value
                        .as_ref()
                        .is_some_and(|ranking| ranking.rows.is_empty())
                })
            },
            || {
                text("暂无可排名标的。请保持服务在 09:25 至 09:30 运行，并提前同步收盘数据。")
                    .text_color(AMBER)
                    .text_size(px(14.0))
            },
        ))
        .child(when(
            move || result.with(|ranking| ranking.as_ref().is_some_and(|data| !data.rows.is_empty())),
            move || sort.headings(&[
                ("排名", false), ("名称", false), ("代码", false), ("强度", true),
                ("开盘涨幅", true), ("竞价成交额", true),
            ]),
        ))
        .child(each(
            move || {
                let rows = result.with(|value| {
                    value.as_ref().map(|ranking| ranking.rows.iter().cloned().enumerate().collect::<Vec<_>>())
                        .unwrap_or_default()
                });
                sort.apply(rows, |order, (rank, left), (other, right)| match order.column {
                    0 => order.cmp(rank, other),
                    1 => order.cmp(&left.name, &right.name),
                    2 => order.cmp(&left.symbol, &right.symbol),
                    3 => order.cmp(&left.strength_pct, &right.strength_pct),
                    4 => order.cmp(&left.change_pct, &right.change_pct),
                    _ => order.cmp(&left.amount, &right.amount),
                })
            },
            |(_, row)| row.symbol.clone(),
            move |entry, _| {
                card(
                    view()
                        .role(AccessibilityRole::Button)
                        .on_press(crate::market::stock_press(session, move || {
                            entry.with_untracked(|(_, row)| crate::server::Instrument {
                                symbol: row.symbol.clone(),
                                name: row.name.clone(),
                            })
                        }))
                        .gap_2()
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .child(
                                    text(move || {
                                        entry.with(|(position, row)| {
                                            format!("{}. {}", position + 1, row.name)
                                        })
                                    })
                                    .text_size(px(16.0))
                                    .text_color(INK),
                                )
                                .child(
                                    text(move || {
                                        entry.with(|(_, row)| {
                                            format!("强度 {:.3}%", row.strength_pct)
                                        })
                                    })
                                    .text_size(px(15.0))
                                    .text_color(NAVY),
                                ),
                        )
                        .child(muted(move || {
                            entry.with(|(_, row)| {
                                format!(
                                    "{} · 开盘 {} · 竞价 {}",
                                    row.symbol,
                                    format_percent(row.change_pct),
                                    format_amount(row.amount)
                                )
                            })
                        })),
                )
            },
        ))
}
