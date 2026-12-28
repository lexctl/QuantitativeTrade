use std::time::Duration;

use hc_ui::{
    AMBER, FALL, INK, MINT, MUTED, RAISED, RISE, card, heading, muted, paint, secondary, segmented,
};
use nsh_core::prelude::*;

use super::Session;
use crate::server::{Inbox, Monitor};

const PERIODS: [u8; 6] = [0, 1, 5, 15, 30, 60];

#[derive(Clone, Copy)]
pub struct State {
    inbox: Signal<Inbox>,
    busy: Signal<bool>,
    revision: Signal<u64>,
    message: Signal<String>,
    offline: Signal<bool>,
}

impl State {
    pub fn new() -> Self {
        Self {
            inbox: signal(Inbox::default()),
            busy: signal(false),
            revision: signal(0),
            message: signal(String::new()),
            offline: signal(false),
        }
    }

    fn change(
        self,
        session: Session,
        request: impl Future<Output = Result<Inbox, String>> + 'static,
    ) {
        session.act(self.busy, self.message, "更新中…", async move {
            self.revision.update(|value| *value += 1);
            self.inbox.set(request.await?);
            self.offline.set(false);
            Ok(String::new())
        });
    }

    fn monitor(self, key: Option<(i64, i64)>) -> Option<Monitor> {
        self.inbox.with(|inbox| {
            inbox
                .monitors
                .iter()
                .find(|item| Some((item.strategy_id, item.version)) == key)
                .cloned()
        })
    }

    pub fn settings(
        self,
        session: Session,
        key: impl Fn() -> Option<(i64, i64)> + Copy + 'static,
    ) -> impl IntoElement {
        card(
            view()
                .gap_2()
                .child(heading("分钟买卖点提醒"))
                .child(segmented(
                    &["关闭", "1分", "5分", "15分", "30分", "60分"],
                    move || {
                        self.monitor(key())
                            .and_then(|item| {
                                PERIODS.iter().position(|value| *value == item.minutes)
                            })
                            .unwrap_or(0)
                    },
                    move |index| {
                        if let Some((id, version)) = key() {
                            self.change(session, async move {
                                session
                                    .server
                                    .get()
                                    .monitor(id, version, PERIODS[index])
                                    .await
                            });
                        }
                    },
                ))
                .child(
                    text(move || {
                        let status = match self.monitor(key()) {
                            Some(item) => match (item.error, item.last_bar) {
                                (Some(error), _) => error,
                                (_, Some(time)) => format!("监控中 · 最新收盘 {time}"),
                                _ => "已开启，等待行情".to_owned(),
                            },
                            None => "选择周期开启提醒，保存新版后需重新开启".to_owned(),
                        };
                        SharedString::from(status)
                    })
                    .text_size(px(13.0))
                    .text_color(move || {
                        paint(
                            if self.monitor(key()).is_some_and(|item| item.error.is_some()) {
                                AMBER
                            } else {
                                MINT
                            },
                        )
                    }),
                )
                .child(muted(
                    "指标窗口按 K 线根数计算。只判断买入和卖出条件，独立于持仓和止盈止损。",
                )),
        )
    }
}

pub(super) fn watch(session: Session) {
    let state = session.alerts;
    spawn(async move {
        loop {
            let before = state.revision.get_untracked();
            if !state.busy.get_untracked() {
                let result = session.server.get_untracked().inbox().await;
                if before == state.revision.get_untracked() {
                    state.offline.set(result.is_err());
                    if let Ok(inbox) = result {
                        state.inbox.set(inbox);
                    }
                }
            }
            timer(Duration::from_secs(15)).await;
        }
    });
}

pub(super) fn banner(session: Session) -> impl IntoElement {
    let state = session.alerts;
    view()
        .child(when(
            move || state.offline.get() || state.message.with(|msg| !msg.is_empty()),
            move || {
                text(move || {
                    SharedString::from(if state.offline.get() {
                        "提醒服务连接失败，正在重试".to_owned()
                    } else {
                        state.message.get()
                    })
                })
                .text_color(AMBER)
                .text_size(px(13.0))
            },
        ))
        .child(each(
            move || {
                state.inbox.with(|inbox| {
                    inbox
                        .alerts
                        .first()
                        .cloned()
                        .into_iter()
                        .collect::<Vec<_>>()
                })
            },
            |item| item.id,
            move |item, _| {
                let alert = item.get_untracked();
                let id = alert.id;
                let (side, color) = if alert.side == "buy" {
                    ("买点", RISE)
                } else {
                    ("卖点", FALL)
                };
                view()
                    .bg(RAISED)
                    .p_3()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        view()
                            .flex_1()
                            .gap_1()
                            .child(
                                text(format!(
                                    "{side} · {} · {}分 · {:.3}",
                                    alert.symbol, alert.minutes, alert.price
                                ))
                                .text_color(color)
                                .font_weight(FontWeight::BOLD),
                            )
                            .child(
                                text(format!("{} · 第 {} 版", alert.name, alert.version))
                                    .text_color(INK)
                                    .text_size(px(13.0)),
                            )
                            .child(text(alert.end_time).text_color(MUTED).text_size(px(12.0))),
                    )
                    .child(secondary("已读", state.busy, move || {
                        state.change(session, async move {
                            session.server.get().acknowledge(id).await
                        });
                    }))
            },
        ))
}
