use crate::{bad, Result};
use chart_market_store::revision;
use chart_market_universe::{decimal, is_coin};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};

pub const FAMILIES: [&str; 4] = ["horizontal", "flag", "triangle", "structure"];
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Features(u8);
impl Features {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut bits = 0;
        for s in raw.split(',') {
            let i = FAMILIES.iter().position(|&f| f == s)?;
            if bits & (1 << i) != 0 {
                return None;
            }
            bits |= 1 << i;
        }
        Some(Self(bits))
    }
    pub fn any(self) -> bool {
        self.0 != 0
    }
    pub fn enabled(self, s: &str) -> bool {
        FAMILIES
            .iter()
            .position(|&f| f == s)
            .is_some_and(|i| self.0 & (1 << i) != 0)
    }
}
pub fn valid_timeframe(s: &str) -> bool {
    matches!(s, "D" | "M5" | "M15" | "M30" | "H1" | "H2" | "H4")
}
pub fn supported(symbol: &str, tf: &str, family: &str) -> bool {
    !symbol.starts_with('^')
        && valid_timeframe(tf)
        && (!is_coin(symbol) || matches!(family, "flag" | "triangle" | "structure"))
}
pub fn settings(value: Option<&Value>) -> Result<Value> {
    let mut out = json!({"support":null,"resistance":null});
    if let Some(v) = value.filter(|v| !v.is_null()) {
        let input = v.as_object().ok_or_else(bad)?;
        if input.keys().any(|k| k != "support" && k != "resistance") {
            return Err(bad());
        }
        for key in ["support", "resistance"] {
            if let Some(v) = v.get(key).filter(|v| !v.is_null()) {
                let f = v
                    .as_f64()
                    .filter(|x| x.is_finite() && *x > 0.0)
                    .ok_or_else(bad)?;
                out[key] = Value::from(f);
            }
        }
    }
    if out["support"]
        .as_f64()
        .zip(out["resistance"].as_f64())
        .is_some_and(|(a, b)| a >= b)
    {
        return Err(bad());
    }
    Ok(out)
}
pub fn settings_key(symbol: &str, tf: &str) -> String {
    if tf == "D" {
        format!("pattern-levels|{symbol}")
    } else {
        format!("pattern-levels|{symbol}|{tf}")
    }
}
pub fn result_key(symbol: &str, levels: &Value, family: &str, tf: &str) -> Result<String> {
    if !valid_timeframe(tf) || !FAMILIES.contains(&family) {
        return Err(bad());
    }
    let version = if family == "horizontal" {
        1
    } else if tf == "H4" {
        3
    } else {
        2
    };
    let mut s = format!(
        "{family}|{symbol}|{tf}|{family}-{}-v{version}",
        tf.to_ascii_lowercase()
    );
    if family == "horizontal" {
        s.push('|');
        s.push_str(&revision(&settings(Some(levels))?)?[..16]);
    }
    Ok(s)
}
pub fn iso(stamp: DateTime<Utc>) -> String {
    let format = if stamp.timestamp_subsec_micros() == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    stamp.to_rfc3339_opts(format, false)
}
pub fn cursor(s: &str) -> Result<i64> {
    let s = s.trim();
    // int('-0')도 원본에서 허용한다. 음수와 64비트 밖 정수는 조회할 수 없다.
    let (negative, s) = if let Some(n) = s.strip_prefix('-') {
        (true, n)
    } else {
        (false, s.strip_prefix('+').unwrap_or(s))
    };
    if s.is_empty() || s.starts_with('_') || s.ends_with('_') || s.contains("__") {
        return Err(bad());
    }
    let mut n = 0_i64;
    for c in s.chars().filter(|&c| c != '_') {
        let d = decimal(c).ok_or_else(bad)? as i64;
        n = n
            .checked_mul(10)
            .and_then(|n| n.checked_add(d))
            .ok_or_else(bad)?;
    }
    if negative && n != 0 {
        Err(bad())
    } else {
        Ok(n)
    }
}
