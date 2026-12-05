use crate::numeric;
use chart_entry_core::{checked_bars, Bar};
use serde_json::Value;
use std::collections::BTreeMap;

pub type Series = BTreeMap<String, Vec<Bar>>;

/// 기존 일봉 검증기로 날짜의 실재 여부와 형식을 함께 확인한다.
pub fn as_of(req: &Value) -> Result<&str, String> {
    let date = req["asOf"].as_str().ok_or("asOf 날짜가 필요합니다.")?;
    let probe = serde_json::json!([{
        "time":date,"open":1,"high":1,"low":1,"close":1,"volume":0
    }]);
    checked_bars(&probe).map_err(|_| "asOf는 유효한 YYYY-MM-DD 날짜여야 합니다.".to_owned())?;
    Ok(date)
}

pub fn parse(req: &Value, as_of: &str) -> Result<Series, String> {
    let obj = req["bars"]
        .as_object()
        .ok_or("bars는 심볼별 일봉 객체여야 합니다.")?;
    let mut out = BTreeMap::new();
    for (symbol, value) in obj {
        let symbol = canonical_symbol(symbol)?;
        if out.contains_key(&symbol) {
            return Err(format!("{symbol}: bars의 중복 심볼은 허용하지 않습니다."));
        }
        let bars = checked_bars(value).map_err(|e| format!("{symbol}: {e}"))?;
        if bars.iter().any(|b| b.time.as_str() > as_of) {
            return Err(format!(
                "{symbol}: asOf 이후의 미래 일봉은 허용하지 않습니다."
            ));
        }
        out.insert(symbol, bars);
    }
    Ok(out)
}

/// 심볼은 1~24자이며 공백 없이 영문 대소문자·숫자와 `.`, `-`, `^`, `_`만 쓴다.
pub fn symbol_check(symbol: &str) -> Result<(), String> {
    let length = symbol.chars().count();
    if length == 0 {
        return Err("심볼은 빈 문자열일 수 없습니다.".into());
    }
    if length > 24 {
        return Err(format!("{symbol}: 심볼은 24자 이하여야 합니다."));
    }
    if symbol.chars().any(char::is_whitespace) {
        return Err(format!("{symbol}: 심볼에는 공백을 넣을 수 없습니다."));
    }
    if !symbol
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'^' | b'_'))
    {
        return Err(format!(
            "{symbol}: 심볼에는 영문 대소문자·숫자·'.'·'-'·'^'·'_'만 쓸 수 있습니다."
        ));
    }
    Ok(())
}

/// 미국 종목 심볼의 대소문자 표기를 한 식별자로 취급한다.
pub fn canonical_symbol(symbol: &str) -> Result<String, String> {
    symbol_check(symbol)?;
    Ok(symbol.to_ascii_uppercase())
}

pub fn required_symbol(req: &Value, key: &str) -> Result<String, String> {
    let symbol = req[key]
        .as_str()
        .ok_or_else(|| format!("{key} 심볼이 필요합니다."))?;
    canonical_symbol(symbol)
}

pub fn index(bars: &[Bar], date: &str) -> Result<usize, &'static str> {
    if bars.is_empty() {
        return Err("no-bars");
    }
    bars.binary_search_by(|b| b.time.as_str().cmp(date))
        .map_err(|_| "date-missing")
}

/// 검증된 종가의 이동평균과 마지막 값을 반올림 없이 비교한다.
pub fn above_ma(bars: &[Bar], t: usize, window: usize) -> Option<bool> {
    if window == 0 {
        return None;
    }
    let end = t.checked_add(1)?;
    let slice = bars.get(end.checked_sub(window)?..end)?;
    Some(numeric::above_mean(
        slice.iter().map(|b| b.close),
        slice.last()?.close,
        window,
    ))
}

/// 출력만 소수 네 자리로 반올림하며 음의 영은 영으로 고정한다.
pub fn rounded(value: f64) -> f64 {
    let n = if value.abs() <= f64::MAX / 10_000.0 {
        (value * 10_000.0).round() / 10_000.0
    } else {
        value
    };
    if n == 0.0 {
        0.0
    } else {
        n
    }
}
