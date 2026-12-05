//! Python 기본 allow_nan=True 전송. 유한 값은 기존 공통 직렬화기를 재사용한다.
use chart_json_compat::{dumps, Layout};
use serde_json::Value;
/// Python 확장 숫자를 임의 정밀도 숫자로 유지한다. 문자열 토큰·키는 바꾸지 않는다.
pub fn parse_python_json(text: &str) -> serde_json::Result<Value> {
    // 입력에 없는 표식을 택하므로 사용자 문자열과 충돌하지 않는다.
    let mut marker = "__aux_number_".to_string();
    while text.contains(&marker) {
        marker.push('_');
    }
    let mut out = String::new();
    let mut i = 0;
    let b = text.as_bytes();
    let mut quoted = false;
    let mut escaped = false;
    while i < b.len() {
        let c = text[i..].chars().next().unwrap_or('\0');
        if quoted {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            i += c.len_utf8();
            continue;
        }
        if c == '"' {
            quoted = true;
            out.push(c);
            i += 1;
            continue;
        }
        let mut matched = false;
        for token in ["NaN", "Infinity", "-Infinity"] {
            if text[i..].starts_with(token) {
                out.push_str(&format!("\"{marker}{token}\""));
                i += token.len();
                matched = true;
                break;
            }
        }
        if !matched {
            out.push(c);
            i += c.len_utf8();
        }
    }
    fn restore(v: &mut Value, marker: &str) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(|v| restore(v, marker)),
            Value::Object(m) => m.values_mut().for_each(|v| restore(v, marker)),
            Value::String(s) => {
                for token in ["NaN", "Infinity", "-Infinity"] {
                    if s == &format!("{marker}{token}") {
                        *v = serde_json::json!({"__aux_nonfinite_number__":token});
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    let mut value: Value = serde_json::from_str(&out)?;
    restore(&mut value, &marker);
    Ok(value)
}
pub fn response_bytes(value: &Value) -> serde_json::Result<Vec<u8>> {
    fn write(v: &Value, out: &mut String) -> serde_json::Result<()> {
        match v {
            Value::Object(m)
                if m.len() == 1
                    && m.get("__aux_nonfinite_number__")
                        .and_then(Value::as_str)
                        .is_some_and(|s| matches!(s, "NaN" | "Infinity" | "-Infinity")) =>
            {
                out.push_str(m["__aux_nonfinite_number__"].as_str().unwrap_or("NaN"))
            }
            Value::Array(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write(v, out)?;
                }
                out.push(']');
            }
            Value::Object(m) => {
                out.push('{');
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&dumps(&Value::String(k.clone()), Layout::Body)?);
                    out.push_str(": ");
                    write(v, out)?;
                }
                out.push('}');
            }
            _ => out.push_str(&dumps(v, Layout::Body)?),
        }
        Ok(())
    }
    let mut out = String::new();
    write(value, &mut out)?;
    Ok(out.into_bytes())
}
