//! 실시간 체결 소비(원본 `results/dashboard/toss-live.js`의 표시·신선도 계약).
//!
//! 서버가 없거나 토스가 미설정이면 EventSource 오류가 나고 화면은 "미연결"만 표시한다.
//! 새 계산은 하지 않는다. 이벤트 JSON을 표시 상태로만 바꾼다.
//!
//! 계약:
//! - `EventSource("api/toss/stream?code=…")`
//! - 메시지: `{"kind":"status","state":…}` 또는
//!   `{"kind":"quote"|"trade","price":양수,"timestamp":RFC3339,"cached"?}`
//! - 신선도: `kind==="trade" && !cached && state==="subscribed" && 0<=now-timestamp<15000`
//! - 15초 만료 시 단발 재렌더, 종목 변경 시 close, 오류 시 재연결 상태.

use serde_json::Value;

pub const FRESH_MS: i64 = 15_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    pub kind: String,
    pub price: f64,
    pub timestamp: String,
    pub timestamp_ms: i64,
    pub cached: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Status(String),
    Quote(Quote),
    Ignored,
}

/// `toss-live.js` onmessage의 파싱 분기.
pub fn parse_message(data: &str) -> Message {
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return Message::Ignored;
    };
    if value.get("kind").and_then(Value::as_str) == Some("status") {
        return match value.get("state").and_then(Value::as_str) {
            Some(state) => Message::Status(state.to_owned()),
            None => Message::Ignored,
        };
    }
    let kind = value.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind != "quote" && kind != "trade" {
        return Message::Ignored;
    }
    let price = value.get("price").and_then(Value::as_f64).unwrap_or(f64::NAN);
    let timestamp = value.get("timestamp").and_then(Value::as_str).unwrap_or("");
    let Some(timestamp_ms) = parse_rfc3339_millis(timestamp) else {
        return Message::Ignored;
    };
    if !price.is_finite() || price <= 0.0 {
        return Message::Ignored;
    }
    Message::Quote(Quote {
        kind: kind.to_owned(),
        price,
        timestamp: timestamp.to_owned(),
        timestamp_ms,
        cached: value.get("cached").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// 신선도 판정(원본 `isFresh` + autoRef/화면 상태 인자).
pub fn is_fresh(quote: &Quote, connection_state: &str, now_ms: i64, enabled: bool) -> bool {
    let age = now_ms - quote.timestamp_ms;
    quote.kind == "trade"
        && !quote.cached
        && connection_state == "subscribed"
        && enabled
        && age >= 0
        && age < FRESH_MS
}

/// RFC3339(`YYYY-MM-DDTHH:MM:SS(.sss)?(Z|±HH:MM)`) → 유닉스 밀리초.
pub fn parse_rfc3339_millis(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || (bytes[10] != b'T' && bytes[10] != b' ') {
        return None;
    }
    let number = |start: usize, end: usize| text.get(start..end)?.parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut milliseconds = 0_i64;
    let mut index = 19;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let mut digits = 0;
        while let Some(byte) = bytes.get(index).filter(|byte| byte.is_ascii_digit()) {
            if digits < 3 {
                milliseconds = milliseconds * 10 + i64::from(byte - b'0');
                digits += 1;
            }
            index += 1;
        }
        while digits < 3 {
            milliseconds *= 10;
            digits += 1;
        }
    }
    let offset_minutes = match bytes.get(index).copied() {
        Some(b'Z') | Some(b'z') => 0,
        Some(sign) if sign == b'+' || sign == b'-' => {
            let hours = text.get(index + 1..index + 3)?.parse::<i64>().ok()?;
            let minutes = text.get(index + 4..index + 6)?.parse::<i64>().ok()?;
            let total = hours * 60 + minutes;
            if sign == b'-' { -total } else { total }
        }
        None => 0,
        _ => return None,
    };
    // epoch 일수(Howard Hinnant civil_from_days의 역).
    let year_adjusted = year - i64::from(month <= 2);
    let era = year_adjusted.div_euclid(400);
    let year_of_era = year_adjusted - era * 400;
    let month_prime = (month + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset_minutes * 60;
    Some(seconds * 1000 + milliseconds)
}

/// `#realtimeLine` 문구(원본 paint의 부분 집합: 단일 종목·일봉·서버 없음).
pub fn connection_label(state: &str) -> &'static str {
    match state {
        "idle" => "실시간 수신 대기",
        "connecting" => "실시간 연결 중",
        "subscribed" => "실시간 구독 연결됨",
        "reconnecting" => "연결 끊김 · 재연결 중",
        "rejected" => "구독 거절",
        "unavailable" => "실시간 미연결 · 서버 없음",
        "quote-unavailable" => "최근 가격 조회 실패",
        _ => "실시간 연결 확인 중",
    }
}

/// 상단 실시간 가격 문구. 신선하지 않으면 `None`(확정 자료 또는 빈 가격으로 복귀).
pub fn live_price_text(symbol: &str, quote: Option<&Quote>, fresh: bool) -> String {
    match (quote, fresh) {
        (Some(quote), true) => format!("실시간 {} · {}", crate::fmt::price(symbol, Some(&Value::from(quote.price))), clock_text(&quote.timestamp)),
        (Some(quote), false) => format!("마지막 시세 {} · {} (새 체결 대기)", crate::fmt::price(symbol, Some(&Value::from(quote.price))), clock_text(&quote.timestamp)),
        (None, _) => "실시간 가격 없음".to_owned(),
    }
}

fn clock_text(timestamp: &str) -> String {
    crate::fmt::clock(timestamp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_and_quote_messages() {
        assert_eq!(parse_message(r#"{"kind":"status","state":"subscribed"}"#), Message::Status("subscribed".into()));
        let message = parse_message(r#"{"kind":"trade","price":257750,"timestamp":"2026-09-05T09:30:00+09:00"}"#);
        match message {
            Message::Quote(quote) => {
                assert_eq!(quote.price, 257750.0);
                assert_eq!(quote.timestamp_ms, 1788568200000);
            }
            other => panic!("quote가 아닙니다: {other:?}"),
        }
        assert_eq!(parse_message("not-json"), Message::Ignored);
        assert_eq!(parse_message(r#"{"kind":"trade","price":0,"timestamp":"2026-09-05T09:30:00Z"}"#), Message::Ignored);
    }

    #[test]
    fn freshness_matches_original_rule() {
        let quote = Quote {
            kind: "trade".into(),
            price: 100.0,
            timestamp: "2026-09-05T09:30:00+09:00".into(),
            timestamp_ms: 1_789_000_200_000,
            cached: false,
        };
        assert!(is_fresh(&quote, "subscribed", quote.timestamp_ms + 14_999, true));
        assert!(!is_fresh(&quote, "subscribed", quote.timestamp_ms + 15_000, true));
        assert!(!is_fresh(&quote, "subscribed", quote.timestamp_ms - 1, true));
        assert!(!is_fresh(&quote, "connecting", quote.timestamp_ms, true));
        assert!(!is_fresh(&quote, "subscribed", quote.timestamp_ms, false));
        let mut cached = quote.clone();
        cached.cached = true;
        assert!(!is_fresh(&cached, "subscribed", cached.timestamp_ms, true));
        let mut quote_kind = quote.clone();
        quote_kind.kind = "quote".into();
        assert!(!is_fresh(&quote_kind, "subscribed", quote_kind.timestamp_ms, true));
    }

    #[test]
    fn rfc3339_parser_handles_offsets_and_millis() {
        assert_eq!(parse_rfc3339_millis("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339_millis("2026-09-05T09:30:00+09:00"), Some(1_788_568_200_000));
        assert_eq!(parse_rfc3339_millis("2026-09-05T00:30:00.250Z"), Some(1_788_568_200_250));
        assert_eq!(parse_rfc3339_millis(""), None);
    }
}
