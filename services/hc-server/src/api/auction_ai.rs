use super::{Services, beijing, unix_now};
use crate::store::auction::{cutoff, window};
use hc_ai::Message;
use quant_core::watch::AuctionBoard;
use serde_json::json;
use std::{collections::BTreeMap, sync::Weak, time::Duration};

const INSTRUCTIONS: &str = r#"分析同一交易日全部自选的开盘集合竞价相对强弱。对每个代码给0至100整数分，50中性，越高越强。
结合开盘涨幅、09:24至开盘抬升或回落、竞价成交额及其占基准日成交额的百分比。放量下跌反映卖压。
未匹配量为尾段盘口估算，正为余买、负为余卖，与同时点匹配量比较，仅作辅助，不能当作净流入。
缺失字段忽略，仅使用所给数据。只返回JSON对象，键是完整代码，值是分数，例如 {"sh600000":65}。"#;

fn input(board: &AuctionBoard) -> Message {
    let rows: Vec<_> = board
        .rows
        .iter()
        .map(|row| {
            json!([
                row.symbol,
                row.time,
                row.open,
                row.change_pct,
                row.lift_pct,
                row.amount,
                row.baseline,
                row.amount_pct,
                row.imbalance.as_ref().map(|entry| entry.time),
                row.imbalance.as_ref().map(|entry| entry.matched),
                row.imbalance.as_ref().map(|entry| entry.unmatched)
            ])
        })
        .collect();
    Message { role: "user", content: json!({
        "日期": board.date,
        "字段": ["代码","行情时间","开盘价","开盘涨幅%","尾段涨幅%","竞价额元","基准日","竞价额占比%","试撮时间","匹配股数","估算未匹配股数"],
        "行情": rows
    }).to_string() }
}

fn scored(mut board: AuctionBoard, reply: &str) -> Result<AuctionBoard, String> {
    let reply = reply.rsplit("</think>").next().unwrap_or(reply);
    let start = reply.find('{').ok_or("缺评分对象")?;
    let end = reply
        .rfind('}')
        .filter(|end| *end > start)
        .ok_or("评分对象不完整")?;
    let scores: BTreeMap<String, u8> =
        serde_json::from_str(&reply[start..=end]).map_err(|_| "评分格式错误")?;
    if scores.len() != board.rows.len() {
        return Err("评分数量不匹配".into());
    }
    for row in &mut board.rows {
        let score = scores
            .get(&row.symbol)
            .filter(|score| **score <= 100)
            .ok_or("代码或分数无效")?;
        row.ai_score = Some(*score);
    }
    Ok(board)
}

pub(super) fn start(weak: Weak<Services>) {
    tokio::spawn(async move {
        let mut day = None;
        let mut attempts = 0;
        let mut clock = tokio::time::interval(Duration::from_secs(3));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            clock.tick().await;
            let Some(services) = weak.upgrade() else {
                break;
            };
            let Some(model) = &services.model else { break };
            let now = beijing(unix_now());
            if !window(now) || now.time() >= cutoff() {
                continue;
            }
            if day != Some(now.date()) {
                day = Some(now.date());
                attempts = 0;
            }
            if attempts >= 3 {
                continue;
            }
            let Ok(mut board) = services.store.watch_auction(now) else {
                continue;
            };
            if board.rows.is_empty() || board.rows[0].ai_score.is_some() {
                continue;
            }
            let Ok(_turn) = services.ai_turn.try_acquire() else {
                continue;
            };
            attempts += 1;
            let remaining = (cutoff() - now.time()).num_seconds().min(65);
            if remaining <= 0 {
                continue;
            }
            let request = [input(&board)];
            let response = tokio::time::timeout(
                Duration::from_secs(remaining as u64),
                model.chat(INSTRUCTIONS, &request),
            )
            .await;
            let Ok(Ok(reply)) = response else {
                eprintln!("竞价 AI 请求失败或超时，第 {attempts} 次");
                continue;
            };
            board = match scored(board, &reply) {
                Ok(result) => result,
                Err(error) => {
                    eprintln!("竞价 AI: {error}");
                    continue;
                }
            };
            let received = beijing(unix_now());
            if received.date() == board.date
                && received.time() < cutoff()
                && let Ok(json) = serde_json::to_string(&board)
                && let Err(error) = services.store.set_meta("watch_auction_ai", &json)
            {
                eprintln!("竞价 AI 存储失败: {error}");
            }
        }
    });
}

#[test]
fn auction_ai_payload_and_validation() {
    let board: AuctionBoard = serde_json::from_value(json!({
        "date":"2026-12-29", "locked":false, "missing":[], "indices":[],
        "rows":[{"symbol":"sz000001","name":"样本","time":"09:25:01","open":10.0,
            "change_pct":1.2,"amount":120000.0,"score":3.5,
            "imbalance":{"time":"09:24:55","matched":2000,"unmatched":-1500}}]
    }))
    .unwrap();
    let payload = input(&board).content;
    assert!(payload.contains("-1500"));
    assert!(payload.contains("sz000001"));
    assert!(scored(board.clone(), r#"{"sz000002":99}"#).is_err());
    assert!(scored(board.clone(), r#"{"sz000001":101}"#).is_err());
    assert_eq!(
        scored(board, r#"{"sz000001":87}"#).unwrap().rows[0].ai_score,
        Some(87)
    );
}
