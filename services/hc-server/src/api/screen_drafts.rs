use super::{
    ApiError, Deserialize, Json, MAX_REQUEST, NaiveDate, Path, Reply, Screen, Services, Shared,
    State, StatusCode, blocking,
};
use crate::ai::screener;
use quant_core::screener::{ScreenDraft, ScreenPlan};

#[derive(Deserialize)]
pub(super) struct Request {
    request: String,
    #[serde(default)]
    current: Screen,
}

pub(super) async fn start(
    State(services): Shared,
    Json(input): Json<Request>,
) -> Result<(StatusCode, Json<ScreenDraft>), ApiError> {
    let request = input.request.trim().to_owned();
    if request.is_empty() || request.chars().count() > MAX_REQUEST {
        return Err(ApiError::bad(format!(
            "请用 1 到 {MAX_REQUEST} 个字描述选股想法"
        )));
    }
    if input.current.ranges.len() > screener::METRICS.len() {
        return Err(ApiError::bad("当前筛选条件过多"));
    }
    let model = services.model.as_ref().ok_or_else(|| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "请先在管理端配置 AI 模型".into(),
        )
    })?;
    let (date, _) = services
        .store
        .latest_screen()?
        .ok_or_else(|| ApiError::bad("请先同步选股数据"))?;
    let draft = services
        .store
        .start_screen_draft(date, &request, &model.name)?;
    let id = draft.id;
    tokio::spawn(async move {
        let outcome = generate(&services, date, request, input.current).await;
        if let Err(error) = services.store.finish_screen_draft(id, outcome) {
            eprintln!("screen draft {id}: {error}");
        }
    });
    Ok((StatusCode::ACCEPTED, Json(draft)))
}

async fn generate(
    services: &Services,
    date: NaiveDate,
    request: String,
    current: Screen,
) -> Result<ScreenPlan, String> {
    let _turn = services.ai_turn.acquire().await;
    let store = services.store.clone();
    let index = services
        .market
        .limit_up_index(
            services
                .store
                .sentiment_rules()
                .map_err(|_| "读取情绪参数失败")?,
        )
        .await
        .filter(|quote| quote.date == date);
    let (question, rows) = blocking(move || {
        let mut rows = store.screen_rows(date).map_err(|_| "读取选股数据失败")?;
        store
            .add_reclaims(date, &mut rows, true)
            .map_err(|_| "读取反包形态失败")?;
        if rows.is_empty() {
            return Err("选股数据已更新，请重新生成");
        }
        let effect = store
            .fund_effect(date, &rows)
            .map_err(|_| "读取成交额失败")?;
        Ok((
            screener::question(date, &rows, &request, &current, index, effect),
            rows,
        ))
    })
    .await?;
    services
        .model
        .as_ref()
        .expect("model checked")
        .screen_plan(question, &rows)
        .await
}

pub(super) async fn get(State(services): Shared, Path(id): Path<i64>) -> Reply<ScreenDraft> {
    services
        .store
        .screen_draft(id)?
        .map(Json)
        .ok_or_else(ApiError::missing)
}

#[derive(Deserialize)]
pub(super) struct Save {
    saved: bool,
}

pub(super) async fn save(
    State(services): Shared,
    Path(id): Path<i64>,
    Json(input): Json<Save>,
) -> Reply<ScreenDraft> {
    services
        .store
        .save_screen_draft(id, input.saved)?
        .map(Json)
        .ok_or_else(ApiError::missing)
}

pub(super) async fn saved(State(services): Shared) -> Reply<Vec<ScreenDraft>> {
    Ok(Json(services.store.saved_screens()?))
}
