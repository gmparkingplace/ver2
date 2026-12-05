//! 구버전 복구 파서. v2는 기존 검증·투영을 그대로 재사용한다.
use crate::{object, Error};
use chart_sector_catalog::{Catalog, SECTORS};
use serde_json::{json, Value};
use std::collections::BTreeSet;

// 공개 함수가 없는 기존 유니코드 표를 참조한다. 표를 복제하거나 수정하지 않는다.
#[path = "../../sector-catalog/src/casefold.rs"]
mod casefold;

fn unavailable() -> Error {
    Error::new(503, "sector-screener-unavailable")
}
fn fallback_name(symbol: &str) -> &str {
    // v1 복구용 XLY 명칭은 v2 카탈로그 기본 명칭과 다르다.
    match symbol {
        "XLY" => "임의소비재",
        _ => SECTORS
            .iter()
            .find(|(s, _)| *s == symbol)
            .map_or("", |(_, n)| n),
    }
}
pub(crate) fn is_sector(symbol: &str) -> bool {
    SECTORS.iter().any(|(code, _)| *code == symbol)
}
fn symbol(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 24
        && bytes[0].is_ascii_uppercase()
        && value.split(['.', '-']).all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
}
fn groups(entry: &Value) -> Option<(Vec<Value>, Vec<Value>)> {
    let groups = entry["groups"].as_array().filter(|g| g.len() <= 20)?;
    let (mut names, mut symbols) = (BTreeSet::new(), BTreeSet::new());
    let (mut out, mut assets) = (vec![], vec![]);
    for group in groups {
        let name = group["name"].as_str()?;
        // Rust trim과 달리 CPython은 U+001C..U+001F도 공백으로 본다.
        let name_trimmed =
            name.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c));
        if name_trimmed.is_empty()
            || name.chars().count() > 100
            || !names.insert(casefold::fold(name_trimmed))
        {
            return None;
        }
        let members = group["members"].as_array().filter(|m| !m.is_empty())?;
        let mut selected = vec![];
        for member in members {
            let code = member["symbol"].as_str()?;
            let label = member["name"].as_str()?;
            if !symbol(code)
                || !symbols.insert(code)
                || is_sector(code)
                || code == "IWM"
                || label.is_empty()
                || label.chars().count() > 200
            {
                return None;
            }
            selected.push(json!(code));
            assets.push(json!({"symbol":code,"name":label,"kind":"stock","group":name_trimmed}));
        }
        out.push(json!({"name":name_trimmed,"symbols":selected}));
    }
    (symbols.len() <= 200).then_some((out, assets))
}
/// 호출자가 v2 후보를 기존 load로 검증한 뒤 전달한다. 실패/없음은 None으로 넘긴다.
/// 선택되지 않는 fallback은 읽거나 파싱하지 않는다. 파일·환경·설정 탐색은 하지 않는다.
pub fn catalog(
    feature_enabled: bool,
    v2: Option<&Catalog>,
    fallback: &[u8],
) -> Result<Vec<Value>, Error> {
    if let Some(v2) = v2.filter(|_| feature_enabled) {
        return serde_json::from_str(&chart_sector_catalog::v1_sectors_json(
            &chart_sector_catalog::v1_sectors(Some(v2)).map_err(|_| unavailable())?,
        ))
        .map_err(|_| unavailable());
    }
    if fallback.len() > 256 * 1024 {
        return Err(unavailable());
    }
    let value = super::engine_output::unique_json(fallback).map_err(|_| unavailable())?;
    // Python의 1.0 == 1, True == 1도 v1은 허용한다. v2 규칙으로 강화하지 않는다.
    if !(value["version"].as_f64() == Some(1.0) || value["version"] == true)
        || value["benchmark"] != "IWM"
    {
        return Err(unavailable());
    }
    let entries = value["sectors"]
        .as_array()
        .filter(|v| v.len() == 11)
        .ok_or_else(unavailable)?;
    let symbols: BTreeSet<_> = entries
        .iter()
        .filter_map(|e| e["symbol"].as_str())
        .collect();
    if !entries.iter().all(Value::is_object)
        || symbols.len() != 11
        || !symbols.iter().all(|s| is_sector(s))
    {
        return Err(unavailable());
    }
    Ok(entries
        .iter()
        .map(|entry| {
            let code = entry["symbol"].as_str().unwrap_or("");
            let name = entry["name"]
                .as_str()
                .filter(|n| !n.is_empty() && n.chars().count() <= 100)
                .unwrap_or_else(|| fallback_name(code));
            let result = groups(entry);
            let (groups, assets) = result.clone().unwrap_or_default();
            let mut item = object([
                ("symbol", json!(code)),
                ("name", json!(name)),
                ("groups", json!(groups)),
                ("assets", json!(assets)),
            ]);
            if result.is_none() {
                item["catalogReason"] = json!("invalid-sector-groups");
            }
            item
        })
        .collect())
}
