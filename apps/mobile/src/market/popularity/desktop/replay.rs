use super::*;
use crate::sorting::Sort;

fn choices(labels: &'static [&'static str], selected: Signal<usize>) -> impl IntoElement {
    let mut group = view().flex_row().gap_2();
    for (index, label) in labels.iter().enumerate() {
        group =
            group.child(
                button()
                    .px_3()
                    .h(px(32.))
                    .justify_center()
                    .rounded(px(6.))
                    .bg(move || paint(if selected.get() == index { NAVY } else { WHITE }))
                    .on_press(move || selected.set(index))
                    .child(text(*label).text_size(px(13.)).text_color(move || {
                        paint(if selected.get() == index { WHITE } else { GREY })
                    })),
            );
    }
    group
}

fn control(label: &'static str, press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .px_2()
        .h(px(30.))
        .rounded(px(6.))
        .bg(WHITE)
        .justify_center()
        .on_press(move || press())
        .child(text(label).text_size(px(13.)).text_color(NAVY))
}

fn timeline(panel: Panel) -> impl IntoElement {
    view()
        .flex_row()
        .gap_2()
        .items_center()
        .child(control("前日", move || panel.day(1)))
        .child(control("后日", move || panel.day(-1)))
        .child(control("上一帧", move || {
            panel.playing.set(false);
            panel.step(-1);
        }))
        .child(
            button()
                .px_3()
                .h(px(30.))
                .bg(NAVY)
                .rounded(px(6.))
                .justify_center()
                .on_press(move || panel.toggle_playback())
                .child(
                    text(move || {
                        if panel.playing.get() {
                            "暂停"
                        } else {
                            "播放"
                        }
                    })
                    .text_color(WHITE)
                    .text_size(px(13.)),
                ),
        )
        .child(control("下一帧", move || {
            panel.playing.set(false);
            panel.step(1);
        }))
        .child(control("最新", move || {
            panel.playing.set(false);
            panel.selection.set(None);
        }))
}

fn columns(sort: Sort, labels: &'static [&'static str]) -> impl IntoElement {
    let mut header = view()
        .flex_row()
        .items_center()
        .h(px(37.))
        .px_4()
        .bg(rgb(0xf8fafd))
        .border_b_1()
        .border_color(EDGE);
    for (index, &label) in labels.iter().enumerate() {
        let descending = !matches!(label, "信号类型" | "名次" | "原名次" | "代码 / 名称" | "题材");
        header = header.child(view().flex_1().child(sort.heading(index, label, descending)));
    }
    header
}
fn empty(message: &'static str) -> impl IntoElement {
    view()
        .items_center()
        .py_5()
        .child(text(message).text_size(px(14.)).text_color(GREY))
}
fn studies(panel: Panel) -> impl IntoElement {
    let sort = Sort::new();
    let rows = move || sorted_studies(panel, sort);
    view().flex_1()
        .child(view().px_4().py_3().gap_1()
            .child(text("信号回测 · 30 分钟表现").font_weight(FontWeight::BOLD).text_color(TITLE).text_size(px(16.)))
            .child(text("统计截至所选帧的最近 20 个采集日。每股每天每类信号只计首次，缺价或跨日的样本暂不结算。")
                .text_color(GREY).text_size(px(13.))))
        .child(columns(sort, &["信号类型","触发次数","已结算","上涨占比","平均涨跌幅"]))
        .child(scroll().flex_1().child(view()
            .child(when(move ||panel.report.with(|data|data.studies.is_empty()),||empty("等待盘中信号样本")))
            .child(each(rows,|study:&Study|study.signal.clone(),move |item,_|{
                view().flex_row().items_center().px_4().h(px(40.)).border_b_1().border_color(EDGE)
                    .child(text(move ||item.with(|study|study.signal.clone())).text_color(TITLE).text_size(px(14.)).flex_1())
                    .child(text(move ||item.with(|study|study.count.to_string())).text_color(TITLE).text_size(px(14.)).flex_1())
                    .child(text(move ||item.with(|study|study.settled.to_string())).text_color(TITLE).text_size(px(14.)).flex_1())
                    .child(text(move ||item.with(|study|if study.settled==0 {"—".into()}else{format!("{:.1}%",100.*study.positive as f64/study.settled as f64)})).text_color(TITLE).text_size(px(14.)).flex_1())
                    .child(text(move ||item.with(|study|if study.settled==0 {"—".into()}else{format!("{:+.2}%",study.mean)})).text_color(move ||paint(item.with(|study|direction(study.mean)))).text_size(px(14.)).flex_1())
            }))))
}

fn topics(panel: Panel) -> impl IntoElement {
    let sort = Sort::new();
    let items = computed(move || sorted_themes(panel, sort));
    view()
        .flex_1()
        .child(columns(sort, &[
            "题材",
            "热度分",
            "上榜家数",
            "跨平台",
            "15 分钟升温",
        ]))
        .child(
            scroll().flex_1().child(
                view()
                    .child(when(
                        move || items.with(|rows| rows.is_empty()),
                        || empty("当前快照暂无题材"),
                    ))
                    .child(each(
                        move || items.get(),
                        |theme: &Theme| theme.name.clone(),
                        move |item, _| {
                            button()
                                .flex_row()
                                .px_4()
                                .items_center()
                                .h(px(38.))
                                .border_b_1()
                                .border_color(EDGE)
                                .on_press(move || {
                                    panel.query.set(item.with(|theme| theme.name.clone()));
                                    panel.filter.set(0);
                                    panel.section.set(0);
                                })
                                .child(
                                    text(move || item.with(|theme| theme.name.clone()))
                                        .text_size(px(13.))
                                        .text_color(NAVY)
                                        .flex_1(),
                                )
                                .child(
                                    text(move || {
                                        item.with(|theme| format!("{:.1}", theme.heat as f64 / 10.))
                                    })
                                    .text_size(px(13.))
                                    .text_color(TITLE)
                                    .flex_1(),
                                )
                                .child(
                                    text(move || item.with(|theme| theme.members.to_string()))
                                        .text_size(px(13.))
                                        .text_color(TITLE)
                                        .flex_1(),
                                )
                                .child(
                                    text(move || item.with(|theme| theme.dual.to_string()))
                                        .text_size(px(13.))
                                        .text_color(TITLE)
                                        .flex_1(),
                                )
                                .child(
                                    text(move || item.with(|theme| theme.rising.to_string()))
                                        .text_size(px(13.))
                                        .text_color(TITLE)
                                        .flex_1(),
                                )
                        },
                    )),
            ),
        )
}

fn snapshots(board: Board, session: Session, state: State) -> impl IntoElement {
    let panel = board.panel;
    let sort = Sort::new();
    let rows = computed(move || sorted_entries(panel, sort));
    view()
        .flex_1()
        .child(when(
            move || panel.section.get() == 0,
            move || {
                view()
                    .flex_row()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .items_center()
                    .child(choices(
                        &["综合", "飙升", "共振", "分歧", "低位", "信号"],
                        panel.filter,
                    ))
                    .child(
                        view()
                            .flex_1()
                            .h(px(34.))
                            .border_1()
                            .border_color(EDGE)
                            .rounded(px(6.))
                            .text_color(TITLE)
                            .px_2()
                            .justify_center()
                            .child(
                                input()
                                    .placeholder("代码、名称、题材或信号")
                                    .value(move || panel.query.get())
                                    .on_change(move |value: &str| panel.query.set(value.into())),
                            ),
                    )
            },
        ))
        .child(when(
            move || panel.section.get() != 0,
            move || {
                view().px_4().py_2().child(
                    text(move || {
                        if panel.section.get() == 4 {
                            return "15 分钟前前 20 名中已掉榜的股票 · 原名次与所选时点行情".into();
                        }
                        panel.report.with(|data| {
                            data.frame
                                .as_ref()
                                .and_then(|frame| frame.previous)
                                .map(|day| format!("{day} 末帧前 20 · 当日开盘及所选时点涨幅"))
                                .unwrap_or_else(|| "等待前一采集日榜单".into())
                        })
                    })
                    .text_size(px(13.))
                    .text_color(GREY),
                )
            },
        ))
        .child(
            when(
                move || panel.section.get() == 0,
                move || {
                    columns(sort, &[
                        "名次",
                        "代码 / 名称",
                        "热度分",
                        "涨跌幅",
                        "5 / 15 / 30 分钟名次变化",
                    ])
                },
            )
            .otherwise(move || columns(sort, &["原名次", "代码 / 名称", "原热度分", "涨跌幅", "开盘涨跌幅"])),
        )
        .child(
            scroll().flex_1().child(
                view()
                    .child(when(
                        move || rows.with(|items| items.is_empty()),
                        || empty("当前条件下暂无股票"),
                    ))
                    .child(each(
                        move || rows.get(),
                        move |row: &Entry| (panel.section.get(), row.symbol.clone()),
                        move |item, _| {
                            let expanded =
                                move || item.with(|row| row.symbol == board.expanded.get());
                            view()
                                .border_b_1()
                                .border_color(EDGE)
                                .child(
                                    view()
                                        .role(AccessibilityRole::Button)
                                        .flex_row()
                                        .px_4()
                                        .h(px(38.))
                                        .items_center()
                                        .bg(move || {
                                            paint(if expanded() { rgb(0xe1ecfc) } else { WHITE })
                                        })
                                        .on_press(ranking_press(board, item, session))
                                        .child(
                                            text(move || item.with(|row| row.rank.to_string()))
                                                .text_size(px(13.))
                                                .text_color(GREY)
                                                .flex_1(),
                                        )
                                        .child(
                                            text(move || {
                                                item.with(|row| {
                                                    format!(
                                                        "{}  {}",
                                                        row.symbol.to_uppercase(),
                                                        row.name
                                                    )
                                                })
                                            })
                                            .text_size(px(13.))
                                            .text_color(TITLE)
                                            .flex_1(),
                                        )
                                        .child(
                                            text(move || {
                                                item.with(|row| {
                                                    format!("{:.1}", row.percent_score())
                                                })
                                            })
                                            .text_size(px(13.))
                                            .text_color(rgb(0xa64d18))
                                            .flex_1(),
                                        )
                                        .child(
                                            text(move || {
                                                item.with(|row| {
                                                    row.tape.as_ref().map_or_else(
                                                        || "—".into(),
                                                        |quote| format!("{:+.2}%", quote.change),
                                                    )
                                                })
                                            })
                                            .text_color(move || {
                                                paint(item.with(|row| {
                                                    row.tape.as_ref().map_or(GREY, |quote| {
                                                        direction(quote.change)
                                                    })
                                                }))
                                            })
                                            .text_size(px(13.))
                                            .flex_1(),
                                        )
                                        .child(
                                            text(move || {
                                                item.with(|row| {
                                                    if panel.section.get() != 0 {
                                                        return row
                                                            .tape
                                                            .as_ref()
                                                            .and_then(|quote| quote.opening)
                                                            .map_or_else(
                                                                || "—".into(),
                                                                |value| format!("{value:+.2}%"),
                                                            );
                                                    }
                                                    row.delta
                                                        .map(|gain| {
                                                            gain.map_or_else(
                                                                || "—".into(),
                                                                |value| format!("{value:+}"),
                                                            )
                                                        })
                                                        .join(" / ")
                                                })
                                            })
                                            .text_size(px(13.))
                                            .text_color(GREY)
                                            .flex_1(),
                                        ),
                                )
                                .child(when(expanded, move || details(item, session, state)))
                        },
                    )),
            ),
        )
}

pub(super) fn page(board: Board, session: Session, state: State) -> impl IntoElement {
    let panel = board.panel;
    view()
        .flex_1()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(choices(
                    &["人气榜", "题材", "反馈", "回测", "退潮"],
                    panel.section,
                ))
                .child(view().flex_1())
                .child(
                    when(
                        move || panel.report.with(|data| !data.times.is_empty()),
                        move || timeline(panel),
                    )
                    .otherwise(|| {
                        text("仅盘中快照参与回测")
                            .text_size(px(13.))
                            .text_color(GREY)
                    }),
                ),
        )
        .child(
            view()
                .flex_1()
                .bg(WHITE)
                .border_1()
                .border_color(EDGE)
                .rounded(px(9.))
                .child(when(
                    move || panel.section.get() == 3,
                    move || studies(panel),
                ))
                .child(when(
                    move || panel.section.get() == 1,
                    move || topics(panel),
                ))
                .child(when(
                    move || matches!(panel.section.get(), 0 | 2 | 4),
                    move || snapshots(board, session, state),
                )),
        )
}
