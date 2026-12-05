//! `chart-view` — pure Rust view model for the chart assistant.
//!
//! This crate owns the screen-level state that used to live in
//! `results/dashboard/chart-util.js`, `chart-layout.js`, and the interaction
//! handlers of `chart-first.html`. It contains no DOM, network, chart library,
//! clock, or random source: measurements, coordinates, time, and chart ranges
//! are supplied by the caller. That makes the same code testable natively and
//! compilable to WebAssembly later.

#![forbid(unsafe_code)]

pub mod dispatch;
pub mod frame;
pub mod interaction;
pub mod layout;
pub mod time;

pub use dispatch::{capabilities_json, dispatch_json, dispatch_value};
pub use frame::{
    bidx_of, is_intraday_tf, latest_time, meta_key, obs_transitions, pick_obs_labels,
    range_start_idx, range_start_idx_times, select_frame, valid_frame, Candle, Frame, FrameSource,
    ObsLabel, RangeStart, Transition, INTRADAY_TFS,
};
pub use interaction::{
    ChartInteraction, ChartOptions, Effect, InteractionSnapshot, LogicalRange, Point,
};
pub use layout::{arrange, LayoutBox, LayoutError, LayoutIcon, LayoutResult, Marker};
pub use time::{
    bar_date_val, days_from_civil, js_round, local_datetime, parse_local_date_string,
    set_month_local, BarTime, CivilDateTime, TimeError, TimeZone,
};

pub const PROTOCOL_VERSION: &str = "chart-view/1";
pub const CRATE_NAME: &str = "chart-view";
