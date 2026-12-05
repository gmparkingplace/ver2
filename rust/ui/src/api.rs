//! 5단계(축소): same-origin API 모드 판정·fetch 응답 파싱·오류 봉투 표시.
//!
//! - 페이지가 `http(s)://`면 `/api/universe`로 서버를 확인한다(원본 `detectServer`).
//!   200이면 API 모드, 503 `{"kind":"offline"}`이면 오프라인 폴백, 그 외/네트워크 실패면
//!   서버 미연결 폴백이다. 폴백은 **명시 문구**로만 표시하고 성공으로 위장하지 않는다.
//! - `/api/lookup?code=`·`/api/intraday?code=&tf=` 응답은 프레임 객체(원본
//!   `LIVE_D[symbol]=j`)이므로 `candles`를 렌더러 프레임으로 옮긴다.
//! - 오류 봉투(`error/kind/upstreamStatus/retryAt/lastSuccessAt/stale`)와 상태 코드를
//!   그대로 표시하고, 429는 `Retry-After`를 안내한다. 새 계산은 하지 않는다.

use serde_json::Value;

use crate::fmt::{clock, js_number_text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiMode {
    /// `file://` — 원본처럼 내장 자료 모드.
    File,
    /// http(s) 서버 확인 중.
    Probing,
    /// `/api/*` 실제 데이터 모드.
    Api,
    /// 서버 없음/오프라인 폴백. 사유 문구를 함께 보관한다.
    Fallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchKind {
    Probe,
    Lookup,
    Intraday,
    SectorCatalog,
    SectorOverview,
    SectorNode,
    ScreenerFrames,
    Research,
    ScreenerPrepare,
}

impl FetchKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Probe => "probe",
            Self::Lookup => "lookup",
            Self::Intraday => "intraday",
            Self::SectorCatalog => "sector-catalog",
            Self::SectorOverview => "sector-overview",
            Self::SectorNode => "sector-node",
            Self::ScreenerFrames => "screener-frames",
            Self::Research => "research",
            Self::ScreenerPrepare => "screener-prepare",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Option<Self> {
        match text {
            "probe" => Some(Self::Probe),
            "lookup" => Some(Self::Lookup),
            "intraday" => Some(Self::Intraday),
            "sector-catalog" => Some(Self::SectorCatalog),
            "sector-overview" => Some(Self::SectorOverview),
            "sector-node" => Some(Self::SectorNode),
            "screener-frames" => Some(Self::ScreenerFrames),
            "research" => Some(Self::Research),
            "screener-prepare" => Some(Self::ScreenerPrepare),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataError {
    pub status: u16,
    pub error: String,
    pub kind: String,
    pub upstream_status: Option<i64>,
    pub retry_at: Option<String>,
    pub last_success_at: Option<String>,
    pub stale: Option<bool>,
    pub retry_after: Option<String>,
}

/// 원본 `Handler.api` 오류 봉투를 파싱한다. JSON이 아니면 HTTP 문구만 남긴다.
pub fn parse_error(status: u16, retry_after: Option<&str>, body: &str) -> DataError {
    let value: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    DataError {
        status,
        error: value.get("error").and_then(Value::as_str).unwrap_or("").to_owned(),
        kind: value.get("kind").and_then(Value::as_str).unwrap_or("").to_owned(),
        upstream_status: value.get("upstreamStatus").and_then(Value::as_i64),
        retry_at: value.get("retryAt").and_then(Value::as_str).map(str::to_owned),
        last_success_at: value.get("lastSuccessAt").and_then(Value::as_str).map(str::to_owned),
        stale: value.get("stale").and_then(Value::as_bool),
        retry_after: retry_after.map(str::to_owned),
    }
}

impl DataError {
    pub fn is_offline(&self) -> bool {
        self.status == 503 && self.kind == "offline"
    }

    /// 원본 봉투 필드를 그대로 드러내는 표시 문구.
    pub fn display(&self) -> String {
        let mut text = match (self.status, self.kind.as_str()) {
            (429, _) => match &self.retry_after {
                Some(seconds) => format!("요청 한도 초과 · Retry-After {seconds}초 후 다시 시도"),
                None => "요청 한도 초과 · 잠시 후 다시 시도".to_owned(),
            },
            (503, "offline") => "서버 오프라인 · 내장 자료 표시 중(서버 데이터 아님)".to_owned(),
            (503, kind) if kind.is_empty() => "서버 사용 불가 · 내장 자료 표시 중".to_owned(),
            (503, kind) => format!("서버 사용 불가({kind}) · 내장 자료 표시 중"),
            (400, _) if !self.error.is_empty() => format!("요청 오류: {}", self.error),
            (400, _) => "요청 오류(HTTP 400)".to_owned(),
            (status, kind) if !kind.is_empty() => format!("조회 실패 HTTP {status} · {kind}"),
            (status, _) => format!("조회 실패 HTTP {status}"),
        };
        if let Some(upstream) = self.upstream_status {
            text.push_str(&format!(" · 공급처 HTTP {upstream}"));
        }
        if let Some(retry_at) = &self.retry_at {
            text.push_str(&format!(" · 재시도 가능 {}", clock(retry_at)));
        }
        if let Some(last) = &self.last_success_at {
            text.push_str(&format!(" · 마지막 성공 {}", clock(last)));
        }
        if self.stale == Some(true) {
            text.push_str(" · 이전 저장값(오래됨)");
        }
        if !self.error.is_empty() && !matches!(self.status, 400) {
            text.push_str(&format!(" · {}", self.error));
        }
        text
    }
}

/// 서버 확인 응답 판정. `None`은 API 모드, `Some(문구)`는 폴백 사유.
pub fn probe_result(status: u16, retry_after: Option<&str>, body: &str) -> Option<String> {
    if status == 200 {
        return None;
    }
    let error = parse_error(status, retry_after, body);
    Some(match error.status {
        503 if error.kind == "offline" => "서버 오프라인 모드 · 내장 자료 표시 중".to_owned(),
        503 => error.display(),
        _ => format!("서버 확인 실패(HTTP {status}) · 내장 자료 표시 중"),
    })
}

/// 현재 주기의 프레임을 고른다. `D`는 응답 자체, `W`/`M`은 응답의 weekly/monthly,
/// `H4`는 intraday 응답 자체다(원본 `frameOf`/`LIVE_D` 구조와 같다).
pub fn frame_for_timeframe<'a>(payload: &'a Value, tf: &str) -> Option<&'a Value> {
    let candidate = match tf {
        "W" => payload.get("weekly"),
        "M" => payload.get("monthly"),
        _ => Some(payload),
    }?;
    let candles = candidate.get("candles")?.as_array()?;
    (!candles.is_empty()).then_some(candidate)
}

/// 원본 프레임 → 렌더러 입력 프레임. 좌표·라인 계산은 하지 않는다.
pub fn renderer_frame(payload: &Value) -> Value {
    // 서버가 이미 계산한 이동평균선·전략 표식·패턴 오버레이를 버리지 않고 넘긴다.
    // 렌더러는 이 값을 그대로 그리며 새 계산을 하지 않는다.
    let mut frame = serde_json::json!({
        "symbol": payload.get("symbol").cloned().unwrap_or(Value::Null),
        "candles": payload.get("candles").cloned().unwrap_or(Value::Array(Vec::new())),
        "confirmed": payload.get("confirmed").cloned().unwrap_or(Value::Bool(true)),
        "source": payload.get("source").cloned().unwrap_or(Value::Null),
        "tf": payload.get("tf").cloned().unwrap_or(Value::Null),
    });
    if let Some(map) = frame.as_object_mut() {
        for key in ["lines", "marks", "overlays"] {
            if let Some(value) = payload.get(key) {
                map.insert(key.to_owned(), value.clone());
            }
        }
    }
    frame
}

/// 차트 하단 기준 문구(서버 응답 메타만 사용).
pub fn basis_line(payload: &Value, tf: &str) -> String {
    let symbol = payload.get("symbol").and_then(Value::as_str).unwrap_or("—");
    let candles = payload.get("candles").and_then(Value::as_array).map_or(0, Vec::len);
    let fetched = payload.get("fetchedAt").and_then(Value::as_str);
    let stale = payload.get("stale").and_then(Value::as_bool).unwrap_or(false);
    let mut text = format!("서버 조회 · {symbol} · {}봉", js_number_text(candles as f64));
    if !tf.is_empty() {
        text = format!("{text} · 기준 {tf}");
    }
    if let Some(fetched) = fetched {
        text.push_str(&format!(" · 조회 시각 {}", clock(fetched)));
    }
    if stale {
        text.push_str(" · 이전 저장값(오래됨)");
    }
    text
}

/// 서버 응답의 진입/종합판단이 있으면 최소 문구로 옮긴다.
/// 형태가 다르거나 없으면 `None`(호출측이 "미이식" 표시).
pub fn minimal_verdict(payload: &Value) -> Option<Vec<(&'static str, String)>> {
    let decision = payload.get("decision").filter(|value| value.is_object());
    let entry = payload.get("entry").filter(|value| value.is_object());
    let observation = payload.get("observation").filter(|value| value.is_object());
    let mut slots = Vec::new();
    if let Some(decision) = decision {
        if let Some(label) = decision.get("label").and_then(Value::as_str) {
            slots.push(("verdictLabel", label.to_owned()));
        }
        if let Some(reason) = decision.get("reason").and_then(Value::as_str) {
            slots.push(("verdictReason", reason.to_owned()));
        }
        if let Some(evidence) = decision.get("evidence").and_then(Value::as_str) {
            slots.push(("verdictEvidence", evidence.to_owned()));
        }
    }
    if let Some(entry) = entry {
        if let Some(reason) = entry.get("reason").and_then(Value::as_str) {
            slots.push(("entryReason", reason.to_owned()));
        }
        if let Some(basis) = entry.get("basis").and_then(Value::as_str) {
            slots.push(("entryBasis", basis.to_owned()));
        }
        if let Some(setup) = entry.get("setup").and_then(Value::as_str) {
            slots.push(("entrySetup", setup.to_owned()));
        }
        if let Some(risk) = entry.get("risk").and_then(Value::as_str) {
            slots.push(("entryRisk", risk.to_owned()));
        }
    }
    if let Some(observation) = observation {
        if let Some(message) = observation.get("message").and_then(Value::as_str) {
            slots.push(("obsMeta", message.to_owned()));
        }
    }
    (!slots.is_empty()).then_some(slots)
}

pub const PANELS_NOT_MIGRATED: &str = "미이식 · 서버 응답의 진입·관찰·지표 표시는 다음 단계(내장 자료 표시 아님)";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_envelope_display_includes_fields() {
        let error = parse_error(
            429,
            Some("30"),
            r#"{"error":"rate limited","kind":"rate-limit","upstreamStatus":429,"retryAt":"2026-09-05T09:31:00+09:00","lastSuccessAt":"2026-09-05T09:20:00+09:00","stale":true}"#,
        );
        let text = error.display();
        assert!(text.contains("Retry-After 30"))
        ;
        assert!(text.contains("공급처 HTTP 429"));
        assert!(text.contains("재시도 가능"));
        assert!(text.contains("마지막 성공"));
        assert!(text.contains("이전 저장값"));
        let offline = parse_error(503, None, r#"{"error":"offline mode","kind":"offline"}"#);
        assert!(offline.is_offline());
        assert!(offline.display().contains("서버 오프라인"));
        assert!(!error.is_offline());
    }

    #[test]
    fn probe_classification_is_honest() {
        assert_eq!(probe_result(200, None, "{}"), None);
        assert_eq!(
            probe_result(503, None, r#"{"error":"offline mode","kind":"offline"}"#),
            Some("서버 오프라인 모드 · 내장 자료 표시 중".to_owned())
        );
        assert!(probe_result(500, None, "{}").expect("폴백").contains("HTTP 500"));
        assert!(probe_result(404, None, "").expect("폴백").contains("HTTP 404"));
    }

    #[test]
    fn frames_choose_by_timeframe_and_validate_candles() {
        let payload = serde_json::json!({
            "symbol": "005930.KS",
            "candles": [{"time": "2026-09-04", "open": 1, "high": 2, "low": 1, "close": 2, "volume": 10}],
            "weekly": {"candles": [{"time": "2026-09-04", "open": 1, "high": 2, "low": 1, "close": 2}]},
            "monthly": {"candles": []},
        });
        assert!(frame_for_timeframe(&payload, "D").is_some());
        assert!(frame_for_timeframe(&payload, "W").is_some());
        assert!(frame_for_timeframe(&payload, "M").is_none());
        let rendered = renderer_frame(&payload);
        assert_eq!(rendered["candles"].as_array().map(Vec::len), Some(1));
        assert!(basis_line(&payload, "D").contains("005930.KS"));
    }

    #[test]
    fn minimal_verdict_only_maps_present_fields() {
        let payload = serde_json::json!({"entry": {"reason": "조건 미충족"}, "decision": {"label": "관망"}});
        let slots = minimal_verdict(&payload).expect("매핑");
        assert!(slots.iter().any(|(key, value)| *key == "entryReason" && value == "조건 미충족"));
        assert!(slots.iter().any(|(key, value)| *key == "verdictLabel" && value == "관망"));
        assert!(minimal_verdict(&serde_json::json!({})).is_none());
    }
}
