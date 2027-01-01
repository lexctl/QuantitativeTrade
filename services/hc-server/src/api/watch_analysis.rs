use super::*;
use quant_core::watch::WatchAnalysis;
use std::{collections::VecDeque, sync::Mutex};

#[derive(Default)]
pub(super) struct Runs(Mutex<VecDeque<WatchAnalysis>>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    prompt: String,
}

pub(super) async fn start(
    State(services): Shared,
    Json(request): Json<Request>,
) -> Result<(StatusCode, Json<WatchAnalysis>), ApiError> {
    let prompt = request.prompt.trim().to_owned();
    if prompt.is_empty() || prompt.chars().count() > MAX_REQUEST {
        return Err(ApiError::bad(format!(
            "提示词请填写 1 到 {MAX_REQUEST} 个字"
        )));
    }
    let symbols = services.store.watchlist()?;
    if symbols.is_empty() {
        return Err(ApiError::bad("请先添加自选"));
    }
    check_symbols(&symbols, check_symbol)?;
    let model = services.model.as_ref().ok_or_else(|| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "请先在管理端配置 AI 模型".into(),
        )
    })?;
    let turn = services
        .ai_turn
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError(StatusCode::TOO_MANY_REQUESTS, "AI 正忙，请稍后重试".into()))?;
    let mut run = {
        let mut runs = services.watch_analyses.0.lock().unwrap();
        let run = WatchAnalysis {
            id: runs.front().map_or(1, |last| last.id + 1),
            symbols,
            model: model.name.clone(),
            missing: Vec::new(),
            report: None,
            error: None,
        };
        runs.push_front(run.clone());
        runs.truncate(8);
        run
    };
    let response = run.clone();
    tokio::spawn(async move {
        let _turn = turn;
        let result = async {
            let quotes = services.market.quotes(&run.symbols).await?;
            run.missing = run
                .symbols
                .iter()
                .filter(|symbol| !quotes.iter().any(|quote| quote.symbol == **symbol))
                .cloned()
                .collect();
            if quotes.is_empty() {
                return Err("全部自选暂无可用行情，请稍后重试".to_string());
            }
            services
                .model
                .as_ref()
                .expect("model checked")
                .analyze_watchlist(&prompt, &quotes, &run.missing)
                .await
        }
        .await;
        match result {
            Ok(report) => run.report = Some(report),
            Err(error) => run.error = Some(error),
        }
        let mut runs = services.watch_analyses.0.lock().unwrap();
        if let Some(saved) = runs.iter_mut().find(|saved| saved.id == run.id) {
            *saved = run;
        }
    });
    Ok((StatusCode::ACCEPTED, Json(response)))
}

pub(super) async fn get(State(services): Shared, Path(id): Path<u64>) -> Reply<WatchAnalysis> {
    services
        .watch_analyses
        .0
        .lock()
        .unwrap()
        .iter()
        .find(|run| run.id == id)
        .cloned()
        .map(Json)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "分析已过期，请重新分析".into()))
}
