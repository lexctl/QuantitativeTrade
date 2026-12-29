use crate::strategy::*;

pub fn all(symbol: &str) -> Vec<StrategySpec> {
    let mut templates = vec![
        dual_ma(symbol),
        macd(symbol),
        breakout(symbol),
        rsi_reversion(symbol),
    ];
    if !crate::symbol::is_etf(symbol) {
        templates.push(reclaim(symbol));
    }
    templates
}

pub fn reclaim(symbol: &str) -> StrategySpec {
    use Field::{Close, High, Open};
    use Operator::{Ge, Gt, Lt};
    let price = |field, offset, times| Operand::Field {
        field,
        offset,
        times,
    };
    let close = || price(Close, 0, 1.0);
    let ma = |name| indicator(IndicatorName::Ma, Some(name), 0);
    strategy(
        "强势反包",
        symbol,
        vec![
            param("fast", 5.0, 2.0, 10.0),
            param("middle", 10.0, 5.0, 20.0),
            param("slow", 20.0, 10.0, 60.0),
        ],
        Condition::All {
            of: vec![
                compare(ma("fast"), Gt, ma("middle")),
                compare(ma("middle"), Gt, ma("slow")),
                compare(close(), Gt, ma("fast")),
                Condition::Any {
                    of: vec![
                        compare(price(Close, 1, 1.0), Lt, price(Open, 1, 1.0)),
                        compare(price(Open, 0, 1.0), Lt, price(Close, 1, 1.0)),
                    ],
                },
                compare(close(), Gt, price(Open, 0, 1.0)),
                compare(close(), Ge, price(Close, 1, 1.05)),
                compare(close(), Gt, price(High, 1, 1.0)),
                compare(close(), Ge, price(High, 0, 0.98)),
            ],
        },
        compare(close(), Lt, ma("fast")),
    )
}

pub fn dual_ma(symbol: &str) -> StrategySpec {
    let line = |name| indicator(IndicatorName::Ma, Some(name), 0);
    strategy(
        "双均线",
        symbol,
        vec![
            param("fast", 5.0, 2.0, 60.0),
            param("slow", 20.0, 5.0, 250.0),
        ],
        compare(line("fast"), Operator::CrossAbove, line("slow")),
        compare(line("fast"), Operator::CrossBelow, line("slow")),
    )
}

pub fn macd(symbol: &str) -> StrategySpec {
    let dif = || indicator(IndicatorName::MacdDif, None, 0);
    let dea = || indicator(IndicatorName::MacdDea, None, 0);
    strategy(
        "MACD",
        symbol,
        Vec::new(),
        compare(dif(), Operator::CrossAbove, dea()),
        compare(dif(), Operator::CrossBelow, dea()),
    )
}

pub fn breakout(symbol: &str) -> StrategySpec {
    let close = || Operand::Field {
        field: Field::Close,
        offset: 0,
        times: 1.0,
    };
    strategy(
        "通道突破",
        symbol,
        vec![
            param("up", 20.0, 5.0, 120.0),
            param("down", 10.0, 3.0, 120.0),
        ],
        compare(
            close(),
            Operator::Gt,
            indicator(IndicatorName::Highest, Some("up"), 1),
        ),
        compare(
            close(),
            Operator::Lt,
            indicator(IndicatorName::Lowest, Some("down"), 1),
        ),
    )
}

pub fn rsi_reversion(symbol: &str) -> StrategySpec {
    let rsi = || indicator(IndicatorName::Rsi, Some("period"), 0);
    let level = |name: &str| Operand::Param {
        name: name.to_owned(),
    };
    strategy(
        "RSI 均值回归",
        symbol,
        vec![
            param("period", 14.0, 2.0, 60.0),
            param("low", 30.0, 5.0, 50.0),
            param("high", 70.0, 50.0, 95.0),
        ],
        compare(rsi(), Operator::Lt, level("low")),
        compare(rsi(), Operator::Gt, level("high")),
    )
}

fn strategy(
    name: &str,
    symbol: &str,
    params: Vec<Param>,
    entry: Condition,
    exit: Condition,
) -> StrategySpec {
    StrategySpec {
        version: VERSION,
        name: name.to_owned(),
        symbol: symbol.to_owned(),
        params,
        entry,
        exit,
        position: Position::default(),
    }
}

fn param(name: &str, default: f64, min: f64, max: f64) -> Param {
    Param {
        name: name.to_owned(),
        default,
        min,
        max,
    }
}

fn indicator(indicator: IndicatorName, window: Option<&str>, offset: u32) -> Operand {
    Operand::Indicator {
        indicator,
        of: Field::Close,
        window: window.map(|param| Window::Param {
            param: param.to_owned(),
        }),
        offset,
        times: 1.0,
    }
}

fn compare(left: Operand, op: Operator, right: Operand) -> Condition {
    Condition::Compare { left, op, right }
}
