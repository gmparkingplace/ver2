//! `daily_basis_meta` and its private helpers.
//!
//! The original is a pure function: no network, no calendar and no clock.  It
//! never raises for any input; unusable values become `None` and the reason
//! string records why the price scale was not verified.

use std::collections::BTreeSet;

use chart_market_calendar::{iso_date, market_of, Market};
use chrono::{NaiveDate, Weekday};
use serde_json::{Map, Number, Value};

/// The original `BASIS_META_VERSION`; the output field stays an integer.
pub const BASIS_META_VERSION: i64 = 1;
/// The original `BASIS_FACTOR_TOLERANCE`.
pub const BASIS_FACTOR_TOLERANCE: f64 = 1e-9;

const YAHOO_SOURCES: [&str; 2] = ["yfinance", "yahoo"];

fn is_yahoo_source(source: &str) -> bool {
    YAHOO_SOURCES.contains(&source)
}

fn optional_string(value: Option<&str>) -> Value {
    value.map_or(Value::Null, |text| Value::String(text.to_owned()))
}

fn optional_factor(value: Option<f64>) -> Value {
    match value {
        Some(number) => Value::from(number),
        None => Value::Null,
    }
}

/// Port of `daily_basis_meta`.
///
/// `candles`, `factors`, `actions` and `session` are the JSON values of the
/// product frame.  A missing argument and an explicit `null` are equivalent,
/// exactly like the Python defaults.
#[allow(clippy::too_many_arguments)]
pub fn daily_basis_meta(
    code: &str,
    tz: &str,
    candles: Option<&Value>,
    factors: Option<&Value>,
    actions: Option<&Value>,
    session: Option<&Value>,
    source: Option<&str>,
) -> Value {
    let Some(rows) = basis_rows(candles) else {
        return basis_shell(tz, source);
    };

    let basis_time = rows
        .last()
        .and_then(|row| row.get("time"))
        .and_then(basis_day);
    let mut previous = if rows.len() >= 2 {
        rows[rows.len() - 2].get("time").and_then(basis_day)
    } else {
        None
    };
    if let (Some(previous_date), Some(basis_date)) = (previous.as_deref(), basis_time.as_deref()) {
        // Reversed or duplicate dates are not evidence of a previous session.
        if previous_date >= basis_date {
            previous = None;
        }
    }

    let actions_since = basis_actions(actions, basis_time.as_deref());
    let actions_present = !actions_since.is_empty();
    let factor = match basis_factor(factors) {
        Factor::Overflow => return basis_shell(tz, source),
        Factor::Known(number) => Some(number),
        Factor::Unknown => None,
    };

    let session_value = basis_session(tz, session);
    let session_state = session_value
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let yahoo = source.is_some_and(is_yahoo_source);

    let reason = if basis_time.is_none() || previous.is_none() {
        Some("insufficient-history")
    } else if source == Some("toss") {
        Some("toss-basis-not-supported")
    } else if !yahoo {
        Some("adjustment-unverified")
    } else if session_state == "unknown" {
        Some("calendar-unavailable")
    } else if factor.is_none_or(|number| (number - 1.0).abs() > BASIS_FACTOR_TOLERANCE)
        || actions_present
    {
        Some("adjustment-unverified")
    } else {
        None
    };
    let verified = reason.is_none();

    let mut adjustment = Map::new();
    adjustment.insert(
        "method".to_owned(),
        Value::String(if yahoo { "adj_close" } else { "unknown" }.to_owned()),
    );
    adjustment.insert("basisFactor".to_owned(), optional_factor(factor));
    adjustment.insert("actionsSince".to_owned(), Value::Array(actions_since));

    let mut result = Map::new();
    result.insert("version".to_owned(), Value::from(BASIS_META_VERSION));
    result.insert(
        "basisTime".to_owned(),
        optional_string(basis_time.as_deref()),
    );
    result.insert(
        "previousSessionDate".to_owned(),
        optional_string(previous.as_deref()),
    );
    result.insert("currency".to_owned(), basis_currency(code, tz));
    result.insert("session".to_owned(), session_value);
    result.insert("adjustment".to_owned(), Value::Object(adjustment));
    result.insert("priceScaleVerified".to_owned(), Value::Bool(verified));
    result.insert("reason".to_owned(), optional_string(reason));
    Value::Object(result)
}

/// `list(candles) if candles is not None else []` for the JSON shapes.
///
/// A JSON string or object iterates its characters/keys in Python; a bool or
/// number raises `TypeError` and the original returns the conservative shell.
fn basis_rows(candles: Option<&Value>) -> Option<Vec<Value>> {
    match candles {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::Array(items)) => Some(items.clone()),
        Some(Value::String(text)) => Some(
            text.chars()
                .map(|character| Value::String(character.to_string()))
                .collect(),
        ),
        Some(Value::Object(map)) => {
            Some(map.keys().map(|key| Value::String(key.clone())).collect())
        }
        Some(Value::Bool(_) | Value::Number(_)) => None,
    }
}

/// `_basis_day`: the first ten characters as an ISO calendar date.
fn basis_day(value: &Value) -> Option<String> {
    let text = python_str(value);
    let prefix: String = text.chars().take(10).collect();
    parse_basis_date(&prefix).map(iso_date)
}

/// `date.fromisoformat` for the plain, basic and ISO-week forms CPython 3.14
/// accepts (the product emits plain `YYYY-MM-DD` day labels).
fn parse_basis_date(text: &str) -> Option<NaiveDate> {
    if !text.is_ascii() {
        return None;
    }
    let bytes = text.as_bytes();
    match bytes.len() {
        10 if bytes[4] == b'-' && bytes[7] == b'-' => {
            plain_date(&text[0..4], &text[5..7], &text[8..10])
        }
        8 if bytes.iter().all(u8::is_ascii_digit) => {
            plain_date(&text[0..4], &text[4..6], &text[6..8])
        }
        10 if bytes[4] == b'-' && bytes[5] == b'W' && bytes[8] == b'-' => {
            week_date(&text[0..4], &text[6..8], Some(&text[9..10]))
        }
        8 if bytes[4] == b'-' && bytes[5] == b'W' => week_date(&text[0..4], &text[6..8], None),
        8 if bytes[4] == b'W' => week_date(&text[0..4], &text[5..7], Some(&text[7..8])),
        7 if bytes[4] == b'W' => week_date(&text[0..4], &text[5..7], None),
        _ => None,
    }
}

fn digits(text: &str, expected: usize) -> Option<u32> {
    if text.len() != expected || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn plain_date(year: &str, month: &str, day: &str) -> Option<NaiveDate> {
    let year = digits(year, 4)?;
    if year == 0 {
        return None;
    }
    let month = digits(month, 2)?;
    let day = digits(day, 2)?;
    NaiveDate::from_ymd_opt(year as i32, month, day)
}

fn weekday_of(value: u32) -> Option<Weekday> {
    match value {
        1 => Some(Weekday::Mon),
        2 => Some(Weekday::Tue),
        3 => Some(Weekday::Wed),
        4 => Some(Weekday::Thu),
        5 => Some(Weekday::Fri),
        6 => Some(Weekday::Sat),
        7 => Some(Weekday::Sun),
        _ => None,
    }
}

fn week_date(year: &str, week: &str, day: Option<&str>) -> Option<NaiveDate> {
    let year = digits(year, 4)?;
    if year == 0 {
        return None;
    }
    let week = digits(week, 2)?;
    let weekday = match day {
        None => Weekday::Mon,
        Some(text) => weekday_of(digits(text, 1)?)?,
    };
    NaiveDate::from_isoywd_opt(year as i32, week, weekday)
}

/// Python `str(value)` for the scalar shapes used here.
fn python_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The last bar's `adj_factor`: missing, non-finite or non-positive is unknown.
enum Factor {
    Unknown,
    Known(f64),
    /// A Python `int` too large for `float()`, which the original does not
    /// catch inside `_basis_factor`; it reaches the outer shell.
    Overflow,
}

fn basis_factor(factors: Option<&Value>) -> Factor {
    match factors {
        None | Some(Value::Null) | Some(Value::Bool(_)) => Factor::Unknown,
        Some(Value::Number(number)) => factor_from_number(number),
        Some(Value::Array(items)) => items.last().map_or(Factor::Unknown, factor_from_element),
        Some(Value::String(text)) => text
            .chars()
            .last()
            .map_or(Factor::Unknown, |last| factor_from_text(&last.to_string())),
        Some(Value::Object(map)) => map
            .keys()
            .next_back()
            .map_or(Factor::Unknown, |key| factor_from_text(key)),
    }
}

/// `float(value)` for one element of a factor series.
fn factor_from_element(item: &Value) -> Factor {
    match item {
        Value::Null | Value::Array(_) | Value::Object(_) => Factor::Unknown,
        Value::Bool(true) => Factor::Known(1.0),
        Value::Bool(false) => Factor::Known(0.0),
        Value::Number(number) => factor_from_number(number),
        Value::String(text) => factor_from_text(text),
    }
}

fn factor_from_number(number: &Number) -> Factor {
    let text = number.as_str();
    let integer = is_integer_literal(text);
    match text.parse::<f64>() {
        Ok(value) if value.is_finite() && value > 0.0 => Factor::Known(value),
        // CPython raises OverflowError for an integer outside the f64 range;
        // a float literal of the same magnitude is already infinite and is
        // merely rejected as non-finite.
        Ok(value) if integer && !value.is_finite() => Factor::Overflow,
        _ => Factor::Unknown,
    }
}

fn is_integer_literal(text: &str) -> bool {
    let body = text.strip_prefix('-').unwrap_or(text);
    !body.is_empty() && body.bytes().all(|byte| byte.is_ascii_digit())
}

fn factor_from_text(text: &str) -> Factor {
    match parse_python_float(text) {
        Some(value) if value.is_finite() && value > 0.0 => Factor::Known(value),
        _ => Factor::Unknown,
    }
}

/// CPython `float(str)` for the ASCII subset used by JSON number strings.
fn parse_python_float(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    let (negative, body) = match trimmed.as_bytes().first() {
        Some(b'+') => (false, &trimmed[1..]),
        Some(b'-') => (true, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if body.is_empty() {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    if lower == "inf" || lower == "infinity" {
        return Some(if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    if lower == "nan" {
        return Some(f64::NAN);
    }
    if !valid_decimal(body) {
        return None;
    }
    let mut cleaned: String = body.chars().filter(|character| *character != '_').collect();
    if cleaned.starts_with('.') {
        cleaned.insert(0, '0');
    }
    if cleaned.ends_with('.') {
        cleaned.push('0');
    }
    let signed = if negative {
        format!("-{cleaned}")
    } else {
        cleaned
    };
    signed.parse().ok()
}

fn valid_decimal(body: &str) -> bool {
    let characters: Vec<char> = body.chars().collect();
    let mut index = 0;
    let mut integer_digits = 0;
    while index < characters.len()
        && (characters[index].is_ascii_digit() || characters[index] == '_')
    {
        if characters[index] == '_' {
            if !underscore_between_digits(&characters, index) {
                return false;
            }
        } else {
            integer_digits += 1;
        }
        index += 1;
    }
    let mut fraction_digits = 0;
    if index < characters.len() && characters[index] == '.' {
        index += 1;
        while index < characters.len()
            && (characters[index].is_ascii_digit() || characters[index] == '_')
        {
            if characters[index] == '_' {
                if !underscore_between_digits(&characters, index) {
                    return false;
                }
            } else {
                fraction_digits += 1;
            }
            index += 1;
        }
    }
    if integer_digits + fraction_digits == 0 {
        return false;
    }
    if index < characters.len() && (characters[index] == 'e' || characters[index] == 'E') {
        index += 1;
        if index < characters.len() && (characters[index] == '+' || characters[index] == '-') {
            index += 1;
        }
        let start = index;
        while index < characters.len()
            && (characters[index].is_ascii_digit() || characters[index] == '_')
        {
            if characters[index] == '_' && !underscore_between_digits(&characters, index) {
                return false;
            }
            index += 1;
        }
        if index == start {
            return false;
        }
    }
    index == characters.len()
}

fn underscore_between_digits(characters: &[char], index: usize) -> bool {
    index > 0
        && index + 1 < characters.len()
        && characters[index - 1].is_ascii_digit()
        && characters[index + 1].is_ascii_digit()
}

/// `_basis_actions`: corporate actions strictly after the basis date.
fn basis_actions(actions: Option<&Value>, basis_time: Option<&str>) -> Vec<Value> {
    let rows: Vec<Value> = match actions {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(Value::String(text)) => text
            .chars()
            .map(|character| Value::String(character.to_string()))
            .collect(),
        Some(Value::Object(map)) => map.keys().map(|key| Value::String(key.clone())).collect(),
        Some(Value::Bool(_)) | Some(Value::Number(_)) => Vec::new(),
    };
    let mut found = BTreeSet::new();
    for item in &rows {
        let Some((stamp, kind)) = action_pair(item) else {
            continue;
        };
        let Some(day) = basis_day(&stamp) else {
            continue;
        };
        let name = python_str(&kind).trim().to_lowercase();
        if name != "dividend" && name != "split" {
            continue;
        }
        // Exclusive: an action on the basis day is already inside that bar.
        if basis_time.is_some_and(|basis| day.as_str() > basis) {
            found.insert((day, name));
        }
    }
    found
        .into_iter()
        .map(|(date, name)| {
            let mut object = Map::new();
            object.insert("date".to_owned(), Value::String(date));
            object.insert("type".to_owned(), Value::String(name));
            Value::Object(object)
        })
        .collect()
}

/// Python `stamp, kind = item` for the JSON shapes.
fn action_pair(item: &Value) -> Option<(Value, Value)> {
    match item {
        Value::Array(pair) if pair.len() == 2 => Some((pair[0].clone(), pair[1].clone())),
        Value::String(text) => {
            let characters: Vec<char> = text.chars().collect();
            if characters.len() == 2 {
                Some((
                    Value::String(characters[0].to_string()),
                    Value::String(characters[1].to_string()),
                ))
            } else {
                None
            }
        }
        Value::Object(map) if map.len() == 2 => {
            let mut keys = map.keys();
            let stamp = keys.next()?.clone();
            let kind = keys.next()?.clone();
            Some((Value::String(stamp), Value::String(kind)))
        }
        _ => None,
    }
}

/// `_basis_currency`: the market suffix and the supplied timezone.
fn basis_currency(code: &str, tz: &str) -> Value {
    let market = market_of(code);
    if market == Market::Kr || tz == "Asia/Seoul" {
        return Value::String("KRW".to_owned());
    }
    if matches!(market, Market::Us | Market::Continuous) || tz == "America/New_York" {
        return Value::String("USD".to_owned());
    }
    Value::Null
}

/// `_basis_session`: copy the already-computed session, never look it up.
fn basis_session(tz: &str, session: Option<&Value>) -> Value {
    let data = session.and_then(Value::as_object);
    let integrated = data.is_some_and(|map| {
        map.get("scope").and_then(Value::as_str) == Some("integrated")
            || map.get("source").and_then(Value::as_str) == Some("toss")
    });
    let state = data
        .and_then(|map| map.get("state"))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or("unknown");
    let session_date = data
        .and_then(|map| map.get("sessionDate"))
        .filter(|value| value.is_string())
        .cloned()
        .unwrap_or(Value::Null);

    let mut result = Map::new();
    result.insert(
        "calendar".to_owned(),
        Value::String(if integrated { "integrated" } else { "regular" }.to_owned()),
    );
    result.insert("tz".to_owned(), Value::String(tz.to_owned()));
    result.insert("state".to_owned(), Value::String(state.to_owned()));
    result.insert("sessionDate".to_owned(), session_date);
    Value::Object(result)
}

/// `_basis_shell`: safe default for malformed input; verification is never
/// implied.
fn basis_shell(tz: &str, source: Option<&str>) -> Value {
    let mut adjustment = Map::new();
    adjustment.insert(
        "method".to_owned(),
        Value::String(
            if source.is_some_and(is_yahoo_source) {
                "adj_close"
            } else {
                "unknown"
            }
            .to_owned(),
        ),
    );
    adjustment.insert("basisFactor".to_owned(), Value::Null);
    adjustment.insert("actionsSince".to_owned(), Value::Array(Vec::new()));

    let mut result = Map::new();
    result.insert("version".to_owned(), Value::from(BASIS_META_VERSION));
    result.insert("basisTime".to_owned(), Value::Null);
    result.insert("previousSessionDate".to_owned(), Value::Null);
    // The original shell calls `_basis_currency('', tz)`, not with `code`.
    result.insert("currency".to_owned(), basis_currency("", tz));
    result.insert("session".to_owned(), basis_session(tz, None));
    result.insert("adjustment".to_owned(), Value::Object(adjustment));
    result.insert("priceScaleVerified".to_owned(), Value::Bool(false));
    result.insert(
        "reason".to_owned(),
        Value::String("insufficient-history".to_owned()),
    );
    Value::Object(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn basis_days_accept_the_iso_forms_cpython_accepts() {
        for (text, expected) in [
            ("2026-11-27", "2026-11-27"),
            ("20261127", "2026-11-27"),
            ("2026-W48-5", "2026-11-27"),
            ("2026-W48", "2026-11-23"),
            ("2026W485", "2026-11-27"),
            ("2026W48", "2026-11-23"),
            ("2026-11-27T21:00:00Z", "2026-11-27"),
            ("2026-11-27x", "2026-11-27"),
        ] {
            assert_eq!(
                basis_day(&Value::String(text.into())).as_deref(),
                Some(expected),
                "{text}"
            );
        }
        for invalid in [
            "2026-11-2",
            "2026-02-30",
            "2026-W54-1",
            "0000-01-01",
            "not-a-date",
            "",
        ] {
            assert_eq!(basis_day(&Value::String(invalid.into())), None, "{invalid}");
        }
        assert_eq!(basis_day(&Value::Null), None);
        assert_eq!(
            basis_day(&json!(20261127)).as_deref(),
            Some("2026-11-27"),
            "integer day labels use their decimal text"
        );
    }

    #[test]
    fn factor_text_rejects_non_positive_and_non_finite_values() {
        for accepted in ["1", "1.0", " 1.5 ", "0.985", "1e0", "1_0"] {
            assert!(
                matches!(factor_from_text(accepted), Factor::Known(_)),
                "{accepted}"
            );
        }
        for rejected in ["0", "-1", "nan", "inf", "-inf", "nope", "", "1_.0"] {
            assert!(
                matches!(factor_from_text(rejected), Factor::Unknown),
                "{rejected}"
            );
        }
    }

    #[test]
    fn huge_integer_factors_take_the_shell_like_python_overflow() {
        let huge = "1".repeat(400);
        let number: Number = huge.parse().expect("arbitrary precision integer");
        assert!(matches!(factor_from_number(&number), Factor::Overflow));
        let small: Number = "1".parse().expect("small integer");
        assert!(matches!(factor_from_number(&small), Factor::Known(1.0)));
    }

    #[test]
    fn session_copy_filters_state_and_date_types() {
        let value = basis_session(
            "Asia/Seoul",
            Some(&json!({"state": "", "sessionDate": 20261127, "scope": "regular"})),
        );
        assert_eq!(value["state"], json!("unknown"));
        assert_eq!(value["sessionDate"], Value::Null);
        assert_eq!(value["tz"], json!("Asia/Seoul"));
        assert_eq!(value["calendar"], json!("regular"));

        let value = basis_session(
            "UTC",
            Some(&json!({"state": "closed", "sessionDate": "", "source": "toss"})),
        );
        assert_eq!(value["state"], json!("closed"));
        assert_eq!(value["sessionDate"], json!(""));
        assert_eq!(value["calendar"], json!("integrated"));
    }

    #[test]
    fn shell_uses_the_empty_code_for_currency_like_the_original() {
        let value = daily_basis_meta(
            "005930.KS",
            "UTC",
            Some(&json!(5)),
            None,
            None,
            None,
            Some("yfinance"),
        );
        assert_eq!(value["currency"], json!("USD"));
        assert_eq!(value["session"]["state"], json!("unknown"));
        assert_eq!(value["reason"], json!("insufficient-history"));
        assert_eq!(value["adjustment"]["method"], json!("adj_close"));
    }
}
