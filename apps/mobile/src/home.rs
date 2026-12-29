//! The signed-in app.

mod alerts;

use hc_ui::{INK, LINE, MINT, MUTED, icon, paint};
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
    Screener,
    Strategy,
    Review,
    Profile,
}

/// What the pages share. It outlives them: a page is made again each time its
/// tab is chosen, so state and tasks that must survive belong to the session.
#[derive(Clone, Copy)]
pub struct Session {
    pub alerts: alerts::State,
    pub server: Signal<Server>,
    pub health: Signal<Health>,
    pub tab: Signal<Tab>,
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
        self.symbol.set(Some(instrument));
        self.tab.set(Tab::Strategy);
    }

    pub fn sign_out(self) {
        self.login.connected.set(None);
    }
}

pub fn home(server: Server, health: Health, login: crate::Login) -> impl IntoElement {
    let session = Session {
        alerts: alerts::State::new(),
        server: signal(server),
        health: signal(health),
        tab: signal(Tab::Market),
        symbol: signal(None),
        login,
        owner: Owner::current(),
    };
    if session.health.get_untracked().minute_alerts {
        alerts::watch(session);
    }
    let market = market::State::new();
    let screener = screener::State::new();
    let strategy = strategy::State::new();
    let tab = session.tab;
    view()
        .flex_1()
        .child(alerts::banner(session))
        .child(when(move || session.health.with(|health|health.briefing), move || review::briefing::banner(session)))
        .child(
            view()
                .flex_1()
                .child(when(
                    move || tab.get() == Tab::Market,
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
        )
        .child(
            view()
                .flex_row()
                .border_t(px(1.0))
                .border_color(LINE)
                .child(tab_item(
                    tab,
                    Tab::Market,
                    "市场",
                    "tab-market",
                    icon::MARKET,
                ))
                .child(tab_item(
                    tab,
                    Tab::Screener,
                    "选股",
                    "tab-screener",
                    icon::SCREEN,
                ))
                .child(tab_item(
                    tab,
                    Tab::Strategy,
                    "策略",
                    "tab-strategy",
                    icon::STRATEGY,
                ))
                .child(tab_item(
                    tab,
                    Tab::Review,
                    "复盘",
                    "tab-review",
                    icon::REVIEW,
                ))
                .child(tab_item(
                    tab,
                    Tab::Profile,
                    "我的",
                    "tab-profile",
                    icon::PROFILE,
                )),
        )
        .text_color(INK)
}

fn tab_item(
    tab: Signal<Tab>,
    own: Tab,
    label: &'static str,
    id: &str,
    path: &str,
) -> impl IntoElement {
    let color = move || paint(if tab.get() == own { MINT } else { MUTED });
    button()
        .test_id(id)
        .flex_1()
        .h(px(56.0))
        .items_center()
        .justify_center()
        .gap(px(3.0))
        .on_press(move || tab.set(own))
        .child(icon::icon(path, 22.0, color))
        .child(text(label).text_size(px(12.0)).text_color(color))
}
