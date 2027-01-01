//! The signed-in app.

mod alerts;

use hc_ui::{CARD, INK, LINE, MINT, MINT_DIM, MUTED, icon, paint};
use nsh_base::button;
use nsh_core::{element::Owner, prelude::*};

use crate::{
    market, profile, review, screener,
    server::{Health, Instrument, Server},
    strategy,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Market,
    Monitor,
    Popularity,
    Screener,
    Strategy,
    Review,
    Profile,
}

/// What the pages share. It outlives them: a page is made again each time its
/// tab is chosen, so state and tasks that must survive belong to the session.
#[derive(Clone, Copy)]
pub struct Session {
    pub market: market::State,
    pub alerts: alerts::State,
    pub server: Signal<Server>,
    pub health: Signal<Health>,
    pub tab: Signal<Tab>,
    pub wide: Signal<bool>,
    /// What strategies are written for.
    pub symbol: Signal<Option<Instrument>>,
    pub login: crate::Login,
    owner: Owner,
}

impl Session {
    /// Runs one piece of work at a time and shows how it went; an empty
    /// outcome shows nothing. It goes on when the user changes tabs.
    pub fn act(
        self,
        busy: Signal<bool>,
        message: Signal<String>,
        doing: &str,
        work: impl Future<Output = Result<String, String>> + 'static,
    ) {
        self.owner.run(|| crate::act(busy, message, doing, work));
    }

    /// Goes to the strategy page to write one for `instrument`.
    pub fn write_strategy(self, instrument: Instrument) {
        self.market.close_detail();
        self.symbol.set(Some(instrument));
        self.tab.set(Tab::Strategy);
    }

    pub fn sign_out(self) {
        self.login.connected.set(None);
    }
}

pub fn home(server: Server, health: Health, login: crate::Login) -> impl IntoElement {
    let market = market::State::new();
    let session = Session {
        market,
        alerts: alerts::State::new(),
        server: signal(server),
        health: signal(health),
        tab: signal(Tab::Market),
        wide: signal(false),
        symbol: signal(None),
        login,
        owner: Owner::current(),
    };
    if session.health.get_untracked().minute_alerts {
        alerts::watch(session);
    }
    let screener = screener::State::new();
    let strategy = strategy::State::new();
    let tab = session.tab;
    let wide = session.wide;
    let content = view()
        .flex_1()
        .bg(crate::theme::BACKGROUND)
        .text_color(crate::theme::INK)
        .child(alerts::banner(session))
        .child(when(
            move || session.health.with(|health| health.briefing),
            move || review::briefing::banner(session),
        ))
        .child(market::with_detail(
            session,
            view()
                .flex_1()
                .child(when(
                    move || matches!(tab.get(), Tab::Market | Tab::Monitor | Tab::Popularity),
                    move || market::page(session, market),
                ))
                .child(when(
                    move || tab.get() == Tab::Screener,
                    move || screener::page(session, market, screener),
                ))
                .child(when(
                    move || tab.get() == Tab::Strategy,
                    move || strategy::page(session, strategy),
                ))
                .child(when(
                    move || tab.get() == Tab::Review,
                    move || review::page(session),
                ))
                .child(when(
                    move || tab.get() == Tab::Profile,
                    move || profile::page(session),
                )),
        ));
    view()
        .flex_1()
        .text_color(INK)
        .on_layout(move |frame: &Bounds<Points>| {
            wide.set(frame.size.width.0 >= 960.0 && frame.size.height.0 >= 380.0);
        })
        .style_with(move |style| {
            if wide.get() {
                style.flex_row_reverse()
            } else {
                style
            }
        })
        .child(content)
        .child(
            when(move || wide.get(), move || navigation(tab, market, true))
                .otherwise(move || navigation(tab, market, false)),
        )
}

fn navigation(tab: Signal<Tab>, market: market::State, sidebar: bool) -> impl IntoElement {
    let mut nav = if sidebar {
        view()
            .w(px(184.0))
            .bg(CARD)
            .border_r_1()
            .border_color(LINE)
            .px_3()
            .pt_5()
            .gap_2()
            .child(
                text("QuantitativeTrade")
                    .text_size(px(17.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(MINT)
                    .self_center()
                    .mb_4(),
            )
    } else {
        view().flex_row().border_t_1().border_color(LINE)
    };
    for (own, label, id, path) in [
        (Tab::Market, "市场", "tab-market", icon::MARKET),
        (Tab::Monitor, "市场监控", "tab-monitor", icon::DATA),
        (Tab::Popularity, "人气雷达", "tab-popularity", icon::RADAR),
        (Tab::Screener, "选股", "tab-screener", icon::SCREEN),
        (Tab::Strategy, "策略", "tab-strategy", icon::STRATEGY),
        (Tab::Review, "复盘", "tab-review", icon::REVIEW),
        (Tab::Profile, "我的", "tab-profile", icon::PROFILE),
    ] {
        if !sidebar && matches!(own, Tab::Monitor | Tab::Popularity) {
            continue;
        }
        let selected = move || tab.get() == own
            || (!sidebar && own == Tab::Market && matches!(tab.get(), Tab::Monitor | Tab::Popularity));
        let color = move || paint(if selected() { MINT } else { MUTED });
        let item = if sidebar {
            button()
                .flex_row()
                .h(px(46.0))
                .px_4()
                .gap_3()
                .rounded(px(10.0))
                .bg(move || paint(if selected() { MINT_DIM } else { CARD }))
        } else {
            button().flex_1().h(px(56.0)).justify_center().gap(px(3.0))
        };
        nav = nav.child(
            item.test_id(id)
                .items_center()
                .on_press(move || {
                    market.close_detail();
                    tab.set(own);
                })
                .child(icon::icon(path, 22.0, color))
                .child(
                    text(label)
                        .text_size(px(if sidebar { 16.0 } else { 12.0 }))
                        .text_color(color),
                ),
        );
    }
    nav
}

pub fn columns(
    wide: Signal<bool>,
    left: impl IntoElement,
    right: impl IntoElement,
) -> impl IntoElement {
    let column =
        move || view().style_with(move |style| if wide.get() { style.flex_1() } else { style });
    view()
        .gap_3()
        .style_with(move |style| {
            if wide.get() {
                style.flex_row().items_start()
            } else {
                style
            }
        })
        .child(column().child(left))
        .child(column().child(right))
}
