use chart_analysis_jobs::{AnalysisJobs, AnalysisReply, JobFn, LookupError, QueueBusy, Runtime};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

struct Clock(Mutex<f64>);
impl Clock {
    fn new(now: f64) -> Arc<Self> {
        Arc::new(Self(Mutex::new(now)))
    }
    fn set(&self, now: f64) {
        *self.0.lock().unwrap_or_else(|error| error.into_inner()) = now;
    }
    fn runtime(self: &Arc<Self>, ids: Arc<AtomicUsize>, busy: QueueBusy) -> Runtime {
        let clock = Arc::clone(self);
        Runtime {
            clock: Arc::new(move || *clock.0.lock().unwrap_or_else(|e| e.into_inner())),
            ids: Arc::new(move || {
                let value = ids.fetch_add(1, Ordering::SeqCst);
                format!("JOB{value:021}")
            }),
            busy: Arc::new(move || busy.clone()),
        }
    }
}

fn fixed_busy() -> QueueBusy {
    QueueBusy::at(1_796_337_120.0, 2, "busy")
}

fn ids() -> Arc<AtomicUsize> {
    Arc::new(AtomicUsize::new(1))
}

#[derive(Default)]
struct Gate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}
impl Gate {
    fn enter(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.0 = true;
        self.changed.notify_all();
        while !state.1 {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
    }
    fn wait_entered(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while !state.0 {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
    }
    fn release(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.1 = true;
        self.changed.notify_all();
    }
}

fn wait_status(jobs: &AnalysisJobs, id: &str, status: &str) -> Value {
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(value) = jobs.get(id) {
            if value["status"] == status {
                return value;
            }
        }
        assert!(Instant::now() < until, "status {status} not reached");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn job(result: Value) -> JobFn {
    Arc::new(move |_force| Ok(result.clone()))
}

#[test]
fn duplicate_active_job_is_reused_and_force_is_ignored() {
    let clock = Clock::new(1000.0);
    let jobs = AnalysisJobs::with_runtime(clock.runtime(ids(), fixed_busy()));
    let gate = Arc::new(Gate::default());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&calls);
    let running = Arc::clone(&gate);
    let function: JobFn = Arc::new(move |force| {
        recorded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(force);
        running.enter();
        Ok(json!({"symbol": "AAPL", "candles": []}))
    });

    let first = jobs
        .submit("AAPL", "D", false, Arc::clone(&function))
        .unwrap_or(Value::Null);
    gate.wait_entered();
    let second = jobs
        .submit("AAPL", "D", true, Arc::clone(&function))
        .unwrap_or(Value::Null);
    assert_eq!(first["jobId"], second["jobId"]);
    assert_eq!(second["status"], "running");
    let running_value = jobs
        .get(first["jobId"].as_str().unwrap_or(""))
        .unwrap_or(Value::Null);
    assert_eq!(running_value["status"], "running");
    gate.release();

    let done = wait_status(&jobs, first["jobId"].as_str().unwrap_or(""), "done");
    assert_eq!(done["result"], json!({"symbol": "AAPL", "candles": []}));
    assert_eq!(
        calls.lock().unwrap_or_else(|e| e.into_inner()).as_slice(),
        &[false]
    );
    assert_eq!(jobs.active_count(), 0);

    let copy = jobs
        .get(first["jobId"].as_str().unwrap_or(""))
        .unwrap_or(Value::Null);
    let copy = copy["result"].clone();
    assert_eq!(copy["symbol"], "AAPL");
    let again = jobs
        .get(first["jobId"].as_str().unwrap_or(""))
        .unwrap_or(Value::Null);
    assert_eq!(again["result"]["symbol"], "AAPL");
}

#[test]
fn active_limit_returns_queue_busy_without_calling_lookup() {
    let clock = Clock::new(1000.0);
    let jobs = AnalysisJobs::with_limits(clock.runtime(ids(), fixed_busy()), 64, 1);
    let gate = Arc::new(Gate::default());
    let running = Arc::clone(&gate);
    let first = jobs
        .submit(
            "AAPL",
            "D",
            false,
            Arc::new(move |_| {
                running.enter();
                Ok(json!({}))
            }),
        )
        .unwrap_or(Value::Null);
    gate.wait_entered();
    let busy = jobs
        .submit("MSFT", "D", false, job(json!({})))
        .expect_err("active limit must reject");
    assert_eq!(busy.code, "queue-busy");
    assert_eq!(busy.status, 503);
    assert_eq!(busy.retry_at, "2026-12-03T22:32:02+00:00");
    assert_eq!(jobs.active_count(), 1);
    gate.release();
    wait_status(&jobs, first["jobId"].as_str().unwrap_or(""), "done");
    assert!(jobs.submit("MSFT", "D", false, job(json!({}))).is_ok());
}

#[test]
fn job_limit_evicts_oldest_finished_or_rejects_when_all_active() {
    let clock = Clock::new(1000.0);
    let jobs = AnalysisJobs::with_limits(clock.runtime(ids(), fixed_busy()), 1, 2);
    let first = jobs
        .submit("AAPL", "D", false, job(json!({"one": 1})))
        .unwrap_or(Value::Null);
    let first_id = first["jobId"].as_str().unwrap_or("");
    wait_status(&jobs, first_id, "done");
    clock.set(1001.0);
    let second = jobs
        .submit("MSFT", "D", false, job(json!({"two": 2})))
        .unwrap_or(Value::Null);
    assert_ne!(second["jobId"], first["jobId"]);
    assert_eq!(jobs.get(first_id), None);
    wait_status(&jobs, second["jobId"].as_str().unwrap_or(""), "done");
}

#[test]
fn job_limit_rejects_when_every_job_is_active() {
    let clock = Clock::new(1000.0);
    let jobs = AnalysisJobs::with_limits(clock.runtime(ids(), fixed_busy()), 1, 2);
    let gate = Arc::new(Gate::default());
    let running = Arc::clone(&gate);
    let first = jobs
        .submit(
            "AAPL",
            "D",
            false,
            Arc::new(move |_| {
                running.enter();
                Ok(json!({}))
            }),
        )
        .unwrap_or(Value::Null);
    gate.wait_entered();
    let busy = jobs
        .submit("MSFT", "D", false, job(json!({})))
        .expect_err("full job table without finished work must reject");
    assert_eq!(busy.code, "queue-busy");
    gate.release();
    wait_status(&jobs, first["jobId"].as_str().unwrap_or(""), "done");
}

#[test]
fn terminal_jobs_expire_after_strictly_more_than_300_seconds() {
    let clock = Clock::new(1000.0);
    let jobs = AnalysisJobs::with_runtime(clock.runtime(ids(), fixed_busy()));
    let value = jobs
        .submit("AAPL", "D", false, job(json!({"ok": true})))
        .unwrap_or(Value::Null);
    let id = value["jobId"].as_str().unwrap_or("");
    wait_status(&jobs, id, "done");
    assert_eq!(jobs.get(id).unwrap_or(Value::Null)["status"], "done");
    clock.set(1300.0);
    assert!(jobs.get(id).is_some(), "exactly 300 seconds is still kept");
    clock.set(1_300.000_1);
    assert!(jobs.get(id).is_none());
    assert_eq!(jobs.job_count(), 0);
}

#[test]
fn failed_job_masks_provider_attributes() {
    let clock = Clock::new(1000.0);
    let jobs = AnalysisJobs::with_runtime(clock.runtime(ids(), fixed_busy()));
    let value = jobs
        .submit(
            "AAPL",
            "D",
            false,
            Arc::new(|_| {
                Err(LookupError::provider("boom")
                    .with_code("network-or-timeout")
                    .with_status(429)
                    .with_retry_at("2026-12-03T22:40:00+00:00")
                    .with_last_success_at("2026-12-03T20:00:00+00:00"))
            }),
        )
        .unwrap_or(Value::Null);
    let failed = wait_status(&jobs, value["jobId"].as_str().unwrap_or(""), "failed");
    assert_eq!(
        failed["error"],
        json!({
            "kind": "network-or-timeout",
            "upstreamStatus": 429,
            "retryAt": "2026-12-03T22:40:00+00:00",
            "lastSuccessAt": "2026-12-03T20:00:00+00:00",
            "stale": true
        })
    );
    let body = AnalysisReply {
        status: 200,
        payload: failed,
    }
    .body()
    .unwrap_or_default();
    assert_eq!(
        String::from_utf8_lossy(&body),
        r#"{"jobId": "JOB000000000000000000001", "status": "failed", "symbol": "AAPL", "timeframe": "D", "updatedAt": 1000.0, "error": {"kind": "network-or-timeout", "upstreamStatus": 429, "retryAt": "2026-12-03T22:40:00+00:00", "lastSuccessAt": "2026-12-03T20:00:00+00:00", "stale": true}}"#
    );
}

#[test]
fn queue_busy_lookup_failure_has_null_upstream_status() {
    let clock = Clock::new(1000.0);
    let jobs = AnalysisJobs::with_runtime(clock.runtime(ids(), fixed_busy()));
    let value = jobs
        .submit(
            "AAPL",
            "D",
            false,
            Arc::new(|_| Err(LookupError::from(fixed_busy()))),
        )
        .unwrap_or(Value::Null);
    let failed = wait_status(&jobs, value["jobId"].as_str().unwrap_or(""), "failed");
    assert_eq!(failed["error"]["kind"], "queue-busy");
    assert_eq!(failed["error"]["upstreamStatus"], Value::Null);
    assert_eq!(failed["error"]["retryAt"], "2026-12-03T22:32:02+00:00");
    assert_eq!(failed["error"]["stale"], true);
}

#[test]
fn key_is_symbol_and_timeframe_together() {
    let clock = Clock::new(1000.0);
    let jobs = AnalysisJobs::with_runtime(clock.runtime(ids(), fixed_busy()));
    let gate = Arc::new(Gate::default());
    let running = Arc::clone(&gate);
    let first = jobs
        .submit(
            "AAPL",
            "D",
            false,
            Arc::new(move |_| {
                running.enter();
                Ok(json!({}))
            }),
        )
        .unwrap_or(Value::Null);
    gate.wait_entered();
    let second = jobs
        .submit("AAPL", "W", false, job(json!({})))
        .unwrap_or(Value::Null);
    assert_ne!(first["jobId"], second["jobId"]);
    gate.release();
    wait_status(&jobs, first["jobId"].as_str().unwrap_or(""), "done");
}
