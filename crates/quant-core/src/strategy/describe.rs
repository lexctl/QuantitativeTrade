use super::spec::*;

/// Explains the whole strategy, a line per rule.
pub fn explain(spec: &StrategySpec) -> Vec<String> {
    let position = &spec.position;
    let percent = |value: f64| format!("{}%", (value * 1e4).round() / 1e2);
    let mut lines = vec![
        format!("买入：{}", describe(&spec.entry, &spec.params)),
        format!("卖出：{}", describe(&spec.exit, &spec.params)),
    ];
    if let Some(loss) = position.stop_loss {
        lines.push(format!("止损：收盘比买入价低 {}", percent(loss)));
    }
    if let Some(profit) = position.take_profit {
        lines.push(format!("止盈：收盘比买入价高 {}", percent(profit)));
    }
    lines.push(format!("仓位：最多 {}", percent(position.max)));
    lines
}

/// Explains a condition in Chinese, from the data and not from a model.
pub fn describe(condition: &Condition, params: &[Param]) -> String {
    let group = |of: &[Condition], word: &str| {
        let parts: Vec<String> = of
            .iter()
            .map(|child| match child {
                Condition::All { of } | Condition::Any { of } if of.len() > 1 => {
                    format!("（{}）", describe(child, params))
                }
                _ => describe(child, params),
            })
            .collect();
        parts.join(word)
    };
    match condition {
        Condition::All { of } => group(of, " 且 "),
        Condition::Any { of } => group(of, " 或 "),
        Condition::Not { of } => format!("不满足（{}）", describe(of, params)),
        Condition::Compare { left, op, right } => {
            let op = match op {
                Operator::Gt => "大于",
                Operator::Ge => "不低于",
                Operator::Lt => "小于",
                Operator::Le => "不高于",
                Operator::Eq => "等于",
                Operator::CrossAbove => "上穿",
                Operator::CrossBelow => "下穿",
            };
            format!("{} {op} {}", operand(left, params), operand(right, params))
        }
    }
}

fn operand(operand: &Operand, params: &[Param]) -> String {
    let param = |name: &str| {
        params
            .iter()
            .find(|p| p.name == name)
            .map_or_else(|| name.to_owned(), |p| p.default.to_string())
    };
    let scaled = |times: f64| match times {
        1.0 => String::new(),
        times => format!(" × {times}"),
    };
    let ago = |offset: u32| match offset {
        0 => String::new(),
        1 => "昨日".to_owned(),
        days => format!("{days} 日前"),
    };
    match operand {
        Operand::Number { value } => value.to_string(),
        Operand::Param { name } => param(name),
        Operand::Field {
            field,
            offset,
            times,
        } => format!("{}{}{}", ago(*offset), field_name(*field), scaled(*times)),
        Operand::Indicator {
            indicator,
            of,
            window,
            offset,
            times,
        } => {
            let days = match window {
                Some(Window::Bars(bars)) => bars.to_string(),
                Some(Window::Param { param: name }) => param(name),
                None => String::new(),
            };
            let of = field_name(*of);
            let name = match indicator {
                IndicatorName::Ma => format!("{days} 日{of}均线"),
                IndicatorName::Ema => format!("{days} 日{of}指数均线"),
                IndicatorName::Rsi => format!("{of} RSI({days})"),
                IndicatorName::Highest => format!("{days} 日最高{of}"),
                IndicatorName::Lowest => format!("{days} 日最低{of}"),
                IndicatorName::Std => format!("{days} 日{of}标准差"),
                IndicatorName::Ret => format!("{days} 日{of}涨跌幅"),
                IndicatorName::Atr => format!("ATR({days})"),
                IndicatorName::MacdDif => "MACD DIF".to_owned(),
                IndicatorName::MacdDea => "MACD DEA".to_owned(),
                IndicatorName::BollUpper => format!("{of}布林上轨({days})"),
                IndicatorName::BollLower => format!("{of}布林下轨({days})"),
            };
            let until = match offset {
                0 => String::new(),
                _ => format!("截至{}的 ", ago(*offset)),
            };
            format!("{until}{name}{}", scaled(*times))
        }
    }
}

fn field_name(field: Field) -> &'static str {
    match field {
        Field::Close => "收盘价",
        Field::Open => "开盘价",
        Field::High => "最高价",
        Field::Low => "最低价",
        Field::Volume => "成交量",
    }
}
