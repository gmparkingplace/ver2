#![forbid(unsafe_code)]

//! `scripts/analysis_jobs.py`의 메모리 작업 등록부와 로컬 HTTP 경계를 옮긴 독립 크레이트다.
//!
//! - 작업 등록·중복 재사용·활성/전체 한도·완료 결과 300초 보존·실패 마스킹은
//!   [`AnalysisJobs`]가 담당한다.
//! - `/api/analysis-session`, `/api/analysis-jobs`, `/api/analysis-jobs/{id}`의
//!   같은 출처·수집 동의·세션·본문 검증은 [`AnalysisApi`]가 담당한다.
//! - 시계·식별자·큐 초과 오류·동의·세션 토큰·조회 콜백은 모두 주입한다. 이 크레이트는
//!   네트워크·DB·파일·환경 변수를 읽지 않고 실제 수집을 시작하지 않는다.
//!
//! 공개 접점과 알려진 차이는 `API.md`에 있다.

mod api;
mod jobs;
mod lookup;
mod queue;

pub use api::{local, session_matches, AnalysisApi, AnalysisReply, MAX_BODY_BYTES};
pub use jobs::{AnalysisJobs, JobFn, JobStatus, MAX_ACTIVE, MAX_JOBS, RESULT_TTL_SECONDS};
pub use lookup::{Lookup, LookupError};
pub use queue::{random_job_id, random_token, BusyFactory, Clock, IdSource, QueueBusy, Runtime};
