use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: i64,
    pub date: NaiveDate,
    pub time: NaiveTime,
    pub symbol: String,
    pub name: String,
    pub reason: String,
    pub price: Option<f64>,
    pub close: Option<f64>,
    pub unread: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pulse {
    pub date: NaiveDate,
    pub index: Option<crate::screener::LimitUpIndex>,
    pub events: Vec<Event>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub symbols: Vec<String>,
    pub groups: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    Add {
        symbols: Vec<String>,
        group: Option<String>,
    },
    Create {
        name: String,
    },
    Rename {
        name: String,
        next: String,
    },
    Delete {
        name: String,
    },
    Remove {
        name: String,
        symbols: Vec<String>,
    },
}

impl Book {
    pub fn edit(&mut self, edit: Edit, max: usize) -> Result<(), String> {
        let new_name = |name: String| {
            let name = name.trim().to_owned();
            if name.is_empty()
                || name.chars().count() > 20
                || name.chars().any(char::is_control)
                || name == "全部自选"
            {
                Err("请填写 1 到 20 个字的分组名".to_owned())
            } else if self.groups.contains_key(&name) {
                Err("分组已存在".to_owned())
            } else {
                Ok(name)
            }
        };
        let missing = || "分组已变更，请刷新".to_owned();
        match edit {
            Edit::Create { name } => {
                let key = new_name(name)?;
                self.groups.insert(key, Vec::new());
            }
            Edit::Rename { name, next } => {
                let key = new_name(next)?;
                let members = self.groups.remove(&name).ok_or_else(missing)?;
                self.groups.insert(key, members);
            }
            Edit::Delete { name } => {
                self.groups.remove(&name).ok_or_else(missing)?;
            }
            Edit::Remove { name, symbols } => self
                .groups
                .get_mut(&name)
                .ok_or_else(missing)?
                .retain(|member| !symbols.contains(member)),
            Edit::Add { symbols, group } => {
                if symbols.is_empty()
                    || symbols.len() > max
                    || !symbols
                        .iter()
                        .all(|symbol| crate::strategy::is_symbol(symbol))
                {
                    return Err("请选择有效的股票或 ETF".into());
                }
                let mut ordered = self.symbols.clone();
                for symbol in &symbols {
                    if !ordered.contains(symbol) {
                        ordered.push(symbol.clone());
                    }
                }
                if ordered.len() > max {
                    return Err(format!("自选最多 {max} 只，请减少勾选数量"));
                }
                if let Some(name) = group {
                    let members = self.groups.get_mut(&name).ok_or_else(missing)?;
                    for symbol in symbols {
                        if !members.contains(&symbol) {
                            members.push(symbol);
                        }
                    }
                }
                self.symbols = ordered;
            }
        }
        Ok(())
    }
}
