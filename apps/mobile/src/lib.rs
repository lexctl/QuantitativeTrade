mod home;
mod login;
mod market;
mod profile;
mod review;
mod screener;
pub mod server;
mod strategy;
mod theme;
mod sorting;

use hc_ui::{BACKGROUND, INK, field, muted, primary, title};
use nsh_base::input;
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;
use nsh_secure_storage::{SecureStorage, SecureStorageOptions};

use login::Login;

const ADDRESS_KEY: &str = "server.address";
const DISCONNECTED: &str = "未连接";

#[native_module("hcapp/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[component]
pub fn App() -> impl IntoElement {
    let mut options = SecureStorageOptions::default();
    let app_id = "com.hcapp.mobile";
    options.platform.windows.app_id = Some(app_id.to_owned());
    options.platform.ios.apple.account_name = app_id.to_owned();
    options.platform.android.storage_namespace = Some(app_id.to_owned());
    app_with_store(SecureStorage::new(options))
}

pub fn app_with_store(store: SecureStorage) -> impl IntoElement {
    let login = Login::new(store);
    let connected = login.connected;
    login.start();
    let content = move || {
        view().flex_1().bg(BACKGROUND).text_color(INK).child(
            view().flex_1().p_safe_area().child(
                when(
                    move || connected.with(Option::is_some),
                    move || {
                        connected
                            .get()
                            .map(|(server, health)| home::home(server, health, login))
                    },
                )
                .otherwise(move || connect(login)),
            ),
        )
    };
    let window = app_window().id("main").title("QuantitativeTrade");
    #[cfg(target_os = "windows")]
    let window = window.default_mode(nsh_core::desktop::WindowMode::Maximized);
    #[cfg(all(target_os = "windows", debug_assertions))]
    let window = window.title(move || {
        if connected.with(Option::is_some) {
            "QuantitativeTrade · 已连接".to_owned()
        } else {
            "QuantitativeTrade".to_owned()
        }
    });
    window.content(content)
}

#[cfg(all(target_os = "windows", debug_assertions))]
fn local_settings() -> Result<(String, String), String> {
    use std::{env, fs, path::PathBuf};

    let data = env::var_os("HC_DATA")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data"));
    let config = fs::read(data.join("config.json")).map_err(|_| "请先启动本机服务")?;
    let config: serde_json::Value =
        serde_json::from_slice(&config).map_err(|_| "本机配置格式错误")?;
    let port = match config.get("port") {
        Some(port) => port
            .as_u64()
            .and_then(|value| u16::try_from(value).ok())
            .ok_or("本机端口错误")?,
        None => 8787,
    };
    let token = env::var("HC_TOKEN")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| fs::read_to_string(data.join("token.txt")).ok())
        .ok_or("无法读取本机令牌")?;
    Ok((format!("http://127.0.0.1:{port}"), token))
}

fn connect(login: Login) -> impl IntoElement {
    let address = login.address;
    let token = signal(String::new());
    let submit = move || login.submit(address.get(), token.get());
    view()
        .flex_1()
        .w_full()
        .max_w(px(460.0))
        .self_center()
        .justify_center()
        .p_5()
        .gap_4()
        .child(title("QuantitativeTrade"))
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
        .child(when(
            move || login.has_saved_token(),
            || muted("已保存此地址的令牌，留空即可重连。"),
        ))
        .child(primary("连接", login.busy, submit))
        .child(muted(move || SharedString::from(login.status.get())))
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
