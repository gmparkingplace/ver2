//! 원본 `_context`, `_placeholder`, `_attach_frozen`, `_fingerprint`의 값 연산.
//! 전역 상태를 읽지 않고 `PatternServices`가 넘긴 참조만 쓴다.

use crate::canonical;
use crate::family::{enabled_features, Family};
use crate::services::{Context, PatternServices};
use crate::Error;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const FINGERPRINT_FIELDS: [&str; 14] = [
    "symbol",
    "tf",
    "source",
    "candles",
    "dataRevision",
    "snapshotId",
    "fetchedAt",
    "lastConfirmedTime",
    "snapshotEligible",
    "stale",
    "lastError",
    "nextConfirmationAt",
    "confirmedPolicy",
    "adjustmentPolicy",
];

const SESSION_FIELDS: [&str; 5] = ["state", "source", "scope", "sessionDate", "lastSessionEnd"];

fn symbol(payload: &Value) -> Result<&str, Error> {
    payload
        .get("symbol")
        .and_then(Value::as_str)
        .ok_or(Error::InvalidPayload("symbol"))
}

fn timeframe(payload: &Value) -> &str {
    payload.get("tf").and_then(Value::as_str).unwrap_or("D")
}

/// Python의 `x or {}` 판정. 빈 값은 빈 세션으로 본다.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|n| n != 0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

/// 원본 `_context`: 게이트·공유 여부·저장소 참조·설정을 제출 시점에 고정한다.
pub fn context(services: &dyn PatternServices, payload: &Value) -> Result<Context, Error> {
    let symbol = symbol(payload)?;
    let tf = timeframe(payload);
    let features = enabled_features(|family| services.gate(family))?;
    let shared = services.shared_enabled()?;
    let need_store = shared
        && features
            .iter()
            .any(|slot| !slot.family.is_evidence() && services.supported(symbol, tf, slot.family));
    let mut executor = None;
    let mut levels = None;
    if need_store {
        executor = Some(services.freeze()?);
        if features
            .iter()
            .any(|slot| slot.family == Family::Horizontal)
        {
            levels = Some(services.settings(symbol, tf)?);
        }
    }
    Ok(Context {
        features,
        shared,
        executor,
        levels,
    })
}

/// 원본 `_placeholder`: 계산 전 상태와 지원 여부만 정한다.
pub fn placeholder(
    services: &dyn PatternServices,
    payload: &Value,
    family: Family,
    shared: bool,
) -> Result<Value, Error> {
    let symbol = payload
        .get("symbol")
        .cloned()
        .ok_or(Error::InvalidPayload("symbol"))?;
    let tf = timeframe(payload);
    let mut value = Map::new();
    value.insert("enabled".to_string(), Value::Bool(true));
    value.insert(
        "sourceStatus".to_string(),
        Value::String("computing".to_string()),
    );
    value.insert("symbol".to_string(), symbol);
    value.insert("timeframe".to_string(), Value::String(tf.to_string()));
    value.insert("tf".to_string(), Value::String(tf.to_string()));
    value.insert(
        "dataRevision".to_string(),
        payload.get("dataRevision").cloned().unwrap_or(Value::Null),
    );
    value.insert(
        "sourceFetchedAt".to_string(),
        payload.get("fetchedAt").cloned().unwrap_or(Value::Null),
    );
    if family.is_evidence() {
        let supported = payload
            .get("symbol")
            .and_then(Value::as_str)
            .is_some_and(|symbol| services.evidence_supported(symbol, tf));
        if !supported {
            value.insert(
                "sourceStatus".to_string(),
                Value::String("unsupported".to_string()),
            );
            value.insert(
                "reason".to_string(),
                Value::String("stock-daily-only".to_string()),
            );
        }
    } else if !shared {
        value.insert("enabled".to_string(), Value::Bool(false));
        value.insert(
            "sourceStatus".to_string(),
            Value::String("shared-cache-disabled".to_string()),
        );
    } else if !payload
        .get("symbol")
        .and_then(Value::as_str)
        .is_some_and(|symbol| services.supported(symbol, tf, family))
    {
        value.insert(
            "sourceStatus".to_string(),
            Value::String("unsupported".to_string()),
        );
    }
    Ok(Value::Object(value))
}

/// 원본 `_attach_frozen`: 공급처/달력을 다시 부르지 않고 고정된 참조로만 계산한다.
pub fn attach_frozen(
    services: &dyn PatternServices,
    payload: &Value,
    context: &Context,
) -> Result<Value, Error> {
    let mut output = payload.clone();
    if !output.is_object() {
        return Err(Error::InvalidPayload("payload-not-object"));
    }
    for slot in &context.features {
        let mut value = placeholder(services, payload, slot.family, context.shared)?;
        if value.get("sourceStatus").and_then(Value::as_str) == Some("computing") {
            value = if slot.family.is_evidence() {
                services.evaluate_evidence(payload)?
            } else {
                let executor = context
                    .executor
                    .as_ref()
                    .ok_or(Error::InvalidPayload("pattern-store-required"))?;
                let levels = if slot.family == Family::Horizontal {
                    context.levels.as_ref()
                } else {
                    None
                };
                executor.evaluate(slot.family, payload, levels)?
            };
        }
        if let Some(map) = output.as_object_mut() {
            map.insert(slot.field.to_string(), value);
        }
    }
    Ok(output)
}

/// 원본 `_fingerprint`: 응답·캐시 표시를 뺀 계산 입력만 SHA-256으로 묶는다.
pub fn fingerprint(payload: &Value, context: &Context, now: f64) -> Result<String, Error> {
    let mut basis = Map::new();
    for name in FINGERPRINT_FIELDS {
        basis.insert(
            name.to_string(),
            payload.get(name).cloned().unwrap_or(Value::Null),
        );
    }
    let session = match payload.get("marketSession") {
        None => Map::new(),
        Some(value) if !truthy(value) => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Err(Error::InvalidPayload("marketSession")),
    };
    let mut visible = Map::new();
    for name in SESSION_FIELDS {
        visible.insert(
            name.to_string(),
            session.get(name).cloned().unwrap_or(Value::Null),
        );
    }
    basis.insert("marketSession".to_string(), Value::Object(visible));
    let features = Value::Array(
        context
            .features
            .iter()
            .map(|slot| {
                Value::Array(vec![
                    Value::String(slot.field.to_string()),
                    Value::String(slot.family.name().to_string()),
                ])
            })
            .collect(),
    );
    basis.insert("features".to_string(), features);
    basis.insert("shared".to_string(), Value::Bool(context.shared));
    basis.insert(
        "levels".to_string(),
        context.levels.clone().unwrap_or(Value::Null),
    );
    let fresh = payload
        .get("fetchedAt")
        .and_then(Value::as_str)
        .and_then(|stamp| chart_market_store::epoch(stamp).ok())
        .is_some_and(|stamp| {
            let age = now - stamp;
            (0.0..=90.0).contains(&age)
        });
    basis.insert("provisionalTimeEligible".to_string(), Value::Bool(fresh));
    let text = canonical::dumps(&Value::Object(basis))?;
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}
