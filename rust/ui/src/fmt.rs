//! 원본 페이지의 **표시 문자열 조합 규칙**만 옮긴 모듈.
//!
//! 계산이 아니다. 수치 반올림·자릿수 구분은 `chart-observation-core`가 원본
//! `toLocaleString`과 대조해 둔 [`intl_number`]를 그대로 쓰고, 통화 표기
//! (`fmtP`)·근거 값 표기(`fmtEv`)·연산/결과 단어·카드 한 줄 문구만
//! `results/dashboard/chart-first.html`의 같은 이름 함수에서 옮긴다.
//!
//! 옮기지 않은 것(문서화된 한계): `fmtT`의 숫자(유닉스 초) 시각 표기는
//! 브라우저 로컬 시간대에 의존하므로 옮기지 않았다. 이 화면의 고정 자료는
//! 문자열 날짜만 쓰므로 숫자 시각은 최단 십진 표기 그대로 둔다.

use chart_observation_core::{intl_number, is_korean_symbol};
use serde_json::Value;

/// JavaScript `Number(v)` 근사. 표시 판정에만 쓴다.
pub fn to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(flag) => {
            if *flag {
                1.0
            } else {
                0.0
            }
        }
        Value::Number(number) => number.as_f64().unwrap_or(f64::NAN),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                0.0
            } else {
                trimmed.parse().unwrap_or(f64::NAN)
            }
        }
        Value::Array(_) | Value::Object(_) => f64::NAN,
    }
}

fn is_nullish(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Null))
}

/// `fmtP(symbol, v)` — 원본 `chart-first.html`의 `fmtP`.
///
/// `isKR(sym)`이면 `toLocaleString("ko-KR",{maximumFractionDigits:0})+"원"`,
/// 아니면 `"$"+toLocaleString("en-US",{maximumFractionDigits:2})`.
pub fn price(symbol: &str, value: Option<&Value>) -> String {
    if is_nullish(value) {
        return "-".to_owned();
    }
    let value = value.expect("nullish를 걸렀다");
    let number = to_number(value);
    if number.is_nan() {
        return "-".to_owned();
    }
    if is_korean_symbol(symbol) {
        format!("{}원", intl_number(number, 0))
    } else {
        format!("${}", intl_number(number, 2))
    }
}

/// `fmtT(t)` — 문자열은 그대로, null은 `-`.
///
/// 숫자 시각은 옮기지 않았다(모듈 설명 참고). 숫자는 최단 십진 표기로 둔다.
pub fn time(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "-".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.as_f64().map_or("-".to_owned(), |value| {
            if value.fract() == 0.0 && value.abs() < 1e21 {
                format!("{value:.0}")
            } else {
                format!("{value}")
            }
        }),
        Some(other) => other.to_string(),
    }
}

/// `fmtEv(v, unit)` — 근거 값 표시. 원본 단위 표기 그대로.
pub fn evidence_value(symbol: &str, value: Option<&Value>, unit: &str) -> String {
    let Some(value) = value else {
        return "-".to_owned();
    };
    if value.is_null() {
        return "-".to_owned();
    }
    if let Value::String(text) = value {
        return text.clone();
    }
    let number = to_number(value);
    if number.is_nan() {
        return "-".to_owned();
    }
    match unit {
        "atr" => format!("{} ATR", intl_number(number, 2)),
        "rsi" => intl_number(number, 1),
        "ratio" => format!("{}배", intl_number(number, 2)),
        _ => price(symbol, Some(value)),
    }
}

/// `opWord(op)` — 원본 연산 단어.
pub fn operator_word(operator: Option<&str>) -> &'static str {
    match operator {
        Some("<") => "미만(<)",
        Some(">") => "초과(>)",
        Some("<=") => "이하(≤)",
        Some(">=") => "이상(≥)",
        Some("within") => "범위",
        _ => "—",
    }
}

/// `resultWord(r)` — 원본 결과 단어.
pub fn result_word(result: &str) -> &'static str {
    match result {
        "pass" => "충족",
        "fail" => "미충족",
        _ => "확인 불가",
    }
}

/// `cardOne(ev)` — 근거 카드의 한 줄 문구.
pub fn card_one(symbol: &str, label: &str, observed: Option<&Value>, reference: Option<&Value>, unit: &str, operator: Option<&str>, missing_reason: Option<&str>) -> String {
    if let Some(reason) = missing_reason {
        return format!("{label} — {reason}.");
    }
    let observed = evidence_value(symbol, observed, unit);
    let Some(operator) = operator else {
        return format!("{label}: {observed}.");
    };
    let reference = if is_nullish(reference) {
        "—".to_owned()
    } else {
        evidence_value(symbol, reference, unit)
    };
    format!(
        "{label} — 관측 {observed} · 기준 {reference} · {}",
        operator_word(Some(operator))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn price_matches_chart_fmtp_branches() {
        assert_eq!(price("AAPL", Some(&json!(326.18))), "$326.18");
        assert_eq!(price("AAPL", Some(&json!(1234.565))), "$1,234.57");
        assert_eq!(price("005930.KS", Some(&json!(72000.5))), "72,001원");
        assert_eq!(price("^KS11", Some(&json!(257750))), "257,750원");
        assert_eq!(price("AAPL", Some(&Value::Null)), "-");
        assert_eq!(price("AAPL", None), "-");
    }

    #[test]
    fn evidence_value_uses_units() {
        assert_eq!(evidence_value("AAPL", Some(&json!(7.365)), "atr"), "7.37 ATR");
        assert_eq!(evidence_value("AAPL", Some(&json!(63.48)), "rsi"), "63.5");
        assert_eq!(evidence_value("AAPL", Some(&json!(0.944)), "ratio"), "0.94배");
        assert_eq!(evidence_value("AAPL", Some(&json!(326.18)), "price"), "$326.18");
        assert_eq!(evidence_value("AAPL", Some(&json!("abc")), "price"), "abc");
        assert_eq!(evidence_value("AAPL", Some(&Value::Null), "price"), "-");
    }

    #[test]
    fn word_mappings_match_page() {
        assert_eq!(operator_word(Some("<")), "미만(<)");
        assert_eq!(operator_word(Some(">=")), "이상(≥)");
        assert_eq!(operator_word(Some("within")), "범위");
        assert_eq!(operator_word(None), "—");
        assert_eq!(result_word("pass"), "충족");
        assert_eq!(result_word("fail"), "미충족");
        assert_eq!(result_word("unknown"), "확인 불가");
    }

    #[test]
    fn card_one_matches_page_branches() {
        let text = card_one(
            "AAPL",
            "종가",
            Some(&json!(326.18)),
            Some(&json!(328.4)),
            "price",
            Some(">"),
            None,
        );
        assert_eq!(text, "종가 — 관측 $326.18 · 기준 $328.4 · 초과(>)");
        let text = card_one("AAPL", "ATR", Some(&json!(7.365)), Some(&json!(5.0)), "atr", Some("<="), None);
        assert_eq!(text, "ATR — 관측 7.37 ATR · 기준 5 ATR · 이하(≤)");
        assert_eq!(
            card_one("AAPL", "종가", Some(&Value::Null), None, "price", None, None),
            "종가: -."
        );
        assert_eq!(
            card_one("AAPL", "종가", Some(&Value::Null), None, "price", None, Some("거래량 자료 없음")),
            "종가 — 거래량 자료 없음."
        );
    }
}

/// `Number(v).toLocaleString(locale, {maximumFractionDigits})` — 검증된 `intl_number` 별칭.
pub fn localized(value: f64, maximum_fraction_digits: usize) -> String {
    intl_number(value, maximum_fraction_digits)
}

/// `Number.prototype.toFixed(digits)`의 표시용 근사.
///
/// 소수 자릿수에서 0을 반올림할 때 0에서 멀어지는 쪽(양수는 올림, 음수는 내림)을 쓴다.
/// JS는 이진값의 정확한 십진 전개에 반올림하지만 여기서는 `value * 10^digits`를
/// 반올림한다. 고정 자료의 share(×100 후 1자리)에서는 원본 페이지 기록과 일치함을
/// 헤드리스 오라클로 확인한다(VERIFICATION.md).
pub fn to_fixed(value: f64, digits: usize) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".to_owned()
        } else {
            "Infinity".to_owned()
        };
    }
    if value.abs() >= 1e21 {
        return crate::fmt::js_number_text(value);
    }
    let negative = value.is_sign_negative();
    let magnitude = value.abs();
    let factor = 10_f64.powi(digits as i32);
    let scaled = (magnitude * factor).round();
    let mut text = format!("{scaled:.0}");
    if digits > 0 {
        if text.len() <= digits {
            text = format!("{}{}", "0".repeat(digits + 1 - text.len()), text);
        }
        let split = text.len() - digits;
        text = format!("{}.{}", &text[..split], &text[split..]);
    }
    if negative && scaled != 0.0 {
        format!("-{text}")
    } else {
        text
    }
}

/// JavaScript 최단 십진 표기(진단용). `number_text`는 observation crate 것을 쓴다.
pub fn js_number_text(value: f64) -> String {
    chart_observation_core::number_text(value)
}

/// `fmtClock(iso)` — `new Date(iso).toLocaleString("ko-KR", {hour12:false})`.
///
/// 고정 자료의 시각 문자열(오프셋 +09:00)의 **벽시계 표기**를 그대로 쓴다. 브라우저
/// 지역 시간대로의 변환은 옮기지 않았다(이 환경은 Asia/Seoul로 고정, 미검증에 기록).
pub fn clock(iso: &str) -> String {
    if iso.is_empty() {
        return "-".to_owned();
    }
    let bytes = iso.as_bytes();
    if bytes.len() < 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || (bytes[10] != b'T' && bytes[10] != b' ')
    {
        return iso.to_owned();
    }
    let parse = |start: usize, end: usize| iso.get(start..end).and_then(|text| text.parse::<u32>().ok());
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        parse(0, 4),
        parse(5, 7),
        parse(8, 10),
        parse(11, 13),
        parse(14, 16),
        parse(17, 19),
    ) else {
        return iso.to_owned();
    };
    format!("{year}. {month}. {day}. {hour}시 {minute}분 {second}초")
}
