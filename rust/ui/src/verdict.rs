//! 종합판단 라벨 매핑(`results/dashboard/verdict.js`)의 Rust 이식.
//!
//! **계산기를 다시 쓰는 것이 아니다.** 이미 검증된 진입 계약(`chart-entry-core::contract`)
//! 출력의 `code`·`reason`·`continuation`·`exitEvidence`·`provisional` 등을
//! 관망·홀드·매수·매도·보류 문구로 대응시키는 순수 규칙만 옮긴다.
//!
//! 기대값은 원본 `verdict.js`(수정 없음)를 원본 페이지 헤드리스에서 케이스별로
//! 두 번 기록해 고정했다. 문구·순서·구분자·허용오차 0 비교는
//! `verification/oracle-panels.json`과 `verification/panel-expected.json`이 맡는다.
//! 시장 위험(`market`) 입력은 이 화면에 연결하지 않았지만 규칙은 옮겨 두고 시험한다.

use serde_json::Value;

use crate::fmt;

/// `verdict.js`의 라벨 표.
pub const LABELS: [(&str, &str); 5] = [
    ("buy", "매수"),
    ("sell", "매도"),
    ("hold", "홀드"),
    ("wait", "관망"),
    ("blocked", "판단 보류"),
];

/// `verdict.js`의 톤 표.
pub const TONES: [(&str, &str); 5] = [
    ("buy", "up"),
    ("sell", "down"),
    ("hold", "accent"),
    ("wait", "neutral"),
    ("blocked", "warn"),
];

/// 가격 표시 함수 선택. 원본 호출부는 `fmtP`를 넘기고, 없으면 `toLocaleString` 대체를 쓴다.
#[derive(Clone, Copy, Debug)]
pub enum PriceFormat<'a> {
    /// `fmtP` — 원화/달러 표기(이미 검증된 `intl_number` 기반).
    FmtP { symbol: &'a str },
    /// `formatPrice`가 함수가 아닐 때의 `Number(v).toLocaleString("ko-KR", {maximumFractionDigits:4})`.
    Fallback,
}

/// `verdict.js`가 내보내는 판단 객체.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub code: String,
    pub label: String,
    pub tone: String,
    pub reason: String,
    pub detail: String,
    /// `avoid`(매도)에서만 생성되는 매도 조건 문구. 그 밖에는 빈 문자열.
    pub evidence_text: String,
}

impl Verdict {
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "code": self.code,
            "label": self.label,
            "tone": self.tone,
            "reason": self.reason,
            "detail": self.detail,
            "evidenceText": self.evidence_text,
        })
    }
}

fn tone(code: &str) -> &'static str {
    TONES
        .iter()
        .find(|(key, _)| *key == code)
        .map(|(_, value)| *value)
        .unwrap_or("neutral")
}

fn label(code: &str) -> &'static str {
    LABELS
        .iter()
        .find(|(key, _)| *key == code)
        .map(|(_, value)| *value)
        .unwrap_or("판단 보류")
}

fn make(code: &str, reason: &str, detail: &str) -> Verdict {
    Verdict {
        code: code.to_owned(),
        label: label(code).to_owned(),
        tone: tone(code).to_owned(),
        reason: reason.to_owned(),
        detail: detail.to_owned(),
        evidence_text: String::new(),
    }
}

fn string_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|value| value != 0.0 && !value.is_nan()),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
    }
}

fn is_nullish(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Null))
}

/// JS `Number.isFinite(value)`.
fn finite(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

/// JS 문자열 결합에서의 값 표기. `undefined`(누락)는 빈 문자열이 된다.
fn js_join_text(value: Option<&Value>) -> String {
    match value {
        None => String::new(),
        Some(Value::Null) => "null".to_owned(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Number(number)) => number
            .as_f64()
            .map(fmt::js_number_text)
            .unwrap_or_default(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

fn price(format: PriceFormat<'_>, value: f64) -> String {
    match format {
        PriceFormat::FmtP { symbol } => fmt::price(symbol, Some(&Value::from(value))),
        PriceFormat::Fallback => fmt::localized(value, 4),
    }
}

/// `formatPrice`가 없을 때의 폴백 문구까지 같은 함수.
fn format_value(format: PriceFormat<'_>, value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => match number.as_f64() {
            Some(number) if number.is_finite() => price(format, number),
            _ => "NaN".to_owned(),
        },
        Some(Value::Null) | None => price(format, 0.0),
        Some(other) => other.to_string(),
    }
}

/// `sellNumbers(entry, formatPrice)` — 매도 조건 요약 문구.
fn sell_numbers(entry: &Value, format: PriceFormat<'_>) -> String {
    let selected: Vec<&str> = entry
        .get("selected")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let basis = entry.get("basis");
    let mut evidence: Vec<&Value> = Vec::new();
    if let Some(list) = entry.get("exitEvidence").and_then(Value::as_array) {
        for item in list {
            let strategy = string_field(item, "strategy");
            if !strategy.is_some_and(|strategy| selected.contains(&strategy)) {
                continue;
            }
            if string_field(item, "status") != Some("met") {
                continue;
            }
            let item_basis = item.get("basis");
            let basis_matches = is_nullish(item_basis) || is_nullish(basis) || item_basis == basis;
            if !basis_matches {
                continue;
            }
            if finite(item.get("observed")).is_none() || finite(item.get("reference")).is_none() {
                continue;
            }
            evidence.push(item);
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut unique = Vec::new();
    for item in evidence {
        let key = [
            js_join_text(item.get("id")),
            js_join_text(item.get("observed")),
            js_join_text(item.get("reference")),
            js_join_text(item.get("previousObserved")),
            js_join_text(item.get("previousReference")),
        ]
        .join("|");
        if seen.insert(key) {
            unique.push(item);
        }
    }
    let format_evidence = |evidence: &Value, value: Option<&Value>| -> String {
        if string_field(evidence, "id") == Some("rsi-cross-down-70") {
            let text = value
                .and_then(Value::as_f64)
                .map(|value| fmt::to_fixed(value, 2))
                .unwrap_or_else(|| "NaN".to_owned());
            return text
                .strip_suffix(".00")
                .map(str::to_owned)
                .unwrap_or(text);
        }
        format_value(format, value)
    };
    let parts: Vec<String> = unique
        .iter()
        .map(|evidence| {
            let id = string_field(evidence, "id").unwrap_or("");
            let observed = format_evidence(evidence, evidence.get("observed"));
            let reference = format_evidence(evidence, evidence.get("reference"));
            match id {
                "prior-10-low" => format!("종가 {observed} < 직전 10봉 저점 {reference}"),
                "sma-cross-down" => {
                    format!("20봉 평균 {observed}이 60봉 평균 {reference} 아래로 교차")
                }
                "rsi-cross-down-70" => format!(
                    "RSI가 {}에서 {observed}로 내려와 70 하향 이탈",
                    format_evidence(evidence, evidence.get("previousObserved"))
                ),
                _ => format!(
                    "{} · {observed} {} {reference}",
                    string_field(evidence, "label").unwrap_or(""),
                    string_field(evidence, "operator").unwrap_or("<"),
                ),
            }
        })
        .collect();
    if parts.is_empty() {
        return String::new();
    }
    let mut triggered: Vec<&str> = Vec::new();
    for item in &unique {
        let strategy = string_field(item, "strategy").unwrap_or("");
        if !triggered.contains(&strategy) {
            triggered.push(strategy);
        }
    }
    let provisional = truthy(entry.get("provisional"));
    format!(
        "{} 매도 조건: {}{}",
        triggered.join("/"),
        parts.join(" · "),
        if provisional {
            " · 진행봉 잠정"
        } else {
            " · 확정봉 기준"
        }
    )
}

/// `sellExplanation(entry)` — 매도 이유 상세.
fn sell_explanation(entry: &Value) -> String {
    let selected: Vec<&str> = entry
        .get("selected")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let basis = entry.get("basis");
    let mut ids: Vec<&str> = Vec::new();
    if let Some(list) = entry.get("exitEvidence").and_then(Value::as_array) {
        for item in list {
            let strategy = string_field(item, "strategy");
            if !strategy.is_some_and(|strategy| selected.contains(&strategy)) {
                continue;
            }
            if string_field(item, "status") != Some("met") {
                continue;
            }
            let item_basis = item.get("basis");
            if !(is_nullish(item_basis) || is_nullish(basis) || item_basis == basis) {
                continue;
            }
            if let Some(id) = string_field(item, "id") {
                ids.push(id);
            }
        }
    }
    let mut parts: Vec<&str> = Vec::new();
    if ids.contains(&"prior-10-low") {
        parts.push("최근 10개 봉의 최저가보다 가격이 낮아졌어요. 최근 저점을 지키며 반등할 것이라는 기대가 깨져, 이 전략은 추가 하락 위험을 줄이는 쪽으로 매도 신호를 내요.");
    }
    if ids.contains(&"sma-cross-down") {
        parts.push("최근 20개 봉의 평균 가격이 60개 봉의 평균 아래로 내려왔어요. 단기 흐름이 장기 흐름보다 약해지는 전환이라, 이 전략은 상승 흐름을 따라 보유할 근거가 약해졌다고 봐요.");
    }
    if ids.contains(&"rsi-cross-down-70") {
        parts.push("RSI가 과열 기준인 70 이상에서 그 아래로 내려왔어요. 강했던 상승 속도가 둔화된 것으로 보고, 이 전략은 반등 수익을 지키는 쪽으로 매도 신호를 내요.");
    }
    if parts.is_empty() {
        if string_field(entry, "family") == Some("low") {
            return format!(
                "{} 이 전략에서 해당 저점 구조를 매수 근거로 더 이상 사용하지 않는다는 뜻이에요. 실제 보유 여부를 확인한 주문 지시는 아니에요.",
                string_field(entry, "reason").unwrap_or("")
            );
        }
        return format!(
            "{} 세부 조건을 검증할 자료가 없어 매도 이유를 더 구체적으로 단정할 수 없어요.",
            string_field(entry, "reason").unwrap_or("선택한 전략에서 원천 이탈 신호가 나왔어요.")
        );
    }
    parts.push(if truthy(entry.get("provisional")) {
        "다만 진행 중인 봉이라 마감 전에 회복하면 이 신호가 사라질 수 있어요."
    } else {
        "확정봉에서 확인된 조건이지만, 이후 가격의 하락을 보장하지는 않아요."
    });
    parts.join(" ")
}

fn base_verdict(entry: &Value, format: PriceFormat<'_>) -> Verdict {
    let code = string_field(entry, "code").unwrap_or("");
    match code {
        "blocked" => make(
            "blocked",
            string_field(entry, "reason").unwrap_or("판단 자료를 확인하지 못했어요."),
            "자료 확인 필요",
        ),
        "historical" => make(
            "blocked",
            "과거 봉의 조건 비교예요. 현재 판단이 아니에요.",
            "과거 봉",
        ),
        "avoid" => {
            if string_field(entry, "family") == Some("low") {
                return make(
                    "wait",
                    string_field(entry, "reason")
                        .unwrap_or("저점 매수 구조가 무효화됐어요. 새 저점이 확인될 때까지 기다리세요."),
                    "매수 조건 없음",
                );
            }
            let mut verdict = make("sell", &sell_explanation(entry), "이탈 신호");
            verdict.evidence_text = sell_numbers(entry, format);
            verdict
        }
        "candidate" => {
            if truthy(entry.get("continuation")) {
                make(
                    "hold",
                    "앞선 신호의 유지 조건이 계속 충족되고 있어요. 신규 진입은 추격 여부를 확인하세요.",
                    "신호 유지",
                )
            } else {
                make(
                    "buy",
                    string_field(entry, "reason").unwrap_or("선택한 전략의 진입 조건을 충족했어요."),
                    "신규 신호",
                )
            }
        }
        "chase" => make("wait", "추격 주의선을 넘었어요. 새 조건을 기다리세요.", "추격 주의"),
        "wait" => {
            if string_field(entry, "family") == Some("legacy") {
                let mut verdict = make(
                    "wait",
                    string_field(entry, "reason").unwrap_or(
                        "아직 돌파 전이라 신호가 없어요. 돌파가 확인되면 매수, 추세가 깨지면 매도로 바뀝니다.",
                    ),
                    "돌파 대기",
                );
                verdict.label = "돌파 대기".to_owned();
                verdict
            } else {
                make(
                    "wait",
                    string_field(entry, "reason").unwrap_or("선택한 전략의 진입 신호가 아직 없어요."),
                    "조건 대기",
                )
            }
        }
        _ => make("blocked", "이 상태는 종합판단으로 표시하지 않아요.", "확인 필요"),
    }
}

/// `usableMarket(market)`.
fn usable_market(market: Option<&Value>) -> bool {
    let Some(market) = market else {
        return false;
    };
    truthy(market.get("available"))
        && market.get("applicable") != Some(&Value::Bool(false))
        && !truthy(market.get("stale"))
}

fn with_market(base: Verdict, market: Option<&Value>) -> Verdict {
    if !usable_market(market) || base.code == "blocked" {
        return base;
    }
    let market = market.expect("usable market");
    let level = string_field(market, "level").unwrap_or("");
    if level == "high" {
        if base.code == "buy" || base.code == "hold" {
            return make(
                "wait",
                "시장 변동성이 매우 큰 구간이라 신규 진입 판단을 보류했어요.",
                "시장 위험",
            );
        }
        return base;
    }
    if level == "elevated" && (base.code == "buy" || base.code == "hold") {
        return Verdict {
            code: base.code,
            label: base.label,
            tone: base.tone,
            reason: format!("{} 시장 변동성이 평소보다 높아요.", base.reason),
            detail: base.detail,
            evidence_text: String::new(),
        };
    }
    base
}

/// `verdictFor({entry, historical, lastError, market, formatPrice})`.
pub fn verdict_for(
    entry: Option<&Value>,
    historical: bool,
    last_error: Option<&Value>,
    market: Option<&Value>,
    format: PriceFormat<'_>,
) -> Verdict {
    if historical {
        return make("blocked", "과거 봉을 보고 있어요. 현재 판단이 아니에요.", "과거 봉");
    }
    let Some(entry) = entry else {
        return make("blocked", "선택한 주기의 자료가 필요해요.", "자료 없음");
    };
    if truthy(last_error) {
        return make("blocked", "최근 조회에 문제가 있어 판단을 보류해요.", "조회 오류");
    }
    with_market(base_verdict(entry, format), market)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry() -> Value {
        json!({
            "code": "wait",
            "reason": "선택한 전략의 진입 신호가 아직 충족되지 않았어요.",
            "family": "legacy",
            "selected": ["F"],
            "basis": "2026-09-04",
            "provisional": false,
            "exitEvidence": [],
        })
    }

    #[test]
    fn wait_legacy_label_is_overridden_to_breakout_waiting() {
        let verdict = verdict_for(Some(&entry()), false, None, None, PriceFormat::FmtP { symbol: "005930.KS" });
        assert_eq!(verdict.code, "wait");
        assert_eq!(verdict.label, "돌파 대기");
        assert_eq!(verdict.tone, "neutral");
        assert_eq!(verdict.detail, "돌파 대기");
    }

    #[test]
    fn blocked_paths_do_not_promote() {
        let none = verdict_for(None, false, None, None, PriceFormat::Fallback);
        assert_eq!(none.label, "판단 보류");
        let historical = verdict_for(Some(&entry()), true, None, None, PriceFormat::Fallback);
        assert_eq!(historical.detail, "과거 봉");
        let error = verdict_for(Some(&entry()), false, Some(&json!("x")), None, PriceFormat::Fallback);
        assert_eq!(error.detail, "조회 오류");
    }

    #[test]
    fn market_risk_only_lowers_buy_or_hold() {
        let buy = json!({"code": "candidate", "reason": "r", "family": "legacy", "continuation": false});
        let high = verdict_for(Some(&buy), false, None, Some(&json!({"available": true, "level": "high"})), PriceFormat::Fallback);
        assert_eq!(high.code, "wait");
        let elevated = verdict_for(Some(&buy), false, None, Some(&json!({"available": true, "level": "elevated"})), PriceFormat::Fallback);
        assert_eq!(elevated.code, "buy");
        assert!(elevated.reason.ends_with(" 시장 변동성이 평소보다 높아요."));
    }
}

/// 원본 문구표 고정용 케이스 목록(입력만).
///
/// 생성기는 이 입력으로 Rust 기대값을 만들고, 오라클 기록기는 같은 입력을 원본
/// 페이지 `Verdict.verdictFor`에 넣어 두 번 기록한다. 기대값을 실제에 맞추지 않기
/// 위해 여기에는 **입력만** 있고 기대 문구는 넣지 않는다.
pub fn oracle_inputs() -> Vec<Value> {
    let legacy = serde_json::json!({
        "code": "wait",
        "reason": "선택한 전략의 진입 신호가 아직 충족되지 않았어요.",
        "family": "legacy",
        "selected": ["F"],
        "basis": "2026-09-04",
        "provisional": false,
        "exitEvidence": [],
    });
    let exit_evidence = serde_json::json!([
        {"id": "prior-10-low", "strategy": "F", "status": "met", "basis": "2026-09-04",
         "label": "종가 < 직전 10봉 저점", "operator": "<", "observed": 30000.0, "reference": 31000.0},
        {"id": "sma-cross-down", "strategy": "F", "status": "met", "basis": "2026-09-04",
         "label": "20봉 평균 < 60봉 평균", "operator": "<", "observed": 28000.0, "reference": 29000.0},
        {"id": "rsi-cross-down-70", "strategy": "F", "status": "met", "basis": "2026-09-04",
         "label": "RSI 70 하향", "operator": "<", "observed": 68.5, "reference": 70.0,
         "previousObserved": 72.25, "previousReference": 70.0},
    ]);
    let legacy_wait_historical = legacy.clone();
    let legacy_wait_error = legacy.clone();
    vec![
        serde_json::json!({"name": "wait_legacy", "symbol": "005930.KS",
            "input": {"entry": legacy, "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "blocked", "symbol": "005930.KS",
            "input": {"entry": {"code": "blocked", "reason": "자료 부족", "family": "legacy", "selected": ["F"]},
                      "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "historical", "symbol": "005930.KS",
            "input": {"entry": legacy_wait_historical, "historical": true, "lastError": null, "market": null}}),
        serde_json::json!({"name": "no_entry", "symbol": "005930.KS",
            "input": {"entry": null, "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "last_error", "symbol": "005930.KS",
            "input": {"entry": legacy_wait_error, "historical": false, "lastError": "timeout", "market": null}}),
        serde_json::json!({"name": "candidate_new", "symbol": "AAPL",
            "input": {"entry": {"code": "candidate", "reason": "조건 충족", "family": "legacy",
                                "continuation": false, "selected": ["F"], "basis": "2026-09-04", "provisional": false},
                      "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "candidate_continuation", "symbol": "AAPL",
            "input": {"entry": {"code": "candidate", "reason": "조건 충족", "family": "legacy",
                                "continuation": true, "selected": ["F"], "basis": "2026-09-04", "provisional": false},
                      "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "chase", "symbol": "AAPL",
            "input": {"entry": {"code": "chase", "reason": "추격", "family": "legacy", "selected": ["F"], "basis": "2026-09-04"},
                      "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "avoid_legacy_no_evidence", "symbol": "005930.KS",
            "input": {"entry": {"code": "avoid", "reason": "이탈", "family": "legacy", "selected": ["F"],
                                "basis": "2026-09-04", "provisional": false, "exitEvidence": []},
                      "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "avoid_legacy_numbers", "symbol": "005930.KS",
            "input": {"entry": {"code": "avoid", "reason": "이탈", "family": "legacy", "selected": ["F"],
                                "basis": "2026-09-04", "provisional": false, "exitEvidence": exit_evidence.clone()},
                      "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "avoid_legacy_numbers_provisional", "symbol": "AAPL",
            "input": {"entry": {"code": "avoid", "reason": "이탈", "family": "legacy", "selected": ["F"],
                                "basis": "2026-09-04", "provisional": true, "exitEvidence": exit_evidence.clone()},
                      "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "avoid_low", "symbol": "005930.KS",
            "input": {"entry": {"code": "avoid", "reason": "구조 무효", "family": "low", "selected": ["R"],
                                "basis": "2026-09-04", "provisional": false, "exitEvidence": []},
                      "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "wait_low", "symbol": "005930.KS",
            "input": {"entry": {"code": "wait", "reason": "대기", "family": "low", "selected": ["R"],
                                "basis": "2026-09-04", "provisional": false, "exitEvidence": []},
                      "historical": false, "lastError": null, "market": null}}),
        serde_json::json!({"name": "market_high", "symbol": "AAPL",
            "input": {"entry": {"code": "candidate", "reason": "조건 충족", "family": "legacy",
                                "continuation": false, "selected": ["F"], "basis": "2026-09-04", "provisional": false},
                      "historical": false, "lastError": null,
                      "market": {"available": true, "level": "high", "applicable": true, "stale": false}}}),
        serde_json::json!({"name": "market_elevated", "symbol": "AAPL",
            "input": {"entry": {"code": "candidate", "reason": "조건 충족", "family": "legacy",
                                "continuation": false, "selected": ["F"], "basis": "2026-09-04", "provisional": false},
                      "historical": false, "lastError": null,
                      "market": {"available": true, "level": "elevated", "applicable": true, "stale": false}}}),
        serde_json::json!({"name": "unknown_code", "symbol": "005930.KS",
            "input": {"entry": {"code": "mystery", "reason": "?", "family": "legacy", "selected": ["F"]},
                      "historical": false, "lastError": null, "market": null}}),
    ]
}
