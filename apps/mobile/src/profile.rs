//! 我的: the server this app talks to, what it offers and how to leave.

use hc_ui::{
    AMBER, INK, LINE, MINT, MUTED, RAISED, RISE, card, heading, muted, paint, row, secondary, title,
};
use nsh_base::button;
use nsh_core::prelude::*;

use crate::home::Session;

const DATA_NOTE: &str = "新浪日线，腾讯报价；收盘后更新。";

pub fn page(session: Session) -> impl IntoElement {
    let address = session.login.address.get_untracked();
    let checking = signal(false);
    let failing = signal(false);
    let outcome = signal(String::new());
    let recheck = move || {
        if checking.get_untracked() {
            return;
        }
        checking.set(true);
        outcome.set("检查中…".to_owned());
        // Kept with this page run: leaving the tab cancels the check.
        spawn(async move {
            let result = session.server.get().health().await;
            let _ = checking.try_set(false);
            match result {
                Ok(health) => {
                    let _ = session.health.try_set(health);
                    let _ = failing.try_set(false);
                    let _ = outcome.try_set("连接正常".to_owned());
                }
                Err(error) => {
                    let _ = failing.try_set(true);
                    let _ = outcome.try_set(error);
                }
            }
        });
    };
    scroll().flex_1().child(
        view()
            .p_5()
            .gap_4()
            .child(title("我的"))
            .child(card(
                view()
                    .gap_y(px(0.0))
                    .child(row(
                        "服务器地址",
                        if address.is_empty() {
                            "未记录".to_owned()
                        } else {
                            address
                        },
                        INK,
                    ))
                    .child(divider())
                    .child(row(
                        "版本",
                        move || SharedString::from(session.health.with(|h| h.version.clone())),
                        INK,
                    ))
                    .child(divider())
                    .child(info_row(
                        "AI 模型",
                        move || {
                            SharedString::from(
                                session.health.with(|h| {
                                    h.model.clone().unwrap_or_else(|| "未配置".to_owned())
                                }),
                            )
                        },
                        move || {
                            paint(if session.health.with(|h| h.model.is_some()) {
                                INK
                            } else {
                                AMBER
                            })
                        },
                    ))
                    .child(divider())
                    .child(info_row(
                        "连接状态",
                        move || {
                            SharedString::from(if failing.get() {
                                "连接异常"
                            } else {
                                "已连接"
                            })
                        },
                        move || paint(if failing.get() { AMBER } else { MINT }),
                    ))
                    .child(when(
                        move || session.health.with(|h| h.model.is_none()),
                        || {
                            view()
                                .pt(px(4.0))
                                .child(muted("服务端还没有配置 AI 模型，请在电脑的管理端里配置。"))
                        },
                    ))
                    .child(
                        view()
                            .pt(px(12.0))
                            .child(secondary("重新检查", checking, recheck)),
                    )
                    .child(note(outcome)),
            ))
            .child(card(
                view().gap_2().child(heading("行情数据")).child(
                    text(DATA_NOTE)
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .text_color(INK),
                ),
            ))
            .child(
                text(if session.login.has_saved_token() {
                    "令牌已安全保存在本设备，下次启动自动连接。"
                } else {
                    "设备安全存储写入失败，令牌仅本次连接有效。"
                })
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(MUTED),
            )
            .child(disconnect_button(move || session.sign_out())),
    )
}

fn divider() -> impl IntoElement {
    view().h(px(1.0)).bg(LINE)
}

/// Like [`hc_ui::row`], with a color that follows a signal.
fn info_row(
    label: &'static str,
    value: impl IntoReactive<SharedString>,
    color: impl IntoReactive<AdaptiveColor>,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .py(px(10.0))
        .child(text(label).text_size(px(14.0)).text_color(MUTED))
        .child(
            text(value)
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .tabular_nums()
                .text_right()
                .text_color(color),
        )
}

/// Working messages end with an ellipsis; a check that went through is good news.
fn tone(text: &str) -> Rgba {
    if text == "连接正常" || text.ends_with('…') {
        MINT
    } else {
        AMBER
    }
}

fn note(msg: Signal<String>) -> impl IntoElement {
    when(
        move || msg.with(|text| !text.is_empty()),
        move || {
            view().pt(px(8.0)).child(
                text(move || SharedString::from(msg.get()))
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(move || paint(tone(&msg.get()))),
            )
        },
    )
}

fn disconnect_button(on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .test_id("disconnect")
        .h(px(44.0))
        .px_4()
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        .bg(RAISED)
        .active(|s| s.opacity(0.8))
        .on_press(move || on_press())
        .child(
            text("断开连接")
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(RISE),
        )
}
