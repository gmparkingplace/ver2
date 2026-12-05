//! 파일·DB·네트워크·벽시계에 접근하지 않는 원본 순수 계산.
//! 비유한수는 JSON 수송에서 `{"__float__":"NaN|Infinity|-Infinity"}`로 보존한다.
pub mod commentary;
pub mod journal;
pub mod portfolio;
pub mod trades;

use serde_json::{json, Value};

pub type Result<T> = std::result::Result<T, String>;

/// CPython `round(float, ndigits)`와 같이 원래 이진수의 십진 자리를 반올림한다.
pub fn round(value: f64, digits: usize) -> f64 {
    if value.is_finite() {
        format!("{value:.digits$}").parse().unwrap_or(value)
    } else {
        value
    }
}

/// JSON으로 표현할 수 없는 IEEE 값을 손실 없는 명시적 태그로 운반한다.
pub fn number(value: f64) -> Value {
    if value.is_finite() {
        Value::from(value)
    } else {
        json!({"__float__": if value.is_nan() {"NaN"} else if value.is_sign_positive() {"Infinity"} else {"-Infinity"}})
    }
}

pub fn float(value: &Value) -> Result<f64> {
    match value {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| "OverflowError: int too large to convert to float".into()),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => match s.trim().to_lowercase().as_str() {
            "nan" | "+nan" | "-nan" => Ok(f64::NAN),
            "inf" | "+inf" | "infinity" | "+infinity" => Ok(f64::INFINITY),
            "-inf" | "-infinity" => Ok(f64::NEG_INFINITY),
            _ => s.trim().parse().map_err(|_| {
                format!(
                    "ValueError: could not convert string to float: {}",
                    repr(value)
                )
            }),
        },
        Value::Object(m) if m.len() == 1 && m.contains_key("__float__") => {
            match m["__float__"].as_str() {
                Some("NaN") => Ok(f64::NAN),
                Some("Infinity") => Ok(f64::INFINITY),
                Some("-Infinity") => Ok(f64::NEG_INFINITY),
                _ => Err("ValueError: 비유한수 태그가 잘못되었습니다".into()),
            }
        }
        _ => Err(format!(
            "TypeError: float() argument must be a string or a real number, not '{}'",
            match value {
                Value::Null => "NoneType",
                Value::Array(_) => "list",
                _ => "dict",
            }
        )),
    }
}

pub(crate) fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value> {
    value.get(key).ok_or_else(|| format!("KeyError: '{key}'"))
}
pub(crate) fn array(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "TypeError: 배열이 필요합니다".into())
}
pub(crate) fn div(a: f64, b: f64) -> Result<f64> {
    if b == 0.0 {
        Err("ZeroDivisionError: division by zero".into())
    } else {
        Ok(a / b)
    }
}
pub(crate) fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::String(v) => !v.is_empty(),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) if !v.contains_key("__float__") => !v.is_empty(),
        _ => float(v).is_ok_and(|x| x != 0.0),
    }
}
/// Python `str`에 필요한 None·불리언·부동소수 표기. 원장 해설에서 사용한다.
pub fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => chart_json_compat::dumps(v, chart_json_compat::Layout::Body)
            .unwrap_or_else(|_| n.to_string()),
        Value::Object(m) if m.contains_key("__float__") => match m["__float__"].as_str() {
            Some("NaN") => "nan",
            Some("Infinity") => "inf",
            _ => "-inf",
        }
        .into(),
        _ => repr(v),
    }
}
pub fn repr(v: &Value) -> String {
    match v {
        Value::String(s) => {
            let quote = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut out = String::from(quote);
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c == quote => {
                        out.push('\\');
                        out.push(c)
                    }
                    c => out.push(c),
                }
            }
            out.push(quote);
            out
        }
        Value::Array(a) => format!("[{}]", a.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(m) if !m.contains_key("__float__") => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| format!("{}: {}", repr(&Value::String(k.clone())), repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => text(v),
    }
}

/// 합성 자료 명령과 임베딩 호출이 공유하는 결정적 진입점.
pub fn calculate(request: &Value) -> Result<Value> {
    let op = field(request, "op")?.as_str().unwrap_or("");
    match op {
        "build_sized" | "build" => {
            if let Some(opts) = request.get("options").and_then(Value::as_object) {
                for key in opts.keys() {
                    let accepted = [
                        "initial_capital",
                        "commission_bps",
                        "sell_tax_bps",
                        "slippage_bps",
                        "include_fees",
                    ];
                    if op == "build" && !accepted.contains(&key.as_str()) {
                        return Err(format!(
                            "TypeError: build() got an unexpected keyword argument '{key}'"
                        ));
                    }
                }
            }
            trades::build(
                array(field(request, "rows")?)?,
                field(request, "sig_col")?.as_str().unwrap_or("sig"),
                &trades::Options::from_value(request.get("options").unwrap_or(&Value::Null))?,
                op == "build_sized",
            )
        }
        "backtest" => trades::backtest(field(request, "frame")?),
        "journal" => journal::build(field(request, "input")?),
        "portfolio" => portfolio::evaluate(
            field(request, "series")?,
            field(request, "strategy")?.as_str().unwrap_or("A"),
        ),
        "template" => Ok(Value::String(commentary::template(field(
            request, "event",
        )?)?)),
        "fmt_ind" => Ok(Value::String(commentary::fmt_ind(field(
            request,
            "indicators",
        )?)?)),
        "round" => Ok(number(round(
            float(field(request, "value")?)?,
            field(request, "digits")?.as_u64().unwrap_or(0) as usize,
        ))),
        "produce_backtest" => {
            let bars = chart_entry_core::checked_bars(field(request, "bars")?)?;
            let mut frame = chart_entry_core::producer::produce(&bars);
            frame["symbol"] = field(request, "symbol")?.clone();
            frame["name"] = field(request, "name")?.clone();
            trades::backtest(&frame)
        }
        _ => Err(format!("ValueError: 알 수 없는 계산 {op}")),
    }
}
