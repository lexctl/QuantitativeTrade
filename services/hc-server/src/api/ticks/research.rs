use super::*;
use quant_core::{
    research::{Batch, Candidate, Factor, Request},
    screener::Kind,
};
use std::collections::HashMap;

#[derive(Deserialize)]
struct Ranked {
    #[serde(flatten)]
    candidate: Candidate,
    eligible: usize,
    samples_total: u64,
    rank_ic: Option<f64>,
    ic_days: usize,
}

impl Recorder {
    pub(super) fn compute(&self, request: Request) -> TickResult<Option<Batch>> {
        let mut reader = Connection::open(self.root.join("pending.sqlite"))?;
        let transaction = reader.transaction()?;
        let dates = transaction.prepare(
            "SELECT DISTINCT trading_day FROM sessions WHERE trading_day<=?1 ORDER BY trading_day DESC LIMIT ?2"
        )?.query_map(params![request.end.map(|date|date.to_string()).unwrap_or_else(||"9999-12-31".into()),request.days],
            |row|row.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        if dates.is_empty() {
            return Ok(None);
        }
        let id = format!("{:016x}", getrandom::u64().map_err(std::io::Error::other)?);
        let input = format!("research-{id}.ndjson");
        let path = self.root.join(&input);
        let result = (|| -> TickResult<_> {
            let mut files = Vec::new();
            let mut pending_days = 0;
            let mut writer = BufWriter::new(File::create(&path)?);
            for day in &dates {
                let date = day.parse::<NaiveDate>()?;
                if Self::write_day(&transaction, day, &mut writer)? > 0 {
                    pending_days += 1;
                } else {
                    files.push(format!("'trade_date={date}/snapshots.parquet'"));
                }
            }
            writer.flush()?;
            drop(writer);
            transaction.commit()?;
            let mut setup = String::from("SET threads=2; SET memory_limit='1GB';");
            let mut sources = Vec::new();
            if pending_days > 0 {
                setup = Self::samples_sql(&input);
                sources.push("SELECT received_at::DATE AS trade_date,* FROM samples".to_string());
            }
            if !files.is_empty() {
                sources.push(format!(
                    "SELECT * FROM read_parquet([{}], hive_partitioning=true)",
                    files.join(",")
                ));
            }
            let data = sources.join(" UNION ALL BY NAME ");
            let factor = match request.factor {
                Factor::Change => "change_pct",
                Factor::Imbalance => "imbalance",
                Factor::Amount => "amount",
                Factor::Amplitude => "amplitude_pct",
            };
            let kind = match request.kind {
                Kind::All => "true",
                Kind::Etf => "is_etf",
                Kind::Stock => "NOT is_etf",
            };
            let last = dates[0].parse::<NaiveDate>()?;
            let first = dates.last().unwrap().parse::<NaiveDate>()?;
            let sql = format!(
                include_str!("research.sql"),
                setup = setup,
                data = data,
                factor = factor,
                kind = kind,
                last = last,
                limit = request.limit,
                unfinished = settled_day(unix_now()).succ_opt().unwrap()
            );
            let output = self.run_sql(&sql)?;
            if output.trim_ascii().is_empty() {
                return Ok(None);
            }
            let ranked: Vec<Ranked> = serde_json::from_slice(&output)?;
            let Some(summary) = ranked.first() else {
                return Ok(None);
            };
            Ok(Some(Batch {
                id,
                request,
                first,
                last,
                days: dates.len(),
                pending_days,
                eligible: summary.eligible,
                samples: summary.samples_total,
                rank_ic: summary.rank_ic,
                ic_days: summary.ic_days,
                rows: ranked.into_iter().map(|item| item.candidate).collect(),
            }))
        })();
        let _ = fs::remove_file(path);
        result
    }
}

fn simulate(
    store: &Store,
    symbol: &str,
    template_name: &str,
    last: NaiveDate,
) -> Result<backtest::Metrics, String> {
    let mut history = store
        .history(symbol)
        .map_err(|_| "读取本地日线失败")?
        .ok_or("请先同步日线")?;
    history.bars.retain(|bar| bar.date <= last);
    if history.bars.len() < 60 {
        return Err("历史不足 60 日".into());
    }
    let spec = template::all(symbol)
        .into_iter()
        .find(|spec| spec.name == template_name)
        .ok_or("未知策略模板")?;
    let factors = adjustments(&history.bars, &history.factors)?;
    let config = BacktestConfig {
        start: Some(history.bars[history.bars.len().saturating_sub(250)].date),
        ..BacktestConfig::default()
    };
    Ok(backtest::run(&spec, &history.bars, &factors, &config)?.metrics)
}

pub(in crate::api) async fn batch(
    State(services): Shared,
    request: Result<Json<Request>, JsonRejection>,
) -> Reply<Batch> {
    let Json(request) = request.map_err(|_| ApiError::bad("检查日期、因子与筛选范围"))?;
    if !(1..=60).contains(&request.days) || !(1..=50).contains(&request.limit) {
        return Err(ApiError::bad("采样范围 1 至 60 日，最多回测 50 只"));
    }
    if !template::all("sh510300")
        .iter()
        .any(|spec| spec.name == request.template)
    {
        return Err(ApiError::bad("未知策略模板"));
    }
    let recorder = services.ticks.clone().ok_or_else(ApiError::missing)?;
    blocking(move || {
        let _permit = recorder
            .computing
            .try_acquire()
            .map_err(|_| ApiError(StatusCode::CONFLICT, "批量计算正在运行，请稍后重试".into()))?;
        let mut result = recorder
            .compute(request)
            .map_err(|error| {
                eprintln!("research: {error}");
                ApiError::internal("列存分析失败，请检查 DuckDB 和归档文件".into())
            })?
            .ok_or_else(|| ApiError::bad("没有匹配的快照，请检查筛选条件或在盘中加入自选"))?;
        let names: HashMap<_, _> = services
            .store
            .instruments()?
            .into_iter()
            .map(|item| (item.symbol, item.name))
            .collect();
        let cutoff = result.last.min(settled_day(unix_now()));
        for row in &mut result.rows {
            row.name = names.get(&row.symbol).cloned().unwrap_or_default();
            match simulate(
                &services.store,
                &row.symbol,
                &result.request.template,
                cutoff,
            ) {
                Ok(metrics) => row.metrics = Some(metrics),
                Err(error) => row.error = Some(error),
            }
        }
        *recorder.latest.lock().unwrap() = Some(result.clone());
        Ok(Json(result))
    })
    .await
}

#[derive(Deserialize)]
pub(in crate::api) struct ReviewRequest {
    id: String,
}

pub(in crate::api) async fn review(
    State(services): Shared,
    Json(request): Json<ReviewRequest>,
) -> Reply<String> {
    let recorder = services.ticks.as_ref().ok_or_else(ApiError::missing)?;
    let batch = recorder
        .latest
        .lock()
        .unwrap()
        .as_ref()
        .filter(|batch| batch.id == request.id)
        .cloned()
        .ok_or_else(|| {
            ApiError(
                StatusCode::CONFLICT,
                "研究结果已更新，请重新运行批量分析".into(),
            )
        })?;
    let model = services
        .model
        .as_ref()
        .ok_or_else(|| ApiError::bad("请先在服务管理中配置 AI 模型"))?;
    let _turn = services.ai_turn.try_acquire().map_err(|_| {
        ApiError(
            StatusCode::CONFLICT,
            "AI 正在执行其他任务，请稍后重试".into(),
        )
    })?;
    model
        .research_review(&batch)
        .await
        .map(Json)
        .map_err(|error| {
            eprintln!("research review: {error}");
            ApiError(
                StatusCode::BAD_GATEWAY,
                "AI 复盘失败，请检查模型连接后重试".into(),
            )
        })
}
