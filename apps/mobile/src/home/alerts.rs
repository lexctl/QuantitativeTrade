use std::time::Duration;

use crate::theme::{
    AMBER, FALL, INK, NAVY, MUTED, RAISED, RISE, card, heading, muted, paint, secondary, segmented,
};
use nsh_base::input;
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
    pushing: Signal<bool>,
}

impl State {
    pub fn new() -> Self {
        Self {
            inbox: signal(Inbox::default()),
            busy: signal(false),
            revision: signal(0),
            message: signal(String::new()),
            offline: signal(false),
            pushing: signal(false),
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

    pub(crate) fn read(self, session: Session, id: i64) {
        self.change(session, async move {
            session.server.get().post(&format!("/market/events/{id}/ack"), serde_json::json!({})).await
        });
    }

    pub(crate) fn unread(self, id: i64) -> bool {
        self.inbox.with(|inbox| inbox.events.iter().any(|event| event.id == id))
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
                                (_, Some(time)) => {
                                    let delay = item
                                        .delay_seconds
                                        .map(|seconds| format!(" · 确认用时 {seconds} 秒"))
                                        .unwrap_or_default();
                                    format!("监控中 · 最新收盘 {time}{delay}")
                                }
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
                                NAVY
                            },
                        )
                    }),
                )
                .child(muted(move || {
                    if self.pushing.get() {
                        "实时推送已连接"
                    } else {
                        "轮询接收提醒"
                    }
                }))
                .child(muted("按已收盘的 K 线判断买卖点，独立于持仓和止盈止损。"))
                .child(when(
                    move || session.health.with(|health| health.alert_push),
                    move || self.price_settings(session, key),
                )),
        )
    }

    fn price_settings(
        self,
        session: Session,
        key: impl Fn() -> Option<(i64, i64)> + Copy + 'static,
    ) -> impl IntoElement {
        let above = signal(true);
        let target = signal(String::new());
        let current = move || {
            self.inbox.with(|inbox| {
                inbox
                    .price_watches
                    .iter()
                    .find(|item| Some((item.strategy_id, item.version)) == key())
                    .cloned()
            })
        };
        let change = move |enable: bool| {
            let Some(strategy) = key() else { return };
            let price = if enable {
                let Some(price) = target
                    .get()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite() && *value > 0.0)
                else {
                    self.message.set("请输入有效的正数价格".to_owned());
                    return;
                };
                Some(price)
            } else {
                None
            };
            let direction = above.get();
            self.change(session, async move {
                session
                    .server
                    .get()
                    .price_watch(strategy, direction, price)
                    .await
            });
        };
        view()
            .gap_2()
            .pt(px(12.0))
            .child(heading("盘中价格预警"))
            .child(muted(move || {
                SharedString::from(match current() {
                    Some(watch) => {
                        let direction = if watch.above { "≥" } else { "≤" };
                        let status = watch.error.unwrap_or_else(|| "已开启".to_owned());
                        format!("{status} · 最新价 {direction} {} 元", watch.target)
                    }
                    None => "盘中约每 3 秒检查，达到条件提醒一次。".to_owned(),
                })
            }))
            .child(segmented(
                &["涨到或高于", "跌到或低于"],
                move || usize::from(!above.get()),
                move |index| above.set(index == 0),
            ))
            .child(crate::theme::field(
                input()
                    .test_id("target-price")
                    .placeholder("目标价（元）")
                    .value(move || target.get())
                    .on_change(move |text: &str| target.set(text.to_owned())),
            ))
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(crate::theme::primary("设置预警", self.busy, move || {
                        change(true)
                    }))
                    .child(when(
                        move || current().is_some(),
                        move || secondary("关闭预警", self.busy, move || change(false)),
                    )),
            )
    }
}

pub(super) fn watch(session: Session) {
    let state = session.alerts;
    spawn(async move {
        let server = session.server.get_untracked();
        let mut push = session
            .health
            .get_untracked()
            .alert_push
            .then(|| server.subscribe());
        loop {
            let before = state.revision.get_untracked();
            if !state.busy.get_untracked() {
                let result = server.inbox().await;
                if before == state.revision.get_untracked() {
                    state.offline.set(result.is_err());
                    if let Ok(inbox) = result {
                        state.inbox.set(inbox);
                    }
                }
            }
            let Some(receiver) = push.as_mut() else {
                timer(Duration::from_secs(3)).await;
                continue;
            };
            loop {
                tokio::select! {
                    biased;
                    result = receiver.changed() => {
                        if result.is_err() {
                            state.pushing.set(false);
                            push = None;
                            break;
                        }
                        let inbox = receiver.borrow_and_update().clone();
                        state.pushing.set(inbox.is_some());
                        if let Some(inbox) = inbox {
                            state.offline.set(false);
                            if !state.busy.get_untracked() {
                                state.inbox.set(inbox);
                            }
                        } else { break; }
                    }
                    _ = timer(Duration::from_secs(3)), if !state.pushing.get_untracked() => break,
                }
            }
        }
    });
}

pub(super) fn banner(session: Session) -> impl IntoElement {
    let state = session.alerts;
    view()
        .child(each(
            move || state.inbox.with(|inbox| inbox.events.first().cloned().into_iter().collect::<Vec<_>>()),
            |event| event.id,
            move |event, _| {
                let item = event.get_untracked();
                view().bg(RAISED).p_3().flex_row().items_center().gap_2()
                    .child(text(format!("{} · {} · {}", item.time, item.name, item.reason)).flex_1().text_color(AMBER))
                    .child(secondary("已读", state.busy, move || state.read(session, item.id)))
            },
        ))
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
                let (side, color) = match alert.side.as_str() {
                    "buy" => ("买点", RISE),
                    "sell" => ("卖点", FALL),
                    "above" => ("到价上限", RISE),
                    "below" => ("到价下限", FALL),
                    _ => ("提醒", AMBER),
                };
                let period = if alert.minutes == 0 {
                    String::new()
                } else {
                    format!("{}分 · ", alert.minutes)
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
                                    "{side} · {} · {period}{:.3}",
                                    alert.symbol, alert.price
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
