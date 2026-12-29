use super::{ApiError, Deserialize, Json, MAX_REQUEST, Path, Reply, Shared, State, StatusCode};
use quant_core::screener::{SentimentEdit, SentimentRules};

pub(super) async fn rules(State(services): Shared) -> Reply<SentimentRules> {
    Ok(Json(services.store.sentiment_rules()?))
}

#[derive(Deserialize)]
pub(super) struct Change {
    current: SentimentRules,
    next: SentimentRules,
}

pub(super) async fn apply(
    State(services): Shared,
    Json(input): Json<Change>,
) -> Reply<SentimentRules> {
    input.next.validate().map_err(ApiError::bad)?;
    if !services.store.apply_sentiment(input.current, input.next)? {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "参数已在其他设备修改，请重新打开并生成".into(),
        ));
    }
    Ok(Json(input.next))
}

#[derive(Deserialize)]
pub(super) struct Request {
    request: String,
}

pub(super) async fn start(
    State(services): Shared,
    Json(input): Json<Request>,
) -> Result<(StatusCode, Json<SentimentEdit>), ApiError> {
    let request = input.request.trim().to_owned();
    if request.is_empty() || request.chars().count() > MAX_REQUEST {
        return Err(ApiError::bad(format!(
            "请用 1 到 {MAX_REQUEST} 个字描述修改要求"
        )));
    }
    if services.model.is_none() {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "请先在管理端配置 AI 模型".into(),
        ));
    }
    let current = services.store.sentiment_rules()?;
    let id = services.store.start_sentiment_edit(current)?;
    tokio::spawn(async move {
        let _turn = services.ai_turn.acquire().await;
        let outcome = services
            .model
            .as_ref()
            .expect("model checked")
            .edit_sentiment(current, request)
            .await;
        if let Err(error) = services.store.finish_sentiment_edit(id, outcome) {
            eprintln!("sentiment edit {id}: {error}");
        }
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(SentimentEdit {
            id,
            current,
            proposal: None,
            error: None,
        }),
    ))
}

pub(super) async fn edit(State(services): Shared, Path(id): Path<i64>) -> Reply<SentimentEdit> {
    services
        .store
        .sentiment_edit(id)?
        .map(Json)
        .ok_or_else(ApiError::missing)
}
