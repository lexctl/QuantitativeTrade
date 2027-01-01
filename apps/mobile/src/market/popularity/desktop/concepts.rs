use super::*;
use quant_core::popularity::Plate;
use std::io::Write;

#[derive(Clone, PartialEq)]
struct Ranked {
    plate: Plate,
    gain_rank: Option<usize>,
    strength: f32,
}
impl Ranked {
    fn change(&self) -> String {
        self.plate
            .change
            .map_or_else(|| "—".into(), |value| format!("{value:+.2}%"))
    }
    fn tag(&self) -> &str {
        self.plate
            .hot_tag
            .as_deref()
            .filter(|tag| !tag.is_empty())
            .or(self.plate.tag.as_deref())
            .unwrap_or("—")
    }
}
fn ranked(mut plates: Vec<Plate>, query: &str, filter: usize, sort: (usize, bool)) -> Vec<Ranked> {
    plates.sort_by(|left, right| {
        right
            .change
            .partial_cmp(&left.change)
            .unwrap_or(Ordering::Equal)
            .then(left.order.cmp(&right.order))
    });
    let max_abs = plates
        .iter()
        .filter_map(|plate| plate.change)
        .map(f64::abs)
        .fold(f64::EPSILON, f64::max);
    let query = query.trim().to_uppercase();
    let mut rows = plates
        .into_iter()
        .enumerate()
        .filter(|(_, plate)| {
            let keep = match filter {
                1 => plate.change.is_some_and(|value| value > 0.),
                2 => plate.change.is_some_and(|value| value < 0.),
                _ => true,
            };
            keep && plate.name.to_uppercase().contains(&query)
        })
        .map(|(index, plate)| Ranked {
            gain_rank: plate.change.map(|_| index + 1),
            strength: (plate.change.unwrap_or_default().abs() / max_abs) as f32,
            plate,
        })
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        if matches!(sort.0, 2 | 4) && left.plate.change.is_some() != right.plate.change.is_some() {
            return left
                .plate
                .change
                .is_none()
                .cmp(&right.plate.change.is_none());
        }
        let order = match sort.0 {
            1 => left.plate.name.cmp(&right.plate.name),
            2 => left
                .plate
                .change
                .partial_cmp(&right.plate.change)
                .unwrap_or(Ordering::Equal),
            3 => left.tag().cmp(right.tag()),
            4 => left.strength.total_cmp(&right.strength),
            _ => left.plate.order.cmp(&right.plate.order),
        };
        if sort.1 { order.reverse() } else { order }
    });
    rows
}
fn export_plates(rows: &[Ranked]) -> std::io::Result<String> {
    let path = export_path()?;
    let mut file = std::fs::File::create_new(&path)?;
    writeln!(file, "\u{feff}热榜名次,概念板块,板块涨幅,热度标记,涨幅排名")?;
    for row in rows {
        writeln!(
            file,
            "{},{},{},{},{}",
            row.plate.order,
            csv_field(&row.plate.name),
            row.change(),
            csv_field(row.tag()),
            row.gain_rank
                .map_or_else(String::new, |rank| rank.to_string())
        )?;
    }
    Ok(format!("已导出至 {}", path.display()))
}
fn heading(sort: Signal<(usize, bool)>) -> impl IntoElement {
    let mut header = view()
        .flex_row()
        .h(px(37.))
        .px_4()
        .bg(rgb(0xf8fafd))
        .border_b_1()
        .border_color(EDGE);
    for (index, name) in ["热榜名次", "概念板块", "板块涨幅", "热度标记", "强度"]
        .into_iter()
        .enumerate()
    {
        header = header.child(
            button()
                .flex_1()
                .justify_center()
                .on_press(move || {
                    let (column, desc) = sort.get_untracked();
                    sort.set((
                        index,
                        if column == index {
                            !desc
                        } else {
                            matches!(index, 2 | 4)
                        },
                    ));
                })
                .child(
                    text(move || {
                        let (column, desc) = sort.get();
                        let arrow = if column != index {
                            "↕"
                        } else if desc {
                            "▼"
                        } else {
                            "▲"
                        };
                        format!("{name} {arrow}")
                    })
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(NAVY),
                ),
        );
    }
    header
}
fn row(board: Board, item: ReadSignal<Ranked>) -> impl IntoElement {
    let bar_width = move || (board.width.get() * 0.2 - 100.).clamp(40., 128.);
    button()
        .flex_row()
        .items_center()
        .px_4()
        .h(px(38.))
        .border_b_1()
        .border_color(EDGE)
        .on_press(move || {
            board.choose(0);
            board
                .panel
                .query
                .set(item.with(|row| row.plate.name.clone()));
        })
        .child(
            text(move || item.with(|row| row.plate.order.to_string()))
                .flex_1()
                .font_weight(FontWeight::BOLD)
                .text_size(px(13.))
                .text_color(move || {
                    paint(if item.with(|row| row.plate.order <= 3) {
                        rgb(0xbd681f)
                    } else {
                        GREY
                    })
                }),
        )
        .child(
            text(move || item.with(|row| row.plate.name.clone()))
                .flex_1()
                .text_size(px(14.))
                .text_color(TITLE)
                .font_weight(FontWeight::BOLD),
        )
        .child(
            text(move || item.with(Ranked::change))
                .flex_1()
                .text_size(px(14.))
                .font_weight(FontWeight::BOLD)
                .text_color(move || {
                    paint(item.with(|row| direction(row.plate.change.unwrap_or_default())))
                }),
        )
        .child(
            view().flex_1().items_start().child(
                view()
                    .bg(rgb(0xfff4e0))
                    .rounded(px(5.))
                    .px_2()
                    .py_1()
                    .child(
                        text(move || item.with(|row| row.tag().to_owned()))
                            .text_size(px(12.))
                            .text_color(rgb(0xa26409)),
                    ),
            ),
        )
        .child(
            view()
                .flex_1()
                .flex_row()
                .gap_2()
                .items_center()
                .child(
                    view()
                        .style_with(move |style| style.w(px(bar_width())))
                        .h(px(6.))
                        .rounded(px(3.))
                        .bg(EDGE)
                        .child(
                            view()
                                .h(px(6.))
                                .rounded(px(3.))
                                .bg(rgb(0xf58a23))
                                .style_with(move |style| {
                                    style.w(px(bar_width() * item.with(|row| row.strength)))
                                }),
                        ),
                )
                .child(
                    text(move || {
                        item.with(|row| {
                            row.gain_rank
                                .map_or_else(|| "—".to_owned(), |rank| format!("涨幅第 {rank}"))
                        })
                    })
                    .text_size(px(12.))
                    .text_color(GREY),
                ),
        )
}
pub(super) fn page(board: Board) -> impl IntoElement {
    let sort = signal((0usize, false));
    let filter = signal(0usize);
    let query = signal(String::new());
    let show_members = signal(false);
    let items = computed(move || {
        let plates = board.panel.report.with(|report| {
            report
                .frame
                .as_ref()
                .map(|frame| frame.plates.clone())
                .unwrap_or_default()
        });
        ranked(plates, &query.get(), filter.get(), sort.get())
    });
    let toolbar = move || {
        let mut tools = view().flex_row().gap_2().items_center().flex_1().child(
            view()
                .flex_1()
                .h(px(36.))
                .px_2()
                .justify_center()
                .bg(WHITE)
                .border_1()
                .border_color(EDGE)
                .rounded(px(7.))
                .text_color(TITLE)
                .child(
                    input()
                        .placeholder("搜索概念板块…")
                        .value(move || query.get())
                        .on_change(move |value: &str| query.set(value.to_owned())),
                ),
        );
        for (index, label) in ["全部", "上涨", "下跌"].into_iter().enumerate() {
            tools = tools.child(
                button()
                    .h(px(32.))
                    .px_3()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(move || paint(if filter.get() == index { NAVY } else { WHITE }))
                    .on_press(move || filter.set(index))
                    .child(text(label).text_size(px(13.)).text_color(move || {
                        paint(if filter.get() == index { WHITE } else { GREY })
                    })),
            );
        }
        tools
            .child(
                button()
                    .px_3()
                    .h(px(32.))
                    .justify_center()
                    .rounded(px(6.))
                    .bg(WHITE)
                    .on_press(move || {
                        let message = items
                            .with(|rows| export_plates(rows))
                            .unwrap_or_else(|err| format!("导出失败 · {err}"));
                        board.notice.set(message);
                    })
                    .child(text("导出 CSV").text_size(px(13.)).text_color(NAVY)),
            )
            .child(
                text(move || items.with(|rows| format!("共 {} 个板块", rows.len())))
                    .text_color(GREY)
                    .text_size(px(12.)),
            )
    };
    view()
        .flex_1()
        .gap_2()
        .child(
            view()
                .flex_row()
                .gap_2()
                .items_center()
                .child(when(move || !show_members.get(), toolbar))
                .child(
                    button()
                        .h(px(32.))
                        .px_3()
                        .justify_center()
                        .rounded(px(6.))
                        .bg(WHITE)
                        .on_press(move || show_members.set(!show_members.get_untracked()))
                        .child(
                            text(move || {
                                if show_members.get() {
                                    "返回概念热榜"
                                } else {
                                    "成分股统计"
                                }
                            })
                            .text_color(NAVY)
                            .text_size(px(13.)),
                        ),
                ),
        )
        .child(
            when(move || show_members.get(), move || members(board)).otherwise(move || {
                view()
                    .flex_1()
                    .bg(WHITE)
                    .rounded(px(9.))
                    .border_1()
                    .border_color(EDGE)
                    .child(heading(sort))
                    .child(when(
                        move || items.with(|rows| rows.is_empty()),
                        || {
                            view()
                                .p_4()
                                .child(text("当前条件下暂无板块").text_color(GREY))
                        },
                    ))
                    .child(scroll().flex_1().child(view().child(each(
                        move || items.get(),
                        |row: &Ranked| row.plate.order,
                        move |item, _| row(board, item),
                    ))))
                    .child(
                        view().px_4().py_2().child(
                            text("同花顺概念热榜 · 条长按涨跌幅绝对值计算，涨幅排名按完整热榜计算")
                                .text_size(px(12.))
                                .text_color(GREY),
                        ),
                    )
            }),
        )
}
