//! 원본 오라클과 같은 합성 시나리오 명세를 실행해 JSON 추적을 내는 차분 대조 실행기.
//!
//! 사용법: `cargo run --offline --example differential -- <spec.json> <output.json>`

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chart_request_scheduler::{job, Job, JobError, Owner, RequestScheduler};
use serde_json::{json, Map, Value};

#[derive(Clone)]
struct Gate {
    inner: Arc<(Mutex<bool>, Condvar)>,
}

impl Gate {
    fn new() -> Self {
        Self {
            inner: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    fn wait(&self) {
        let (lock, cv) = &*self.inner;
        let mut open = lock.lock().unwrap();
        while !*open {
            open = cv.wait(open).unwrap();
        }
    }

    fn open(&self) {
        let (lock, cv) = &*self.inner;
        let mut open = lock.lock().unwrap();
        *open = true;
        cv.notify_all();
    }
}

#[derive(Clone, Default)]
struct Log {
    inner: Arc<Mutex<Vec<String>>>,
}

impl Log {
    fn push(&self, event: impl Into<String>) {
        self.inner.lock().unwrap().push(event.into());
    }

    fn events(&self) -> Vec<String> {
        self.inner.lock().unwrap().clone()
    }

    fn wait_for(&self, event: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if self.events().iter().any(|item| item == event) {
                return;
            }
            if Instant::now() > deadline {
                panic!("timed out waiting for {event}: {:?}", self.events());
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
}

struct Runner {
    scheduler: RequestScheduler,
    probe_providers: Vec<String>,
    probe_keys: Vec<String>,
    gates: HashMap<String, Arc<Gate>>,
    events: Arc<Log>,
    owners: HashMap<String, Owner>,
    results: Arc<Mutex<BTreeMap<String, Value>>>,
    counters: Arc<Mutex<BTreeMap<String, usize>>>,
    snapshots: BTreeMap<String, Value>,
    threads: Vec<(String, JoinHandle<()>)>,
    closed: bool,
}

impl Runner {
    fn new(scenario: &Value) -> Self {
        let config = &scenario["scheduler"];
        let scheduler = RequestScheduler::new(
            config["wait_seconds"].as_f64().unwrap_or(15.0),
            config["max_pending"].as_u64().unwrap_or(32) as usize,
            config.get("expire_seconds").and_then(Value::as_f64),
        );
        Self {
            scheduler,
            probe_providers: scenario
                .get("probe_providers")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            probe_keys: scenario
                .get("probe_keys")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            gates: HashMap::new(),
            events: Arc::new(Log::default()),
            owners: HashMap::new(),
            results: Arc::new(Mutex::new(BTreeMap::new())),
            counters: Arc::new(Mutex::new(BTreeMap::new())),
            snapshots: BTreeMap::new(),
            threads: Vec::new(),
            closed: false,
        }
    }

    fn gate(&mut self, name: &str) -> Arc<Gate> {
        self.gates
            .entry(name.to_string())
            .or_insert_with(|| Arc::new(Gate::new()))
            .clone()
    }

    fn owner_for(&mut self, step: &Value) -> Option<Owner> {
        let name = step.get("owner").and_then(Value::as_str)?;
        if !self.owners.contains_key(name) {
            self.owners.insert(name.to_string(), Owner::new());
        }
        self.owners.get(name).cloned()
    }

    fn record(&self, name: &str, value: Value) {
        self.results.lock().unwrap().insert(name.to_string(), value);
    }

    fn make_job(&mut self, spec: &Value) -> Job {
        let kind = spec["kind"].as_str().expect("job kind");
        let label = spec
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or(kind)
            .to_string();
        let value = spec.get("value").cloned().unwrap_or(Value::Null);
        let events = Arc::clone(&self.events);
        match kind {
            "instant" => job(move || {
                events.push(format!("{label}:start"));
                events.push(format!("{label}:end"));
                Ok(value.clone())
            }),
            "block" => {
                let gate = self.gate(spec["gate"].as_str().expect("gate name"));
                job(move || {
                    events.push(format!("{label}:start"));
                    gate.wait();
                    events.push(format!("{label}:end"));
                    Ok(value.clone())
                })
            }
            "sleep" => {
                let milliseconds = spec["ms"].as_f64().unwrap_or(0.0).max(0.0);
                job(move || {
                    events.push(format!("{label}:start"));
                    thread::sleep(Duration::from_secs_f64(milliseconds / 1000.0));
                    events.push(format!("{label}:end"));
                    Ok(value.clone())
                })
            }
            "defer_once" => {
                let counters = Arc::clone(&self.counters);
                let counter_key = label.clone();
                job(move || {
                    let attempt = {
                        let mut counters = counters.lock().unwrap();
                        let count = counters.entry(counter_key.clone()).or_insert(0);
                        *count += 1;
                        *count
                    };
                    if attempt == 1 {
                        events.push(format!("{label}:defer"));
                        Err(JobError::deferred())
                    } else {
                        events.push(format!("{label}:run"));
                        Ok(value.clone())
                    }
                })
            }
            "fail" => {
                let message = spec["message"]
                    .as_str()
                    .unwrap_or("provider failure")
                    .to_string();
                job(move || {
                    events.push(format!("{label}:fail"));
                    Err(JobError::failed(message.clone()))
                })
            }
            other => panic!("unknown job kind {other}"),
        }
    }

    fn execute(&mut self, step: &Value) {
        let name = step["name"].as_str().expect("execute name").to_string();
        let key = step["key"].as_str().expect("execute key").to_string();
        let provider = step["provider"]
            .as_str()
            .expect("execute provider")
            .to_string();
        let priority = step.get("priority").and_then(Value::as_i64).unwrap_or(1);
        let background = step
            .get("background")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let wait_seconds = step.get("wait_seconds").and_then(Value::as_f64);
        let job = self.make_job(&step["job"]);
        let owner = self.owner_for(step);
        let scheduler = self.scheduler.clone();
        let results = Arc::clone(&self.results);
        let record_name = name.clone();
        let work = move || {
            let result = scheduler.execute_with(
                &key,
                &provider,
                job,
                priority,
                background,
                wait_seconds,
                owner.as_ref(),
            );
            let record = match result {
                Ok(value) => json!({"ok": value}),
                Err(error) => json!({"error": error.to_json()}),
            };
            results.lock().unwrap().insert(record_name.clone(), record);
        };
        if step.get("mode").and_then(Value::as_str).unwrap_or("sync") == "async" {
            let handle = thread::spawn(work);
            self.threads.push((name, handle));
        } else {
            work();
        }
    }

    fn enqueue(&mut self, step: &Value) {
        let key = step["key"].as_str().expect("enqueue key");
        let provider = step["provider"].as_str().expect("enqueue provider");
        let priority = step.get("priority").and_then(Value::as_i64).unwrap_or(2);
        let job = self.make_job(&step["job"]);
        let record = match self
            .scheduler
            .enqueue_with_priority(key, provider, job, priority)
        {
            Ok(added) => json!({"ok": added}),
            Err(error) => json!({"error": error.to_json()}),
        };
        if let Some(name) = step.get("name").and_then(Value::as_str) {
            self.record(name, record);
        }
    }

    fn snapshot(&mut self, name: &str) {
        let mut has_waiting = Map::new();
        for provider in &self.probe_providers {
            has_waiting.insert(
                provider.clone(),
                json!(self.scheduler.has_waiting(provider)),
            );
        }
        let mut in_flight = Map::new();
        for key in &self.probe_keys {
            in_flight.insert(key.clone(), json!(self.scheduler.in_flight(key)));
        }
        let record = json!({
            "snapshot": self.scheduler.snapshot(),
            "has_waiting": Value::Object(has_waiting),
            "in_flight": Value::Object(in_flight),
        });
        self.snapshots.insert(name.to_string(), record);
    }

    fn wait_stat(&self, key: &str, expected: u64) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let actual = self.scheduler.snapshot().get(key).and_then(Value::as_u64);
            if actual == Some(expected) {
                return;
            }
            if Instant::now() > deadline {
                panic!("timed out waiting for {key}={expected}, got {actual:?}");
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn release_after(&mut self, gate_name: &str, milliseconds: f64) {
        let gate = self.gate(gate_name);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs_f64(milliseconds.max(0.0) / 1000.0));
            gate.open();
        });
    }

    fn wait_jobs(&mut self) {
        for (name, handle) in self.threads.drain(..) {
            if handle.join().is_err() {
                panic!("job {name} panicked");
            }
        }
    }

    fn run(mut self, steps: &[Value]) -> Value {
        for step in steps {
            let op = step["op"].as_str().expect("op name");
            match op {
                "enqueue" => self.enqueue(step),
                "execute" => self.execute(step),
                "cancel" => {
                    let owner = self.owner_for(step);
                    self.scheduler.cancel_pending(owner.as_ref());
                }
                "release" => {
                    let gate = self.gate(step["gate"].as_str().expect("gate"));
                    gate.open();
                }
                "release_after" => {
                    let gate = step["gate"].as_str().expect("gate").to_string();
                    let milliseconds = step["ms"].as_f64().unwrap_or(0.0);
                    self.release_after(&gate, milliseconds);
                }
                "wait_event" => {
                    let event = step["event"].as_str().expect("event");
                    self.events.wait_for(event);
                }
                "wait_stat" => {
                    let key = step["key"].as_str().expect("stat key");
                    let expected = step["value"].as_u64().expect("stat value");
                    self.wait_stat(key, expected);
                }
                "wait_jobs" => self.wait_jobs(),
                "sleep" => {
                    let milliseconds = step["ms"].as_f64().unwrap_or(0.0).max(0.0);
                    thread::sleep(Duration::from_secs_f64(milliseconds / 1000.0));
                }
                "snapshot" => {
                    let name = step["name"].as_str().expect("snapshot name");
                    self.snapshot(name);
                }
                "close" => {
                    self.scheduler.close().unwrap();
                    self.closed = true;
                }
                "clone_owner" => {
                    let from = step["from"].as_str().expect("clone from");
                    let to = step["to"].as_str().expect("clone to").to_string();
                    let owner = self.owners.get(from).cloned().expect("source owner");
                    self.owners.insert(to, owner);
                }
                "new_owner" => {
                    let name = step["name"].as_str().expect("owner name").to_string();
                    self.owners.insert(name, Owner::new());
                }
                other => panic!("unknown op {other}"),
            }
        }
        self.wait_jobs();
        if !self.closed {
            self.scheduler.close().unwrap();
        }
        json!({
            "events": self.events.events(),
            "results": Value::Object(
                self.results
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
            "snapshots": Value::Object(
                self.snapshots
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
        })
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let spec_path = args
        .get(1)
        .expect("usage: differential <spec.json> <out.json>");
    let output_path = args
        .get(2)
        .expect("usage: differential <spec.json> <out.json>");
    let spec: Value = serde_json::from_str(&fs::read_to_string(spec_path).expect("read spec"))
        .expect("parse spec");
    let mut output = Map::new();
    for scenario in spec["scenarios"].as_array().expect("scenarios") {
        let name = scenario["name"]
            .as_str()
            .expect("scenario name")
            .to_string();
        let runner = Runner::new(scenario);
        let result = runner.run(scenario["steps"].as_array().expect("steps"));
        output.insert(name, result);
    }
    let text = serde_json::to_string_pretty(&Value::Object(output)).expect("serialize");
    fs::write(output_path, text).expect("write output");
    println!("wrote {output_path}");
}
