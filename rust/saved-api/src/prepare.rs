use chart_offline_server::Request;
use chart_screener_data::{symbol, RequestError, MAX_BODY};
use serde::de::{Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::fmt;

// 읽기 전에 결정할 수 있는 거절은 본문을 기다리지 않는다. 원본과 같은 순서다.
pub fn check(req: &Request, query: &str) -> Result<usize, RequestError> {
    let fail = |s, r| Err(RequestError::new(s, r));
    if req.method != "POST" {
        return fail(405, "method-not-allowed");
    }
    if !query.is_empty() {
        return fail(400, "invalid-query");
    }
    if req.header("X-Chart-Screener") != Some("1") {
        return fail(403, "explicit-prepare-required");
    }
    if req
        .header("Transfer-Encoding")
        .is_some_and(|v| !v.is_empty())
    {
        return fail(400, "invalid-body-length");
    }
    if !req
        .header("Content-Type")
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
    {
        return fail(415, "json-required");
    }
    let mut lengths = req
        .headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("Content-Length"));
    let Some((_, v)) = lengths.next() else {
        return fail(400, "invalid-body-length");
    };
    if lengths.next().is_some() || v.is_empty() {
        return fail(400, "invalid-body-length");
    }
    // HTTP 헤더의 ISO-8859-1에서 isdigit인 윗첨자 세 개는 Python int가 거절한다.
    if !v.bytes().all(|b| b.is_ascii_digit()) {
        return if v
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
        {
            fail(503, "screener-unavailable")
        } else {
            fail(400, "invalid-body-length")
        };
    }
    if v.len() > 4300 {
        return fail(503, "screener-unavailable");
    }
    let n = v
        .trim_start_matches('0')
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=MAX_BODY).contains(n));
    n.ok_or(RequestError::new(413, "body-too-large"))
}

// 이 요청에서는 문자열만 유효한 종목이다. 숫자 자체를 저장하지 않아도 되지만
// 쓰지 않는 배열·객체 속 중복 키도 최상위 모양 검사보다 먼저 찾아야 한다.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Json).map(Unique)
    }
}
struct Json;
impl<'de> Visitor<'de> for Json {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("중복 키가 없는 JSON")
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_str<E>(self, s: &str) -> Result<Value, E> {
        Ok(Value::String(s.into()))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        while a.next_element::<Unique>()?.is_some() {}
        Ok(Value::Null)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Value, A::Error> {
        let mut obj = Map::new();
        while let Some((k, Unique(v))) = m.next_entry::<String, Unique>()? {
            if obj.insert(k, v).is_some() {
                return Err(Error::custom("duplicate-json-key"));
            }
        }
        Ok(Value::Object(obj))
    }
}
// CPython은 문자열 밖의 비유한 상수도 JSON 값으로 읽는다. 종목 문자열이 아니므로 null과 같은 거절 경로다.
fn constants(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quoted = false;
    let mut escaped = false;
    let mut tail = text;
    while let Some(c) = tail.chars().next() {
        if !quoted {
            if let Some(lit) = ["NaN", "Infinity", "-Infinity"]
                .iter()
                .find(|s| tail.starts_with(**s))
            {
                out.push_str("null");
                tail = &tail[lit.len()..];
                continue;
            }
        }
        if escaped {
            escaped = false;
        } else if quoted && c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        }
        out.push(c);
        tail = &tail[c.len_utf8()..];
    }
    out
}
pub fn code(raw: &[u8]) -> Result<String, RequestError> {
    let invalid = || RequestError::new(400, "invalid-json");
    let text = chart_offline_server::json_text(raw).ok_or_else(invalid)?;
    let Unique(value) = serde_json::from_str(&constants(&text)).map_err(|_| invalid())?;
    let field = value
        .as_object()
        .filter(|m| m.len() == 1)
        .and_then(|m| m.get("symbol"))
        .ok_or(RequestError::new(400, "single-symbol-required"))?;
    symbol(field)
}
