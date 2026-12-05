//! 요청 JSON 해석. `chart-assistant observe`의 한 줄 계약이다.
//!
//! ```json
//! {"st": {...}|null, "ctx": {"symbol": "...", "timeframe": "D",
//!   "sourceVersion": "...", "confirmed": true, "format": "chart"}}
//! ```
//!
//! `st`가 없으면 JavaScript `undefined`와 같고, `ctx`가 없으면 `{}`와 같다.
//! `format`은 `"model"`(기본, `judgeObs(st, {})`) 또는 `"chart"`(화면 표시)다.

use crate::js::truthy;
use crate::judge::{judge_obs, ObsContext};
use crate::model::ObsModel;
use crate::FormatContext;
use serde_json::Value;

/// 요청을 해석해 판정 모델을 만든다.
pub fn observe_model(input: &Value) -> Result<ObsModel, String> {
    let object = input
        .as_object()
        .ok_or_else(|| "요청은 JSON 객체여야 합니다.".to_owned())?;
    let st = object.get("st");
    let ctx = match object.get("ctx") {
        None | Some(Value::Null) => ObsContext::default(),
        Some(Value::Object(map)) => {
            let format = match map.get("format") {
                None | Some(Value::Null) => FormatContext::model(),
                Some(Value::String(kind)) if kind == "model" => FormatContext::model(),
                Some(Value::String(kind)) if kind == "chart" => FormatContext::chart(),
                Some(_) => {
                    return Err("ctx.format은 \"model\" 또는 \"chart\"여야 합니다.".to_owned())
                }
            };
            ObsContext {
                symbol: map.get("symbol").cloned().unwrap_or(Value::Null),
                timeframe: map.get("timeframe").cloned().unwrap_or(Value::Null),
                source_version: map.get("sourceVersion").cloned().unwrap_or(Value::Null),
                confirmed: truthy(map.get("confirmed")),
                format,
            }
        }
        Some(_) => return Err("ctx는 JSON 객체여야 합니다.".to_owned()),
    };
    Ok(judge_obs(st, &ctx))
}

/// 요청을 해석해 `JSON.stringify(model)`과 같은 키 순서의 값을 돌려준다.
pub fn observe(input: &Value) -> Result<Value, String> {
    observe_model(input).map(|model| model.to_value())
}

/// 요청을 해석해 `JSON.stringify(model)`과 같은 텍스트를 돌려준다.
pub fn observe_json(input: &Value) -> Result<String, String> {
    observe_model(input).map(|model| model.to_js_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_without_state_is_unknown() {
        let model = observe_model(&json!({})).unwrap();
        assert_eq!(model.status_id, "unknown");
        assert_eq!(model.bar_time, crate::ObsTime::Null);
    }

    #[test]
    fn chart_format_changes_price_and_average_words() {
        let request = json!({
            "st": {"close": 72000, "sma20": 70000, "sma60": 65000},
            "ctx": {"symbol": "005930.KS", "timeframe": "W", "format": "chart"}
        });
        let model = observe_model(&request).unwrap();
        assert_eq!(model.status_id, "uptrend");
        assert!(model.reason.contains("20주 평균"));
        assert!(model.reason.contains("60주 평균"));

        let request = json!({
            "st": {"close": 72000, "don_lo": 75000, "atr14": 1000, "sma60": 76000},
            "ctx": {"symbol": "005930.KS", "timeframe": "D", "format": "chart"}
        });
        let model = observe_model(&request).unwrap();
        assert_eq!(model.status_id, "breaklow");
        assert!(model.reason.contains("72,000원"));
        assert!(model.reason.contains("75,000원"));
    }

    #[test]
    fn invalid_format_is_rejected() {
        let error = observe_model(&json!({"ctx": {"format": "html"}})).unwrap_err();
        assert!(error.contains("ctx.format"));
    }
}
