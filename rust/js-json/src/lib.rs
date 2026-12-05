//! 화면과 독립 명령이 공유하는 `JSON.stringify` 표기. 저장소의 Python 표기와는 다르다.
#![forbid(unsafe_code)]
use serde_json::Value;

/// 숫자를 문자열로 바꿀 때는 비유한 값도 이름이 있다. JSON 속에서는 `null`이다.
pub fn number_text(n: f64) -> String {
    ryu_js::Buffer::new().format(n).into()
}

/// ECMAScript의 배열 인덱스인 키만 문자열 키보다 먼저, 수치 오름차순으로 열거한다.
fn index(key: &str) -> Option<u32> {
    if key.starts_with('0') && key != "0" || !key.as_bytes().first()?.is_ascii_digit() {
        return None;
    }
    key.parse::<u32>().ok().filter(|n| *n != u32::MAX)
}

/// JS에서 해석한 JSON 값의 표기. 정수 원문을 보존하는 Python 명령 봉투에는 쓰지 않는다.
pub fn stringify(value: &Value) -> String {
    fn quoted(s: &str) -> String {
        // INFALLIBLE: UTF-8 문자열을 메모리의 문자열로 직렬화한다.
        serde_json::to_string(s).expect("JSON 문자열 인용")
    }
    fn put(v: &Value, out: &mut String) {
        match v {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => match n.as_f64().filter(|n| n.is_finite()) {
                Some(n) => out.push_str(ryu_js::Buffer::new().format_finite(n)),
                None => out.push_str("null"),
            },
            Value::String(s) => out.push_str(&quoted(s)),
            Value::Array(a) => {
                out.push('[');
                for (i, item) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    put(item, out);
                }
                out.push(']');
            }
            Value::Object(o) => {
                out.push('{');
                let mut field = |i, k: &String, v: &Value| {
                    if i != 0 {
                        out.push(',');
                    }
                    out.push_str(&quoted(k));
                    out.push(':');
                    put(v, out);
                };
                if o.keys().any(|k| index(k).is_some()) {
                    let mut pairs: Vec<_> = o.iter().collect();
                    pairs.sort_by_key(|(k, _)| index(k).unwrap_or(u32::MAX));
                    for (i, (k, v)) in pairs.into_iter().enumerate() {
                        field(i, k, v);
                    }
                } else {
                    for (i, (k, v)) in o.iter().enumerate() {
                        field(i, k, v);
                    }
                }
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    put(value, &mut out);
    out
}
