//! 확대·이동·크로스헤어 등 화면 상태와 그 전이.
//!
//! 원본 lightweight-charts의 `barSpacing`·`logicalRange`를 그대로 재현하는 것이
//! 아니라, 렌더러가 직접 정의한 결정적 모델이다(README의 "미검증 범위" 참고).

use serde_json::{Map, Value};

use crate::frame::{Frame, TimeValue};
use crate::geom::{fit_spacing, plot_rect, Plot, Viewport, MAX_BODY_WIDTH};

pub const DEFAULT_SCROLL_BARS: f64 = 2.0;
pub const MIN_BAR_SPACING: f64 = 0.5;
pub const MAX_BAR_SPACING: f64 = 200.0;
/// 휠 deltaY 1당 확대 지수. `spacing *= exp(-deltaY * ZOOM_PER_DELTA)`.
pub const ZOOM_PER_DELTA: f64 = 0.0015;
/// 한 번의 휠 이벤트가 바꿀 수 있는 배율 범위.
pub const ZOOM_EVENT_MIN_FACTOR: f64 = 0.25;
pub const ZOOM_EVENT_MAX_FACTOR: f64 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrosshairPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// `None`이면 화면 폭에 맞춰 자동으로 정한다.
    pub bar_spacing: Option<f64>,
    /// `None`이면 [`DEFAULT_SCROLL_BARS`].
    pub scroll_bars: Option<f64>,
    pub selected_time: Option<TimeValue>,
    pub crosshair: Option<CrosshairPoint>,
    pub show_marks: bool,
    pub mark_strategy: String,
    pub show_lines: bool,
    pub price_min: Option<f64>,
    pub price_max: Option<f64>,
}

impl Default for View {
    fn default() -> Self {
        View {
            bar_spacing: None,
            scroll_bars: None,
            selected_time: None,
            crosshair: None,
            show_marks: true,
            mark_strategy: "A".to_owned(),
            show_lines: true,
            price_min: None,
            price_max: None,
        }
    }
}

fn finite_option(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

impl View {
    pub fn from_json_str(text: &str) -> Result<Self, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(View::default());
        }
        let value: Value = serde_json::from_str(trimmed)
            .map_err(|error| format!("view JSON을 읽지 못했습니다: {error}"))?;
        Self::from_json(&value)
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let Some(object) = value.as_object() else {
            return Err("view JSON은 객체여야 합니다.".to_owned());
        };
        let mut view = View::default();
        view.apply_object(object)?;
        Ok(view)
    }

    fn apply_object(&mut self, object: &Map<String, Value>) -> Result<(), String> {
        if let Some(value) = object.get("barSpacing") {
            self.bar_spacing = match value {
                Value::Null => None,
                other => Some(finite_option(Some(other)).ok_or("barSpacing은 수여야 합니다.")?),
            };
        }
        if let Some(value) = object.get("scrollBars") {
            self.scroll_bars = match value {
                Value::Null => None,
                other => Some(finite_option(Some(other)).ok_or("scrollBars는 수여야 합니다.")?),
            };
        }
        if let Some(value) = object.get("selectedTime") {
            self.selected_time = TimeValue::from_json(Some(value));
        }
        if let Some(value) = object.get("crosshair") {
            self.crosshair = match value {
                Value::Null => None,
                Value::Object(point) => {
                    let x = finite_option(point.get("x")).ok_or("crosshair.x는 수여야 합니다.")?;
                    let y = finite_option(point.get("y")).ok_or("crosshair.y는 수여야 합니다.")?;
                    Some(CrosshairPoint { x, y })
                }
                _ => return Err("crosshair는 객체 또는 null이어야 합니다.".to_owned()),
            };
        }
        if let Some(value) = object.get("showMarks") {
            self.show_marks = value.as_bool().ok_or("showMarks는 불리언이어야 합니다.")?;
        }
        if let Some(value) = object.get("markStrategy") {
            self.mark_strategy = value
                .as_str()
                .ok_or("markStrategy는 문자열이어야 합니다.")?
                .to_owned();
        }
        if let Some(value) = object.get("showLines") {
            self.show_lines = value.as_bool().ok_or("showLines는 불리언이어야 합니다.")?;
        }
        if let Some(value) = object.get("priceMin") {
            self.price_min = match value {
                Value::Null => None,
                other => Some(finite_option(Some(other)).ok_or("priceMin은 수여야 합니다.")?),
            };
        }
        if let Some(value) = object.get("priceMax") {
            self.price_max = match value {
                Value::Null => None,
                other => Some(finite_option(Some(other)).ok_or("priceMax은 수여야 합니다.")?),
            };
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "barSpacing": self.bar_spacing,
            "scrollBars": self.scroll_bars,
            "selectedTime": self.selected_time.as_ref().map(TimeValue::to_json),
            "crosshair": self.crosshair.map(|point| serde_json::json!({
                "x": point.x,
                "y": point.y,
            })),
            "showMarks": self.show_marks,
            "markStrategy": self.mark_strategy,
            "showLines": self.show_lines,
            "priceMin": self.price_min,
            "priceMax": self.price_max,
        })
    }

    /// 자동 배율을 포함한 실제 봉 간격.
    pub fn spacing(&self, plot: &Plot, candle_count: usize) -> f64 {
        self.bar_spacing
            .unwrap_or_else(|| fit_spacing(*plot, candle_count))
            .clamp(MIN_BAR_SPACING, MAX_BAR_SPACING)
    }

    pub fn scroll(&self, _plot: &Plot) -> f64 {
        self.scroll_bars.unwrap_or(DEFAULT_SCROLL_BARS)
    }

    pub fn viewport(&self, plot: &Plot, candle_count: usize) -> Viewport {
        Viewport::new(
            *plot,
            candle_count,
            self.spacing(plot, candle_count),
            self.scroll(plot),
        )
    }

    pub fn viewport_for_size(&self, width: f64, height: f64, candle_count: usize) -> Viewport {
        self.viewport(&plot_rect(width, height), candle_count)
    }

    pub fn effective_selected_time(&self, frame: &Frame) -> Option<TimeValue> {
        self.selected_time
            .clone()
            .or_else(|| frame.last_time().cloned())
    }

    /// 오른쪽 여백을 봉 수 범위 안으로 제한한다.
    pub fn clamp_scroll(&mut self, plot: &Plot, candle_count: usize) {
        let spacing = self.spacing(plot, candle_count);
        let mut scroll = self.scroll(plot);
        if !scroll.is_finite() {
            scroll = DEFAULT_SCROLL_BARS;
        }
        let max_scroll = if plot.width() > 0.0 && spacing > 0.0 {
            (plot.width() / spacing).max(0.0)
        } else {
            DEFAULT_SCROLL_BARS
        };
        let min_scroll = if candle_count > 0 {
            -((candle_count as f64) - 1.0)
        } else {
            0.0
        };
        self.scroll_bars = Some(scroll.clamp(min_scroll, max_scroll));
        let spacing = self.spacing(plot, candle_count);
        if !spacing.is_finite() || spacing <= 0.0 {
            self.bar_spacing = Some(8.0);
        } else if spacing > MAX_BODY_WIDTH * 8.0 {
            // 배율 상한은 확대 상태를 오래 유지하지 않도록 한 번만 제한한다.
            self.bar_spacing = Some(spacing.min(MAX_BAR_SPACING));
        }
    }

    /// 휠 확대. `cursor_x` 아래의 봉 인덱스를 고정한다.
    pub fn zoom(&mut self, delta_y: f64, cursor_x: f64, plot: &Plot, candle_count: usize) -> bool {
        if !delta_y.is_finite() || candle_count == 0 {
            return false;
        }
        let viewport = self.viewport(plot, candle_count);
        let spacing = viewport.bar_spacing;
        if !spacing.is_finite() || spacing <= 0.0 {
            return false;
        }
        let factor = (-delta_y * ZOOM_PER_DELTA)
            .exp()
            .clamp(ZOOM_EVENT_MIN_FACTOR, ZOOM_EVENT_MAX_FACTOR);
        let new_spacing = (spacing * factor).clamp(MIN_BAR_SPACING, MAX_BAR_SPACING);
        if (new_spacing - spacing).abs() < f64::EPSILON {
            return false;
        }
        let anchor = viewport.index_for_x(cursor_x);
        let last = candle_count as f64 - 1.0;
        let new_scroll = (plot.right - cursor_x) / new_spacing - (last - anchor);
        self.bar_spacing = Some(new_spacing);
        self.scroll_bars = Some(new_scroll);
        self.clamp_scroll(plot, candle_count);
        true
    }

    /// 드래그 이동. `dx`만큼 차트 내용이 움직인다.
    pub fn pan(&mut self, dx: f64, plot: &Plot, candle_count: usize) -> bool {
        if !dx.is_finite() || dx == 0.0 || candle_count == 0 {
            return false;
        }
        let viewport = self.viewport(plot, candle_count);
        if viewport.bar_spacing <= 0.0 {
            return false;
        }
        self.scroll_bars = Some(viewport.scroll_bars - dx / viewport.bar_spacing);
        self.clamp_scroll(plot, candle_count);
        true
    }

    pub fn reset(&mut self) {
        self.bar_spacing = None;
        self.scroll_bars = None;
        self.crosshair = None;
    }

    /// 화면 크기나 프레임이 바뀐 뒤에도 유효한 상태로 만든다.
    pub fn normalize(&mut self, plot: &Plot, candle_count: usize) {
        if let Some(spacing) = self.bar_spacing {
            if !spacing.is_finite() {
                self.bar_spacing = None;
            } else {
                self.bar_spacing = Some(spacing.clamp(MIN_BAR_SPACING, MAX_BAR_SPACING));
            }
        }
        if let Some(scroll) = self.scroll_bars {
            if !scroll.is_finite() {
                self.scroll_bars = None;
            }
        }
        self.clamp_scroll(plot, candle_count);
    }
}
