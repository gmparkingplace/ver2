//! 원본 `scripts/analysis_jobs.py`를 두 번 기록한 결과를 Rust가 그대로 재생하는지 확인한다.
//! 기록은 `verification/record.py`가 만들며, 두 실행이 바이트 단위로 같아야 한다.

use chart_analysis_jobs::{AnalysisApi, AnalysisJobs, Lookup, LookupError, QueueBusy, Runtime};
use chart_offline_server::Request;
use serde_json::{json, Value};
use std::fs;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const TOKEN: &str = "fixed-session-token";
const PORT: u16 = 9444;
const BASE_EPOCH: f64 = 1_796_337_120.0;

#[derive(Default)]
struct GateState {
    entered: bool,
    released: bool,
    block: bool,
    symbol: Option<String>,
}

#[derive(Default)]
struct Gate {
    state: Mutex<GateState>,
    changed: Condvar,
}

impl Gate {
    fn reset(&self, symbol: &str) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.entered = false;
        state.released = false;
        state.block = true;
        state.symbol = Some(symbol.to_string());
    }

    fn maybe_enter(&self, symbol: &str) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.block && state.symbol.as_deref() == Some(symbol) {
            state.block = false;
            state.entered = true;
            self.changed.notify_all();
            while !state.released {
                state = self
                    .changed
                    .wait(state)
                    .unwrap_or_else(|error| error.into_inner());
            }
        }
    }

    fn wait_entered(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        while !state.entered {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
    }

    fn release(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.released = true;
        self.changed.notify_all();
    }
}

type Call = (String, String, bool, bool);

struct RecordedLookup {
    gate: Arc<Gate>,
    calls: Mutex<Vec<Call>>,
}

impl RecordedLookup {
    fn calls(&self) -> Vec<Call> {
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
}

impl Lookup for RecordedLookup {
    fn lookup(
        &self,
        symbol: &str,
        timeframe: &str,
        force: bool,
        background: bool,
    ) -> Result<Value, LookupError> {
        let mode = if timeframe == "H4" {
            "intraday"
        } else {
            "lookup"
        };
        self.calls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push((mode.to_string(), symbol.to_string(), force, background));
        self.gate.maybe_enter(symbol);
        match symbol {
            "MSFT" => Err(LookupError::provider("provider failure")
                .with_code("network-or-timeout")
                .with_status(429)
                .with_retry_at("2026-12-03T22:40:00+00:00")
                .with_last_success_at("2026-12-03T20:00:00+00:00")),
            "TSLA" => Err(LookupError::provider("plain provider failure")),
            "NVDA" => Err(LookupError::from(QueueBusy::at(BASE_EPOCH, 2, "busy"))),
            _ => Ok(json!({"symbol": symbol, "mode": mode})),
        }
    }
}

struct Harness {
    clock: Arc<Mutex<f64>>,
    ids: Arc<AtomicUsize>,
    consent: Arc<AtomicBool>,
    gate: Arc<Gate>,
    lookup: Arc<RecordedLookup>,
    jobs: Arc<AnalysisJobs>,
    api: AnalysisApi,
}

impl Harness {
    fn new() -> Self {
        let clock = Arc::new(Mutex::new(1000.0));
        let ids = Arc::new(AtomicUsize::new(0));
        let consent = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(Gate::default());
        let lookup = Arc::new(RecordedLookup {
            gate: Arc::clone(&gate),
            calls: Mutex::new(Vec::new()),
        });
        let jobs = Arc::new(AnalysisJobs::with_limits(runtime(&clock, &ids), 64, 32));
        let api = api(&jobs, &consent, &lookup);
        Self {
            clock,
            ids,
            consent,
            gate,
            lookup,
            jobs,
            api,
        }
    }

    fn set_registry(&mut self, max_jobs: usize, max_active: usize) {
        self.jobs = Arc::new(AnalysisJobs::with_limits(
            runtime(&self.clock, &self.ids),
            max_jobs,
            max_active,
        ));
        self.api = api(&self.jobs, &self.consent, &self.lookup);
    }
}

fn runtime(clock: &Arc<Mutex<f64>>, ids: &Arc<AtomicUsize>) -> Runtime {
    let clock = Arc::clone(clock);
    let ids = Arc::clone(ids);
    Runtime {
        clock: Arc::new(move || *clock.lock().unwrap_or_else(|error| error.into_inner())),
        ids: Arc::new(move || {
            let value = ids.fetch_add(1, Ordering::SeqCst) + 1;
            format!("JOB{value:021}")
        }),
        busy: Arc::new(|| QueueBusy::at(BASE_EPOCH, 2, "busy")),
    }
}

fn api(
    jobs: &Arc<AnalysisJobs>,
    consent: &Arc<AtomicBool>,
    lookup: &Arc<RecordedLookup>,
) -> AnalysisApi {
    let consent = Arc::clone(consent);
    AnalysisApi::new(
        Arc::clone(jobs),
        TOKEN,
        move || consent.load(Ordering::SeqCst),
        lookup.clone(),
    )
}

fn fixtures(name: &str) -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("verification")
        .join("data")
        .join(name);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap_or_else(|error| panic!("{line}: {error}")))
        .collect()
}

fn wait_job(jobs: &AnalysisJobs, id: &str, status: &str) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(value) = jobs.get(id) {
            if value["status"] == status {
                return;
            }
        }
        assert!(
            Instant::now() < until,
            "{id} did not reach {status} in time"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn replay(record: &Value, harness: &mut Harness, case: usize) {
    let kind = record["kind"].as_str().unwrap_or("");
    match kind {
        "http" => {
            let request = &record["request"];
            let method = request["method"].as_str().unwrap_or("");
            let path = request["path"].as_str().unwrap_or("");
            let mut headers = Vec::new();
            for pair in request["headers"].as_array().into_iter().flatten() {
                headers.push((
                    pair[0].as_str().unwrap_or("").to_string(),
                    pair[1].as_str().unwrap_or("").to_string(),
                ));
            }
            let body = request["body"].as_str().unwrap_or("").as_bytes().to_vec();
            let request = Request {
                method: method.to_string(),
                target: path.to_string(),
                headers,
                body,
                peer_ip: Ipv4Addr::LOCALHOST.into(),
            };
            let consent = record["consent"].as_bool().unwrap_or(false);
            harness.consent.store(consent, Ordering::SeqCst);
            let reply = harness.api.route(&request, path, "", PORT);
            let handled = reply.is_some();
            assert_eq!(
                handled,
                record["handled"].as_bool().unwrap_or(false),
                "{case} {} handled",
                record["case"].as_str().unwrap_or("")
            );
            if let Some(reply) = reply {
                assert_eq!(
                    u64::from(reply.status),
                    record["status"].as_u64().unwrap_or(0),
                    "{case} {} status",
                    record["case"].as_str().unwrap_or("")
                );
                let body = reply.body().unwrap_or_default();
                let expected: Vec<(String, String)> = record["headers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|pair| {
                        (
                            pair[0].as_str().unwrap_or("").to_string(),
                            pair[1].as_str().unwrap_or("").to_string(),
                        )
                    })
                    .collect();
                assert_eq!(
                    reply.headers(body.len()),
                    expected,
                    "{case} {} headers",
                    record["case"].as_str().unwrap_or("")
                );
                assert_eq!(
                    String::from_utf8_lossy(&body),
                    record["body"].as_str().unwrap_or(""),
                    "{case} {} body",
                    record["case"].as_str().unwrap_or("")
                );
            }
        }
        "set_clock" => {
            let value = record["value"].as_f64().unwrap_or(0.0);
            *harness
                .clock
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = value;
        }
        "set_registry" => harness.set_registry(
            record["max_jobs"].as_u64().unwrap_or(0) as usize,
            record["max_active"].as_u64().unwrap_or(0) as usize,
        ),
        "set_block" => harness.gate.reset(record["symbol"].as_str().unwrap_or("")),
        "wait_entered" => harness.gate.wait_entered(),
        "release" => harness.gate.release(),
        "wait_job" => wait_job(
            &harness.jobs,
            record["job_id"].as_str().unwrap_or(""),
            record["status"].as_str().unwrap_or(""),
        ),
        "calls" => {
            let expected: Vec<Call> = record["calls"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|call| {
                    (
                        call[0].as_str().unwrap_or("").to_string(),
                        call[1].as_str().unwrap_or("").to_string(),
                        call[2].as_bool().unwrap_or(false),
                        call[3].as_bool().unwrap_or(false),
                    )
                })
                .collect();
            assert_eq!(
                harness.lookup.calls(),
                expected,
                "{case} {} calls",
                record["case"].as_str().unwrap_or("")
            );
        }
        other => panic!("unknown record kind {other}"),
    }
}

#[test]
fn two_original_runs_are_identical_and_rust_replays_every_record() {
    let first = fixtures("run-a.jsonl");
    let second = fixtures("run-b.jsonl");
    assert_eq!(first, second, "original runs must not contain noise");
    assert_eq!(first.len(), 79);
    let mut harness = Harness::new();
    for (index, record) in first.iter().enumerate() {
        replay(record, &mut harness, index);
    }
    assert_eq!(harness.lookup.calls().len(), 9);
    assert_eq!(
        harness.lookup.calls().last().cloned(),
        Some(("lookup".to_string(), "AAPL".to_string(), false, true))
    );
}
