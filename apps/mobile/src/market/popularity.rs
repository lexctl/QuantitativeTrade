mod desktop;
use super::radar::action;
use super::*;
use chrono::{NaiveDate, NaiveTime};
use crate::theme::segmented;
use quant_core::popularity::{Entry, Report, Study, Theme};

fn instrument(row: &Entry) -> Instrument {
    Instrument {
        symbol: row.symbol.clone(),
        name: row.name.clone(),
    }
}

type Selection = Option<(NaiveDate, Option<NaiveTime>)>;

#[derive(Clone, Copy)]
struct Panel {
    report: Signal<Report>,
    message: Signal<String>,
    selection: Signal<Selection>,
    section: Signal<usize>,
    filter: Signal<usize>,
    query: Signal<String>,
    playing: Signal<bool>,
    limit: Signal<usize>,
    refresh: Signal<bool>,
    automatic: Signal<bool>,
    seconds: Signal<u32>,
}
impl Panel {
    fn start(session: Session) -> Self {
        let panel = Self {
            report: signal(Report::default()),
            message: signal("正在读取人气榜…".into()),
            selection: signal(None),
            section: signal(0),
            filter: signal(0),
            query: signal(String::new()),
            playing: signal(false),
            limit: signal(30),
            refresh: signal(false),
            automatic: signal(true),
            seconds: signal(300),
        };
        spawn(async move {
            let mut loaded = None;
            let mut ticks = 0;
            while session.tab.get_untracked() == Tab::Popularity {
                let selected = panel.selection.get_untracked();
                if loaded != Some(selected)
                    || panel.refresh.get_untracked()
                    || (panel.automatic.get_untracked() && selected.is_none() && ticks >= 20)
                {
                    let manual = panel.refresh.get_untracked() && selected.is_none();
                    panel.refresh.set(false);
                    let mut path = "/market/popularity".to_owned();
                    if let Some((date, time)) = selected {
                        path.push_str(&format!("?date={date}"));
                        if let Some(time) = time {
                            path.push_str(&format!("&at={time}"));
                        }
                    }
                    let server = session.server.get();
                    let result = if manual {
                        server.post::<Report>(&path, serde_json::json!({})).await
                    } else {
                        server.get::<Report>(&path).await
                    };
                    if selected == panel.selection.get_untracked() {
                        match result {
                            Ok(data) => {
                                panel.message.set(if data.frame.is_none() {
                                    "等待服务端首次采集".into()
                                } else {
                                    String::new()
                                });
                                panel.report.set(data);
                            }
                            Err(error) => {
                                panel.message.set(format!("读取失败 · {error}"));
                                panel.playing.set(false);
                            }
                        }
                        loaded = Some(selected);
                        ticks = 0;
                        panel.seconds.set(300);
                    }
                }
                timer(Duration::from_millis(250)).await;
                ticks += 1;
                if ticks % 4 == 0 {
                    panel.seconds.set(300u32.saturating_sub(ticks / 4));
                }
                if panel.playing.get_untracked()
                    && ticks >= 4
                    && loaded == Some(panel.selection.get_untracked())
                {
                    panel.step(1);
                }
            }
        });
        panel
    }
    fn toggle_playback(self) {
        let play = !self.playing.get_untracked();
        if play
            && self.report.with_untracked(|data| {
                data.frame
                    .as_ref()
                    .is_some_and(|frame| data.times.last() == Some(&frame.time))
            })
        {
            self.step(isize::MIN);
        }
        self.playing.set(play);
    }
    fn step(self, offset: isize) {
        self.report.with_untracked(|data| {
            let Some(frame) = &data.frame else { return };
            let Ok(index) = data.times.binary_search(&frame.time) else {
                return;
            };
            if let Some(time) = data.times.get(index.saturating_add_signed(offset)) {
                self.selection.set(Some((frame.date, Some(*time))));
            } else {
                self.playing.set(false);
            }
        });
    }
    fn day(self, offset: isize) {
        self.playing.set(false);
        self.report.with_untracked(|data| {
            if let Some(frame) = &data.frame
                && let Some(index) = data.dates.iter().position(|date| *date == frame.date)
                && let Some(date) = data.dates.get(index.saturating_add_signed(offset))
            {
                self.selection.set(Some((*date, None)));
            }
        });
    }
    fn rows(self) -> Vec<Entry> {
        let section = self.section.get();
        let filter = self.filter.get();
        let query = self.query.get().trim().to_uppercase();
        self.report.with(|data| {
            let Some(frame) = &data.frame else {
                return Vec::new();
            };
            if section == 2 {
                return frame.feedback.clone();
            }
            if section == 4 {
                return frame.dropped.clone();
            }
            let mut rows: Vec<_> = frame
                .rows
                .iter()
                .filter(|row| {
                    let keep = match filter {
                        1 => row.surge(),
                        2 => row.dual(),
                        3 => row.gap().is_some(),
                        4 => row.signals.iter().any(|name| name == "低位异动"),
                        5 => !row.signals.is_empty(),
                        _ => true,
                    };
                    keep && (row.name.to_uppercase().contains(&query)
                        || row.symbol.to_uppercase().contains(&query)
                        || row
                            .themes
                            .iter()
                            .chain(&row.signals)
                            .any(|name| name.to_uppercase().contains(&query)))
                })
                .cloned()
                .collect();
            if filter == 1 {
                rows.sort_by_key(|row| std::cmp::Reverse(row.delta[1]));
            }
            if filter == 3 {
                rows.sort_by_key(|row| std::cmp::Reverse(row.gap()));
            }
            rows
        })
    }
}

fn controls(panel: Panel) -> impl IntoElement {
    card(
        view()
            .gap_2()
            .child(
                text(move || {
                    panel.report.with(|data| {
                        data.frame
                            .as_ref()
                            .map(|frame| {
                                format!(
                                    "{} {}  ·  {} 只  ·  双平台 {}",
                                    frame.date,
                                    frame.time.format("%H:%M"),
                                    frame.rows.len(),
                                    frame.rows.iter().filter(|row| row.dual()).count()
                                )
                            })
                            .unwrap_or_default()
                    })
                })
                .text_color(INK),
            )
            .child(muted(move || {
                panel.report.with(|data| {
                    let Some(frame) = &data.frame else {
                        return String::new();
                    };
                    if frame.preview {
                        return format!(
                            "榜单预览 · 行情 {} · 仅盘中快照参与回测",
                            frame.quote_date
                        );
                    }
                    let status = if panel.selection.get().is_some() {
                        "历史回放"
                    } else {
                        "最近采集"
                    };
                    format!(
                        "{status} · {} 帧 · 飙升 {} · 前20掉榜 {}",
                        data.times.len(),
                        frame.rows.iter().filter(|row| row.surge()).count(),
                        frame.dropped.len()
                    )
                })
            }))
            .child(when(
                move || !panel.message.get().is_empty(),
                move || muted(move || panel.message.get()),
            ))
            .child(when(
                move || panel.report.with(|data| !data.times.is_empty()),
                move || {
                    view()
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .child(action("前日", move || panel.day(1)))
                                .child(action("后日", move || panel.day(-1)))
                                .child(action("最新", move || {
                                    panel.playing.set(false);
                                    panel.selection.set(None);
                                })),
                        )
                        .child(
                            view()
                                .flex_row()
                                .justify_between()
                                .child(action("上一帧", move || {
                                    panel.playing.set(false);
                                    panel.step(-1);
                                }))
                                .child(
                                    button()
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
                                            .text_color(NAVY),
                                        ),
                                )
                                .child(action("下一帧", move || {
                                    panel.playing.set(false);
                                    panel.step(1);
                                })),
                        )
                },
            ))
            .child(segmented(
                &["人气榜", "题材", "反馈", "回测", "退潮"],
                move || panel.section.get(),
                move |index| {
                    panel.section.set(index);
                    panel.limit.set(30);
                },
            ))
            .child(when(
                move || panel.section.get() == 0,
                move || {
                    view()
                        .gap_2()
                        .child(segmented(
                            &["综合", "飙升", "共振", "分歧", "低位", "信号"],
                            move || panel.filter.get(),
                            move |index| {
                                panel.filter.set(index);
                                panel.limit.set(30);
                            },
                        ))
                        .child(field(
                            input()
                                .placeholder("代码、名称、题材或信号")
                                .value(move || panel.query.get())
                                .on_change(move |value: &str| {
                                    panel.query.set(value.into());
                                    panel.limit.set(30);
                                }),
                        ))
                        .child(muted(move || match panel.filter.get() {
                            1 => "15 分钟综合排名提升至少 50 名",
                            2 => "同花顺与东财同时在榜",
                            3 => "同花顺日榜与东财名次差，从大到小",
                            4 => "15 分钟升 ≥50 名，涨幅 <3%，量比 >2",
                            5 => "按综合排名展示本帧触发的信号",
                            _ => "同花顺小时 10% · 日榜 40% · 东财 40% · 雪球 10%",
                        }))
                },
            )),
    )
}

fn rank(value: Option<u16>) -> String {
    value
        .map(|rank| rank.to_string())
        .unwrap_or_else(|| "—".into())
}
fn row(
    session: Session,
    state: State,
    item: ReadSignal<Entry>,
    feedback: bool,
) -> impl IntoElement {
    let details = move || {
        item.with(|row| {
            if feedback {
                return row
                    .tape
                    .as_ref()
                    .and_then(|tape| tape.opening)
                    .map(|open| format!("开盘 {open:+.2}%"))
                    .unwrap_or_else(|| "开盘 —".to_owned());
            }
            let mut badges = row.signals.clone();
            if let Some(first) = row.first {
                badges.push(format!("首入前{first}"));
            }
            if row.reversal {
                badges.push("弱转强".into());
            }
            if let Some(tape) = &row.tape {
                if let Some(time) = tape.time {
                    badges.push(format!("行情 {time}"));
                }
                if tape.sealed {
                    badges.push("封板".into());
                } else if tape.broken {
                    badges.push("炸板".into());
                }
                if let Some(ratio) = tape.ratio {
                    badges.push(format!("量比 {ratio:.2}"));
                }
            }
            badges.join(" · ")
        })
    };
    view().gap_1().child(divider()).child(
        button()
            .py_2()
            .gap_1()
            .on_press(move || open(session, state, item.with(instrument)))
            .child(
                view()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        text(move || {
                            item.with(|row| format!("{}  {}  {}", row.rank, row.name, row.symbol))
                        })
                        .text_color(INK)
                        .text_size(px(15.)),
                    )
                    .child(
                        text(move || {
                            item.with(|row| {
                                row.tape
                                    .as_ref()
                                    .map(|tape| format!("{:+.2}%", tape.change))
                                    .unwrap_or_else(|| "—".into())
                            })
                        })
                        .text_color(move || {
                            paint(item.with(|row| {
                                row.tape
                                    .as_ref()
                                    .map(|tape| trend(tape.change))
                                    .unwrap_or(MUTED)
                            }))
                        }),
                    ),
            )
            .child(muted(move || {
                item.with(|row| {
                    format!(
                        "小时 {} · 日榜 {} · 东财 {} · 雪球 {} · {:.1} 分",
                        rank(row.hour),
                        rank(row.day),
                        rank(row.east),
                        rank(row.snow),
                        row.percent_score()
                    )
                })
            }))
            .child(when(
                move || !feedback,
                move || {
                    muted(move || {
                        item.with(|row| {
                            let [short, medium, long] = row.delta.map(|value| {
                                value
                                    .map(|gain| format!("{gain:+}"))
                                    .unwrap_or_else(|| "—".into())
                            });
                            format!(
                                "5/15/30分  {short} / {medium} / {long}  ·  连续 {} 帧",
                                row.streak
                            )
                        })
                    })
                },
            ))
            .child(when(
                move || !details().is_empty(),
                move || text(details).text_size(px(13.)).text_color(AMBER),
            ))
            .child(when(
                move || item.with(|row| !row.themes.is_empty()),
                move || muted(move || item.with(|row| row.themes.join(" · "))),
            )),
    )
}

fn sorted_studies(panel: Panel, sort: crate::sorting::Sort) -> Vec<Study> {
    let studies = panel.report.with(|data| data.studies.clone());
    let ratio = |study: &Study| (study.settled > 0).then(|| study.positive as f64 / study.settled as f64);
    sort.apply(studies, |order, left, right| match order.column {
        0 => order.cmp(&left.signal, &right.signal),
        1 => order.cmp(&left.count, &right.count),
        2 => order.cmp(&left.settled, &right.settled),
        3 => order.optional(ratio(left), ratio(right)),
        _ => order.optional((left.settled > 0).then_some(left.mean), (right.settled > 0).then_some(right.mean)),
    })
}

fn sorted_themes(panel: Panel, sort: crate::sorting::Sort) -> Vec<Theme> {
    let themes = panel.report.with(|data| {
        data.frame
            .as_ref()
            .map(|frame| frame.themes.clone())
            .unwrap_or_default()
    });
    sort.apply(themes, |order, left, right| match order.column {
        0 => order.cmp(&left.name, &right.name),
        1 => order.cmp(&left.heat, &right.heat),
        2 => order.cmp(&left.members, &right.members),
        3 => order.cmp(&left.dual, &right.dual),
        _ => order.cmp(&left.rising, &right.rising),
    })
}

fn sorted_entries(panel: Panel, sort: crate::sorting::Sort) -> Vec<Entry> {
    let opening = |row: &Entry| row.tape.as_ref()?.opening;
    sort.apply(panel.rows(), |order, left, right| match order.column {
        0 => order.cmp(&left.rank, &right.rank),
        1 => order.cmp(&left.symbol, &right.symbol),
        2 => order.cmp(&left.percent_score(), &right.percent_score()),
        3 => order.optional(left.tape.as_ref().map(|quote| quote.change), right.tape.as_ref().map(|quote| quote.change)),
        _ if panel.section.get() == 0 => (0..3)
            .map(|index| order.optional(left.delta[index], right.delta[index]))
            .find(|comparison| !comparison.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal),
        _ => order.optional(opening(left), opening(right)),
    })
}

fn stocks(panel: Panel, session: Session, state: State) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    card(
        view()
            .gap_2()
            .child(muted(move || {
                panel.report.with(|data| {
                    if panel.section.get() == 4 {
                        return "15 分钟前综合前 20 中已掉榜的股票 · 原名次与当前涨跌幅".into();
                    }
                    if panel.section.get() == 2 {
                        return data
                            .frame
                            .as_ref()
                            .and_then(|frame| frame.previous)
                            .map(|day| format!("{day} 末帧前 20 · 当日开盘及所选时点涨幅"))
                            .unwrap_or_else(|| "等待前一采集日榜单".into());
                    }
                    format!("{} 只 · 名次变化正数表示上升", panel.rows().len())
                })
            }))
            .child(when(move || panel.section.get() == 0, move || sort.headings(&[
                ("名次", false), ("代码", false), ("热度分", true), ("涨跌幅", true), ("名次变化", true),
            ])).otherwise(move || sort.headings(&[
                ("原名次", false), ("代码", false), ("原热度分", true), ("涨跌幅", true), ("开盘涨幅", true),
            ])))
            .child(each(
                move || {
                    sorted_entries(panel, sort)
                        .into_iter()
                        .take(panel.limit.get())
                        .collect::<Vec<_>>()
                },
                move |row: &Entry| (row.symbol.clone(), panel.section.get()),
                move |item, _| row(session, state, item, panel.section.get_untracked() != 0),
            ))
            .child(when(
                move || panel.rows().len() > panel.limit.get(),
                move || {
                    action("显示更多", move || {
                        panel.limit.set(panel.limit.get_untracked() + 30)
                    })
                },
            )),
    )
}

fn themes(panel: Panel) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    card(
        view()
            .gap_2()
            .child(heading("题材热度"))
            .child(sort.headings(&[("题材", false), ("热度分", true), ("上榜家数", true), ("跨平台", true), ("升温", true)]))
            .child(each(
                move || sorted_themes(panel, sort),
                |theme: &Theme| theme.name.clone(),
                move |item, _| {
                    button()
                        .py_2()
                        .gap_1()
                        .on_press(move || {
                            panel.query.set(item.with(|theme| theme.name.clone()));
                            panel.filter.set(0);
                            panel.section.set(0);
                            panel.limit.set(30);
                        })
                        .child(
                            text(move || {
                                item.with(|theme| {
                                    format!("{}   {:.1} 分", theme.name, theme.heat as f64 / 10.)
                                })
                            })
                            .text_color(INK),
                        )
                        .child(muted(move || {
                            item.with(|theme| {
                                format!(
                                    "上榜 {} · 双平台 {} · 升温 {}",
                                    theme.members, theme.dual, theme.rising
                                )
                            })
                        }))
                },
            )),
    )
}

fn studies(panel: Panel) -> impl IntoElement {
    let sort = crate::sorting::Sort::new();
    card(view().gap_2().child(heading("信号回测 · 30 分钟表现"))
        .child(muted("截至所选帧，最近 20 个采集日。每股每天每类信号取首次，按触发至 30 个交易分钟后的价格变化统计，缺价或跨日未结算。"))
        .child(when(move ||panel.report.with(|data|data.studies.is_empty()),||muted("等待盘中信号样本")))
    .child(sort.headings(&[("信号", false), ("触发", true), ("已结算", true), ("上涨占比", true), ("平均涨跌幅", true)]))
        .child(each(move || sorted_studies(panel, sort),|study:&Study|study.signal.clone(),move |item,_|view().gap_1().py_2()
            .child(text(move ||item.with(|study|format!("{} · 已结算 {}/{}",study.signal,study.settled,study.count))).text_color(INK))
            .child(muted(move ||item.with(|study|if study.settled==0 {"等待完整行情".into()} else {format!("上涨 {:.1}% · 平均涨跌 {:+.2}%",study.positive as f64*100./study.settled as f64,study.mean)})))))
    )
}

pub(super) fn page(session: Session, state: State) -> impl IntoElement {
    let panel = Panel::start(session);
    when(
        move || session.wide.get(),
        move || desktop::page(session, state, panel),
    )
    .otherwise(move || compact(session, state, panel))
}

fn compact(session: Session, state: State, panel: Panel) -> impl IntoElement {
    view()
        .flex_1()
        .child(theme::header(
            "人气雷达",
            theme::header_button("返回市场", state.idle, move || session.tab.set(Tab::Market)),
        ))
        .child(scroll().flex_1().child(
            view()
                .px_4()
                .py_3()
                .child(crate::home::columns(
                    session.wide,
                    controls(panel),
                    view()
                        .gap_2()
                        .child(when(
                            move || matches!(panel.section.get(), 0 | 2 | 4),
                            move || stocks(panel, session, state),
                        ))
                        .child(when(
                            move || panel.section.get() == 1,
                            move || themes(panel),
                        ))
                        .child(when(
                            move || panel.section.get() == 3,
                            move || studies(panel),
                        )),
                )),
        ))
}
