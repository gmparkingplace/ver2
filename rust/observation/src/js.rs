//! JavaScript 값 의미론.
//!
//! 원본 `obs-model.js`는 `== null`, `Math.round`, `Number()`, `String()`,
//! 문자열/숫자 혼합 비교, `JSON.stringify` 표기에 의존한다. 이 모듈은 그 부분만
//! 정확히 옮긴다. 화면 표시용 Intl 표기는 `format` 모듈이 맡는다.

use serde_json::Value;
use std::cmp::Ordering;

/// 객체 프로퍼티 읽기. `Value`가 객체가 아니면 JavaScript처럼 `undefined`다.
pub(crate) fn field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    value
        .and_then(Value::as_object)
        .and_then(|map| map.get(key))
}

/// `v == null` (null 또는 undefined).
pub(crate) fn is_nullish(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Null))
}

/// JavaScript truthiness.
pub(crate) fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// `Number(v)`.
pub(crate) fn to_number(value: Option<&Value>) -> f64 {
    match value {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(flag)) => {
            if *flag {
                1.0
            } else {
                0.0
            }
        }
        Some(Value::Number(number)) => number.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(text)) => parse_number_text(text),
        Some(Value::Array(_) | Value::Object(_)) => parse_number_text(&to_string(value)),
    }
}

/// `String(v)`.
pub(crate) fn to_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        Some(Value::Bool(flag)) => {
            if *flag {
                "true".to_owned()
            } else {
                "false".to_owned()
            }
        }
        Some(Value::Number(number)) => number
            .as_f64()
            .map_or_else(|| "NaN".to_owned(), number_text),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                if matches!(item, Value::Null) {
                    String::new()
                } else {
                    to_string(Some(item))
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
    }
}

pub use chart_js_json::{number_text, stringify as json_text};

fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000D}'
            | ' '
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// `Number(text)`. ECMAScript StringNumericLiteral의 부분집합이 아니라
/// 실제 `Number()`가 받아들이는 10진·0x·0b·0o·Infinity 표기를 다룬다.
fn parse_number_text(text: &str) -> f64 {
    let text = text.trim_matches(is_js_whitespace);
    if text.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16u32),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            if rest.is_empty() {
                return f64::NAN;
            }
            let mut value = 0.0;
            for c in rest.chars() {
                let Some(digit) = c.to_digit(radix) else {
                    return f64::NAN;
                };
                value = value * f64::from(radix) + f64::from(digit);
            }
            return value;
        }
    }
    match text {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }

    let bytes = text.as_bytes();
    let mut i = 0;
    let negative = bytes.first() == Some(&b'-');
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let int_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let int_end = i;
    let mut frac_start = i;
    let mut frac_end = i;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        frac_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        frac_end = i;
    }
    if int_end == int_start && frac_end == frac_start {
        return f64::NAN;
    }
    let exponent_start = i;
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        let digits_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == digits_start {
            return f64::NAN;
        }
    }
    if i != bytes.len() {
        return f64::NAN;
    }

    let mut normalized = String::new();
    if negative {
        normalized.push('-');
    }
    if int_end == int_start {
        normalized.push('0');
    } else {
        normalized.push_str(&text[int_start..int_end]);
    }
    normalized.push('.');
    if frac_end == frac_start {
        normalized.push('0');
    } else {
        normalized.push_str(&text[frac_start..frac_end]);
    }
    normalized.push_str(&text[exponent_start..]);
    normalized.parse::<f64>().unwrap_or(f64::NAN)
}

fn primitive_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(_) | Value::Object(_) => Some(to_string(Some(value))),
        _ => None,
    }
}

/// JavaScript 추상 관계 비교. NaN이 끼면 `None`이다.
fn relational(left: &Value, right: &Value) -> Option<Ordering> {
    if let (Some(a), Some(b)) = (primitive_string(left), primitive_string(right)) {
        // JavaScript는 문자열끼리 UTF-16 코드 단위로 비교한다.
        return Some(a.encode_utf16().cmp(b.encode_utf16()));
    }
    let a = to_number(Some(left));
    let b = to_number(Some(right));
    if a.is_nan() || b.is_nan() {
        None
    } else {
        a.partial_cmp(&b)
    }
}

/// `a < b`
pub(crate) fn lt(left: &Value, right: &Value) -> bool {
    matches!(relational(left, right), Some(Ordering::Less))
}

/// `a > b`
pub(crate) fn gt(left: &Value, right: &Value) -> bool {
    matches!(relational(right, left), Some(Ordering::Less))
}

/// `a <= b`
pub(crate) fn lte(left: &Value, right: &Value) -> bool {
    matches!(
        relational(left, right),
        Some(Ordering::Less | Ordering::Equal)
    )
}

/// `a >= b`
pub(crate) fn gte(left: &Value, right: &Value) -> bool {
    matches!(
        relational(left, right),
        Some(Ordering::Greater | Ordering::Equal)
    )
}

/// 계산한 f64를 JSON 숫자로. JSON이 담지 못하는 값은 `null`이 된다.
pub(crate) fn number_value(number: f64) -> Value {
    serde_json::Number::from_f64(number).map_or(Value::Null, Value::Number)
}

/// `Math.round`. 정확히 .5는 +∞ 방향으로 올리고, -0.5는 -0을 돌려준다.
pub fn math_round(number: f64) -> f64 {
    if !number.is_finite() || number == 0.0 {
        return number;
    }
    let floor = number.floor();
    let rounded = if number - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    };
    if rounded == 0.0 && number < 0.0 {
        -0.0
    } else {
        rounded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn number_text_matches_javascript() {
        assert_eq!(number_text(90.0), "90");
        assert_eq!(number_text(0.4), "0.4");
        assert_eq!(number_text(-0.0), "0");
        assert_eq!(number_text(1.005), "1.005");
        assert_eq!(number_text(1e21), "1e+21");
        assert_eq!(number_text(1e-7), "1e-7");
        assert_eq!(number_text(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(number_text(f64::NAN), "NaN");
        assert_eq!(number_text(f64::INFINITY), "Infinity");
    }

    #[test]
    fn number_parsing_follows_number_constructor() {
        assert_eq!(parse_number_text(" 42 "), 42.0);
        assert_eq!(parse_number_text(""), 0.0);
        assert_eq!(parse_number_text("0x10"), 16.0);
        assert_eq!(parse_number_text("0b101"), 5.0);
        assert_eq!(parse_number_text("0o17"), 15.0);
        assert_eq!(parse_number_text("1."), 1.0);
        assert_eq!(parse_number_text(".5"), 0.5);
        assert_eq!(parse_number_text("1.e2"), 100.0);
        assert!(parse_number_text("inf").is_nan());
        assert!(parse_number_text("0x").is_nan());
        assert!(parse_number_text("-0x10").is_nan());
        assert!(parse_number_text("1_0").is_nan());
        assert!(parse_number_text("12px").is_nan());
    }

    #[test]
    fn relational_mixes_strings_and_numbers_like_javascript() {
        assert!(lt(&json!("90"), &json!(100)));
        assert!(!lt(&json!(100), &json!(90)));
        // 문자열끼리는 UTF-16 사전순이다. "90" < "100"은 거짓이다.
        assert!(!lt(&json!("90"), &json!("100")));
        assert!(lt(&json!("100"), &json!("90")));
        assert!(!lt(&json!("abc"), &json!(1)));
    }

    #[test]
    fn math_round_handles_negative_zero_and_ties() {
        assert_eq!(math_round(2.5), 3.0);
        assert_eq!(math_round(-1.5), -1.0);
        assert!(math_round(-0.5).is_sign_negative());
        assert_eq!(math_round(-0.5), 0.0);
        assert_eq!(math_round(0.499_999_999_999_999_94), 0.0);
    }

    #[test]
    fn truthiness_and_nullish() {
        assert!(!truthy(None));
        assert!(!truthy(Some(&Value::Null)));
        assert!(!truthy(Some(&json!(0))));
        assert!(!truthy(Some(&json!(""))));
        assert!(truthy(Some(&json!("0"))));
        assert!(truthy(Some(&json!([]))));
        assert!(is_nullish(None));
        assert!(is_nullish(Some(&Value::Null)));
        assert!(!is_nullish(Some(&json!(0))));
    }

    #[test]
    fn json_text_keeps_key_order_and_escapes() {
        let value = json!({"b": 1.0, "a": "줄\n따옴표\"", "c": [1, 2]});
        assert_eq!(
            json_text(&value),
            "{\"b\":1,\"a\":\"줄\\n따옴표\\\"\",\"c\":[1,2]}"
        );
    }
}
