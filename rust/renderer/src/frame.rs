//! `chart-entry-core::produce` / `chart-observation` 출력 프레임 JSON 가운데
//! 화면 표시에 필요한 부분만 읽는다.
//!
//! 이 모듈은 지표·판단을 다시 계산하지 않는다. 캔들·선·표식은 이미 계산된
//! 결과를 입력으로 받는다. 원본 프레임의 `state` 배열은 렌더러가 쓰지 않으므로
//! 읽지 않는다(필요한 패널은 뒤 단계에서 별도로 붙인다).

use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value;

use crate::overlays::{parse_overlays, Overlay};

/// 봉 시각. 원본 차트는 문자열 날짜와 숫자 시각을 모두 받는다.
#[derive(Clone, Debug, PartialEq)]
pub enum TimeValue {
    Text(String),
    Number(f64),
    /// 불리언 등 차트 시각 영역 밖의 값. 조용히 숫자로 바꾸지 않고 보존한다.
    Other(String),
}

/// 시각 동등성 비교용 키. 숫자 `-0`과 `0`은 JavaScript의 `===`처럼 같은 값으로
/// 본다. JSON에서 NaN·무한은 들어올 수 없으므로 숫자는 항상 유한하다.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TimeKey {
    Text(String),
    Number(u64),
    Other(String),
}

impl TimeValue {
    pub fn from_json(value: Option<&Value>) -> Option<Self> {
        match value? {
            Value::String(text) => Some(TimeValue::Text(text.clone())),
            Value::Number(number) => number.as_f64().map(TimeValue::Number),
            Value::Bool(flag) => Some(TimeValue::Other(flag.to_string())),
            Value::Null => None,
            Value::Array(_) | Value::Object(_) => None,
        }
    }

    pub fn key(&self) -> TimeKey {
        match self {
            TimeValue::Text(text) => TimeKey::Text(text.clone()),
            TimeValue::Number(value) => {
                let normalized = if *value == 0.0 { 0.0 } else { *value };
                TimeKey::Number(normalized.to_bits())
            }
            TimeValue::Other(text) => TimeKey::Other(text.clone()),
        }
    }

    pub fn display(&self) -> String {
        match self {
            TimeValue::Text(text) => text.clone(),
            TimeValue::Number(value) => js_number_text(*value),
            TimeValue::Other(text) => text.clone(),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            TimeValue::Text(text) => Value::String(text.clone()),
            TimeValue::Number(value) => serde_json::Number::from_f64(*value)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            TimeValue::Other(text) => Value::String(text.clone()),
        }
    }
}

/// 진단용 숫자 표기. 좌표·눈금 계산에는 쓰지 않는다.
pub fn js_number_text(value: f64) -> String {
    if !value.is_finite() {
        return "null".to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.fract() == 0.0 && value.abs() < 1e21 {
        return format!("{value:.0}");
    }
    format!("{value}")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ohlc {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: Option<f64>,
}

impl Ohlc {
    pub fn all_finite(&self) -> bool {
        self.open.is_finite()
            && self.high.is_finite()
            && self.low.is_finite()
            && self.close.is_finite()
    }

    /// 그릴 수 있는 봉인지. 가격 계약(저가<=시가/종가<=고가)은 수집·판정 단계에서
    /// 이미 검사되므로 렌더러는 유한성만 본다. 계약을 화면에서 조용히 고치지 않는다.
    pub fn drawable(&self) -> bool {
        self.all_finite()
    }
}

/// 캔들 한 칸. 원본 계약에 시각이 없거나 값이 비어 있으면 `None`으로 남겨
/// 인덱스 자리를 보존한다(빈 봉도 x 위치를 차지한다).
#[derive(Clone, Debug, PartialEq)]
pub struct Candle {
    pub time: Option<TimeValue>,
    pub ohlc: Option<Ohlc>,
}

impl Candle {
    pub fn empty() -> Self {
        Candle {
            time: None,
            ohlc: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Side {
    Entry,
    Exit,
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub time: TimeValue,
    pub side: Side,
    /// 전략별 표식에 딸린 원본 문자열. 화면 문구에는 쓰지 않고 진단에만 남긴다.
    pub info: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub key: String,
    pub color: Option<String>,
    pub points: Vec<(TimeValue, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub symbol: Option<String>,
    pub tf: Option<String>,
    pub confirmed: Option<bool>,
    pub candles: Vec<Candle>,
    pub lines: Vec<Line>,
    pub marks: BTreeMap<String, Vec<Mark>>,
    /// 봉 인덱스·가격 좌표로 받은 임의 도형(렌더러가 픽셀로 변환).
    pub overlays: Vec<Overlay>,
    /// 형식이 잘못돼 버린 입력 도형 수.
    pub overlays_skipped: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameError {
    pub message: String,
}

impl fmt::Display for FrameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for FrameError {}

fn error(message: impl Into<String>) -> FrameError {
    FrameError {
        message: message.into(),
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

fn parse_ohlc(value: &Value) -> Option<Ohlc> {
    let object = value.as_object()?;
    let open = number(object.get("open"))?;
    let high = number(object.get("high"))?;
    let low = number(object.get("low"))?;
    let close = number(object.get("close"))?;
    Some(Ohlc {
        open,
        high,
        low,
        close,
        volume: number(object.get("volume")),
    })
}

fn parse_candle(value: &Value) -> Candle {
    let Some(object) = value.as_object() else {
        return Candle::empty();
    };
    Candle {
        time: TimeValue::from_json(object.get("time")),
        ohlc: parse_ohlc(value),
    }
}

fn parse_lines(value: Option<&Value>) -> Result<Vec<Line>, FrameError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(object) = value.as_object() else {
        // 선이 없는 프레임은 `lines: null`을 쓰므로 null은 빈 목록으로 본다.
        if value.is_null() {
            return Ok(Vec::new());
        }
        return Err(error("frame.lines는 객체여야 합니다."));
    };
    let mut lines = Vec::with_capacity(object.len());
    for (key, points_value) in object {
        let Some(points_array) = points_value.as_array() else {
            return Err(error(format!("frame.lines.{key}는 배열이어야 합니다.")));
        };
        let mut points = Vec::with_capacity(points_array.len());
        for point in points_array {
            let Some(point_object) = point.as_object() else {
                continue;
            };
            let Some(time) = TimeValue::from_json(point_object.get("time")) else {
                continue;
            };
            let Some(value) = number(point_object.get("value")) else {
                continue;
            };
            points.push((time, value));
        }
        lines.push(Line {
            key: key.clone(),
            color: None,
            points,
        });
    }
    // 객체 순서와 무관하게 같은 입력은 같은 순서가 되도록 정렬한다.
    lines.sort_by(|left, right| left.key.cmp(&right.key));
    Ok(lines)
}

fn parse_marks(value: Option<&Value>) -> Result<BTreeMap<String, Vec<Mark>>, FrameError> {
    let mut marks = BTreeMap::new();
    let Some(value) = value else {
        return Ok(marks);
    };
    if value.is_null() {
        return Ok(marks);
    }
    let Some(object) = value.as_object() else {
        return Err(error("frame.marks는 객체여야 합니다."));
    };
    for (strategy, list_value) in object {
        let Some(list) = list_value.as_array() else {
            return Err(error(format!(
                "frame.marks.{strategy}는 배열이어야 합니다."
            )));
        };
        let mut parsed = Vec::with_capacity(list.len());
        for item in list {
            let Some(item_object) = item.as_object() else {
                continue;
            };
            let Some(time) = TimeValue::from_json(item_object.get("time")) else {
                continue;
            };
            let side = match item_object.get("side").and_then(Value::as_str) {
                Some("entry") => Side::Entry,
                Some("exit") => Side::Exit,
                Some(other) => Side::Other(other.to_owned()),
                None => continue,
            };
            let info = item_object
                .get("info")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            parsed.push(Mark { time, side, info });
        }
        marks.insert(strategy.clone(), parsed);
    }
    Ok(marks)
}

impl Frame {
    pub fn from_json_str(text: &str) -> Result<Self, FrameError> {
        let value: Value = serde_json::from_str(text)
            .map_err(|parse_error| error(format!("frame JSON을 읽지 못했습니다: {parse_error}")))?;
        Self::from_json(&value)
    }

    pub fn from_json(value: &Value) -> Result<Self, FrameError> {
        let Some(object) = value.as_object() else {
            return Err(error("frame JSON은 객체여야 합니다."));
        };
        let overlays = parse_overlays(object.get("overlays"))?;
        let candles = match object.get("candles") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items.iter().map(parse_candle).collect(),
            Some(_) => return Err(error("frame.candles는 배열이어야 합니다.")),
        };
        Ok(Frame {
            symbol: object
                .get("symbol")
                .and_then(Value::as_str)
                .map(str::to_owned),
            tf: object.get("tf").and_then(Value::as_str).map(str::to_owned),
            confirmed: object.get("confirmed").and_then(Value::as_bool),
            candles,
            lines: parse_lines(object.get("lines"))?,
            marks: parse_marks(object.get("marks"))?,
            overlays: overlays.overlays,
            overlays_skipped: overlays.skipped,
        })
    }

    /// 시각 → 첫 번째 봉 인덱스. 중복 시각은 첫 봉으로 고정한다(문서화된 결정).
    pub fn first_index_by_time(&self) -> BTreeMap<TimeKey, usize> {
        let mut map = BTreeMap::new();
        for (index, candle) in self.candles.iter().enumerate() {
            if let Some(time) = &candle.time {
                map.entry(time.key()).or_insert(index);
            }
        }
        map
    }

    /// 시각 → 마지막 봉 인덱스. 원본 `renderMarkers`의 `bidx` 맵과 같은 규칙이다
    /// (같은 시각이 여러 번 나오면 마지막 봉이 이긴다).
    pub fn last_index_by_time(&self) -> BTreeMap<TimeKey, usize> {
        let mut map = BTreeMap::new();
        for (index, candle) in self.candles.iter().enumerate() {
            if let Some(time) = &candle.time {
                map.insert(time.key(), index);
            }
        }
        map
    }

    pub fn last_time(&self) -> Option<&TimeValue> {
        self.candles
            .iter()
            .rev()
            .find_map(|candle| candle.time.as_ref())
    }

    pub fn summary_json(&self) -> Value {
        let line_points: usize = self.lines.iter().map(|line| line.points.len()).sum();
        let marks: serde_json::Map<String, Value> = self
            .marks
            .iter()
            .map(|(key, list)| (key.clone(), Value::from(list.len())))
            .collect();
        serde_json::json!({
            "symbol": self.symbol,
            "tf": self.tf,
            "confirmed": self.confirmed,
            "candles": self.candles.len(),
            "drawableCandles": self
                .candles
                .iter()
                .filter(|candle| candle.ohlc.as_ref().is_some_and(Ohlc::drawable))
                .count(),
            "lines": self.lines.iter().map(|line| line.key.clone()).collect::<Vec<_>>(),
            "linePoints": line_points,
            "marks": Value::Object(marks),
            "overlays": self.overlays.len(),
            "overlaysSkipped": self.overlays_skipped,
        })
    }
}
