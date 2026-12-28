use std::{collections::HashMap, fmt};

use serde::{Deserialize, Serialize};

use super::spec::*;

const MAX_WINDOW: u32 = 500;
const MAX_DEPTH: usize = 8;
const MAX_COMPARISONS: usize = 32;
const MAX_PARAMS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationError {
    pub path: String,
    pub message: String,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}：{}", self.path, self.message)
    }
}

/// Parses and validates; unknown keys are refused.
pub fn parse(json: &str) -> Result<StrategySpec, Vec<ValidationError>> {
    let spec: StrategySpec = serde_json::from_str(json).map_err(|error| {
        vec![ValidationError {
            path: "strategy".to_owned(),
            message: format!("格式不正确：{error}"),
        }]
    })?;
    let errors = validate(&spec);
    if errors.is_empty() {
        Ok(spec)
    } else {
        Err(errors)
    }
}

pub fn validate(spec: &StrategySpec) -> Vec<ValidationError> {
    let mut check = Check {
        errors: Vec::new(),
        params: HashMap::new(),
        comparisons: 0,
    };
    if spec.version != VERSION {
        check.fail("version", format!("只支持版本 {VERSION}"));
    }
    if spec.name.trim().is_empty() || spec.name.chars().count() > 60 {
        check.fail("name", "名称应为 1 到 60 个字");
    }
    if !is_symbol(&spec.symbol) {
        check.fail("symbol", "代码应为 sh 或 sz 加 6 位数字");
    }
    if !(0.05..=1.0).contains(&spec.position.max) {
        check.fail("position.max", "仓位应在 0.05 到 1 之间");
    }
    for (path, limit, most) in [
        ("position.stop_loss", spec.position.stop_loss, 0.9),
        ("position.take_profit", spec.position.take_profit, 10.0),
    ] {
        if limit.is_some_and(|limit| !(0.001..=most).contains(&limit)) {
            check.fail(
                path,
                format!("应为 0.001 到 {most} 之间的小数，5% 写作 0.05"),
            );
        }
    }
    check.params(&spec.params);
    check.condition("entry", &spec.entry, 0);
    check.condition("exit", &spec.exit, 0);
    if check.comparisons > MAX_COMPARISONS {
        check.fail("strategy", format!("最多 {MAX_COMPARISONS} 个比较条件"));
    }
    check.errors
}

pub fn is_symbol(symbol: &str) -> bool {
    symbol
        .strip_prefix("sh")
        .or_else(|| symbol.strip_prefix("sz"))
        .is_some_and(|code| code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()))
}

struct Check<'a> {
    errors: Vec<ValidationError>,
    params: HashMap<&'a str, &'a Param>,
    comparisons: usize,
}

impl<'a> Check<'a> {
    fn fail(&mut self, path: &str, message: impl Into<String>) {
        self.errors.push(ValidationError {
            path: path.to_owned(),
            message: message.into(),
        });
    }

    fn params(&mut self, params: &'a [Param]) {
        if params.len() > MAX_PARAMS {
            self.fail("params", format!("最多 {MAX_PARAMS} 个参数"));
        }
        for param in params {
            let path = format!("params.{}", param.name);
            let mut letters = param.name.chars();
            if !letters.next().is_some_and(|c| c.is_ascii_alphabetic())
                || !letters.all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                self.fail(&path, "参数名应以字母开头，只含字母、数字和下划线");
            }
            // A NaN is in no range.
            if !(param.min..=param.max).contains(&param.default)
                || !param.min.is_finite()
                || !param.max.is_finite()
            {
                self.fail(&path, "应满足 min <= default <= max");
            }
            if self.params.insert(&param.name, param).is_some() {
                self.fail(&path, "参数名重复");
            }
        }
    }

    fn condition(&mut self, path: &str, condition: &Condition, depth: usize) {
        if depth > MAX_DEPTH {
            return self.fail(path, format!("条件最多嵌套 {MAX_DEPTH} 层"));
        }
        match condition {
            Condition::All { of } | Condition::Any { of } => {
                if of.is_empty() {
                    self.fail(path, "条件组不能为空");
                }
                for (i, child) in of.iter().enumerate() {
                    self.condition(&format!("{path}.of[{i}]"), child, depth + 1);
                }
            }
            Condition::Not { of } => self.condition(&format!("{path}.of"), of, depth + 1),
            Condition::Compare { left, right, .. } => {
                self.comparisons += 1;
                self.operand(&format!("{path}.left"), left);
                self.operand(&format!("{path}.right"), right);
                let constant =
                    |o: &Operand| matches!(o, Operand::Number { .. } | Operand::Param { .. });
                if constant(left) && constant(right) {
                    self.fail(path, "至少一侧应为行情或指标");
                }
            }
        }
    }

    fn operand(&mut self, path: &str, operand: &Operand) {
        match operand {
            Operand::Number { value } => {
                if !value.is_finite() {
                    self.fail(path, "数值无效");
                }
            }
            Operand::Param { name } => {
                if !self.params.contains_key(name.as_str()) {
                    self.fail(path, format!("未定义参数 {name}"));
                }
            }
            Operand::Field { offset, times, .. } => self.scale(path, *offset, *times),
            Operand::Indicator {
                indicator,
                window,
                offset,
                times,
                ..
            } => {
                self.scale(path, *offset, *times);
                self.window(&format!("{path}.window"), *indicator, window.as_ref());
            }
        }
    }

    fn scale(&mut self, path: &str, offset: u32, times: f64) {
        if !(times > 0.0 && times <= 100.0) {
            self.fail(path, "times 应大于 0 且不超过 100");
        }
        if offset > MAX_WINDOW {
            self.fail(path, format!("offset 最多 {MAX_WINDOW}"));
        }
    }

    fn window(&mut self, path: &str, indicator: IndicatorName, window: Option<&Window>) {
        let allowed = 1.0..=f64::from(MAX_WINDOW);
        match (indicator.has_window(), window) {
            (false, None) => {}
            (false, Some(_)) => self.fail(path, "MACD 固定为 12/26/9，不能设置周期"),
            (true, None) => self.fail(path, "缺少周期"),
            (true, Some(Window::Bars(bars))) => {
                if !allowed.contains(&f64::from(*bars)) {
                    self.fail(path, format!("周期应在 1 到 {MAX_WINDOW} 之间"));
                }
            }
            (true, Some(Window::Param { param })) => match self.params.get(param.as_str()) {
                None => self.fail(path, format!("未定义参数 {param}")),
                Some(p) => {
                    if !allowed.contains(&p.min)
                        || !allowed.contains(&p.max)
                        || p.default.fract() != 0.0
                    {
                        self.fail(
                            path,
                            format!("用作周期的参数应为整数，范围在 1 到 {MAX_WINDOW} 之间"),
                        );
                    }
                }
            },
        }
    }
}
