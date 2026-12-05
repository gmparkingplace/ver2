//! CPython `json` 모듈과 같은 규칙으로 읽고 쓰는 최소 JSON 구현.
//!
//! - 객체의 중복 키는 객체가 끝난 뒤 `duplicate-json-key`로 거절한다.
//! - `NaN`·`Infinity`·`-Infinity`는 값 위치에서 `nonfinite-json`으로 거절한다.
//! - 개정 해시는 `json.dumps(..., ensure_ascii=False, sort_keys=True,
//!   separators=(',', ':'), allow_nan=False)`와 같은 바이트를 만든다.
//! - 응답 본문은 `json.dumps(..., ensure_ascii=False)`의 기본 구분자와 같다.
//!
//! UTF-8로 표현할 수 없는 외톨이 서로게이트 이스케이프는 `invalid-json`으로
//! 거절한다. CPython은 이런 문자열을 만들 수 있지만 UTF-8 인코딩 단계에서
//! 실패하므로 이 라이브러리의 정상 산출물이 될 수 없다.

use crate::CatalogError;
use std::collections::BTreeMap;

const MAX_DEPTH: usize = 512;

/// 파싱한 JSON 값. 객체 키는 정렬된 지도에 보관한다.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Int(String),
    Float(f64),
    String(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    #[cfg(test)]
    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(values) => Some(values),
            _ => None,
        }
    }

    pub(crate) fn as_object(&self) -> Option<&BTreeMap<String, Json>> {
        match self {
            Json::Object(map) => Some(map),
            _ => None,
        }
    }

    /// 정수 값을 `i64`로 읽는다. 범위를 넘으면 `None`이다.
    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Int(text) => text.parse().ok(),
            _ => None,
        }
    }

    /// `2`와 `2.0`을 모두 수용하는 수치 비교. CPython의 `==`와 같다.
    pub(crate) fn equals_number(&self, expected: f64) -> bool {
        match self {
            Json::Int(text) => text
                .parse::<f64>()
                .map(|value| value == expected)
                .unwrap_or(false),
            Json::Float(value) => *value == expected,
            _ => false,
        }
    }

    /// 객체에서 키를 뺀 사본. 개정 해시의 `catalogRevision` 제외에 쓴다.
    pub(crate) fn without_key(&self, key: &str) -> Option<Json> {
        match self {
            Json::Object(map) => {
                let mut copy = map.clone();
                copy.remove(key);
                Some(Json::Object(copy))
            }
            _ => None,
        }
    }
}

/// JSON 텍스트를 읽는다. 문법·중복 키·비유한 상수 순서는 CPython과 같다.
pub(crate) fn parse(text: &str) -> Result<Json, CatalogError> {
    let mut parser = Parser {
        text,
        bytes: text.as_bytes(),
        pos: 0,
        depth: 0,
    };
    parser.skip_ws();
    let value = parser.value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(CatalogError::new("invalid-json"));
    }
    Ok(value)
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl Parser<'_> {
    fn invalid(&self) -> CatalogError {
        CatalogError::new("invalid-json")
    }

    fn duplicate(&self) -> CatalogError {
        CatalogError::new("duplicate-json-key")
    }

    fn nonfinite(&self) -> CatalogError {
        CatalogError::new("nonfinite-json")
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn value(&mut self) -> Result<Json, CatalogError> {
        self.skip_ws();
        let byte = self.peek().ok_or_else(|| self.invalid())?;
        match byte {
            b'n' => {
                self.literal(b"null")?;
                Ok(Json::Null)
            }
            b't' => {
                self.literal(b"true")?;
                Ok(Json::Bool(true))
            }
            b'f' => {
                self.literal(b"false")?;
                Ok(Json::Bool(false))
            }
            b'"' => self.string().map(Json::String),
            b'[' => self.array(),
            b'{' => self.object(),
            b'-' if self.bytes[self.pos..].starts_with(b"-Infinity") => Err(self.nonfinite()),
            b'-' | b'0'..=b'9' => self.number(),
            b'N' if self.bytes[self.pos..].starts_with(b"NaN") => Err(self.nonfinite()),
            b'I' if self.bytes[self.pos..].starts_with(b"Infinity") => Err(self.nonfinite()),
            _ => Err(self.invalid()),
        }
    }

    fn literal(&mut self, expected: &[u8]) -> Result<(), CatalogError> {
        if self.bytes[self.pos..].starts_with(expected) {
            self.pos += expected.len();
            Ok(())
        } else {
            Err(self.invalid())
        }
    }

    fn number(&mut self) -> Result<Json, CatalogError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.invalid());
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.invalid()),
        }
        let mut float = false;
        if self.peek() == Some(b'.') {
            float = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.invalid());
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.invalid());
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let raw = &self.text[start..self.pos];
        if float {
            let value = raw.parse::<f64>().map_err(|_| self.invalid())?;
            Ok(Json::Float(value))
        } else if raw == "-0" {
            // CPython `json.loads('-0')`는 정수 0이고 다시 쓰면 `0`이다.
            Ok(Json::Int("0".to_string()))
        } else {
            Ok(Json::Int(raw.to_string()))
        }
    }

    fn array(&mut self) -> Result<Json, CatalogError> {
        self.pos += 1;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.invalid());
        }
        let mut values = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Json::Array(values));
        }
        loop {
            self.skip_ws();
            values.push(self.value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.invalid()),
            }
        }
        self.depth -= 1;
        Ok(Json::Array(values))
    }

    fn object(&mut self) -> Result<Json, CatalogError> {
        self.pos += 1;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.invalid());
        }
        let mut pairs: Vec<(String, Json)> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Json::Object(BTreeMap::new()));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.invalid());
            }
            let key = self.string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(self.invalid());
            }
            self.pos += 1;
            self.skip_ws();
            let value = self.value()?;
            pairs.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.invalid()),
            }
        }
        self.depth -= 1;
        // CPython의 object_pairs_hook과 같이 객체 전체를 읽은 뒤 중복을 확인한다.
        let mut map = BTreeMap::new();
        for (key, value) in pairs {
            if map.insert(key, value).is_some() {
                return Err(self.duplicate());
            }
        }
        Ok(Json::Object(map))
    }

    fn string(&mut self) -> Result<String, CatalogError> {
        self.pos += 1;
        let mut out = String::new();
        loop {
            let byte = self.peek().ok_or_else(|| self.invalid())?;
            match byte {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    self.escape(&mut out)?;
                }
                0x00..=0x1f => return Err(self.invalid()),
                0x20..=0x7f => {
                    out.push(byte as char);
                    self.pos += 1;
                }
                _ => {
                    let rest = &self.text[self.pos..];
                    let ch = rest.chars().next().ok_or_else(|| self.invalid())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn escape(&mut self, out: &mut String) -> Result<(), CatalogError> {
        let byte = self.peek().ok_or_else(|| self.invalid())?;
        self.pos += 1;
        match byte {
            b'"' => out.push('"'),
            b'\\' => out.push('\\'),
            b'/' => out.push('/'),
            b'b' => out.push('\u{8}'),
            b'f' => out.push('\u{c}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let first = self.hex4()?;
                if (0xD800..=0xDBFF).contains(&first) {
                    if self.peek() != Some(b'\\') {
                        return Err(self.invalid());
                    }
                    self.pos += 1;
                    if self.peek() != Some(b'u') {
                        return Err(self.invalid());
                    }
                    self.pos += 1;
                    let second = self.hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&second) {
                        return Err(self.invalid());
                    }
                    let point = 0x10000
                        + ((u32::from(first) - 0xD800) << 10)
                        + (u32::from(second) - 0xDC00);
                    let ch = char::from_u32(point).ok_or_else(|| self.invalid())?;
                    out.push(ch);
                } else if (0xDC00..=0xDFFF).contains(&first) {
                    return Err(self.invalid());
                } else {
                    let ch = char::from_u32(u32::from(first)).ok_or_else(|| self.invalid())?;
                    out.push(ch);
                }
            }
            _ => return Err(self.invalid()),
        }
        Ok(())
    }

    fn hex4(&mut self) -> Result<u16, CatalogError> {
        if self.pos + 4 > self.bytes.len() {
            return Err(self.invalid());
        }
        let mut value = 0u16;
        for _ in 0..4 {
            let byte = self.bytes[self.pos];
            let digit = match byte {
                b'0'..=b'9' => u16::from(byte - b'0'),
                b'a'..=b'f' => u16::from(byte - b'a') + 10,
                b'A'..=b'F' => u16::from(byte - b'A') + 10,
                _ => return Err(self.invalid()),
            };
            value = value * 16 + digit;
            self.pos += 1;
        }
        Ok(value)
    }
}

/// 개정 해시용 압축·키 정렬 JSON. CPython `sort_keys=True`와 같다.
pub(crate) fn canonical(value: &Json) -> Result<String, CatalogError> {
    let mut out = String::new();
    write_json(value, true, &mut out)?;
    Ok(out)
}

/// 응답 본문용 JSON. CPython 기본 구분자 `, `와 `: `를 쓴다.
#[cfg(test)]
pub(crate) fn body(value: &Json) -> Result<String, CatalogError> {
    let mut out = String::new();
    write_json(value, false, &mut out)?;
    Ok(out)
}

fn write_json(value: &Json, compact: bool, out: &mut String) -> Result<(), CatalogError> {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Int(text) => out.push_str(text),
        Json::Float(number) => {
            let text = float_text(*number).ok_or_else(|| CatalogError::new("nonfinite-json"))?;
            out.push_str(&text);
        }
        Json::String(text) => quote(text, out),
        Json::Array(values) => {
            out.push('[');
            for (index, item) in values.iter().enumerate() {
                if index != 0 {
                    out.push_str(if compact { "," } else { ", " });
                }
                write_json(item, compact, out)?;
            }
            out.push(']');
        }
        Json::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index != 0 {
                    out.push_str(if compact { "," } else { ", " });
                }
                quote(key, out);
                out.push_str(if compact { ":" } else { ": " });
                write_json(item, compact, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

/// 응답 조립용 출력 트리. 키 순서를 호출자가 정한다.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Out {
    Null,
    Int(i64),
    Text(String),
    Array(Vec<Out>),
    Object(Vec<(&'static str, Out)>),
}

impl Out {
    pub(crate) fn text(value: impl Into<String>) -> Self {
        Out::Text(value.into())
    }

    pub(crate) fn object(items: Vec<(&'static str, Out)>) -> Self {
        Out::Object(items)
    }

    pub(crate) fn array(items: Vec<Out>) -> Self {
        Out::Array(items)
    }

    /// CPython 기본 구분자와 `ensure_ascii=False`로 쓴 본문.
    pub(crate) fn to_body(&self) -> String {
        let mut out = String::new();
        write_out(self, &mut out);
        out
    }
}

fn write_out(value: &Out, out: &mut String) {
    match value {
        Out::Null => out.push_str("null"),
        Out::Int(number) => out.push_str(&number.to_string()),
        Out::Text(text) => quote(text, out),
        Out::Array(values) => {
            out.push('[');
            for (index, item) in values.iter().enumerate() {
                if index != 0 {
                    out.push_str(", ");
                }
                write_out(item, out);
            }
            out.push(']');
        }
        Out::Object(items) => {
            out.push('{');
            for (index, (key, item)) in items.iter().enumerate() {
                if index != 0 {
                    out.push_str(", ");
                }
                quote(key, out);
                out.push_str(": ");
                write_out(item, out);
            }
            out.push('}');
        }
    }
}

fn quote(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// CPython `repr(float)`와 같은 가장 짧은 왕복 표현.
pub(crate) fn float_text(number: f64) -> Option<String> {
    if !number.is_finite() {
        return None;
    }
    let mut buffer = ryu::Buffer::new();
    let raw = buffer.format_finite(number);
    let sign = if raw.starts_with('-') { "-" } else { "" };
    let absolute = raw.trim_start_matches('-');
    if let Some((mantissa, exponent)) = absolute.split_once('e') {
        let exponent: i32 = exponent.parse().ok()?;
        return Some(format!("{sign}{mantissa}e{exponent:+03}"));
    }
    if number != 0.0 && number.abs() < 1e-4 {
        let fraction = absolute.strip_prefix("0.")?;
        let digits = fraction.trim_start_matches('0');
        let exponent = fraction.len() - digits.len() + 1;
        let (first, tail) = digits.split_at(1);
        let point = if tail.is_empty() { "" } else { "." };
        return Some(format!("{sign}{first}{point}{tail}e-{exponent:02}"));
    }
    Some(raw.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_keys_are_rejected_after_the_object_is_read() {
        assert_eq!(
            parse(r#"{"a":1,"a":2}"#).unwrap_err().reason(),
            "duplicate-json-key"
        );
        assert_eq!(
            parse(r#"{"a":1,"a":2,"b":NaN}"#).unwrap_err().reason(),
            "nonfinite-json"
        );
    }

    #[test]
    fn nonfinite_constants_are_rejected_only_at_value_positions() {
        assert_eq!(parse("[NaN]").unwrap_err().reason(), "nonfinite-json");
        assert_eq!(parse(r#"{NaN:1}"#).unwrap_err().reason(), "invalid-json");
        assert_eq!(
            parse(r#"{"a":1} NaN"#).unwrap_err().reason(),
            "invalid-json"
        );
    }

    #[test]
    fn numbers_keep_integer_and_float_shapes() {
        assert!(matches!(parse("2").unwrap(), Json::Int(text) if text == "2"));
        assert!(matches!(parse("2.0").unwrap(), Json::Float(value) if value == 2.0));
        assert!(matches!(parse("-0").unwrap(), Json::Int(text) if text == "0"));
        assert!(matches!(parse("1e400").unwrap(), Json::Float(value) if value.is_infinite()));
    }

    #[test]
    fn canonical_and_body_separators_match_cpython() {
        let value = parse(r#"{"b":[1,true,null],"a":"가"}"#).unwrap();
        assert_eq!(
            canonical(&value).unwrap(),
            r#"{"a":"가","b":[1,true,null]}"#
        );
        assert_eq!(
            body(&value).unwrap(),
            r#"{"a": "가", "b": [1, true, null]}"#
        );
    }

    #[test]
    fn float_text_matches_known_cpython_shapes() {
        for (value, expected) in [
            (2.0, "2.0"),
            (-0.0, "-0.0"),
            (1e-4, "0.0001"),
            (1e-5, "1e-05"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (1.5e-7, "1.5e-07"),
        ] {
            assert_eq!(float_text(value).as_deref(), Some(expected));
        }
    }
}
