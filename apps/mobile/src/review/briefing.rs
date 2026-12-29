use super::*;
use crate::server::Server;
use serde::Deserialize;
use serde_json::json;

#[derive(Clone, Default, PartialEq, Deserialize)]
struct Page {
    items: Vec<Item>,
    status: String,
    more: bool,
}
#[derive(Clone, PartialEq, Deserialize)]
struct Item {
    id: i64,
    published: String,
    symbol: String,
    title: String,
    body: String,
    url: String,
    important: bool,
}

#[derive(Clone, Copy)]
struct Feed {
    session: Session,
    kind: &'static str,
    term: Signal<String>,
    filter: Signal<String>,
    offset: Signal<usize>,
    page: Signal<Page>,
    busy: Signal<bool>,
    message: Signal<String>,
}
impl Feed {
    fn load(self, offset: usize, generate: bool) {
        if self.busy.get_untracked() {
            return;
        }
        let server = self.session.server.get_untracked();
        let term = if offset == 0 {
            self.term.get_untracked().trim().to_string()
        } else {
            self.filter.get_untracked()
        };
        if term.len() > 120
            || !term
                .chars()
                .all(|letter| letter.is_alphanumeric() || matches!(letter, '*' | '-' | '.'))
        {
            self.message.set("请输入证券代码、简称或关键词".into());
            return;
        }
        let encoded = term
            .bytes()
            .map(|byte| format!("%{byte:02X}"))
            .collect::<String>();
        let url = format!(
            "/briefing?kind={}&term={encoded}&offset={offset}",
            self.kind
        );
        self.session
            .act(self.busy, self.message, "更新中…", async move {
                if generate {
                    server.post::<bool>("/briefing/daily", json!({})).await?;
                }
                let page: Page = server.get(&url).await?;
                self.page.set(page);
                self.offset.set(offset);
                self.filter.set(term);
                Ok(String::new())
            });
    }
}

pub(super) fn page(session: Session, index: usize) -> impl IntoElement {
    let kind = ["daily", "watch", "financial", "important", "daily"][index];
    let feed = Feed {
        session,
        kind,
        term: signal(String::new()),
        filter: signal(String::new()),
        offset: signal(0),
        page: signal(Page::default()),
        busy: signal(false),
        message: signal(String::new()),
    };
    feed.load(0, false);
    let daily = kind == "daily";
    view()
        .flex_1()
        .p_4()
        .gap_2()
        .child(
            view()
                .flex_row()
                .gap_2()
                .items_center()
                .child(heading(
                    ["", "自选公告", "全市场财报", "重点事件", "盘后报告"][index],
                ))
                .child(view().flex_1())
                .child(when(
                    move || daily,
                    move || secondary("生成今日", feed.busy, move || feed.load(0, true)),
                ))
                .child(secondary("刷新", feed.busy, move || feed.load(0, false))),
        )
        .child(when(
            move || !daily,
            move || {
                view()
                    .flex_row()
                    .gap_2()
                    .child(
                        view().flex_1().child(hc_ui::field(
                            nsh_base::input()
                                .test_id("briefing-term")
                                .placeholder("代码、简称、报告期或关键词")
                                .value(move || feed.term.get())
                                .on_change(move |text: &str| feed.term.set(text.to_owned())),
                        )),
                    )
                    .child(secondary("查询", feed.busy, move || feed.load(0, false)))
            },
        ))
        .child(muted(move || feed.message.get()))
        .child(
            scroll().flex_1().child(
                view()
                    .gap_2()
                    .child(muted(move || feed.page.with(|page| page.status.clone())))
                    .child(when(
                        move || !feed.busy.get() && feed.page.with(|page| page.items.is_empty()),
                        move || muted("暂无记录"),
                    ))
                    .child(each(
                        move || feed.page.with(|page| page.items.clone()),
                        |item: &Item| item.id,
                        move |item, _| {
                            let copied = signal(false);
                            card(
                                view()
                                    .gap_2()
                                    .child(muted(move || {
                                        item.with(|row| {
                                            format!("{}  {}", row.published, row.symbol)
                                        })
                                    }))
                                    .child(
                                        text(move || item.with(|row| row.title.clone()))
                                            .text_color(move || {
                                                hc_ui::paint(if item.with(|row| row.important) {
                                                    AMBER
                                                } else {
                                                    INK
                                                })
                                            }),
                                    )
                                    .child(
                                        text(move || item.with(|row| row.body.clone()))
                                            .text_size(px(14.0))
                                            .text_color(INK),
                                    )
                                    .child(when(
                                        move || item.with(|row| !row.url.is_empty()),
                                        move || {
                                            button()
                                                .on_press(move || {
                                                    drop(set_clipboard_text(
                                                        item.with_untracked(|row| row.url.clone()),
                                                    ));
                                                    copied.set(true);
                                                })
                                                .child(
                                                    text(move || {
                                                        if copied.get() {
                                                            "已复制来源链接"
                                                        } else {
                                                            "复制来源链接"
                                                        }
                                                    })
                                                    .text_color(MINT),
                                                )
                                        },
                                    )),
                            )
                        },
                    )),
            ),
        )
        .child(
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .child(when(
                    move || feed.offset.get() > 0,
                    move || {
                        secondary("上一页", feed.busy, move || {
                            feed.load(feed.offset.get().saturating_sub(20), false)
                        })
                    },
                ))
                .child(muted(move || {
                    format!("第 {} 页", feed.offset.get() / 20 + 1)
                }))
                .child(when(
                    move || feed.page.with(|page| page.more),
                    move || {
                        secondary("下一页", feed.busy, move || {
                            feed.load(feed.offset.get() + 20, false)
                        })
                    },
                )),
        )
}

async fn unread(server: &Server) -> Result<Option<Item>, String> {
    let page: Page = server.get("/briefing?kind=alerts").await?;
    Ok(page.items.into_iter().next())
}

pub(crate) fn banner(session: Session) -> impl IntoElement {
    let current = signal(None::<Item>);
    let busy = signal(false);
    let error = signal(String::new());
    spawn(async move {
        loop {
            if !busy.get_untracked() && current.get_untracked().is_none() {
                if let Ok(item) = unread(&session.server.get_untracked()).await {
                    current.set(item);
                }
            }
            timer(Duration::from_secs(30)).await;
        }
    });
    when(
        move || current.with(Option::is_some),
        move || {
            view()
                .flex_row()
                .p_3()
                .gap_2()
                .items_center()
                .bg(hc_ui::RAISED)
                .child(
                    view()
                        .flex_1()
                        .child(
                            text(move || {
                                current.with(|item| {
                                    item.as_ref()
                                        .map(|item| item.title.clone())
                                        .unwrap_or_default()
                                })
                            })
                            .text_color(AMBER),
                        )
                        .child(muted(move || error.get())),
                )
                .child(secondary("已读", busy, move || {
                    let Some(item) = current.get_untracked() else {
                        return;
                    };
                    session.act(busy, error, "更新中…", async move {
                        let server = session.server.get_untracked();
                        server
                            .post::<bool>(&format!("/briefing/{}/ack", item.id), json!({}))
                            .await?;
                        current.set(unread(&server).await?);
                        Ok(String::new())
                    });
                }))
        },
    )
}
