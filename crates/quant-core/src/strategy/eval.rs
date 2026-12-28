use std::collections::HashMap;

use super::spec::*;
use crate::{
    indicator::{self, Values},
    series::Series,
};

/// Judges a strategy's conditions on the days of a series.
pub struct Evaluator<'a> {
    series: &'a Series,
    params: HashMap<&'a str, f64>,
    indicators: HashMap<(IndicatorName, Field, usize), Values>,
}

impl<'a> Evaluator<'a> {
    pub fn new(spec: &'a StrategySpec, series: &'a Series) -> Result<Self, String> {
        let mut evaluator = Self {
            series,
            params: spec
                .params
                .iter()
                .map(|p| (p.name.as_str(), p.default))
                .collect(),
            indicators: HashMap::new(),
        };
        evaluator.prepare(&spec.entry)?;
        evaluator.prepare(&spec.exit)?;
        Ok(evaluator)
    }

    fn prepare(&mut self, condition: &Condition) -> Result<(), String> {
        match condition {
            Condition::All { of } | Condition::Any { of } => {
                of.iter().try_for_each(|child| self.prepare(child))
            }
            Condition::Not { of } => self.prepare(of),
            Condition::Compare { left, right, .. } => {
                for operand in [left, right] {
                    let Operand::Indicator {
                        indicator,
                        of,
                        window,
                        ..
                    } = operand
                    else {
                        continue;
                    };
                    let key = (*indicator, *of, self.window(window.as_ref())?);
                    if !self.indicators.contains_key(&key) {
                        self.indicators
                            .insert(key, self.compute(key.0, key.1, key.2));
                    }
                }
                Ok(())
            }
        }
    }

    fn window(&self, window: Option<&Window>) -> Result<usize, String> {
        match window {
            None => Ok(0),
            Some(Window::Bars(bars)) => Ok(*bars as usize),
            Some(Window::Param { param }) => self
                .params
                .get(param.as_str())
                .map(|value| *value as usize)
                .ok_or_else(|| format!("未定义参数 {param}")),
        }
    }

    fn compute(&self, name: IndicatorName, of: Field, window: usize) -> Values {
        let series = self.series;
        let source = self.source(of);
        match name {
            IndicatorName::Ma => indicator::ma(source, window),
            IndicatorName::Ema => indicator::ema(source, window),
            IndicatorName::Rsi => indicator::rsi(source, window),
            IndicatorName::Highest => indicator::highest(source, window),
            IndicatorName::Lowest => indicator::lowest(source, window),
            IndicatorName::Std => indicator::stddev(source, window),
            IndicatorName::Ret => indicator::change(source, window),
            IndicatorName::Atr => indicator::atr(&series.high, &series.low, &series.close, window),
            IndicatorName::MacdDif => indicator::macd(&series.close).0,
            IndicatorName::MacdDea => indicator::macd(&series.close).1,
            IndicatorName::BollUpper => indicator::bollinger(source, window).0,
            IndicatorName::BollLower => indicator::bollinger(source, window).1,
        }
    }

    fn source(&self, field: Field) -> &'a [f64] {
        match field {
            Field::Open => &self.series.open,
            Field::High => &self.series.high,
            Field::Low => &self.series.low,
            Field::Close => &self.series.close,
            Field::Volume => &self.series.volume,
        }
    }

    /// `None` while an indicator the answer depends on has too little history.
    pub fn eval(&self, condition: &Condition, day: usize) -> Option<bool> {
        match condition {
            Condition::All { of } => self.group(of, day, false),
            Condition::Any { of } => self.group(of, day, true),
            Condition::Not { of } => self.eval(of, day).map(|value| !value),
            Condition::Compare { left, op, right } => {
                let at = |day| Some((self.value(left, day)?, self.value(right, day)?));
                let (l, r) = at(day)?;
                Some(match op {
                    Operator::Gt => l > r,
                    Operator::Ge => l >= r,
                    Operator::Lt => l < r,
                    Operator::Le => l <= r,
                    Operator::Eq => l == r,
                    Operator::CrossAbove => {
                        let (before_l, before_r) = at(day.checked_sub(1)?)?;
                        before_l <= before_r && l > r
                    }
                    Operator::CrossBelow => {
                        let (before_l, before_r) = at(day.checked_sub(1)?)?;
                        before_l >= before_r && l < r
                    }
                })
            }
        }
    }

    /// One child equal to `decisive` settles the group, whatever is unknown.
    fn group(&self, of: &[Condition], day: usize, decisive: bool) -> Option<bool> {
        let mut unknown = false;
        for child in of {
            match self.eval(child, day) {
                Some(value) if value == decisive => return Some(decisive),
                Some(_) => {}
                None => unknown = true,
            }
        }
        (!unknown).then_some(!decisive)
    }

    fn value(&self, operand: &Operand, day: usize) -> Option<f64> {
        let factor = *self.series.factors.get(day)?;
        // From the adjusted scale to what the day itself traded at.
        let real = |value: f64, field: Field| match field {
            Field::Volume => value * factor,
            _ => value / factor,
        };
        match operand {
            Operand::Number { value } => Some(*value),
            Operand::Param { name } => self.params.get(name.as_str()).copied(),
            Operand::Field {
                field,
                offset,
                times,
            } => {
                let at = day.checked_sub(*offset as usize)?;
                Some(real(self.source(*field)[at], *field) * times)
            }
            Operand::Indicator {
                indicator,
                of,
                window,
                offset,
                times,
            } => {
                let at = day.checked_sub(*offset as usize)?;
                let key = (*indicator, *of, self.window(window.as_ref()).ok()?);
                let value = (*self.indicators.get(&key)?.get(at)?)?;
                let value = match indicator {
                    IndicatorName::Rsi | IndicatorName::Ret => value,
                    IndicatorName::Atr | IndicatorName::MacdDif | IndicatorName::MacdDea => {
                        real(value, Field::Close)
                    }
                    _ => real(value, *of),
                };
                Some(value * times)
            }
        }
    }
}
