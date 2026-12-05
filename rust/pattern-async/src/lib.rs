//! `scripts/pattern_async.py`의 유한 비동기 작업함과 로컬 읽기 API를 옮긴 독립 크레이트다.
//!
//! - [`AsyncPatterns`]는 작업자 스레드 하나, FIFO 대기열, 중복 제출 합치기,
//!   완료 항목만 TTL/LRU로 제거하고 종료 시 대기 항목을 `closed` 오류로 바꾼다.
//! - [`context`]·[`placeholder`]·[`attach_frozen`]은 제출 시점의 기능·공유 저장소
//!   참조·설정을 고정하고, 공급처/달력을 다시 부르지 않는다.
//! - [`fingerprint`]는 원본 `_fingerprint`와 같은 정렬 JSON의 SHA-256이다.
//! - [`PatternJobsApi`]는 `/api/pattern-jobs`의 같은 출처·형식·응답 계약만 맡는다.
//! - 실제 계산·게시는 [`PatternServices`]/[`PatternExecutor`]로 주입한다. 이 크레이트는
//!   네트워크·공급처·개인 설정·운영 DB를 스스로 열지 않는다.
//!
//! 공개 접점과 남은 차이는 `API.md`, 원본 두 번 기록은 `verification/`에 있다.
#![forbid(unsafe_code)]

mod api;
mod canonical;
mod context;
mod error;
mod family;
mod jobs;
mod services;

pub use api::PatternJobsApi;
pub use context::{attach_frozen, context, fingerprint, placeholder};
pub use error::Error;
pub use family::{enabled_features, Family, FeatureSlot, FAMILIES};
pub use jobs::{
    AsyncPatterns, AttachFn, Clock, ContextFn, IdSource, Options, DEFAULT_MAX_JOBS,
    DEFAULT_MAX_QUEUE, DEFAULT_TTL, RETRY_AFTER_MS,
};
pub use services::{
    Context, EvidenceFn, PatternExecutor, PatternServices, PublisherExecutor, ServiceStack,
};
