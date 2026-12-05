#![forbid(unsafe_code)]

//! `scripts/request_scheduler.py`의 동시성 동작을 Rust std + `serde_json`으로 옮긴 구현.
//!
//! 단일 비행(single-flight), provider별 상한이 있는 대기열이다. HTTP 대기자는
//! 수집 작업을 소유하지 않는다.
//!
//! Python 원본과 같은 관찰 가능한 동작을 유지한다.
//!
//! - 같은 key의 요청은 하나의 비행으로 병합되고, 대기 중인 항목은 우선순위가
//!   승격되거나(interactive join), 소유자가 바뀔 때 콜백이 교체된다.
//! - 작업 콜백은 [`Job`] = `Arc<dyn Fn() -> Result<Value, JobError> + Send + Sync>`로
//!   재호출 가능하다. [`CollectionDeferred`]를 돌려주면 비행을 유지한 채 대기열
//!   뒤로 다시 들어간다.
//! - [`QueueBusy`]는 원본의 `code`/`status`/`retry_after`/`reason`/`retry_at`
//!   필드와 안내 메시지를 보존한다.
//! - 소유자([`Owner`])는 값이 아니라 동일성으로 비교한다(`Arc::ptr_eq`). 같은
//!   토큰을 복제한 요청만 서로 같은 소유자이며, 별도로 만든 토큰은 다르다.
//!
//! API: [`RequestScheduler::execute`], [`RequestScheduler::enqueue`],
//! [`RequestScheduler::cancel_pending`], [`RequestScheduler::snapshot`],
//! [`RequestScheduler::has_waiting`], [`RequestScheduler::in_flight`],
//! [`RequestScheduler::any_worker_alive`], [`RequestScheduler::close`].
//!
//! `close`는 원본처럼 대기 중인 작업만 `stopped`로 깨우고, 이미 실행 중인
//! 작업은 끝까지 둔다. 스레드 조인은 각각 최대 2초 기다린다. 2초를 넘긴
//! 수집 콜백은 `close`가 돌아온 뒤에도 살아 있으므로, 후속 정리는
//! [`RequestScheduler::any_worker_alive`]로 판단한다.

use std::collections::{BTreeMap, VecDeque};
use std::error::Error;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

/// `QueueBusy.code` 값.
pub const QUEUE_BUSY_CODE: &str = "queue-busy";
/// `QueueBusy.status` 값.
pub const QUEUE_BUSY_STATUS: u16 = 503;
/// `QueueBusy.retry_after` 기본값(초).
pub const QUEUE_BUSY_RETRY_AFTER: u64 = 2;
/// 원본 예외 메시지.
pub const QUEUE_BUSY_MESSAGE: &str = "조회 작업 진행 중 · 잠시 후 다시 확인하세요.";

/// 로컬 대기 한도 때문에 생긴 실패. 상류 장애가 아니다.
///
/// `reason`으로 경합 종류를 구분한다: `busy`, `stopped`, `queue-full`,
/// `wait-timeout`, `expired`.
#[derive(Clone, Debug)]
pub struct QueueBusy {
    /// 원본 클래스 속성 `code`.
    pub code: String,
    /// 원본 클래스 속성 `status`.
    pub status: u16,
    /// 원본 인스턴스 속성 `retry_after`(초).
    pub retry_after: u64,
    /// 원본 인스턴스 속성 `reason`.
    pub reason: String,
    /// 원본 인스턴스 속성 `retry_at`(UTC ISO-8601).
    pub retry_at: String,
    /// 예외 메시지(`Exception`의 첫 번째 인자).
    pub message: String,
}

impl QueueBusy {
    /// 기본 `retry_after`로 만든다.
    pub fn new(reason: impl Into<String>) -> Self {
        Self::with_retry_after(reason, QUEUE_BUSY_RETRY_AFTER)
    }

    /// `retry_after`(초)를 지정해 만든다. `retry_at`은 현재 UTC 시각에 더해
    /// 초 단위 이하를 유지한 ISO-8601 문자열로 계산한다.
    pub fn with_retry_after(reason: impl Into<String>, retry_after: u64) -> Self {
        Self {
            code: QUEUE_BUSY_CODE.to_string(),
            status: QUEUE_BUSY_STATUS,
            retry_after,
            reason: reason.into(),
            retry_at: iso_utc_after(retry_after),
            message: QUEUE_BUSY_MESSAGE.to_string(),
        }
    }

    /// 원본 필드를 그대로 담은 JSON 객체.
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("code".to_string(), Value::String(self.code.clone()));
        map.insert("status".to_string(), json!(self.status));
        map.insert("retry_after".to_string(), json!(self.retry_after));
        map.insert("reason".to_string(), Value::String(self.reason.clone()));
        map.insert("retry_at".to_string(), Value::String(self.retry_at.clone()));
        map.insert("message".to_string(), Value::String(self.message.clone()));
        Value::Object(map)
    }
}

impl fmt::Display for QueueBusy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for QueueBusy {}

/// 오래 걸리는 수집 작업이 체크포인트에서 워커를 양보했다는 표시.
///
/// 작업은 비행을 유지한 채 상호작용 작업 뒤로 다시 대기열에 들어간다.
/// 사용자가 고른 종목이 긴 이력 백필 전체를 기다리지 않게 하기 위해서다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CollectionDeferred;

impl CollectionDeferred {
    /// 표식 값을 만든다.
    pub fn new() -> Self {
        Self
    }
}

impl fmt::Display for CollectionDeferred {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("collection deferred")
    }
}

impl Error for CollectionDeferred {}

/// 작업 콜백. 재호출할 수 있어야 하므로 `Fn`을 `Arc`로 공유한다.
///
/// `CollectionDeferred`로 끝난 작업은 같은 콜백이 다시 호출된다.
pub type Job = Arc<dyn Fn() -> Result<Value, JobError> + Send + Sync>;

/// `Fn`을 [`Job`]으로 감싼다.
pub fn job<F>(function: F) -> Job
where
    F: Fn() -> Result<Value, JobError> + Send + Sync + 'static,
{
    Arc::new(function)
}

/// 스케줄러가 작업자에게 전달하는 실패 값.
///
/// 원본 Python 예외와 마찬가지로 대기자에게 그대로 전달되고, 병합된 대기자는
/// 각자 복제본을 받는다.
#[derive(Clone)]
pub enum JobError {
    /// 대기 한도/중지/만료 같은 로컬 거절.
    QueueBusy(QueueBusy),
    /// 체크포인트 양보. 스케줄러가 같은 작업을 다시 대기열에 넣는다.
    Deferred(CollectionDeferred),
    /// 작업 콜백이 낸 임의의 오류.
    Failed(Arc<dyn Error + Send + Sync>),
}

impl JobError {
    /// `QueueBusy(reason)`을 만든다.
    pub fn busy(reason: impl Into<String>) -> Self {
        Self::QueueBusy(QueueBusy::new(reason))
    }

    /// `retry_after`를 지정한 `QueueBusy(reason)`을 만든다.
    pub fn busy_with_retry(reason: impl Into<String>, retry_after: u64) -> Self {
        Self::QueueBusy(QueueBusy::with_retry_after(reason, retry_after))
    }

    /// `CollectionDeferred` 표식을 만든다.
    pub fn deferred() -> Self {
        Self::Deferred(CollectionDeferred)
    }

    /// 메시지만 있는 일반 작업 오류를 만든다.
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(Arc::new(JobFailure::new(message)))
    }

    /// 임의의 `Error`를 작업 오류로 감싼다.
    pub fn from_error<E>(error: E) -> Self
    where
        E: Error + Send + Sync + 'static,
    {
        Self::Failed(Arc::new(error))
    }

    /// `QueueBusy`이면 reason을 돌려준다.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::QueueBusy(busy) => Some(&busy.reason),
            _ => None,
        }
    }

    /// `CollectionDeferred`인지 확인한다.
    pub fn is_deferred(&self) -> bool {
        matches!(self, Self::Deferred(_))
    }

    /// 대기자에게 보일 메시지.
    pub fn message(&self) -> String {
        match self {
            Self::QueueBusy(busy) => busy.message.clone(),
            Self::Deferred(_) => "collection deferred".to_string(),
            Self::Failed(error) => error.to_string(),
        }
    }

    /// 비교/기록용 JSON 값. `retry_at`은 호출 시각에 따라 달라진다.
    pub fn to_json(&self) -> Value {
        match self {
            Self::QueueBusy(busy) => {
                let mut map = Map::new();
                map.insert("type".to_string(), Value::String("queue-busy".to_string()));
                if let Value::Object(fields) = busy.to_json() {
                    for (key, value) in fields {
                        map.insert(key, value);
                    }
                }
                Value::Object(map)
            }
            Self::Deferred(_) => json!({
                "type": "collection-deferred",
                "name": "CollectionDeferred",
            }),
            Self::Failed(error) => json!({
                "type": "error",
                "name": "failed",
                "message": error.to_string(),
            }),
        }
    }
}

impl fmt::Debug for JobError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::QueueBusy(busy) => formatter.debug_tuple("QueueBusy").field(busy).finish(),
            Self::Deferred(_) => formatter.write_str("CollectionDeferred"),
            Self::Failed(error) => formatter.debug_tuple("Failed").field(error).finish(),
        }
    }
}

impl fmt::Display for JobError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::QueueBusy(busy) => formatter.write_str(&busy.message),
            Self::Deferred(_) => formatter.write_str("collection deferred"),
            Self::Failed(error) => write!(formatter, "{error}"),
        }
    }
}

impl Error for JobError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::QueueBusy(busy) => Some(busy),
            Self::Deferred(deferred) => Some(deferred),
            Self::Failed(error) => Some(error.as_ref()),
        }
    }
}

impl From<QueueBusy> for JobError {
    fn from(busy: QueueBusy) -> Self {
        Self::QueueBusy(busy)
    }
}

impl From<CollectionDeferred> for JobError {
    fn from(deferred: CollectionDeferred) -> Self {
        Self::Deferred(deferred)
    }
}

/// 메시지만 가진 작업 오류. `JobError::Failed`에 담긴다.
#[derive(Debug)]
pub struct JobFailure {
    message: String,
}

impl JobFailure {
    /// 메시지로 만든다.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for JobFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for JobFailure {}

static NEXT_OWNER_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
struct OwnerInner {
    id: u64,
}

/// 취소 가능한 전용 대기 작업의 소유자 토큰.
///
/// 원본 Python은 임의 객체의 `is` 동일성을 썼다. Rust에서는 이 토큰을 복제하면
/// 같은 소유자이고, [`Owner::new`]로 새로 만들면 id가 달라도 다른 소유자다.
#[derive(Clone)]
pub struct Owner {
    inner: Arc<OwnerInner>,
}

impl Owner {
    /// 새 소유자 토큰을 만든다.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(OwnerInner {
                id: NEXT_OWNER_ID.fetch_add(1, Ordering::Relaxed),
            }),
        }
    }

    /// 진단용 고유 번호.
    pub fn id(&self) -> u64 {
        self.inner.id
    }

    /// 두 토큰이 같은 할당을 가리키는지 확인한다(`is` 동일성).
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Default for Owner {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Owner {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Owner")
            .field(&self.inner.id)
            .finish()
    }
}

struct PendingJob {
    priority: i64,
    enqueued: Instant,
    key: String,
    flight: Arc<Flight>,
    job: Job,
    background: bool,
}

impl PendingJob {
    /// 5초마다 한 단계씩 우선순위를 올려 기아를 막는 원본 계산.
    fn effective_priority(&self, now: Instant) -> f64 {
        self.priority as f64 - now.duration_since(self.enqueued).as_secs_f64() / 5.0
    }
}

struct Flight {
    state: Mutex<Option<Result<Value, JobError>>>,
    cv: Condvar,
}

impl Flight {
    fn new() -> Self {
        Self {
            state: Mutex::new(None),
            cv: Condvar::new(),
        }
    }

    /// 아직 결과가 없을 때만 기록한다. `close`와 작업자 사이의 이중 완료를 막는다.
    fn finish(&self, result: Result<Value, JobError>) -> bool {
        let mut guard = lock(&self.state);
        if guard.is_some() {
            return false;
        }
        *guard = Some(result);
        self.cv.notify_all();
        true
    }

    fn snapshot(&self) -> Option<Result<Value, JobError>> {
        let guard = lock(&self.state);
        guard.as_ref().cloned()
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Stats {
    submitted: u64,
    merged: u64,
    completed: u64,
    failed: u64,
    expired: u64,
    queue_full: u64,
    wait_timeout: u64,
    deferred: u64,
}

/// 원본 `Thread.join`이 자기 스레드에서 내는 `RuntimeError`에 해당한다.
#[derive(Debug)]
pub struct SelfJoin;
impl fmt::Display for SelfJoin {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("cannot join current thread")
    }
}
impl Error for SelfJoin {}
type Completion = (Mutex<bool>, Condvar);
struct Worker {
    id: thread::ThreadId,
    done: Arc<Completion>,
    join: Mutex<Option<JoinHandle<()>>>,
}
struct Finished(Arc<Completion>);
impl Drop for Finished {
    fn drop(&mut self) {
        *lock(&self.0 .0) = true;
        self.0 .1.notify_all();
    }
}
impl Worker {
    fn wait(&self) -> Result<(), JobError> {
        if self.id == thread::current().id() {
            return Err(JobError::from_error(SelfJoin));
        }
        let (done, _) = self
            .done
            .1
            .wait_timeout_while(lock(&self.done.0), Duration::from_secs(2), |v| !*v)
            .unwrap_or_else(|e| e.into_inner());
        let finished = *done;
        drop(done);
        if finished {
            if let Some(join) = lock(&self.join).take() {
                let _ = join.join();
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct State {
    flights: BTreeMap<String, Arc<Flight>>,
    pending: indexmap::IndexMap<String, VecDeque<PendingJob>>,
    workers: indexmap::IndexMap<String, Arc<Worker>>,
    owners: BTreeMap<String, Owner>,
    stopped: bool,
    stats: Stats,
}

/// 잠금 안에서도 호출할 수 있는 거절 생성기. 단조시계·수집 콜백과 독립이다.
pub type BusyFactory = Arc<dyn Fn(&str) -> QueueBusy + Send + Sync>;

struct Inner {
    busy_factory: BusyFactory,
    wait_seconds: f64,
    max_pending: usize,
    expire_seconds: f64,
    state: Mutex<State>,
    cv: Condvar,
}

/// 단일 비행, provider별 상한 대기열.
///
/// `clone`해서 여러 스레드가 같은 스케줄러를 공유할 수 있다. 원본과 마찬가지로
/// 종료할 때는 [`RequestScheduler::close`]를 호출해야 한다.
#[derive(Clone)]
pub struct RequestScheduler {
    inner: Arc<Inner>,
}

impl RequestScheduler {
    /// 원본 `__init__(wait_seconds=15, max_pending=32, expire_seconds=None)`.
    ///
    /// `expire_seconds`가 `None`이면 `max(60, wait_seconds * 4)`를 쓴다.
    pub fn new(wait_seconds: f64, max_pending: usize, expire_seconds: Option<f64>) -> Self {
        Self::with_busy_factory(
            wait_seconds,
            max_pending,
            expire_seconds,
            Arc::new(|reason| QueueBusy::new(reason)),
        )
    }

    pub fn with_busy_factory(
        wait_seconds: f64,
        max_pending: usize,
        expire_seconds: Option<f64>,
        busy_factory: BusyFactory,
    ) -> Self {
        let expire_seconds = expire_seconds.unwrap_or_else(|| 60.0_f64.max(wait_seconds * 4.0));
        Self {
            inner: Arc::new(Inner {
                busy_factory,
                wait_seconds,
                max_pending,
                expire_seconds,
                state: Mutex::new(State::default()),
                cv: Condvar::new(),
            }),
        }
    }

    fn busy(&self, reason: &str) -> JobError {
        JobError::QueueBusy((self.inner.busy_factory)(reason))
    }

    /// 원본 기본값과 같은 스케줄러.
    pub fn with_defaults() -> Self {
        Self::new(15.0, 32, None)
    }

    /// 대기 기본 시간(초).
    pub fn wait_seconds(&self) -> f64 {
        self.inner.wait_seconds
    }

    /// provider별 대기 상한.
    pub fn max_pending(&self) -> usize {
        self.inner.max_pending
    }

    /// 백그라운드가 아닌 작업의 만료 기준(초).
    pub fn expire_seconds(&self) -> f64 {
        self.inner.expire_seconds
    }

    /// 작업을 제출하고 결과를 기다린다. 기본 `priority=1`, `background=false`,
    /// 대기 시간은 스케줄러 설정, 소유자 없음.
    pub fn execute(&self, key: &str, provider: &str, job: Job) -> Result<Value, JobError> {
        self.execute_with(key, provider, job, 1, false, None, None)
    }

    /// 모든 실행 인자를 명시하는 제출 경로.
    ///
    /// - 같은 key의 비행이 있으면 병합한다. 대기 중인 항목이면 우선순위를
    ///   낮추고(숫자가 작을수록 우선), 소유자가 다를 때 `job`으로 교체한다.
    /// - 새 비행이면 provider 대기열 상한을 검사한다(`max_pending` 이상이면
    ///   `queue-full`).
    /// - `background`면 결과를 무한정 기다리고, 아니면 `wait_seconds`(없으면
    ///   스케줄러 기본값)까지 기다린 뒤 `wait-timeout`을 낸다.
    ///
    /// 반환값은 원본 `deepcopy(future.result())`처럼 값 복제본이다.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_with(
        &self,
        key: &str,
        provider: &str,
        job: Job,
        priority: i64,
        background: bool,
        wait_seconds: Option<f64>,
        owner: Option<&Owner>,
    ) -> Result<Value, JobError> {
        let wait = wait_seconds.unwrap_or(self.inner.wait_seconds);
        let flight = self.register_execute(key, provider, job, priority, background, owner)?;
        let timeout = if background {
            None
        } else {
            timeout_duration(wait)
        };
        match wait_on_flight(&flight, timeout) {
            Some(result) => result,
            None => {
                if let Some(result) = flight.snapshot() {
                    return result;
                }
                lock(&self.inner.state).stats.wait_timeout += 1;
                Err(self.busy("wait-timeout"))
            }
        }
    }

    /// 캐시 채움 작업을 대기자 없이 넣는다. 새 작업을 넣었으면 `true`.
    ///
    /// 호출자는 블록하지 않고 결과도 받지 않는다. 나중 요청은 같은 비행으로
    /// 병합되거나 게시된 스냅숏을 읽는다. 이미 비행이 있으면 `false`이며,
    /// 소유자가 추적된 대기 항목이면 소유를 해제하고 콜백을 이 작업으로 바꾼다.
    pub fn enqueue(&self, key: &str, provider: &str, job: Job) -> Result<bool, JobError> {
        self.enqueue_with_priority(key, provider, job, 2)
    }

    /// 우선순위를 지정하는 [`RequestScheduler::enqueue`]. 원본 기본값은 2다.
    pub fn enqueue_with_priority(
        &self,
        key: &str,
        provider: &str,
        job: Job,
        priority: i64,
    ) -> Result<bool, JobError> {
        let mut state = lock(&self.inner.state);
        if state.stopped {
            return Err(self.busy("stopped"));
        }
        if state.flights.contains_key(key) {
            state.stats.merged += 1;
            if state.owners.contains_key(key) {
                let mut replaced = false;
                if let Some(queue) = state.pending.get_mut(provider) {
                    if let Some(item) = queue.iter_mut().find(|item| item.key == key) {
                        item.priority = priority.min(item.priority);
                        item.job = job;
                        item.background = true;
                        replaced = true;
                    }
                }
                if replaced {
                    // 독립적인 차트 캐시 채움 요청도 유지한다. 감시자만의 작업이 아니다.
                    state.owners.remove(key);
                }
            }
            return Ok(false);
        }

        let over_limit =
            state.pending.entry(provider.to_string()).or_default().len() >= self.inner.max_pending;
        if over_limit {
            state.stats.queue_full += 1;
            return Err(self.busy("queue-full"));
        }

        let flight = Arc::new(Flight::new());
        state.flights.insert(key.to_string(), Arc::clone(&flight));
        state
            .pending
            .get_mut(provider)
            .expect("lane")
            .push_back(PendingJob {
                priority,
                enqueued: Instant::now(),
                key: key.to_string(),
                flight,
                job,
                background: true,
            });
        state.stats.submitted += 1;
        if !state.workers.contains_key(provider) {
            spawn_worker(&self.inner, provider, &mut state);
        }
        self.inner.cv.notify_all();
        Ok(true)
    }

    /// 소유자가 같은, 아직 시작하지 않은 대기 작업만 취소한다.
    ///
    /// 이미 원천에 도달한 작업이나 다른 요청이 맡은 작업은 취소하지 않는다.
    /// 대기자에게는 `QueueBusy('stopped')`가 전달된다. `owner=None`은 무시한다.
    pub fn cancel_pending(&self, owner: Option<&Owner>) {
        let Some(owner) = owner else {
            return;
        };
        let mut state = lock(&self.inner.state);
        let mut pending = std::mem::take(&mut state.pending);
        let mut cancelled: Vec<(String, Arc<Flight>)> = Vec::new();
        for queue in pending.values_mut() {
            let mut kept = VecDeque::with_capacity(queue.len());
            while let Some(item) = queue.pop_front() {
                let owned = state
                    .owners
                    .get(&item.key)
                    .is_some_and(|current| current.same(owner));
                if owned {
                    state.owners.remove(&item.key);
                    cancelled.push((item.key.clone(), Arc::clone(&item.flight)));
                } else {
                    kept.push_back(item);
                }
            }
            *queue = kept;
        }
        state.pending = pending;
        for (key, flight) in cancelled {
            state.flights.remove(&key);
            flight.finish(Err(self.busy("stopped")));
        }
        self.inner.cv.notify_all();
    }

    /// 원본 `snapshot()`과 같은 JSON 값.
    ///
    /// 통계 키는 `submitted`, `merged`, `completed`, `failed`, `expired`,
    /// `queueFull`, `waitTimeout`, `deferred`이고, 여기에 `inFlight`,
    /// `pendingCount`, `lanes.pending`, `lanes.workers`가 붙는다.
    pub fn snapshot(&self) -> Value {
        let state = lock(&self.inner.state);
        let stats = state.stats;
        let mut pending_lanes = Map::new();
        let mut pending_count = 0usize;
        for (lane, queue) in &state.pending {
            pending_lanes.insert(lane.clone(), json!(queue.len()));
            pending_count += queue.len();
        }
        let lanes = json!({
            "pending": Value::Object(pending_lanes),
            "workers": state.workers.len(),
        });
        let mut map = Map::new();
        map.insert("submitted".to_string(), json!(stats.submitted));
        map.insert("merged".to_string(), json!(stats.merged));
        map.insert("completed".to_string(), json!(stats.completed));
        map.insert("failed".to_string(), json!(stats.failed));
        map.insert("expired".to_string(), json!(stats.expired));
        map.insert("queueFull".to_string(), json!(stats.queue_full));
        map.insert("waitTimeout".to_string(), json!(stats.wait_timeout));
        map.insert("deferred".to_string(), json!(stats.deferred));
        map.insert("inFlight".to_string(), json!(state.flights.len()));
        map.insert("pendingCount".to_string(), json!(pending_count));
        map.insert("lanes".to_string(), lanes);
        Value::Object(map)
    }

    /// 이 provider에 상호작용 작업(기본 우선순위 2 미만)이 대기 중인지 확인한다.
    pub fn has_waiting(&self, provider: &str) -> bool {
        self.has_waiting_below(provider, 2)
    }

    /// `priority < below`인 대기 항목이 있는지 확인한다.
    pub fn has_waiting_below(&self, provider: &str, below: i64) -> bool {
        let state = lock(&self.inner.state);
        state
            .pending
            .get(provider)
            .is_some_and(|queue| queue.iter().any(|item| item.priority < below))
    }

    /// key의 비행이 아직 살아 있는지 확인한다.
    pub fn in_flight(&self, key: &str) -> bool {
        lock(&self.inner.state).flights.contains_key(key)
    }

    /// [`RequestScheduler::close`]의 2초 대기 뒤에도 수집 콜백이 살아 있는지.
    ///
    /// 워커 본체가 끝날 때(패닉 포함) 완료를 알린다. 첫 종료가 시간 제한에 걸려도
    /// 이 기록은 남으므로 콜백이 사용하는 저장소를 먼저 닫지 않는다.
    pub fn any_worker_alive(&self) -> bool {
        lock(&self.inner.state)
            .workers
            .values()
            .any(|w| !*lock(&w.done.0))
    }

    /// 스케줄러를 멈추고 대기 중인 작업을 `QueueBusy('stopped')`로 깨운다.
    ///
    /// 이미 실행 중인 작업은 끝까지 두고, 각 워커를 최대 2초 기다린다.
    /// 2초를 넘긴 워커가 있으면 돌아온 뒤 [`RequestScheduler::any_worker_alive`]가
    /// `true`다. 워커 수는 원본처럼 통계/스냅숏에 남는다.
    /// 콜백이 자기 워커를 기다리려 하면 원본처럼 실패를 반환한다.
    pub fn close(&self) -> Result<(), JobError> {
        let workers: Vec<_> = {
            let mut state = lock(&self.inner.state);
            state.stopped = true;
            state.owners.clear();
            // 큐의 생성 순서와 워커의 완료 신호는 다음 종료 호출에도 남겨 둔다.
            let State {
                pending, flights, ..
            } = &mut *state;
            for queue in pending.values_mut() {
                for item in queue.drain(..) {
                    item.flight.finish(Err(self.busy("stopped")));
                    flights.remove(&item.key);
                }
            }
            self.inner.cv.notify_all();
            state.workers.values().cloned().collect()
        };
        for worker in workers {
            worker.wait()?;
        }
        Ok(())
    }

    fn register_execute(
        &self,
        key: &str,
        provider: &str,
        job: Job,
        priority: i64,
        background: bool,
        owner: Option<&Owner>,
    ) -> Result<Arc<Flight>, JobError> {
        let mut state = lock(&self.inner.state);
        if state.stopped {
            return Err(self.busy("stopped"));
        }
        if let Some(flight) = state.flights.get(key).cloned() {
            state.stats.merged += 1;
            // 원본은 대기 항목을 실제로 찾았을 때만 소유자를 해제하고 콜백을 바꾼다.
            // provider가 다른 병합 요청은 우선순위만 내리고 소유권은 건드리지 않는다.
            let replace_job = state.owners.get(key).is_some_and(|current_owner| {
                !owner.is_some_and(|candidate| current_owner.same(candidate))
            });
            let mut promoted = false;
            if let Some(queue) = state.pending.get_mut(provider) {
                if let Some(item) = queue.iter_mut().find(|item| item.key == key) {
                    item.priority = item.priority.min(priority);
                    item.background = item.background || background;
                    if replace_job {
                        // 수동 요청이 합류하면 사용자 작업으로 전환한다. 감시 중지와 무관하다.
                        item.job = job;
                    }
                    promoted = true;
                }
            }
            if promoted && replace_job {
                state.owners.remove(key);
            }
            return Ok(flight);
        }

        let over_limit =
            state.pending.entry(provider.to_string()).or_default().len() >= self.inner.max_pending;
        if over_limit {
            state.stats.queue_full += 1;
            return Err(self.busy("queue-full"));
        }

        let flight = Arc::new(Flight::new());
        state.flights.insert(key.to_string(), Arc::clone(&flight));
        if let Some(owner) = owner {
            state.owners.insert(key.to_string(), owner.clone());
        }
        state
            .pending
            .get_mut(provider)
            .expect("lane")
            .push_back(PendingJob {
                priority,
                enqueued: Instant::now(),
                key: key.to_string(),
                flight: Arc::clone(&flight),
                job,
                background,
            });
        state.stats.submitted += 1;
        if !state.workers.contains_key(provider) {
            spawn_worker(&self.inner, provider, &mut state);
        }
        self.inner.cv.notify_all();
        Ok(flight)
    }
}

impl Default for RequestScheduler {
    fn default() -> Self {
        Self::with_defaults()
    }
}

fn spawn_worker(inner: &Arc<Inner>, provider: &str, state: &mut State) {
    let done = Arc::new(Completion::default());
    let finish = Finished(done.clone());
    let worker_inner = Arc::clone(inner);
    let lane = provider.to_string();
    let join = thread::Builder::new()
        .name(format!("chart-{provider}"))
        .spawn(move || {
            let _finish = finish;
            run_worker(worker_inner, lane);
        })
        .expect("spawn scheduler worker");
    state.workers.insert(
        provider.to_string(),
        Arc::new(Worker {
            id: join.thread().id(),
            done,
            join: Mutex::new(Some(join)),
        }),
    );
}

fn run_worker(inner: Arc<Inner>, provider: String) {
    loop {
        let picked = {
            let mut state = lock(&inner.state);
            while !state.stopped
                && state
                    .pending
                    .get(&provider)
                    .is_none_or(|queue| queue.is_empty())
            {
                state = inner
                    .cv
                    .wait(state)
                    .unwrap_or_else(|error| error.into_inner());
            }
            if state.stopped {
                return;
            }
            let now = Instant::now();
            let queue = state
                .pending
                .get_mut(&provider)
                .expect("worker lane exists");
            let mut best_index = 0usize;
            let mut best_effective = f64::INFINITY;
            let mut best_enqueued = now;
            let mut first = true;
            for (index, item) in queue.iter().enumerate() {
                let effective = item.effective_priority(now);
                let better = if first {
                    true
                } else {
                    effective < best_effective
                        || (effective == best_effective && item.enqueued < best_enqueued)
                };
                if better {
                    best_index = index;
                    best_effective = effective;
                    best_enqueued = item.enqueued;
                    first = false;
                }
            }
            let item = queue.remove(best_index).expect("selected item");
            state.owners.remove(&item.key);
            item
        };

        let PendingJob {
            priority,
            enqueued,
            key,
            flight,
            job,
            background,
        } = picked;

        if !background && enqueued.elapsed().as_secs_f64() > inner.expire_seconds {
            lock(&inner.state).stats.expired += 1;
            flight.finish(Err(JobError::QueueBusy((inner.busy_factory)("expired"))));
            let mut state = lock(&inner.state);
            state.stats.failed += 1;
            state.flights.remove(&key);
            continue;
        }

        match job() {
            Ok(value) => {
                flight.finish(Ok(value));
                let mut state = lock(&inner.state);
                state.stats.completed += 1;
                state.flights.remove(&key);
            }
            Err(JobError::Deferred(_)) => {
                let mut requeued = false;
                {
                    let mut state = lock(&inner.state);
                    state.stats.deferred += 1;
                    if !state.stopped {
                        // 비행을 유지한다: 대기자는 병합되고 체크포인트가 이어진다.
                        state
                            .pending
                            .entry(provider.clone())
                            .or_default()
                            .push_back(PendingJob {
                                priority: priority.max(2),
                                enqueued,
                                key: key.clone(),
                                flight: Arc::clone(&flight),
                                job: Arc::clone(&job),
                                background: true,
                            });
                        inner.cv.notify_all();
                        requeued = true;
                    }
                }
                if !requeued {
                    flight.finish(Err(JobError::QueueBusy((inner.busy_factory)("stopped"))));
                    let mut state = lock(&inner.state);
                    state.flights.remove(&key);
                }
            }
            Err(error) => {
                flight.finish(Err(error));
                let mut state = lock(&inner.state);
                state.stats.failed += 1;
                state.flights.remove(&key);
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

/// `timeout=None`이면 완료까지 무한 대기한다.
fn wait_on_flight(flight: &Flight, timeout: Option<Duration>) -> Option<Result<Value, JobError>> {
    let mut guard = lock(&flight.state);
    match timeout {
        None => {
            while guard.is_none() {
                guard = flight
                    .cv
                    .wait(guard)
                    .unwrap_or_else(|error| error.into_inner());
            }
            guard.as_ref().cloned()
        }
        Some(limit) => {
            let deadline = Instant::now().checked_add(limit);
            loop {
                if let Some(result) = guard.as_ref() {
                    return Some(result.clone());
                }
                let now = Instant::now();
                match deadline {
                    Some(deadline) => {
                        if now >= deadline {
                            return None;
                        }
                        let (next, _) = flight
                            .cv
                            .wait_timeout(guard, deadline - now)
                            .unwrap_or_else(|error| error.into_inner());
                        guard = next;
                    }
                    None => {
                        guard = flight
                            .cv
                            .wait(guard)
                            .unwrap_or_else(|error| error.into_inner());
                    }
                }
            }
        }
    }
}

/// Python `Future.result(timeout=...)`과 같은 한도 변환. 음수는 즉시, 유한하지
/// 않거나 너무 큰 값은 무한 대기로 본다.
fn timeout_duration(seconds: f64) -> Option<Duration> {
    if !seconds.is_finite() {
        return None;
    }
    Duration::try_from_secs_f64(seconds.max(0.0)).ok()
}

fn iso_utc_after(retry_after: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    iso_utc_from_micros(now.as_micros() + u128::from(retry_after) * 1_000_000)
}

fn iso_utc_from_micros(total_micros: u128) -> String {
    let seconds = (total_micros / 1_000_000) as i64;
    let micros = (total_micros % 1_000_000) as u32;
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    let mut text = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}");
    if micros != 0 {
        text.push_str(&format!(".{micros:06}"));
    }
    text.push_str("+00:00");
    text
}

/// Howard Hinnant의 civil-from-days. 1970-01-01 기준 일 수를 역변환한다.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_format_matches_python_isoformat_shape() {
        // 2024-02-29T00:00:00.123456+00:00
        let text = iso_utc_from_micros(1_709_164_800_123_456);
        assert_eq!(text, "2024-02-29T00:00:00.123456+00:00");
        let text = iso_utc_from_micros(1_796_337_120_123_000);
        assert_eq!(text, "2026-12-03T22:32:00.123000+00:00");
        let text = iso_utc_from_micros(0);
        assert_eq!(text, "1970-01-01T00:00:00+00:00");
    }

    #[test]
    fn queue_busy_keeps_original_fields() {
        let busy = QueueBusy::with_retry_after("queue-full", 3);
        assert_eq!(busy.code, "queue-busy");
        assert_eq!(busy.status, 503);
        assert_eq!(busy.retry_after, 3);
        assert_eq!(busy.reason, "queue-full");
        assert_eq!(busy.message, QUEUE_BUSY_MESSAGE);
        assert!(busy.retry_at.ends_with("+00:00"));
        assert_eq!(busy.to_json()["reason"], "queue-full");
    }

    #[test]
    fn owner_identity_is_allocation_identity() {
        let first = Owner::new();
        let clone = first.clone();
        let second = Owner::new();
        assert!(first.same(&clone));
        assert!(!first.same(&second));
        assert_ne!(first.id(), second.id());
    }

    #[test]
    fn public_types_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RequestScheduler>();
        assert_send_sync::<Owner>();
        assert_send_sync::<JobError>();
        assert_send_sync::<Job>();
    }

    #[test]
    fn timeout_conversion() {
        assert_eq!(timeout_duration(-1.0), Some(Duration::ZERO));
        assert_eq!(timeout_duration(f64::INFINITY), None);
        assert_eq!(timeout_duration(0.05), Some(Duration::from_secs_f64(0.05)));
    }
}
