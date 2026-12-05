//! State transitions for the chart's pointer, keyboard, zoom and resize
//! handlers, ported from the `initChart` handler block in
//! `results/dashboard/chart-first.html`.
//!
//! The module returns effects; it does not paint, schedule frames, or touch a
//! chart. The renderer decides how to perform them. Hover never changes the
//! selected bar or the judgment; only a click (not dragged) and the arrow keys
//! do.

use serde::Serialize;

use crate::frame::{range_start_idx_times, Candle, RangeStart};
use crate::time::{js_round, BarTime, TimeError, TimeZone};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct LogicalRange {
    pub from: f64,
    pub to: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChartOptions {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum Effect {
    #[serde(rename = "paintCandleReadout")]
    PaintCandleReadout {
        tag: String,
        time: BarTime,
        index: usize,
    },
    #[serde(rename = "paintSelLine")]
    PaintSelLine,
    #[serde(rename = "restoreObsPreview")]
    RestoreObsPreview,
    #[serde(rename = "renderAll")]
    RenderAll { reset: bool },
    #[serde(rename = "renderMarkers")]
    RenderMarkers,
    #[serde(rename = "scheduleMarkers")]
    ScheduleMarkers,
    #[serde(rename = "paintPreset")]
    PaintPreset,
    #[serde(rename = "clickGrounds")]
    ClickGrounds,
    #[serde(rename = "preventDefault")]
    PreventDefault,
    #[serde(rename = "applyOptions")]
    ApplyOptions { options: ChartOptions },
    #[serde(rename = "setLogicalRange")]
    SetLogicalRange { range: LogicalRange },
    #[serde(rename = "setVisibleTimeRange")]
    SetVisibleTimeRange { from: BarTime, to: BarTime },
    #[serde(rename = "fitContent")]
    FitContent,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionSnapshot {
    pub selected_as_of: BarTime,
    pub preset: String,
    pub prog_until: f64,
    pub dragged: bool,
    pub hover_time: BarTime,
    pub marker_raf_pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readout {
    Latest,
    Preview(usize),
    Selection,
}

#[derive(Clone, Debug)]
pub struct ChartInteraction {
    selected_as_of: BarTime,
    preset: String,
    prog_until: f64,
    dragged: bool,
    gesture_start: Option<Point>,
    hover_time: BarTime,
    marker_raf_pending: bool,
    readout: Readout,
}

impl ChartInteraction {
    pub fn new(preset: impl Into<String>) -> Self {
        Self {
            selected_as_of: BarTime::Null,
            preset: preset.into(),
            prog_until: 0.0,
            dragged: false,
            gesture_start: None,
            hover_time: BarTime::Null,
            marker_raf_pending: false,
            readout: Readout::Latest,
        }
    }

    pub fn selected_as_of(&self) -> &BarTime {
        &self.selected_as_of
    }

    pub fn set_selected_as_of(&mut self, time: BarTime) {
        self.selected_as_of = time;
    }

    pub fn set_prog_until(&mut self, value: f64) {
        self.prog_until = value;
    }

    pub fn set_marker_raf_pending(&mut self, value: bool) {
        self.marker_raf_pending = value;
    }

    pub fn set_dragged(&mut self, value: bool) {
        self.dragged = value;
    }

    pub fn preset(&self) -> &str {
        &self.preset
    }

    pub fn prog_until(&self) -> f64 {
        self.prog_until
    }

    pub fn dragged(&self) -> bool {
        self.dragged
    }

    pub fn snapshot(&self) -> InteractionSnapshot {
        InteractionSnapshot {
            selected_as_of: self.selected_as_of.clone(),
            preset: self.preset.clone(),
            prog_until: self.prog_until,
            dragged: self.dragged,
            hover_time: self.hover_time.clone(),
            marker_raf_pending: self.marker_raf_pending,
        }
    }

    pub fn as_of_idx(&self, times: &[BarTime]) -> isize {
        if !self.selected_as_of.is_truthy() {
            return times.len() as isize - 1;
        }
        times
            .iter()
            .position(|time| time.strict_eq(&self.selected_as_of))
            .map(|i| i as isize)
            .unwrap_or(times.len() as isize - 1)
    }

    pub fn pointer_down(&mut self, x: f64, y: f64) {
        self.gesture_start = Some(Point { x, y });
        self.dragged = false;
    }

    /// Returns whether this move crossed the five-pixel drag threshold.
    pub fn pointer_move(&mut self, x: f64, y: f64) -> bool {
        let Some(start) = self.gesture_start else {
            return false;
        };
        if (x - start.x).hypot(y - start.y) > 5.0 {
            self.dragged = true;
        }
        self.dragged
    }

    pub fn pointer_up(&mut self) {
        self.gesture_start = None;
    }

    pub fn pointer_cancel(&mut self) {
        self.gesture_start = None;
        self.dragged = true;
    }

    /// `chart.subscribeClick`; a drag suppresses selection.
    pub fn click(&mut self, times: Option<&[BarTime]>, time: Option<&BarTime>) -> Vec<Effect> {
        if self.dragged {
            return Vec::new();
        }
        let Some(time) = time.filter(|t| t.is_truthy()) else {
            return Vec::new();
        };
        let Some(times) = times else {
            return Vec::new();
        };
        if !times.iter().any(|candidate| candidate.strict_eq(time)) {
            return Vec::new();
        }
        self.selected_as_of = time.clone();
        vec![Effect::RenderAll { reset: false }]
    }

    /// `chart.subscribeCrosshairMove`; hover is a readout preview only.
    pub fn crosshair(&mut self, times: Option<&[BarTime]>, time: Option<&BarTime>) -> Vec<Effect> {
        let Some(times) = times else {
            self.hover_time = BarTime::Null;
            self.readout = Readout::Selection;
            return vec![Effect::PaintSelLine, Effect::RestoreObsPreview];
        };
        let Some(time) = time.filter(|t| t.is_truthy()) else {
            self.hover_time = BarTime::Null;
            self.readout = Readout::Selection;
            return vec![Effect::PaintSelLine, Effect::RestoreObsPreview];
        };
        if let Some(index) = times.iter().position(|candidate| candidate.strict_eq(time)) {
            self.hover_time = time.clone();
            self.readout = Readout::Preview(index);
            vec![Effect::PaintCandleReadout {
                tag: "미리보기".to_string(),
                time: time.clone(),
                index,
            }]
        } else {
            self.hover_time = BarTime::Null;
            self.readout = Readout::Selection;
            vec![Effect::PaintSelLine]
        }
    }

    /// Keyboard fallback: ArrowLeft/ArrowRight move the selected bar one step,
    /// Enter opens the grounds panel.
    pub fn key(&mut self, times: Option<&[BarTime]>, key: &str) -> Vec<Effect> {
        let Some(times) = times else {
            return Vec::new();
        };
        if times.is_empty() {
            return Vec::new();
        }
        let mut i = self.as_of_idx(times);
        match key {
            "ArrowLeft" => i = (i - 1).max(0),
            "ArrowRight" => i = (i + 1).min(times.len() as isize - 1),
            "Enter" => {
                return vec![Effect::ClickGrounds, Effect::PreventDefault];
            }
            _ => return Vec::new(),
        }
        let index = i.max(0) as usize;
        self.selected_as_of = times[index].clone();
        vec![Effect::RenderAll { reset: false }, Effect::PreventDefault]
    }

    /// `zoom(factor)` over the visible logical range: keep the center, scale
    /// the half-width. The original does not clamp the result.
    pub fn zoom(factor: f64, range: Option<LogicalRange>) -> Option<LogicalRange> {
        let range = range?;
        let center = (range.from + range.to) / 2.0;
        let half = (range.to - range.from) / 2.0 * factor;
        Some(LogicalRange {
            from: center - half,
            to: center + half,
        })
    }

    /// ResizeObserver callback. It is not treated as user movement: the
    /// programmatic guard is extended, the logical range is restored, and a
    /// marker render is scheduled.
    pub fn resize(
        &mut self,
        now_ms: f64,
        width: f64,
        height: f64,
        range: Option<LogicalRange>,
    ) -> Vec<Effect> {
        self.prog_until = self.prog_until.max(now_ms + 300.0);
        let options = ChartOptions {
            width,
            height: js_round(height),
        };
        let mut effects = vec![Effect::ApplyOptions { options }];
        if let Some(range) = range {
            effects.push(Effect::SetLogicalRange { range });
        }
        effects.extend(self.schedule_markers());
        effects
    }

    /// Visible time range callback. Programmatic changes and frames without
    /// candles only repaint markers; a real user pan switches to `custom`.
    pub fn visible_time_range_changed(&mut self, now_ms: f64, has_candles: bool) -> Vec<Effect> {
        if now_ms < self.prog_until || !has_candles {
            return vec![Effect::RenderMarkers];
        }
        let mut effects = Vec::new();
        if self.preset != "custom" {
            self.preset = "custom".to_string();
            effects.push(Effect::PaintPreset);
        }
        effects.push(Effect::RenderMarkers);
        effects
    }

    pub fn visible_logical_range_changed(&mut self) -> Vec<Effect> {
        self.schedule_markers()
    }

    pub fn size_changed(&mut self) -> Vec<Effect> {
        self.schedule_markers()
    }

    /// Coalesce marker renders onto the next animation frame.
    pub fn schedule_markers(&mut self) -> Vec<Effect> {
        if self.marker_raf_pending {
            return Vec::new();
        }
        self.marker_raf_pending = true;
        vec![Effect::ScheduleMarkers]
    }

    pub fn flush_markers(&mut self) -> Vec<Effect> {
        if !self.marker_raf_pending {
            return Vec::new();
        }
        self.marker_raf_pending = false;
        vec![Effect::RenderMarkers]
    }

    pub fn begin_reset(&mut self, now_ms: f64) {
        self.prog_until = now_ms + 1500.0;
    }

    /// `applyPresetRange` for the time-preset buttons. `custom` is left alone.
    pub fn apply_preset_range(
        &mut self,
        zone: TimeZone,
        times: Option<&[BarTime]>,
        now_ms: f64,
    ) -> Result<Vec<Effect>, TimeError> {
        let Some(times) = times else {
            return Ok(Vec::new());
        };
        if times.is_empty() || self.preset == "custom" {
            return Ok(Vec::new());
        }
        let candles: Vec<Candle> = times.iter().cloned().map(|time| Candle { time }).collect();
        let start: RangeStart = range_start_idx_times(zone, &candles, Some(&self.preset))?;
        self.prog_until = now_ms + 1500.0;
        if self.preset == "ALL" {
            return Ok(vec![Effect::FitContent]);
        }
        let from = times
            .get(start.index)
            .cloned()
            .unwrap_or_else(|| times[0].clone());
        let to = times.last().cloned().unwrap_or(BarTime::Null);
        Ok(vec![Effect::SetVisibleTimeRange { from, to }])
    }
}
