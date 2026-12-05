//! 차트 보조기 화면(페이지 셸·패널·차트 연결)을 Rust에서 WebAssembly로 옮긴다.
//!
//! 계산은 하지 않는다. 표시할 진입·관찰 판정은 이미 원본과 대조된
//! `chart-entry-core`·`chart-observation-core` 출력을 그대로 쓰고, 차트는
//! `chart-renderer`의 공개 API를 호출한다. 이 crate는 페이지 셸·상태·표시 조합만 맡는다.

#![forbid(unsafe_code)]

pub mod api;
pub mod fmt;
pub mod help_text;
pub mod panels;
pub mod research;
pub mod realtime;
pub mod screener_model;
pub mod screener_panel;
pub mod sector;
pub mod stage2;
pub mod stage3;
pub mod verdict;
pub mod watchlist;

#[cfg(feature = "wasm")]
mod app;

#[cfg(feature = "wasm")]
pub use app::{ui_errors_json, ui_panels_json, ui_state_json};

/// 화면 고정 자료(생성물). `examples/gen_fixtures.rs`가 만든다.
pub const FIXTURE: &str = include_str!("../verification/fixture-data.json");

/// 화면 계약 이름.
pub const UI_PROTOCOL: &str = "chart-ui/1";
