//! 차트 관찰 판정의 독립 Rust 라이브러리.
//!
//! 원본은 `results/dashboard/obs-model.js`의 `judgeObs`와
//! `results/dashboard/chart-first.html`의 `obsCtx` 호출부다. 화면·서버·네트워크에
//! 의존하지 않으며, 입력 `st`/`ctx`는 호출부가 만든 JSON 값이다.
//!
//! `chart-assistant observe`가 호출할 입구:
//!
//! ```
//! use serde_json::json;
//! let request = json!({
//!     "st": {"close": 198, "don_hi": 200, "atr14": 5, "sma20": 185, "sma60": 190},
//!     "ctx": {"symbol": "AAPL", "timeframe": "D", "format": "chart", "confirmed": true}
//! });
//! let model = chart_observation_core::observe(&request).unwrap();
//! assert_eq!(model["statusId"], json!("watch"));
//! ```
//!
//! 원문과 같은 텍스트가 필요하면 [`observe_model`]이 돌려준
//! [`ObsModel::to_js_json`]을 쓴다.

mod format;
mod js;
mod judge;
mod model;
mod request;

pub use format::{intl_number, is_korean_symbol, FormatContext, FormatKind};
pub use js::{json_text, number_text};
pub use judge::{judge_obs, ObsContext};
pub use model::{Evidence, EvidenceShape, MatchedRule, ObsModel, ObsTime};
pub use request::{observe, observe_json, observe_model};

/// `OBS = { proxATR: 0.5, nearLowATR: 1.0, volOk: 1.0, rsiLo: 30, rsiHi: 50 }`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObsThresholds {
    pub prox_atr: f64,
    pub near_low_atr: f64,
    pub vol_ok: f64,
    pub rsi_lo: f64,
    pub rsi_hi: f64,
}

pub const OBS: ObsThresholds = ObsThresholds {
    prox_atr: 0.5,
    near_low_atr: 1.0,
    vol_ok: 1.0,
    rsi_lo: 30.0,
    rsi_hi: 50.0,
};

pub const RULE_VERSION: &str = "OBS-2026-09-07";

/// `FIELD_LABEL` — `obs-model.js`의 키 순서.
pub const FIELD_LABEL: [(&str, &str); 8] = [
    ("close", "종가"),
    ("sma60", "장기 평균"),
    ("sma20", "단기 평균"),
    ("don_hi", "최근 고점"),
    ("don_lo", "직전 저점"),
    ("rsi14", "RSI"),
    ("vol_ratio", "거래량 비율"),
    ("atr14", "ATR"),
];

pub fn field_label(field: &str) -> Option<&'static str> {
    FIELD_LABEL
        .iter()
        .find(|(key, _)| *key == field)
        .map(|(_, label)| *label)
}

/// `chart-first.html`의 `obsCtx`가 `sourceKind === "live"`로 나누는 값.
pub const SOURCE_VERSION_LIVE: &str = "server-live";
pub const SOURCE_VERSION_BUILTIN: &str = "data.js-exp008";

pub fn source_version(is_live: bool) -> &'static str {
    if is_live {
        SOURCE_VERSION_LIVE
    } else {
        SOURCE_VERSION_BUILTIN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_constants_match_observation_rules() {
        assert_eq!(OBS.prox_atr, 0.5);
        assert_eq!(OBS.near_low_atr, 1.0);
        assert_eq!(OBS.vol_ok, 1.0);
        assert_eq!(OBS.rsi_lo, 30.0);
        assert_eq!(OBS.rsi_hi, 50.0);
        assert_eq!(RULE_VERSION, "OBS-2026-09-07");
        assert_eq!(field_label("don_hi"), Some("최근 고점"));
        assert_eq!(field_label("unknown"), None);
        assert_eq!(source_version(true), "server-live");
        assert_eq!(source_version(false), "data.js-exp008");
    }
}
