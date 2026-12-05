//! 한 번의 그리기에 필요한 모든 픽셀 좌표를 계산한다.
//!
//! 이 모듈은 DOM·캔버스에 접근하지 않는다. `web_sys` 그리기 코드와 네이티브
//! 시험이 **같은 장면(scene)** 을 사용하므로, 화면에서 보이는 위치를 x86 시험에서
//! 숫자로 검증할 수 있다.
//!
//! **원본 대조 불가 표시**: lightweight-charts 내부 좌표·눈금은 공개 API 기록이
//! 없어 원본과 픽셀 단위로 비교하지 않는다. 장면 계산의 검증은 결정성과 기하
//! 관계(순서·단조성·간격)로 한다.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::frame::{Frame, Ohlc, TimeValue};
use crate::geom::{
    auto_price_bounds, body_width, candle_shape, js_round, normalize_price_bounds, plot_rect,
    price_to_y, visible_range, y_to_price, CandleShape, Plot, Rect, Viewport, VisibleRange,
};
use crate::markers::{place, MarkerLayout};
use crate::overlays::{resolve_index, Hatch, OverlayShape};
use crate::ticks::{
    format_price, format_time_label, price_ticks, span_days, time_labels, PriceTick, TimeLabel,
};
use crate::view::{CrosshairPoint, View};

/// 차트 색. `results/dashboard/chart-theme.js`의 색과 같은 값을 쓴다.
pub mod theme {
    pub const BACKGROUND: &str = "#151a22";
    pub const TEXT: &str = "#abb8cc";
    pub const GRID: &str = "#262e3c";
    pub const BORDER: &str = "#364051";
    pub const CROSSHAIR: &str = "#73839a";
    pub const CROSSHAIR_LABEL: &str = "#344155";
    pub const UP: &str = "#ff777f";
    pub const DOWN: &str = "#75aaff";
    pub const SELECTED: &str = "#f1b65d";
    pub const MUTED: &str = "#8996aa";
    /// 원본 `chart-theme.js`의 `volumeUp`/`volumeDown`(rgba)을 배경 위에 합성한
    /// 값이다. 캔버스 알파 합성 대신 고정 색을 써서 픽셀 단언이 결정적이다.
    pub const VOLUME_UP: &str = "#964d55";
    pub const VOLUME_DOWN: &str = "#4a699c";
    pub const BADGE_BACKGROUND: &str = "#344155";
    /// 원본 `renderMarkers`의 휩소 강조색.
    pub const WHIP: &str = "#f1b65d";

    pub fn line_color(key: &str) -> &'static str {
        match key {
            "sma20" => "#9cafff",
            "sma60" => "#f1b65d",
            "sma120" => "#bf9bff",
            "sma200" => "#65cdb6",
            _ => "#8996aa",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point2 {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedLine {
    pub key: String,
    pub color: String,
    /// 끊긴 구간은 별도 선분 목록으로 나눈다.
    pub segments: Vec<Vec<Point2>>,
    pub skipped_points: usize,
}

/// 화면에 그릴 마커. 아이콘 좌표 y와 문자 기준선 y는 가격 축이 정해진 뒤
/// 장면에서 계산한다.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneMarker {
    pub time: TimeValue,
    pub position: String,
    pub shape: String,
    pub color: String,
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub text_y: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneMarkers {
    pub markers: Vec<SceneMarker>,
    pub boxes: Vec<chart_view::LayoutBox>,
    pub candidate_count: usize,
}

/// 픽셀로 변환된 임의 도형. 좌표는 프레임의 봉 인덱스·가격에서 렌더러가 계산한다.
#[derive(Clone, Debug, PartialEq)]
pub enum PlacedOverlay {
    Polyline {
        points: Vec<Point2>,
        color: String,
        width: f64,
        dash: Vec<f64>,
    },
    Polygon {
        points: Vec<Point2>,
        fill: Option<String>,
        opacity: f64,
        border: Option<String>,
        width: f64,
        dash: Vec<f64>,
        hatch: Option<PlacedHatch>,
    },
    BoxShape {
        rect: Rect,
        fill: Option<String>,
        opacity: f64,
        border: Option<String>,
        width: f64,
    },
    Segment {
        from: Point2,
        to: Point2,
        color: String,
        width: f64,
        dash: Vec<f64>,
    },
}

/// 픽셀로 계산된 polygon hatch. `segments`는 폴리곤을 덮는 대각선 구간들이다.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedHatch {
    pub color: String,
    pub spacing: f64,
    pub angle: f64,
    pub width: f64,
    pub opacity: f64,
    pub segments: Vec<(Point2, Point2)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Crosshair {
    pub x: f64,
    pub y: f64,
    pub price: f64,
    pub price_label: String,
    pub time_label: String,
    pub index: usize,
    /// 호버 시 표시하는 가격·시각 문구.
    pub readout: String,
}

/// 거래량 막대. y0/y1은 픽셀 세로 범위(위/아래)다.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeBar {
    pub index: usize,
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    pub up: bool,
}

/// 선택 봉 강조선.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub index: usize,
    pub x: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub width: f64,
    pub height: f64,
    pub dpr: f64,
    /// 가격 플롯 영역(캔들·선·가격 눈금).
    pub plot: Plot,
    /// 여백을 포함한 전체 그리기 영역.
    pub full_plot: Plot,
    /// 거래량 플롯 영역. `has_volume`이 false면 높이 0.
    pub volume_plot: Plot,
    pub has_volume: bool,
    pub volume_bars: Vec<VolumeBar>,
    pub selection: Option<Selection>,
    /// `frame.confirmed == Some(false)`면 참.
    pub tentative: bool,
    /// 프레임 전체 봉 수.
    pub candle_count: usize,
    pub visible: VisibleRange,
    pub price_min: f64,
    pub price_max: f64,
    pub price_step: f64,
    pub candles: Vec<CandleShape>,
    pub price_ticks: Vec<PriceTick>,
    pub time_labels: Vec<TimeLabel>,
    pub lines: Vec<PlacedLine>,
    pub markers: Option<SceneMarkers>,
    pub marker_error: Option<String>,
    pub crosshair: Option<Crosshair>,
    /// 픽셀로 변환된 임의 도형(배열 순서 유지).
    pub overlays: Vec<PlacedOverlay>,
    /// 입력 프레임이 선언한 도형 수.
    pub overlays_total: usize,
    /// 좌표 해석 실패·퇴화로 그리지 않은 도형 수.
    pub overlays_skipped: usize,
    pub empty: bool,
    /// 그릴 수 없는(값이 빈) 봉 수.
    pub skipped_candles: usize,
}

impl Scene {
    pub fn to_json(&self) -> Value {
        let candles: Vec<Value> = self
            .candles
            .iter()
            .map(|shape| {
                serde_json::json!({
                    "index": shape.index,
                    "x": shape.x_center,
                    "up": shape.up,
                    "body": {
                        "x0": shape.body.x0,
                        "y0": shape.body.y0,
                        "x1": shape.body.x1,
                        "y1": shape.body.y1,
                    },
                    "wick": {
                        "x0": shape.wick.x0,
                        "y0": shape.wick.y0,
                        "x1": shape.wick.x1,
                        "y1": shape.wick.y1,
                    },
                })
            })
            .collect();
        let ticks: Vec<Value> = self
            .price_ticks
            .iter()
            .map(|tick| {
                serde_json::json!({
                    "value": tick.value,
                    "y": tick.y,
                    "label": tick.label,
                })
            })
            .collect();
        let labels: Vec<Value> = self
            .time_labels
            .iter()
            .map(|label| {
                serde_json::json!({
                    "index": label.index,
                    "x": label.x,
                    "text": label.text,
                })
            })
            .collect();
        let lines: Vec<Value> = self
            .lines
            .iter()
            .map(|line| {
                let segments: Vec<Value> = line
                    .segments
                    .iter()
                    .map(|segment| {
                        Value::Array(
                            segment
                                .iter()
                                .map(|point| serde_json::json!([point.x, point.y]))
                                .collect(),
                        )
                    })
                    .collect();
                serde_json::json!({
                    "key": line.key,
                    "color": line.color,
                    "segments": segments,
                    "skippedPoints": line.skipped_points,
                })
            })
            .collect();
        let markers = match &self.markers {
            None => Value::Null,
            Some(layout) => {
                let placed: Vec<Value> = layout
                    .markers
                    .iter()
                    .map(|marker| {
                        serde_json::json!({
                            "time": marker.time.to_json(),
                            "position": marker.position,
                            "shape": marker.shape,
                            "color": marker.color,
                            "text": marker.text,
                            "x": marker.x,
                            "y": marker.y,
                            "textY": marker.text_y,
                        })
                    })
                    .collect();
                let boxes: Vec<Value> = layout
                    .boxes
                    .iter()
                    .map(|layout_box| {
                        serde_json::json!({
                            "lane": layout_box.lane.to_json(),
                            "left": layout_box.left,
                            "right": layout_box.right,
                            "time": layout_box.time.to_json(),
                        })
                    })
                    .collect();
                serde_json::json!({
                    "markers": placed,
                    "boxes": boxes,
                    "candidateCount": layout.candidate_count,
                })
            }
        };
        let crosshair = self.crosshair.as_ref().map(|crosshair| {
            serde_json::json!({
                "x": crosshair.x,
                "y": crosshair.y,
                "price": crosshair.price,
                "priceLabel": crosshair.price_label,
                "timeLabel": crosshair.time_label,
                "readout": crosshair.readout,
                "index": crosshair.index,
            })
        });
        serde_json::json!({
            "width": self.width,
            "height": self.height,
            "dpr": self.dpr,
            "plot": {
                "left": self.plot.left,
                "top": self.plot.top,
                "right": self.plot.right,
                "bottom": self.plot.bottom,
            },
            "fullPlot": {
                "left": self.full_plot.left,
                "top": self.full_plot.top,
                "right": self.full_plot.right,
                "bottom": self.full_plot.bottom,
            },
            "volumePlot": {
                "left": self.volume_plot.left,
                "top": self.volume_plot.top,
                "right": self.volume_plot.right,
                "bottom": self.volume_plot.bottom,
            },
            "hasVolume": self.has_volume,
            "tentative": self.tentative,
            "selection": self.selection.as_ref().map(|selection| {
                serde_json::json!({"index": selection.index, "x": selection.x})
            }),
            "volumeBars": self
                .volume_bars
                .iter()
                .map(|bar| {
                    serde_json::json!({
                        "index": bar.index,
                        "x0": bar.x0,
                        "x1": bar.x1,
                        "y0": bar.y0,
                        "y1": bar.y1,
                        "up": bar.up,
                    })
                })
                .collect::<Vec<_>>(),
            "candleCount": self.candle_count,
            "visible": {
                "first": self.visible.first,
                "last": self.visible.last,
                "count": self.visible.count,
                "startIndex": self.visible.start_index,
                "endIndex": self.visible.end_index,
            },
            "priceMin": self.price_min,
            "priceMax": self.price_max,
            "priceStep": self.price_step,
            "candles": candles,
            "priceTicks": ticks,
            "timeLabels": labels,
            "lines": lines,
            "markers": markers,
            "markerError": self.marker_error,
            "crosshair": crosshair,
            "overlays": self.overlays.iter().map(placed_overlay_json).collect::<Vec<_>>(),
            "overlaysTotal": self.overlays_total,
            "overlaysSkipped": self.overlays_skipped,
            "empty": self.empty,
            "skippedCandles": self.skipped_candles,
        })
    }
}

pub const TARGET_TICK_PIXELS: f64 = 56.0;

fn target_price_ticks(plot_height: f64) -> usize {
    if !plot_height.is_finite() || plot_height <= 0.0 {
        return 5;
    }
    ((plot_height / TARGET_TICK_PIXELS).round() as usize).clamp(2, 10)
}

fn manual_price_bounds(view: &View) -> Option<(f64, f64)> {
    let min = view.price_min?;
    let max = view.price_max?;
    if !min.is_finite() || !max.is_finite() {
        return None;
    }
    if min < max {
        Some((min, max))
    } else {
        // 0폭·역순 지정은 조용한 NaN 대신 결정적으로 넓힌다.
        Some(normalize_price_bounds(min, max))
    }
}

fn line_color(line: &crate::frame::Line) -> String {
    line.color
        .clone()
        .unwrap_or_else(|| theme::line_color(&line.key).to_owned())
}

/// 장면 계산. `measure`는 텍스트 폭(px)을 재는 함수다. 네이티브 시험은 고정
/// 폭 함수를, WebAssembly는 캔버스 `measureText`를 넣는다.
/// 프레임에 그릴 수 있는 거래량이 하나라도 있는지.
pub fn has_volume_data(frame: &Frame) -> bool {
    frame.candles.iter().any(|candle| {
        candle
            .ohlc
            .as_ref()
            .and_then(|ohlc| ohlc.volume)
            .is_some_and(|volume| volume.is_finite() && volume > 0.0)
    })
}

/// 가격 플롯과 거래량 플롯을 나눈다. 높이가 모자라면 거래량을 그리지 않는다.
fn layout_plots(width: f64, height: f64, with_volume: bool) -> (Plot, Plot, Plot) {
    let full = plot_rect(width, height);
    let empty_pane = Plot {
        left: full.left,
        top: full.bottom,
        right: full.right,
        bottom: full.bottom,
    };
    if !with_volume || full.height() < 220.0 {
        return (full, full, empty_pane);
    }
    let volume_height = (full.height() * 0.22).clamp(36.0, 110.0);
    let gap = 4.0;
    let price_bottom = full.bottom - volume_height - gap;
    if price_bottom - full.top < 80.0 {
        return (full, full, empty_pane);
    }
    let price = Plot {
        left: full.left,
        top: full.top,
        right: full.right,
        bottom: price_bottom,
    };
    let volume = Plot {
        left: full.left,
        top: price_bottom + gap,
        right: full.right,
        bottom: full.bottom,
    };
    (full, price, volume)
}

fn build_volume_bars(
    frame: &Frame,
    viewport: &Viewport,
    volume_plot: Plot,
    visible: VisibleRange,
) -> Vec<VolumeBar> {
    if volume_plot.height() <= 0.0 || visible.count == 0 {
        return Vec::new();
    }
    let mut max_volume = 0.0_f64;
    for index in visible.first..=visible.last {
        if let Some(volume) = frame
            .candles
            .get(index)
            .and_then(|candle| candle.ohlc.as_ref())
            .and_then(|ohlc| ohlc.volume)
        {
            if volume.is_finite() {
                max_volume = max_volume.max(volume);
            }
        }
    }
    if !(max_volume > 0.0) || !max_volume.is_finite() {
        return Vec::new();
    }
    let mut bars = Vec::with_capacity(visible.count);
    for index in visible.first..=visible.last {
        let Some(ohlc) = frame
            .candles
            .get(index)
            .and_then(|candle| candle.ohlc.as_ref())
            .filter(|ohlc| ohlc.drawable())
        else {
            continue;
        };
        let Some(volume) = ohlc
            .volume
            .filter(|value| value.is_finite() && *value > 0.0)
        else {
            continue;
        };
        let x_center = viewport.x_for_index(index as f64);
        if !x_center.is_finite() {
            continue;
        }
        let width = body_width(viewport.bar_spacing);
        let x0 = js_round(x_center - width / 2.0);
        let x1 = js_round(x_center + width / 2.0);
        let x1 = if x1 <= x0 { x0 + 1.0 } else { x1 };
        let ratio = (volume / max_volume).clamp(0.0, 1.0);
        let mut y0 = js_round(volume_plot.bottom - ratio * volume_plot.height());
        let y1 = js_round(volume_plot.bottom);
        if y1 <= y0 {
            y0 = y1 - 1.0;
        }
        bars.push(VolumeBar {
            index,
            x0,
            x1,
            y0,
            y1,
            up: ohlc.close >= ohlc.open,
        });
    }
    bars
}

/// 장면 계산. `measure`는 텍스트 폭(px)을 재는 함수다. 네이티브 시험은 고정
/// 폭 함수를, WebAssembly는 캔버스 `measureText`를 넣는다.
pub fn build_scene<M>(
    frame: &Frame,
    view: &View,
    width: f64,
    height: f64,
    dpr: f64,
    measure: M,
) -> Scene
where
    M: Fn(&str) -> f64,
{
    let has_volume = has_volume_data(frame);
    let (full_plot, plot, volume_plot) = layout_plots(width, height, has_volume);
    let candle_count = frame.candles.len();
    let viewport = view.viewport(&plot, candle_count);
    let visible = visible_range(&viewport);
    let (price_min, price_max) = match manual_price_bounds(view) {
        Some(bounds) => bounds,
        None => auto_price_bounds(&frame.candles, visible.first, visible.last),
    };
    let ticks = price_ticks(
        plot,
        price_min,
        price_max,
        target_price_ticks(plot.height()),
    );
    let price_step = if ticks.len() >= 2 {
        ticks[1].value - ticks[0].value
    } else {
        (price_max - price_min) / 5.0
    };

    let mut candles = Vec::with_capacity(visible.count);
    let mut skipped_candles = 0;
    for index in visible.first..=visible.last {
        let Some(candle) = frame.candles.get(index) else {
            continue;
        };
        match candle_shape(&viewport, price_min, price_max, index, candle) {
            Some(shape) => candles.push(shape),
            None => skipped_candles += 1,
        }
    }

    let labels = time_labels(&viewport, &frame.candles, &measure);

    let index_by_time = frame.first_index_by_time();
    let mut lines = Vec::new();
    if view.show_lines {
        for line in &frame.lines {
            let placed = place_line(
                line,
                &index_by_time,
                &viewport,
                price_min,
                price_max,
                visible,
            );
            if !placed.segments.is_empty() {
                lines.push(placed);
            }
        }
    }

    let mut marker_error = None;
    let markers = if view.show_marks {
        let selected = view.effective_selected_time(frame);
        match place(
            frame,
            &viewport,
            selected.as_ref(),
            &view.mark_strategy,
            &measure,
        ) {
            Ok(layout) => layout.map(|layout| {
                place_markers_on_prices(frame, &index_by_time, plot, price_min, price_max, layout)
            }),
            Err(error) => {
                marker_error = Some(error);
                None
            }
        }
    } else {
        None
    };

    let selection = view
        .effective_selected_time(frame)
        .and_then(|time| index_by_time.get(&time.key()).copied())
        .filter(|index| *index >= visible.first && *index <= visible.last)
        .map(|index| Selection {
            index,
            x: viewport.x_for_index(index as f64),
        });

    let volume_bars = if has_volume {
        build_volume_bars(frame, &viewport, volume_plot, visible)
    } else {
        Vec::new()
    };

    let (overlays, overlays_skipped) = place_overlays(frame, &viewport, price_min, price_max);

    let crosshair = view.crosshair.and_then(|point| {
        build_crosshair(frame, &viewport, price_min, price_max, price_step, point)
    });

    Scene {
        width,
        height,
        dpr,
        plot,
        full_plot,
        volume_plot,
        has_volume,
        volume_bars,
        selection,
        tentative: frame.confirmed == Some(false),
        candle_count,
        visible,
        price_min,
        price_max,
        price_step,
        candles,
        price_ticks: ticks,
        time_labels: labels,
        lines,
        markers,
        marker_error,
        crosshair,
        overlays,
        overlays_total: frame.overlays.len(),
        overlays_skipped,
        empty: frame.candles.is_empty(),
        skipped_candles,
    }
}

fn placed_overlay_json(overlay: &PlacedOverlay) -> Value {
    match overlay {
        PlacedOverlay::Polyline {
            points,
            color,
            width,
            dash,
        } => serde_json::json!({
            "type": "polyline",
            "points": points.iter().map(|point| serde_json::json!([point.x, point.y])).collect::<Vec<_>>(),
            "color": color,
            "width": width,
            "dash": dash,
        }),
        PlacedOverlay::Polygon {
            points,
            fill,
            opacity,
            border,
            width,
            dash,
            hatch,
        } => serde_json::json!({
            "type": "polygon",
            "points": points.iter().map(|point| serde_json::json!([point.x, point.y])).collect::<Vec<_>>(),
            "fill": fill,
            "opacity": opacity,
            "border": border,
            "width": width,
            "dash": dash,
            "hatch": hatch.as_ref().map(|hatch| serde_json::json!({
                "color": hatch.color,
                "spacing": hatch.spacing,
                "angle": hatch.angle,
                "width": hatch.width,
                "opacity": hatch.opacity,
                "segments": hatch.segments.len(),
            })),
        }),
        PlacedOverlay::BoxShape {
            rect,
            fill,
            opacity,
            border,
            width,
        } => serde_json::json!({
            "type": "box",
            "x0": rect.x0,
            "y0": rect.y0,
            "x1": rect.x1,
            "y1": rect.y1,
            "fill": fill,
            "opacity": opacity,
            "border": border,
            "width": width,
        }),
        PlacedOverlay::Segment {
            from,
            to,
            color,
            width,
            dash,
        } => serde_json::json!({
            "type": "segment",
            "x0": from.x,
            "y0": from.y,
            "x1": to.x,
            "y1": to.y,
            "color": color,
            "width": width,
            "dash": dash,
        }),
    }
}

fn finite_point(x: f64, y: f64) -> Option<Point2> {
    const LIMIT: f64 = 1e6;
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some(Point2 {
        x: x.clamp(-LIMIT, LIMIT),
        y: y.clamp(-LIMIT, LIMIT),
    })
}

fn resolve_points(
    points: &[crate::overlays::OverlayPoint],
    index_by_time: &BTreeMap<crate::frame::TimeKey, usize>,
    candle_count: usize,
    viewport: &Viewport,
    price_min: f64,
    price_max: f64,
) -> Option<Vec<Point2>> {
    let mut out = Vec::with_capacity(points.len());
    for point in points {
        let index = resolve_index(&point.x, index_by_time, candle_count)?;
        let x = viewport.x_for_index(index);
        let y = price_to_y(viewport.plot, price_min, price_max, point.price);
        out.push(finite_point(x, y)?);
    }
    Some(out)
}

fn all_points_equal(points: &[Point2]) -> bool {
    points
        .windows(2)
        .all(|pair| (pair[0].x - pair[1].x).abs() < 1e-9 && (pair[0].y - pair[1].y).abs() < 1e-9)
}

fn polygon_area(points: &[Point2]) -> f64 {
    let mut sum = 0.0;
    for index in 0..points.len() {
        let current = points[index];
        let next = points[(index + 1) % points.len()];
        sum += current.x * next.y - next.x * current.y;
    }
    (sum / 2.0).abs()
}

/// 폴리곤 픽셀 좌표를 덮는 대각선 hatch 구간을 만든다. 위상은 캔버스 원점 기준으로
/// 고정해 같은 입력이면 항상 같은 선을 낸다(원본 SVG와 픽셀 동일은 아님).
fn hatch_segments(points: &[Point2], hatch: &Hatch) -> Vec<(Point2, Point2)> {
    if points.len() < 3 {
        return Vec::new();
    }
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for point in points {
        if !point.x.is_finite() || !point.y.is_finite() {
            return Vec::new();
        }
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    let width = max_x - min_x;
    let height = max_y - min_y;
    if !(width > 0.0) || !(height > 0.0) {
        return Vec::new();
    }
    let diagonal = (width * width + height * height).sqrt();
    if !diagonal.is_finite() || diagonal <= 0.0 {
        return Vec::new();
    }
    let angle = hatch.angle.rem_euclid(180.0).to_radians();
    let (sin, cos) = angle.sin_cos();
    let direction = Point2 { x: cos, y: sin };
    let normal = Point2 { x: -sin, y: cos };
    let corners = [
        Point2 { x: min_x, y: min_y },
        Point2 { x: max_x, y: min_y },
        Point2 { x: max_x, y: max_y },
        Point2 { x: min_x, y: max_y },
    ];
    let mut min_normal = f64::INFINITY;
    let mut max_normal = f64::NEG_INFINITY;
    for corner in corners {
        let projection = corner.x * normal.x + corner.y * normal.y;
        min_normal = min_normal.min(projection);
        max_normal = max_normal.max(projection);
    }
    if !min_normal.is_finite() || !max_normal.is_finite() || max_normal <= min_normal {
        return Vec::new();
    }
    let mut spacing = hatch.spacing;
    if !spacing.is_finite() || spacing <= 0.0 {
        spacing = crate::overlays::DEFAULT_HATCH_SPACING;
    }
    const MAX_HATCH_LINES: usize = 4096;
    let span = max_normal - min_normal;
    if span / spacing > MAX_HATCH_LINES as f64 {
        spacing = span / MAX_HATCH_LINES as f64;
    }
    if !(spacing > 0.0) {
        return Vec::new();
    }
    let length = diagonal * 1.5 + spacing;
    // 선 위의 기준점은 폴리곤 중심에서 법선 방향으로 가장 가까운 점을 쓴다.
    // 원점에서 가장 가까운 점을 쓰면 폴리곤이 멀리 떨어져 있을 때 선분이 폴리곤에
    // 닿지 않는다.
    let center = Point2 {
        x: (min_x + max_x) / 2.0,
        y: (min_y + max_y) / 2.0,
    };
    let center_projection = center.x * normal.x + center.y * normal.y;
    let start = (min_normal / spacing).floor();
    let mut segments = Vec::new();
    let mut step = 0i64;
    while segments.len() < MAX_HATCH_LINES {
        let offset = (start + step as f64) * spacing;
        if offset > max_normal + 1e-9 {
            break;
        }
        let shift = offset - center_projection;
        let base = Point2 {
            x: center.x + shift * normal.x,
            y: center.y + shift * normal.y,
        };
        let from = Point2 {
            x: base.x - direction.x * length,
            y: base.y - direction.y * length,
        };
        let to = Point2 {
            x: base.x + direction.x * length,
            y: base.y + direction.y * length,
        };
        segments.push((from, to));
        step += 1;
    }
    segments
}

fn place_overlays(
    frame: &Frame,
    viewport: &Viewport,
    price_min: f64,
    price_max: f64,
) -> (Vec<PlacedOverlay>, usize) {
    let index_by_time = frame.last_index_by_time();
    let candle_count = frame.candles.len();
    let mut placed = Vec::with_capacity(frame.overlays.len());
    let mut skipped = 0usize;
    for overlay in &frame.overlays {
        match &overlay.shape {
            OverlayShape::Polyline {
                points,
                color,
                width,
                dash,
            } => {
                let Some(pixels) = resolve_points(
                    points,
                    &index_by_time,
                    candle_count,
                    viewport,
                    price_min,
                    price_max,
                ) else {
                    skipped += 1;
                    continue;
                };
                if pixels.len() < 2 || all_points_equal(&pixels) {
                    skipped += 1;
                    continue;
                }
                placed.push(PlacedOverlay::Polyline {
                    points: pixels,
                    color: color.clone(),
                    width: *width,
                    dash: dash.clone(),
                });
            }
            OverlayShape::Polygon {
                points,
                fill,
                opacity,
                border,
                width,
                dash,
                hatch,
            } => {
                let Some(pixels) = resolve_points(
                    points,
                    &index_by_time,
                    candle_count,
                    viewport,
                    price_min,
                    price_max,
                ) else {
                    skipped += 1;
                    continue;
                };
                if pixels.len() < 3 || polygon_area(&pixels) < 1e-6 {
                    skipped += 1;
                    continue;
                }
                let placed_hatch = hatch.as_ref().map(|hatch| PlacedHatch {
                    color: hatch.color.clone(),
                    spacing: hatch.spacing,
                    angle: hatch.angle,
                    width: hatch.width,
                    opacity: hatch.opacity,
                    segments: hatch_segments(&pixels, hatch),
                });
                placed.push(PlacedOverlay::Polygon {
                    points: pixels,
                    fill: fill.clone(),
                    opacity: *opacity,
                    border: border.clone(),
                    width: *width,
                    dash: dash.clone(),
                    hatch: placed_hatch,
                });
            }
            OverlayShape::Box {
                x1,
                y1,
                x2,
                y2,
                fill,
                opacity,
                border,
                width,
            } => {
                let Some(x1) = resolve_index(
                    &crate::overlays::OverlayX::Index(*x1),
                    &index_by_time,
                    candle_count,
                ) else {
                    skipped += 1;
                    continue;
                };
                let Some(x2) = resolve_index(
                    &crate::overlays::OverlayX::Index(*x2),
                    &index_by_time,
                    candle_count,
                ) else {
                    skipped += 1;
                    continue;
                };
                let from = finite_point(
                    viewport.x_for_index(x1),
                    price_to_y(viewport.plot, price_min, price_max, *y1),
                );
                let to = finite_point(
                    viewport.x_for_index(x2),
                    price_to_y(viewport.plot, price_min, price_max, *y2),
                );
                let (Some(from), Some(to)) = (from, to) else {
                    skipped += 1;
                    continue;
                };
                let rect = Rect {
                    x0: from.x.min(to.x),
                    y0: from.y.min(to.y),
                    x1: from.x.max(to.x),
                    y1: from.y.max(to.y),
                };
                if rect.width() < 1e-9 || rect.height() < 1e-9 {
                    skipped += 1;
                    continue;
                }
                placed.push(PlacedOverlay::BoxShape {
                    rect,
                    fill: fill.clone(),
                    opacity: *opacity,
                    border: border.clone(),
                    width: *width,
                });
            }
            OverlayShape::Segment {
                x1,
                y1,
                x2,
                y2,
                color,
                width,
                dash,
            } => {
                let from = finite_point(
                    viewport.x_for_index(*x1),
                    price_to_y(viewport.plot, price_min, price_max, *y1),
                );
                let to = finite_point(
                    viewport.x_for_index(*x2),
                    price_to_y(viewport.plot, price_min, price_max, *y2),
                );
                let (Some(from), Some(to)) = (from, to) else {
                    skipped += 1;
                    continue;
                };
                if (from.x - to.x).abs() < 1e-9 && (from.y - to.y).abs() < 1e-9 {
                    skipped += 1;
                    continue;
                }
                placed.push(PlacedOverlay::Segment {
                    from,
                    to,
                    color: color.clone(),
                    width: *width,
                    dash: dash.clone(),
                });
            }
        }
    }
    (placed, skipped)
}

fn place_line(
    line: &crate::frame::Line,
    index_by_time: &BTreeMap<crate::frame::TimeKey, usize>,
    viewport: &Viewport,
    price_min: f64,
    price_max: f64,
    visible: VisibleRange,
) -> PlacedLine {
    let mut segments: Vec<Vec<Point2>> = Vec::new();
    let mut current: Vec<Point2> = Vec::new();
    let mut skipped = 0usize;
    let mut previous_index: Option<usize> = None;
    for (time, value) in &line.points {
        let Some(index) = index_by_time.get(&time.key()).copied() else {
            skipped += 1;
            previous_index = None;
            if !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
            continue;
        };
        if index + 1 < visible.first || index > visible.last + 1 {
            if !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
            previous_index = None;
            continue;
        }
        if !value.is_finite() {
            skipped += 1;
            previous_index = None;
            if !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
            continue;
        }
        if previous_index.is_some_and(|previous| previous + 1 != index) && !current.is_empty() {
            segments.push(std::mem::take(&mut current));
        }
        current.push(Point2 {
            x: viewport.x_for_index(index as f64),
            y: price_to_y(viewport.plot, price_min, price_max, *value),
        });
        previous_index = Some(index);
    }
    if !current.is_empty() {
        segments.push(current);
    }
    PlacedLine {
        key: line.key.clone(),
        color: line_color(line),
        segments,
        skipped_points: skipped,
    }
}

fn place_markers_on_prices(
    frame: &Frame,
    index_by_time: &BTreeMap<crate::frame::TimeKey, usize>,
    plot: Plot,
    price_min: f64,
    price_max: f64,
    layout: MarkerLayout,
) -> SceneMarkers {
    let mut markers = Vec::with_capacity(layout.markers.len());
    for marker in layout.markers {
        let Some(index) = index_by_time.get(&marker.time.key()).copied() else {
            continue;
        };
        let Some(ohlc) = frame
            .candles
            .get(index)
            .and_then(|candle| candle.ohlc.as_ref())
        else {
            continue;
        };
        let above = marker.position == "aboveBar";
        let raw_y = if above {
            price_to_y(plot, price_min, price_max, ohlc.high) - 10.0
        } else {
            price_to_y(plot, price_min, price_max, ohlc.low) + 10.0
        };
        let y = raw_y.clamp(plot.top + 6.0, plot.bottom - 6.0);
        let text_y = if above {
            (y - 10.0).max(plot.top + 4.0)
        } else {
            (y + 16.0).min(plot.bottom - 4.0)
        };
        markers.push(SceneMarker {
            time: marker.time,
            position: marker.position,
            shape: marker.shape,
            color: marker.color,
            text: marker.text,
            x: marker.x,
            y,
            text_y,
        });
    }
    SceneMarkers {
        markers,
        boxes: layout.boxes,
        candidate_count: layout.candidate_count,
    }
}

fn build_crosshair(
    frame: &Frame,
    viewport: &Viewport,
    price_min: f64,
    price_max: f64,
    price_step: f64,
    point: CrosshairPoint,
) -> Option<Crosshair> {
    if frame.candles.is_empty() {
        return None;
    }
    let plot = viewport.plot;
    if plot.width() <= 0.0 || plot.height() <= 0.0 {
        return None;
    }
    if !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }
    let x = point.x.clamp(plot.left, plot.right);
    let y = point.y.clamp(plot.top, plot.bottom);
    let raw_index = viewport.index_for_x(x);
    if !raw_index.is_finite() {
        return None;
    }
    let index = (js_round(raw_index).max(0.0) as usize).min(frame.candles.len() - 1);
    let time = frame
        .candles
        .get(index)
        .and_then(|candle| candle.time.as_ref());
    let first_time = frame.candles.iter().find_map(|candle| candle.time.as_ref());
    let span = span_days(first_time, frame.last_time());
    let time_label = time
        .map(|time| format_time_label(time, span))
        .unwrap_or_else(|| "-".to_owned());
    let price = y_to_price(plot, price_min, price_max, y);
    let price_label = format_price(price, price_step);
    Some(Crosshair {
        x,
        y,
        price,
        readout: format!("시각 {time_label} · 가격 {price_label}"),
        price_label,
        time_label,
        index,
    })
}

/// 프레임에 있는 모든 시각 키의 집합. 시험·진단용.
pub fn time_keys(frame: &Frame) -> BTreeSet<crate::frame::TimeKey> {
    frame
        .candles
        .iter()
        .filter_map(|candle| candle.time.as_ref().map(TimeValue::key))
        .collect()
}

/// 캔들 OHLC 유효성만 따로 보는 시험용 헬퍼.
pub fn candle_is_drawable(candle: &crate::frame::Candle) -> bool {
    candle.ohlc.as_ref().is_some_and(Ohlc::drawable)
}
