use crate::{digest, get_text, object, remove, selected, Context};
use chart_sector_catalog::Catalog;
use chrono::{DateTime, NaiveDate};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn date(text: &str) -> bool {
    text.len() == 10
        && text.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
        && !text.starts_with("0000")
        && text.as_bytes().get(4) == Some(&b'-')
        && text.as_bytes().get(7) == Some(&b'-')
        && NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok()
}
fn trim(value: &Value, basis: &str, allowed: Option<&BTreeSet<String>>) -> Option<Value> {
    match value {
        Value::Array(items) => Some(Value::Array(
            items
                .iter()
                .filter_map(|v| trim(v, basis, allowed))
                .collect(),
        )),
        Value::Object(map) => {
            for key in ["time", "date", "asOf"] {
                if let Some(stamp) = map.get(key) {
                    let stamp = stamp.as_str()?;
                    if !date(stamp)
                        || stamp > basis
                        || allowed.is_some_and(|set| !set.contains(stamp))
                    {
                        return None;
                    }
                }
            }
            Some(object(map.iter().map(|(k, v)| {
                (k.clone(), trim(v, basis, allowed).unwrap_or(Value::Null))
            })))
        }
        _ => Some(value.clone()),
    }
}
/// 봉과 날짜 자료를 함께 절단한다. 입력은 수정하지 않는다.
pub fn review_frame(frame: &Value, basis: &str) -> Option<Value> {
    if !frame.is_object()
        || !date(basis)
        || get_text(frame, "lastConfirmedTime") != basis
        || get_text(frame, "source") != "yfinance"
        || frame.get("tf").is_some_and(|v| v != "D")
    {
        return None;
    }
    let candles = frame["candles"].as_array()?;
    if candles.is_empty() {
        return None;
    }
    let mut previous = "";
    let mut allowed = BTreeSet::new();
    let mut indexes = BTreeSet::new();
    for (i, bar) in candles.iter().enumerate() {
        let day = bar.get("time")?.as_str()?;
        if !date(day) || day <= previous {
            return None;
        }
        previous = day;
        if day <= basis {
            allowed.insert(day.to_string());
            indexes.insert(i);
        }
    }
    if allowed.last().map(String::as_str) != Some(basis) {
        return None;
    }
    let mut out = frame.clone();
    out["candles"] = Value::Array(
        candles
            .iter()
            .enumerate()
            .filter(|(i, _)| indexes.contains(i))
            .map(|(_, v)| v.clone())
            .collect(),
    );
    out["basis"] = json!(basis);
    if let Some(states) = frame["state"].as_array() {
        out["state"] = Value::Array(
            states
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    let dated = item.is_object()
                        && ["time", "date", "asOf"]
                            .iter()
                            .any(|k| item.get(*k).is_some());
                    if dated {
                        trim(item, basis, Some(&allowed))
                    } else if indexes.contains(&i) {
                        Some(trim(item, basis, Some(&allowed)).unwrap_or(Value::Null))
                    } else {
                        None
                    }
                })
                .collect(),
        );
    }
    for key in ["states", "lines", "marks"] {
        if let Some(value) = frame.get(key) {
            out[key] = trim(value, basis, Some(&allowed)).unwrap_or(Value::Null);
        }
    }
    Some(out)
}
fn verified(row: &Value, basis: &str) -> Option<Value> {
    if get_text(row, "status") != "ready"
        || get_text(row, "expectedDate") != basis
        || row["frame"]["symbol"] != row["symbol"]
    {
        return None;
    }
    review_frame(&row["frame"], basis)
}
fn stable(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(stable).collect()),
        Value::Object(map) => object(
            map.iter()
                .filter(|(k, _)| {
                    ![
                        "fetchedAt",
                        "checkedAt",
                        "cacheAge",
                        "cacheHit",
                        "lastSuccessAt",
                        "snapshotId",
                        "dataRevision",
                        "reconciledAt",
                    ]
                    .contains(&k.as_str())
                })
                .map(|(k, v)| (k.clone(), stable(v))),
        ),
        _ => value.clone(),
    }
}
pub fn row_digest(row: &Value, basis: Option<&str>, prepared: bool) -> Value {
    if !row.is_object() {
        return Value::Null;
    }
    let frame = if prepared {
        (get_text(row, "status") == "ready")
            .then(|| row["frame"].clone())
            .filter(Value::is_object)
    } else {
        basis.and_then(|b| verified(row, b))
    };
    let frame_digest = frame
        .map(|frame| {
            let mut safe = selected(
                &frame,
                &[
                    "symbol",
                    "source",
                    "tf",
                    "lastConfirmedTime",
                    "candles",
                    "state",
                    "states",
                    "lines",
                    "marks",
                    "dailyBasisMeta",
                    "dataWarnings",
                    "calculationVersion",
                    "confirmedPolicy",
                    "correction",
                    "corrections",
                    "correctionHistory",
                ],
            );
            for key in ["correction", "corrections", "correctionHistory"] {
                if let Some(value) = safe.get(key).cloned() {
                    safe[key] = basis
                        .and_then(|b| trim(&value, b, None))
                        .unwrap_or(Value::Null);
                }
            }
            if let Some(mut meta) = remove(&mut safe, "dailyBasisMeta") {
                if meta.is_object() && meta["basisTime"].as_str() == basis {
                    if meta["session"].is_object() {
                        meta["session"] = selected(&meta["session"], &["calendar", "tz"]);
                    }
                    safe["dailyBasisMeta"] = meta;
                }
            }
            json!(digest(&stable(&safe)))
        })
        .unwrap_or(Value::Null);
    json!([
        row["symbol"],
        row["status"],
        row["reason"],
        row["expectedDate"],
        frame_digest
    ])
}
pub fn snapshot_revision(
    catalog: &Catalog,
    context: &Context,
    rows: &Value,
    codes: &[String],
) -> String {
    let value = json!({"catalogRevision":catalog.revision,"asOf":context.as_of,"source":"yfinance","engineVersion":crate::ENGINE_VERSION,
        "rows": codes.iter().map(|c| row_digest(&rows[c],context.as_of.as_deref(),true)).collect::<Vec<_>>()});
    format!("snapshot-{}", &digest(&value)[..16])
}
pub(crate) fn fetched_at(frame: &Value, context: &Context) -> Value {
    let Some(value) = frame["fetchedAt"].as_str() else {
        return Value::Null;
    };
    DateTime::parse_from_rfc3339(value)
        .ok()
        .filter(|time| *time <= context.now)
        .map(|_| json!(value))
        .unwrap_or(Value::Null)
}
pub(crate) fn blank(code: &str, context: &Context, status: &str, reason: &str) -> Value {
    json!({"symbol":code,"status":status,"expectedDate":context.as_of,"frame":null,"reason":reason})
}
fn fail(row: &mut Value, status: &str, reason: &str, clear: bool) {
    row["status"] = json!(status);
    row["reason"] = json!(reason);
    if clear {
        row["frame"] = Value::Null;
    }
}
/// 개별주식 이력은 ETF의 64봉 창과 다르다. 양 경로에서 같은 입력 예산을 쓴다.
pub fn member_history_limit(count: usize) -> usize {
    if count == 0 {
        400
    } else {
        (1536 * 1024 / count.saturating_mul(96)).clamp(64, 400)
    }
}
/// v1은 v2 복기 검증을 적용하지 않는다. 원래 프레임과 미래 표식을 그대로 둔다.
pub(crate) fn prepare_v1(
    row: &mut Value,
    context: &Context,
    observation: bool,
    limit: usize,
) -> Vec<Value> {
    let Some(basis) = context.as_of.as_deref() else {
        fail(row, "calendar", "calendar-unavailable", false);
        return vec![];
    };
    if get_text(row, "status") != "ready" {
        return vec![];
    }
    if row["expectedDate"] != basis {
        fail(row, "unconfirmed", "expected-date-mismatch", false);
        return vec![];
    }
    let Some(frame) = row.get("frame") else {
        fail(row, "cache-error", "invalid-bars", true);
        return vec![];
    };
    if !frame.is_object()
        || frame["symbol"] != row["symbol"]
        || frame["source"] != "yfinance"
        || frame.get("tf").is_some_and(|v| v != "D")
    {
        fail(row, "cache-error", "unsupported-source", true);
        return vec![];
    }
    match bars(row, basis, &context.sessions, observation, limit) {
        Ok(bars) => bars,
        Err((status, reason, clear)) => {
            fail(row, status, reason, clear);
            vec![]
        }
    }
}
pub(crate) fn prepare(
    row: &mut Value,
    context: &Context,
    observation: bool,
    limit: usize,
) -> Vec<Value> {
    let Some(basis) = context.as_of.as_deref() else {
        fail(row, "calendar", "calendar-unavailable", true);
        row["expectedDate"] = Value::Null;
        return vec![];
    };
    if get_text(row, "status") == "ready" {
        let Some(frame) = verified(row, basis) else {
            fail(row, "unconfirmed", "confirmed-frame-mismatch", true);
            return vec![];
        };
        row["frame"] = frame;
    }
    if get_text(row, "status") != "ready" {
        return vec![];
    }
    match bars(row, basis, &context.sessions, observation, limit) {
        Ok(bars) => bars,
        Err((status, reason, clear)) => {
            fail(row, status, reason, clear);
            vec![]
        }
    }
}
type BarFailure = (&'static str, &'static str, bool);
fn invalid(reason: &'static str) -> BarFailure {
    ("cache-error", reason, true)
}
fn bars(
    row: &Value,
    basis: &str,
    sessions: &[String],
    observation: bool,
    limit: usize,
) -> Result<Vec<Value>, BarFailure> {
    let frame = &row["frame"];
    let candles = frame["candles"]
        .as_array()
        .filter(|v| v.len() <= 10000)
        .ok_or(invalid("invalid-bars"))?;
    let mut previous = "";
    let mut visible = vec![];
    for bar in candles {
        let day = bar
            .get("time")
            .ok_or(invalid("invalid-bars"))?
            .as_str()
            .ok_or(invalid("invalid-daily-dates"))?;
        if !date(day) {
            return Err(invalid("invalid-daily-dates"));
        }
        if day <= previous {
            return Err(invalid("invalid-daily-order"));
        }
        previous = day;
        if day <= basis {
            visible.push(bar);
        }
    }
    if visible.last().and_then(|v| v["time"].as_str()) != Some(basis) {
        return Err(("unconfirmed", "expected-candle-missing", false));
    }
    if observation && (visible.len() < 64 || sessions.len() < 64) {
        return Err(("insufficient", "window-short", false));
    }
    let recent = visible.len().min(64);
    if sessions.len() < recent
        || visible[visible.len() - recent..]
            .iter()
            .map(|v| v["time"].as_str().unwrap_or(""))
            .ne(sessions[sessions.len() - recent..]
                .iter()
                .map(String::as_str))
    {
        return Err(("calendar-gap", "missing-trading-sessions", false));
    }
    let start = if observation { visible.len() - 64 } else { 0 };
    let mut out = vec![];
    let mut min = f64::INFINITY;
    let mut max = 0.0_f64;
    for bar in &visible[start..] {
        let mut numbers = vec![];
        if ["open", "high", "low", "close", "volume"]
            .iter()
            .any(|k| bar.get(*k).is_none())
        {
            return Err(invalid("invalid-bars"));
        }
        for key in ["open", "high", "low", "close", "volume"] {
            let value = bar[key]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or(invalid("invalid-ohlcv"))?;
            numbers.push(value);
        }
        let (open, high, low, close, volume) =
            (numbers[0], numbers[1], numbers[2], numbers[3], numbers[4]);
        if [open, high, low, close].iter().any(|v| *v <= 0.0)
            || volume < 0.0
            || (observation && volume <= 0.0)
            || !(low <= open.min(close) && open.max(close) <= high)
        {
            return Err(invalid("invalid-ohlcv"));
        }
        out.push(selected(
            bar,
            &["time", "open", "high", "low", "close", "volume"],
        ));
    }
    if !observation && out.len() > limit {
        out.drain(..out.len() - limit);
    }
    for bar in &out {
        let close = bar["close"].as_f64().ok_or(invalid("invalid-ohlcv"))?;
        min = min.min(close);
        max = max.max(close);
    }
    if !(max / min).is_finite() {
        return Err(invalid("invalid-ohlcv"));
    }
    Ok(out)
}
