use crate::{bad, need, text, Family};
use chart_market_store::{revision, Result};
use chrono::{DateTime, Duration, SecondsFormat};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;

fn semantic(event: &Value) -> Value {
    let mut out = event.clone();
    if let Some(o) = out.as_object_mut() {
        for k in [
            "basisSnapshotId",
            "dataRevision",
            "sourceFetchedAt",
            "evaluatedAt",
            "detectedAt",
            "origin",
            "confirmedAt",
            "barEndAt",
        ] {
            o.shift_remove(k);
        }
    }
    out
}
fn cmp(a: &Value, b: &Value) -> Result<Ordering> {
    if let (Some(a), Some(b)) = (a.as_str(), b.as_str()) {
        return Ok(a.cmp(b));
    }
    a.as_f64()
        .and_then(|a| a.partial_cmp(&b.as_f64()?))
        .ok_or_else(bad)
}
fn le(a: &Value, b: &Value) -> Result<bool> {
    Ok(cmp(a, b)? != Ordering::Greater)
}
fn merge(base: &Value, extra: &Value) -> Result<Value> {
    let mut out = base.clone();
    let obj = out.as_object_mut().ok_or_else(bad)?;
    for (k, v) in extra.as_object().ok_or_else(bad)? {
        obj.insert(k.clone(), v.clone());
    }
    Ok(out)
}
fn time_key(v: &Value) -> Result<String> {
    if let Some(s) = v.as_str() {
        Ok(s.into())
    } else if v.is_number() {
        Ok(v.to_string())
    } else {
        Err(bad())
    }
}
pub fn pairs(
    result: &mut Value,
    payload: &Value,
    previous: Option<&Value>,
    cutoff: &Value,
    now: &str,
    family: Family,
) -> Result<Vec<(Value, Value)>> {
    let rows = need(payload, "candles")?.as_array().ok_or_else(bad)?;
    let mut hashes = Map::new();
    for row in rows {
        hashes.insert(time_key(need(row, "time")?)?, revision(row)?.into());
    }
    let old_hashes = previous.and_then(|v| v["barHashes"].as_object());
    // 원본의 same_start 계산은 이전 봉이 있으나 새 목록이 비면 실패한다.
    if rows.is_empty() && old_hashes.is_some_and(|h| !h.is_empty()) {
        return Err(chart_market_store::StoreError::InvalidInput(
            "list index out of range",
        ));
    }
    // 원본은 이전 해시의 최소 시각과 현재 첫 봉 시각이 같을 때만 짧은 웜업을 쓴다.
    let same_start = match (rows.first(), old_hashes) {
        (Some(first), Some(old)) if !old.is_empty() => {
            let first = time_key(&first["time"])?;
            old.keys().min().is_some_and(|earliest| earliest == &first)
        }
        _ => false,
    };
    let warmup = match family {
        Family::Horizontal => 21,
        Family::Flag => {
            if same_start {
                17
            } else {
                54
            }
        }
        Family::Triangle => {
            if same_start {
                14
            } else {
                74
            }
        }
        Family::Structure => {
            if same_start {
                18
            } else {
                60
            }
        }
    };
    let sorted: BTreeMap<_, _> = hashes.iter().collect();
    let mut corrected = false;
    if let Some(old) = old_hashes {
        corrected = hashes
            .iter()
            .any(|(t, h)| old.get(t).is_some_and(|p| p != h));
        if let (Some(first), Some(last)) = (sorted.first_key_value(), sorted.last_key_value()) {
            corrected |= old
                .keys()
                .any(|t| first.0 <= &t && &t <= last.0 && !hashes.contains_key(t));
        }
    }
    result["barHashes"] = hashes.into();
    let events = need(result, "events")?.as_array().ok_or_else(bad)?.clone();
    let mut tracked = previous
        .and_then(|p| p.get("trackedEvents"))
        .cloned()
        .unwrap_or(json!({}));
    let records = tracked.as_object_mut().ok_or_else(bad)?;
    let mut changes = Vec::new();
    if previous.is_some_and(|p| p["dataRevision"] != result["dataRevision"]) && corrected {
        if let Some(start) = rows.get(warmup).map(|r| &r["time"]) {
            for (id, record) in records.iter_mut() {
                let old = need(record, "basis")?.clone();
                if !cutoff.is_null()
                    && le(start, need(&old, "anchorTime")?)?
                    && le(need(&old, "confirmedBarTime")?, cutoff)?
                {
                    let new = events.iter().find(|e| e["eventId"].as_str() == Some(id));
                    let after = new.map(semantic).unwrap_or(Value::Null);
                    if record["last"] != after {
                        let mut change = if let Some(new) = new {
                            merge(&old, new)?
                        } else {
                            old.clone()
                        };
                        change["eventType"] = "revised".into();
                        change["status"] = "revised".into();
                        change["close"] = rows
                            .iter()
                            .find(|r| r["time"] == old["confirmedBarTime"])
                            .map_or(Value::Null, |r| r["close"].clone());
                        change["eventId"] =
                            revision(&json!([id, "revised", result["dataRevision"], after]))?
                                .into();
                        change["revisesEventId"] = id.clone().into();
                        change["before"] = record["last"].clone();
                        change["after"] = after.clone();
                        change["revisionReason"] = "source-correction".into();
                        changes.push(change);
                        record["last"] = after;
                    }
                }
            }
        }
    }
    for event in &events {
        let value = semantic(event);
        records.insert(
            text(event, "eventId")?.into(),
            json!({"basis":value,"last":value}),
        );
    }
    result["trackedEvents"] = tracked;
    let mut pairs = Vec::new();
    let mut enriched = Vec::new();
    for (index, mut event) in events.into_iter().chain(changes).enumerate() {
        let mut bar_end = Value::Null;
        if rows
            .last()
            .is_some_and(|r| r["time"] == event["confirmedBarTime"])
        {
            if let Some(s) = payload["nextConfirmationAt"].as_str() {
                if let Ok(stamp) = DateTime::parse_from_rfc3339(s) {
                    if let Some(stamp) = stamp.checked_sub_signed(Duration::minutes(30)) {
                        bar_end = stamp
                            .to_rfc3339_opts(
                                if stamp.timestamp_subsec_micros() == 0 {
                                    SecondsFormat::Secs
                                } else {
                                    SecondsFormat::Micros
                                },
                                false,
                            )
                            .into();
                    }
                }
            }
        }
        for (k, v) in [
            ("barEndAt", bar_end),
            ("dataRevision", result["dataRevision"].clone()),
            ("sourceFetchedAt", payload["fetchedAt"].clone()),
            ("detectedAt", json!(now)),
            ("confirmedAt", payload["fetchedAt"].clone()),
            (
                "origin",
                json!(if previous.is_none() {
                    "initial-history"
                } else {
                    "source-update"
                }),
            ),
        ] {
            event[k] = v;
        }
        let id = revision(&json!([
            event["eventId"],
            result["dataRevision"],
            payload["fetchedAt"]
        ]))?;
        event["basisSnapshotId"] = id.clone().into();
        let mut frozen = Vec::new();
        for row in rows {
            if le(need(row, "time")?, need(&event, "confirmedBarTime")?)? {
                frozen.push(row.clone());
            }
        }
        let available = frozen
            .iter()
            .any(|r| r["time"] == event["confirmedBarTime"]);
        let snapshot = json!({"snapshotId":id,"symbol":payload["symbol"],"name":payload.get("name").unwrap_or(&payload["symbol"]),"timeframe":payload.get("tf").cloned().unwrap_or(json!("D")),"source":payload.get("source"),"fetchedAt":payload["fetchedAt"],"dataRevision":result["dataRevision"],"adjustmentPolicy":"provider-adjusted","ruleVersion":result["ruleVersion"],"confirmedThrough":cutoff,"sessionPolicy":result["sessionPolicy"],"candles":frozen,"basisBarAvailable":available,"event":event});
        if index < result["events"].as_array().ok_or_else(bad)?.len() {
            enriched.push(event.clone());
        }
        pairs.push((event, snapshot));
    }
    result["events"] = enriched.into();
    Ok(pairs)
}
