use super::*;

const DEFAULT: &str = include_str!("analysis-default.txt");

pub(super) fn panel(state: &State) -> impl IntoElement {
    let path = state.system.paths().data.join("analysis-prompt.txt");
    let initial = match std::fs::read_to_string(&path) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => DEFAULT.trim().to_owned(),
        Err(error) => {
            return card(view().child(muted(format!("提示词读取失败：{error}")))).into_element();
        }
    };
    let draft = signal(initial.clone());
    let saved = signal(initial);
    let request = signal(String::new());
    let preview = signal(String::new());
    let note = signal(String::new());
    let busy = signal(false);
    let settings = state.clone();
    let rewrite = move || {
        let original = draft.get_untracked();
        let changes = request.get_untracked();
        let url = settings.ai_url.get().trim().to_owned();
        let model = settings.ai_model.get().trim().to_owned();
        if original.trim().is_empty()
            || original.chars().count() > 4000
            || changes.trim().is_empty()
        {
            note.set("请填写 1–4000 字的原稿和修改要求".into());
            return;
        }
        if url.is_empty() || config::check_ai(&url, &model).is_err() {
            note.set("请先检查服务配置中的 AI 地址和模型".into());
            return;
        }
        let key = ai_key(&settings);
        let protocol = settings.protocol.get();
        busy.set(true);
        preview.set(String::new());
        note.set("正在生成修改建议…".into());
        spawn(async move {
            let result =
                api::rewrite_prompt(&url, &model, &key, protocol, &original, &changes).await;
            busy.set(false);
            if original != draft.get_untracked() || changes != request.get_untracked() {
                note.set("草稿或要求已变化，请重新生成".into());
                return;
            }
            match result {
                Ok(value) => {
                    preview.set(value);
                    note.set("请预览，采用后仍需保存".into());
                }
                Err(error) => note.set(error),
            }
        });
    };
    let save = move || {
        let text = draft.get_untracked();
        if text.trim().is_empty() || text.chars().count() > 4000 {
            note.set("提示词须为 1–4000 字".into());
            return;
        }
        match config::write_atomic(&path, text.as_bytes()) {
            Ok(()) => {
                saved.set(text);
                note.set("已保存，下次任务生效".into());
            }
            Err(error) => note.set(error),
        }
    };
    card(
        view()
            .gap(px(10.0))
            .child(heading("定时分析提示词"))
            .child(muted("早报、晚报和快讯共用，分析范围由左侧设置控制。"))
            .child(field(
                input()
                    .test_id("analysis-prompt")
                    .multiline(true)
                    .h(px(224.0))
                    .value(move || draft.get())
                    .on_change(move |value: &str| {
                        draft.set(value.to_owned());
                        preview.set(String::new());
                        note.set(String::new());
                    }),
            ))
            .child(muted(move || {
                format!(
                    "{} / 4000 字 · {}",
                    draft.with(|text| text.chars().count()),
                    if draft.get() == saved.get() {
                        "当前版本"
                    } else {
                        "待保存"
                    }
                )
            }))
            .child(
                view()
                    .flex_row()
                    .gap(px(8.0))
                    .child(secondary("恢复默认", busy, move || {
                        draft.set(DEFAULT.trim().into());
                        preview.set(String::new());
                        note.set(String::new());
                    }))
                    .child(secondary("撤销修改", busy, move || {
                        draft.set(saved.get());
                        preview.set(String::new());
                        note.set(String::new());
                    }))
                    .child(primary("保存提示词", busy, save)),
            )
            .child(text_field(
                "prompt-request",
                "例如：突出现金流风险，结论限三条",
                request,
                false,
            ))
            .child(muted(
                "生成建议会将原稿和修改要求发给上方模型，可能产生费用。",
            ))
            .child(secondary("AI 帮我修改", busy, rewrite))
            .child(muted(move || note.get()))
            .child(when(
                move || !preview.get().is_empty(),
                move || {
                    view()
                        .gap(px(8.0))
                        .child(text(move || preview.get()).text_color(INK))
                        .child(secondary("采用建议", busy, move || {
                            draft.set(preview.get());
                            preview.set(String::new());
                            note.set("已采用，保存后生效".into());
                        }))
                },
            )),
    )
    .into_element()
}
