//! 저점 R/H 구조·판정·화면 맥락의 순수 Rust 구현.
//! 원본은 검산 자료일 뿐 제품 실행에 호출되지 않는다.
mod context;
mod entry;
mod rules;
use chrono::{Datelike, NaiveDate};
pub use context::{choose, geometry, low, markers, read_cache, visible, LowCache, LowContext};
pub use entry::{describe, evaluate};
pub use rules::analyze;
use serde_json::{json, Value};

pub const VERSION: &str = "low-entry-v1";
pub const FOUNDATION_VERSION: &str = "low-entry-v1-draft";
pub(crate) fn n(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}
pub(crate) fn integer(v: &Value) -> Option<usize> {
    let x = n(v);
    (x.is_finite() && x >= 0.0 && x.fract() == 0.0 && x <= 9_007_199_254_740_991.0)
        .then_some(x as usize)
}
pub(crate) fn num(v: f64) -> Value {
    if v.is_finite() {
        json!(v)
    } else {
        Value::Null
    }
}
pub(crate) fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(_) => n(v) != 0.0,
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
pub(crate) fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub(crate) fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
pub(crate) use chart_js_json::stringify as js;
pub(crate) fn lt(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(a), Value::String(b)) => a < b,
        _ => n(a) < n(b),
    }
}
pub(crate) fn eq(a: &Value, b: &Value) -> bool {
    if a.is_number() && b.is_number() {
        n(a) == n(b)
    } else {
        a == b
    }
}
pub(crate) fn le(a: &Value, b: &Value) -> bool {
    eq(a, b) || lt(a, b)
}
fn valid_time(v: &Value, tf: &str, stock: bool) -> bool {
    if tf == "H4" {
        let t = n(v);
        return t.is_finite()
            && t.fract() == 0.0
            && t > 0.0
            && t <= 9_007_199_254_740_991.0
            && t % if stock { 60.0 } else { 14400.0 } == 0.0
            && t * 1000.0 <= 8_640_000_000_000_000.0;
    }
    let Some(t) = v.as_str() else { return false };
    t.len() == 10
        && t.as_bytes()[4] == b'-'
        && t.as_bytes()[7] == b'-'
        && t.bytes()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        && NaiveDate::parse_from_str(t, "%Y-%m-%d")
            .is_ok_and(|d| d.year() > 0 && d.format("%Y-%m-%d").to_string() == t)
}
fn foundation_params(input: Option<&Value>) -> Option<Value> {
    let def = json!({"leftBars":2,"rightBars":2,"atrPeriod":14});
    let input = input.unwrap_or(&def);
    let obj = input.as_object()?;
    if obj.keys().any(|k| def.get(k).is_none()) {
        return None;
    }
    let mut p = def.clone();
    for (k, v) in obj {
        p[k] = v.clone();
    }
    if ["leftBars", "rightBars"]
        .iter()
        .any(|k| integer(&p[*k]).is_none_or(|n| !(1..=5).contains(&n)))
        || n(&p["atrPeriod"]) != 14.0
    {
        return None;
    }
    Some(p)
}
/// 원본 기초 분석: 확정 구간 검증, Wilder ATR14, 확정 피벗.
pub fn foundation(input: &Value) -> Value {
    let base = json!({"version":FOUNDATION_VERSION,"stage":"foundation","status":"invalid-data","error":null,"dataWarnings":[],"observedThrough":null,"confirmedThrough":null,"basis":null,"parameters":null,"series":[],"pivots":[],"structures":[]});
    let reject = |code: &str, details: Value| {
        let mut out = base.clone();
        let mut error = json!({"code":code});
        if let Some(o) = details.as_object() {
            for (k, v) in o {
                error[k] = v.clone();
            }
        }
        out["error"] = error;
        out
    };
    if !input.is_object() {
        return reject("invalid-input", json!({}));
    }
    let tf = s(&input["timeframe"]);
    if !["D", "W", "M", "H4"].contains(&tf) {
        let mut out = base;
        out["status"] = json!("unsupported");
        out["reason"] = json!("timeframe-not-supported");
        return out;
    }
    let Some(symbol) = input["symbol"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 32)
    else {
        return reject("invalid-symbol", json!({}));
    };
    let upper = symbol.to_uppercase();
    let coin = upper.strip_suffix("-USD").is_some_and(|p| {
        !p.is_empty()
            && p.bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    });
    let stock = tf == "H4" && !coin;
    let Some(p) = foundation_params(input.get("params")) else {
        return reject("invalid-parameters", json!({}));
    };
    if input
        .get("version")
        .is_some_and(|v| v != FOUNDATION_VERSION)
    {
        return reject("unsupported-version", json!({}));
    }
    let Some(bars) = input["candles"].as_array() else {
        return reject("invalid-candles", json!({}));
    };
    if input.get("observedThrough").is_none() || input.get("confirmedThrough").is_none() {
        return reject("cutoff-required", json!({}));
    }
    let observed = &input["observedThrough"];
    let through = &input["confirmedThrough"];
    if bars.is_empty() {
        if !observed.is_null() || !through.is_null() {
            return reject("invalid-cutoff", json!({}));
        }
        let mut out = base;
        out["status"] = json!("unavailable");
        out["reason"] = json!("no-candles");
        out["parameters"] = p;
        return out;
    }
    if !valid_time(observed, tf, stock) {
        return reject("invalid-observed-cutoff", json!({}));
    }
    let Some(end) = bars
        .iter()
        .position(|b| b.get("time").is_some_and(|t| eq(t, observed)))
    else {
        return reject("observed-cutoff-not-found", json!({}));
    };
    let mut confirmed = None;
    let mut previous = Value::Null;
    for (i, b) in bars.iter().enumerate().take(end + 1) {
        if !b.is_object() {
            return reject("invalid-bar", json!({"index":i}));
        }
        let t = &b["time"];
        let mut detail = json!({"index":i});
        if let Some(t) = b.get("time") {
            detail["time"] = t.clone();
        }
        if !valid_time(t, tf, stock) {
            return reject("invalid-bar-time", detail);
        }
        if stock && integer(&b["missingBarsBefore"]).is_none() {
            return reject("session-continuity-required", detail);
        }
        if !previous.is_null() && le(t, &previous) {
            return reject("invalid-bar-order", detail);
        }
        for field in ["open", "high", "low", "close"] {
            if !b[field].is_null() && (!n(&b[field]).is_finite() || n(&b[field]) <= 0.0) {
                detail["field"] = json!(field);
                return reject("invalid-price", detail);
            }
        }
        if n(&b["high"]) < n(&b["low"])
            || ["open", "close"]
                .iter()
                .any(|k| n(&b[*k]) > n(&b["high"]) || n(&b[*k]) < n(&b["low"]))
        {
            return reject("invalid-ohlc-range", detail);
        }
        if !b["volume"].is_null() && (!n(&b["volume"]).is_finite() || n(&b["volume"]) < 0.0) {
            return reject("invalid-volume", detail);
        }
        previous = t.clone();
        if eq(t, through) {
            confirmed = Some(i);
        }
    }
    if !through.is_null() {
        if !valid_time(through, tf, stock) {
            return reject("invalid-confirmed-cutoff", json!({}));
        }
        if lt(observed, through) {
            return reject("confirmation-after-observation", json!({}));
        }
        if confirmed.is_none() {
            return reject("confirmed-cutoff-not-found", json!({}));
        }
    }
    let mut series = Vec::new();
    let mut warnings = Vec::new();
    let mut segment = -1i64;
    let mut needs_segment = true;
    let mut previous_close = None;
    let mut seed = Vec::new();
    let mut atr = None;
    for (i, b) in bars.iter().enumerate().take(end + 1) {
        let ready = ["open", "high", "low", "close"]
            .iter()
            .all(|k| n(&b[*k]).is_finite());
        let volume = if b["volume"].is_null() {
            "missing"
        } else if n(&b["volume"]) == 0.0 {
            "zero"
        } else {
            "known"
        };
        if volume == "missing" {
            warnings.push(json!({"code":"volume-missing","index":i,"time":b["time"]}));
        }
        let gap = tf == "H4"
            && i > 0
            && if stock {
                n(&b["missingBarsBefore"]) > 0.0
            } else {
                n(&b["time"]) - n(&bars[i - 1]["time"]) != 14400.0
            };
        if gap {
            warnings.push(json!({"code":"bar-gap","index":i,"time":b["time"]}));
            needs_segment = true;
            previous_close = None;
            seed.clear();
            atr = None;
        }
        let conf = confirmed.is_some_and(|c| i <= c);
        if !ready {
            warnings.push(json!({"code":"price-missing","index":i,"time":b["time"]}));
            needs_segment = true;
            previous_close = None;
            seed.clear();
            atr = None;
            series.push(json!({"time":b["time"],"segment":null,"priceReady":false,"volumeStatus":volume,"confirmed":conf,"tr":null,"atr":null,"previewAtr":null}));
            continue;
        }
        if needs_segment {
            segment += 1;
            needs_segment = false;
        }
        let tr = previous_close.map_or(n(&b["high"]) - n(&b["low"]), |close: f64| {
            (n(&b["high"]) - n(&b["low"]))
                .max((n(&b["high"]) - close).abs())
                .max((n(&b["low"]) - close).abs())
        });
        if let Some(a) = atr {
            atr = Some(a + (tr - a) / 14.0);
        } else {
            seed.push(tr);
            if seed.len() == 14 {
                atr = Some(
                    seed.iter()
                        .enumerate()
                        .fold(0.0, |mean, (j, v)| mean + (v - mean) / (j + 1) as f64),
                );
                seed.clear();
            }
        }
        previous_close = Some(n(&b["close"]));
        series.push(json!({"time":b["time"],"segment":segment,"priceReady":true,"volumeStatus":volume,"confirmed":conf,"tr":if conf{num(tr)}else{Value::Null},"atr":if conf{atr.map(num).unwrap_or(Value::Null)}else{Value::Null},"previewAtr":if conf{Value::Null}else{atr.map(num).unwrap_or(Value::Null)}}));
    }
    let mut pivots = Vec::new();
    let left = integer(&p["leftBars"]).unwrap_or(2);
    let right = integer(&p["rightBars"]).unwrap_or(2);
    if let Some(c) = confirmed {
        for j in left..=c.saturating_sub(right) {
            if j + right > c {
                continue;
            }
            let curr = &series[j];
            if !truth(&curr["priceReady"])
                || series[j - left..=j + right]
                    .iter()
                    .any(|b| !truth(&b["priceReady"]) || b["segment"] != curr["segment"])
            {
                continue;
            }
            for (kind, field, direction) in [("low", "low", -1.0), ("high", "high", 1.0)] {
                let price = n(&bars[j][field]);
                if bars[j - left..j]
                    .iter()
                    .all(|b| direction * price >= direction * n(&b[field]))
                    && bars[j + 1..=j + right]
                        .iter()
                        .all(|b| direction * price > direction * n(&b[field]))
                {
                    pivots.push(json!({"kind":kind,"price":num(price),"occurredAt":curr["time"],"knownAt":series[j+right]["time"],"index":j,"knownIndex":j+right,"segment":curr["segment"],"atrBefore":if series[j-1]["segment"]==curr["segment"]{series[j-1]["atr"].clone()}else{Value::Null}}));
                }
            }
        }
    }
    let current = confirmed.map(|i| &series[i]);
    let ready = current.is_some_and(|c| truth(&c["priceReady"]) && n(&c["atr"]) > 0.0);
    let status = if confirmed.is_none() {
        "unconfirmed"
    } else if ready {
        "ready"
    } else {
        "insufficient-data"
    };
    let reason = if current.is_none() {
        json!("no-confirmed-bars")
    } else if current.is_some_and(|c| !truth(&c["priceReady"])) {
        json!("price-gap")
    } else if current.is_some_and(|c| n(&c["atr"]) == 0.0) {
        json!("atr-zero")
    } else if ready {
        Value::Null
    } else {
        json!("atr-warmup")
    };
    let mut out = base;
    for (k, v) in [
        ("status", json!(status)),
        ("reason", reason),
        ("symbol", json!(upper)),
        ("timeframe", json!(tf)),
        ("parameters", p),
        ("observedThrough", observed.clone()),
        ("confirmedThrough", through.clone()),
        ("basis", current.map_or(Value::Null, |c| c["time"].clone())),
        ("dataWarnings", json!(warnings)),
        ("series", json!(series)),
        ("pivots", json!(pivots)),
    ] {
        out[k] = v;
    }
    out
}
