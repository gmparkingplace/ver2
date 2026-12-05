//! 마커 표식 생성과 배치.
//!
//! 배치 충돌 규칙(아이콘 18px 간격, 문자 반폭 + 6, 경계 4/8, 선택 시각 우선,
//! lane별 충돌 회피)은 `results/dashboard/chart-layout.js`의 `arrange`를 그대로
//! 옮긴 `chart-view` 크레이트를 호출해 재사용한다. 새로 구현하지 않는다.
//! 이 모듈은 원본 프레임의 `marks`를 화면 마커로 바꾸고, 픽셀 좌표계로 옮기는
//! 일만 한다.

use std::collections::BTreeMap;

use chart_view::{arrange, BarTime, LayoutBox, LayoutIcon, Marker as ViewMarker};
use serde_json::Value;

use crate::frame::{Frame, Side, TimeValue};
use crate::geom::Viewport;

/// 원본 캔들 색과 같은 상승·하락 색(`UP`/`DOWN`).
pub const MARKER_UP_COLOR: &str = "#ff777f";
pub const MARKER_DOWN_COLOR: &str = "#75aaff";
pub const MARKER_SIZE: f64 = 1.0;
/// 미확정 봉의 표식 앞에 붙이는 문구. 원본 `renderMarkers`와 같은 규칙이다.
pub const TENTATIVE_PREFIX: &str = "잠정 ";
/// 원본 `renderMarkers`의 휩소 강조색(최근 19봉 안에 같은 계열 표식 4개 이상).
pub const WHIP_COLOR: &str = "#f1b65d";
/// 휩소 판정 창(봉 수).
pub const WHIP_WINDOW: usize = 19;

#[derive(Clone, Debug, PartialEq)]
pub struct MarkerSpec {
    pub time: TimeValue,
    /// 원본과 같은 lane 이름: `aboveBar` | `belowBar`.
    pub position: String,
    /// `arrowUp`(진입) | `arrowDown`(이탈).
    pub shape: String,
    pub color: String,
    pub size: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedMarker {
    pub time: TimeValue,
    pub position: String,
    pub shape: String,
    pub color: String,
    pub size: f64,
    pub text: String,
    pub x: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarkerLayout {
    pub markers: Vec<PlacedMarker>,
    /// 화면 픽셀 좌표(플롯 원점 보정 후).
    pub boxes: Vec<LayoutBox>,
    pub icons: Vec<LayoutIcon>,
    /// 배치에 들어간 원본 마커 수(충돌로 빠진 수는 `markers.len()`과의 차이).
    pub candidate_count: usize,
}

/// 프레임의 전략 표식을 화면 마커로 바꾼다.
///
/// 원본 `renderMarkers`의 색·문구 가운데 휩소 강조(최근 19봉 내 4개 이상)는
/// 화면 장식 규칙이라 이번 조각에서 옮기지 않았다(미구현으로 문서화).
pub fn build_specs(frame: &Frame, strategy: &str) -> Vec<MarkerSpec> {
    let Some(marks) = frame.marks.get(strategy) else {
        return Vec::new();
    };
    let index_by_time = frame.last_index_by_time();
    let last_time = frame.last_time().map(TimeValue::key);
    let tentative = frame.confirmed == Some(false);
    let mut specs = Vec::with_capacity(marks.len());
    for (position_in_list, mark) in marks.iter().enumerate() {
        let (lane, shape, base_color, label) = match &mark.side {
            Side::Entry => ("belowBar", "arrowUp", MARKER_UP_COLOR, "진입 조건"),
            Side::Exit => ("aboveBar", "arrowDown", MARKER_DOWN_COLOR, "이탈 조건"),
            Side::Other(_) => continue,
        };
        // 원본 `isWhip`: 현재 표식이 걸린 봉에서 19봉 전까지, 지금까지 나온 같은
        // 계열 표식이 4개 이상이면 강조색을 쓴다. 봉을 찾지 못한 표식은 휩소가 아니다.
        let whip = match index_by_time.get(&mark.time.key()).copied() {
            Some(index) => {
                let floor = index.saturating_sub(WHIP_WINDOW);
                let mut count = 0usize;
                for previous in marks.iter().take(position_in_list + 1) {
                    if let Some(previous_index) = index_by_time.get(&previous.time.key()) {
                        if *previous_index >= floor {
                            count += 1;
                        }
                    }
                }
                count >= 4
            }
            None => false,
        };
        let color = if whip { WHIP_COLOR } else { base_color };
        let prefix = if tentative && last_time.as_ref() == Some(&mark.time.key()) {
            TENTATIVE_PREFIX
        } else {
            ""
        };
        specs.push(MarkerSpec {
            time: mark.time.clone(),
            position: lane.to_owned(),
            shape: shape.to_owned(),
            color: color.to_owned(),
            size: MARKER_SIZE,
            text: format!("{prefix}{strategy} {label}"),
        });
    }
    specs
}

fn time_to_bar_time(time: &TimeValue) -> BarTime {
    let value = time.to_json();
    BarTime::from_json(Some(&value))
}

fn position_to_bar_time(position: &str) -> BarTime {
    let value = Value::String(position.to_owned());
    BarTime::from_json(Some(&value))
}

/// 마커를 배치한다. 표식이 없으면 `None`.
///
/// 좌표는 플롯-로컬(`x - plot.left`, 폭 `plot.width()`)로 넣고 결과를 다시
/// 캔버스 좌표로 옮긴다. 그래야 원본 `arrange`의 경계 4/8·문자 상자 규칙이
/// 차트 영역 기준으로 그대로 적용된다.
pub fn place<M>(
    frame: &Frame,
    viewport: &Viewport,
    selected: Option<&TimeValue>,
    strategy: &str,
    measure: M,
) -> Result<Option<MarkerLayout>, String>
where
    M: Fn(&str) -> f64,
{
    let specs = build_specs(frame, strategy);
    if specs.is_empty() {
        return Ok(None);
    }
    let index_by_time = frame.first_index_by_time();
    let mut markers = Vec::with_capacity(specs.len());
    let mut coordinates = Vec::with_capacity(specs.len());
    for spec in &specs {
        let mut extra = BTreeMap::new();
        extra.insert("color".to_owned(), Value::String(spec.color.clone()));
        extra.insert("size".to_owned(), Value::from(spec.size));
        markers.push(ViewMarker {
            time: time_to_bar_time(&spec.time),
            position: position_to_bar_time(&spec.position),
            shape: Some(Value::String(spec.shape.clone())),
            text: Some(spec.text.clone()),
            extra,
        });
        coordinates.push(
            index_by_time
                .get(&spec.time.key())
                .map(|index| viewport.x_for_index(*index as f64) - viewport.plot.left),
        );
    }
    let selected_time = selected.map(time_to_bar_time);
    let selected_ref = selected_time.as_ref();
    let result = arrange(
        &markers,
        viewport.plot.width(),
        selected_ref,
        &coordinates,
        measure,
    )
    .map_err(|error| format!("마커 배치 오류: {error}"))?;

    let mut placed = Vec::with_capacity(result.markers.len());
    for marker in &result.markers {
        let time = bar_time_to_time_value(&marker.time);
        let position = match &marker.position {
            BarTime::Text(text) => text.clone(),
            _ => String::new(),
        };
        let shape = marker
            .shape
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let color = marker
            .extra
            .get("color")
            .and_then(Value::as_str)
            .unwrap_or(MARKER_UP_COLOR)
            .to_owned();
        let size = marker
            .extra
            .get("size")
            .and_then(Value::as_f64)
            .unwrap_or(MARKER_SIZE);
        let x = time
            .as_ref()
            .and_then(|time| index_by_time.get(&time.key()).copied())
            .map(|index| viewport.x_for_index(index as f64))
            .unwrap_or(f64::NAN);
        let Some(time) = time else {
            continue;
        };
        if !x.is_finite() {
            continue;
        }
        placed.push(PlacedMarker {
            time,
            position,
            shape,
            color,
            size,
            text: marker.text.clone().unwrap_or_default(),
            x,
        });
    }
    placed.sort_by(|left, right| {
        left.x
            .partial_cmp(&right.x)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let boxes = result
        .boxes
        .into_iter()
        .map(|mut item| {
            item.left += viewport.plot.left;
            item.right += viewport.plot.left;
            item
        })
        .collect();
    let icons = result
        .icons
        .into_iter()
        .map(|mut item| {
            item.x += viewport.plot.left;
            item
        })
        .collect();
    Ok(Some(MarkerLayout {
        markers: placed,
        boxes,
        icons,
        candidate_count: specs.len(),
    }))
}

fn bar_time_to_time_value(time: &BarTime) -> Option<TimeValue> {
    match time {
        BarTime::Text(text) => Some(TimeValue::Text(text.clone())),
        BarTime::Number(value) => Some(TimeValue::Number(*value)),
        BarTime::Bool(flag) => Some(TimeValue::Other(flag.to_string())),
        BarTime::Null => Some(TimeValue::Other("null".to_owned())),
        BarTime::Missing | BarTime::Other => None,
    }
}
