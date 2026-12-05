use crate::{bad, needed, Result};
use chart_market_store::pattern_window_start;
use serde_json::{json, Value};
use std::cmp::Ordering;

pub(crate) fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(x) => *x,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}
fn cmp(a: &Value, b: &Value) -> Result<Ordering> {
    if let (Some(a), Some(b)) = (a.as_str(), b.as_str()) {
        return Ok(a.cmp(b));
    }
    if let (Some(a), Some(b)) = (a.as_i64(), b.as_i64()) {
        return Ok(a.cmp(&b));
    }
    a.as_f64()
        .and_then(|x| x.partial_cmp(&b.as_f64()?))
        .ok_or_else(bad)
}
fn le(a: &Value, b: &Value) -> Result<bool> {
    Ok(cmp(a, b)? != Ordering::Greater)
}
/// 원본은 필드가 있으나 값이 거짓이면 다음 근거 시각을 찾는다.
pub fn within(item: &Value, reference: &Value) -> Result<bool> {
    if !truth(reference) {
        return Ok(false);
    }
    if !item.is_object() {
        return Err(bad());
    }
    let Some(first) = [
        "poleStartTime",
        "structureStartTime",
        "adjustmentStartTime",
        "anchorTime",
        "confirmedBarTime",
        "barTime",
    ]
    .into_iter()
    .filter_map(|s| item.get(s))
    .find(|v| truth(v)) else {
        return Ok(false);
    };
    let event = ["confirmedBarTime", "barTime"]
        .into_iter()
        .filter_map(|s| item.get(s))
        .find(|v| truth(v))
        .unwrap_or(first);
    let begin = pattern_window_start(reference)?;
    Ok(le(&begin, first)? && le(first, event)? && le(event, reference)?)
}
fn filter_items(list: &mut Value, end: &Value, bar: Option<&Value>) -> Result<()> {
    let values = list.as_array_mut().ok_or_else(bad)?;
    let mut kept = Vec::with_capacity(values.len());
    for item in std::mem::take(values) {
        let visible = if let Some(t) = bar {
            let mut dated = item.clone();
            dated
                .as_object_mut()
                .ok_or_else(bad)?
                .insert("barTime".into(), t.clone());
            within(&dated, end)?
        } else {
            within(&item, end)?
        };
        if visible {
            kept.push(item)
        }
    }
    *values = kept;
    Ok(())
}
/// 표시하는 복사본만 자른다. 저장한 과거 근거와 미확정 상태는 갱신하지 않는다.
pub fn project(result: &mut Value) -> Result<()> {
    if !result.get("timeline").is_some_and(truth) {
        return Ok(());
    }
    let end = needed(
        result["timeline"]
            .as_array()
            .and_then(|a| a.last())
            .ok_or_else(bad)?,
        "barTime",
    )?
    .clone();
    let begin = pattern_window_start(&end)?;
    result["window"] = json!({"months":3,"start":begin,"end":end,"basis":"latest-source-bar","structureStartRequired":true});
    let rows = result["timeline"].as_array_mut().ok_or_else(bad)?;
    let mut visible = Vec::with_capacity(rows.len());
    for mut row in std::mem::take(rows) {
        let t = needed(&row, "barTime")?.clone();
        if !le(&begin, &t)? || !le(&t, &end)? {
            continue;
        }
        for key in ["patterns", "levels"] {
            if let Some(items) = row.get_mut(key) {
                filter_items(items, &end, Some(&t))?
            }
        }
        visible.push(row);
    }
    *rows = visible;
    for key in ["events", "recentEvents"] {
        if let Some(items) = result.get_mut(key) {
            filter_items(items, &end, None)?
        }
    }
    let obj = result.as_object_mut().ok_or_else(bad)?;
    obj.shift_remove("trackedEvents");
    obj.shift_remove("barHashes");
    Ok(())
}
