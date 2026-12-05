//! Daily price-basis metadata ported from `scripts/time_contract.py`.
//!
//! Ported behaviour:
//! * `daily_basis_meta`
//! * `_basis_day`, `_basis_factor`, `_basis_actions`, `_basis_currency`,
//!   `_basis_session`, `_basis_shell`
//! * `_fresh`
//!
//! The market calendar, session state and confirmation judgment are **not**
//! duplicated here: `_fresh` calls `chart_market_calendar::judgment_metadata`
//! directly, and the currency rules use `chart_market_calendar::market_of`.
//!
//! Both functions are total for the JSON shapes the product passes.  Inputs
//! the Python original would raise on outside its documented JSON contract
//! (non-string `code`/`source`, a non-object frame for `_fresh`) are excluded
//! at the type boundary instead of being guessed at runtime.
//!
//! The crate is a pure library: no clock, file, environment, network or
//! Python/Node call.  `fresh` takes the current time explicitly.

#![forbid(unsafe_code)]

mod basis;
mod fresh;

pub use basis::{daily_basis_meta, BASIS_FACTOR_TOLERANCE, BASIS_META_VERSION};
pub use fresh::fresh;
