//! Marker text placement and collision filtering.
//!
//! Ported from `results/dashboard/chart-layout.js`. Coordinates and text
//! widths are measurements supplied by the caller; this module never touches a
//! canvas or a chart library.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Map, Value};

use crate::time::BarTime;

#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub time: BarTime,
    pub position: BarTime,
    pub shape: Option<Value>,
    pub text: Option<String>,
    /// Fields such as `color` and `size` that `arrange` must preserve.
    pub extra: BTreeMap<String, Value>,
}

impl Marker {
    pub fn new(time: BarTime) -> Self {
        Self {
            time,
            position: BarTime::Missing,
            shape: None,
            text: None,
            extra: BTreeMap::new(),
        }
    }

    pub fn from_json(value: &Value) -> Result<Self, LayoutError> {
        let Some(obj) = value.as_object() else {
            return Err(LayoutError::InvalidMarker);
        };
        let text = match obj.get("text") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err(LayoutError::UnsupportedText),
        };
        let mut extra = BTreeMap::new();
        for (key, value) in obj {
            if !matches!(key.as_str(), "time" | "position" | "shape" | "text") {
                extra.insert(key.clone(), value.clone());
            }
        }
        Ok(Marker {
            time: BarTime::from_json(obj.get("time")),
            position: BarTime::from_json(obj.get("position")),
            shape: obj.get("shape").cloned(),
            text,
            extra,
        })
    }

    pub fn is_circle(&self) -> bool {
        self.shape.as_ref().and_then(Value::as_str) == Some("circle")
    }

    /// JSON object in a stable field order. A missing `time`/`position` stays
    /// absent; an explicit null stays null. `text` is always present because
    /// the original spreads the marker and then writes `text: ''`.
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        if self.time != BarTime::Missing {
            map.insert("time".to_string(), self.time.to_json());
        }
        if self.position != BarTime::Missing {
            map.insert("position".to_string(), self.position.to_json());
        }
        if let Some(shape) = &self.shape {
            map.insert("shape".to_string(), shape.clone());
        }
        map.insert(
            "text".to_string(),
            Value::String(self.text.clone().unwrap_or_default()),
        );
        for (key, value) in &self.extra {
            map.insert(key.clone(), value.clone());
        }
        Value::Object(map)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutIcon {
    pub lane: BarTime,
    pub x: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutBox {
    pub lane: BarTime,
    pub left: f64,
    pub right: f64,
    pub time: BarTime,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutResult {
    pub markers: Vec<Marker>,
    pub boxes: Vec<LayoutBox>,
    pub icons: Vec<LayoutIcon>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    CoordinateCount { markers: usize, coordinates: usize },
    InvalidMarker,
    UnsupportedText,
    NonFiniteMeasurement(String),
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LayoutError::CoordinateCount {
                markers,
                coordinates,
            } => write!(
                f,
                "coordinate count {coordinates} does not match marker count {markers}"
            ),
            LayoutError::InvalidMarker => write!(f, "marker must be an object"),
            LayoutError::UnsupportedText => {
                write!(f, "marker text must be a string, null, or absent")
            }
            LayoutError::NonFiniteMeasurement(text) => {
                write!(f, "text measurement for {text:?} is not finite")
            }
        }
    }
}

impl std::error::Error for LayoutError {}

struct Candidate {
    index: usize,
    x: f64,
    priority: u32,
}

struct Kept {
    index: usize,
    x: f64,
    lane: BarTime,
    marker: Marker,
}

/// Port of `arrange(markers, { coordinate, width, selectedTime, measure })`.
///
/// `coordinates[i]` is the chart coordinate for `markers[i]`; `None` means the
/// coordinate was not finite (the original uses `Number.isFinite`). `measure`
/// is the caller's text width function. A missing/non-finite width is an
/// explicit error rather than a silent placeholder.
pub fn arrange<M>(
    markers: &[Marker],
    width: f64,
    selected_time: Option<&BarTime>,
    coordinates: &[Option<f64>],
    measure: M,
) -> Result<LayoutResult, LayoutError>
where
    M: Fn(&str) -> f64,
{
    if coordinates.len() != markers.len() {
        return Err(LayoutError::CoordinateCount {
            markers: markers.len(),
            coordinates: coordinates.len(),
        });
    }
    let mut candidates: Vec<Candidate> = Vec::new();
    for (index, marker) in markers.iter().enumerate() {
        let Some(x) = coordinates[index] else {
            continue;
        };
        if !(x.is_finite() && x >= 8.0 && x <= width - 8.0) {
            continue;
        }
        let selected = match selected_time {
            Some(time) => time.strict_eq(&marker.time),
            // `selectedTime: undefined`; a missing marker time is undefined
            // too, so JavaScript's `===` matches it.
            None => marker.time == BarTime::Missing,
        };
        let priority = (if selected { 4 } else { 0 }) + (if marker.is_circle() { 0 } else { 2 });
        candidates.push(Candidate { index, x, priority });
    }
    candidates.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.index.cmp(&b.index))
    });

    let mut icons: Vec<LayoutIcon> = Vec::new();
    let mut kept: Vec<Kept> = Vec::new();
    for candidate in &candidates {
        let marker = &markers[candidate.index];
        let lane = marker.position.clone();
        let collides = icons
            .iter()
            .any(|icon| icon.lane.strict_eq(&lane) && (icon.x - candidate.x).abs() < 18.0);
        if collides {
            continue;
        }
        icons.push(LayoutIcon {
            lane: lane.clone(),
            x: candidate.x,
        });
        kept.push(Kept {
            index: candidate.index,
            x: candidate.x,
            lane,
            marker: Marker {
                text: Some(String::new()),
                ..marker.clone()
            },
        });
    }

    let mut boxes: Vec<LayoutBox> = Vec::new();
    for item in &mut kept {
        let original = &markers[item.index];
        let Some(text) = original.text.as_ref().filter(|text| !text.is_empty()) else {
            continue;
        };
        let measured = measure(text);
        if !measured.is_finite() {
            return Err(LayoutError::NonFiniteMeasurement(text.clone()));
        }
        let half = measured / 2.0 + 6.0;
        let left = item.x - half;
        let right = item.x + half;
        if left < 4.0 || right > width - 4.0 {
            continue;
        }
        let overlaps_box = boxes
            .iter()
            .any(|b| b.lane.strict_eq(&item.lane) && left < b.right + 8.0 && right > b.left - 8.0);
        if overlaps_box {
            continue;
        }
        let overlaps_icon = icons.iter().any(|icon| {
            icon.lane.strict_eq(&item.lane)
                && icon.x != item.x
                && icon.x >= left - 8.0
                && icon.x <= right + 8.0
        });
        if overlaps_icon {
            continue;
        }
        item.marker.text = Some(text.clone());
        boxes.push(LayoutBox {
            lane: item.lane.clone(),
            left,
            right,
            time: original.time.clone(),
        });
    }

    kept.sort_by_key(|item| item.index);
    Ok(LayoutResult {
        markers: kept.into_iter().map(|item| item.marker).collect(),
        boxes,
        icons,
    })
}
