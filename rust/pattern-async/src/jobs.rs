//! 원본 `AsyncPatterns`: 작업자 한 개, FIFO 대기열, 중복 제출 합치기,
//! 완료 항목만 TTL/LRU로 제거하고 종료 시 대기 항목을 명시적 오류로 바꾼다.

use crate::context as context_values;
use crate::services::{Context, PatternServices};
use crate::Error;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const RETRY_AFTER_MS: u64 = 300;
pub const DEFAULT_MAX_JOBS: usize = 64;
pub const DEFAULT_MAX_QUEUE: usize = 16;
pub const DEFAULT_TTL: f64 = 300.0;

pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;
pub type IdSource = Arc<dyn Fn() -> String + Send + Sync>;
pub type AttachFn = Arc<dyn Fn(&Value) -> Result<Value, Error> + Send + Sync>;
pub type ContextFn = Arc<dyn Fn(&Value) -> Result<Context, Error> + Send + Sync>;

/// 생성자 인자. 원본 기본값은 64/16/300초다.
pub struct Options {
    pub clock: Clock,
    pub ids: IdSource,
    pub max_jobs: usize,
    pub max_queue: usize,
    pub ttl: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            clock: Arc::new(system_clock),
            ids: Arc::new(random_id),
            max_jobs: DEFAULT_MAX_JOBS,
            max_queue: DEFAULT_MAX_QUEUE,
            ttl: DEFAULT_TTL,
        }
    }
}

fn system_clock() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

static FALLBACK_ID: AtomicU64 = AtomicU64::new(1);

fn random_id() -> String {
    let mut bytes = [0_u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let value = FALLBACK_ID.fetch_add(1, Ordering::Relaxed);
        return format!("{value:032x}");
    }
    let mut out = String::with_capacity(32);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JobState {
    Pending,
    Ready,
    Error,
}

impl JobState {
    fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ready => "ready",
            Self::Error => "error",
        }
    }
}

#[derive(Clone)]
struct Job {
    id: String,
    key: String,
    state: JobState,
    identity: Value,
    updated_at: f64,
    fields: Option<Value>,
    error: Option<Value>,
}

struct State {
    jobs: VecDeque<Job>,
    keys: HashMap<String, String>,
    closed: bool,
}

struct Work {
    id: String,
    payload: Value,
    context: Context,
}

/// Python `Queue(maxsize)`의 FIFO·용량·비블로킹 투입·차단 수신.
struct Queue {
    inner: Mutex<VecDeque<Option<Work>>>,
    ready: Condvar,
    capacity: usize,
}

impl Queue {
    fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            capacity,
        }
    }

    fn try_push(&self, item: Option<Work>) -> bool {
        let mut queue = match self.inner.lock() {
            Ok(queue) => queue,
            Err(_) => return false,
        };
        if queue.len() >= self.capacity {
            return false;
        }
        queue.push_back(item);
        self.ready.notify_one();
        true
    }

    fn pop(&self) -> Option<Option<Work>> {
        let mut queue = match self.inner.lock() {
            Ok(queue) => queue,
            Err(_) => return None,
        };
        loop {
            if let Some(item) = queue.pop_front() {
                return Some(item);
            }
            queue = match self.ready.wait(queue) {
                Ok(queue) => queue,
                Err(_) => return None,
            };
        }
    }

    fn try_pop(&self) -> Option<Option<Work>> {
        self.inner.lock().ok()?.pop_front()
    }

    fn len(&self) -> usize {
        self.inner.lock().map_or(0, |queue| queue.len())
    }
}

struct Shared {
    services: Arc<dyn PatternServices>,
    attach_fn: Mutex<Option<AttachFn>>,
    clock: Clock,
    state: Mutex<State>,
    queue: Queue,
    outstanding: Mutex<usize>,
    outstanding_cv: Condvar,
    done: Mutex<bool>,
    done_cv: Condvar,
}

impl Shared {
    fn task_done(&self) {
        if let Ok(mut outstanding) = self.outstanding.lock() {
            *outstanding = outstanding.saturating_sub(1);
            if *outstanding == 0 {
                self.outstanding_cv.notify_all();
            }
        }
    }

    fn add_outstanding(&self) {
        if let Ok(mut outstanding) = self.outstanding.lock() {
            *outstanding = outstanding.saturating_add(1);
        }
    }

    fn finish(&self) {
        if let Ok(mut done) = self.done.lock() {
            *done = true;
            self.done_cv.notify_all();
        }
    }

    fn process(&self, work: Work) {
        let calculate = self.attach_fn.lock().ok().and_then(|slot| slot.clone());
        let result = match calculate {
            Some(calculate) => calculate(&work.payload),
            None => context_values::attach_frozen(&*self.services, &work.payload, &work.context),
        };
        let fields = match result {
            Ok(value) => {
                let mut fields = Map::new();
                let mut failed = false;
                for slot in &work.context.features {
                    match value.get(slot.field) {
                        Some(Value::Object(field)) => {
                            if field.get("sourceStatus").and_then(Value::as_str) == Some("error") {
                                failed = true;
                            }
                            fields.insert(slot.field.to_string(), Value::Object(field.clone()));
                        }
                        _ => failed = true,
                    }
                    if failed {
                        break;
                    }
                }
                (!failed).then(|| Value::Object(fields))
            }
            Err(_) => None,
        };
        let now = (self.clock)();
        if let Ok(mut state) = self.state.lock() {
            if let Some(job) = state.jobs.iter_mut().find(|job| job.id == work.id) {
                if job.state == JobState::Pending {
                    match fields {
                        Some(fields) => {
                            job.state = JobState::Ready;
                            job.fields = Some(fields);
                            job.error = None;
                        }
                        None => {
                            job.state = JobState::Error;
                            job.fields = None;
                            job.error = Some(json!({"kind": "calculation-error"}));
                        }
                    }
                    job.updated_at = now;
                }
            }
        }
        self.task_done();
    }

    fn wait_done(&self, timeout: Option<Duration>) {
        let mut done = match self.done.lock() {
            Ok(done) => done,
            Err(_) => return,
        };
        match timeout {
            None => {
                while !*done {
                    done = match self.done_cv.wait(done) {
                        Ok(done) => done,
                        Err(_) => return,
                    };
                }
            }
            Some(limit) => {
                let _ = self.done_cv.wait_timeout(done, limit);
            }
        }
    }
}

fn worker_loop(shared: Arc<Shared>) {
    while let Some(item) = shared.queue.pop() {
        match item {
            Some(work) => shared.process(work),
            None => {
                shared.task_done();
                shared.finish();
                return;
            }
        }
    }
    shared.finish();
}

/// 원본 `AsyncPatterns`의 공개 상태와 조작.
pub struct AsyncPatterns {
    shared: Arc<Shared>,
    context_fn: ContextFn,
    ids: IdSource,
    max_jobs: usize,
    max_queue: usize,
    ttl: f64,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl AsyncPatterns {
    pub fn new(services: Arc<dyn PatternServices>) -> Self {
        let context_services = Arc::clone(&services);
        Self::build(
            services,
            Options::default(),
            Arc::new(move |payload| context_values::context(&*context_services, payload)),
            None,
        )
    }

    pub fn with_options(
        services: Arc<dyn PatternServices>,
        options: Options,
    ) -> Result<Self, Error> {
        if options.max_jobs < 1 || options.max_queue < 1 || options.ttl <= 0.0 {
            return Err(Error::InvalidLimits);
        }
        let context_services = Arc::clone(&services);
        let built = Self::build(
            services,
            options,
            Arc::new(move |payload| context_values::context(&*context_services, payload)),
            None,
        );
        Ok(built)
    }

    fn build(
        services: Arc<dyn PatternServices>,
        options: Options,
        context_fn: ContextFn,
        attach_fn: Option<AttachFn>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                services,
                attach_fn: Mutex::new(attach_fn),
                clock: options.clock,
                state: Mutex::new(State {
                    jobs: VecDeque::new(),
                    keys: HashMap::new(),
                    closed: false,
                }),
                queue: Queue::new(options.max_queue),
                outstanding: Mutex::new(0),
                outstanding_cv: Condvar::new(),
                done: Mutex::new(false),
                done_cv: Condvar::new(),
            }),
            context_fn,
            ids: options.ids,
            max_jobs: options.max_jobs,
            max_queue: options.max_queue,
            ttl: options.ttl,
            worker: Mutex::new(None),
        }
    }

    pub fn with_context_fn(mut self, context_fn: ContextFn) -> Self {
        self.context_fn = context_fn;
        self
    }

    pub fn with_attach_fn(self, attach_fn: AttachFn) -> Self {
        if let Ok(mut slot) = self.shared.attach_fn.lock() {
            *slot = Some(attach_fn);
        }
        self
    }

    pub fn max_jobs(&self) -> usize {
        self.max_jobs
    }

    pub fn max_queue(&self) -> usize {
        self.max_queue
    }

    pub fn ttl(&self) -> f64 {
        self.ttl
    }

    pub fn worker_started(&self) -> bool {
        self.worker.lock().is_ok_and(|worker| worker.is_some())
    }

    fn lock_state(&self) -> Result<MutexGuard<'_, State>, Error> {
        self.shared.state.lock().map_err(|_| Error::Poisoned)
    }

    fn evict_locked(&self, state: &mut State, now: f64) {
        let mut index = 0;
        while index < state.jobs.len() {
            let remove = state.jobs.get(index).is_some_and(|job| {
                job.state != JobState::Pending && now - job.updated_at >= self.ttl
            });
            if remove {
                if let Some(job) = state.jobs.remove(index) {
                    if state.keys.get(&job.key) == Some(&job.id) {
                        state.keys.remove(&job.key);
                    }
                }
            } else {
                index += 1;
            }
        }
    }

    fn remove_locked(&self, state: &mut State, ident: &str) -> Option<Job> {
        let index = state.jobs.iter().position(|job| job.id == ident)?;
        let job = state.jobs.remove(index)?;
        if state.keys.get(&job.key) == Some(&job.id) {
            state.keys.remove(&job.key);
        }
        Some(job)
    }

    fn start_worker(&self) -> Result<(), Error> {
        let mut worker = self.worker.lock().map_err(|_| Error::Poisoned)?;
        if worker.is_some() {
            return Ok(());
        }
        let shared = Arc::clone(&self.shared);
        let handle = thread::Builder::new()
            .name("chart-patterns".to_string())
            .spawn(move || worker_loop(shared))
            .map_err(|_| Error::WorkerStart)?;
        *worker = Some(handle);
        Ok(())
    }

    fn public(job: &Job) -> Value {
        let mut value = Map::new();
        value.insert("id".to_string(), Value::String(job.id.clone()));
        value.insert(
            "state".to_string(),
            Value::String(job.state.name().to_string()),
        );
        value.insert("retryAfterMs".to_string(), Value::from(RETRY_AFTER_MS));
        value.insert("identity".to_string(), job.identity.clone());
        if job.state == JobState::Ready {
            value.insert(
                "fields".to_string(),
                job.fields.clone().unwrap_or(Value::Null),
            );
        } else if job.state == JobState::Error {
            value.insert(
                "error".to_string(),
                job.error.clone().unwrap_or(Value::Null),
            );
        }
        Value::Object(value)
    }

    fn metadata(result: &Value) -> Value {
        let mut value = Map::new();
        for name in ["id", "state", "retryAfterMs"] {
            value.insert(
                name.to_string(),
                result.get(name).cloned().unwrap_or(Value::Null),
            );
        }
        if let Some(error) = result.get("error") {
            value.insert("error".to_string(), error.clone());
        }
        Value::Object(value)
    }

    fn identity(payload: &Value) -> Result<Value, Error> {
        let tf = payload.get("tf").and_then(Value::as_str).unwrap_or("D");
        let mut value = Map::new();
        value.insert(
            "symbol".to_string(),
            payload
                .get("symbol")
                .cloned()
                .ok_or(Error::InvalidPayload("symbol"))?,
        );
        value.insert("timeframe".to_string(), Value::String(tf.to_string()));
        for name in ["source", "dataRevision", "snapshotId", "fetchedAt"] {
            value.insert(
                name.to_string(),
                payload.get(name).cloned().unwrap_or(Value::Null),
            );
        }
        Ok(Value::Object(value))
    }

    fn errored(ident: &str, kind: &str) -> Value {
        json!({
            "id": ident,
            "state": "error",
            "retryAfterMs": RETRY_AFTER_MS,
            "error": {"kind": kind},
        })
    }

    /// 원본 `attach`: 제출·중복 합치기·포화·오류 표시를 한 번에 처리한다.
    pub fn attach(&self, payload: &Value) -> Result<Value, Error> {
        let context = (self.context_fn)(payload)?;
        if context.features.is_empty() {
            return Ok(payload.clone());
        }
        let mut output = payload.clone();
        if !output.is_object() {
            return Err(Error::InvalidPayload("payload-not-object"));
        }
        let mut placeholders = Vec::new();
        {
            let target = output
                .as_object_mut()
                .ok_or(Error::InvalidPayload("payload-not-object"))?;
            for slot in &context.features {
                let value = context_values::placeholder(
                    &*self.shared.services,
                    payload,
                    slot.family,
                    context.shared,
                )?;
                target.insert(slot.field.to_string(), value.clone());
                placeholders.push(value);
            }
        }
        if !placeholders
            .iter()
            .any(|value| value.get("sourceStatus").and_then(Value::as_str) == Some("computing"))
        {
            return Ok(output);
        }
        let key = context_values::fingerprint(payload, &context, (self.shared.clock)())?;
        let mut start = false;
        let result = {
            let mut state = self.lock_state()?;
            let now = (self.shared.clock)();
            self.evict_locked(&mut state, now);
            if let Some(ident) = state.keys.get(&key).cloned() {
                if let Some(index) = state.jobs.iter().position(|job| job.id == ident) {
                    if let Some(job) = state.jobs.remove(index) {
                        state.jobs.push_back(job);
                    }
                }
                state
                    .jobs
                    .iter()
                    .find(|job| job.id == ident)
                    .map(Self::public)
                    .unwrap_or_else(|| Self::errored(&ident, "busy"))
            } else {
                while state.jobs.len() >= self.max_jobs {
                    let victim = state
                        .jobs
                        .iter()
                        .position(|job| job.state != JobState::Pending);
                    match victim {
                        Some(index) => {
                            if let Some(job) = state.jobs.remove(index) {
                                if state.keys.get(&job.key) == Some(&job.id) {
                                    state.keys.remove(&job.key);
                                }
                            }
                        }
                        None => break,
                    }
                }
                let ident = (self.ids)();
                if state.closed
                    || state.jobs.len() >= self.max_jobs
                    || self.shared.queue.len() >= self.max_queue
                {
                    Self::errored(&ident, if state.closed { "closed" } else { "busy" })
                } else {
                    let job = Job {
                        id: ident.clone(),
                        key: key.clone(),
                        state: JobState::Pending,
                        identity: Self::identity(payload)?,
                        updated_at: (self.shared.clock)(),
                        fields: None,
                        error: None,
                    };
                    let result = Self::public(&job);
                    state.jobs.push_back(job);
                    state.keys.insert(key, ident.clone());
                    let work = Work {
                        id: ident.clone(),
                        payload: payload.clone(),
                        context: context.clone(),
                    };
                    self.shared.add_outstanding();
                    if self.shared.queue.try_push(Some(work)) {
                        start = true;
                        result
                    } else {
                        self.shared.task_done();
                        self.remove_locked(&mut state, &ident);
                        Self::errored(&ident, "busy")
                    }
                }
            }
        };
        if start {
            self.start_worker()?;
        }
        if result.get("state").and_then(Value::as_str) == Some("ready") {
            if let (Some(target), Some(fields)) = (
                output.as_object_mut(),
                result.get("fields").and_then(Value::as_object),
            ) {
                for (name, value) in fields {
                    target.insert(name.clone(), value.clone());
                }
            }
        } else if result.get("state").and_then(Value::as_str) == Some("error") {
            let kind = result
                .get("error")
                .and_then(|error| error.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("busy")
                .to_string();
            if let Some(target) = output.as_object_mut() {
                for (slot, placeholder) in context.features.iter().zip(placeholders.iter()) {
                    if placeholder.get("sourceStatus").and_then(Value::as_str) == Some("computing")
                    {
                        let mut value = placeholder.as_object().cloned().unwrap_or_default();
                        value.insert(
                            "sourceStatus".to_string(),
                            Value::String("error".to_string()),
                        );
                        value.insert("errorCode".to_string(), Value::String(kind.clone()));
                        target.insert(slot.field.to_string(), Value::Object(value));
                    }
                }
            }
        }
        if let Some(target) = output.as_object_mut() {
            target.insert("patternJob".to_string(), Self::metadata(&result));
        }
        Ok(output)
    }

    /// 원본 `get`: 형식이 틀리면 오류, 없거나 만료면 `None`.
    pub fn get(&self, ident: &str) -> Result<Option<Value>, Error> {
        if !valid_id(ident) {
            return Err(Error::InvalidJobId);
        }
        let now = (self.shared.clock)();
        let mut state = self.lock_state()?;
        self.evict_locked(&mut state, now);
        let Some(index) = state.jobs.iter().position(|job| job.id == ident) else {
            return Ok(None);
        };
        let Some(job) = state.jobs.remove(index) else {
            return Ok(None);
        };
        let value = Self::public(&job);
        state.jobs.push_back(job);
        Ok(Some(value))
    }

    /// 원본 `queue.join()`: 투입한 작업과 종료 표식이 모두 끝날 때까지 기다린다.
    pub fn join(&self) {
        let mut outstanding = match self.shared.outstanding.lock() {
            Ok(value) => value,
            Err(_) => return,
        };
        while *outstanding > 0 {
            outstanding = match self.shared.outstanding_cv.wait(outstanding) {
                Ok(value) => value,
                Err(_) => return,
            };
        }
    }

    /// 원본 `shutdown`: 대기 항목을 `closed`로 바꾸고 새 작업을 거절한다.
    pub fn shutdown(&self, wait: bool, timeout: Option<Duration>) {
        let mut state = match self.shared.state.lock() {
            Ok(state) => state,
            Err(_) => return,
        };
        if !state.closed {
            state.closed = true;
            loop {
                match self.shared.queue.try_pop() {
                    Some(Some(work)) => {
                        if let Some(job) = state.jobs.iter_mut().find(|job| job.id == work.id) {
                            if job.state == JobState::Pending {
                                job.state = JobState::Error;
                                job.fields = None;
                                job.error = Some(json!({"kind": "closed"}));
                                job.updated_at = (self.shared.clock)();
                            }
                        }
                        self.shared.task_done();
                    }
                    Some(None) => self.shared.task_done(),
                    None => break,
                }
            }
            let has_worker = self.worker.lock().is_ok_and(|worker| worker.is_some());
            if has_worker {
                self.shared.add_outstanding();
                if !self.shared.queue.try_push(None) {
                    self.shared.task_done();
                }
            }
        }
        drop(state);
        if wait {
            let has_worker = self.worker.lock().is_ok_and(|worker| worker.is_some());
            if has_worker {
                self.shared.wait_done(timeout);
            }
        }
    }

    /// 시험·진단용 상태 사본. 원본에는 없는 읽기 전용 접점이다.
    pub fn snapshot(&self) -> Value {
        let state = self.shared.state.lock();
        let worker = self.worker.lock();
        let mut jobs = Map::new();
        let mut order = Vec::new();
        if let Ok(state) = &state {
            for job in &state.jobs {
                order.push(Value::String(job.id.clone()));
                let mut row = Map::new();
                row.insert(
                    "state".to_string(),
                    Value::String(job.state.name().to_string()),
                );
                row.insert("key".to_string(), Value::String(job.key.clone()));
                row.insert("updatedAt".to_string(), Value::from(job.updated_at));
                row.insert("identity".to_string(), job.identity.clone());
                row.insert(
                    "error".to_string(),
                    job.error.clone().unwrap_or(Value::Null),
                );
                row.insert(
                    "fields".to_string(),
                    job.fields.clone().unwrap_or(Value::Null),
                );
                jobs.insert(job.id.clone(), Value::Object(row));
            }
        }
        let mut value = Map::new();
        value.insert("order".to_string(), Value::Array(order));
        value.insert(
            "keys".to_string(),
            state
                .as_ref()
                .map(|state| {
                    let mut keys = Map::new();
                    let mut pairs: Vec<_> = state.keys.iter().collect();
                    pairs.sort_by_key(|(key, _)| *key);
                    for (key, ident) in pairs {
                        keys.insert(key.clone(), Value::String(ident.clone()));
                    }
                    Value::Object(keys)
                })
                .unwrap_or_else(|_| Value::Object(Map::new())),
        );
        value.insert("jobs".to_string(), Value::Object(jobs));
        value.insert(
            "qsize".to_string(),
            Value::from(self.shared.queue.len() as u64),
        );
        value.insert(
            "closed".to_string(),
            Value::Bool(state.as_ref().is_ok_and(|state| state.closed)),
        );
        value.insert(
            "worker_started".to_string(),
            Value::Bool(worker.as_ref().is_ok_and(|worker| worker.is_some())),
        );
        value.insert(
            "worker_alive".to_string(),
            Value::Bool(
                worker
                    .as_ref()
                    .is_ok_and(|worker| worker.as_ref().is_some_and(|h| !h.is_finished())),
            ),
        );
        Value::Object(value)
    }
}

impl Drop for AsyncPatterns {
    fn drop(&mut self) {
        self.shutdown(false, None);
    }
}

fn valid_id(ident: &str) -> bool {
    ident.len() == 32
        && ident
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
