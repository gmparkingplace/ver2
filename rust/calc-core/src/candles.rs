//! 정규화가 끝난 행의 병합·정정 판정. 공급처·저장소·시계는 호출하지 않는다.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn needs_audit(full_refresh_at: Option<f64>, now: f64, reconcile: Option<f64>) -> bool {
    full_refresh_at
        .is_some_and(|at| now - at >= 86400.0 || reconcile.is_some_and(|r| now >= r && at < r))
}
pub fn cache_hit(age: Option<f64>, force: bool, audit: bool) -> bool {
    !audit && age.is_some_and(|a| a >= 0.0 && a < if force { 10.0 } else { 30.0 })
}
fn timestamp(v: &Value) -> Result<&str, String> {
    v["t"]
        .as_str()
        .ok_or_else(|| "정규화한 t 문자열 필요".into())
}
fn row_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| row_eq(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|w| row_eq(v, w)))
        }
        _ => a == b,
    }
}
/// full=true이면 최근 30봉을 임의 병합하지 않으며 전체 재수집을 요구한다.
pub fn merge(old: &[Value], recent: &[Value], today: &str) -> Result<(bool, Vec<Value>), String> {
    if recent.is_empty() {
        return Err("no-candles".into());
    }
    let last = old.last().ok_or("기존 행이 필요합니다")?;
    let mut indexed = BTreeMap::new();
    for row in old {
        indexed.insert(timestamp(row)?.to_string(), row.clone());
    }
    let mut overlap = false;
    let mut changed = false;
    for row in recent {
        let t = timestamp(row)?;
        if let Some(previous) = indexed.get(t) {
            overlap = true;
            changed |= !row_eq(row, previous) && (t < timestamp(last)? || t < today);
        }
    }
    if !overlap || changed || timestamp(recent.last().ok_or("no-candles")?)? < timestamp(last)? {
        return Ok((true, Vec::new()));
    }
    for row in recent {
        indexed.insert(timestamp(row)?.to_string(), row.clone());
    }
    let skip = indexed.len().saturating_sub(800);
    Ok((false, indexed.into_values().skip(skip).collect()))
}
pub fn merge_json(v: &Value) -> Result<Value, String> {
    let (full, rows) = merge(
        v["old"].as_array().ok_or("old 배열 필요")?,
        v["recent"].as_array().ok_or("recent 배열 필요")?,
        v["today"].as_str().ok_or("today 필요")?,
    )?;
    Ok(json!({"full":full,"rows":if full { Value::Null } else {json!(rows)}}))
}
/// 정규화한 최대 네 페이지에 대한 충돌·커서 반복 검사와 800봉 제한.
pub fn pages(v: &Value) -> Result<Value, String> {
    let mut indexed = BTreeMap::new();
    let mut collected = Vec::new();
    let mut seen = BTreeSet::new();
    for page in v["pages"]
        .as_array()
        .ok_or("pages 배열 필요")?
        .iter()
        .take(4)
    {
        let rows = page["candles"].as_array().ok_or("candles 배열 필요")?;
        for row in rows {
            let t = timestamp(row)?.to_string();
            if indexed.get(&t).is_some_and(|old| !row_eq(row, old)) {
                return Err("adjusted-history-conflict".into());
            }
            indexed.insert(t, row.clone());
        }
        collected.extend(rows.iter().cloned());
        let cursor = page
            .get("nextBefore")
            .filter(|x| !x.is_null() && **x != json!(""));
        if rows.is_empty() || cursor.is_none() {
            break;
        }
        let cursor =
            serde_json::to_string(cursor.ok_or("커서 필요")?).map_err(|e| e.to_string())?;
        if !seen.insert(cursor) {
            return Err("history-cursor-repeated".into());
        }
    }
    // 입력은 정규화 완료 페이지다. 마지막 normalize의 시간 정렬·중복 제거만 수행한다.
    let mut final_rows = BTreeMap::new();
    for row in collected {
        final_rows.insert(timestamp(&row)?.to_string(), row);
    }
    if final_rows.is_empty() {
        return Err("no-candles".into());
    }
    let skip = final_rows.len().saturating_sub(800);
    Ok(json!(final_rows
        .into_values()
        .skip(skip)
        .collect::<Vec<_>>()))
}
