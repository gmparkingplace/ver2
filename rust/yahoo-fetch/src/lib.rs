//! Yahoo 공개 chart 조회와 명시 입력만 받는 순수 변환 계약.
#![forbid(unsafe_code)]
mod aggregate;
mod cache;
pub use cache::{cached_lookup, snapshot_key};
mod pipeline;
mod summary;
mod transport;
pub use aggregate::{to_intraday, to_monthly, to_weekly};
pub use pipeline::{annotate, build_frame, intraday_status, market_context, trim_first_session};
pub use transport::{Attempt, Client, ClientOptions, FetchResponse};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, Clone, Serialize)]
pub struct Error {
    pub code: String,
    pub message: String,
    pub status: Option<u16>,
    pub retry_after_seconds: Option<u64>,
}
impl Error {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            status: None,
            retry_after_seconds: None,
        }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timeframe {
    D,
    W,
    M,
    M5,
    M15,
    M30,
    H1,
    H2,
    H4,
}
impl Timeframe {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "D" => Ok(Self::D),
            "W" => Ok(Self::W),
            "M" => Ok(Self::M),
            "M5" => Ok(Self::M5),
            "M15" => Ok(Self::M15),
            "M30" => Ok(Self::M30),
            "H1" => Ok(Self::H1),
            "H2" => Ok(Self::H2),
            "H4" => Ok(Self::H4),
            _ => Err(Error::new("timeframe", "unsupported-timeframe")),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::D => "D",
            Self::W => "W",
            Self::M => "M",
            Self::M5 => "M5",
            Self::M15 => "M15",
            Self::M30 => "M30",
            Self::H1 => "H1",
            Self::H2 => "H2",
            Self::H4 => "H4",
        }
    }
    pub fn minutes(self) -> Option<i64> {
        match self {
            Self::M5 => Some(5),
            Self::M15 => Some(15),
            Self::M30 => Some(30),
            Self::H1 => Some(60),
            Self::H2 => Some(120),
            Self::H4 => Some(240),
            _ => None,
        }
    }
    pub fn spec(self) -> (&'static str, &'static str) {
        match self {
            Self::D | Self::W | Self::M => ("1d", "3y"),
            Self::M5 => ("5m", "60d"),
            Self::M15 => ("15m", "60d"),
            Self::M30 => ("30m", "60d"),
            _ => ("60m", "6mo"),
        }
    }
    pub fn tail(self) -> usize {
        match self {
            Self::M5 | Self::M15 | Self::M30 => 800,
            Self::H1 => 600,
            Self::H2 => 400,
            Self::H4 => 260,
            _ => usize::MAX,
        }
    }
}
pub fn normalize_symbol(raw: &str) -> Result<String> {
    let code = chart_market_universe::norm_code(raw);
    if code.is_empty() {
        return Err(Error::new("symbol", "종목 코드 없음"));
    }
    // 경로 인코딩은 URL 라이브러리가 담당한다. 제어문자는 보내지 않는다.
    if code.chars().any(char::is_control) {
        return Err(Error::new("symbol", "종목 코드 제어문자"));
    }
    Ok(code)
}
pub fn timezone(symbol: &str) -> &'static str {
    chart_market_universe::market_of(symbol).0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bar {
    pub t: Value,
    #[serde(default = "nan", deserialize_with = "nullable")]
    pub open: f64,
    #[serde(default = "nan", deserialize_with = "nullable")]
    pub high: f64,
    #[serde(default = "nan", deserialize_with = "nullable")]
    pub low: f64,
    #[serde(default = "nan", deserialize_with = "nullable")]
    pub close: f64,
    #[serde(default = "nan", deserialize_with = "nullable")]
    pub volume: f64,
}
fn nan() -> f64 {
    f64::NAN
}
fn nullable<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(d)?.unwrap_or(f64::NAN))
}
#[derive(Debug, Clone, Serialize)]
pub struct SourceBar {
    pub timestamp: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub adj_close: f64,
    pub adj_factor: f64,
    pub dividends: f64,
    pub split: f64,
}
#[derive(Debug, Clone, Serialize)]
pub struct ParsedChart {
    pub timezone: String,
    pub bars: Vec<SourceBar>,
    pub factor_known: bool,
    pub reordered: bool,
    pub duplicate_timestamps: usize,
}
fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}
fn array_number(v: &Value, key: &str, i: usize) -> f64 {
    number(&v[key][i])
}

/// `yfinance.utils.parse_quotes`와 `fetch_snapshot.to_adjusted`의 수치 순서를 재현한다.
/// 중복은 숨기지 않고 유지해 품질 단계가 거부한다. 결측은 NaN으로 유지하며 JSON에서는 null이다.
pub fn parse_chart(bytes: &[u8], symbol: &str) -> Result<ParsedChart> {
    if bytes.is_empty() {
        return Err(Error::new("empty-body", "야후 빈 응답"));
    }
    let root: Value = serde_json::from_slice(bytes)
        .map_err(|e| Error::new("json", format!("야후 JSON 오류: {e}")))?;
    if !root["chart"]["error"].is_null() {
        return Err(Error::new("provider", root["chart"]["error"].to_string()));
    }
    let chart = root
        .pointer("/chart/result/0")
        .filter(|v| v.is_object())
        .ok_or_else(|| Error::new("no-data", format!("조회 결과 없음: {symbol}")))?;
    let ts = chart["timestamp"]
        .as_array()
        .ok_or_else(|| Error::new("timestamps", "야후 timestamp 배열 없음"))?;
    if ts.is_empty() {
        return Err(Error::new("no-data", format!("조회 결과 없음: {symbol}")));
    }
    let quote = chart
        .pointer("/indicators/quote/0")
        .filter(|v| v.is_object())
        .ok_or_else(|| Error::new("quote", "야후 quote 없음"))?;
    for key in ["open", "high", "low", "close", "volume"] {
        if quote[key].as_array().is_none_or(|v| v.len() != ts.len()) {
            return Err(Error::new(
                "array-length",
                format!("야후 {key} 길이 불일치"),
            ));
        }
    }
    let adj = chart.pointer("/indicators/adjclose/0/adjclose");
    if adj.is_some_and(|v| v.as_array().is_none_or(|a| a.len() != ts.len())) {
        return Err(Error::new("array-length", "야후 adjclose 길이 불일치"));
    }
    let tz = timezone(symbol).to_string();
    let zone: Tz = tz
        .parse()
        .map_err(|_| Error::new("timezone", "야후 시간대 오류"))?;
    let mut bars = Vec::with_capacity(ts.len());
    for (i, stamp) in ts.iter().enumerate() {
        let stamp = stamp
            .as_i64()
            .ok_or_else(|| Error::new("timestamp", "야후 비정상 시각"))?;
        let at = DateTime::from_timestamp(stamp, 0)
            .filter(|v| (1900..=2200).contains(&v.with_timezone(&zone).date_naive().year()))
            .ok_or_else(|| Error::new("timestamp", "야후 비정상 시각"))?;
        let close = array_number(quote, "close", i);
        let ac = adj.map_or(close, |a| number(&a[i]));
        let f = if close == 0.0 { 1.0 } else { ac / close };
        let f = if f.is_nan() { 1.0 } else { f };
        let day = at.with_timezone(&zone).date_naive();
        let mut dividend = 0.0;
        let mut split = 0.0;
        for (key, value) in [("dividends", &mut dividend), ("splits", &mut split)] {
            if let Some(events) = chart["events"][key].as_object() {
                for event in events.values() {
                    let same = event["date"]
                        .as_i64()
                        .and_then(|t| DateTime::from_timestamp(t, 0))
                        .is_some_and(|t| t.with_timezone(&zone).date_naive() == day);
                    if same {
                        *value += if key == "dividends" {
                            number(&event["amount"])
                        } else {
                            number(&event["numerator"]) / number(&event["denominator"])
                        };
                    }
                }
            }
        }
        bars.push(SourceBar {
            timestamp: stamp,
            open: array_number(quote, "open", i) * f,
            high: array_number(quote, "high", i) * f,
            low: array_number(quote, "low", i) * f,
            close: ac,
            volume: array_number(quote, "volume", i),
            adj_close: ac,
            adj_factor: f,
            dividends: dividend,
            split,
        });
    }
    let reordered = bars.windows(2).any(|p| p[0].timestamp > p[1].timestamp);
    bars.sort_by_key(|b| b.timestamp);
    let duplicate_timestamps = bars
        .windows(2)
        .filter(|p| p[0].timestamp == p[1].timestamp)
        .count();
    let factor_known = adj.is_some() && bars.last().is_some_and(|b| b.adj_close > 0.0);
    Ok(ParsedChart {
        timezone: tz,
        bars,
        factor_known,
        reordered,
        duplicate_timestamps,
    })
}
use chrono::Datelike;

pub fn daily_bars(chart: &ParsedChart) -> Result<Vec<Bar>> {
    let zone: Tz = chart
        .timezone
        .parse()
        .map_err(|_| Error::new("timezone", "시간대 오류"))?;
    chart
        .bars
        .iter()
        .map(|b| {
            let at = DateTime::from_timestamp(b.timestamp, 0)
                .ok_or_else(|| Error::new("timestamp", "야후 비정상 시각"))?;
            Ok(Bar {
                t: json!(at.with_timezone(&zone).date_naive().to_string()),
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: b.volume,
            })
        })
        .collect()
}
pub fn source_bars(chart: &ParsedChart) -> Vec<Bar> {
    chart
        .bars
        .iter()
        .map(|b| Bar {
            t: json!(b.timestamp),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
        })
        .collect()
}
fn round(n: f64, digits: usize) -> f64 {
    format!("{n:.digits$}").parse().unwrap_or(n)
}
fn compare_time(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        (Value::Number(a), Value::Number(b)) => a.as_f64()?.partial_cmp(&b.as_f64()?),
        _ => None,
    }
}
/// 원본과 같이 마지막 오류 다음 연속 구간만 남긴다. 마지막 봉 오류는 정상 이력으로 덮지 않는다.
pub fn latest_valid_segment(bars: &[Bar], minimum: usize) -> Result<(Vec<Bar>, Vec<Value>)> {
    if bars
        .windows(2)
        .any(|p| compare_time(&p[0].t, &p[1].t) != Some(std::cmp::Ordering::Less))
    {
        return Err(Error::new(
            "quality",
            "야후 봉 날짜 오류 · 조회 자료 확인 필요",
        ));
    }
    let invalid: Vec<usize> = bars
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let n = [b.open, b.high, b.low, b.close, b.volume];
            let o = round(b.open, 4);
            let h = round(b.high, 4);
            let l = round(b.low, 4);
            let c = round(b.close, 4);
            (!n.iter().all(|v| v.is_finite())
                || o.min(h).min(l).min(c) <= 0.0
                || b.volume < 0.0
                || h < o.max(l).max(c)
                || l > o.min(h).min(c))
            .then_some(i)
        })
        .collect();
    let Some(&last) = invalid.last() else {
        return Ok((bars.to_vec(), vec![]));
    };
    let start = last + 1;
    if bars.len() - start < minimum {
        return Err(Error::new(
            "quality",
            "야후 봉 자료 오류 · 오류 이후 정상 자료 부족",
        ));
    }
    let warning = json!({"code":"invalid-yahoo-bars", "count":invalid.len(), "invalidTimes":invalid.iter().map(|i| bars[*i].t.clone()).collect::<Vec<_>>(), "excludedHistoryBars":start, "analysisFrom":bars[start].t});
    Ok((bars[start..].to_vec(), vec![warning]))
}

/// 기존 지표 계산기를 재사용하되 숫자 분봉 라벨과 조회 표식만 복원한다.
pub fn indicator_frame(bars: &[Bar]) -> Value {
    let input: Vec<_> = bars
        .iter()
        .map(|b| chart_entry_core::Bar {
            time: b
                .t
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| b.t.to_string()),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
        })
        .collect();
    let mut out = chart_entry_core::producer::produce(&input);
    fn restore(v: &mut Value, bars: &[Bar]) {
        match v {
            Value::Object(map) => {
                if let Some(Value::String(t)) = map.get("time") {
                    if let Some(b) = bars.iter().find(|b| {
                        b.t.as_str() == Some(t.as_str())
                            || b.t.as_i64().is_some_and(|n| t.parse::<i64>() == Ok(n))
                    }) {
                        map.insert("time".into(), b.t.clone());
                    }
                }
                if map.contains_key("side") {
                    map.insert("info".into(), json!("서버 조회 신호 (원장 없음)"));
                }
                for child in map.values_mut() {
                    restore(child, bars);
                }
            }
            Value::Array(a) => {
                for child in a {
                    restore(child, bars);
                }
            }
            _ => {}
        }
    }
    restore(&mut out, bars);
    summary::append(&mut out, bars);
    out
}

/// 세션·확정 계산은 기존 달력 crate에 위임한다. 원본 fetchedAt가 확정 기준 이후여야 한다.
pub fn judgment_metadata(
    out: &Value,
    symbol: &str,
    tf: Timeframe,
    now: DateTime<Utc>,
) -> Result<Value> {
    Ok(chart_market_calendar::judgment_metadata(
        out,
        symbol,
        timezone(symbol),
        tf.as_str(),
        now,
        None,
    ))
}
