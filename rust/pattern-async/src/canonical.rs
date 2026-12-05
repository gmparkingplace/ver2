//! 원본 `_fingerprint`의 `json.dumps(sort_keys=True, separators=(',', ':'),
//! ensure_ascii=False, allow_nan=False)`과 같은 바이트를 만든다.

use crate::Error;
use serde_json::Value;

/// 키를 코드 포인트 순서로 정렬하고 공백 없이 쓴다. 비ASCII는 그대로 둔다.
pub fn dumps(value: &Value) -> Result<String, Error> {
    let mut out = String::new();
    write(value, &mut out)?;
    Ok(out)
}

fn write(value: &Value, out: &mut String) -> Result<(), Error> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&number_text(number)?),
        Value::String(text) => {
            let quoted = serde_json::to_string(text).map_err(|e| Error::Message(e.to_string()))?;
            out.push_str(&quoted);
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index != 0 {
                    out.push(',');
                }
                write(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.iter().enumerate() {
                if index != 0 {
                    out.push(',');
                }
                let quoted =
                    serde_json::to_string(key).map_err(|e| Error::Message(e.to_string()))?;
                out.push_str(&quoted);
                out.push(':');
                write(
                    map.get(*key)
                        .ok_or_else(|| Error::Message("canonical-missing-key".to_string()))?,
                    out,
                )?;
            }
            out.push('}');
        }
    }
    Ok(())
}

/// 정수는 원문 그대로, 실수는 CPython의 최단 왕복 표기를 쓴다.
fn number_text(number: &serde_json::Number) -> Result<String, Error> {
    let raw = number.to_string();
    if !raw.contains(['.', 'e', 'E']) {
        return Ok(raw);
    }
    let float = number
        .as_f64()
        .ok_or_else(|| Error::Message("invalid-number".to_string()))?;
    chart_json_compat::float_text(float)
        .ok_or_else(|| Error::Message("non-finite-number".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sorts_keys_and_keeps_unicode() {
        let value = json!({"b": 1, "a": "삼성", "c": [true, null]});
        assert_eq!(
            dumps(&value).unwrap_or_default(),
            r#"{"a":"삼성","b":1,"c":[true,null]}"#
        );
    }

    #[test]
    fn writes_cpython_floats() {
        for (value, text) in [
            (json!(25.0), "25.0"),
            (json!(1e-5), "1e-05"),
            (json!(1e20), "1e+20"),
            (json!(-0.0), "-0.0"),
            (json!(0.1 + 0.2), "0.30000000000000004"),
        ] {
            assert_eq!(dumps(&value).unwrap_or_default(), text.to_string());
        }
    }

    #[test]
    fn escapes_control_characters() {
        assert_eq!(
            dumps(&json!("yf\"\\\n\u{1}")).unwrap_or_default(),
            r#""yf\"\\\n\u0001""#
        );
    }

    #[test]
    fn keeps_large_integers() {
        assert_eq!(
            dumps(&json!(123456789012345678901234567890_i128)).unwrap_or_default(),
            "123456789012345678901234567890"
        );
    }
}
