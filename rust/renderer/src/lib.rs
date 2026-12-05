//! 차트 보조기의 브라우저 렌더러.
//!
//! 순수 계산(좌표·눈금·캔들·마커·장면)은 DOM 없이 네이티브에서 시험하고,
//! 같은 장면을 `wasm` 기능을 켠 빌드에서 캔버스 2D로 그린다. 지표·판단 계산은
//! 하지 않는다. `chart-entry-core::produce` / `chart-observation` 출력 JSON을
//! 입력으로 받는다(데모 프레임은 검증된 `produce`로 만든 고정 자료다).
//!
//! **원본 대조 범위**
//! - `chart-layout.js::arrange`는 원본 JS를 두 번 실행해 기록한 오라클과
//!   허용오차 0으로 대조한다(`tests/layout_oracle.rs`, `oracle/`).
//! - lightweight-charts 내부 좌표(`barSpacing → x`, `price → y`)와 축 눈금은
//!   공개 API 기록이 없어 **원본 대조 불가**다. 자체 결정성·기하 관계로만
//!   검증하며 원본 픽셀 일치를 주장하지 않는다.

#![forbid(unsafe_code)]

pub mod frame;
pub mod geom;
pub mod markers;
pub mod overlays;
pub mod scene;
pub mod ticks;
pub mod view;

#[cfg(feature = "wasm")]
pub mod web;

pub use frame::{Candle, Frame, FrameError, Line, Mark, Ohlc, Side, TimeKey, TimeValue};
pub use geom::{
    auto_price_bounds, candle_shape, fit_spacing, normalize_price_bounds, plot_rect, price_to_y,
    visible_range, y_to_price, CandleShape, Plot, Rect, Viewport, VisibleRange,
};
pub use markers::{place, MarkerLayout, MarkerSpec, PlacedMarker};
pub use overlays::{
    parse_overlays, resolve_index, Hatch, LineStyle, Overlay, OverlayParse, OverlayPoint,
    OverlayShape, OverlayX, DEFAULT_HATCH_ANGLE, DEFAULT_HATCH_SPACING, MAX_OVERLAYS, MAX_POINTS,
};
pub use scene::{
    build_scene, candle_is_drawable, time_keys, Crosshair, PlacedHatch, PlacedLine, Point2, Scene,
};
pub use ticks::{
    civil_from_days, format_price, format_time_label, nice_step, parse_time_value,
    price_tick_values, price_ticks, span_days, time_labels, PriceTick, TimeLabel,
};
pub use view::{CrosshairPoint, View};

pub const CRATE_NAME: &str = "chart-renderer";
pub const PROTOCOL_VERSION: &str = "chart-renderer/1";
/// 데모 페이지가 쓰는 캔버스 id.
pub const DEFAULT_CANVAS_ID: &str = "chart";
/// 데모 프레임을 담은 HTML 요소 id.
pub const DEFAULT_FRAME_ELEMENT_ID: &str = "chart-frame";
