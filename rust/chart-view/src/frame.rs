//! Frame selection, time presets, observation transitions and marker labels.
//!
//! Ported from `results/dashboard/chart-util.js`. The original returns `null`
//! or `undefined` in several places; the typed API keeps the difference where
//! it is observable (`BarTime::Missing`), and the JSON dispatch renders
//! `undefined` as `null` because JSON has no `undefined`.

use serde::Serialize;
use serde_json::Value;

use crate::time::{bar_date_val, set_month_local, BarTime, TimeError, TimeZone};

/// The five intraday timeframes that may be supplied by a separate frame.
pub const INTRADAY_TFS: [&str; 6] = ["M5", "M15", "M30", "H1", "H2", "H4"];

pub fn is_intraday_tf(tf: &str) -> bool {
    INTRADAY_TFS.contains(&tf)
}

pub fn meta_key(symbol: &str, tf: &str) -> String {
    format!("{symbol}#{tf}")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Candle {
    pub time: BarTime,
}

/// The subset of a chart frame this library reasons about.
///
/// `candles` is empty when the original property is absent, null, or not an
/// array; all three make `validFrame` false and `latestTime` null. The normal
/// chart domain only contains arrays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub symbol: Option<String>,
    pub candles: Vec<Candle>,
    pub tf: Option<String>,
    pub weekly: Option<Box<Frame>>,
    pub monthly: Option<Box<Frame>>,
    pub h4: Option<Box<Frame>>,
}

impl Frame {
    pub fn from_json(value: &Value) -> Self {
        let Some(obj) = value.as_object() else {
            return Frame::default();
        };
        let candles = obj
            .get("candles")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|item| Candle {
                        time: BarTime::from_json(item.get("time")),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let nested = |key: &str| {
            obj.get(key)
                .filter(|v| v.is_object())
                .map(|v| Box::new(Frame::from_json(v)))
        };
        Frame {
            symbol: obj
                .get("symbol")
                .and_then(Value::as_str)
                .map(str::to_string),
            candles,
            tf: obj.get("tf").and_then(Value::as_str).map(str::to_string),
            weekly: nested("weekly"),
            monthly: nested("monthly"),
            h4: nested("h4"),
        }
    }

    pub fn valid(&self) -> bool {
        self.symbol.is_some() && !self.candles.is_empty()
    }

    pub fn latest_time(&self) -> BarTime {
        self.candles
            .last()
            .map(|c| c.time.clone())
            .unwrap_or(BarTime::Null)
    }

    pub fn bidx_of(&self, time: &BarTime) -> i64 {
        self.candles
            .iter()
            .position(|c| c.time.strict_eq(time))
            .map(|i| i as i64)
            .unwrap_or(-1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSource {
    Root,
    Weekly,
    Monthly,
    H4,
    Intraday,
}

impl FrameSource {
    pub fn as_str(self) -> &'static str {
        match self {
            FrameSource::Root => "root",
            FrameSource::Weekly => "weekly",
            FrameSource::Monthly => "monthly",
            FrameSource::H4 => "h4",
            FrameSource::Intraday => "intraday",
        }
    }
}

pub fn valid_frame(frame: &Frame) -> bool {
    frame.valid()
}

pub fn latest_time(frame: &Frame) -> BarTime {
    frame.latest_time()
}

/// Port of `selectFrame(payload, tf, intraday)`.
///
/// Missing weekly/monthly/intraday frames become `None`; they never fall back
/// to another timeframe.
pub fn select_frame<'a>(
    payload: Option<&'a Frame>,
    tf: &str,
    intraday: Option<&'a Frame>,
) -> Option<(&'a Frame, FrameSource)> {
    let payload = payload?;
    if tf == "W" {
        return payload.weekly.as_deref().map(|f| (f, FrameSource::Weekly));
    }
    if tf == "M" {
        return payload
            .monthly
            .as_deref()
            .map(|f| (f, FrameSource::Monthly));
    }
    if is_intraday_tf(tf) {
        if let Some(frame) = intraday {
            return Some((frame, FrameSource::Intraday));
        }
        if payload.tf.as_deref() == Some(tf) {
            return Some((payload, FrameSource::Root));
        }
        if tf == "H4" {
            return payload.h4.as_deref().map(|f| (f, FrameSource::H4));
        }
        return None;
    }
    if tf == "D" {
        return Some((payload, FrameSource::Root));
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeStart {
    pub index: usize,
    pub invalid_latest: bool,
    pub invalid_candle_times: usize,
}

fn count_invalid(zone: TimeZone, candles: &[Candle]) -> Result<usize, TimeError> {
    let mut count = 0;
    for candle in candles {
        if bar_date_val(zone, &candle.time)?.is_none() {
            count += 1;
        }
    }
    Ok(count)
}

/// Port of `rangeStartIdx(frame, preset)`.
///
/// `preset` is a string in the original; missing/null/unknown presets use the
/// three-month default. `ALL` returns index 0 without touching dates. Invalid
/// bar dates compare false in JavaScript and are counted, not silently
/// substituted. A real date outside the supported zone range is an error.
pub fn range_start_idx(
    zone: TimeZone,
    frame: &Frame,
    preset: Option<&str>,
) -> Result<RangeStart, TimeError> {
    range_start_idx_times(zone, &frame.candles, preset)
}

pub fn range_start_idx_times(
    zone: TimeZone,
    candles: &[Candle],
    preset: Option<&str>,
) -> Result<RangeStart, TimeError> {
    if candles.is_empty() {
        return Ok(RangeStart {
            index: 0,
            invalid_latest: false,
            invalid_candle_times: 0,
        });
    }
    if preset == Some("ALL") {
        return Ok(RangeStart {
            index: 0,
            invalid_latest: false,
            invalid_candle_times: 0,
        });
    }
    let months: i32 = match preset {
        Some("1M") => 1,
        Some("3M") => 3,
        Some("6M") => 6,
        Some("1Y") => 12,
        _ => 3,
    };
    let invalid_candle_times = count_invalid(zone, candles)?;
    let latest = candles
        .last()
        .map(|c| c.time.clone())
        .unwrap_or(BarTime::Null);
    let Some(latest_ms) = bar_date_val(zone, &latest)? else {
        return Ok(RangeStart {
            index: 0,
            invalid_latest: true,
            invalid_candle_times,
        });
    };
    let start = set_month_local(zone, latest_ms, -months)?;
    for (index, candle) in candles.iter().enumerate() {
        if let Some(ms) = bar_date_val(zone, &candle.time)? {
            if ms >= start {
                return Ok(RangeStart {
                    index,
                    invalid_latest: false,
                    invalid_candle_times,
                });
            }
        }
    }
    Ok(RangeStart {
        index: 0,
        invalid_latest: false,
        invalid_candle_times,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Transition {
    pub i: usize,
    pub m: Value,
}

fn status_of(marker: &Value) -> Option<BarTime> {
    let obj = marker.as_object()?;
    let status = obj.get("statusId")?;
    let value = BarTime::from_json(Some(status));
    value.is_truthy().then_some(value)
}

/// Port of `obsTransitions(arr)`.
///
/// Entries that are not objects, or whose `statusId` is falsy, are skipped and
/// do not update the previous state.
pub fn obs_transitions(markers: &[Value]) -> Vec<Transition> {
    let mut out = Vec::new();
    let mut prev: Option<BarTime> = None;
    for (i, marker) in markers.iter().enumerate() {
        let Some(status) = status_of(marker) else {
            continue;
        };
        let changed = prev.as_ref().is_none_or(|p| !p.strict_eq(&status));
        if changed {
            out.push(Transition {
                i,
                m: marker.clone(),
            });
        }
        prev = Some(status);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsLabel {
    pub i: usize,
    pub m: Value,
    pub show_text: bool,
}

/// Port of `pickObsLabels(f, arr, selIdx)`.
///
/// The full-history transitions are sampled at least 12 bars apart; the
/// selected bar is added without moving that sample. Viewport changes never
/// enter this function.
pub fn pick_obs_labels(markers: &[Value], selected_index: Option<usize>) -> Vec<ObsLabel> {
    let transitions = obs_transitions(markers);
    let mut chosen = std::collections::BTreeSet::new();
    let mut last_marker: Option<usize> = None;
    for transition in &transitions {
        let keep = last_marker.is_none_or(|last| transition.i >= last + 12);
        if keep {
            chosen.insert(transition.i);
            last_marker = Some(transition.i);
        }
    }
    if let Some(index) = selected_index {
        if index < markers.len() {
            chosen.insert(index);
        }
    }
    let mut last_text: Option<usize> = None;
    chosen
        .into_iter()
        .map(|i| {
            let show_text =
                selected_index == Some(i) || last_text.is_none_or(|last| i >= last + 12);
            if show_text {
                last_text = Some(i);
            }
            ObsLabel {
                i,
                m: markers.get(i).cloned().unwrap_or(Value::Null),
                show_text,
            }
        })
        .collect()
}

/// Port of `bidxOf(f, t)` with JavaScript strict equality.
pub fn bidx_of(frame: &Frame, time: &BarTime) -> i64 {
    frame.bidx_of(time)
}
