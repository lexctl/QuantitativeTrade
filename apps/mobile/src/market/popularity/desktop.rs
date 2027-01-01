mod concepts;
mod replay;
use super::*;
use nsh_core::color::rgb;
use std::cmp::Ordering;

use crate::theme::{
    self, BACKGROUND as PAPER, CARD as WHITE, FALL as DOWN, GOLD, INK as TITLE, LINE as EDGE,
    MUTED as GREY, RISE as UP, trend as direction,
};

const TABS: [&str; 8] = [
    "综合热度榜",
    "多榜共振",
    "榜单分歧",
    "概念板块",
    "分榜明细",
    "异动信号",
    "回放与回测",
    "说明",
];
const HEADERS: [&str; 9] = [
    "#",
    "代码 / 名称",
    "热度分",
    "上榜数",
    "最佳",
    "均位",
    "共识度",
    "涨跌幅",
    "概念",
];
const SOURCES: [&str; 4] = ["同花顺 1 小时", "同花顺 24 小时", "东方财富", "雪球"];
const FILTERS: [&str; 6] = ["全部", "涨停", "上涨", "下跌", "多榜共振", "冷榜高涨幅"];

#[derive(Clone, Copy)]
struct Board {
    panel: Panel,
    tab: Signal<usize>,
    filter: Signal<usize>,
    sort: Signal<(usize, bool)>,
    expanded: Signal<String>,
    width: Signal<f32>,
    notice: Signal<String>,
    source: Signal<usize>,
}
fn compare(left: &Entry, right: &Entry, column: usize) -> Ordering {
    match column {
        0 => left.rank.cmp(&right.rank),
        1 => left.symbol.cmp(&right.symbol),
        2 => left.percent_score().total_cmp(&right.percent_score()),
        3 => left
            .coverage()
            .cmp(&right.coverage())
            .then(left.consensus().cmp(&right.consensus())),
        5 => left.average().total_cmp(&right.average()),
        _ => left.themes.cmp(&right.themes),
    }
}
fn best(row: &Entry) -> Option<u16> {
    row.ranks().into_iter().flatten().min()
}
fn change(row: &Entry) -> String {
    row.change()
        .map(|value| format!("{value:+.2}%"))
        .unwrap_or_else(|| "—".into())
}
fn label(row: &Entry) -> &'static str {
    match &row.tape {
        Some(tape) if tape.sealed => "涨停",
        Some(tape) if tape.down => "跌停",
        _ => "",
    }
}
impl Board {
    fn choose(self, tab: usize) {
        self.tab.set(tab);
        self.filter.set(0);
        self.expanded.set(String::new());
        self.notice.set(String::new());
        self.panel.query.set(String::new());
        self.sort.set(match tab {
            1 => (3, true),
            2 => (6, false),
            4 => (0, false),
            _ => (2, true),
        });
        if tab == 6 {
            self.panel.section.set(3);
        } else {
            self.panel.playing.set(false);
        }
    }
    fn rows(self) -> Vec<Entry> {
        let tab = self.tab.get();
        let source = self.source.get();
        let filter = self.filter.get();
        let query = self.panel.query.get().trim().to_uppercase();
        let (column, descending) = self.sort.get();
        let mut rows = self.panel.report.with(|data| {
            let Some(frame) = &data.frame else {
                return vec![];
            };
            let threshold = if frame.rows.iter().any(|row| row.snow.is_some()) {
                3
            } else {
                2
            };
            frame
                .rows
                .iter()
                .filter(|row| {
                    let visible = match tab {
                        1 => row.coverage() >= threshold,
                        4 => row.ranks()[source].is_some(),
                        2 => row.coverage() >= 2,
                        5 => !row.signals.is_empty(),
                        _ => true,
                    };
                    let matched = match filter {
                        1 => label(row) == "涨停",
                        2 => row.change().is_some_and(|change| change > 0.),
                        3 => row.change().is_some_and(|change| change < 0.),
                        4 => row.coverage() >= threshold,
                        5 => row.coverage() == 1 && row.change().is_some_and(|change| change > 0.),
                        _ => true,
                    };
                    visible
                        && matched
                        && (query.is_empty()
                            || row.symbol.to_uppercase().contains(&query)
                            || row.name.to_uppercase().contains(&query)
                            || row
                                .themes
                                .iter()
                                .chain(&row.signals)
                                .any(|name| name.to_uppercase().contains(&query)))
                })
                .cloned()
                .collect::<Vec<_>>()
        });
        if tab == 4 {
            for row in &mut rows {
                row.rank = row.ranks()[source].unwrap_or_default();
            }
        }
        rows.sort_by(|left, right| {
            let order = crate::sorting::Order { column, descending };
            match column {
                4 => order.optional(best(left), best(right)),
                6 => order.optional(left.consensus(), right.consensus()),
                7 => order.optional(left.change(), right.change()),
                _ => {
                    let comparison = compare(left, right, column);
                    if descending { comparison.reverse() } else { comparison }
                }
            }
        });
        rows
    }
    fn stamp(self) -> String {
        self.panel.report.with(|data| {
            let Some(frame) = &data.frame else {
                return String::new();
            };
            let snow = frame.rows.iter().filter(|row| row.snow.is_some()).count();
            let sample = if snow == 0 {
                "雪球缺数".to_owned()
            } else {
                format!("雪球 {snow} 只")
            };
            let mode = if frame.preview {
                format!("预览 · 行情 {}", frame.quote_date)
            } else if self.panel.selection.get().is_some() {
                "历史回放".into()
            } else {
                "采集".into()
            };
            format!(
                "{mode}  {} {}  ·  {sample}",
                frame.date,
                frame.time.format("%H:%M")
            )
        })
    }
}

fn header(board: Board) -> impl IntoElement {
    let panel = board.panel;
    let actions = view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(when(
            move || board.width.get() > 1040.,
            || text("同花顺  ·  东方财富  ·  雪球").text_size(px(12.)).text_color(theme::HEADER_TEXT),
        ))
        .child(theme::header_button("刷新", signal(false), move || {
            panel.playing.set(false);
            panel.selection.set(None);
            panel.message.set("正在刷新…".into());
            panel.refresh.set(true);
        }))
        .child(
            button()
                .h(px(30.))
                .px_3()
                .rounded(px(6.))
                .bg(GOLD)
                .justify_center()
                .on_press(move || panel.automatic.set(!panel.automatic.get_untracked()))
                .child(
                    text(move || {
                        let seconds = panel.seconds.get();
                        if panel.selection.get().is_some() {
                            "回放中".into()
                        } else if panel.automatic.get() {
                            format!("自动刷新 · {:02}:{:02}", seconds / 60, seconds % 60)
                        } else {
                            "自动刷新已暂停".into()
                        }
                    })
                    .text_color(TITLE)
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(12.)),
                ),
        )
        .child(text(move || board.stamp()).text_color(theme::HEADER_TEXT).text_size(px(12.)));
    view()
        .child(theme::header("A股人气榜多源汇总", actions))
        .child(theme::tabs(&TABS, board.tab, move |index| board.choose(index)))
}

fn stats(panel: Panel) -> impl IntoElement {
    let values = computed(move || {
        panel.report.with(|report| {
            let rows = report
                .frame
                .as_ref()
                .map(|frame| frame.rows.as_slice())
                .unwrap_or_default();
            let changes: Vec<_> = rows.iter().filter_map(Entry::change).collect();
            let up = changes.iter().filter(|change| **change > 0.).count();
            let down = changes.iter().filter(|change| **change < 0.).count();
            let mean =
                changes.iter().sum::<f64>() / changes.len().max(1) as f64;
            let has_snow = rows.iter().any(|row| row.snow.is_some());
            let lists = if has_snow { 4 } else { 3 };
            [
                (
                    rows.len().to_string(),
                    format!("{} 个榜单合并去重", if has_snow { 4 } else { 3 }),
                    TITLE,
                ),
                (
                    rows
                        .iter()
                        .filter(|row| label(row)=="涨停")
                        .count()
                        .to_string(),
                    "涨停价封买".into(),
                    UP,
                ),
                (
                    rows
                        .iter()
                        .filter(|row| label(row)=="跌停")
                        .count()
                        .to_string(),
                    "跌停价封卖".into(),
                    DOWN,
                ),
                (
                    format!("{up} / {down}"),
                    format!("平盘 {} 只", changes.len() - up - down),
                    TITLE,
                ),
                (
                    if changes.is_empty() {
                        "—".into()
                    } else {
                        format!("{mean:+.2}%")
                    },
                    "有报价样本".into(),
                    direction(mean),
                ),
                (
                    rows.iter()
                        .filter(|row| row.coverage() == lists)
                        .count()
                        .to_string(),
                    format!("{lists} 榜全部上榜"),
                    TITLE,
                ),
                (
                    rows.iter()
                        .filter(|row| row.coverage() >= lists - 1)
                        .count()
                        .to_string(),
                    format!("≥ {} 个榜单", lists - 1),
                    TITLE,
                ),
            ]
        })
    });
    let mut stats = view().flex_row().gap_2();
    for (index, title) in [
        "覆盖标的",
        "涨停家数",
        "跌停家数",
        "上涨 / 下跌",
        "平均涨幅",
        "全榜覆盖",
        "多榜共振",
    ]
    .into_iter()
    .enumerate()
    {
        stats = stats.child(
            view()
                .flex_1()
                .bg(WHITE)
                .rounded(px(9.))
                .border_1()
                .border_color(EDGE)
                .p_2()
                .gap_1()
                .child(text(title).text_color(GREY).text_size(px(12.)))
                .child(
                    text(move || values.with(|stats| stats[index].0.clone()))
                        .text_color(move || paint(values.with(|stats| stats[index].2)))
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(21.)),
                )
                .child(
                    text(move || values.with(|stats| stats[index].1.clone()))
                        .text_size(px(11.))
                        .text_color(GREY),
                ),
        );
    }
    stats
}

fn tools(board: Board) -> impl IntoElement {
    let mut tools = view().flex_row().items_center().gap_2().child(
        view()
            .flex_1()
            .rounded(px(7.))
            .border_1()
            .border_color(EDGE)
            .px_2()
            .justify_center()
            .h(px(36.))
            .bg(WHITE)
            .text_color(TITLE)
            .child(
                input()
                    .placeholder("搜索代码 / 名称 / 概念…")
                    .value(move || board.panel.query.get())
                    .on_change(move |value: &str| board.panel.query.set(value.into())),
            ),
    );
    for (index, label) in FILTERS.into_iter().enumerate() {
        tools = tools.child(
            button()
                .px_2()
                .h(px(32.))
                .justify_center()
                .rounded(px(6.))
                .bg(move || {
                    paint(if board.filter.get() == index {
                        NAVY
                    } else {
                        WHITE
                    })
                })
                .on_press(move || {
                    board.filter.set(index);
                    if index == 5 {
                        board.sort.set((7, true));
                    }
                })
                .child(text(label).text_size(px(13.)).text_color(move || {
                    paint(if board.filter.get() == index {
                        WHITE
                    } else {
                        GREY
                    })
                })),
        );
    }
    tools
        .child(
            button()
                .px_2()
                .h(px(32.))
                .justify_center()
                .rounded(px(6.))
                .bg(WHITE)
                .on_press(move || {
                    let result = export(&board.rows());
                    board
                        .notice
                        .set(result.unwrap_or_else(|error| format!("导出失败 · {error}")));
                })
                .child(text("导出 CSV").text_color(NAVY).text_size(px(13.))),
        )
        .child(
            text(move || format!("共 {} 只", board.rows().len()))
                .text_color(GREY)
                .text_size(px(12.)),
        )
}

fn export_path() -> std::io::Result<std::path::PathBuf> {
    let directory = std::env::var_os("USERPROFILE")
        .map(std::path::PathBuf::from)
        .map(|path| path.join("Downloads"))
        .filter(|path| path.is_dir())
        .unwrap_or(std::env::current_dir()?);
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    Ok(directory.join(format!("人气榜-{stamp}.csv")))
}
fn csv_field(value: &str) -> String {
    let prefix = if value.starts_with(['=', '+', '-', '@']) {
        "'"
    } else {
        ""
    };
    format!("\"{prefix}{}\"", value.replace('"', "\"\""))
}
fn export(rows: &[Entry]) -> std::io::Result<String> {
    use std::io::Write;
    let path = export_path()?;
    let mut file = std::fs::File::create_new(&path)?;
    writeln!(
        file,
        "\u{feff}排名,代码,名称,热度分,小时榜,日榜,东财,雪球,涨跌幅,概念"
    )?;
    for row in rows {
        let [hour, day, east, snow] = row.ranks().map(rank);
        writeln!(
            file,
            "{},{},{},{:.1},{hour},{day},{east},{snow},{},{}",
            row.rank,
            row.symbol,
            csv_field(&row.name),
            row.percent_score(),
            change(row),
            csv_field(&row.themes.join(" · "))
        )?;
    }
    Ok(format!("已导出至 {}", path.display()))
}

fn cell(board: Board, index: usize, content: impl IntoElement) -> impl IntoElement {
    view()
        .style_with(move |style| {
            let available = (board.width.get() - 54.).max(704.);
            let extra = (available - 704.).max(0.);
            if index == 8 {
                return style.flex_1();
            }
            let width = [32., 174., 104., 70., 52., 52., 62., 77.][index]
                + extra * [0.03, 0.22, 0.09, 0.07, 0.07, 0.07, 0.06, 0.07][index];
            let style = style.w(px(width));
            if index == 1 {
                style
            } else {
                style.items_center()
            }
        })
        .justify_center()
        .child(content)
}
fn headings(board: Board) -> impl IntoElement {
    let mut line = view()
        .flex_row()
        .items_center()
        .px_2()
        .h(px(37.))
        .bg(rgb(0xf8fafd))
        .border_b_1()
        .border_color(EDGE);
    for (index, name) in HEADERS.into_iter().enumerate() {
        line = line.child(cell(
            board,
            index,
            button()
                .h(px(35.))
                .justify_center()
                .on_press(move || {
                    let (current, descending) = board.sort.get_untracked();
                    board.sort.set((
                        index,
                        if current == index {
                            !descending
                        } else {
                            matches!(index, 2 | 3 | 6 | 7)
                        },
                    ));
                })
                .child(
                    text(move || {
                        let (current, descending) = board.sort.get();
                        let arrow = if current != index {
                            "↕"
                        } else if descending {
                            "▼"
                        } else {
                            "▲"
                        };
                        format!("{name} {arrow}")
                    })
                    .text_size(px(12.))
                    .text_color(NAVY)
                    .font_weight(FontWeight::BOLD),
                ),
        ));
    }
    line
}
fn details(item: ReadSignal<Entry>, session: Session, state: State) -> impl IntoElement {
    let mut ranks = view().flex_row().items_center().gap_3();
    for (index, name) in SOURCES.into_iter().enumerate() {
        ranks = ranks.child(
            view().flex_1().child(
                text(move || item.with(|row| format!("{name}   {}", rank(row.ranks()[index]))))
                    .text_size(px(13.))
                    .text_color(NAVY)
                    .font_weight(FontWeight::BOLD),
            ),
        );
    }
    view()
        .gap_2()
        .px_4()
        .py_3()
        .bg(rgb(0xf1f6fd))
        .child(ranks)
        .child(
            text(move || {
                item.with(|row| {
                    let prices = ["东财", "雪球", "腾讯"]
                        .into_iter()
                        .zip(row.changes)
                        .filter_map(|(name, value)| Some(format!("{name} {:+.2}%", value?)))
                        .collect::<Vec<_>>()
                        .join("    ");
                    let interval = row
                        .range()
                        .map(|(low, _, high)| format!("{low:+.2}% 至 {high:+.2}%"))
                        .unwrap_or_else(|| "—".into());
                    format!(
                        "{prices}     区间 {interval}    {}    {}    {}",
                        row.tape.as_ref().and_then(|tape|tape.time).map(|time|format!("行情 {time}")).unwrap_or_default(),
                        row.tags.join(" · "),
                        row.themes.join(" · ")
                    )
                })
            })
            .text_size(px(13.))
            .text_color(GREY),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(move || {
                        item.with(|row| {
                            let deltas = row
                                .delta
                                .map(|gain| {
                                    gain.map_or_else(
                                        || "—".to_owned(),
                                        |value| format!("{value:+}"),
                                    )
                                })
                                .join(" / ");
                            format!(
                                "5 / 15 / 30 分钟排名变化   {deltas}     {}",
                                row.signals.join(" · ")
                            )
                        })
                    })
                    .text_color(GREY)
                    .text_size(px(12.)),
                )
                .child(
                    button()
                        .on_press(move || open(session, state, item.with(instrument)))
                        .child(text("查看行情  ›").text_color(NAVY).text_size(px(13.))),
                ),
        )
}

fn ranking_press(
    board: Board,
    item: ReadSignal<Entry>,
    session: Session,
) -> impl Fn(&PressEvent) {
    move |event| {
        if event.clicks == 2 {
            board.expanded.set(String::new());
            open(session, session.market, item.with(instrument));
        } else {
            let symbol = item.with_untracked(|row| row.symbol.clone());
            board.expanded.set(if board.expanded.get_untracked() == symbol {
                String::new()
            } else {
                symbol
            });
        }
    }
}

fn stock(
    board: Board,
    item: ReadSignal<Entry>,
    session: Session,
    state: State,
) -> impl IntoElement {
    let expanded = move || board.expanded.get() == item.with(|row| row.symbol.clone());
    let mut dots = view().flex_row().gap(px(3.)).items_center();
    for index in 0..4 {
        dots = dots.child(view().w(px(6.)).h(px(6.)).rounded(px(2.)).bg(move || {
            paint(if item.with(|row| row.ranks()[index].is_some()) {
                rgb(0xec623d)
            } else {
                EDGE
            })
        }));
    }
    let number = move |column: usize| {
        text(move || {
            item.with(|row| match column {
                4 => rank(best(row)),
                5 => format!("{:.1}", row.average()),
                _ => rank(row.consensus()),
            })
        })
        .text_color(TITLE)
        .text_size(px(13.))
    };
    let line = view()
        .role(AccessibilityRole::Button)
        .flex_row()
        .h(px(37.))
        .items_center()
        .px_2()
        .bg(move || paint(if expanded() { rgb(0xe1ecfc) } else { WHITE }))
        .on_press(ranking_press(board, item, session))
        .child(cell(
            board,
            0,
            text(move || item.with(|row| row.rank.to_string()))
                .text_size(px(13.))
                .font_weight(FontWeight::BOLD)
                .text_color(move || {
                    paint(if item.with(|row| row.rank <= 3) {
                        rgb(0xbd681f)
                    } else {
                        GREY
                    })
                }),
        ))
        .child(cell(
            board,
            1,
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text(move || item.with(|row| row.symbol.to_uppercase()))
                        .text_size(px(11.))
                        .text_color(GREY),
                )
                .child(
                    text(move || item.with(|row| row.name.clone()))
                        .text_size(px(13.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(TITLE),
                )
                .child(when(
                    move || item.with(|row| !label(row).is_empty()),
                    move || {
                        let up = move || item.with(|row| label(row) == "涨停");
                        view()
                            .px_1()
                            .rounded(px(4.))
                            .bg(move || paint(if up() { rgb(0xffebed) } else { rgb(0xddf7ea) }))
                            .child(
                                text(move || item.with(label))
                                    .text_size(px(11.))
                                    .text_color(move || paint(if up() { UP } else { DOWN })),
                            )
                    },
                )),
        ))
        .child(cell(
            board,
            2,
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    view().w(px(50.)).h(px(6.)).rounded(px(3.)).bg(EDGE).child(
                        view()
                            .h(px(6.))
                            .rounded(px(3.))
                            .bg(rgb(0xf58a23))
                            .style_with(move |style| {
                                style.w(px(item.with(|row| row.percent_score()) as f32 * 0.5))
                            }),
                    ),
                )
                .child(
                    text(move || item.with(|row| format!("{:.1}", row.percent_score())))
                        .text_color(rgb(0xa64d18))
                        .text_size(px(13.))
                        .font_weight(FontWeight::BOLD)
                        .w(px(38.)),
                ),
        ))
        .child(cell(
            board,
            3,
            dots.child(
                text(move || item.with(|row| row.coverage().to_string()))
                    .text_size(px(13.))
                    .text_color(TITLE),
            ),
        ))
        .child(cell(board, 4, number(4)))
        .child(cell(board, 5, number(5)))
        .child(cell(board, 6, number(6)))
        .child(cell(
            board,
            7,
            text(move || item.with(change))
                .text_size(px(13.))
                .font_weight(FontWeight::BOLD)
                .text_color(move || {
                    paint(item.with(|row| direction(row.change().unwrap_or_default())))
                }),
        ))
        .child(cell(
            board,
            8,
            text(move || {
                item.with(|row| {
                    let value = if board.tab.get() == 5 {
                        row.signals.join(" · ")
                    } else {
                        row.themes.join(" · ")
                    };
                    let limit = ((board.width.get() - 680.).max(70.) / 13.) as usize;
                    if value.chars().count() > limit {
                        format!(
                            "{}…",
                            value
                                .chars()
                                .take(limit.saturating_sub(1))
                                .collect::<String>()
                        )
                    } else {
                        value
                    }
                })
            })
            .text_size(px(12.))
            .text_color(GREY),
        ));
    view()
        .border_b_1()
        .border_color(EDGE)
        .child(line)
        .child(when(expanded, move || details(item, session, state)))
}
fn table(board: Board, session: Session, state: State) -> impl IntoElement {
    let items = computed(move || board.rows());
    view().flex_1().gap_2().child(tools(board))
        .child(when(move ||board.tab.get()==4,move ||{
            let mut selectors=view().flex_row().gap_2();
            for (index,source) in SOURCES.into_iter().enumerate(){
                selectors=selectors.child(button().px_3().py_2().rounded(px(6.)).bg(move ||paint(if board.source.get()==index{NAVY}else{WHITE}))
                    .on_press(move ||{board.source.set(index);board.sort.set((0,false));board.expanded.set(String::new());})
                    .child(text(move ||board.panel.report.with(|data|{
                        let count=data.frame.as_ref().map_or(0,|frame|frame.rows.iter().filter(|row|row.ranks()[index].is_some()).count());
                        format!("{source} ({count})")
                    })).text_size(px(13.)).text_color(move ||paint(if board.source.get()==index{WHITE}else{NAVY}))));
            }
            selectors
        }))
        .child(view().flex_1().border_1().border_color(EDGE).rounded(px(9.)).bg(WHITE).child(headings(board))
            .child(when(move ||items.with(|rows|rows.is_empty()),||view().p_4().child(text("当前条件下暂无股票").text_color(GREY))))
            .child(scroll().flex_1().child(view().child(each(move ||items.get(),|row:&Entry|row.symbol.clone(),move |item,_|stock(board,item,session,state))))))
        .child(text("点击表头排序  ·  点击股票展开详情     上榜点阵依次为同花顺小时、同花顺日榜、东财、雪球").text_size(px(12.)).text_color(GREY))
}
fn members(board: Board) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    scroll().flex_1().child(
        view()
            .bg(WHITE)
            .rounded(px(8.))
            .p_3()
            .gap_2()
            .child(
                text("概念板块     点击查看成分股")
                    .text_color(NAVY)
                    .font_weight(FontWeight::BOLD),
            )
            .child(sort.headings(&[("题材", false), ("热度分", true), ("上榜家数", true), ("跨平台", true), ("升温", true)]))
            .child(each(
                move || sorted_themes(board.panel, sort),
                |theme: &Theme| theme.name.clone(),
                move |item, _| {
                    button()
                        .h(px(36.))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .on_press(move || {
                            board.choose(0);
                            board.panel.query.set(item.with(|theme| theme.name.clone()));
                        })
                        .child(
                            text(move || item.with(|theme| theme.name.clone())).text_color(TITLE),
                        )
                        .child(
                            text(move || {
                                item.with(|theme| {
                                    format!(
                                        "上榜 {}     跨平台 {}     升温 {}     热度 {:.1}",
                                        theme.members,
                                        theme.dual,
                                        theme.rising,
                                        theme.heat as f64 / 10.
                                    )
                                })
                            })
                            .text_color(GREY),
                        )
                },
            )),
    )
}
fn help(panel: Panel) -> impl IntoElement {
    let mut info = view().bg(WHITE).p_4().rounded(px(9.)).gap_3().child(
        text("数据来源与指标口径")
            .font_weight(FontWeight::BOLD)
            .text_color(NAVY),
    );
    for (index, source) in SOURCES.into_iter().enumerate() {
        info = info.child(
            text(move || {
                panel.report.with(|report| {
                    let count = report.frame.as_ref().map_or(0, |frame| {
                        frame
                            .rows
                            .iter()
                            .filter(|row| row.ranks()[index].is_some())
                            .count()
                    });
                    format!(
                        "{source}     {count} 只     权重 {}%",
                        [10, 40, 40, 10][index]
                    )
                })
            })
            .text_color(TITLE),
        );
    }
    for line in [
        "雪球仅作前 8 名情绪样本。缺失榜单按缺数展示，空心点表示该榜暂无名次。",
        "热度分按各榜权重乘以 [1 −（名次 − 1）÷ 榜长] 求和，按本帧最高分归一至 100。",
        "共识度 = 100 ÷（1 + 各榜名次标准差 ÷ 7）。单榜缺少对照，显示为横线。",
        "涨跌幅优先使用共享报价，缺报价时取多源中位数。涨跌停按行情源限价和买卖一档确认。",
        "多榜共振要求四榜中至少上三榜，三榜时至少上两榜。分歧按名次标准差降序排列。",
        "榜单按 5 分钟采样，行情每 5 秒读取共享报价。手动刷新重新采集源站，预览数据不进入回测。",
    ] {
        info = info.child(text(line).text_color(GREY).text_size(px(14.)));
    }
    scroll().flex_1().child(info)
}
pub(super) fn page(session: Session, state: State, panel: Panel) -> impl IntoElement {
    let board = Board {
        panel,
        tab: signal(0),
        filter: signal(0),
        sort: signal((2, true)),
        expanded: signal(String::new()),
        width: signal(1000.),
        notice: signal(String::new()),
        source: signal(0),
    };
    view()
        .flex_1()
        .bg(PAPER)
        .on_layout(move |bounds: &Bounds<Points>| board.width.set(bounds.size.width.0))
        .child(header(board))
        .child(
            view()
                .flex_1()
                .px_4()
                .py_3()
                .gap_3()
                .child(stats(panel))
                .child(when(
                    move || !panel.message.get().is_empty() || !board.notice.get().is_empty(),
                    move || {
                        text(move || format!("{}{}", panel.message.get(), board.notice.get()))
                            .text_size(px(13.))
                            .text_color(NAVY)
                    },
                ))
                .child(when(
                    move || matches!(board.tab.get(), 0 | 1 | 2 | 4 | 5),
                    move || table(board, session, state),
                ))
                .child(when(
                    move || board.tab.get() == 3,
                    move || concepts::page(board),
                ))
                .child(when(
                    move || board.tab.get() == 6,
                    move || replay::page(board, session, state),
                ))
                .child(when(move || board.tab.get() == 7, move || help(panel))),
        )
}
