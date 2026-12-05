//! `volume-profile.js`의 `VolumeProfile.build(candles, index)`와 `chartctl.py`
//! `run_vp`의 조회 후 index→payload 계산 계약을 옮긴 순수 라이브러리다.
//!
//! 이 크레이트는 네트워크·파일 탐색·Node/Python/JS 실행을 하지 않는다. 원본 JS
//! UMD의 `build` 하나만 시험 오라클로 호출하며, 제품 경로는 아래 Rust 함수만 쓴다.
//!
//! # 계약
//!
//! - `build(candles, index)`는 `candles.slice(0, index + 1)`을 JS `slice` 의미로
//!   자른 뒤 유효 봉 10개 미만이면 `None`(= JSON `null`)을 돌려준다.
//! - 유효 봉은 `low`, `high`, `close`, `volume`이 모두 JS `Number.isFinite`이고
//!   `low > 0`, `high >= low`, `low <= close <= high`, `volume >= 0`인 봉이다.
//!   `open`과 `time`은 유효성 판정에 쓰지 않는다.
//! - 가격 폭이 0이면 1구간, 아니면 12구간이다. 각 봉은 HLC3를 구간에 넣는다.
//! - `from`/`to`는 유효 봉의 첫/마지막 `time` 원본 값이다. 키가 없으면 JSON에서
//!   생략되고, `null`이면 `null`로 남는다.
//! - `payload`는 `chartctl.py:56-76`의 index 선택과 봉투(envelope)를 옮긴다.
//!   `jsOrigin`은 호출자가 넘긴 값만 쓰며 라이브러리가 만들지 않는다.
//!
//! # 숫자
//!
//! 계산은 IEEE-754 배정도 `f64`로 원문과 같은 연산 순서를 지킨다. `JSON.stringify`는
//! 비유한 수를 `null`로 쓰므로 [`VolumeProfile::to_json_value`]도 그렇게 바꾼다.
//! [`VolumeProfile::to_js_json`]은 `ryu-js`로 JS와 같은 최단 표기를 쓴다.
//! `chartctl.py` CLI는 그 값을 다시 Python `json.dumps`로 출력하므로, 그 바깥
//! 봉투의 텍스트 표기는 이 라이브러리의 계약이 아니다.

#![forbid(unsafe_code)]

use serde::ser::{Serialize, Serializer};
use serde_json::{Map, Number, Value};
use std::fmt;

/// 원본이 내보내는 계산 버전.
pub const VERSION: &str = "vp-1";
/// 원본이 내보내는 추정 방식 이름.
pub const METHOD: &str = "hlc3";
/// 가격 폭이 0이 아닐 때의 구간 수.
pub const BIN_COUNT: usize = 12;
/// 계산에 필요한 최소 유효 봉 수.
pub const MIN_VALID_CANDLES: usize = 10;

/// 계산 중 원본이 실패하는 입력과, 조회 후 봉투에서 원본이 거부하는 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// `chartctl.py`의 `차트 자료 없음: {code}`.
    NoCandles { code: String },
    /// `chartctl.py`의 `해당 날짜 봉 없음 (정확한 봉 날짜 사용): {as_of}`.
    AsOfNotFound { as_of: String },
    /// 봉이 객체가 아니라 `c.get('time')`/`candles[idx].get`이 실패하는 자리.
    /// 원본 Python은 `AttributeError`로 끝나며 메시지는 재현하지 않는다.
    BarNotObject { index: usize },
    /// 봉이 `null`이라 JS `c.low` 접근이 `TypeError`가 되는 자리.
    /// 원본 Node의 엔진별 메시지는 재현하지 않고 실패 사실만 옮긴다.
    NullBar { index: usize },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCandles { code } => write!(f, "차트 자료 없음: {code}"),
            Self::AsOfNotFound { as_of } => {
                write!(f, "해당 날짜 봉 없음 (정확한 봉 날짜 사용): {as_of}")
            }
            Self::BarNotObject { index } => {
                write!(f, "{index}번째 봉이 객체가 아닙니다.")
            }
            Self::NullBar { index } => write!(f, "{index}번째 봉이 null입니다."),
        }
    }
}

impl std::error::Error for Error {}

/// 한 가격 구간. 필드 순서와 이름은 원본 bin 객체와 같다.
#[derive(Clone, Debug, PartialEq)]
pub struct Bin {
    pub low: f64,
    pub high: f64,
    pub volume: f64,
    /// `total`이 0이 아니면 `volume / total`, 아니면 0.
    pub share: f64,
    /// `total > 0`이고 이 구간이 최대 거래량이면 `true`. 동점이면 모두 `true`.
    pub peak: bool,
}

/// `VolumeProfile.build`의 결과. `from`/`to`가 `None`이면 JSON에서 키가 생략된다.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeProfile {
    pub version: &'static str,
    pub method: &'static str,
    pub bin_count: usize,
    pub from: Option<Value>,
    pub to: Option<Value>,
    pub count: usize,
    pub total: f64,
    pub bins: Vec<Bin>,
}

impl VolumeProfile {
    /// `JSON.stringify`가 만드는 값과 같은 `serde_json::Value`.
    /// 비유한 `total`/`volume`/`share`는 원문과 같이 `null`이 된다.
    pub fn to_json_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("version".to_owned(), Value::String(self.version.to_owned()));
        map.insert("method".to_owned(), Value::String(self.method.to_owned()));
        map.insert("binCount".to_owned(), Value::from(self.bin_count as u64));
        if let Some(from) = &self.from {
            map.insert("from".to_owned(), from.clone());
        }
        if let Some(to) = &self.to {
            map.insert("to".to_owned(), to.clone());
        }
        map.insert("count".to_owned(), Value::from(self.count as u64));
        map.insert("total".to_owned(), number_value(self.total));
        map.insert(
            "bins".to_owned(),
            Value::Array(self.bins.iter().map(Bin::to_json_value).collect()),
        );
        Value::Object(map)
    }

    /// JS `JSON.stringify`와 같은 수 표기를 쓰는 JSON 문자열.
    ///
    /// `chart-control.js`의 스냅샷처럼 JS 텍스트가 계약인 곳에 쓴다. `chartctl.py`
    /// CLI는 Python `json.dumps`를 한 번 더 거치므로 이 문자열과 바이트가 같지 않다.
    pub fn to_js_json(&self) -> String {
        value_to_js_json(&self.to_json_value())
    }
}

impl Bin {
    fn to_json_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("low".to_owned(), number_value(self.low));
        map.insert("high".to_owned(), number_value(self.high));
        map.insert("volume".to_owned(), number_value(self.volume));
        map.insert("share".to_owned(), number_value(self.share));
        map.insert("peak".to_owned(), Value::Bool(self.peak));
        Value::Object(map)
    }
}

impl Serialize for Bin {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.to_json_value().serialize(serializer)
    }
}

impl Serialize for VolumeProfile {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.to_json_value().serialize(serializer)
    }
}

/// `chartctl.py:74-76`의 봉투. `jsOrigin`은 호출자가 지정한 값만 담는다.
#[derive(Clone, Debug, PartialEq)]
pub struct Payload {
    pub symbol: Value,
    pub as_of: Value,
    pub index: usize,
    pub source: Value,
    /// 호출자가 명시한 원본 형식/표시용 출처. `None`이면 JSON `null`이다.
    /// 라이브러리는 이 값을 추론하거나 만들어 내지 않는다.
    pub js_origin: Option<String>,
    pub volume_profile: Option<VolumeProfile>,
}

impl Payload {
    /// 원본 `run_vp` 반환 dict와 같은 필드 순서의 `serde_json::Value`.
    pub fn to_json_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("symbol".to_owned(), self.symbol.clone());
        map.insert("asOf".to_owned(), self.as_of.clone());
        map.insert("index".to_owned(), Value::from(self.index as u64));
        map.insert("source".to_owned(), self.source.clone());
        map.insert(
            "jsOrigin".to_owned(),
            self.js_origin
                .as_ref()
                .map_or(Value::Null, |origin| Value::String(origin.clone())),
        );
        map.insert(
            "volumeProfile".to_owned(),
            self.volume_profile
                .as_ref()
                .map_or(Value::Null, VolumeProfile::to_json_value),
        );
        Value::Object(map)
    }

    /// JS `JSON.stringify`와 같은 수 표기를 쓰는 JSON 문자열.
    pub fn to_js_json(&self) -> String {
        value_to_js_json(&self.to_json_value())
    }
}

impl Serialize for Payload {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.to_json_value().serialize(serializer)
    }
}

/// `Number::from_f64`는 비유한 수에 `None`을 돌려준다. JS `JSON.stringify`와 같이
/// `null`로 바꾼다.
fn number_value(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

/// JSON.parse가 만든 JS 값처럼 모든 수를 f64로 정규화한다.
///
/// `time`은 Node에서 `JSON.parse`된 봉 객체에서 읽으므로 2^53을 넘는 정수도
/// 이미 반올림된 f64다. Python 쪽 `asOf`는 이 함수를 쓰지 않고 원본 정수를
/// 그대로 보존한다.
fn js_parsed_value(value: &Value) -> Value {
    match value {
        Value::Number(number) => number
            .as_f64()
            .and_then(Number::from_f64)
            .map_or(Value::Null, Value::Number),
        Value::Array(items) => Value::Array(items.iter().map(js_parsed_value).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), js_parsed_value(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// 독립 빌드와 저장 서버를 포함한 빌드가 같은 JS 숫자 표기를 쓴다.
pub use chart_js_json::stringify as value_to_js_json;

struct ValidBar<'a> {
    object: &'a Map<String, Value>,
    low: f64,
    high: f64,
    close: f64,
    volume: f64,
}

fn finite_field(object: &Map<String, Value>, key: &str) -> Option<f64> {
    object.get(key)?.as_f64().filter(|value| value.is_finite())
}

/// JS `candles.slice(0, index + 1).length`와 같은 끝 위치.
///
/// `slice`는 `index + 1`을 `ToIntegerOrInfinity`한 뒤, 음수면 `max(len + end, 0)`,
/// 아니면 `min(end, len)`을 쓴다. `index`는 JS 숫자여야 하며 문자열 인덱스는
/// 대상이 아니다(`chartctl.py`는 `Number(...)`를 넘긴다).
fn slice_end(len: usize, index: f64) -> usize {
    let end = index + 1.0;
    let end = if end.is_nan() {
        0.0
    } else if end.is_infinite() {
        end
    } else {
        end.trunc()
    };
    if end < 0.0 {
        let relative = len as f64 + end;
        if relative <= 0.0 {
            0
        } else {
            // relative는 정수값이고 len 이하이다.
            relative as usize
        }
    } else if end >= len as f64 {
        len
    } else {
        end as usize
    }
}

/// `VolumeProfile.build(candles, index)`의 순수 이식.
///
/// `index`는 JS 숫자와 같은 의미다. 정수 호출자는 [`build_at`]을 쓰면 된다.
/// `candles`에 `null` 봉이 계산 범위 안에 있으면 원본 JS의 `TypeError` 자리에서
/// [`Error::NullBar`]를 돌려준다. 그 밖의 비객체 봉은 원본처럼 조용히 걸러진다.
pub fn build(candles: &[Value], index: f64) -> Result<Option<VolumeProfile>, Error> {
    let end = slice_end(candles.len(), index);
    let mut valid: Vec<ValidBar<'_>> = Vec::new();
    for (position, candle) in candles[..end].iter().enumerate() {
        let Some(object) = candle.as_object() else {
            if candle.is_null() {
                return Err(Error::NullBar { index: position });
            }
            continue;
        };
        let Some(low) = finite_field(object, "low") else {
            continue;
        };
        let Some(high) = finite_field(object, "high") else {
            continue;
        };
        let Some(close) = finite_field(object, "close") else {
            continue;
        };
        let Some(volume) = finite_field(object, "volume") else {
            continue;
        };
        if !(low > 0.0 && high >= low && close >= low && close <= high && volume >= 0.0) {
            continue;
        }
        valid.push(ValidBar {
            object,
            low,
            high,
            close,
            volume,
        });
    }
    if valid.len() < MIN_VALID_CANDLES {
        return Ok(None);
    }

    let mut low = valid[0].low;
    let mut high = valid[0].high;
    for bar in &valid[1..] {
        if bar.low < low {
            low = bar.low;
        }
        if bar.high > high {
            high = bar.high;
        }
    }

    let bin_count = if high == low { 1 } else { BIN_COUNT };
    let step = (high - low) / bin_count as f64;
    let mut bins: Vec<Bin> = (0..bin_count)
        .map(|i| Bin {
            low: low + i as f64 * step,
            high: low + (i + 1) as f64 * step,
            volume: 0.0,
            share: 0.0,
            peak: false,
        })
        .collect();

    for bar in &valid {
        let hlc3 = (bar.high + bar.low + bar.close) / 3.0;
        let raw = (hlc3 - low) / step;
        let slot = if step != 0.0 {
            let floored = raw.floor();
            if floored < 0.0 {
                0
            } else if floored > (bin_count - 1) as f64 {
                bin_count - 1
            } else {
                floored as usize
            }
        } else {
            0
        };
        bins[slot].volume += bar.volume;
    }

    let mut total = 0.0;
    for bin in &bins {
        total += bin.volume;
    }
    let mut max = bins[0].volume;
    for bin in &bins[1..] {
        if bin.volume > max {
            max = bin.volume;
        }
    }
    for bin in &mut bins {
        bin.share = if total != 0.0 {
            bin.volume / total
        } else {
            0.0
        };
        bin.peak = total > 0.0 && bin.volume == max;
    }

    Ok(Some(VolumeProfile {
        version: VERSION,
        method: METHOD,
        bin_count,
        from: valid
            .first()
            .and_then(|bar| bar.object.get("time"))
            .map(js_parsed_value),
        to: valid
            .last()
            .and_then(|bar| bar.object.get("time"))
            .map(js_parsed_value),
        count: valid.len(),
        total,
        bins,
    }))
}

/// 정수 인덱스 호출자용. `build(candles, index as f64)`와 같다.
pub fn build_at(candles: &[Value], index: usize) -> Result<Option<VolumeProfile>, Error> {
    build(candles, index as f64)
}

/// `chartctl.py:50-76` 중 조회 후 index 선택과 payload 봉투 계산의 순수 이식.
///
/// `lookup`은 `/api/lookup`의 JSON 객체다. `code`는 `symbol` 키가 없을 때만 쓰는
/// 대체값이다. `as_of`가 `None`이면 마지막 봉, 문자열이면 `time`이 그 문자열과
/// 같은 첫 봉을 쓴다(Python `==`와 같은 문자열 비교).
///
/// `js_origin`은 호출자가 원본 형식/표시용으로 명시한 값이다. 라이브러리는
/// `"repo-tree"` 같은 값을 추론하지 않으며, `None`이면 `null`을 쓴다.
pub fn payload(
    lookup: &Value,
    code: &str,
    as_of: Option<&str>,
    js_origin: Option<&str>,
) -> Result<Payload, Error> {
    let object = lookup.as_object().ok_or_else(|| Error::NoCandles {
        code: code.to_owned(),
    })?;
    let candles = object
        .get("candles")
        .and_then(Value::as_array)
        .filter(|candles| !candles.is_empty())
        .ok_or_else(|| Error::NoCandles {
            code: code.to_owned(),
        })?;

    let index = match as_of {
        None => candles.len() - 1,
        Some(as_of) => {
            let mut found = None;
            for (position, candle) in candles.iter().enumerate() {
                let bar = candle
                    .as_object()
                    .ok_or(Error::BarNotObject { index: position })?;
                if bar.get("time").and_then(Value::as_str) == Some(as_of) {
                    found = Some(position);
                    break;
                }
            }
            found.ok_or_else(|| Error::AsOfNotFound {
                as_of: as_of.to_owned(),
            })?
        }
    };

    let volume_profile = build_at(candles, index)?;
    let as_of_value = candles[index]
        .as_object()
        .ok_or(Error::BarNotObject { index })?
        .get("time")
        .cloned()
        .unwrap_or(Value::Null);

    Ok(Payload {
        symbol: object
            .get("symbol")
            .cloned()
            .unwrap_or_else(|| Value::String(code.to_owned())),
        as_of: as_of_value,
        index,
        source: object.get("source").cloned().unwrap_or(Value::Null),
        js_origin: js_origin.map(str::to_owned),
        volume_profile,
    })
}

#[cfg(test)]
mod tests;
