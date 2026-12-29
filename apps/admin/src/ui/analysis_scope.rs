use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
enum Scope {
    #[default]
    Off,
    Watchlist,
    Related,
    Market,
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    enabled: bool,
    morning: Scope,
    evening: Scope,
    news: Scope,
    supply_chain: Scope,
    financials: Scope,
}

fn selector(
    title: &'static str,
    policy: Signal<Policy>,
    field: fn(&mut Policy) -> &mut Scope,
) -> impl IntoElement {
    const OPTIONS: [Scope; 4] = [Scope::Off, Scope::Watchlist, Scope::Related, Scope::Market];
    view()
        .gap(px(4.0))
        .child(label(title))
        .child(hc_ui::segmented(
            &["关闭", "仅自选", "相关行业", "全市场"],
            move || *field(&mut policy.get()) as usize,
            move |index| policy.update(|settings| *field(settings) = OPTIONS[index]),
        ))
}

pub(super) fn panel(state: &State) -> impl IntoElement {
    let path = state.system.paths().data.join("ai-scope.json");
    let loaded = std::fs::read(&path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| {
            serde_json::from_slice::<Policy>(&bytes).map_err(|error| error.to_string())
        });
    let initial = loaded.as_ref().copied().unwrap_or_default();
    let policy = signal(initial);
    let saved = signal(initial);
    let message = signal(
        loaded
            .err()
            .map_or_else(String::new, |error| format!("未加载，默认关闭。{error}")),
    );
    let busy = signal(false);
    let save = move || {
        let settings = policy.get_untracked();
        let destination = path.clone();
        busy.set(true);
        spawn(async move {
            let result = off(move || {
                let bytes =
                    serde_json::to_vec_pretty(&settings).map_err(|error| error.to_string())?;
                config::write_atomic(&destination, &bytes)
            })
            .await
            .and_then(|result| result);
            match result {
                Ok(()) => {
                    saved.set(settings);
                    message.set("已保存，下次任务生效".to_owned());
                }
                Err(error) => message.set(error),
            }
            busy.set(false);
        });
    };
    card(
        view()
            .gap(px(10.0))
            .child(heading("定时 AI 分析"))
            .child(hc_ui::segmented(
                &["全部关闭", "启用"],
                move || usize::from(policy.get().enabled),
                move |index| policy.update(|settings| settings.enabled = index == 1),
            ))
            .child(selector("盘前早报", policy, |settings| {
                &mut settings.morning
            }))
            .child(selector("盘后晚报", policy, |settings| {
                &mut settings.evening
            }))
            .child(selector("重大快讯", policy, |settings| {
                &mut settings.news
            }))
            .child(selector("产业链分析", policy, |settings| {
                &mut settings.supply_chain
            }))
            .child(selector("财报分析", policy, |settings| {
                &mut settings.financials
            }))
            .child(muted(
                "相关行业含自选。产业链和财报同时受所在任务范围限制，取较小范围。",
            ))
            .child(muted(
                "关闭后仍会唤起 Codex 检查设置。彻底停止调度请在 Codex 定时任务中暂停。",
            ))
            .child(primary("保存分析设置", busy, save))
            .child(muted(move || {
                if policy.get() != saved.get() && message.get().starts_with("已保存") {
                    "修改待保存".to_owned()
                } else {
                    message.get()
                }
            })),
    )
}
