//! 구 실행기와 같은 응답 검증. v1/v2 모두 이 계산 경계를 사용한다.
use crate::{compact, EngineError};
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const MAX_OUTPUT: usize = 1024 * 1024;
pub(crate) fn failure() -> EngineError {
    EngineError {
        status: "error".into(),
        reason: "engine-execution-failed".into(),
        http_status: None,
    }
}
struct Unique;
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Check)
    }
}
struct Check;
impl<'de> Visitor<'de> for Check {
    type Value = Unique;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("중복 키가 없는 JSON")
    }
    fn visit_unit<E>(self) -> Result<Unique, E> {
        Ok(Unique)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Unique, E> {
        Ok(Unique)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Unique, E> {
        Ok(Unique)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Unique, E> {
        Ok(Unique)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Unique, E> {
        Ok(Unique)
    }
    fn visit_str<E>(self, _: &str) -> Result<Unique, E> {
        Ok(Unique)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
        while a.next_element::<Unique>()?.is_some() {}
        Ok(Unique)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Unique, A::Error> {
        let mut keys = BTreeSet::new();
        while let Some((k, _)) = m.next_entry::<String, Unique>()? {
            if !keys.insert(k) {
                return Err(Error::custom("duplicate-json-key"));
            }
        }
        Ok(Unique)
    }
}
pub(crate) fn unique_json(raw: &[u8]) -> Result<Value, serde_json::Error> {
    serde_json::from_slice::<Unique>(raw)?;
    serde_json::from_slice(raw)
}
fn number(v: &Value) -> bool {
    v.is_number() && v.as_f64().is_some_and(f64::is_finite)
}
fn nullable_number(value: &Value, key: &str) -> bool {
    value.get(key).is_some_and(|v| v.is_null() || number(v))
}
fn count(value: &Value, key: &str, max: usize) -> bool {
    value[key].as_u64().is_some_and(|v| v <= max as u64)
}
fn symbols(value: &Value) -> Option<BTreeSet<&str>> {
    value.as_array()?.iter().map(Value::as_str).collect()
}
fn bundle(value: &Value, request: &Value, groups: &Value) -> bool {
    let sector = request
        .get("sector")
        .unwrap_or(&request["sectorSymbols"][0]);
    if !value.is_object() || &value["sector"] != sector || value["asOf"] != request["asOf"] {
        return false;
    }
    let Some(groups) = groups.as_array() else {
        return false;
    };
    let members: BTreeSet<_> = groups
        .iter()
        .filter_map(|g| symbols(&g["symbols"]))
        .flatten()
        .collect();
    let Some(rows) = value["members"].as_array() else {
        return false;
    };
    let codes: BTreeSet<_> = rows.iter().filter_map(|m| m["symbol"].as_str()).collect();
    if rows.len() != members.len() || codes != members {
        return false;
    }
    for row in rows {
        let expected = match row["state"].as_str() {
            Some("above") => json!(true),
            Some("below") => json!(false),
            Some("insufficient") => Value::Null,
            _ => return false,
        };
        if row.get("aboveMa").unwrap_or(&Value::Null) != &expected {
            return false;
        }
    }
    let Some(output) = value["groups"]
        .as_array()
        .filter(|v| v.len() == groups.len())
    else {
        return false;
    };
    for (item, group) in output.iter().zip(groups) {
        let total = group["symbols"].as_array().map_or(0, Vec::len);
        if !item.is_object() || item["name"]!=group["name"]
            // Python의 members 비교만은 정수형을 요구하지 않는다.
            || !(item["members"].as_f64()==Some(total as f64) || (total==1 && item["members"]==true))
            || !["evaluated","above","below","insufficient"].iter().all(|k|count(item,k,total))
            || item["above"].as_u64().unwrap_or(0)+item["below"].as_u64().unwrap_or(0)!=item["evaluated"].as_u64().unwrap_or(0)
            || item["evaluated"].as_u64().unwrap_or(0)+item["insufficient"].as_u64().unwrap_or(0)!=total as u64
            || !nullable_number(item,"breadth")
            || !(item["breadth"].is_null() || item["breadth"].as_f64().is_some_and(|v|(0.0..=1.0).contains(&v)))
            || !matches!(item["state"].as_str(),Some("sufficient"|"insufficient"))
        {
            return false;
        }
    }
    let summary = &value["summary"];
    summary.is_object()
        && ["evaluated", "above", "pairedEvaluated", "groupsEvaluated"]
            .iter()
            .all(|k| {
                count(
                    summary,
                    k,
                    if *k == "groupsEvaluated" {
                        groups.len()
                    } else {
                        members.len()
                    },
                )
            })
        && ["breadth", "breadthChange", "spread"].iter().all(|k| {
            nullable_number(summary, k)
                && (summary[*k].is_null()
                    || summary[*k]
                        .as_f64()
                        .is_some_and(|v| (-1.0..=1.0).contains(&v)))
        })
}
fn valid(value: &Value, request: &Value) -> bool {
    let op = request["op"].as_str().unwrap_or("");
    if op == "bundle" {
        return bundle(value, request, &request["groups"]);
    }
    let expected: BTreeSet<_> = if let Some(codes) = symbols(&request["sectorSymbols"]) {
        codes
    } else {
        request["bars"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys().map(String::as_str))
            .collect()
    }
    .into_iter()
    .filter(|v| *v != "IWM")
    .collect();
    let Some(rows) = value["sectors"].as_array() else {
        return false;
    };
    let codes: BTreeSet<_> = rows.iter().filter_map(|v| v["symbol"].as_str()).collect();
    if !value.is_object()
        || value["asOf"] != request["asOf"]
        || value["benchmark"] != "IWM"
        || rows.len() != expected.len()
        || codes != expected
    {
        return false;
    }
    for row in rows {
        let Some(state) = row["state"].as_str() else {
            return false;
        };
        if ![
            "insufficient",
            "recovering",
            "leading",
            "weakening",
            "lagging",
            "neutral",
        ]
        .contains(&state)
            || !row["reason"].is_string()
        {
            return false;
        }
        for key in [
            "drawdown",
            "returnShort",
            "returnMid",
            "returnLong",
            "relShort",
            "relMid",
            "relLong",
            "aboveMa",
        ] {
            let Some(v) = row.get(key) else {
                return false;
            };
            if (state != "insufficient" && v.is_null())
                || !(v.is_null()
                    || if key == "aboveMa" {
                        v.is_boolean()
                    } else {
                        number(v)
                    })
            {
                return false;
            }
        }
        if op == "observe" {
            if let Some(groups) = request["bundles"].get(row["symbol"].as_str().unwrap_or("")) {
                if !bundle(&row["bundle"], request, groups) {
                    return false;
                }
            } else if !row["bundle"].is_null() {
                return false;
            }
        }
    }
    if op == "observe" {
        let Some(focus) = symbols(&value["focus"]) else {
            return false;
        };
        if focus.len() != value["focus"].as_array().map_or(0, Vec::len)
            || !focus.is_subset(&expected)
        {
            return false;
        }
    }
    true
}
/// 네이티브 결과도 원본 JSONL 응답의 직렬화 크기와 구조를 검사한다.
/// 외부 실행기 어댑터는 parse_output으로 원문/중복 키/행 수까지 검사한다.
pub fn validate_value(value: Value, request: &Value) -> Result<Value, EngineError> {
    if chart_json_compat::dumps(&value, chart_json_compat::Layout::Body).is_err()
        || compact(&json!({"ok":true,"value":value}), false).len() + 1 > MAX_OUTPUT
        || !valid(&value, request)
    {
        return Err(failure());
    }
    Ok(value)
}
pub fn parse_output(raw: &[u8], success: bool, request: &Value) -> Result<Value, EngineError> {
    // bytes.splitlines(): 마지막 개행 하나는 추가 행이 아니다. 빈 행은 추가 행이다.
    if !success || raw.len() > MAX_OUTPUT {
        return Err(failure());
    }
    // json.loads(bytes)는 UTF-8 BOM도 받아들인다. 원문 한도에는 BOM도 포함한다.
    let raw = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw);
    let text = std::str::from_utf8(raw).map_err(|_| failure())?;
    let normalized = text.replace("\r\n", "\n");
    let lines: Vec<_> = normalized.split_terminator(['\n', '\r']).collect();
    if lines.len() != 1 {
        return Err(failure());
    }
    let envelope = unique_json(lines[0].as_bytes()).map_err(|_| failure())?;
    if envelope["ok"] != true
        || envelope.as_object().map_or(0, |v| v.len()) != 2
        || envelope.get("value").is_none()
    {
        return Err(failure());
    }
    validate_value(envelope["value"].clone(), request)
}
