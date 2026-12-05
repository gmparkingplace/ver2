//! 프레임 JSON `overlays`: 봉 인덱스·가격 좌표로 받은 임의 도형.
//!
//! 원본 `results/dashboard/pattern-overlay.js`의 `project` 규칙(time/anchorTime +
//! logicalOffset → 봉 인덱스)을 수용한다. 픽셀 변환은 렌더러(`scene`)가 하고,
//! 호출자는 화면 좌표를 계산하지 않는다.
//!
//! 잘못된 필드·퇴화 도형은 **frame 오류가 아니라 그 도형만 skip**한다
//! (`overlays_skipped`로 센다). `overlays` 자체가 배열이 아니면 frame 오류다.
//!
//! 지원 스키마는 README의 "오버레이 스키마" 절에 있다. lightweight-charts와
//! 픽셀 동일은 주장하지 않는다.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::frame::{FrameError, TimeKey, TimeValue};

/// 한 프레임에서 받아들이는 최대 도형 수(초과분은 skip).
pub const MAX_OVERLAYS: usize = 128;
/// 도형 하나의 최대 점 수(초과분은 skip).
pub const MAX_POINTS: usize = 512;
/// 점선 패턴 최대 길이.
pub const MAX_DASH: usize = 8;
pub const DEFAULT_WIDTH: f64 = 1.0;
pub const MAX_WIDTH: f64 = 8.0;
/// hatch 기본 간격(px). 원본 `pattern-overlay.js`의 20px 대각선과 같은 값이다.
pub const DEFAULT_HATCH_SPACING: f64 = 20.0;
/// hatch 기본 각도(도). 원본은 45도 대각선이다.
pub const DEFAULT_HATCH_ANGLE: f64 = 45.0;
/// 인덱스 좌표 허용 범위(데이터 밖 외삽 포함, 폭주 방지).
pub const MAX_INDEX_MAGNITUDE: f64 = 1_000_000.0;

/// 도형 x 좌표의 입력 형태.
#[derive(Clone, Debug, PartialEq)]
pub enum OverlayX {
    /// 봉 인덱스(정수·소수).
    Index(f64),
    /// 봉 시각. 프레임 candles의 time과 일치해야 한다.
    Time(TimeValue),
    /// 기준 봉 + 봉 오프셋(원본 `anchorTime` + `logicalOffset`).
    Anchor { time: TimeValue, offset: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverlayPoint {
    pub x: OverlayX,
    pub price: f64,
}

/// 폴리곤 내부를 채우는 대각선 hatch. 원본 SVG hatch의 색·간격·각도·굵기·투명도에
/// 대응하는 렌더러 자체 규칙이다(픽셀 동일은 주장하지 않는다).
#[derive(Clone, Debug, PartialEq)]
pub struct Hatch {
    pub color: String,
    /// 인접 대각선 사이의 수직 간격(px).
    pub spacing: f64,
    /// 도 단위 각도(0~180으로 정규화).
    pub angle: f64,
    pub width: f64,
    /// hatch 선 자체의 투명도(0..1).
    pub opacity: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineStyle {
    pub color: String,
    pub width: f64,
    pub dash: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OverlayShape {
    Polyline {
        points: Vec<OverlayPoint>,
        color: String,
        width: f64,
        dash: Vec<f64>,
    },
    Polygon {
        points: Vec<OverlayPoint>,
        fill: Option<String>,
        opacity: f64,
        border: Option<String>,
        width: f64,
        dash: Vec<f64>,
        hatch: Option<Hatch>,
    },
    Box {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        fill: Option<String>,
        opacity: f64,
        border: Option<String>,
        width: f64,
    },
    Segment {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        color: String,
        width: f64,
        dash: Vec<f64>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub shape: OverlayShape,
}

/// 파싱 결과. `skipped`는 형식이 잘못돼 버린 입력 도형 수다.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverlayParse {
    pub overlays: Vec<Overlay>,
    pub skipped: usize,
}

fn finite(map: &Map<String, Value>, key: &str) -> Option<f64> {
    map.get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

/// 지원하는 CSS 색 표기만 통과시킨다. 유효하지 않은 색은 도형을 버리게 한다.
fn valid_color(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix('#') {
        if matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Some(text.to_owned());
        }
        return None;
    }
    for prefix in ["rgb(", "rgba(", "hsl(", "hsla("] {
        if lower.starts_with(prefix) && lower.ends_with(')') {
            return Some(text.to_owned());
        }
    }
    None
}

fn parse_width(map: &Map<String, Value>) -> f64 {
    finite(map, "width")
        .filter(|value| *value > 0.0)
        .map(|value| value.clamp(0.5, MAX_WIDTH))
        .unwrap_or(DEFAULT_WIDTH)
}

fn parse_opacity(map: &Map<String, Value>) -> f64 {
    finite(map, "opacity")
        .map(|value| value.clamp(0.0, 1.0))
        .unwrap_or(1.0)
}

fn parse_dash(map: &Map<String, Value>) -> Vec<f64> {
    let Some(items) = map.get("dash").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut dash = Vec::new();
    for item in items.iter().take(MAX_DASH) {
        if let Some(value) = item
            .as_f64()
            .filter(|value| value.is_finite() && *value > 0.0)
        {
            dash.push(value);
        }
    }
    dash
}

fn parse_time(map: &Map<String, Value>, key: &str) -> Option<TimeValue> {
    TimeValue::from_json(map.get(key))
}

fn parse_point(value: &Value) -> Option<OverlayPoint> {
    let map = value.as_object()?;
    let price = finite(map, "price")?;
    let x = if let Some(index) = finite(map, "index") {
        OverlayX::Index(index)
    } else if map.contains_key("time") {
        OverlayX::Time(parse_time(map, "time")?)
    } else {
        let time = parse_time(map, "anchorTime")?;
        let offset = finite(map, "logicalOffset")?;
        OverlayX::Anchor { time, offset }
    };
    Some(OverlayPoint { x, price })
}

fn parse_points(value: Option<&Value>) -> Option<Vec<OverlayPoint>> {
    let items = value?.as_array()?;
    if items.len() > MAX_POINTS {
        return None;
    }
    let mut points = Vec::with_capacity(items.len());
    for item in items {
        points.push(parse_point(item)?);
    }
    Some(points)
}

fn parse_endpoint(map: &Map<String, Value>, x_key: &str, y_key: &str) -> Option<(f64, f64)> {
    let x = finite(map, x_key)?;
    let y = finite(map, y_key)?;
    Some((x, y))
}

fn parse_hatch(map: &Map<String, Value>) -> Option<Hatch> {
    let hatch = map.get("hatch")?.as_object()?;
    // 색이 없거나 형식이 틀리면 hatch만 무시하고 폴리곤은 그대로 그린다.
    let color = valid_color(hatch.get("color"))?;
    let spacing = finite(hatch, "spacing")
        .filter(|value| *value > 0.0)
        .map(|value| value.clamp(2.0, 200.0))
        .unwrap_or(DEFAULT_HATCH_SPACING);
    let angle = finite(hatch, "angle")
        .map(|value| value.rem_euclid(180.0))
        .unwrap_or(DEFAULT_HATCH_ANGLE);
    let width = finite(hatch, "width")
        .filter(|value| *value > 0.0)
        .map(|value| value.clamp(0.5, MAX_WIDTH))
        .unwrap_or(DEFAULT_WIDTH);
    let opacity = finite(hatch, "opacity")
        .map(|value| value.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    Some(Hatch {
        color,
        spacing,
        angle,
        width,
        opacity,
    })
}

fn parse_shape(value: &Value) -> Option<OverlayShape> {
    let map = value.as_object()?;
    let kind = map.get("type")?.as_str()?.trim();
    match kind {
        "polyline" => {
            let points = parse_points(map.get("points"))?;
            if points.len() < 2 {
                return None;
            }
            let color = valid_color(map.get("color"))?;
            Some(OverlayShape::Polyline {
                points,
                color,
                width: parse_width(map),
                dash: parse_dash(map),
            })
        }
        "polygon" => {
            let points = parse_points(map.get("points"))?;
            if points.len() < 3 {
                return None;
            }
            let fill = valid_color(map.get("fill"));
            let border = valid_color(map.get("border"));
            if fill.is_none() && border.is_none() {
                return None;
            }
            Some(OverlayShape::Polygon {
                points,
                fill,
                opacity: parse_opacity(map),
                border,
                width: parse_width(map),
                dash: parse_dash(map),
                hatch: parse_hatch(map),
            })
        }
        "box" => {
            let (x1, y1) = parse_endpoint(map, "x1", "y1")?;
            let (x2, y2) = parse_endpoint(map, "x2", "y2")?;
            let fill = valid_color(map.get("fill"));
            let border = valid_color(map.get("border"));
            if fill.is_none() && border.is_none() {
                return None;
            }
            Some(OverlayShape::Box {
                x1,
                y1,
                x2,
                y2,
                fill,
                opacity: parse_opacity(map),
                border,
                width: parse_width(map),
            })
        }
        "segment" => {
            let (x1, y1) = parse_endpoint(map, "x1", "y1")?;
            let (x2, y2) = parse_endpoint(map, "x2", "y2")?;
            let color = valid_color(map.get("color"))?;
            Some(OverlayShape::Segment {
                x1,
                y1,
                x2,
                y2,
                color,
                width: parse_width(map),
                dash: parse_dash(map),
            })
        }
        _ => None,
    }
}

/// `frame.overlays`를 읽는다. 없음/null은 빈 목록, 배열이 아니면 frame 오류.
pub fn parse_overlays(value: Option<&Value>) -> Result<OverlayParse, FrameError> {
    let mut parsed = OverlayParse::default();
    let Some(value) = value else {
        return Ok(parsed);
    };
    if value.is_null() {
        return Ok(parsed);
    }
    let Some(items) = value.as_array() else {
        return Err(FrameError {
            message: "frame.overlays는 배열이어야 합니다.".to_owned(),
        });
    };
    for (index, item) in items.iter().enumerate() {
        if index >= MAX_OVERLAYS {
            parsed.skipped += 1;
            continue;
        }
        match parse_shape(item) {
            Some(shape) => parsed.overlays.push(Overlay { shape }),
            None => parsed.skipped += 1,
        }
    }
    Ok(parsed)
}

/// 시각·기준 봉 좌표를 봉 인덱스로 푼다. 원본 project와 같은 규칙:
/// `time`은 해당 봉, `anchorTime`은 기준 봉 + `logicalOffset`.
pub fn resolve_index(
    x: &OverlayX,
    index_by_time: &BTreeMap<TimeKey, usize>,
    candle_count: usize,
) -> Option<f64> {
    let raw = match x {
        OverlayX::Index(index) => *index,
        OverlayX::Time(time) => index_by_time.get(&time.key()).map(|index| *index as f64)?,
        OverlayX::Anchor { time, offset } => {
            let base = index_by_time.get(&time.key()).map(|index| *index as f64)?;
            base + offset
        }
    };
    if !raw.is_finite() || raw.abs() > MAX_INDEX_MAGNITUDE {
        return None;
    }
    // 데이터가 빈 프레임에서도 인덱스 자체는 허용하되 폭주는 막는다.
    let _ = candle_count;
    Some(raw)
}
