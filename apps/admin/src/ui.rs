//! The admin window: service status and actions, configuration, the access
//! token and the recent server log.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use hc_ai::Protocol;
use hc_ui::{
    AMBER, BACKGROUND, INK, LINE, MINT, MUTED, RISE, card, field, heading, muted, paint, primary,
    row, secondary, title,
};
use nsh_base::{button, input};
use nsh_core::color::Rgba;
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

use crate::{
    api::{self, Health, Info},
    config::{self, Config},
    system::{Host, System},
};

mod research;
mod analysis_scope;
mod analysis_prompt;

/// How often the running server is checked, and how often while a start is
/// settling.
const POLL: Duration = Duration::from_secs(2);
const FAST_POLL: Duration = Duration::from_millis(400);
/// The timer's step; each step only checks whether a poll is due.
const TICK: Duration = Duration::from_millis(250);
const LOG_LINES: usize = 11;
const LOG_FONT: &str = "Consolas, 'Microsoft YaHei', monospace";

#[derive(Clone, PartialEq)]
enum Status {
    Checking,
    Stopped,
    Starting,
    /// `info` is `None` when the server answers but not to our token.
    Running {
        info: Option<Info>,
    },
    NotResponding,
}

impl Status {
    fn label(&self) -> &'static str {
        match self {
            Status::Checking => "检测中…",
            Status::Stopped => "已停止",
            Status::Starting => "启动中…",
            Status::Running { .. } => "运行中",
            Status::NotResponding => "无响应",
        }
    }

    fn color(&self) -> Rgba {
        match self {
            Status::Checking | Status::Stopped => MUTED,
            Status::Starting => AMBER,
            Status::Running { .. } => MINT,
            Status::NotResponding => RISE,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Info,
    Good,
    Warn,
    Error,
}

impl Tone {
    fn color(self) -> Rgba {
        match self {
            Tone::Info => MUTED,
            Tone::Good => MINT,
            Tone::Warn => AMBER,
            Tone::Error => RISE,
        }
    }
}

/// A one-line message under a card: how the last action went.
#[derive(Clone, PartialEq)]
struct Note {
    text: String,
    tone: Tone,
}

impl Default for Note {
    fn default() -> Self {
        Self {
            text: String::new(),
            tone: Tone::Info,
        }
    }
}

impl Note {
    fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }

    fn info(text: impl Into<String>) -> Self {
        Self::new(Tone::Info, text)
    }

    fn good(text: impl Into<String>) -> Self {
        Self::new(Tone::Good, text)
    }

    fn warn(text: impl Into<String>) -> Self {
        Self::new(Tone::Warn, text)
    }

    fn error(text: impl Into<String>) -> Self {
        Self::new(Tone::Error, text)
    }
}

/// Everything the window shows. All signals are made by the root component so
/// they outlive any task or timer that writes them.
#[derive(Clone)]
struct State {
    research: research::Research,
    system: Arc<dyn System>,
    status: Signal<Status>,
    pid: Signal<Option<u32>>,
    /// The port the running server listens on; differs from the configured
    /// port while a port change waits for a restart.
    live_port: Signal<u16>,
    /// The config as it is on disk. Its key is never displayed.
    saved: Signal<Config>,
    port: Signal<String>,
    ai_url: Signal<String>,
    ai_model: Signal<String>,
    protocol: Signal<Protocol>,
    models: Signal<Vec<String>>,
    key_input: Signal<String>,
    key_editing: Signal<bool>,
    config_note: Signal<Note>,
    key_note: Signal<Note>,
    ai_note: Signal<Note>,
    token: Signal<Option<String>>,
    confirm_token: Signal<bool>,
    token_note: Signal<Note>,
    log: Signal<Vec<String>>,
    log_note: Signal<Note>,
    notice: Signal<Note>,
    needs_restart: Signal<bool>,
    model_checked: Signal<bool>,
    busy: Signal<bool>,
    start_off: Signal<bool>,
    stop_off: Signal<bool>,
    restart_off: Signal<bool>,
    inflight: Signal<bool>,
    last_poll: Signal<Option<Instant>>,
    starting_until: Signal<Option<Instant>>,
}

impl State {
    fn new(system: Arc<dyn System>) -> Self {
        Self {
            research: research::Research::new(),
            system,
            status: signal(Status::Checking),
            pid: signal(None),
            live_port: signal(config::DEFAULT_PORT),
            saved: signal(Config::default()),
            port: signal(config::DEFAULT_PORT.to_string()),
            ai_url: signal(String::new()),
            ai_model: signal(String::new()),
            protocol: signal(Protocol::default()),
            models: signal(Vec::new()),
            key_input: signal(String::new()),
            key_editing: signal(false),
            config_note: signal(Note::default()),
            key_note: signal(Note::default()),
            ai_note: signal(Note::default()),
            token: signal(None),
            confirm_token: signal(false),
            token_note: signal(Note::default()),
            log: signal(Vec::new()),
            log_note: signal(Note::default()),
            notice: signal(Note::default()),
            needs_restart: signal(false),
            model_checked: signal(false),
            busy: signal(false),
            start_off: signal(true),
            stop_off: signal(true),
            restart_off: signal(true),
            inflight: signal(false),
            last_poll: signal(None),
            starting_until: signal(None),
        }
    }
}

#[component]
pub fn App() -> impl IntoElement {
    let system: Arc<dyn System> = match engine_context::<Arc<dyn System>>() {
        Some(shared) => (*shared).clone(),
        None => Arc::new(Host::new()),
    };
    let st = State::new(system);
    load(st.clone());
    let ticker = st.clone();
    set_interval(TICK, move || tick(ticker.clone()));
    let content = move || {
        let research = st.research;
        let body = when(
            move || research.active.get(),
            move || research::page(research),
        )
        .otherwise({
            let st = st.clone();
            move || {
                view()
                    .flex_row()
                    .items_start()
                    .gap(px(16.0))
                    .child(
                        view()
                            .flex_1()
                            .gap(px(16.0))
                            .child(status_card(&st))
                            .child(tick_card(&st))
                            .child(analysis_scope::panel(&st))
                            .child(token_card(&st))
                            .child(log_card(&st)),
                    )
                    .child(view().w(px(420.0)).gap(px(16.0)).child(config_card(&st)).child(analysis_prompt::panel(&st)))
            }
        });
        view()
            .flex_1()
            .flex_col()
            .bg(BACKGROUND)
            .text_color(INK)
            .child(
                view()
                    .px(px(28.0))
                    .pt(px(20.0))
                    .pb(px(16.0))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(title("QuantitativeTrade"))
                    .child(view().w(px(280.0)).child(hc_ui::segmented(
                        &["服务管理", "量化研究"],
                        move || usize::from(research.active.get()),
                        move |index| research.select(index == 1),
                    ))),
            )
            .child(
                scroll()
                    .flex_1()
                    .child(view().px(px(28.0)).pb(px(28.0)).child(body)),
            )
    };
    app_window().id("main").title("QuantitativeTrade 管理").content(content)
}

// --- Work -------------------------------------------------------------------

/// Runs blocking work off the engine thread and brings the result back.
async fn off<R: Send + 'static>(work: impl FnOnce() -> R + Send + 'static) -> Result<R, String> {
    blocking(work)
        .await
        .map_err(|error| format!("内部错误：{error}"))
}

/// Whether a server is (or is becoming) alive, as far as the admin knows.
fn is_up(st: &State) -> bool {
    st.pid.get().is_some() || !matches!(st.status.get(), Status::Stopped | Status::Checking)
}

fn set_busy(st: &State, busy: bool) {
    st.busy.set(busy);
    sync_buttons(st);
}

fn sync_buttons(st: &State) {
    let busy = st.busy.get();
    let stopped = matches!(st.status.get(), Status::Stopped);
    let pid = st.pid.get().is_some();
    st.start_off.set(busy || !stopped);
    st.stop_off.set(busy || !pid);
    st.restart_off.set(busy || !pid);
}

fn fail(st: &State, message: String) {
    st.notice.set(Note::error(message));
    set_busy(st, false);
    st.last_poll.set(None);
    reload_log(st);
}

/// Reads the config, token and log, then lets the first poll run at once.
fn load(st: State) {
    spawn(async move {
        let system = st.system.clone();
        let data = system.paths().data.clone();
        let loaded = off(move || {
            let config = config::load(&data);
            let token = config::read_token(&data);
            let log = config::log_tail(&data, LOG_LINES);
            (config, token, log)
        })
        .await;
        match loaded {
            Ok((config, token, log)) => {
                let (config, problem) = match config {
                    Ok(found) => (found.unwrap_or_default(), None),
                    Err(message) => (Config::default(), Some(message)),
                };
                st.port.set(config.port.to_string());
                st.ai_url.set(config.ai.base_url.clone());
                st.ai_model.set(config.ai.model.clone());
                st.protocol.set(config.ai.protocol);
                st.live_port.set(config.port);
                st.saved.set(config);
                if let Some(message) = problem {
                    st.config_note
                        .set(Note::error(format!("{message}。保存后会覆盖这个文件。")));
                }
                match token {
                    Ok(token) => st.token.set(token),
                    Err(message) => {
                        st.token.set(None);
                        st.token_note.set(Note::error(message));
                    }
                }
                match log {
                    Ok(lines) => st.log.set(lines),
                    Err(message) => st.log_note.set(Note::error(message)),
                }
            }
            Err(message) => st.notice.set(Note::error(message)),
        }
        st.last_poll.set(None);
    });
}

fn tick(st: State) {
    if st.inflight.get() {
        return;
    }
    let now = Instant::now();
    let starting = st.starting_until.get().is_some_and(|until| now < until);
    let interval = if starting { FAST_POLL } else { POLL };
    let due = st
        .last_poll
        .get()
        .is_none_or(|last| now.duration_since(last) >= interval);
    if !due {
        return;
    }
    st.last_poll.set(Some(now));
    st.inflight.set(true);
    spawn(async move {
        refresh(&st).await;
        st.inflight.set(false);
    });
}

/// One status poll: the pid file and its process, then `/api/v1/health`.
async fn refresh(st: &State) {
    let system = st.system.clone();
    let data = system.paths().data.clone();
    let probed = off(move || {
        let pid = system.probe();
        let token = config::client_token(&data);
        let saved = config::read_token(&data);
        (pid, token, saved)
    })
    .await;
    let (pid, token, saved_token) = match probed {
        Ok(triple) => triple,
        Err(message) => {
            st.notice.set(Note::error(message));
            return;
        }
    };
    // A server started from a fresh directory makes token.txt itself.
    if let Ok(saved) = saved_token
        && !st.busy.get()
    {
        st.token.set(saved);
    }
    let pid = match pid {
        Ok(pid) => pid,
        Err(message) => {
            st.notice.set(Note::error(message));
            None
        }
    };
    let health = match &token {
        Some(token) => api::health(st.live_port.get(), token).await,
        None => Health::Unreachable,
    };

    let now = Instant::now();
    let until = st.starting_until.get();
    let starting = until.is_some_and(|at| now < at);
    let status = assess(pid, &health, starting);
    if starting && !matches!(status, Status::Starting) {
        // The start came through (or the server answered before its pid file).
        // By now the server has written its opening lines, so read them.
        st.starting_until.set(None);
        reload_log(st);
    } else if until.is_some() && !starting {
        st.starting_until.set(None);
        st.notice.set(if pid.is_some() {
            Note::error("服务没有响应，可以重启试试")
        } else {
            Note::error("服务没能启动，请看日志")
        });
    }
    if let Status::Running { info: Some(info) } = &status
        && !st.model_checked.get()
    {
        st.model_checked.set(true);
        let saved = st.saved.get();
        let saved_model = Some(saved.ai.model.trim().to_owned()).filter(|model| !model.is_empty());
        // A server started before the config changed is still running with
        // the old settings.
        if info.model != saved_model || info.protocol.is_some_and(|live| live != saved.ai.protocol)
        {
            st.needs_restart.set(true);
        }
    }
    if matches!(health, Health::Unauthorized) && pid.is_some() {
        // The server is up but rejects our token: the token file changed
        // since it started.
        st.needs_restart.set(true);
    }
    st.pid.set(pid);
    let client = match health {
        Health::Ok(_) => token.map(|token| api::Client {
            port: st.live_port.get(),
            token,
        }),
        _ => None,
    };
    st.research.refresh(client);
    st.status.set(status);
    sync_buttons(st);
}

/// The state the facts add up to.
fn assess(pid: Option<u32>, health: &Health, starting: bool) -> Status {
    match health {
        Health::Ok(info) => Status::Running {
            info: Some(info.clone()),
        },
        Health::Unauthorized if pid.is_some() => Status::Running { info: None },
        _ if starting => Status::Starting,
        _ if pid.is_some() => Status::NotResponding,
        _ => Status::Stopped,
    }
}

fn start(st: State) {
    if st.busy.get() {
        return;
    }
    set_busy(&st, true);
    st.notice.set(Note::info("正在启动服务…"));
    spawn(async move {
        let data = st.system.paths().data.clone();
        let port = match off(move || config::load(&data)).await {
            Ok(Ok(config)) => config.unwrap_or_default().port,
            Ok(Err(message)) => return fail(&st, format!("无法启动：{message}")),
            Err(message) => return fail(&st, message),
        };
        let system = st.system.clone();
        match off(move || system.start(port)).await {
            Ok(Ok(())) => finish_started(&st, port),
            Ok(Err(message)) | Err(message) => fail(&st, message),
        }
    });
}

fn stop(st: State) {
    if st.busy.get() {
        return;
    }
    set_busy(&st, true);
    st.notice.set(Note::info("正在停止服务…"));
    spawn(async move {
        let system = st.system.clone();
        match off(move || system.stop()).await {
            Ok(Ok(())) => finish_stopped(&st),
            Ok(Err(message)) | Err(message) => fail(&st, message),
        }
    });
}

fn restart(st: State) {
    if st.busy.get() {
        return;
    }
    set_busy(&st, true);
    st.notice.set(Note::info("正在重启服务…"));
    spawn(async move {
        let data = st.system.paths().data.clone();
        let port = match off(move || config::load(&data)).await {
            Ok(Ok(config)) => config.unwrap_or_default().port,
            Ok(Err(message)) => return fail(&st, format!("无法重启：{message}")),
            Err(message) => return fail(&st, message),
        };
        let system = st.system.clone();
        match off(move || {
            system.stop()?;
            system.start(port)
        })
        .await
        {
            Ok(Ok(())) => finish_started(&st, port),
            Ok(Err(message)) | Err(message) => fail(&st, message),
        }
    });
}

fn finish_started(st: &State, port: u16) {
    st.live_port.set(port);
    st.status.set(Status::Starting);
    st.starting_until
        .set(Some(Instant::now() + st.system.start_timeout()));
    st.needs_restart.set(false);
    st.notice.set(Note::default());
    // "restart to apply" notes are done now.
    for note in [st.config_note, st.key_note, st.token_note] {
        if note.get().tone == Tone::Warn {
            note.set(Note::default());
        }
    }
    set_busy(st, false);
    st.last_poll.set(None);
    reload_log(st);
}

fn finish_stopped(st: &State) {
    st.starting_until.set(None);
    st.needs_restart.set(false);
    st.pid.set(None);
    st.status.set(Status::Stopped);
    st.notice.set(Note::default());
    set_busy(st, false);
    st.last_poll.set(None);
    reload_log(st);
}

fn save_config(st: State) {
    if st.busy.get() {
        return;
    }
    let mut settings =
        match config::parse_form(&st.port.get(), &st.ai_url.get(), &st.ai_model.get()) {
            Ok(settings) => settings,
            Err(message) => {
                st.config_note.set(Note::error(message));
                return;
            }
        };
    settings.protocol = st.protocol.get();
    let before = st.saved.get();
    let up = is_up(&st);
    set_busy(&st, true);
    spawn(async move {
        let data = st.system.paths().data.clone();
        let result = off(move || config::save_form(&data, &settings)).await;
        set_busy(&st, false);
        match result {
            Ok(Ok(saved)) => {
                let changed = saved.port != before.port
                    || saved.ai.protocol != before.ai.protocol
                    || saved.ai.base_url != before.ai.base_url
                    || saved.ai.model != before.ai.model;
                st.port.set(saved.port.to_string());
                st.ai_url.set(saved.ai.base_url.clone());
                st.ai_model.set(saved.ai.model.clone());
                st.protocol.set(saved.ai.protocol);
                if up && (changed || st.needs_restart.get()) {
                    st.needs_restart.set(true);
                    st.config_note.set(Note::warn("已保存，重启服务后生效"));
                } else {
                    st.config_note.set(Note::good("已保存"));
                }
                if !up {
                    st.live_port.set(saved.port);
                }
                st.saved.set(saved);
                st.last_poll.set(None);
            }
            Ok(Err(message)) | Err(message) => st.config_note.set(Note::error(message)),
        }
    });
}

fn ai_key(st: &State) -> String {
    let typed = st.key_input.get().trim().to_owned();
    if !typed.is_empty() {
        typed
    } else {
        st.saved.get().ai.key.trim().to_owned()
    }
}

fn list_models(st: State) {
    if st.busy.get() {
        return;
    }
    if !st.models.with(Vec::is_empty) {
        st.models.set(Vec::new());
        return;
    }
    let url = st.ai_url.get().trim().to_owned();
    if !config::is_http_url(&url) {
        st.ai_note.set(Note::error("请先填写 AI 地址"));
        return;
    }
    let key = ai_key(&st);
    let protocol = st.protocol.get();
    set_busy(&st, true);
    st.ai_note.set(Note::info("正在获取模型…"));
    spawn(async move {
        let result = api::models(&url, &key, protocol).await;
        set_busy(&st, false);
        st.ai_note.set(Note::default());
        if protocol != st.protocol.get() || url != st.ai_url.get().trim() || key != ai_key(&st) {
            return;
        }
        match result {
            Ok(models) => st.models.set(models),
            Err(error) => st.ai_note.set(Note::error(error)),
        }
    });
}

fn test_ai(st: State) {
    if st.busy.get() {
        return;
    }
    let base_url = st.ai_url.get().trim().to_owned();
    let model = st.ai_model.get().trim().to_owned();
    if let Err(message) = config::check_ai(&base_url, &model) {
        st.ai_note.set(Note::error(message));
        return;
    }
    if base_url.is_empty() {
        st.ai_note.set(Note::error("请先填写 AI 地址和模型名称"));
        return;
    }
    set_busy(&st, true);
    let protocol = st.protocol.get();
    let key = ai_key(&st);
    st.ai_note.set(Note::info("正在测试连接…"));
    spawn(async move {
        let result = api::test_ai(&base_url, &model, &key, protocol).await;
        set_busy(&st, false);
        if protocol != st.protocol.get()
            || model != st.ai_model.get().trim()
            || base_url != st.ai_url.get().trim()
            || key != ai_key(&st)
        {
            st.ai_note.set(Note::default());
            return;
        }
        st.ai_note.set(match result {
            Ok(message) => Note::good(message),
            Err(message) => Note::error(message),
        });
    });
}

fn save_key(st: State) {
    if st.busy.get() {
        return;
    }
    let key = st.key_input.get().trim().to_owned();
    if key.is_empty() {
        st.key_note.set(Note::error("请输入密钥"));
        return;
    }
    let up = is_up(&st);
    set_busy(&st, true);
    spawn(async move {
        let data = st.system.paths().data.clone();
        let result = off(move || config::update(&data, |config| config.ai.key = key)).await;
        set_busy(&st, false);
        match result {
            Ok(Ok(saved)) => {
                st.saved.set(saved);
                st.key_input.set(String::new());
                st.key_editing.set(false);
                after_key_change(&st, up, "密钥已保存");
            }
            Ok(Err(message)) | Err(message) => st.key_note.set(Note::error(message)),
        }
    });
}

fn delete_key(st: State) {
    if st.busy.get() {
        return;
    }
    let up = is_up(&st);
    set_busy(&st, true);
    spawn(async move {
        let data = st.system.paths().data.clone();
        let result = off(move || config::update(&data, |config| config.ai.key.clear())).await;
        set_busy(&st, false);
        match result {
            Ok(Ok(saved)) => {
                st.saved.set(saved);
                st.key_input.set(String::new());
                st.key_editing.set(false);
                after_key_change(&st, up, "密钥已删除");
            }
            Ok(Err(message)) | Err(message) => st.key_note.set(Note::error(message)),
        }
    });
}

fn after_key_change(st: &State, up: bool, done: &str) {
    if up {
        st.needs_restart.set(true);
        st.key_note
            .set(Note::warn(format!("{done}，重启服务后生效")));
    } else {
        st.key_note.set(Note::good(done));
    }
}

fn copy_token(st: &State) {
    let Some(token) = st.token.get() else {
        return;
    };
    drop(set_clipboard_text(token));
    st.token_note.set(Note::good("已复制到剪贴板"));
}

/// Asks first when a token would be replaced: the phone is signed out.
fn ask_regenerate(st: State) {
    if st.token.get().is_some() {
        st.token_note.set(Note::default());
        st.confirm_token.set(true);
    } else {
        regenerate_token(st);
    }
}

fn regenerate_token(st: State) {
    if st.busy.get() {
        return;
    }
    let up = is_up(&st);
    let replaced = st.token.get().is_some();
    set_busy(&st, true);
    spawn(async move {
        let data = st.system.paths().data.clone();
        let result = off(move || {
            let token = config::new_token()?;
            config::write_token(&data, &token)?;
            Ok::<String, String>(token)
        })
        .await;
        set_busy(&st, false);
        st.confirm_token.set(false);
        match result {
            Ok(Ok(token)) => {
                st.token.set(Some(token));
                if up {
                    st.needs_restart.set(true);
                    st.token_note.set(Note::warn("令牌已更新，重启服务后生效"));
                } else if replaced {
                    st.token_note
                        .set(Note::good("令牌已更新，请用新令牌连接手机"));
                } else {
                    st.token_note
                        .set(Note::good("令牌已生成，请用新令牌连接手机"));
                }
                st.last_poll.set(None);
            }
            Ok(Err(message)) | Err(message) => st.token_note.set(Note::error(message)),
        }
    });
}

fn reload_log(st: &State) {
    let st = st.clone();
    spawn(async move {
        let data = st.system.paths().data.clone();
        match off(move || config::log_tail(&data, LOG_LINES)).await {
            Ok(Ok(lines)) => {
                st.log.set(lines);
                st.log_note.set(Note::default());
            }
            Ok(Err(message)) | Err(message) => st.log_note.set(Note::error(message)),
        }
    });
}

// --- Views ------------------------------------------------------------------

fn divider() -> impl IntoElement {
    view().h(px(1.0)).bg(LINE)
}

fn note_line(note: Signal<Note>) -> impl IntoElement {
    when(
        move || !note.get().text.is_empty(),
        move || {
            text(move || note.get().text)
                .text_size(px(14.0))
                .text_color(move || paint(note.get().tone.color()))
        },
    )
}

fn link(
    label: impl IntoReactive<SharedString> + 'static,
    color: Rgba,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .h(px(32.0))
        .px(px(10.0))
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .active(|s| s.opacity(0.7))
        .on_press(on_press)
        .child(
            text(label)
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(paint(color)),
        )
}

fn label(title: &'static str) -> impl IntoElement {
    text(title).text_size(px(14.0)).text_color(paint(MUTED))
}

fn status_card(st: &State) -> impl IntoElement {
    let color = {
        let st = st.clone();
        move || paint(st.status.get().color())
    };
    let label_text = {
        let st = st.clone();
        move || st.status.get().label()
    };
    let address = {
        let st = st.clone();
        move || format!("http://127.0.0.1:{}", st.live_port.get())
    };
    let version = {
        let st = st.clone();
        move || match st.status.get() {
            Status::Running { info: Some(info) } => info.version.clone(),
            _ => "—".to_owned(),
        }
    };
    let pid = {
        let st = st.clone();
        move || {
            st.pid
                .get()
                .map(|pid| pid.to_string())
                .unwrap_or_else(|| "—".to_owned())
        }
    };
    let model = {
        let st = st.clone();
        move || match st.status.get() {
            Status::Running { info: Some(info) } => {
                info.model.unwrap_or_else(|| "未配置".to_owned())
            }
            _ => "—".to_owned(),
        }
    };
    let protocol = {
        let st = st.clone();
        move || {
            match st.status.get() {
                Status::Running { info: Some(info) } => match info.protocol {
                    Some(Protocol::ChatCompletions) => "Chat Completions",
                    Some(Protocol::Responses) => "OpenAI Responses",
                    Some(Protocol::Anthropic) => "Anthropic Messages",
                    None if info.model.is_some() => "服务未报告",
                    None => "—",
                },
                _ => "—",
            }
            .to_owned()
        }
    };
    let (start_st, stop_st, restart_st) = (st.clone(), st.clone(), st.clone());
    let restart_hint = {
        let st = st.clone();
        move || st.needs_restart.get() && is_up(&st)
    };
    card(
        view()
            .gap(px(4.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pb(px(8.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(view().w(px(11.0)).h(px(11.0)).rounded(px(6.0)).bg(color))
                            .child(
                                text(label_text)
                                    .text_size(px(22.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(color),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(primary("启动", st.start_off, move || {
                                start(start_st.clone())
                            }))
                            .child(secondary("停止", st.stop_off, move || {
                                stop(stop_st.clone())
                            }))
                            .child(secondary("重启", st.restart_off, move || {
                                restart(restart_st.clone())
                            })),
                    ),
            )
            .child(divider())
            .child(row("地址", address, INK))
            .child(row("版本", version, INK))
            .child(row("进程", pid, INK))
            .child(row("AI 模型", model, INK))
            .child(row("生效协议", protocol, INK))
            .child(view().pt(px(4.0)).child(note_line(st.notice)).child(when(
                restart_hint,
                || {
                    text("配置已更改，重启服务后生效")
                        .text_size(px(14.0))
                        .text_color(paint(AMBER))
                },
            ))),
    )
}

fn config_card(st: &State) -> impl IntoElement {
    const PROTOCOLS: [Protocol; 3] = [
        Protocol::ChatCompletions,
        Protocol::Responses,
        Protocol::Anthropic,
    ];
    let protocol = st.protocol;
    let models = st.models;
    let model = st.ai_model;
    let note = st.ai_note;
    let list_st = st.clone();
    let ollama = {
        let ai_url = st.ai_url;
        move || {
            protocol.set(Protocol::ChatCompletions);
            models.set(Vec::new());
            ai_url.set(config::OLLAMA_URL.to_owned());
        }
    };
    let save_st = st.clone();
    let test_st = st.clone();
    let restart_st = st.clone();
    let can_restart = {
        let st = st.clone();
        move || st.needs_restart.get() && is_up(&st)
    };
    card(
        view()
            .gap(px(14.0))
            .child(heading("服务配置"))
            .child(
                view()
                    .gap(px(6.0))
                    .child(label("端口"))
                    .child(text_field("port", "8787", st.port, false)),
            )
            .child(
                view()
                    .gap(px(6.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(label("AI 地址"))
                            .child(link("填入本机 Ollama", MINT, ollama)),
                    )
                    .child(text_field(
                        "ai-url",
                        "http://127.0.0.1:11434/v1",
                        st.ai_url,
                        false,
                    )),
            )
            .child(
                view()
                    .gap(px(6.0))
                    .child(hc_ui::segmented(
                        &["Chat Completions", "OpenAI Responses", "Anthropic Messages"],
                        move || {
                            PROTOCOLS
                                .iter()
                                .position(|item| *item == protocol.get())
                                .unwrap()
                        },
                        move |index| {
                            protocol.set(PROTOCOLS[index]);
                            models.set(Vec::new());
                            note.set(Note::default());
                        },
                    ))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(label("模型名称"))
                            .child(link(
                                move || {
                                    if models.with(Vec::is_empty) {
                                        "获取模型".to_owned()
                                    } else {
                                        "收起列表".to_owned()
                                    }
                                },
                                MINT,
                                move || list_models(list_st.clone()),
                            )),
                    )
                    .child(when(
                        move || !models.with(Vec::is_empty),
                        move || {
                            scroll().h(px(150.0)).child(view().child(each(
                                move || models.get(),
                                |id| id.clone(),
                                move |id, _| {
                                    link(
                                        move || id.get(),
                                        INK,
                                        move || {
                                            model.set(id.get());
                                            models.set(Vec::new());
                                            note.set(Note::default());
                                        },
                                    )
                                },
                            )))
                        },
                    ))
                    .child(text_field(
                        "ai-model",
                        "例如 qwen2.5:7b",
                        st.ai_model,
                        false,
                    )),
            )
            .child(key_section(st))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(primary("保存配置", st.busy, move || {
                        save_config(save_st.clone())
                    }))
                    .child(secondary("测试 AI 连接", st.busy, move || {
                        test_ai(test_st.clone())
                    }))
                    .child(when(can_restart, move || {
                        let st = restart_st.clone();
                        secondary("立即重启", st.restart_off, move || restart(st.clone()))
                    })),
            )
            .child(note_line(st.config_note))
            .child(note_line(st.ai_note)),
    )
}

fn text_field(
    id: &'static str,
    placeholder: &'static str,
    value: Signal<String>,
    masked: bool,
) -> impl IntoElement {
    field(
        input()
            .test_id(id)
            .placeholder(placeholder)
            .masked(masked)
            .auto_capitalize(AutoCapitalize::None)
            .auto_correct(false)
            .value(move || value.get())
            .on_change(move |text: &str| value.set(text.to_owned())),
    )
}

/// Whether a key is stored. Its value is never shown, only that it exists.
fn has_key(st: &State) -> bool {
    !st.saved.get().ai.key.trim().is_empty()
}

fn key_section(st: &State) -> impl IntoElement {
    let editing = {
        let st = st.clone();
        move || st.key_editing.get() || !has_key(&st)
    };
    let stored = {
        let st = st.clone();
        move || !st.key_editing.get() && has_key(&st)
    };
    let with_key = {
        let st = st.clone();
        move || has_key(&st)
    };
    let input_row = {
        let st = st.clone();
        move || {
            let cancel = {
                let st = st.clone();
                move || {
                    st.key_input.set(String::new());
                    st.key_editing.set(false);
                }
            };
            let with_key = with_key.clone();
            let placeholder = if has_key(&st) {
                "输入新的 API 密钥"
            } else {
                "API 密钥（本地模型可不填）"
            };
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .flex_1()
                .child(
                    view()
                        .flex_1()
                        .child(text_field("ai-key", placeholder, st.key_input, true)),
                )
                .child(secondary("保存密钥", st.busy, {
                    let st = st.clone();
                    move || save_key(st.clone())
                }))
                .child(when(with_key, move || link("取消", MUTED, cancel)))
        }
    };
    let stored_row = {
        let st = st.clone();
        move || {
            let replace = {
                let st = st.clone();
                move || {
                    st.key_input.set(String::new());
                    st.key_note.set(Note::default());
                    st.key_editing.set(true);
                }
            };
            let delete = {
                let st = st.clone();
                move || delete_key(st.clone())
            };
            view()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(link("替换", MINT, replace))
                .child(link("删除", RISE, delete))
        }
    };
    let status = {
        let label_st = st.clone();
        let color_st = st.clone();
        text(move || {
            if has_key(&label_st) {
                SharedString::from("已设置")
            } else {
                SharedString::from("未设置")
            }
        })
        .text_size(px(15.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || paint(if has_key(&color_st) { MINT } else { MUTED }))
    };
    view()
        .gap(px(6.0))
        .child(label("AI 密钥"))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(status)
                .child(when(editing, input_row))
                .child(when(stored, stored_row)),
        )
        .child(note_line(st.key_note))
}

fn tick_card(state: &State) -> impl IntoElement {
    let state = state.clone();
    let ticks = move || match state.status.get() {
        Status::Running { info: Some(info) } => info.ticks,
        _ => None,
    };
    let visible = ticks.clone();
    when(
        move || visible().is_some(),
        move || {
            let summary = ticks.clone();
            let latest = ticks.clone();
            let message = ticks.clone();
            card(
                view()
                    .gap(px(4.0))
                    .child(row(
                        "秒级快照",
                        move || {
                            summary()
                                .map(|status| {
                                    let phase = if !status.trading {
                                        "休市"
                                    } else if status.targets == 0 {
                                        "等待标的"
                                    } else {
                                        "采集中"
                                    };
                                    format!(
                                        "{phase} · {} 个标的 · 今日 {} 条",
                                        status.targets, status.rows_today
                                    )
                                })
                                .unwrap_or_default()
                        },
                        INK,
                    ))
                    .child(row(
                        "最新报价",
                        move || {
                            latest()
                                .map(|status| {
                                    let time = status
                                        .last_quote
                                        .as_deref()
                                        .and_then(|value| value.get(11..))
                                        .unwrap_or("—");
                                    let delay = status
                                        .delay_seconds
                                        .map(|seconds| format!("{seconds} 秒"))
                                        .unwrap_or_else(|| "—".to_owned());
                                    format!(
                                        "{time} · 延迟 {delay} · {:.1} MiB",
                                        status.bytes as f64 / 1048576.0
                                    )
                                })
                                .unwrap_or_default()
                        },
                        INK,
                    ))
                    .child(
                        text(move || {
                            message()
                                .and_then(|status| status.archive_error.or(status.error))
                                .unwrap_or_default()
                        })
                        .text_size(px(13.0))
                        .text_color(paint(AMBER)),
                    ),
            )
        },
    )
}

fn token_card(st: &State) -> impl IntoElement {
    let shown = {
        let st = st.clone();
        move || match st.token.get() {
            Some(token) => config::masked(&token),
            None => "首次启动服务时自动生成".to_owned(),
        }
    };
    let color = {
        let st = st.clone();
        move || paint(if st.token.get().is_some() { INK } else { MUTED })
    };
    let has_token = {
        let st = st.clone();
        move || st.token.get().is_some()
    };
    let copy_shown = {
        let st = st.clone();
        move || !st.confirm_token.get() && has_token()
    };
    let idle = {
        let st = st.clone();
        move || !st.confirm_token.get()
    };
    let confirming = {
        let st = st.clone();
        move || st.confirm_token.get()
    };
    card(
        view()
            .gap(px(10.0))
            .child(heading("访问令牌"))
            .child(muted("手机连接服务时使用，泄露后请重新生成。"))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        view().flex_1().child(
                            text(shown)
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .text_color(color),
                        ),
                    )
                    .child(when(copy_shown, {
                        let st = st.clone();
                        move || {
                            link("复制", MINT, {
                                let st = st.clone();
                                move || copy_token(&st)
                            })
                        }
                    }))
                    .child(when(idle, {
                        let st = st.clone();
                        move || {
                            let label = {
                                let st = st.clone();
                                move || {
                                    if st.token.get().is_some() {
                                        SharedString::from("重新生成")
                                    } else {
                                        SharedString::from("生成令牌")
                                    }
                                }
                            };
                            link(label, MINT, {
                                let st = st.clone();
                                move || ask_regenerate(st.clone())
                            })
                        }
                    })),
            )
            .child(when(confirming, {
                let st = st.clone();
                move || {
                    view()
                        .gap(px(8.0))
                        .child(
                            text("重新生成后，手机需要用新令牌重新连接。")
                                .text_size(px(14.0))
                                .text_color(paint(AMBER)),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(secondary("确认重新生成", st.busy, {
                                    let st = st.clone();
                                    move || regenerate_token(st.clone())
                                }))
                                .child(link("取消", MUTED, {
                                    let st = st.clone();
                                    move || st.confirm_token.set(false)
                                })),
                        )
                }
            }))
            .child(note_line(st.token_note)),
    )
}

fn log_card(st: &State) -> impl IntoElement {
    let refresh_st = st.clone();
    let empty = {
        let st = st.clone();
        move || st.log.get().is_empty()
    };
    let lines = st.log;
    card(
        view()
            .gap(px(10.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(heading("最近日志"))
                    .child(link("刷新", MINT, move || reload_log(&refresh_st))),
            )
            .child(
                view()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(BACKGROUND)
                    .gap(px(3.0))
                    .child(when(empty, || {
                        text("暂无日志")
                            .text_size(px(13.0))
                            .text_color(paint(MUTED))
                    }))
                    .child(each(
                        move || lines.get(),
                        |line| line.clone(),
                        |line, _| {
                            text(move || line.get())
                                .text_size(px(12.0))
                                .font_family(SharedString::from(LOG_FONT))
                                .text_color(paint(MUTED))
                        },
                    )),
            )
            .child(note_line(st.log_note)),
    )
}
