use crate::bars::{above_ma, canonical_symbol, index, rounded, Series};
use crate::config::Config;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    symbols: Vec<String>,
}

pub struct Bundle {
    pub value: Value,
    pub breadth: Option<f64>,
    pub change: Option<f64>,
    pub groups_evaluated: usize,
    pub spread: Option<f64>,
}

/// `groups` 구조를 검증하고 구성원 심볼을 입력 순서대로 평탄화한다.
pub fn group_symbols(groups: &Value) -> Result<Vec<String>, String> {
    let groups = parse_groups(groups)?;
    Ok(groups.into_iter().flat_map(|group| group.symbols).collect())
}

fn parse_groups(value: &Value) -> Result<Vec<Group>, String> {
    let mut groups: Vec<Group> = serde_json::from_value(value.clone())
        .map_err(|_| "groups는 name과 symbols 배열을 가진 객체의 배열이어야 합니다.".to_owned())?;
    let mut seen_names = BTreeSet::new();
    let mut seen_symbols = BTreeSet::new();
    for group in &mut groups {
        let name = group.name.trim().to_owned();
        if name.is_empty() {
            return Err("그룹 이름은 빈 문자열일 수 없습니다.".into());
        }
        if !seen_names.insert(name.to_lowercase()) {
            return Err(format!(
                "{name}: 같은 섹터 안의 그룹 이름은 중복될 수 없습니다."
            ));
        }
        group.name = name;
        if group.symbols.is_empty() {
            return Err(format!(
                "{}: 그룹의 symbols 배열은 비어 있을 수 없습니다.",
                group.name
            ));
        }
        for symbol in &mut group.symbols {
            let normalized = canonical_symbol(symbol)?;
            if !seen_symbols.insert(normalized.clone()) {
                return Err(format!(
                    "{normalized}: groups 안의 중복 심볼은 허용하지 않습니다."
                ));
            }
            *symbol = normalized;
        }
    }
    Ok(groups)
}

#[derive(Default)]
struct Counts {
    above: usize,
    below: usize,
    insufficient: usize,
}

impl Counts {
    fn evaluated(&self) -> usize {
        self.above + self.below
    }
    fn breadth(&self, members: usize) -> Option<f64> {
        let evaluated = self.evaluated();
        if evaluated < 3 || evaluated < members.div_ceil(2) {
            None
        } else {
            Some(self.above as f64 / evaluated as f64)
        }
    }
    fn add(&mut self, member: &Member) {
        match member.above {
            Some(true) => self.above += 1,
            Some(false) => self.below += 1,
            None => self.insufficient += 1,
        }
    }
}

struct Member {
    above: Option<bool>,
    reason: Option<&'static str>,
}

fn member(series: &Series, symbol: &str, date: &str, c: &Config) -> Member {
    let bars = &series[symbol];
    match index(bars, date) {
        Err(reason) => Member {
            above: None,
            reason: Some(reason),
        },
        Ok(t) => match above_ma(bars, t, c.breadth_window) {
            None => Member {
                above: None,
                reason: Some("window-short"),
            },
            Some(above) => Member {
                above: Some(above),
                reason: None,
            },
        },
    }
}

/// 기준일과 과거 기준점 모두에서 같은 이동평균 창을 계산할 수 있는 구성원만
/// 짝지은 표본으로 센다. 한쪽 시점만 있는 종목은 어느 분모에도 넣지 않는다.
#[derive(Default)]
struct Paired {
    evaluated: usize,
    above_now: usize,
    above_previous: usize,
}

fn paired_sample(series: &Series, symbols: &[String], date: &str, c: &Config) -> Paired {
    let mut paired = Paired::default();
    for symbol in symbols {
        let bars = &series[symbol];
        let Ok(t) = index(bars, date) else {
            continue;
        };
        let Some(previous) = t.checked_sub(c.breadth_change_window) else {
            continue;
        };
        let (Some(now), Some(before)) = (
            above_ma(bars, t, c.breadth_window),
            above_ma(bars, previous, c.breadth_window),
        ) else {
            continue;
        };
        paired.evaluated += 1;
        paired.above_now += usize::from(now);
        paired.above_previous += usize::from(before);
    }
    paired
}

/// 현재 참여도와 같은 짝지은 표본에서 변화를 계산한다. 표본이 모자라면 null이다.
fn paired_change(paired: &Paired, members: usize) -> Option<f64> {
    if paired.evaluated < 3 || paired.evaluated < members.div_ceil(2) {
        return None;
    }
    let n = paired.evaluated as f64;
    Some(paired.above_now as f64 / n - paired.above_previous as f64 / n)
}

pub fn calculate(
    series: &Series,
    sector: &str,
    groups: Option<&Value>,
    date: &str,
    c: &Config,
    forbidden: &BTreeSet<String>,
) -> Result<Bundle, String> {
    let groups: Vec<Group> = match groups {
        None => {
            // 기본 '전체' 그룹은 섹터 자신과 알려진 벤치마크를 구성원에서 뺀다.
            let symbols: Vec<String> = series
                .keys()
                .filter(|symbol| !forbidden.contains(*symbol))
                .cloned()
                .collect();
            if symbols.is_empty() {
                return Err(format!("{sector}: 묶음 구성원의 일봉이 bars에 필요합니다."));
            }
            vec![Group {
                name: "전체".into(),
                symbols,
            }]
        }
        Some(value) => parse_groups(value)?,
    };
    let mut symbols = BTreeSet::new();
    for group in &groups {
        for symbol in &group.symbols {
            if forbidden.contains(symbol) {
                return Err(format!(
                    "{symbol}: 섹터 ETF와 벤치마크 심볼은 그룹 구성원으로 쓸 수 없습니다."
                ));
            }
            if !series.contains_key(symbol) {
                return Err(format!("{symbol}: 그룹 구성원의 일봉이 bars에 필요합니다."));
            }
            symbols.insert(symbol.clone());
        }
    }
    let members: BTreeMap<_, _> = symbols
        .iter()
        .map(|s| (s.clone(), member(series, s, date, c)))
        .collect();
    let mut output_groups = Vec::new();
    let mut total = Counts::default();
    let mut groups_evaluated = 0;
    let mut spreading = 0;
    for group in groups {
        let mut counts = Counts::default();
        for symbol in &group.symbols {
            counts.add(&members[symbol]);
            total.add(&members[symbol]);
        }
        let breadth = counts.breadth(group.symbols.len());
        if let Some(b) = breadth {
            groups_evaluated += 1;
            if b >= c.breadth_min {
                spreading += 1;
            }
        }
        output_groups.push(json!({"name":group.name,"members":group.symbols.len(),
            "evaluated":counts.evaluated(),"above":counts.above,"below":counts.below,
            "insufficient":counts.insufficient,"breadth":breadth.map(rounded),
            "state":if breadth.is_some() { "sufficient" } else { "insufficient" }}));
    }
    let symbols: Vec<_> = symbols.into_iter().collect();
    let breadth = total.breadth(symbols.len());
    // 참여도 수준과 변화는 분모가 다를 수 있으므로 변화 쪽은 짝지은 표본만 쓴다.
    let paired = paired_sample(series, &symbols, date, c);
    let change = paired_change(&paired, symbols.len());
    let spread = (groups_evaluated > 0).then(|| spreading as f64 / groups_evaluated as f64);
    let output_members: Vec<_> = members
        .iter()
        .map(|(symbol, member)| {
            let mut value = json!({"symbol":symbol,"state":match member.above {
            Some(true) => "above",Some(false) => "below",None => "insufficient"
        },"aboveMa":member.above});
            if let Some(reason) = member.reason {
                value["reason"] = json!(reason);
            }
            value
        })
        .collect();
    Ok(Bundle {
        breadth,
        change,
        groups_evaluated,
        spread,
        value: json!({"sector":sector,"asOf":date,
        "groups":output_groups,"members":output_members,
        "summary":{"evaluated":total.evaluated(),"above":total.above,
            "breadth":breadth.map(rounded),"breadthChange":change.map(rounded),
            "pairedEvaluated":paired.evaluated,
            "spread":spread.map(rounded),"groupsEvaluated":groups_evaluated}}),
    })
}
