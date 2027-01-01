use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Tape {
    #[serde(default)]
    pub time: Option<NaiveTime>,
    pub price: f64,
    pub change: f64,
    pub opening: Option<f64>,
    pub ratio: Option<f64>,
    pub amount: f64,
    pub high: f64,
    pub sealed: bool,
    #[serde(default)]
    pub down: bool,
    pub broken: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Entry {
    pub symbol: String,
    pub name: String,
    pub hour: Option<u16>,
    pub day: Option<u16>,
    pub east: Option<u16>,
    #[serde(default)]
    pub snow: Option<u16>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub changes: [Option<f64>; 3],
    #[serde(default)]
    pub heat: Option<f64>,
    pub themes: Vec<String>,
    pub tape: Option<Tape>,
    pub rank: u16,
    pub delta: [Option<i16>; 3],
    pub first: Option<u16>,
    pub best: u16,
    pub streak: u16,
    pub signals: Vec<String>,
    pub height: Option<u32>,
    pub reversal: bool,
}

impl Entry {
    pub fn score(&self) -> u16 {
        let points = |rank: Option<u16>| 101u16.saturating_sub(rank.unwrap_or(101));
        points(self.hour) + 4 * points(self.day) + 4 * points(self.east) + points(self.snow)
    }
    pub fn percent_score(&self) -> f64 {
        self.heat.unwrap_or_else(|| self.score() as f64 / 10.)
    }
    pub fn ranks(&self) -> [Option<u16>; 4] {
        [self.hour, self.day, self.east, self.snow]
    }
    pub fn coverage(&self) -> usize {
        self.ranks().into_iter().flatten().count()
    }
    pub fn average(&self) -> f64 {
        self.ranks().into_iter().flatten().sum::<u16>() as f64 / self.coverage().max(1) as f64
    }
    pub fn consensus(&self) -> Option<u16> {
        Some((100. / (1. + self.deviation()? / 7.)).round() as u16)
    }
    pub fn deviation(&self) -> Option<f64> {
        let count = self.coverage();
        if count < 2 {
            return None;
        }
        let mean = self.average();
        let variance = self
            .ranks()
            .into_iter()
            .flatten()
            .map(|rank| (rank as f64 - mean).powi(2))
            .sum::<f64>()
            / count as f64;
        Some(variance.sqrt())
    }
    pub fn change(&self) -> Option<f64> {
        self.tape.as_ref().map(|tape| tape.change).or_else(|| self.range().map(|range| range.1))
    }
    pub fn range(&self) -> Option<(f64, f64, f64)> {
        let mut values: Vec<_> = self.changes.into_iter().flatten().collect();
        if values.is_empty() {
            values.push(self.tape.as_ref()?.change);
        }
        values.sort_by(f64::total_cmp);
        let last = values.len() - 1;
        Some((
            values[0],
            (values[last / 2] + values[values.len() / 2]) / 2.,
            values[last],
        ))
    }
    pub fn gap(&self) -> Option<u16> {
        Some(self.day?.abs_diff(self.east?))
    }
    pub fn dual(&self) -> bool {
        [
            self.east.is_some(),
            self.day.is_some() || self.hour.is_some(),
            self.snow.is_some(),
        ]
        .into_iter()
        .filter(|present| *present)
        .count()
            >= 2
    }
    pub fn surge(&self) -> bool {
        self.delta[1].is_some_and(|gain| gain >= 50)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Theme {
    pub name: String,
    pub members: usize,
    pub rising: usize,
    pub dual: usize,
    pub heat: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Frame {
    #[serde(default)]
    pub plates: Vec<Plate>,
    pub date: NaiveDate,
    pub time: NaiveTime,
    pub quote_date: NaiveDate,
    pub preview: bool,
    pub rows: Vec<Entry>,
    pub themes: Vec<Theme>,
    pub dropped: Vec<Entry>,
    pub previous: Option<NaiveDate>,
    pub feedback: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Study {
    pub signal: String,
    pub count: usize,
    pub settled: usize,
    pub positive: usize,
    pub mean: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Report {
    pub dates: Vec<NaiveDate>,
    pub times: Vec<NaiveTime>,
    pub frame: Option<Frame>,
    pub studies: Vec<Study>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plate {
    #[serde(default)]
    pub change: Option<f64>,
    pub name: String,
    pub order: u16,
    #[serde(default)]
    pub hot_tag: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
}

pub fn rank(rows: &mut [Entry]) {
    let sizes = [0, 1, 2, 3].map(|index| {
        rows.iter()
            .filter(|row| row.ranks()[index].is_some())
            .count()
            .max(1) as f64
    });
    for row in rows.iter_mut() {
        let raw = row
            .ranks()
            .into_iter()
            .zip(sizes)
            .zip([10., 40., 40., 10.])
            .filter_map(|((position, size), weight)| {
                Some(weight * (1. - (position? as f64 - 1.) / size).max(0.))
            })
            .sum();
        row.heat = Some(raw);
    }
    rows.sort_by(|left, right| {
        right
            .percent_score()
            .total_cmp(&left.percent_score())
            .then(left.symbol.cmp(&right.symbol))
    });
    let maximum = rows
        .first()
        .map_or(1., |row| row.percent_score().max(f64::EPSILON));
    for (index, row) in rows.iter_mut().enumerate() {
        row.heat = Some((1000. * row.percent_score() / maximum).round() / 10.);
        row.rank = index as u16 + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_sample_and_price_spread() {
        let mut rows = [
            Entry {
                snow: Some(2),
                ..Entry::default()
            },
            Entry {
                snow: Some(1),
                ..Entry::default()
            },
        ];
        rank(&mut rows);
        assert_eq!(rows[1].heat, Some(50.));
        let item = Entry {
            hour: Some(1),
            day: Some(15),
            changes: [Some(10.), Some(7.), Some(8.)],
            ..Entry::default()
        };
        assert_eq!(item.consensus(), Some(50));
        assert_eq!(item.range(), Some((7., 8., 10.)));
    }

    #[test]
    fn distinct_platforms_and_exact_history_drive_signals() {
        let mut frame = Frame::default();
        let mut old = Frame::default();
        for position in 1..=3 {
            let symbol = format!("sz00000{position}");
            frame.rows.push(Entry {
                symbol: symbol.clone(),
                hour: Some(position),
                day: Some(position),
                east: (position < 3).then_some(position),
                themes: vec!["银行".into()],
                tape: Some(Tape {
                    price: 10.,
                    change: 2.99,
                    ratio: Some(2.1),
                    ..Tape::default()
                }),
                ..Entry::default()
            });
            old.rows.push(Entry {
                symbol,
                rank: position + 50,
                ..Entry::default()
            });
        }
        analyze(&mut frame, [None, Some(&old), None], &HashMap::new());
        assert_eq!(frame.rows[0].delta, [None, Some(50), None]);
        assert_eq!(frame.rows[0].signals, ["人气飙升", "题材扩散", "低位异动"]);
        assert_eq!(frame.themes[0].dual, 2);
        assert_eq!(frame.rows[2].gap(), None);
        assert!(!frame.rows[2].dual());
        frame.rows[0].tape.as_mut().unwrap().change = 3.;
        analyze(&mut frame, [None, Some(&old), None], &HashMap::new());
        assert_eq!(frame.rows[0].signals, ["人气飙升", "题材扩散"]);
        analyze(&mut frame, [None, None, None], &HashMap::new());
        assert!(frame.rows.iter().all(|row| row.signals.is_empty()));
    }
}

fn themes(rows: &[Entry]) -> Vec<Theme> {
    let mut groups = BTreeMap::new();
    for row in rows {
        for name in &row.themes {
            let theme = groups.entry(name).or_insert_with(|| Theme {
                name: name.clone(),
                ..Theme::default()
            });
            theme.members += 1;
            theme.heat += (row.percent_score() * 10.).round() as u32;
            theme.dual += usize::from(row.dual());
            theme.rising += usize::from(row.delta[1].is_some_and(|gain| gain >= 20));
        }
    }
    let mut list: Vec<_> = groups.into_values().collect();
    list.sort_by_key(|theme| std::cmp::Reverse(theme.heat));
    list
}

pub fn analyze(frame: &mut Frame, past: [Option<&Frame>; 3], best: &HashMap<String, u16>) {
    rank(&mut frame.rows);
    let history = past.map(|prior| {
        prior.filter(|old| old.date == frame.date).map(|old| {
            old.rows
                .iter()
                .map(|row| (row.symbol.as_str(), row))
                .collect::<HashMap<_, _>>()
        })
    });
    for row in &mut frame.rows {
        let old = history
            .each_ref()
            .map(|map| map.as_ref()?.get(row.symbol.as_str()).copied());
        row.delta = old.map(|prior| Some(prior?.rank as i16 - row.rank as i16));
        row.streak = old[0].map_or(1, |prior| prior.streak + 1);
        let prior_best = best.get(&row.symbol).copied().unwrap_or(u16::MAX);
        row.best = row.rank.min(prior_best);
        row.first = [10, 50, 100]
            .into_iter()
            .find(|&line| row.rank <= line && prior_best > line);
        row.signals.clear();
        if frame.preview {
            row.first = None;
        }
    }
    frame.themes = themes(&frame.rows);
    if frame.preview {
        return;
    }
    for row in &mut frame.rows {
        let member = |theme: &Theme| row.themes.contains(&theme.name);
        if row.surge() {
            row.signals.push("人气飙升".into());
        }
        if row.dual()
            && frame
                .themes
                .iter()
                .any(|theme| member(theme) && theme.rising >= 3)
        {
            row.signals.push("题材扩散".into());
        }
        let Some(tape) = &row.tape else { continue };
        let volume = tape.ratio.is_some_and(|ratio| ratio > 2.0);
        if row.surge() && tape.change < 3.0 && volume {
            row.signals.push("低位异动".into());
        }
        if row.height == Some(1)
            && tape.sealed
            && row.rank <= 30
            && row.surge()
            && frame
                .themes
                .iter()
                .any(|theme| member(theme) && theme.rising >= 2)
        {
            row.signals.push("首板关注".into());
        }
        let prior = |index: usize| {
            history[index]
                .as_ref()?
                .get(row.symbol.as_str())?
                .tape
                .as_ref()
        };
        if let Some(earlier) = prior(1) {
            if row.delta[1].is_some_and(|gain| gain <= -30) {
                if tape.price > earlier.price {
                    row.signals.push("人气背离".into());
                }
                if row.best <= 20 && tape.broken && volume {
                    row.signals.push("高位风险".into());
                }
            }
            if row.delta[1].is_some_and(|gain| gain > 0)
                && volume
                && earlier.high > 0.
                && tape.price > earlier.high
            {
                row.signals.push("量价突破".into());
            }
            if row.day.is_some_and(|rank| rank <= 20)
                && row.east.is_some_and(|rank| rank <= 20)
                && frame.themes.iter().take(5).any(member)
                && prior(0).is_some_and(|recent| {
                    recent.amount > earlier.amount
                        && tape.amount - recent.amount > (recent.amount - earlier.amount) / 2.
                })
            {
                row.signals.push("强势共振".into());
            }
        }
    }
}
