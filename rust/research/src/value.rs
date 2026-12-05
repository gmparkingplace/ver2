use crate::{Error, Result};
use serde_json::{Number, Value};

/// Python JSON의 비표준 비유한 수를 숫자로 보존한다. 문자열 안은 치환하지 않는다.
pub fn parse(text: &str) -> Result<Value> {
    let mut output = String::new();
    let mut quoted = false;
    let mut escaped = false;
    let mut at = 0;
    while at < text.len() {
        let tail = &text[at..];
        let c = tail
            .chars()
            .next()
            .ok_or_else(|| Error::json("Expecting value"))?;
        if !quoted
            && let Some(token) = ["-Infinity", "Infinity", "NaN"]
                .into_iter()
                .find(|t| tail.starts_with(t))
        {
            output.push_str(&format!("{{\"\u{e000}research-number\":\"{token}\"}}"));
            at += token.len();
            continue;
        }
        output.push(c);
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
        } else if c == '"' {
            quoted = true;
        }
        at += c.len_utf8();
    }
    fn restore(v: &mut Value) {
        if let Some(s) = v
            .as_object()
            .filter(|m| m.len() == 1)
            .and_then(|m| m.get("\u{e000}research-number"))
            .and_then(Value::as_str)
        {
            let _ = s; // 비유한 수는 충돌 없는 전용 객체 표현으로 유지한다.
        } else {
            match v {
                Value::Array(a) => a.iter_mut().for_each(restore),
                Value::Object(m) => m.values_mut().for_each(restore),
                _ => {}
            }
        }
    }
    let mut v = serde_json::from_str(&output).map_err(|e| {
        let msg=if e.to_string().starts_with("EOF while parsing an object") {let pos=text.chars().count();let line=text.lines().count().max(1);let column=text.rsplit('\n').next().unwrap_or("").chars().count()+1;format!("Expecting property name enclosed in double quotes: line {line} column {column} (char {pos})")}else{e.to_string()};Error::json(&msg)
    })?;
    restore(&mut v);
    Ok(v)
}

fn special(v: &Value) -> Option<&str> {
    v.as_object()
        .filter(|m| m.len() == 1)
        .and_then(|m| m.get("\u{e000}research-number"))
        .and_then(Value::as_str)
}
pub fn dumps(v: &Value) -> Result<String> {
    if let Some(s) = special(v) {
        return Ok(s.into());
    }
    match v {
        Value::Number(n) if ["NaN", "Infinity", "-Infinity"].contains(&n.as_str()) => {
            Ok(n.as_str().to_owned())
        }
        Value::Array(a) => Ok(format!(
            "[{}]",
            a.iter().map(dumps).collect::<Result<Vec<_>>>()?.join(", ")
        )),
        Value::Object(m) => Ok(format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| Ok(format!(
                    "{}: {}",
                    serde_json::to_string(k).map_err(|e| Error::json(&e.to_string()))?,
                    dumps(v)?
                )))
                .collect::<Result<Vec<_>>>()?
                .join(", ")
        )),
        _ => chart_json_compat::dumps(v, chart_json_compat::Layout::Body)
            .map_err(|e| Error::json(&e.to_string())),
    }
}
pub(crate) fn num(v: &Value) -> Result<f64> {
    if let Some(s) = special(v) {
        return Ok(match s {
            "NaN" => f64::NAN,
            "-Infinity" => f64::NEG_INFINITY,
            _ => f64::INFINITY,
        });
    }
    if let Value::Number(n) = v {
        return match n.as_str() {
            "NaN" => Ok(f64::NAN),
            "Infinity" => Ok(f64::INFINITY),
            "-Infinity" => Ok(f64::NEG_INFINITY),
            s => s
                .parse()
                .map_err(|_| Error::new("OverflowError", "int too large to convert to float")),
        };
    }
    if let Value::Bool(b) = v {
        return Ok(if *b { 1.0 } else { 0.0 });
    }
    Err(Error::new(
        "TypeError",
        format!("must be real number, not {}", type_name(v)),
    ))
}
pub(crate) fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::String(_) => "str",
        Value::Bool(_) => "bool",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
        Value::Number(n)
            if n.as_str().contains(['.', 'e', 'E'])
                || n.as_str().contains("Infinity")
                || n.as_str() == "NaN" =>
        {
            "float"
        }
        Value::Number(_) => "int",
    }
}
pub(crate) fn float(n: f64) -> Value {
    if n.is_finite() {
        Value::Number(Number::from_string_unchecked(
            chart_json_compat::float_text(n).unwrap_or_else(|| "0.0".into()),
        ))
    } else {
        serde_json::json!({"\u{e000}research-number":if n.is_nan() {"NaN"} else if n.is_sign_negative() {"-Infinity"} else {"Infinity"}})
    }
}
/// CPython round의 십진 반올림: float의 정확한 십진 전개를 표준 서식기로 반올림한다.
pub(crate) fn round(n: f64, digits: usize) -> Value {
    if !n.is_finite() {
        return float(n);
    }
    float(format!("{n:.digits$}").parse().unwrap_or(n))
}
pub(crate) fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
        Value::Number(_) => num(v).is_ok_and(|n| n != 0.0),
    }
}
pub(crate) fn get<'a>(v: &'a Value, key: &str) -> Result<&'a Value> {
    v.get(key)
        .ok_or_else(|| Error::new("KeyError", format!("'{key}'")))
}
pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
pub(crate) fn arr(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().ok_or_else(|| {
        Error::new(
            "TypeError",
            format!("'{}' object is not iterable", type_name(v)),
        )
    })
}
pub(crate) fn sum(rows: &[Value]) -> Result<Value> {
    if rows.iter().all(|v| {
        v.as_number().is_some_and(|n| {
            !n.as_str().contains(['.', 'e', 'E'])
                && !n.as_str().contains("Infinity")
                && n.as_str() != "NaN"
        })
    }) {
        // 임의 정밀 정수는 십진 자릿수 덧셈으로 보존한다.
        let mut pos = vec![0u8];
        let mut neg = vec![0u8];
        for v in rows {
            let s = v.as_number().map(Number::as_str).unwrap_or("0");
            let (target, s) = if let Some(s) = s.strip_prefix('-') {
                (&mut neg, s)
            } else {
                (&mut pos, s)
            };
            let mut carry = 0;
            for (i, b) in s.bytes().rev().enumerate() {
                if i >= target.len() {
                    target.push(0);
                }
                let n = target[i] + b - b'0' + carry;
                target[i] = n % 10;
                carry = n / 10;
            }
            let mut i = s.len();
            while carry > 0 {
                if i >= target.len() {
                    target.push(0);
                }
                let n = target[i] + carry;
                target[i] = n % 10;
                carry = n / 10;
                i += 1;
            }
        }
        while pos.len() > 1 && pos.last() == Some(&0) {
            pos.pop();
        }
        while neg.len() > 1 && neg.last() == Some(&0) {
            neg.pop();
        }
        let negative = pos.len() < neg.len()
            || (pos.len() == neg.len() && pos.iter().rev().cmp(neg.iter().rev()).is_lt());
        let (mut large, small) = if negative { (neg, pos) } else { (pos, neg) };
        let mut borrow = 0i16;
        for (i, d) in large.iter_mut().enumerate() {
            let mut n = *d as i16 - small.get(i).copied().unwrap_or(0) as i16 - borrow;
            borrow = if n < 0 { 1 } else { 0 };
            if n < 0 {
                n += 10;
            }
            *d = n as u8;
        }
        while large.len() > 1 && large.last() == Some(&0) {
            large.pop();
        }
        let s: String = large.iter().rev().map(|d| (b'0' + d) as char).collect();
        return Ok(Value::Number(Number::from_string_unchecked(format!(
            "{}{s}",
            if negative && s != "0" { "-" } else { "" }
        ))));
    }
    // CPython 3.12 이상 sum의 보상 합산.
    let mut hi = 0.0;
    let mut lo = 0.0;
    for v in rows {
        if !v.is_number() && special(v).is_none() && !v.is_boolean() {
            return Err(Error::new(
                "TypeError",
                format!(
                    "unsupported operand type(s) for +: 'int' and '{}'",
                    type_name(v)
                ),
            ));
        }
        let x = num(v)?;
        let t = hi + x;
        lo += if hi.abs() >= x.abs() {
            (hi - t) + x
        } else {
            (x - t) + hi
        };
        hi = t;
    }
    Ok(float(if lo != 0.0 && lo.is_finite() {
        hi + lo
    } else {
        hi
    }))
}
pub(crate) fn subtract(a: &Value, b: &Value) -> Result<Value> {
    if !a.is_number() || !b.is_number() {
        return Err(Error::new(
            "TypeError",
            format!(
                "unsupported operand type(s) for -: '{}' and '{}'",
                type_name(a),
                type_name(b)
            ),
        ));
    }
    if type_name(a) == "int" && type_name(b) == "int" {
        let mut s = b.as_number().map(Number::as_str).unwrap_or("0").to_owned();
        s = if let Some(t) = s.strip_prefix('-') {
            t.to_owned()
        } else {
            format!("-{s}")
        };
        sum(&[a.clone(), Value::Number(Number::from_string_unchecked(s))])
    } else {
        Ok(float(num(a)? - num(b)?))
    }
}
