//! WebAssembly 진입점: 캔버스 2D 그리기, 입력 이벤트, 실제 프레임 로딩.
//!
//! JavaScript는 wasm-bindgen이 생성한 글루만 쓴다. 이 모듈이
//! `#[wasm_bindgen(start)]` 초기화, `render(canvas_id, frame_json, view_json)`,
//! 서버/내장 자료 로딩, 다시 그리기, 진단 JSON 노출을 맡는다. 화면 계산은 모두
//! 순수 Rust 모듈(`scene` 이하)에 있고 여기서는 로딩·그리기·입력 전이만 한다.
//!
//! 로딩 모드(문서화된 계약):
//! - `?server=http://127.0.0.1:PORT&code=종목` → Rust 서버의
//!   `/api/screener/frames?codes=종목` 응답 `rows[0].frame`을 입력으로 받는다.
//!   서버 주소는 질의 또는 호스트가 설정한 `window.__chartServer` 전역으로만
//!   받고, 하드코딩·자동 탐색하지 않는다.
//! - `file:` 프로토콜 → 페이지에 포함된 내장 자료(`#builtin-data`)를 쓴다.
//!   `file://`에서는 ES 모듈·wasm fetch가 막히므로 별도 오프라인 HTML을 쓴다.
//! - `?demo=1` → 페이지에 포함된 고정 데모 프레임(`#chart-frame`)을 쓴다.
//!   서버가 없을 때의 자동 폴백이 아니라 명시적 선택이다.
//! - 그 밖(서버 없음) → `서버 없음`을 명시하고 데모로 대체하지 않는다.
//!
//! **원본 대조 불가**: lightweight-charts 내부 좌표·축·픽셀과 동일한 그림을
//! 주장하지 않는다.

use std::cell::RefCell;
use std::panic;
use std::sync::Once;

use js_sys::{Array, Reflect};
use serde_json::Value;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{
    CanvasRenderingContext2d, Element, Event, HtmlCanvasElement, KeyboardEvent, MouseEvent,
    Response, WheelEvent, Window,
};

use crate::frame::Frame;
use crate::geom::plot_rect;
use crate::scene::{build_scene, theme, PlacedOverlay, Scene};
use crate::ticks::format_price;
use crate::view::{CrosshairPoint, View};
use crate::{DEFAULT_CANVAS_ID, DEFAULT_FRAME_ELEMENT_ID, PROTOCOL_VERSION};

const FONT: &str = "12px Pretendard, system-ui, sans-serif";
const TITLE_FONT: &str = "15px Pretendard, system-ui, sans-serif";
const SMALL_FONT: &str = "11px Pretendard, system-ui, sans-serif";
const FALLBACK_WIDTH: f64 = 800.0;
const FALLBACK_HEIGHT: f64 = 600.0;
const MAX_DPR: f64 = 4.0;
const AXIS_BACKGROUND: &str = "#10151b";
const BUILTIN_DATA_ID: &str = "builtin-data";

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static HANDLERS: RefCell<Option<Handlers>> = const { RefCell::new(None) };
    /// 검증·진단용 JS API. 생성 글루의 export와 같은 내부 함수를 호출한다.
    static RENDERER_API: RefCell<Option<RendererApi>> = const { RefCell::new(None) };
    /// 완료될 때까지 살아 있어야 하는 fetch Promise 콜백.
    static FETCH_CLOSURES: RefCell<Vec<Closure<dyn FnMut(JsValue) -> JsValue>>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Pending,
    Demo,
    File,
    Server,
    NoServer,
    Error,
    Render,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Pending => "pending",
            Mode::Demo => "demo",
            Mode::File => "file",
            Mode::Server => "server",
            Mode::NoServer => "no-server",
            Mode::Error => "error",
            Mode::Render => "render",
        }
    }
}

struct App {
    canvas: HtmlCanvasElement,
    ctx: CanvasRenderingContext2d,
    canvas_id: String,
    frame: Option<Frame>,
    view: View,
    mode: Mode,
    status: String,
    status_text: String,
    server: Option<String>,
    code: Option<String>,
    fetch_url: Option<String>,
    builtin_symbols: usize,
    load_generation: u64,
    width: f64,
    height: f64,
    dpr: f64,
    scene: Option<Scene>,
    dragging: bool,
    last_drag_x: f64,
    scene_json: String,
    state_json: String,
    view_json: String,
}

/// 이벤트 리스너가 Rust 클로저를 붙잡고 있게 보관한다.
#[allow(dead_code)] // 클로저를 살려 두기 위해 보관만 한다.
struct Handlers {
    wheel: Closure<dyn FnMut(WheelEvent)>,
    mouse_down: Closure<dyn FnMut(MouseEvent)>,
    mouse_move: Closure<dyn FnMut(MouseEvent)>,
    mouse_up: Closure<dyn FnMut(MouseEvent)>,
    mouse_leave: Closure<dyn FnMut(MouseEvent)>,
    double_click: Closure<dyn FnMut(MouseEvent)>,
    key_down: Closure<dyn FnMut(KeyboardEvent)>,
    resize: Closure<dyn FnMut(Event)>,
    error: Closure<dyn FnMut(Event)>,
}

/// Rust가 `window.__chartRenderer`에 설치하는 진단용 API 클로저.
#[allow(dead_code)] // Rust가 보관하고 JS에서 사용한다.
struct RendererApi {
    render: Closure<dyn Fn(String, String, String) -> String>,
    redraw: Closure<dyn Fn() -> String>,
    reset_view: Closure<dyn Fn() -> String>,
    scene_json: Closure<dyn Fn() -> String>,
    state_json: Closure<dyn Fn() -> String>,
    view_json: Closure<dyn Fn() -> String>,
}

fn window() -> Option<Window> {
    web_sys::window()
}

fn document() -> Option<web_sys::Document> {
    window().and_then(|window| window.document())
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| cell.borrow_mut().as_mut().map(f))
}

fn js_message(value: &JsValue) -> String {
    if let Some(text) = value.as_string() {
        return text;
    }
    if let Ok(message) = Reflect::get(value, &JsValue::from_str("message")) {
        if let Some(text) = message.as_string() {
            return text;
        }
    }
    format!("{value:?}")
}

fn push_error(message: &str) {
    let Some(window) = window() else {
        return;
    };
    let key = JsValue::from_str("__chartErrors");
    let existing = Reflect::get(&window, &key).ok();
    let array = match existing {
        Some(value) if value.is_instance_of::<Array>() => value.unchecked_into::<Array>(),
        _ => Array::new(),
    };
    array.push(&JsValue::from_str(message));
    let _ = Reflect::set(&window, &key, &array.into());
}

fn set_window_global(window: &Window, key: &str, value: &JsValue) {
    let _ = Reflect::set(window, &JsValue::from_str(key), value);
}

fn install_panic_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        panic::set_hook(Box::new(|info| {
            push_error(&format!("panic: {info}"));
        }));
    });
}

fn init_diagnostics() {
    let Some(window) = window() else {
        return;
    };
    set_window_global(&window, "__chartErrors", &Array::new().into());
    set_window_global(&window, "__chartReady", &JsValue::FALSE);
    if let Some(document) = window.document() {
        let _ = document.set_title("차트 렌더러 (Rust WebAssembly)");
    }
}

fn sync_size(app: &mut App) -> Result<(), JsValue> {
    let element: &Element = app.canvas.unchecked_ref();
    let mut width = element.client_width() as f64;
    let mut height = element.client_height() as f64;
    if !(width > 0.0) || !(height > 0.0) {
        width = FALLBACK_WIDTH;
        height = FALLBACK_HEIGHT;
    }
    let raw_dpr = window()
        .map(|value| value.device_pixel_ratio())
        .unwrap_or(1.0);
    let dpr = if raw_dpr.is_finite() && raw_dpr >= 1.0 {
        raw_dpr.min(MAX_DPR)
    } else {
        1.0
    };
    app.width = width;
    app.height = height;
    app.dpr = dpr;
    let pixel_width = (width * dpr).round().max(1.0) as u32;
    let pixel_height = (height * dpr).round().max(1.0) as u32;
    if app.canvas.width() != pixel_width {
        app.canvas.set_width(pixel_width);
    }
    if app.canvas.height() != pixel_height {
        app.canvas.set_height(pixel_height);
    }
    Ok(())
}

fn measure_text(measure_ctx: &CanvasRenderingContext2d, text: &str, font: &str) -> f64 {
    measure_ctx.set_font(font);
    measure_ctx
        .measure_text(text)
        .map(|metrics| metrics.width())
        .unwrap_or(0.0)
}

fn snap(value: f64) -> f64 {
    (value + 0.5).floor()
}

fn redraw_app(app: &mut App) -> Result<(), JsValue> {
    sync_size(app)?;
    let scene = app.frame.as_ref().map(|frame| {
        let ctx = &app.ctx;
        build_scene(frame, &app.view, app.width, app.height, app.dpr, |text| {
            measure_text(ctx, text, FONT)
        })
    });
    app.scene = scene;
    draw(app)?;
    publish(app)
}

fn draw(app: &App) -> Result<(), JsValue> {
    match app.scene.as_ref() {
        Some(scene) => draw_chart(app, scene),
        None => draw_status(app),
    }
}

fn draw_status(app: &App) -> Result<(), JsValue> {
    let ctx = &app.ctx;
    ctx.set_transform(app.dpr, 0.0, 0.0, app.dpr, 0.0, 0.0)?;
    ctx.set_fill_style_str(theme::BACKGROUND);
    ctx.fill_rect(0.0, 0.0, app.width, app.height);
    let (title, color) = match app.mode {
        Mode::Pending => ("차트 불러오는 중", theme::TEXT),
        Mode::NoServer => ("서버 없음", theme::MUTED),
        Mode::Error => ("차트를 불러오지 못했습니다", theme::UP),
        _ => ("차트", theme::TEXT),
    };
    ctx.set_text_align("center");
    ctx.set_text_baseline("middle");
    ctx.set_font(TITLE_FONT);
    ctx.set_fill_style_str(color);
    ctx.fill_text(title, app.width / 2.0, app.height / 2.0 - 18.0)?;
    ctx.set_font(FONT);
    ctx.set_fill_style_str(theme::MUTED);
    let mut detail = app.status_text.clone();
    if detail.chars().count() > 120 {
        detail = detail.chars().take(117).collect::<String>() + "...";
    }
    ctx.fill_text(&detail, app.width / 2.0, app.height / 2.0 + 14.0)?;
    ctx.set_font(SMALL_FONT);
    ctx.fill_text(
        "?demo=1 고정 데모 · ?server=http://127.0.0.1:PORT&code=종목",
        app.width / 2.0,
        app.height / 2.0 + 40.0,
    )?;
    Ok(())
}

fn set_overlay_dash(ctx: &CanvasRenderingContext2d, dash: &[f64]) -> Result<(), JsValue> {
    if dash.is_empty() {
        ctx.set_line_dash(&Array::new().into())?;
        return Ok(());
    }
    let array = Array::new();
    for value in dash {
        array.push(&JsValue::from_f64(*value));
    }
    ctx.set_line_dash(&array.into())?;
    Ok(())
}

fn stroke_points(
    ctx: &CanvasRenderingContext2d,
    points: &[crate::scene::Point2],
    color: &str,
    width: f64,
    dash: &[f64],
) -> Result<(), JsValue> {
    if points.len() < 2 {
        return Ok(());
    }
    ctx.set_stroke_style_str(color);
    ctx.set_line_width(width);
    set_overlay_dash(ctx, dash)?;
    ctx.begin_path();
    ctx.move_to(points[0].x, points[0].y);
    for point in &points[1..] {
        ctx.line_to(point.x, point.y);
    }
    ctx.stroke();
    set_overlay_dash(ctx, &[])?;
    Ok(())
}

fn trace_polygon(ctx: &CanvasRenderingContext2d, points: &[crate::scene::Point2]) {
    if points.len() < 3 {
        return;
    }
    ctx.begin_path();
    ctx.move_to(points[0].x, points[0].y);
    for point in &points[1..] {
        ctx.line_to(point.x, point.y);
    }
    ctx.close_path();
}

fn draw_overlays(ctx: &CanvasRenderingContext2d, scene: &Scene) -> Result<(), JsValue> {
    if scene.overlays.is_empty() {
        return Ok(());
    }
    let plot = scene.plot;
    ctx.save();
    ctx.begin_path();
    ctx.rect(plot.left, plot.top, plot.width(), plot.height());
    ctx.clip();
    for overlay in &scene.overlays {
        match overlay {
            PlacedOverlay::Polyline {
                points,
                color,
                width,
                dash,
            } => stroke_points(ctx, points, color, *width, dash)?,
            PlacedOverlay::Polygon {
                points,
                fill,
                opacity,
                border,
                width,
                dash,
                hatch,
            } => {
                if points.len() < 3 {
                    continue;
                }
                trace_polygon(ctx, points);
                if let Some(fill) = fill {
                    ctx.set_global_alpha(*opacity);
                    ctx.set_fill_style_str(fill);
                    ctx.fill();
                    ctx.set_global_alpha(1.0);
                }
                if let Some(hatch) = hatch {
                    if !hatch.segments.is_empty() {
                        // 폴리곤 내부로 clip한 뒤 대각선을 한 번에 stroke한다.
                        trace_polygon(ctx, points);
                        ctx.save();
                        ctx.clip();
                        ctx.set_global_alpha(hatch.opacity);
                        ctx.set_stroke_style_str(&hatch.color);
                        ctx.set_line_width(hatch.width);
                        set_overlay_dash(ctx, &[])?;
                        ctx.begin_path();
                        for (from, to) in &hatch.segments {
                            ctx.move_to(from.x, from.y);
                            ctx.line_to(to.x, to.y);
                        }
                        ctx.stroke();
                        ctx.set_global_alpha(1.0);
                        ctx.restore();
                    }
                }
                if let Some(border) = border {
                    trace_polygon(ctx, points);
                    ctx.set_stroke_style_str(border);
                    ctx.set_line_width(*width);
                    set_overlay_dash(ctx, dash)?;
                    ctx.stroke();
                    set_overlay_dash(ctx, &[])?;
                }
            }
            PlacedOverlay::BoxShape {
                rect,
                fill,
                opacity,
                border,
                width,
            } => {
                if let Some(fill) = fill {
                    ctx.set_global_alpha(*opacity);
                    ctx.set_fill_style_str(fill);
                    ctx.fill_rect(rect.x0, rect.y0, rect.width(), rect.height());
                    ctx.set_global_alpha(1.0);
                }
                if let Some(border) = border {
                    ctx.set_stroke_style_str(border);
                    ctx.set_line_width(*width);
                    ctx.stroke_rect(rect.x0, rect.y0, rect.width(), rect.height());
                }
            }
            PlacedOverlay::Segment {
                from,
                to,
                color,
                width,
                dash,
            } => {
                let points = [*from, *to];
                stroke_points(ctx, &points, color, *width, dash)?;
            }
        }
    }
    ctx.restore();
    Ok(())
}

fn draw_chart(app: &App, scene: &Scene) -> Result<(), JsValue> {
    let ctx = &app.ctx;
    let width = app.width;
    let height = app.height;
    let price = scene.plot;
    let full = scene.full_plot;
    let volume = scene.volume_plot;

    ctx.set_transform(app.dpr, 0.0, 0.0, app.dpr, 0.0, 0.0)?;
    ctx.set_fill_style_str(theme::BACKGROUND);
    ctx.fill_rect(0.0, 0.0, width, height);

    // 축 여백 패널
    ctx.set_fill_style_str(AXIS_BACKGROUND);
    if full.right < width {
        ctx.fill_rect(full.right, 0.0, width - full.right, height);
    }
    if full.bottom < height {
        ctx.fill_rect(0.0, full.bottom, width, height - full.bottom);
    }

    // 그리드: 1px 채우기로 픽셀 색을 정확히 유지한다.
    ctx.set_fill_style_str(theme::GRID);
    for tick in &scene.price_ticks {
        ctx.fill_rect(full.left, snap(tick.y), full.width(), 1.0);
    }
    for label in &scene.time_labels {
        ctx.fill_rect(
            snap(label.x),
            price.top,
            1.0,
            (full.bottom - price.top).max(0.0),
        );
    }

    // 거래량 막대(가격 뒤).
    for bar in &scene.volume_bars {
        ctx.set_fill_style_str(if bar.up {
            theme::VOLUME_UP
        } else {
            theme::VOLUME_DOWN
        });
        ctx.fill_rect(bar.x0, bar.y0, bar.x1 - bar.x0, bar.y1 - bar.y0);
    }
    if scene.has_volume && volume.height() > 0.0 {
        ctx.set_fill_style_str(theme::BORDER);
        ctx.fill_rect(full.left, snap(volume.top) - 1.0, full.width(), 1.0);
    }

    // 임의 도형(overlays): 가격 플롯에 clip하고 캔들 뒤에 그린다.
    draw_overlays(ctx, scene)?;

    // 캔들: 꼬리 먼저, 몸통 나중(픽셀 사각형은 정수로 이미 맞춰져 있다).
    for shape in &scene.candles {
        let color = if shape.up { theme::UP } else { theme::DOWN };
        ctx.set_fill_style_str(color);
        ctx.fill_rect(
            shape.wick.x0,
            shape.wick.y0,
            shape.wick.width(),
            shape.wick.height(),
        );
        ctx.fill_rect(
            shape.body.x0,
            shape.body.y0,
            shape.body.width(),
            shape.body.height(),
        );
    }

    // 선
    for line in &scene.lines {
        ctx.set_stroke_style_str(&line.color);
        ctx.set_line_width(1.5);
        for segment in &line.segments {
            if segment.len() < 2 {
                continue;
            }
            ctx.begin_path();
            ctx.move_to(segment[0].x, segment[0].y);
            for point in &segment[1..] {
                ctx.line_to(point.x, point.y);
            }
            ctx.stroke();
        }
    }

    // 플롯 테두리(가격 영역)와 거래량 영역 테두리
    ctx.set_fill_style_str(theme::BORDER);
    ctx.fill_rect(price.left, price.top, price.width(), 1.0);
    ctx.fill_rect(price.left, price.bottom - 1.0, price.width(), 1.0);
    ctx.fill_rect(price.left, price.top, 1.0, price.height());
    ctx.fill_rect(price.right - 1.0, price.top, 1.0, price.height());
    if scene.has_volume && volume.height() > 0.0 {
        ctx.fill_rect(volume.left, volume.top, 1.0, volume.height());
        ctx.fill_rect(volume.right - 1.0, volume.top, 1.0, volume.height());
        ctx.fill_rect(volume.left, volume.bottom - 1.0, volume.width(), 1.0);
    }

    // 선택 봉 강조선
    if let Some(selection) = &scene.selection {
        ctx.set_fill_style_str(theme::SELECTED);
        ctx.fill_rect(snap(selection.x), price.top, 1.0, price.height());
    }

    // 축 글자
    ctx.set_font(FONT);
    ctx.set_fill_style_str(theme::TEXT);
    ctx.set_text_align("left");
    ctx.set_text_baseline("middle");
    for tick in &scene.price_ticks {
        ctx.fill_text(&tick.label, full.right + 6.0, snap(tick.y))?;
    }
    ctx.set_text_align("center");
    ctx.set_text_baseline("top");
    for label in &scene.time_labels {
        ctx.fill_text(&label.text, label.x, full.bottom + 6.0)?;
    }

    // 마커
    if let Some(layout) = &scene.markers {
        for marker in &layout.markers {
            ctx.set_fill_style_str(&marker.color);
            ctx.begin_path();
            match marker.shape.as_str() {
                "circle" => {
                    ctx.arc(marker.x, marker.y, 3.5, 0.0, std::f64::consts::TAU)?;
                }
                "arrowUp" => {
                    ctx.move_to(marker.x, marker.y - 5.0);
                    ctx.line_to(marker.x - 4.5, marker.y + 3.0);
                    ctx.line_to(marker.x + 4.5, marker.y + 3.0);
                    ctx.close_path();
                }
                "arrowDown" => {
                    ctx.move_to(marker.x, marker.y + 5.0);
                    ctx.line_to(marker.x - 4.5, marker.y - 3.0);
                    ctx.line_to(marker.x + 4.5, marker.y - 3.0);
                    ctx.close_path();
                }
                _ => {}
            }
            ctx.fill();
            if !marker.text.is_empty() {
                ctx.set_font(FONT);
                ctx.set_fill_style_str(&marker.color);
                ctx.set_text_align("center");
                ctx.set_text_baseline("middle");
                ctx.fill_text(&marker.text, marker.x, marker.text_y)?;
            }
        }
    }

    // 크로스헤어: 4px 켜기/4px 끄기를 fill_rect로 그려 픽셀 색을 정확히 유지한다.
    if let Some(crosshair) = &scene.crosshair {
        ctx.set_fill_style_str(theme::CROSSHAIR);
        let x = snap(crosshair.x);
        let y = snap(crosshair.y);
        let mut cursor = price.top;
        while cursor < full.bottom {
            let block = 4.0_f64.min(full.bottom - cursor);
            ctx.fill_rect(x, cursor, 1.0, block);
            cursor += 8.0;
        }
        let mut cursor = price.left;
        while cursor < price.right {
            let block = 4.0_f64.min(price.right - cursor);
            ctx.fill_rect(cursor, y, block, 1.0);
            cursor += 8.0;
        }

        // y축 가격 라벨
        ctx.set_fill_style_str(theme::CROSSHAIR_LABEL);
        ctx.fill_rect(full.right + 2.0, y - 9.0, 58.0, 18.0);
        ctx.set_font(FONT);
        ctx.set_fill_style_str(theme::TEXT);
        ctx.set_text_align("left");
        ctx.set_text_baseline("middle");
        ctx.fill_text(&crosshair.price_label, full.right + 6.0, y)?;

        // x축 시간 라벨
        let text_width = measure_text(ctx, &crosshair.time_label, FONT);
        let label_width = text_width + 12.0;
        ctx.set_fill_style_str(theme::CROSSHAIR_LABEL);
        ctx.fill_rect(
            crosshair.x - label_width / 2.0,
            full.bottom + 4.0,
            label_width,
            18.0,
        );
        ctx.set_fill_style_str("#e6edf7");
        ctx.set_text_align("center");
        ctx.fill_text(&crosshair.time_label, crosshair.x, full.bottom + 13.0)?;

        // 호버 가격·시각 읽기(상단 오른쪽)
        let readout = &crosshair.readout;
        let readout_width = measure_text(ctx, readout, FONT) + 12.0;
        let readout_x = (price.right - readout_width - 6.0).max(price.left + 6.0);
        ctx.set_fill_style_str(theme::CROSSHAIR_LABEL);
        ctx.fill_rect(readout_x, price.top + 6.0, readout_width, 18.0);
        ctx.set_fill_style_str(theme::TEXT);
        ctx.set_text_align("left");
        ctx.set_text_baseline("middle");
        ctx.fill_text(readout, readout_x + 6.0, price.top + 15.0)?;
    }

    // 잠정 표시 배지
    if scene.tentative {
        let badge_width = 46.0;
        let x = price.left + 6.0;
        let y = price.top + 6.0;
        ctx.set_fill_style_str(theme::BADGE_BACKGROUND);
        ctx.fill_rect(x, y, badge_width, 18.0);
        ctx.set_font(FONT);
        ctx.set_fill_style_str(theme::WHIP);
        ctx.set_text_align("center");
        ctx.set_text_baseline("middle");
        ctx.fill_text("잠정", x + badge_width / 2.0, y + 9.0)?;
    }

    if scene.empty {
        ctx.set_font(TITLE_FONT);
        ctx.set_fill_style_str(theme::MUTED);
        ctx.set_text_align("center");
        ctx.set_text_baseline("middle");
        ctx.fill_text(
            "표시할 봉 자료가 없습니다",
            price.left + price.width() / 2.0,
            price.top + price.height() / 2.0,
        )?;
    }
    Ok(())
}

fn publish(app: &mut App) -> Result<(), JsValue> {
    let Some(window) = window() else {
        return Ok(());
    };
    let scene_json = app
        .scene
        .as_ref()
        .map(|scene| scene.to_json().to_string())
        .unwrap_or_else(|| "null".to_owned());
    let view_json = app.view.to_json().to_string();
    let plot = plot_rect(app.width, app.height);
    let frame_summary = app.frame.as_ref().map(Frame::summary_json);
    let candle_count = app
        .frame
        .as_ref()
        .map(|frame| frame.candles.len())
        .unwrap_or(0);
    let spacing = app
        .frame
        .as_ref()
        .map(|frame| app.view.spacing(&plot, frame.candles.len()));
    let visible = app.scene.as_ref().map(|scene| {
        serde_json::json!({
            "first": scene.visible.first,
            "last": scene.visible.last,
            "count": scene.visible.count,
            "startIndex": scene.visible.start_index,
            "endIndex": scene.visible.end_index,
            "priceMin": scene.price_min,
            "priceMax": scene.price_max,
        })
    });
    let state = serde_json::json!({
        "version": PROTOCOL_VERSION,
        "mode": app.mode.as_str(),
        "status": app.status,
        "statusText": app.status_text,
        "server": app.server,
        "code": app.code,
        "fetchUrl": app.fetch_url,
        "builtinSymbols": app.builtin_symbols,
        "canvas": {
            "width": app.width,
            "height": app.height,
            "dpr": app.dpr,
            "pixelWidth": app.canvas.width(),
            "pixelHeight": app.canvas.height(),
        },
        "frame": frame_summary,
        "candleCount": candle_count,
        "view": app.view.to_json(),
        "spacing": spacing,
        "scrollBars": app.view.scroll(&plot),
        "visible": visible,
        "sceneCandles": app.scene.as_ref().map(|scene| scene.candles.len()).unwrap_or(0),
        "overlays": app.scene.as_ref().map(|scene| scene.overlays.len()).unwrap_or(0),
        "overlaysTotal": app.scene.as_ref().map(|scene| scene.overlays_total).unwrap_or(0),
        "overlaysSkipped": app.scene.as_ref().map(|scene| scene.overlays_skipped).unwrap_or(0),
        "overlaysSkippedInput": app.frame.as_ref().map(|frame| frame.overlays_skipped).unwrap_or(0),
        "hasVolume": app.scene.as_ref().is_some_and(|scene| scene.has_volume),
        "volumeBars": app.scene.as_ref().map(|scene| scene.volume_bars.len()).unwrap_or(0),
        "selection": app.scene.as_ref().and_then(|scene| scene.selection.as_ref()).map(|selection| {
            serde_json::json!({"index": selection.index, "x": selection.x})
        }),
        "tentative": app.scene.as_ref().is_some_and(|scene| scene.tentative),
        "markers": app
            .scene
            .as_ref()
            .and_then(|scene| scene.markers.as_ref())
            .map(|layout| layout.markers.len()),
        "markerError": app
            .scene
            .as_ref()
            .and_then(|scene| scene.marker_error.clone()),
        "crosshair": app.scene.as_ref().and_then(|scene| scene.crosshair.as_ref()).map(|crosshair| {
            serde_json::json!({
                "x": crosshair.x,
                "y": crosshair.y,
                "price": crosshair.price,
                "index": crosshair.index,
                "readout": crosshair.readout,
            })
        }),
    });
    let state_json = state.to_string();
    set_window_global(&window, "__chartScene", &JsValue::from_str(&scene_json));
    set_window_global(&window, "__chartViewJson", &JsValue::from_str(&view_json));
    set_window_global(&window, "__chartState", &JsValue::from_str(&state_json));
    let ready = app.frame.is_some() || matches!(app.mode, Mode::NoServer | Mode::Error);
    let ready_value = if ready { JsValue::TRUE } else { JsValue::FALSE };
    set_window_global(&window, "__chartReady", &ready_value);
    let aria = match (&app.scene, &app.frame) {
        (Some(scene), Some(frame)) => {
            let symbol = frame.symbol.as_deref().unwrap_or("?");
            let tf = frame.tf.as_deref().unwrap_or("?");
            let selected = scene
                .selection
                .as_ref()
                .map(|selection| format!("#{}", selection.index))
                .unwrap_or_else(|| "없음".to_owned());
            format!(
                "차트 {symbol} {tf}. 봉 {}개 중 보이는 구간 {}-{}. 선택 {selected}. 가격 {}~{} ({}).{}",
                frame.candles.len(),
                scene.visible.first,
                scene.visible.last,
                format_price(scene.price_min, scene.price_step),
                format_price(scene.price_max, scene.price_step),
                app.status,
                if scene.tentative { " 잠정 봉 포함." } else { "" }
            )
        }
        _ => format!("차트: {}", app.status_text),
    };
    let canvas_element: &Element = app.canvas.unchecked_ref();
    let _ = canvas_element.set_attribute("aria-label", &aria);
    let _ = canvas_element.set_attribute(
        "aria-busy",
        if app.mode == Mode::Pending {
            "true"
        } else {
            "false"
        },
    );
    if let Some(document) = window.document() {
        let title = match &app.frame {
            Some(frame) => format!(
                "차트 렌더러 · {} {} · 봉 {}개",
                frame.symbol.as_deref().unwrap_or("?"),
                frame.tf.as_deref().unwrap_or("?"),
                frame.candles.len()
            ),
            None => format!("차트 렌더러 · {}", app.status_text),
        };
        let _ = document.set_title(&title);
    }
    app.scene_json = scene_json;
    app.state_json = state_json;
    app.view_json = view_json;
    Ok(())
}

// ---------------------------------------------------------------------------
// 모드 로딩

fn parse_query(search: &str) -> Vec<(String, String)> {
    let raw = search.strip_prefix('?').unwrap_or(search);
    raw.split('&')
        .filter(|pair| !pair.is_empty())
        .filter_map(|pair| {
            let mut parts = pair.splitn(2, '=');
            let key = percent_decode(parts.next().unwrap_or_default());
            let value = percent_decode(parts.next().unwrap_or_default());
            if key.is_empty() {
                None
            } else {
                Some((key, value))
            }
        })
        .collect()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let high = (bytes[index + 1] as char).to_digit(16);
                let low = (bytes[index + 2] as char).to_digit(16);
                match (high, low) {
                    (Some(high), Some(low)) => {
                        out.push((high * 16 + low) as u8);
                        index += 3;
                    }
                    _ => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn is_http_url(value: &str) -> bool {
    let normalized = value.trim();
    (normalized.starts_with("http://") || normalized.starts_with("https://"))
        && normalized
            .chars()
            .all(|character| !character.is_whitespace() && character != '"' && character != '\'')
}

fn text_content(element_id: &str) -> Option<String> {
    let document = document()?;
    let element = document.get_element_by_id(element_id)?;
    Reflect::get(&element, &JsValue::from_str("textContent"))
        .ok()
        .and_then(|value| value.as_string())
}

fn set_status(app: &mut App, mode: Mode, status: &str, text: &str) {
    app.mode = mode;
    app.status = status.to_owned();
    app.status_text = text.to_owned();
    app.frame = None;
    app.scene = None;
    if let Err(error) = redraw_app(app) {
        push_error(&format!("status redraw: {}", js_message(&error)));
    }
}

fn set_error(app: &mut App, message: impl Into<String>) {
    let message = message.into();
    push_error(&format!("load: {message}"));
    set_status(app, Mode::Error, "error", &message);
}

fn set_no_server(app: &mut App) {
    set_status(
        app,
        Mode::NoServer,
        "no-server",
        "서버 없음 — ?server=http://127.0.0.1:PORT&code=종목 으로 주소를 지정하세요. 데모로 대체하지 않습니다.",
    );
}

fn begin_demo_load(app: &mut App) {
    let Some(frame_json) = text_content(DEFAULT_FRAME_ELEMENT_ID) else {
        set_error(app, "데모 프레임 요소(#chart-frame)가 없습니다.");
        return;
    };
    match Frame::from_json_str(&frame_json) {
        Ok(frame) => {
            app.frame = Some(frame);
            app.mode = Mode::Demo;
            app.status = "demo".to_owned();
            app.status_text = "고정 데모 프레임".to_owned();
            if let Err(error) = redraw_app(app) {
                push_error(&format!("demo redraw: {}", js_message(&error)));
            }
        }
        Err(error) => set_error(app, format!("데모 프레임 JSON 오류: {error}")),
    }
}

fn begin_file_load(app: &mut App, code: Option<&str>) {
    let Some(data_json) = text_content(BUILTIN_DATA_ID) else {
        set_error(
            app,
            "이 페이지에는 내장 자료가 없습니다. 파일로 직접 열 때는 내장 자료가 포함된 web/offline.html을 사용하세요.",
        );
        return;
    };
    let value: Value = match serde_json::from_str(&data_json) {
        Ok(value) => value,
        Err(error) => {
            set_error(app, format!("내장 자료 JSON 오류: {error}"));
            return;
        }
    };
    let Some(symbols) = value.get("symbols").and_then(Value::as_array) else {
        set_error(app, "내장 자료에 symbols 배열이 없습니다.");
        return;
    };
    app.builtin_symbols = symbols.len();
    let requested = code.map(str::trim).filter(|code| !code.is_empty());
    let selected = requested
        .and_then(|requested| {
            symbols
                .iter()
                .find(|value| value.get("symbol").and_then(Value::as_str) == Some(requested))
        })
        .or_else(|| symbols.first());
    let Some(selected) = selected else {
        set_error(app, "내장 자료에 표시할 프레임이 없습니다.");
        return;
    };
    let symbol = selected
        .get("symbol")
        .and_then(Value::as_str)
        .unwrap_or("?")
        .to_owned();
    match Frame::from_json(selected) {
        Ok(frame) => {
            app.frame = Some(frame);
            app.mode = Mode::File;
            app.code = Some(symbol.clone());
            app.status = "file".to_owned();
            app.status_text = format!(
                "내장 자료 · {symbol} · 공개 내장 {}종목",
                app.builtin_symbols
            );
            if let Err(error) = redraw_app(app) {
                push_error(&format!("file redraw: {}", js_message(&error)));
            }
        }
        Err(error) => set_error(app, format!("내장 프레임 형식 오류: {error}")),
    }
}

fn begin_server_fetch(app: &mut App, base: &str, code: &str) {
    let url = format!(
        "{}/api/screener/frames?codes={}",
        base.trim_end_matches('/'),
        encode_component(code)
    );
    app.mode = Mode::Server;
    app.server = Some(base.to_owned());
    app.code = Some(code.to_owned());
    app.status = "pending".to_owned();
    app.status_text = format!("서버 응답 대기 중… {url}");
    app.fetch_url = Some(url.clone());
    app.load_generation += 1;
    let generation = app.load_generation;
    if let Err(error) = redraw_app(app) {
        push_error(&format!("pending redraw: {}", js_message(&error)));
    }

    let Some(window) = window() else {
        set_error(app, "window를 찾지 못했습니다.");
        return;
    };
    let promise: js_sys::Promise = window.fetch_with_str(&url);
    let promise_value: JsValue = promise.into();

    // 생성 글루와 무관하게 표준 Promise 메서드를 직접 호출한다. 클로저는
    // 완료될 때까지 FETCH_CLOSURES에 보관한다.
    let response_closure = Closure::<dyn FnMut(JsValue) -> JsValue>::new(move |value: JsValue| {
        let response = value.dyn_into::<Response>();
        match response {
            Ok(response) => {
                if !response.ok() {
                    return JsValue::from_str(&format!("fetch-error: HTTP {}", response.status()));
                }
                match response.text() {
                    Ok(text_promise) => text_promise.into(),
                    Err(error) => {
                        JsValue::from_str(&format!("fetch-error: {}", js_message(&error)))
                    }
                }
            }
            Err(_) => JsValue::from_str("fetch-error: 응답 객체가 아닙니다"),
        }
    });
    let next = match promise_then(&promise_value, &response_closure) {
        Ok(next) => next,
        Err(error) => {
            set_error(app, format!("서버 요청 실패: {}", js_message(&error)));
            return;
        }
    };
    let text_closure = Closure::<dyn FnMut(JsValue) -> JsValue>::new(move |value: JsValue| {
        let text = value.as_string().unwrap_or_else(|| format!("{value:?}"));
        if let Some(message) = text.strip_prefix("fetch-error: ") {
            let message = message.to_owned();
            with_app(|app| {
                if app.load_generation == generation {
                    set_error(app, format!("서버 응답 실패: {message}"));
                }
            });
        } else {
            with_app(|app| {
                if app.load_generation == generation {
                    handle_server_text(app, &text);
                }
            });
        }
        JsValue::UNDEFINED
    });
    let _ = promise_then(&next, &text_closure);
    let catch_closure = Closure::<dyn FnMut(JsValue) -> JsValue>::new(move |value: JsValue| {
        with_app(|app| {
            if app.load_generation == generation {
                set_error(app, format!("서버 요청 실패: {}", js_message(&value)));
            }
        });
        JsValue::UNDEFINED
    });
    let _ = promise_catch(&next, &catch_closure);
    FETCH_CLOSURES.with(|cell| {
        cell.borrow_mut()
            .extend([response_closure, text_closure, catch_closure]);
    });
}

fn promise_method(promise: &JsValue, name: &str) -> Result<js_sys::Function, JsValue> {
    let method = Reflect::get(promise, &JsValue::from_str(name))?;
    method
        .dyn_into::<js_sys::Function>()
        .map_err(|_| JsValue::from_str(&format!("Promise.{name} 함수가 아닙니다")))
}

fn promise_then(
    promise: &JsValue,
    callback: &Closure<dyn FnMut(JsValue) -> JsValue>,
) -> Result<JsValue, JsValue> {
    promise_method(promise, "then")?.call1(promise, callback.as_ref())
}

fn promise_catch(
    promise: &JsValue,
    callback: &Closure<dyn FnMut(JsValue) -> JsValue>,
) -> Result<JsValue, JsValue> {
    promise_method(promise, "catch")?.call1(promise, callback.as_ref())
}

fn handle_server_text(app: &mut App, text: &str) {
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => {
            set_error(app, format!("서버 응답 JSON 오류: {error}"));
            return;
        }
    };
    let row = value
        .get("rows")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first());
    let Some(row) = row else {
        set_error(app, "서버 응답에 rows가 없습니다.");
        return;
    };
    let status = row
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();
    let Some(frame_value) = row.get("frame").filter(|value| value.is_object()) else {
        set_error(
            app,
            format!("서버 응답에 프레임이 없습니다(status={status})."),
        );
        return;
    };
    match Frame::from_json(frame_value) {
        Ok(frame) => {
            let symbol = frame
                .symbol
                .clone()
                .or_else(|| app.code.clone())
                .unwrap_or_default();
            app.frame = Some(frame);
            app.mode = Mode::Server;
            app.status = status.clone();
            app.status_text = format!("서버 자료 · {symbol} · {status}");
            if let Err(error) = redraw_app(app) {
                push_error(&format!("server redraw: {}", js_message(&error)));
            }
        }
        Err(error) => set_error(app, format!("서버 프레임 형식 오류: {error}")),
    }
}

fn begin_load(app: &mut App) {
    let Some(window) = window() else {
        set_error(app, "window를 찾지 못했습니다.");
        return;
    };
    let location = window.location();
    let protocol = location.protocol().unwrap_or_default();
    let search = location.search().unwrap_or_default();
    let params = parse_query(&search);
    let code = params
        .iter()
        .find(|(key, _)| key == "code")
        .map(|(_, value)| value.clone());
    let demo = params
        .iter()
        .any(|(key, value)| key == "demo" && (value == "1" || value == "true"));

    if protocol == "file:" {
        begin_file_load(app, code.as_deref());
        return;
    }
    if demo {
        begin_demo_load(app);
        return;
    }
    let server = params
        .iter()
        .find(|(key, _)| key == "server")
        .map(|(_, value)| value.clone())
        .or_else(|| {
            Reflect::get(&window, &JsValue::from_str("__chartServer"))
                .ok()
                .and_then(|value| value.as_string())
        });
    match server.map(|value| value.trim().to_owned()) {
        Some(server) if !server.is_empty() => {
            if !is_http_url(&server) {
                set_error(
                    app,
                    format!("서버 주소는 http:// 또는 https://여야 합니다: {server}"),
                );
                return;
            }
            let Some(code) = code.filter(|code| !code.trim().is_empty()) else {
                set_error(
                    app,
                    "종목 코드가 없습니다. ?server=...&code=종목 형식으로 지정하세요.",
                );
                return;
            };
            begin_server_fetch(app, &server, code.trim());
        }
        _ => set_no_server(app),
    }
}

// ---------------------------------------------------------------------------
// 캔버스/입력

fn local_point(canvas: &HtmlCanvasElement, client_x: f64, client_y: f64) -> (f64, f64) {
    let element: &Element = canvas.unchecked_ref();
    let rect = element.get_bounding_client_rect();
    (client_x - rect.x(), client_y - rect.y())
}

fn zoom_step(app: &mut App, zoom_in: bool) -> bool {
    let Some(frame) = app.frame.as_ref() else {
        return false;
    };
    let plot = plot_rect(app.width, app.height);
    let center = (plot.left + plot.right) / 2.0;
    let delta = if zoom_in { -120.0 } else { 120.0 };
    if app.view.zoom(delta, center, &plot, frame.candles.len()) {
        app.view.normalize(&plot, frame.candles.len());
        return true;
    }
    false
}

fn move_selection(app: &mut App, step: i64) -> bool {
    let Some(frame) = app.frame.as_ref() else {
        return false;
    };
    if frame.candles.is_empty() {
        return false;
    }
    let index_by_time = frame.first_index_by_time();
    let current = app
        .view
        .selected_time
        .as_ref()
        .and_then(|time| index_by_time.get(&time.key()).copied())
        .unwrap_or(frame.candles.len() - 1);
    let next = (current as i64 + step).clamp(0, frame.candles.len() as i64 - 1) as usize;
    if next == current {
        return false;
    }
    app.view.selected_time = frame.candles[next].time.clone();
    true
}

fn install_handlers(canvas: &HtmlCanvasElement, window: &Window) -> Result<(), JsValue> {
    let target: &web_sys::EventTarget = canvas.unchecked_ref();
    let window_target: &web_sys::EventTarget = window.unchecked_ref();

    let wheel = {
        let canvas = canvas.clone();
        Closure::<dyn FnMut(WheelEvent)>::new(move |event: WheelEvent| {
            event.prevent_default();
            let mouse: &MouseEvent = event.unchecked_ref();
            let (x, _y) = local_point(&canvas, mouse.client_x() as f64, mouse.client_y() as f64);
            with_app(|app| {
                let Some(frame) = app.frame.as_ref() else {
                    return;
                };
                let count = frame.candles.len();
                let plot = plot_rect(app.width, app.height);
                if app.view.zoom(event.delta_y(), x, &plot, count) {
                    app.view.normalize(&plot, count);
                    if let Err(error) = redraw_app(app) {
                        push_error(&format!("redraw: {}", js_message(&error)));
                    }
                }
            });
        })
    };
    let mouse_down = {
        let canvas = canvas.clone();
        Closure::<dyn FnMut(MouseEvent)>::new(move |event: MouseEvent| {
            if event.button() != 0 {
                return;
            }
            let (x, _y) = local_point(&canvas, event.client_x() as f64, event.client_y() as f64);
            event.prevent_default();
            let element: &web_sys::HtmlElement = canvas.unchecked_ref();
            let _ = element.focus();
            with_app(|app| {
                if app.frame.is_some() {
                    app.dragging = true;
                    app.last_drag_x = x;
                }
            });
        })
    };
    let mouse_move = {
        let canvas = canvas.clone();
        Closure::<dyn FnMut(MouseEvent)>::new(move |event: MouseEvent| {
            let (x, y) = local_point(&canvas, event.client_x() as f64, event.client_y() as f64);
            with_app(|app| {
                if app.frame.is_none() {
                    return;
                }
                let count = app
                    .frame
                    .as_ref()
                    .map(|frame| frame.candles.len())
                    .unwrap_or(0);
                let plot = plot_rect(app.width, app.height);
                if app.dragging {
                    let dx = x - app.last_drag_x;
                    app.last_drag_x = x;
                    if app.view.pan(dx, &plot, count) {
                        app.view.normalize(&plot, count);
                    }
                }
                app.view.crosshair = Some(CrosshairPoint { x, y });
                if let Err(error) = redraw_app(app) {
                    push_error(&format!("redraw: {}", js_message(&error)));
                }
            });
        })
    };
    let mouse_up = Closure::<dyn FnMut(MouseEvent)>::new(move |_event: MouseEvent| {
        with_app(|app| {
            app.dragging = false;
        });
    });
    let mouse_leave = Closure::<dyn FnMut(MouseEvent)>::new(move |_event: MouseEvent| {
        with_app(|app| {
            app.dragging = false;
            app.view.crosshair = None;
            if let Err(error) = redraw_app(app) {
                push_error(&format!("redraw: {}", js_message(&error)));
            }
        });
    });
    let double_click = Closure::<dyn FnMut(MouseEvent)>::new(move |_event: MouseEvent| {
        with_app(|app| {
            app.view.reset();
            let plot = plot_rect(app.width, app.height);
            let count = app
                .frame
                .as_ref()
                .map(|frame| frame.candles.len())
                .unwrap_or(0);
            app.view.normalize(&plot, count);
            if let Err(error) = redraw_app(app) {
                push_error(&format!("redraw: {}", js_message(&error)));
            }
        });
    });
    let key_down = Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        if event.ctrl_key() || event.alt_key() || event.meta_key() {
            return;
        }
        let key = event.key();
        let handled = with_app(|app| {
            let changed = match key.as_str() {
                "ArrowLeft" => move_selection(app, -1),
                "ArrowRight" => move_selection(app, 1),
                "+" | "=" => zoom_step(app, true),
                "-" | "_" => zoom_step(app, false),
                "Escape" => {
                    app.view.reset();
                    let plot = plot_rect(app.width, app.height);
                    let count = app
                        .frame
                        .as_ref()
                        .map(|frame| frame.candles.len())
                        .unwrap_or(0);
                    app.view.normalize(&plot, count);
                    true
                }
                _ => false,
            };
            if changed {
                if let Err(error) = redraw_app(app) {
                    push_error(&format!("redraw: {}", js_message(&error)));
                }
            }
            changed
        })
        .unwrap_or(false);
        if handled {
            event.prevent_default();
        }
    });
    let resize = Closure::<dyn FnMut(Event)>::new(move |_event: Event| {
        with_app(|app| {
            if let Err(error) = redraw_app(app) {
                push_error(&format!("redraw: {}", js_message(&error)));
            }
        });
    });
    let error = Closure::<dyn FnMut(Event)>::new(move |_event: Event| {
        push_error("window error 이벤트");
    });

    target.add_event_listener_with_callback("wheel", wheel.as_ref().unchecked_ref())?;
    target.add_event_listener_with_callback("mousedown", mouse_down.as_ref().unchecked_ref())?;
    target.add_event_listener_with_callback("mousemove", mouse_move.as_ref().unchecked_ref())?;
    target.add_event_listener_with_callback("mouseup", mouse_up.as_ref().unchecked_ref())?;
    target.add_event_listener_with_callback("mouseleave", mouse_leave.as_ref().unchecked_ref())?;
    target.add_event_listener_with_callback("dblclick", double_click.as_ref().unchecked_ref())?;
    window_target.add_event_listener_with_callback("keydown", key_down.as_ref().unchecked_ref())?;
    window_target.add_event_listener_with_callback("resize", resize.as_ref().unchecked_ref())?;
    window_target.add_event_listener_with_callback("error", error.as_ref().unchecked_ref())?;

    HANDLERS.with(|cell| {
        *cell.borrow_mut() = Some(Handlers {
            wheel,
            mouse_down,
            mouse_move,
            mouse_up,
            mouse_leave,
            double_click,
            key_down,
            resize,
            error,
        });
    });
    Ok(())
}

fn create_shell(canvas_id: &str) -> Result<(), JsValue> {
    let window = window().ok_or_else(|| JsValue::from_str("window를 찾지 못했습니다"))?;
    let document = window
        .document()
        .ok_or_else(|| JsValue::from_str("document를 찾지 못했습니다"))?;
    let element = document
        .get_element_by_id(canvas_id)
        .ok_or_else(|| JsValue::from_str(&format!("canvas #{canvas_id}를 찾지 못했습니다")))?;
    // 원본 디자인은 #chart 가 div(차트 라이브러리 컨테이너)다. div면 그 안에
    // 캔버스를 만들어 같은 자리에 그린다(디자인 마크업을 바꾸지 않는다).
    let canvas: HtmlCanvasElement = match element.clone().dyn_into::<HtmlCanvasElement>() {
        Ok(canvas) => canvas,
        Err(_) => {
            let existing = element
                .query_selector("canvas")
                .ok()
                .flatten()
                .and_then(|node| node.dyn_into::<HtmlCanvasElement>().ok());
            match existing {
                Some(canvas) => canvas,
                None => {
                    let canvas = document
                        .create_element("canvas")
                        .map_err(|_| JsValue::from_str("canvas를 만들지 못했습니다"))?
                        .dyn_into::<HtmlCanvasElement>()
                        .map_err(|_| JsValue::from_str("canvas 형식이 다릅니다"))?;
                    canvas.set_id(&format!("{canvas_id}-canvas"));
                    let style = "width:100%;height:100%;display:block";
                    let _ = canvas.set_attribute("style", style);
                    element
                        .append_child(&canvas)
                        .map_err(|_| JsValue::from_str("canvas를 붙이지 못했습니다"))?;
                    canvas
                }
            }
        }
    };
    let ctx: CanvasRenderingContext2d = canvas
        .get_context("2d")?
        .ok_or_else(|| JsValue::from_str("2D 컨텍스트를 얻지 못했습니다"))?
        .dyn_into()
        .map_err(|_| JsValue::from_str("2D 컨텍스트 형식이 다릅니다"))?;
    let mut app = App {
        canvas: canvas.clone(),
        ctx,
        canvas_id: canvas_id.to_owned(),
        frame: None,
        view: View::default(),
        mode: Mode::Pending,
        status: "pending".to_owned(),
        status_text: "차트 불러오는 중…".to_owned(),
        server: None,
        code: None,
        fetch_url: None,
        builtin_symbols: 0,
        load_generation: 0,
        width: 0.0,
        height: 0.0,
        dpr: 1.0,
        scene: None,
        dragging: false,
        last_drag_x: 0.0,
        scene_json: "null".to_owned(),
        state_json: "{}".to_owned(),
        view_json: "{}".to_owned(),
    };
    let plot = plot_rect(app.width, app.height);
    app.view.normalize(&plot, 0);
    redraw_app(&mut app)?;
    APP.with(|cell| {
        *cell.borrow_mut() = Some(app);
    });
    install_handlers(&canvas, &window)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 진단 API 및 wasm-bindgen 공개 함수

fn do_render(canvas_id: &str, frame_json: &str, view_json: &str) -> Result<(), JsValue> {
    let frame = Frame::from_json_str(frame_json)
        .map_err(|error| JsValue::from_str(&format!("frame: {error}")))?;
    let view = View::from_json_str(view_json).map_err(|error| JsValue::from_str(&error))?;
    let initialized = APP.with(|cell| cell.borrow().is_some());
    if !initialized {
        create_shell(canvas_id)?;
    }
    with_app(move |app| {
        if app.canvas_id != canvas_id {
            return Err(JsValue::from_str(
                "이미 다른 canvas로 초기화되었습니다. 새 페이지에서 다시 여세요.",
            ));
        }
        app.load_generation += 1;
        app.frame = Some(frame);
        app.view = view;
        app.mode = Mode::Render;
        app.status = "render".to_owned();
        app.status_text = "직접 렌더 입력".to_owned();
        app.dragging = false;
        sync_size(app)?;
        let plot = plot_rect(app.width, app.height);
        let count = app
            .frame
            .as_ref()
            .map(|frame| frame.candles.len())
            .unwrap_or(0);
        app.view.normalize(&plot, count);
        redraw_app(app)
    })
    .unwrap_or_else(|| Err(JsValue::from_str("렌더러가 초기화되지 않았습니다")))
}

fn do_redraw() -> Result<(), JsValue> {
    with_app(redraw_app).unwrap_or_else(|| Err(JsValue::from_str("렌더러가 초기화되지 않았습니다")))
}

fn do_reset_view() -> Result<(), JsValue> {
    with_app(|app| {
        app.view.reset();
        let plot = plot_rect(app.width, app.height);
        let count = app
            .frame
            .as_ref()
            .map(|frame| frame.candles.len())
            .unwrap_or(0);
        app.view.normalize(&plot, count);
        redraw_app(app)
    })
    .unwrap_or_else(|| Err(JsValue::from_str("렌더러가 초기화되지 않았습니다")))
}

fn do_scene_json() -> String {
    with_app(|app| app.scene_json.clone()).unwrap_or_else(|| "null".to_owned())
}

fn do_state_json() -> String {
    with_app(|app| app.state_json.clone()).unwrap_or_else(|| "{}".to_owned())
}

fn do_view_json() -> String {
    with_app(|app| app.view_json.clone()).unwrap_or_else(|| "{}".to_owned())
}

fn result_text(result: Result<(), JsValue>) -> String {
    match result {
        Ok(()) => "ok".to_owned(),
        Err(error) => format!("error: {}", js_message(&error)),
    }
}

/// 검증·진단용 API를 `window.__chartRenderer`에 설치한다. 제품 HTML은 부르지 않는다.
fn install_renderer_api() {
    let Some(window) = window() else {
        return;
    };
    let render = Closure::<dyn Fn(String, String, String) -> String>::new(
        |canvas_id: String, frame_json: String, view_json: String| {
            result_text(do_render(&canvas_id, &frame_json, &view_json))
        },
    );
    let redraw = Closure::<dyn Fn() -> String>::new(|| result_text(do_redraw()));
    let reset_view = Closure::<dyn Fn() -> String>::new(|| result_text(do_reset_view()));
    let scene_json = Closure::<dyn Fn() -> String>::new(do_scene_json);
    let state_json = Closure::<dyn Fn() -> String>::new(do_state_json);
    let view_json = Closure::<dyn Fn() -> String>::new(do_view_json);
    let api = js_sys::Object::new();
    let _ = Reflect::set(&api, &JsValue::from_str("render"), render.as_ref());
    let _ = Reflect::set(&api, &JsValue::from_str("redraw"), redraw.as_ref());
    let _ = Reflect::set(&api, &JsValue::from_str("reset_view"), reset_view.as_ref());
    let _ = Reflect::set(&api, &JsValue::from_str("scene_json"), scene_json.as_ref());
    let _ = Reflect::set(&api, &JsValue::from_str("state_json"), state_json.as_ref());
    let _ = Reflect::set(&api, &JsValue::from_str("view_json"), view_json.as_ref());
    set_window_global(&window, "__chartRenderer", api.as_ref());
    RENDERER_API.with(|cell| {
        *cell.borrow_mut() = Some(RendererApi {
            render,
            redraw,
            reset_view,
            scene_json,
            state_json,
            view_json,
        });
    });
}

/// wasm-bindgen 초기화. 페이지가 로드되면 자동으로 실행된다.
#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    install_panic_hook();
    init_diagnostics();
    install_renderer_api();
    match create_shell(DEFAULT_CANVAS_ID) {
        Ok(()) => {
            with_app(begin_load);
            Ok(())
        }
        Err(error) => {
            push_error(&format!("초기화 실패: {}", js_message(&error)));
            Ok(())
        }
    }
}

/// 단일 진입점: 프레임 JSON과 화면 JSON을 받아 캔버스에 다시 그린다.
#[wasm_bindgen]
pub fn render(canvas_id: &str, frame_json: &str, view_json: &str) -> Result<(), JsValue> {
    do_render(canvas_id, frame_json, view_json)
}

/// 현재 상태로 다시 그린다. 같은 입력을 두 번 그렸을 때 픽셀이 같은지 시험할 때 쓴다.
#[wasm_bindgen]
pub fn redraw() -> Result<(), JsValue> {
    do_redraw()
}

/// 마지막 장면의 진단 JSON(문자열).
#[wasm_bindgen]
pub fn scene_json() -> String {
    do_scene_json()
}

/// 마지막 화면 상태의 진단 JSON(문자열).
#[wasm_bindgen]
pub fn state_json() -> String {
    do_state_json()
}

/// 마지막 화면 입력 JSON(문자열).
#[wasm_bindgen]
pub fn view_json() -> String {
    do_view_json()
}

/// 확대·이동 상태를 자동 맞춤으로 되돌린다.
#[wasm_bindgen]
pub fn reset_view() -> Result<(), JsValue> {
    do_reset_view()
}
