//! 표시 포맷 문맥.
//!
//! 원본에는 두 가지 호출 방식이 있다.
//!
//! * `judgeObs(st, {})` — `obs-model.js`의 기본 포맷. 가격은
//!   `String(Math.round(v * 100) / 100)`, ATR은 같은 반올림 + `" ATR"`,
//!   평균 이름은 `"20기간 평균"`.
//! * `chart-first.html`의 `obsCtx(confirmed)` — 가격은 `fmtP`(원화/달러),
//!   평균 이름은 `avgWord`(일/주/월/분봉). ATR은 넘기지 않으므로 모델 기본값이다.
//!
//! 이 crate는 콜백을 받지 않는다. 호출부가 `FormatContext`를 고르면
//! `judge_obs`가 해석한 symbol·timeframe에 묶어 표시 문자열을 만든다.

use crate::js::{is_nullish, math_round, number_text, to_number};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatKind {
    /// `judgeObs(st, {})`의 기본 포맷.
    Model,
    /// `chart-first.html`의 `obsCtx` 표시 포맷.
    Chart,
}

#[derive(Clone, Debug)]
pub struct FormatContext {
    kind: FormatKind,
    symbol: String,
    timeframe: String,
}

impl Default for FormatContext {
    fn default() -> Self {
        Self::model()
    }
}

impl FormatContext {
    pub fn model() -> Self {
        Self {
            kind: FormatKind::Model,
            symbol: String::new(),
            timeframe: String::new(),
        }
    }

    pub fn chart() -> Self {
        Self {
            kind: FormatKind::Chart,
            symbol: String::new(),
            timeframe: String::new(),
        }
    }

    pub fn kind(&self) -> FormatKind {
        self.kind
    }

    /// `judgeObs`가 해석한 symbol·timeframe에 표시 문맥을 묶는다.
    /// `chart-first.html`에서 `fmtP`/`avgWord`가 전역 `S.symbol`/`S.tf`를 읽는 것과 같다.
    pub(crate) fn bind(&self, symbol: &Value, timeframe: &Value) -> Self {
        Self {
            kind: self.kind,
            symbol: crate::js::to_string(Some(symbol)),
            timeframe: crate::js::to_string(Some(timeframe)),
        }
    }

    /// `fmtP`.
    pub fn price(&self, value: Option<&Value>) -> String {
        match self.kind {
            FormatKind::Model => model_price(value),
            FormatKind::Chart => chart_price(value, &self.symbol),
        }
    }

    /// `fmtA` — 원본은 `ctx.atr`를 넘기지 않으므로 두 문맥 모두 모델 기본값이다.
    pub fn atr(&self, value: f64) -> String {
        format_atr(value)
    }

    /// `avg(n)` / `avgWord(n)`.
    pub fn average_word(&self, periods: u32) -> String {
        match self.kind {
            FormatKind::Model => format!("{periods}기간 평균"),
            FormatKind::Chart => chart_average_word(periods, &self.timeframe),
        }
    }
}

fn model_price(value: Option<&Value>) -> String {
    if is_nullish(value) {
        return "-".to_owned();
    }
    let rounded = math_round(to_number(value) * 100.0) / 100.0;
    number_text(rounded)
}

fn format_atr(value: f64) -> String {
    let rounded = math_round(value * 100.0) / 100.0;
    format!("{} ATR", number_text(rounded))
}

/// `isKR`: `/\.(KS|KQ)$/` 또는 `^KS11`/`^KQ11`.
pub fn is_korean_symbol(symbol: &str) -> bool {
    symbol.ends_with(".KS") || symbol.ends_with(".KQ") || symbol == "^KS11" || symbol == "^KQ11"
}

fn chart_price(value: Option<&Value>, symbol: &str) -> String {
    if is_nullish(value) {
        return "-".to_owned();
    }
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

const INTRA_WORDS: [(&str, &str); 6] = [
    ("M5", "5분봉"),
    ("M15", "15분봉"),
    ("M30", "30분봉"),
    ("H1", "1시간봉"),
    ("H2", "2시간봉"),
    ("H4", "4시간봉"),
];

fn intra_word(timeframe: &str) -> Option<&'static str> {
    INTRA_WORDS
        .iter()
        .find(|(key, _)| *key == timeframe)
        .map(|(_, word)| *word)
}

fn chart_average_word(periods: u32, timeframe: &str) -> String {
    if timeframe == "W" {
        format!("{periods}주 평균")
    } else if let Some(word) = intra_word(timeframe) {
        format!("최근 {periods}개 {word} 평균")
    } else if timeframe == "M" {
        format!("{periods}개월 평균")
    } else {
        format!("{periods}일 평균")
    }
}

/// `Number(v).toLocaleString(locale, { maximumFractionDigits })`.
///
/// Intl은 double의 최단 십진 표기를 기준으로 halfExpand 반올림하고, 지수 표기 없이
/// 자릿수 구분자를 넣는다. 음의 0은 `-0`으로 표시한다.
pub fn intl_number(value: f64, maximum_fraction_digits: usize) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-∞".to_owned()
        } else {
            "∞".to_owned()
        };
    }
    let negative = value.is_sign_negative();
    let magnitude = value.abs();
    let rounded = if magnitude == 0.0 {
        None
    } else {
        let (digits, k) = shortest_decimal(magnitude);
        round_decimal(&digits, k, maximum_fraction_digits)
    };
    let (integer, fraction) = match rounded {
        None => ("0".to_owned(), String::new()),
        Some((digits, k)) => split_fixed(&digits, k, maximum_fraction_digits),
    };
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(&group_digits(&integer));
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(&fraction);
    }
    out
}

/// 최단 십진 표기를 `(유효 숫자, k)`로 바꾼다. 값은 `digits × 10^(k - len)`이다.
fn shortest_decimal(value: f64) -> (String, i32) {
    let text = number_text(value);
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(index) => {
            let exponent = text[index + 1..].parse::<i32>().unwrap_or(0);
            (&text[..index], exponent)
        }
        None => (text.as_str(), 0),
    };
    let (integer, fraction) = match mantissa.split_once('.') {
        Some((integer, fraction)) => (integer, fraction),
        None => (mantissa, ""),
    };
    let mut digits = String::with_capacity(integer.len() + fraction.len());
    digits.push_str(integer);
    digits.push_str(fraction);
    let mut k = integer.len() as i32 + exponent;
    let leading = digits.chars().take_while(|c| *c == '0').count();
    digits.drain(..leading);
    k -= leading as i32;
    (digits, k)
}

/// `shortest_decimal`의 표기를 소수 `maximum_fraction_digits` 자리에서
/// halfExpand로 반올림한다. 결과가 0이면 `None`.
fn round_decimal(digits: &str, k: i32, maximum_fraction_digits: usize) -> Option<(String, i32)> {
    let cut = k + maximum_fraction_digits as i32;
    if cut < 0 {
        return None;
    }
    if cut == 0 {
        if digits.as_bytes().first().is_some_and(|b| *b >= b'5') {
            return Some(("1".to_owned(), k + 1));
        }
        return None;
    }
    let cut = cut as usize;
    if cut >= digits.len() {
        return Some((digits.to_owned(), k));
    }
    let mut kept = digits.as_bytes()[..cut].to_vec();
    if digits.as_bytes()[cut] >= b'5' {
        let mut index = kept.len();
        loop {
            if index == 0 {
                kept.insert(0, b'1');
                break;
            }
            index -= 1;
            if kept[index] == b'9' {
                kept[index] = b'0';
            } else {
                kept[index] += 1;
                break;
            }
        }
        if kept.len() > cut {
            // 999 + 1 = 1000처럼 자릿수가 늘면 소수점 위치도 하나 올라간다.
            return Some((String::from_utf8(kept).ok()?, k + 1));
        }
    }
    Some((String::from_utf8(kept).ok()?, k))
}

/// 반올림한 유효 숫자를 정수부·소수부 문자열로 나눈다. 소수부의 끝 0은 지운다.
fn split_fixed(digits: &str, k: i32, maximum_fraction_digits: usize) -> (String, String) {
    let (integer, fraction) = if k > 0 {
        let k = k as usize;
        let mut integer = String::new();
        if digits.len() >= k {
            integer.push_str(&digits[..k]);
        } else {
            integer.push_str(digits);
            integer.push_str(&"0".repeat(k - digits.len()));
        }
        let fraction = if digits.len() > k {
            digits[k..].to_owned()
        } else {
            String::new()
        };
        (integer, fraction)
    } else {
        let mut fraction = "0".repeat((-k) as usize);
        fraction.push_str(digits);
        ("0".to_owned(), fraction)
    };
    let fraction: String = fraction.chars().take(maximum_fraction_digits).collect();
    let fraction = fraction.trim_end_matches('0').to_owned();
    (integer, fraction)
}

fn group_digits(integer: &str) -> String {
    let mut out = String::with_capacity(integer.len() + integer.len() / 3);
    let offset = integer.len() % 3;
    for (index, c) in integer.chars().enumerate() {
        if index > 0 && (index + 3 - offset).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn model_price_uses_javascript_rounding() {
        let format = FormatContext::model();
        assert_eq!(format.price(Some(&json!(1.005))), "1");
        assert_eq!(format.price(Some(&json!(2.675))), "2.68");
        assert_eq!(format.price(Some(&json!(90))), "90");
        assert_eq!(format.price(Some(&Value::Null)), "-");
        assert_eq!(format.atr(1.0), "1 ATR");
        assert_eq!(format.average_word(20), "20기간 평균");
    }

    #[test]
    fn chart_price_matches_intl_samples() {
        // 모두 이 환경의 Node Intl 결과와 대조한 값이다.
        assert_eq!(intl_number(1.005, 2), "1.01");
        assert_eq!(intl_number(2.675, 2), "2.68");
        assert_eq!(intl_number(0.615, 2), "0.62");
        assert_eq!(intl_number(8.345, 2), "8.35");
        assert_eq!(intl_number(999.995, 2), "1,000");
        assert_eq!(intl_number(1234.565, 2), "1,234.57");
        assert_eq!(intl_number(1234567.891, 0), "1,234,568");
        assert_eq!(intl_number(2.5, 0), "3");
        assert_eq!(intl_number(-2.5, 0), "-3");
        assert_eq!(intl_number(-0.4, 0), "-0");
        assert_eq!(intl_number(-0.0, 2), "-0");
        assert_eq!(intl_number(1e21, 0), "1,000,000,000,000,000,000,000");
        assert_eq!(intl_number(1e-7, 2), "0");
        assert_eq!(intl_number(f64::INFINITY, 2), "∞");
        assert_eq!(intl_number(f64::NEG_INFINITY, 0), "-∞");
    }

    #[test]
    fn chart_price_uses_symbol_and_timeframe() {
        let korean = FormatContext::chart().bind(&json!("005930.KS"), &json!("D"));
        assert_eq!(korean.price(Some(&json!(72000))), "72,000원");
        assert_eq!(korean.price(Some(&json!(72000.5))), "72,001원");
        let american = FormatContext::chart().bind(&json!("AAPL"), &json!("D"));
        assert_eq!(american.price(Some(&json!(4.63))), "$4.63");
        assert_eq!(american.price(Some(&json!(1234.565))), "$1,234.57");

        for (timeframe, expected) in [
            ("D", "20일 평균"),
            ("W", "20주 평균"),
            ("M", "20개월 평균"),
            ("H4", "최근 20개 4시간봉 평균"),
            ("M5", "최근 20개 5분봉 평균"),
            ("X", "20일 평균"),
        ] {
            let chart = FormatContext::chart().bind(&json!("AAPL"), &json!(timeframe));
            assert_eq!(chart.average_word(20), expected);
        }
    }

    #[test]
    fn korean_symbol_detection_matches_page_regex() {
        assert!(is_korean_symbol("005930.KS"));
        assert!(is_korean_symbol("068270.KQ"));
        assert!(is_korean_symbol("^KS11"));
        assert!(is_korean_symbol("^KQ11"));
        assert!(!is_korean_symbol("AAPL"));
        assert!(!is_korean_symbol(""));
    }
}
