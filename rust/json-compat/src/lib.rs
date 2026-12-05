//! 기존 서버 응답·SQLite 본문과 자료 개정 해시에 쓰는 유한 JSON 직렬화.
use serde_json::{Result, Value};
use std::fmt::Write;

/// 일반 응답·저장 본문은 키를 삽입 순서대로, 개정 지문은 키를 정렬하여 출력한다.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Body,
    Revision,
}

/// 가장 짧은 왕복 표현에서 동률은 짝수로 고르고, CPython의 지수 경계를 적용한다.
/// JSON에서 유한하지 않은 입력은 `None`이다.
pub fn float_text(n: f64) -> Option<String> {
    if !n.is_finite() {
        return None;
    }
    let mut buf = ryu::Buffer::new();
    let raw = buf.format_finite(n);
    let sign = if n.is_sign_negative() { "-" } else { "" };
    let abs = raw.trim_start_matches('-');
    if let Some((mantissa, exponent)) = abs.split_once('e') {
        let exponent = exponent.parse::<i32>().ok()?;
        return Some(format!("{sign}{mantissa}e{exponent:+03}"));
    }
    if n != 0.0 && n.abs() < 1e-4 {
        let fraction = abs.strip_prefix("0.")?;
        let digits = fraction.trim_start_matches('0');
        let exponent = fraction.len() - digits.len() + 1;
        let (first, tail) = digits.split_at(1);
        let point = if tail.is_empty() { "" } else { "." };
        return Some(format!("{sign}{first}{point}{tail}e-{exponent:02}"));
    }
    Some(raw.into())
}

fn quote(value: &str, ascii: bool, out: &mut String) -> Result<()> {
    let quoted = serde_json::to_string(value)?;
    if !ascii || quoted.bytes().all(|c| c < 127) {
        out.push_str(&quoted);
        return Ok(());
    }
    for c in quoted.chars() {
        if c < '\u{7f}' {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                write!(out, "\\u{unit:04x}").expect("문자열에 쓰기");
            }
        }
    }
    Ok(())
}

/// 유한수, 원본 정수 정밀도, 문자열, 배열 순서, 누락과 null을 보존한다.
/// 메모리에 없는 숫자나 존재하지 않는 필드를 추정하지 않는다.
pub fn dumps(value: &Value, layout: Layout) -> Result<String> {
    fn write(value: &Value, layout: Layout, out: &mut String) -> Result<()> {
        let sorted = layout == Layout::Revision;
        let sep = if sorted { "," } else { ", " };
        match value {
            Value::Array(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i != 0 {
                        out.push_str(sep);
                    }
                    write(v, layout, out)?;
                }
                out.push(']');
            }
            Value::Object(obj) => {
                out.push('{');
                let mut pair = |i: usize, k: &String, v: &Value| -> Result<()> {
                    if i != 0 {
                        out.push_str(sep);
                    }
                    quote(k, sorted, out)?;
                    out.push_str(if sorted { ":" } else { ": " });
                    write(v, layout, out)
                };
                if sorted {
                    let mut entries: Vec<_> = obj.iter().collect();
                    entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
                    for (i, (k, v)) in entries.into_iter().enumerate() {
                        pair(i, k, v)?;
                    }
                } else {
                    for (i, (k, v)) in obj.iter().enumerate() {
                        pair(i, k, v)?;
                    }
                }
                out.push('}');
            }
            Value::String(s) => quote(s, sorted, out)?,
            Value::Number(n) => {
                // arbitrary_precision 켠 채 원문 정수를 f64로 바꾸지 않는다.
                let lex = n.as_str();
                if lex.contains(['.', 'E', 'e']) {
                    let text = lex
                        .parse::<f64>()
                        .ok()
                        .and_then(float_text)
                        .ok_or_else(|| {
                            serde_json::Error::io(std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "Out of range float values are not JSON compliant",
                            ))
                        })?;
                    out.push_str(&text);
                } else {
                    out.push_str(if lex == "-0" { "0" } else { lex });
                }
            }
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        }
        Ok(())
    }
    let mut text = String::new();
    write(value, layout, &mut text)?;
    Ok(text)
}
