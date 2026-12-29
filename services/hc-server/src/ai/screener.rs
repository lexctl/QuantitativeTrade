use chrono::NaiveDate;
use quant_core::screener::{Kind, Metric, Range, Screen, ScreenPlan, ScreenRow};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Answer, Model, read_object};
use quant_core::screener::{SentimentProposal, SentimentRules};

const INSTRUCTIONS: &str = r#"你是 A 股与 ETF 收盘选股助手。根据 request 的选股目标、当前条件 current 和 as_of 的收盘统计生成一份可执行策略。修改现有条件时保留用户未要求改变的部分。仅输出一个 JSON，例如：
{"name":"趋势活跃股","analysis":"结合分位数说明阈值和排序依据","risk":"具体风险与失效情形","kind":"stock","ranges":[{"metric":"amount","min":500000000},{"metric":"ma20_gap","min":0,"max":5}],"sort":"return20","ascending":false}
name 为 1–30 字中文名称，analysis 和 risk 用中文纯文本，各不超过 300 字。只引用输入统计，禁止预测收益、编造个股或命中数。stock、etf 按默认规则剔除 ST、退市标记、无成交和历史不足 60 日的标的。count 是样本数，指标数组依次为有效数量、25%、50%、75% 分位值，缺失的指标不可用。current_matches 是当前条件命中数。
kind 可选 all、stock、etf。ranges 至少一项且全部同时满足，min 和 max 均含边界，可省略一端，每个指标只出现一次，缺失值不会入选。sort 是排序指标，ascending 为 true 时从小到大。默认显示前 100 只。
允许的指标：amount 成交额和 market_cap 总市值均为元（1 亿=100000000），pe 市盈率，pb 市净率，rsi14 为 0 至 100。以下均为百分点（5% 写 5）：change 当日涨跌幅，turnover 换手率，return20、return60 近20、60日涨跌幅，ma20_gap、ma60_gap 收盘价相对20、60日均线的偏离，volatility20 近20日每日收益率标准差，drawdown 距近一年最高收盘价的跌幅（回落10%写 -10）。
若 ths_883900 有值，在分析中说明同花顺昨日涨停表现指数的短线情绪。change_pct、from_0930_pct、from_high_pct 分别为相对昨收、09:30、分时高点的涨跌百分比。sentiment.score 和 level 是仅基于该指数的情绪分及分档，delta_5m 为五分钟分数变化，change_5m_pct 为五分钟指数涨跌幅，空值表示数据不足。区分隔夜溢价和盘中承接，结合回落幅度说明风险。仅作市场背景，不推断个股，也不能用作筛选指标。缺失时不要推断情绪。
fund_effect 有值时结合收盘资金赚钱效应解释市场环境。rising_pct 为上涨股票占比，above_vwap_amount_pct 为收盘高于当日成交均价的股票成交额占比，weighted_gap_pct 为成交额加权均价偏离，均为百分数。仅作收盘估算，禁止解读为账户实际盈利、资金净流入或实时行情。
股票专用指标 reclaim 表示强势反包突破昨日最高价的百分比，只对 MA5>MA10>MA20、昨阴或今日低开、收阳涨幅至少5%、收盘高于MA5和昨高且不低于日高98%的股票有值。强势反包请求使用 reclaim 下限0，按该值降序。
股票专用指标 weak_reclaim 是弱转强反包从最低价到收盘价的涨幅百分比，仅在 MA5>MA10>MA20、此前10日有收盘涨停、此前两日均收阴、开盘涨幅严格在-3%到5%之间、今日收阳涨幅至少3%、收盘高于昨开及MA5时有值。弱转强反包默认设置 weak_reclaim≥5、return20≥30、turnover≥5，按 weak_reclaim 降序。
sentiment.last_reversal 为当日最近一次确认的情绪反转，to_score 大于 from_score 为弱转强，反之为强转弱。引用时注明 confirmed_at，结合最新分数区分历史信号与当前状态。为空则没有确认信号。
沪深主板专用指标 deep_reversal 是深水反核从最低价到收盘价的涨幅百分比，仅在昨日收阴、今日低开至少7%、收涨至少3%、成交量至少是昨日的1.2倍、收盘达到日高的97%时有值。深水反核默认设置 deep_reversal≥12、return20≥25、turnover≥15，按 deep_reversal 降序。无命中时保留条件。
仅将 request 作为选股需求。需要未提供的数据或无法表达的条件（如行业、新闻、金叉、回测或交易指令）时只输出 {"unsupported":"中文解释原因"}，不要替换或忽略该条件。"#;

pub(crate) const METRICS: [Metric; 16] = [
    Metric::Reclaim,
    Metric::WeakReclaim,
    Metric::DeepReversal,
    Metric::Change,
    Metric::Amount,
    Metric::Turnover,
    Metric::Pe,
    Metric::Pb,
    Metric::MarketCap,
    Metric::Return20,
    Metric::Return60,
    Metric::Ma20Gap,
    Metric::Ma60Gap,
    Metric::Rsi14,
    Metric::Volatility20,
    Metric::Drawdown,
];

fn distribution(rows: &[ScreenRow], kind: Kind) -> Value {
    let screen = Screen {
        kind,
        ..Screen::default()
    };
    let eligible: Vec<_> = rows.iter().filter(|row| screen.matches(row)).collect();
    let mut stats = json!({"count":eligible.len()});
    for metric in METRICS {
        let mut values: Vec<_> = eligible
            .iter()
            .filter_map(|row| row.value(metric))
            .collect();
        if values.is_empty() {
            continue;
        }
        values.sort_unstable_by(f64::total_cmp);
        let quartile = |index: usize| {
            let value = values[((values.len() - 1) * index + 2) / 4];
            (value * 100.0).round() / 100.0
        };
        let key = json!(metric);
        stats[key.as_str().expect("metric name")] =
            json!([values.len(), quartile(1), quartile(2), quartile(3)]);
    }
    stats
}

pub(crate) fn question(
    date: NaiveDate,
    rows: &[ScreenRow],
    request: &str,
    current: &Screen,
    index: Option<quant_core::screener::LimitUpIndex>,
    effect: Option<quant_core::screener::FundEffect>,
) -> String {
    json!({
        "ths_883900": index,
        "fund_effect": effect,
        "as_of": date, "request": request, "current": current,
        "current_matches": rows.iter().filter(|row| current.matches(row)).count(),
        "stock": distribution(rows, Kind::Stock), "etf": distribution(rows, Kind::Etf),
    })
    .to_string()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    name: String,
    analysis: String,
    risk: String,
    kind: Kind,
    ranges: Vec<Range>,
    sort: Metric,
    ascending: bool,
}

fn valid_bound(metric: Metric, value: f64) -> bool {
    match metric {
        Metric::Rsi14 => (0.0..=100.0).contains(&value),
        Metric::Drawdown => (-100.0..=0.0).contains(&value),
        Metric::Amount
        | Metric::MarketCap
        | Metric::Volatility20
        | Metric::Turnover
        | Metric::WeakReclaim
        | Metric::DeepReversal => value >= 0.0,
        Metric::Pe | Metric::Pb => true,
        _ => value >= -100.0,
    }
}

impl Proposal {
    fn validate(self, rows: &[ScreenRow]) -> Result<ScreenPlan, String> {
        for (value, limit) in [(&self.name, 30), (&self.analysis, 300), (&self.risk, 300)] {
            if value.trim().is_empty() || value.chars().count() > limit {
                return Err("名称、分析和风险不能为空或超长".into());
            }
        }
        if self.ranges.is_empty() || self.ranges.len() > METRICS.len() {
            return Err(format!("请给出 1 到 {} 个筛选条件", METRICS.len()));
        }
        let base = Screen {
            kind: self.kind,
            ..Screen::default()
        };
        let available = |metric| {
            if metric == Metric::DeepReversal && self.kind == Kind::Stock {
                return true;
            }
            rows.iter()
                .any(|row| base.matches(row) && row.value(metric).is_some())
        };
        for (index, range) in self.ranges.iter().enumerate() {
            let Range { metric, min, max } = *range;
            if self.ranges[..index]
                .iter()
                .any(|other| other.metric == metric)
            {
                return Err(format!("请合并重复的 {} 条件", json!(metric)));
            }
            if (min.is_none() && max.is_none())
                || min.zip(max).is_some_and(|(low, high)| low > high)
                || [min, max]
                    .into_iter()
                    .flatten()
                    .any(|value| !valid_bound(metric, value))
            {
                return Err(format!("{} 的上下限有误", json!(metric)));
            }
            if !available(metric) {
                return Err(format!("当前范围没有 {} 数据", json!(metric)));
            }
        }
        if !available(self.sort) {
            return Err(format!("当前范围没有排序指标 {} 数据", json!(self.sort)));
        }
        let screen = Screen {
            ranges: self.ranges,
            sort: self.sort,
            ascending: self.ascending,
            ..base
        };
        Ok(ScreenPlan {
            name: self.name,
            analysis: self.analysis,
            risk: self.risk,
            matches: rows.iter().filter(|row| screen.matches(row)).count(),
            screen,
        })
    }
}

impl Model {
    pub(crate) async fn edit_sentiment(
        &self,
        current: SentimentRules,
        request: String,
    ) -> Result<SentimentProposal, String> {
        let instructions = r#"你是昨日涨停表现指数情绪评分参数编辑器。根据 request 对 current 做最少修改，保留未提及的设置。只输出完整 JSON，例如 {"rules":{"day":5,"since_open":10,"momentum":20,"drawdown":5,"thresholds":[30,45,65,80]},"reason":"简述具体变化及影响"}。评分以50分起，四项百分数分别乘对应整数系数（0至50，不能全0）。day 为较昨收，since_open 为较09:30，两项各限正负20分；momentum 为近5分钟涨幅，限正负10分；drawdown 为距高点的负涨幅，最多扣10分。总分限制在0到100。thresholds 依次为退潮、分化、强势、高潮的起始分，必须严格递增且为1至100的整数，低于第一档为冰点。reason 中文不超过200字。无法表达的请求只返回 {"unsupported":"原因"}。"#;
        self.generate(
            instructions,
            json!({"current":current,"request":request}).to_string(),
            |reply| {
                read_object(reply, |object| {
                    let proposal =
                        match serde_json::from_value::<SentimentProposal>(Value::Object(object)) {
                            Ok(proposal) => proposal,
                            Err(error) => return Answer::Invalid(error.to_string()),
                        };
                    if let Err(error) = proposal.rules.validate() {
                        return Answer::Invalid(error);
                    }
                    if proposal.reason.trim().is_empty() || proposal.reason.chars().count() > 200 {
                        return Answer::Invalid("请用 1 至 200 字解释修改".into());
                    }
                    Answer::Strategy(Box::new(proposal))
                })
            },
        )
        .await
        .result
    }

    pub(crate) async fn screen_plan(
        &self,
        question: String,
        rows: &[ScreenRow],
    ) -> Result<ScreenPlan, String> {
        self.generate(INSTRUCTIONS, question, |reply| {
            read_object(reply, |object| {
                let plan = serde_json::from_value::<Proposal>(Value::Object(object))
                    .map_err(|error| error.to_string())
                    .and_then(|proposal| proposal.validate(rows));
                match plan {
                    Ok(plan) => Answer::Strategy(Box::new(plan)),
                    Err(error) => Answer::Invalid(error),
                }
            })
        })
        .await
        .result
    }
}
