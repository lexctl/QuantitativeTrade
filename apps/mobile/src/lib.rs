mod home;
mod market;
mod profile;
mod screener;
pub mod server;
mod strategy;

use hc_ui::{BACKGROUND, INK, field, muted, primary, title};
use nsh_base::input;
use nsh_core::element::desktop::window as app_window;
use nsh_core::{prelude::*, storage::Storage};

use crate::server::{Health, Server};

const ADDRESS_KEY: &str = "server.address";
const DISCONNECTED: &str = "未连接";

#[native_module("hcapp/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[component]
pub fn App() -> impl IntoElement {
    let connected = signal(None::<(Server, Health)>);
    // Here and not in `connect`, which is gone once it has succeeded.
    let status = signal(DISCONNECTED.to_owned());
    let busy = signal(false);
    let content = move || {
        view().flex_1().bg(BACKGROUND).text_color(INK).child(
            view().flex_1().p_safe_area().child(
                when(
                    move || connected.with(Option::is_some),
                    move || {
                        connected
                            .get()
                            .map(|(server, health)| home::home(server, health, connected))
                    },
                )
                .otherwise(move || connect(connected, status, busy)),
            ),
        )
    };
    app_window().id("main").title("HcApp").content(content)
}

fn connect(
    connected: Signal<Option<(Server, Health)>>,
    status: Signal<String>,
    busy: Signal<bool>,
) -> impl IntoElement {
    let address = signal(Storage::get_item(ADDRESS_KEY).unwrap_or_default());
    // Kept in memory only: NSH storage is a plain file.
    let token = signal(String::new());
    let submit = move || {
        act(busy, status, "连接中…", async move {
            let used = address.get();
            let server = Server::new(&used, &token.get())?;
            let health = server.health().await?;
            if let Err(error) = Storage::set_item(ADDRESS_KEY, used) {
                log::warn!("address not saved: {error}");
            }
            connected.set(Some((server, health)));
            // What shows after signing out.
            Ok(DISCONNECTED.to_owned())
        });
    };
    view()
        .flex_1()
        .justify_center()
        .p_5()
        .gap_4()
        .child(title("HcApp"))
        .child(muted("连接你的量化服务"))
        .child(field(
            input()
                .test_id("address")
                .placeholder("https://服务器地址")
                .auto_capitalize(AutoCapitalize::None)
                .auto_correct(false)
                .value(move || address.get())
                .on_change(move |text: &str| address.set(text.to_owned())),
        ))
        .child(field(
            input()
                .test_id("token")
                .placeholder("访问令牌")
                .masked(true)
                .value(move || token.get())
                .on_change(move |text: &str| token.set(text.to_owned())),
        ))
        .child(primary("连接", busy, submit))
        .child(muted(move || SharedString::from(status.get())))
}

/// Runs one piece of work at a time and shows how it went. The signals must
/// outlive the caller's owner.
fn act(
    busy: Signal<bool>,
    message: Signal<String>,
    doing: &str,
    work: impl Future<Output = Result<String, String>> + 'static,
) {
    if busy.get() {
        return;
    }
    busy.set(true);
    message.set(doing.to_owned());
    spawn(async move {
        let outcome = work.await.unwrap_or_else(|error| error);
        message.set(outcome);
        busy.set(false);
    });
}
