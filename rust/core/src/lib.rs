//! 정규화한 일봉을 받는 독립 판정 모듈. 수집·화면·주문·기간 청산은 다루지 않는다.
pub mod decision;
pub mod producer;
pub mod timing;

use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Deserialize, Clone, Debug)]
pub struct Bar {
    #[serde(alias = "timestamp")]
    pub time: String,
    #[serde(alias = "openPrice")]
    pub open: f64,
    #[serde(alias = "highPrice")]
    pub high: f64,
    #[serde(alias = "lowPrice")]
    pub low: f64,
    #[serde(alias = "closePrice")]
    pub close: f64,
    pub volume: f64,
}

pub fn checked_bars(value: &Value) -> Result<Vec<Bar>, String> {
    let bars: Vec<Bar> = serde_json::from_value(value.clone())
        .map_err(|_| "정규화한 일봉 배열이 필요합니다.".to_owned())?;
    let mut prev = None;
    for (i, b) in bars.iter().enumerate() {
        let date = NaiveDate::parse_from_str(&b.time, "%Y-%m-%d").ok();
        let date_ok = date.is_some()
            && b.time.len() == 10
            && b.time.as_bytes()[4] == b'-'
            && b.time.as_bytes()[7] == b'-'
            && prev.is_none_or(|x| date > Some(x));
        let numbers = [b.open, b.high, b.low, b.close, b.volume]
            .iter()
            .all(|x| x.is_finite());
        if !date_ok
            || !numbers
            || b.low <= 0.0
            || b.volume < 0.0
            || b.low > b.open.min(b.close)
            || b.high < b.open.max(b.close)
        {
            return Err(format!(
                "{i}번째 일봉의 날짜 순서·가격·거래량을 확인하세요."
            ));
        }
        prev = date;
    }
    Ok(bars)
}

pub fn contract(frame: &Value, context: &Value) -> Result<Value, String> {
    daily_contract(frame, context, false)
}

/// 이미 계산된 일봉과 사용자가 보고 있는 주기는 별개의 값이다.
/// 검색 복기 중 주기만 달라져도 평가 자체는 유지하고 원래 식별자만 떼어야 한다.
/// 원시 일봉으로 주봉이나 분봉을 만들었다고 반환하지 않는다.
fn daily_contract(frame: &Value, context: &Value, supplied_frame: bool) -> Result<Value, String> {
    if !frame.is_object() || !context.is_object() {
        return Err("frame과 context 객체가 필요합니다.".into());
    }
    if context
        .get("family")
        .filter(|v| !v.is_null())
        .is_some_and(|v| v != "legacy")
        || (context.get("tf").is_some_and(|v| !v.is_null() && v != "D")
            && !(supplied_frame
                && frame.get("tf").is_some_and(|v| v == "D")
                && context.get("historical") == Some(&Value::Bool(true))))
    {
        return Err("지원 범위는 legacy 일봉입니다.".into());
    }
    if let Some(selected) = context.get("selected") {
        let a = selected.as_array().ok_or("selected는 배열이어야 합니다.")?;
        if a.iter().any(|s| s == "R" || s == "H") {
            return Err("저점 R/H 전략은 legacy EntryModel에서 지원하지 않습니다.".into());
        }
    }
    if let Some(v) = context.get("index").filter(|v| !v.is_null()) {
        if !v
            .as_f64()
            .is_some_and(|n| n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0)
        {
            return Err("index는 안전한 정수 또는 null이어야 합니다.".into());
        }
    }
    decision::evaluate(frame, context)
}

fn attach(frame: &mut Map<String, Value>, meta: Option<&Value>) -> Result<(), String> {
    if let Some(meta) = meta {
        let m = meta.as_object().ok_or("meta는 객체여야 합니다.")?;
        for (k, v) in m {
            if !matches!(
                k.as_str(),
                "source"
                    | "lastConfirmedTime"
                    | "marketSession"
                    | "fetchedAt"
                    | "snapshotEligible"
                    | "barAsOf"
                    | "confirmed"
                    | "symbol"
                    | "tf"
                    // 검색 당시 판정의 자료 개정과 식별자도 프레임 메타로 받는다.
                    // 값의 검증·생성은 decision의 몫이고 여기서는 전달만 한다.
                    | "dataRevision"
                    | "decisionIdentity"
            ) {
                return Err(format!("알 수 없는 시세 상태: {k}"));
            }
            frame.insert(k.clone(), v.clone());
        }
    }
    Ok(())
}

/// 한 입력에 대해 원천 계산을 한 번만 수행하고 여러 시점·설정의 판정을 순서대로 반환한다.
/// 맥락에 거래 시각이 필요한 경우 호출자가 `now`(유닉스 밀리초)를 명시한다.
pub fn run(req: &Value) -> Result<Value, String> {
    let obj = req.as_object().ok_or("객체 입력이 필요합니다.")?;
    match obj.get("op").and_then(Value::as_str) {
        Some("frame") => Ok(producer::produce(&checked_bars(&req["bars"])?)),
        Some("decision") => daily_contract(&req["frame"], &req["context"], true),
        Some("evaluate") => {
            let mut f = producer::produce(&checked_bars(&req["bars"])?);
            let m = f
                .as_object_mut()
                .ok_or("일봉 계산 결과가 객체가 아닙니다.")?;
            attach(m, req.get("meta"))?;
            contract(&f, &req["context"])
        }
        Some("batch") => {
            let mut f = producer::produce(&checked_bars(&req["bars"])?);
            let requests = req["requests"]
                .as_array()
                .ok_or("requests 배열이 필요합니다.")?;
            let mut out = Vec::with_capacity(requests.len());
            for r in requests {
                // 이전 호출의 오류·마감 정보가 다음 시각에 남지 않게 원천 네 필드만 유지한다.
                let m = f
                    .as_object_mut()
                    .ok_or("일봉 계산 결과가 객체가 아닙니다.")?;
                m.retain(|k, _| matches!(k.as_str(), "candles" | "state" | "lines" | "marks"));
                attach(m, r.get("meta"))?;
                out.push(contract(&f, &r["context"])?);
            }
            Ok(Value::Array(out))
        }
        _ => Err("op는 frame, decision, evaluate 또는 batch입니다.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn invalid_inputs_do_not_become_quiet_no_signal() {
        let b = json!({"timestamp":"2024-02-29","openPrice":1,"lowPrice":1,"highPrice":2,"closePrice":2,"volume":0});
        assert!(checked_bars(&json!([&b])).is_ok());
        assert!(checked_bars(&json!([&b, &b])).is_err());
        let mut k = b.clone();
        k["timestamp"] = json!("2023-02-29");
        assert!(checked_bars(&json!([k])).is_err());
        let mut k = b.clone();
        k["volume"] = json!(-1);
        assert!(checked_bars(&json!([k])).is_err());
        assert!(contract(&json!({}), &json!({"family":"low"})).is_err());
        assert!(contract(&json!({}), &json!({"tf":"H4"})).is_err());
        assert!(run(&json!({"op":"evaluate","bars":[],"meta":{"state":[]},"context":{}})).is_err());
    }
}
