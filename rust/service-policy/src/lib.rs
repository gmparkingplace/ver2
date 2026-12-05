//! 차트 보조기의 기능 동의·공급처 선택·서비스 게이트를 순수 Rust로 옮긴 접점.
//!
//! 호출자는 루트와 환경 스냅숏을 명시적으로 넘긴다. 이 라이브러리는 프로세스
//! 환경·HOME·네트워크·DB·원본 실행기를 읽지 않고, `.local.json`도 읽기만 한다.
//! 실제 수집·저장소·감시 작업자·HTTP 응답은 상위 단위가 맡는다.
//!
//! ```
//! use chart_service_policy::{Env, Policy, Provider};
//!
//! let policy = Policy::new("/합성/루트", Env::new());
//! assert_eq!(policy.shared_cache().unwrap(), false);
//! assert_eq!(policy.provider_choice("D").unwrap(), Provider::Yfinance);
//! assert_eq!(policy.sector_explorer_v2(), true);
//! ```
#![forbid(unsafe_code)]

mod config;
mod json;
mod policy;

pub use config::Env;
pub use json::JsonKind;
pub use policy::{
    default_watch_rules, Attachment, Feature, PatternFamily, Policy, PolicyError, Provider,
    SectorGate, DEFAULT_WATCH_RULES, MONITOR_FOCUS_LIMIT, MONITOR_INPUT_LIMIT,
    MONITOR_SYMBOL_LIMIT,
};
