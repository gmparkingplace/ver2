//! 섹터와 하위 묶음의 회복 확산을 관찰하는 순수 계산 모듈.
//! 시세 수집·화면·주문·점수·예측은 다루지 않는다.
//! `focus`는 검토 우선순위 표시일 뿐 매수 후보나 기대수익이 아니다.
pub mod bars;
pub mod bundle;
pub mod config;
mod numeric;
pub mod sector;

use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// `observe`가 계산할 섹터 목록을 대소문자 정규화해 읽는다.
fn selected_sectors(req: &Value) -> Result<BTreeSet<String>, String> {
    let values = req
        .get("sectorSymbols")
        .ok_or("observe에는 sectorSymbols 심볼 배열이 필요합니다.")?;
    let values = values
        .as_array()
        .ok_or("sectorSymbols는 심볼 문자열 배열이어야 합니다.")?;
    if values.is_empty() {
        return Err("sectorSymbols는 비어 있을 수 없습니다.".into());
    }
    let mut selected = BTreeSet::new();
    for value in values {
        let raw = value
            .as_str()
            .ok_or("sectorSymbols는 심볼 문자열 배열이어야 합니다.")?;
        let symbol = bars::canonical_symbol(raw)?;
        if !selected.insert(symbol.clone()) {
            return Err(format!(
                "{symbol}: sectorSymbols의 중복 심볼은 허용하지 않습니다."
            ));
        }
    }
    Ok(selected)
}

/// `bundles` 키를 정규화하고 선택 목록의 부분집합인지 확인한다.
fn selected_bundles(
    req: &Value,
    selected: &BTreeSet<String>,
) -> Result<BTreeMap<String, Value>, String> {
    let Some(value) = req.get("bundles") else {
        return Ok(BTreeMap::new());
    };
    let bundles = value
        .as_object()
        .ok_or("bundles는 섹터별 groups 객체여야 합니다.")?;
    let mut normalized = BTreeMap::new();
    for (key, groups) in bundles {
        let symbol = bars::canonical_symbol(key)?;
        if normalized.contains_key(&symbol) {
            return Err(format!(
                "{symbol}: bundles의 섹터 키가 대소문자만 다르게 중복되었습니다."
            ));
        }
        if !selected.contains(&symbol) {
            return Err(format!(
                "{symbol}: bundles의 섹터가 sectorSymbols에 없습니다."
            ));
        }
        normalized.insert(symbol, groups.clone());
    }
    Ok(normalized)
}

/// 구성원이 벤치마크나 선택한 섹터와 겹치지 않는지 확인한다.
fn check_members(
    bundles: &BTreeMap<String, Value>,
    benchmark: &str,
    selected: &BTreeSet<String>,
) -> Result<(), String> {
    for groups in bundles.values() {
        for symbol in bundle::group_symbols(groups)? {
            if symbol == benchmark {
                return Err(format!(
                    "{symbol}: 구성원은 벤치마크와 같은 심볼일 수 없습니다."
                ));
            }
            if selected.contains(&symbol) {
                return Err(format!(
                    "{symbol}: 선택한 섹터와 구성원을 동시에 쓸 수 없습니다."
                ));
            }
        }
    }
    Ok(())
}

/// 같은 입력에 같은 순서와 반올림의 관찰 값을 돌려준다.
/// `focus`의 정렬은 반올림 전 상대 변화로 정하며 매매 판단을 제공하지 않는다.
pub fn run(req: &Value) -> Result<Value, String> {
    req.as_object().ok_or("객체 입력이 필요합니다.")?;
    let op = req["op"]
        .as_str()
        .ok_or("op는 sectors, bundle 또는 observe입니다.")?;
    if !matches!(op, "sectors" | "bundle" | "observe") {
        return Err("op는 sectors, bundle 또는 observe입니다.".into());
    }
    let date = bars::as_of(req)?;
    let series = bars::parse(req, date)?;
    let config = config::Config::parse(req.get("config"))?;
    if op == "bundle" {
        let sector = bars::required_symbol(req, "sector")?;
        let mut forbidden = BTreeSet::from([sector.clone()]);
        if req.get("benchmark").is_some() {
            let benchmark = bars::required_symbol(req, "benchmark")?;
            if benchmark == sector {
                return Err(format!(
                    "{benchmark}: bundle의 sector와 benchmark는 같은 심볼일 수 없습니다."
                ));
            }
            forbidden.insert(benchmark);
        }
        return Ok(bundle::calculate(
            &series,
            &sector,
            req.get("groups"),
            date,
            &config,
            &forbidden,
        )?
        .value);
    }
    let benchmark = bars::required_symbol(req, "benchmark")?;
    if op == "sectors" {
        let sectors = sector::calculate(&series, &benchmark, date, &config)?;
        let values: Vec<_> = sectors.into_iter().map(|s| s.value).collect();
        return Ok(json!({"asOf":date,"benchmark":benchmark,"sectors":values}));
    }

    let selected = selected_sectors(req)?;
    if selected.contains(&benchmark) {
        return Err(format!(
            "{benchmark}: benchmark는 sectorSymbols에 포함할 수 없습니다."
        ));
    }
    for symbol in &selected {
        if !series.contains_key(symbol) {
            return Err(format!(
                "{symbol}: sectorSymbols의 섹터가 관찰 대상 bars에 없습니다."
            ));
        }
    }
    let bundles = selected_bundles(req, &selected)?;
    check_members(&bundles, &benchmark, &selected)?;
    let mut forbidden = selected.clone();
    forbidden.insert(benchmark.clone());
    let mut sectors = sector::calculate_selected(&series, &benchmark, date, &config, &selected)?;
    let mut focus = Vec::new();
    for observation in &mut sectors {
        let bundle = bundles
            .get(&observation.symbol)
            .map(|groups| {
                bundle::calculate(
                    &series,
                    &observation.symbol,
                    Some(groups),
                    date,
                    &config,
                    &forbidden,
                )
            })
            .transpose()?;
        if let Some(ref b) = bundle {
            if observation.state == "recovering"
                && b.breadth.is_some_and(|v| v >= config.breadth_min)
                && b.change.is_some_and(|v| v >= 0.0)
                && b.groups_evaluated >= 2
                && b.spread.is_some_and(|v| v >= config.spread_min)
            {
                focus.push((
                    observation.symbol.clone(),
                    observation.rel_short.expect("회복 값이 있다"),
                ));
            }
        }
        observation.value["bundle"] = bundle.map_or(Value::Null, |b| b.value);
    }
    focus.sort_by(|(a, av), (b, bv)| bv.total_cmp(av).then_with(|| a.cmp(b)));
    let values: Vec<_> = sectors.into_iter().map(|s| s.value).collect();
    let mut output = json!({"asOf":date,"benchmark":benchmark,"sectors":values});
    output["focus"] = json!(focus
        .into_iter()
        .map(|(symbol, _)| symbol)
        .collect::<Vec<_>>());
    Ok(output)
}

#[cfg(test)]
mod numeric_tests;
#[cfg(test)]
mod tests;
