use super::*;
use quant_core::watch::{Book, Edit};
use std::collections::BTreeMap;

pub(crate) type Picks = Signal<Vec<String>>;
const PATH: &str = "/watchlist/groups";

#[derive(Clone, Copy)]
pub(super) struct Groups {
    pub(super) available: Signal<bool>,
    members: Signal<BTreeMap<String, Vec<String>>>,
    active: Signal<Option<String>>,
    target: Signal<Option<String>>,
    managing: Signal<bool>,
    name: Signal<String>,
    picks: Picks,
}
impl Groups {
    pub(super) fn new() -> Self {
        Self {
            available: signal(false),
            members: signal(BTreeMap::new()),
            active: signal(None),
            target: signal(None),
            managing: signal(false),
            name: signal(String::new()),
            picks: signal(Vec::new()),
        }
    }
    fn receive(self, book: Book, state: State) {
        self.available.set(true);
        self.picks
            .update(|picks| picks.retain(|symbol| book.symbols.contains(symbol)));
        for selection in [self.active, self.target] {
            if selection
                .get_untracked()
                .is_some_and(|key| !book.groups.contains_key(&key))
            {
                selection.set(None);
            }
        }
        self.members.set(book.groups);
        state.watch_symbols.set(book.symbols);
        state.watch_known.set(true);
    }
    pub(super) fn prune(self, symbols: &[String]) {
        self.members.update(|groups| {
            for members in groups.values_mut() {
                members.retain(|symbol| symbols.contains(symbol))
            }
        });
        self.picks
            .update(|picks| picks.retain(|symbol| symbols.contains(symbol)));
    }
    pub(super) fn includes(self, symbol: &str) -> bool {
        self.active.with(|key| {
            key.as_ref().is_none_or(|name| {
                self.members.with(|groups| {
                    groups
                        .get(name)
                        .is_some_and(|members| members.iter().any(|member| member == symbol))
                })
            })
        })
    }
}

pub(super) async fn load(session: Session, state: State) -> Result<Vec<String>, String> {
    let server = session.server.get();
    if let Ok(book) = server.get::<Book>(PATH).await {
        state.groups.receive(book, state);
        Ok(state.watch_symbols.get_untracked())
    } else {
        server.watchlist().await
    }
}

pub(super) fn change(session: Session, state: State, symbol: String, add: bool) {
    let symbols = vec![symbol];
    let edit = if add {
        Edit::Add {
            symbols,
            group: None,
        }
    } else {
        Edit::Unwatch { symbols }
    };
    submit(session, state, edit, state.groups.picks);
}

fn submit(session: Session, state: State, edit: Edit, picks: Picks) {
    let groups = state.groups;
    let task = state.watch_task;
    session.act(task.busy, task.message, "正在保存…", async move {
        let server = session.server.get();
        let book: Book = server.post(PATH, serde_json::json!(edit)).await?;
        let changed = book.symbols != state.watch_symbols.get_untracked();
        let message = match edit {
            Edit::Add { symbols, group } => format!(
                "已加入{} · {} 只",
                group.as_deref().unwrap_or("自选"),
                symbols.len()
            ),
            Edit::Create { name } | Edit::Rename { next: name, .. } => {
                let key = Some(name.trim().to_string());
                groups.active.set(key.clone());
                groups.target.set(key);
                groups.name.set(String::new());
                "分组已保存".into()
            }
            Edit::Delete { .. } => "分组已删除，股票保留在自选中".into(),
            Edit::Remove { .. } => "已移出分组".into(),
            Edit::Unwatch { .. } => "已从自选和所有分组中删除".into(),
        };
        groups.receive(book, state);
        picks.set(Vec::new());
        if changed {
            let symbols = state.watch_symbols.get_untracked();
            state.watch.set(if symbols.is_empty() {
                Part::Ready(Vec::new())
            } else {
                match server.quotes(&symbols).await {
                    Ok(quotes) => Part::Ready(quotes),
                    Err(error) => Part::Failed(error),
                }
            });
        }
        Ok(message)
    });
}

pub(crate) fn selector(state: State, target: bool) -> impl IntoElement {
    let groups = state.groups;
    let selected = if target { groups.target } else { groups.active };
    scroll()
        .horizontal()
        .scrollbar(false)
        .child(view().flex_row().gap_2().child(each(
            move || {
                std::iter::once(None)
                    .chain(
                        groups
                            .members
                            .with(|items| items.keys().cloned().map(Some).collect::<Vec<_>>()),
                    )
                    .collect::<Vec<_>>()
            },
            |key| key.clone().unwrap_or_default(),
            move |key, _| {
                let label = key.get_untracked().unwrap_or_else(|| "全部自选".into());
                button()
                    .test_id(&format!("group-{target}-{label}"))
                    .h(px(36.0))
                    .px_3()
                    .justify_center()
                    .rounded(px(8.0))
                    .bg(move || {
                        if selected.get() == key.get() {
                            SELECTED
                        } else {
                            RAISED
                        }
                    })
                    .on_press(move || {
                        selected.set(key.get());
                        if !target {
                            groups.picks.set(Vec::new());
                        }
                    })
                    .child(text(label).text_color(INK).text_size(px(14.0)))
            },
        )))
}

pub(crate) fn check(picks: Picks, symbol: String) -> impl IntoElement {
    let choice = symbol.clone();
    button()
        .test_id(&format!("pick-{symbol}"))
        .w(px(34.0))
        .h(px(44.0))
        .items_center()
        .justify_center()
        .on_press(move || {
            picks.update(|items| {
                if items.contains(&choice) {
                    items.retain(|item| item != &choice);
                } else {
                    items.push(choice.clone());
                }
            })
        })
        .child(
            text(move || {
                if picks.with(|items| items.contains(&symbol)) {
                    "☑"
                } else {
                    "☐"
                }
            })
            .text_color(NAVY)
            .text_size(px(21.0)),
        )
}

pub(crate) fn batch(
    session: Session,
    state: State,
    picks: Picks,
    all: impl Fn() -> Vec<String> + 'static,
    manage: bool,
) -> impl IntoElement {
    let task = state.watch_task;
    let groups = state.groups;
    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(secondary("全选当前", task.busy, move || {
                    picks.set(all())
                }))
                .child(link_button(
                    "清空",
                    MUTED,
                    "clear-picks",
                    task.busy,
                    move || picks.set(Vec::new()),
                ))
                .child(muted(move || format!("已选 {} 只", picks.with(Vec::len)))),
        )
        .child(when(
            move || !picks.with(Vec::is_empty),
            move || {
                view()
                    .gap_2()
                    .child(muted("加入到"))
                    .child(selector(state, true))
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .child(primary("批量加入自选", task.busy, move || {
                                submit(
                                    session,
                                    state,
                                    Edit::Add {
                                        symbols: picks.get(),
                                        group: groups.target.get(),
                                    },
                                    picks,
                                )
                            }))
                            .child(when(
                                move || manage && groups.active.get().is_some(),
                                move || {
                                    secondary("移出本组", task.busy, move || {
                                        if let Some(name) = groups.active.get() {
                                            submit(
                                                session,
                                                state,
                                                Edit::Remove {
                                                    name,
                                                    symbols: picks.get(),
                                                },
                                                picks,
                                            );
                                        }
                                    })
                                },
                            ))
                            .child(when(move || manage, move || delete_action(session, state))),
                    )
            },
        ))
        .child(when(move || !manage, move || notice(task)))
}

fn delete_action(session: Session, state: State) -> impl IntoElement {
    let picks = state.groups.picks;
    let pending = signal(Vec::<String>::new());
    let busy = state.watch_task.busy;
    when(
        move || !pending.with(Vec::is_empty) && pending.get() == picks.get(),
        move || {
            view()
                .gap_1()
                .child(muted(move || {
                    format!("从全部自选和所有分组删除这 {} 只？", pending.with(Vec::len))
                }))
                .child(
                    view()
                        .flex_row()
                        .child(secondary("取消", busy, move || pending.set(Vec::new())))
                        .child(link_button(
                            "确认删除",
                            AMBER,
                            "confirm-unwatch",
                            busy,
                            move || {
                                let symbols = pending.get_untracked();
                                pending.set(Vec::new());
                                submit(session, state, Edit::Unwatch { symbols }, picks);
                            },
                        )),
                )
        },
    )
    .otherwise(move || {
        link_button("删除自选", AMBER, "unwatch", busy, move || {
            pending.set(picks.get_untracked());
        })
    })
}

pub(super) fn panel(session: Session, state: State) -> impl IntoElement {
    let groups = state.groups;
    let busy = state.watch_task.busy;
    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .child(view().flex_1().child(selector(state, false)))
                .child(link_button("竞价明细", NAVY, "watch-auction", state.idle, move || {
                    state.auction_open.update(|open| *open = !*open);
                }))
                .child(link_button(
                    "自选管理",
                    NAVY,
                    "manage-groups",
                    busy,
                    move || {
                        groups.managing.update(|open| *open = !*open);
                        groups.picks.set(Vec::new());
                    },
                )),
        )
        .child(when(
            move || groups.managing.get(),
            move || {
                card(
                    view()
                        .gap_2()
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(
                                    view().flex_1().child(field(
                                        input()
                                            .test_id("group-name")
                                            .placeholder("新分组名")
                                            .value(move || groups.name.get())
                                            .on_change(move |value: &str| {
                                                groups.name.set(value.into())
                                            }),
                                    )),
                                )
                                .child(secondary("新建组", busy, move || {
                                    submit(
                                        session,
                                        state,
                                        Edit::Create {
                                            name: groups.name.get(),
                                        },
                                        groups.picks,
                                    )
                                })),
                        )
                        .child(when(
                            move || groups.active.get().is_some(),
                            move || {
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(secondary("重命名本组", busy, move || {
                                        if let Some(name) = groups.active.get() {
                                            submit(
                                                session,
                                                state,
                                                Edit::Rename {
                                                    name,
                                                    next: groups.name.get(),
                                                },
                                                groups.picks,
                                            );
                                        }
                                    }))
                                    .child(link_button(
                                        "删除组并保留自选",
                                        AMBER,
                                        "delete-group",
                                        busy,
                                        move || {
                                            if let Some(name) = groups.active.get() {
                                                submit(
                                                    session,
                                                    state,
                                                    Edit::Delete { name },
                                                    groups.picks,
                                                );
                                            }
                                        },
                                    ))
                            },
                        ))
                        .child(batch(
                            session,
                            state,
                            groups.picks,
                            move || visible_symbols(state),
                            true,
                        ))
                        .child(each(
                            move || {
                                let quotes = visible(state);
                                visible_symbols(state)
                                    .into_iter()
                                    .filter(|symbol| {
                                        !quotes.iter().any(|quote| quote.symbol == *symbol)
                                    })
                                    .collect::<Vec<_>>()
                            },
                            |symbol| symbol.clone(),
                            move |symbol, _| {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .child(check(groups.picks, symbol.get_untracked()))
                                    .child(muted(format!("{} · 暂无行情", symbol.get_untracked())))
                            },
                        )),
                )
            },
        ))
        .child(when(
            move || groups.active.get().is_some() && visible_symbols(state).is_empty(),
            || muted("本组暂无行情，可从全部自选或选股结果勾选加入。"),
        ))
}
fn visible_symbols(state: State) -> Vec<String> {
    state.watch_symbols.with(|symbols| {
        symbols
            .iter()
            .filter(|symbol| state.groups.includes(symbol))
            .cloned()
            .collect()
    })
}

fn visible(state: State) -> Vec<Quote> {
    state.watch.with(|part| match part {
        Part::Ready(list) => list
            .iter()
            .filter(|quote| state.groups.includes(&quote.symbol))
            .cloned()
            .collect(),
        _ => Vec::new(),
    })
}

pub(super) fn list(session: Session, state: State) -> impl IntoElement {
    let sort = crate::sorting::Sort(signal(Some(crate::sorting::Order {
        column: 4,
        descending: true,
    })));
    let rows = move || sort.apply(visible(state), |order, left, right| match order.column {
        0 => order.cmp(&left.name, &right.name),
        1 => order.cmp(&left.symbol, &right.symbol),
        2 => order.cmp(&left.price, &right.price),
        3 => order.cmp(&left.change_pct, &right.change_pct),
        _ => order.optional(
            state.auction.rank(&left.symbol).map(std::cmp::Reverse),
            state.auction.rank(&right.symbol).map(std::cmp::Reverse),
        ),
    });
    let header = view().flex_row().gap_2().items_center()
        .child(sort.heading(0, "名称", false))
        .child(sort.heading(1, "代码", false))
        .child(view().flex_1())
        .child(view().w(px(60.0)).items_end().child(sort.heading(2, "现价", true)))
        .child(view().w(px(58.0)).items_end().child(sort.heading(3, "涨跌幅", true)))
        .child(view().w(px(76.0)).items_end().child(sort.heading(4, "竞价强弱", true)));
    card(view().child(header).child(each(
        rows,
        |quote: &Quote| quote.symbol.clone(),
        move |quote, index| {
            view().child(when(move || index.get() > 0, divider)).child(
                view()
                    .flex_row()
                    .items_center()
                    .child(when(
                        move || state.groups.managing.get(),
                        move || check(state.groups.picks, quote.get_untracked().symbol),
                    ))
                    .child(view().flex_1().child(watch_row(session, state, quote))),
            )
        },
    )))
}
