//! 원본 `AnalysisJobs`의 메모리 등록부. 스레드 하나가 작업 하나를 실행한다.

use crate::{LookupError, QueueBusy, Runtime};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// 원본 `max_jobs` 기본값.
pub const MAX_JOBS: usize = 64;
/// 원본 `max_active` 기본값.
pub const MAX_ACTIVE: usize = 32;
/// 완료·실패 작업 보존 시간(초). `>` 비교라 정확히 300초는 남는다.
pub const RESULT_TTL_SECONDS: f64 = 300.0;

/// 등록부가 작업 스레드에서 호출하는 함수. 인자는 제출 때의 `force`다.
pub type JobFn = Arc<dyn Fn(bool) -> Result<Value, LookupError> + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }
}

struct Job {
    id: String,
    status: JobStatus,
    symbol: String,
    timeframe: String,
    updated_at: f64,
    sequence: u64,
    result: Option<Value>,
    error: Option<Value>,
}

impl Job {
    /// 원본 dict의 삽입 순서를 그대로 만든다. `result`/`error`는 `updatedAt` 뒤에 붙는다.
    fn value(&self) -> Value {
        let mut map = Map::new();
        map.insert("jobId".to_string(), Value::String(self.id.clone()));
        map.insert(
            "status".to_string(),
            Value::String(self.status.as_str().to_string()),
        );
        map.insert("symbol".to_string(), Value::String(self.symbol.clone()));
        map.insert(
            "timeframe".to_string(),
            Value::String(self.timeframe.clone()),
        );
        map.insert("updatedAt".to_string(), Value::from(self.updated_at));
        if let Some(result) = &self.result {
            map.insert("result".to_string(), result.clone());
        }
        if let Some(error) = &self.error {
            map.insert("error".to_string(), error.clone());
        }
        Value::Object(map)
    }
}

#[derive(Default)]
struct State {
    jobs: HashMap<String, Job>,
    active: HashMap<(String, String), String>,
    sequence: u64,
}

struct Inner {
    runtime: Runtime,
    max_jobs: usize,
    max_active: usize,
    state: Mutex<State>,
}

/// 원본 `AnalysisJobs`의 상태 저장·제출·조회.
#[derive(Clone)]
pub struct AnalysisJobs {
    inner: Arc<Inner>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Default for AnalysisJobs {
    fn default() -> Self {
        Self::new()
    }
}

impl AnalysisJobs {
    /// 시스템 시계·난수·기본 `QueueBusy`, 원본 한도(64/32)로 만든다.
    pub fn new() -> Self {
        Self::with_runtime(Runtime::default())
    }

    pub fn with_runtime(runtime: Runtime) -> Self {
        Self::with_limits(runtime, MAX_JOBS, MAX_ACTIVE)
    }

    pub fn with_limits(runtime: Runtime, max_jobs: usize, max_active: usize) -> Self {
        Self {
            inner: Arc::new(Inner {
                runtime,
                max_jobs,
                max_active,
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// 진행 중인 같은 `(symbol, timeframe)` 작업은 새 작업을 만들지 않고 사본을 돌려준다.
    /// `force`는 키나 재사용 판정에 쓰이지 않는다(원본과 같다).
    pub fn submit(
        &self,
        symbol: &str,
        timeframe: &str,
        force: bool,
        job: JobFn,
    ) -> Result<Value, QueueBusy> {
        let inner = Arc::clone(&self.inner);
        let mut state = lock(&inner.state);
        let now = (inner.runtime.clock)();

        // 완료·실패 작업 중 300초를 넘긴 항목만 지운다. 진행 중 작업은 만료되지 않는다.
        let expired: Vec<String> = state
            .jobs
            .iter()
            .filter(|(_, record)| {
                record.status.is_terminal() && now - record.updated_at > RESULT_TTL_SECONDS
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            state.jobs.remove(&id);
        }

        let key = (symbol.to_string(), timeframe.to_string());
        if let Some(existing) = state
            .active
            .get(&key)
            .and_then(|id| state.jobs.get(id))
            .map(Job::value)
        {
            return Ok(existing);
        }
        state.active.remove(&key);

        if state.active.len() >= inner.max_active {
            return Err((inner.runtime.busy)());
        }
        if state.jobs.len() >= inner.max_jobs {
            let oldest = state
                .jobs
                .iter()
                .filter(|(_, record)| record.status.is_terminal())
                .min_by(|(_, left), (_, right)| {
                    left.updated_at
                        .total_cmp(&right.updated_at)
                        .then(left.sequence.cmp(&right.sequence))
                })
                .map(|(id, _)| id.clone());
            match oldest {
                Some(id) => {
                    state.jobs.remove(&id);
                }
                None => return Err((inner.runtime.busy)()),
            }
        }

        state.sequence += 1;
        let id = (inner.runtime.ids)();
        let record = Job {
            id: id.clone(),
            status: JobStatus::Queued,
            symbol: symbol.to_string(),
            timeframe: timeframe.to_string(),
            updated_at: now,
            sequence: state.sequence,
            result: None,
            error: None,
        };
        let value = record.value();
        state.jobs.insert(id.clone(), record);
        state.active.insert(key.clone(), id.clone());

        let running = Arc::clone(&inner);
        let running_id = id;
        let running_key = key;
        std::thread::spawn(move || run(running, running_id, running_key, force, job));
        Ok(value)
    }

    /// 작업 사본. 완료·실패 작업이 `updatedAt`에서 300초를 넘었으면 지우고 `None`이다.
    pub fn get(&self, job_id: &str) -> Option<Value> {
        let mut state = lock(&self.inner.state);
        let now = (self.inner.runtime.clock)();
        let expired = state.jobs.get(job_id).is_some_and(|record| {
            record.status.is_terminal() && now - record.updated_at > RESULT_TTL_SECONDS
        });
        if expired {
            state.jobs.remove(job_id);
            return None;
        }
        state.jobs.get(job_id).map(Job::value)
    }

    /// 만료 정리 전을 포함한 전체 작업 수(진단용).
    pub fn job_count(&self) -> usize {
        lock(&self.inner.state).jobs.len()
    }

    /// 진행 중(활성 키) 작업 수(진단용).
    pub fn active_count(&self) -> usize {
        lock(&self.inner.state).active.len()
    }
}

fn run(inner: Arc<Inner>, id: String, key: (String, String), force: bool, job: JobFn) {
    {
        let mut state = lock(&inner.state);
        if let Some(record) = state.jobs.get_mut(&id) {
            record.status = JobStatus::Running;
            record.updated_at = (inner.runtime.clock)();
        }
    }

    let outcome = job(force);

    let mut state = lock(&inner.state);
    if let Some(record) = state.jobs.get_mut(&id) {
        match outcome {
            Ok(result) => {
                record.status = JobStatus::Done;
                record.result = Some(result);
                record.error = None;
            }
            Err(error) => {
                record.status = JobStatus::Failed;
                record.result = None;
                record.error = Some(error.failure_payload());
            }
        }
        record.updated_at = (inner.runtime.clock)();
    }
    state.active.remove(&key);
}
