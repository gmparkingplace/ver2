//! 원본 `scripts/request_scheduler.py`의 관찰 가능한 동시성 동작을 고정하는 테스트.
//!
//! 시간에 기대지 않도록 게이트와 이벤트 로그로 실행 순서를 고정한다.

use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chart_request_scheduler::{job, CollectionDeferred, Job, JobError, Owner, RequestScheduler};
use serde_json::{json, Value};

const TIMEOUT: Duration = Duration::from_secs(5);

#[test]
fn rejected_lanes_and_retry_time_match_original_bytes_even_after_close() {
    let scheduler = RequestScheduler::with_busy_factory(
        15.0,
        0,
        None,
        Arc::new(|reason| {
            let mut busy = chart_request_scheduler::QueueBusy::new(reason);
            busy.retry_at = "2026-12-03T12:00:02.123456+00:00".into();
            busy
        }),
    );
    let mut rows = Vec::new();
    for (execute, lane) in [
        (true, "other:h4"),
        (false, "other"),
        (false, "가"),
        (true, "alpha"),
    ] {
        let work = job(|| panic!("큐 상한이 0이면 실행할 수 없다"));
        let err = if execute {
            scheduler.execute(lane, lane, work).unwrap_err()
        } else {
            scheduler.enqueue(lane, lane, work).unwrap_err()
        };
        let JobError::QueueBusy(busy) = err else {
            panic!("QueueBusy가 아니다")
        };
        rows.push(busy.to_json());
    }
    rows.push(scheduler.snapshot());
    scheduler.close().unwrap();
    rows.push(scheduler.snapshot());
    assert_eq!(
        serde_json::to_string(&rows).unwrap(),
        include_str!("../verification/lane-order.json").trim_end()
    );
}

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
    inner: Arc<(Mutex<Vec<String>>, Condvar)>,
}

impl Log {
    fn new() -> Self {
        Self::default()
    }

    fn push(&self, event: impl Into<String>) {
        let (lock, cv) = &*self.inner;
        lock.lock().unwrap().push(event.into());
        cv.notify_all();
    }

    fn events(&self) -> Vec<String> {
        self.inner.0.lock().unwrap().clone()
    }

    fn wait_for(&self, event: &str) {
        wait_until(|| self.events().iter().any(|item| item == event), event);
    }
}

fn wait_until<F>(mut predicate: F, description: &str)
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + TIMEOUT;
    while !predicate() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn blocking_job(gate: Gate, log: Log, label: &str, value: Value) -> Job {
    let label = label.to_string();
    job(move || {
        log.push(format!("{label}:start"));
        gate.wait();
        log.push(format!("{label}:end"));
        Ok(value.clone())
    })
}

fn instant_job(log: Log, label: &str, value: Value) -> Job {
    let label = label.to_string();
    job(move || {
        log.push(format!("{label}:start"));
        log.push(format!("{label}:end"));
        Ok(value.clone())
    })
}

fn expect_ok(result: Result<Value, JobError>) -> Value {
    match result {
        Ok(value) => value,
        Err(error) => panic!("expected ok, got {error:?}"),
    }
}

fn snapshot_number(scheduler: &RequestScheduler, key: &str) -> u64 {
    scheduler.snapshot()[key]
        .as_u64()
        .unwrap_or_else(|| panic!("missing {key}"))
}

fn wait_for_stat(scheduler: &RequestScheduler, key: &str, expected: u64) {
    wait_until(
        || snapshot_number(scheduler, key) == expected,
        &format!("{key} == {expected}"),
    );
}

#[test]
fn priority_orders_waiting_work_and_lanes_run_independently() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    let warm_gate = Gate::new();
    let log = Log::new();
    assert!(scheduler
        .enqueue(
            "warm",
            "p",
            blocking_job(warm_gate.clone(), log.clone(), "warm", json!("warm"))
        )
        .unwrap());
    log.wait_for("warm:start");

    for (key, priority) in [("high", 5), ("low", 1), ("middle", 2)] {
        assert!(scheduler
            .enqueue_with_priority(
                key,
                "p",
                instant_job(log.clone(), key, json!(key)),
                priority
            )
            .unwrap());
    }
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["pendingCount"], json!(3));
    assert_eq!(snapshot["lanes"]["pending"]["p"], json!(3));
    assert_eq!(snapshot["lanes"]["workers"], json!(1));
    assert!(scheduler.has_waiting("p"));
    assert!(scheduler.has_waiting_below("p", 2));
    assert!(scheduler.in_flight("high"));

    warm_gate.open();
    log.wait_for("high:end");
    assert_eq!(
        log.events(),
        vec![
            "warm:start",
            "warm:end",
            "low:start",
            "low:end",
            "middle:start",
            "middle:end",
            "high:start",
            "high:end",
        ]
    );
    wait_for_stat(&scheduler, "completed", 4);
    assert_eq!(snapshot_number(&scheduler, "submitted"), 4);
    assert!(!scheduler.has_waiting("p"));
    assert_eq!(scheduler.snapshot()["lanes"]["pending"]["p"], json!(0));
    assert_eq!(scheduler.snapshot()["inFlight"], json!(0));
    scheduler.close().unwrap();
}

#[test]
fn merge_promotes_priority_and_replaces_the_owned_callback() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    let blocker_gate = Gate::new();
    let log = Log::new();
    assert!(scheduler
        .enqueue(
            "blocker",
            "p",
            blocking_job(
                blocker_gate.clone(),
                log.clone(),
                "blocker",
                json!("blocker")
            )
        )
        .unwrap());
    log.wait_for("blocker:start");

    let first_owner = Owner::new();
    let second_owner = Owner::new();
    let first = {
        let scheduler = scheduler.clone();
        let log = log.clone();
        let owner = first_owner.clone();
        thread::spawn(move || {
            scheduler.execute_with(
                "shared",
                "p",
                job(move || {
                    log.push("first:run");
                    Ok(json!("first"))
                }),
                5,
                false,
                Some(5.0),
                Some(&owner),
            )
        })
    };
    wait_until(
        || scheduler.snapshot()["pendingCount"] == json!(1),
        "shared queued",
    );

    let second = {
        let scheduler = scheduler.clone();
        let log = log.clone();
        let owner = second_owner.clone();
        thread::spawn(move || {
            scheduler.execute_with(
                "shared",
                "p",
                job(move || {
                    log.push("second:run");
                    Ok(json!("second"))
                }),
                1,
                false,
                Some(5.0),
                Some(&owner),
            )
        })
    };
    wait_for_stat(&scheduler, "merged", 1);
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["pendingCount"], json!(1));
    assert!(scheduler.has_waiting("p"));

    blocker_gate.open();
    assert_eq!(expect_ok(first.join().unwrap()), json!("second"));
    assert_eq!(expect_ok(second.join().unwrap()), json!("second"));
    assert_eq!(
        log.events(),
        vec!["blocker:start", "blocker:end", "second:run"]
    );
    wait_for_stat(&scheduler, "completed", 2);
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["merged"], json!(1));
    assert_eq!(snapshot["submitted"], json!(2));
    assert_eq!(snapshot["inFlight"], json!(0));
    scheduler.close().unwrap();
}

#[test]
fn cross_provider_merge_keeps_the_original_owner_and_callback() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    let gate = Gate::new();
    let log = Log::new();
    scheduler
        .enqueue(
            "blocker",
            "p",
            blocking_job(gate.clone(), log.clone(), "blocker", json!("blocker")),
        )
        .unwrap();
    log.wait_for("blocker:start");

    let first_owner = Owner::new();
    let second_owner = Owner::new();
    let first = {
        let scheduler = scheduler.clone();
        let log = log.clone();
        let owner = first_owner.clone();
        thread::spawn(move || {
            scheduler.execute_with(
                "shared",
                "p",
                job(move || {
                    log.push("first:run");
                    Ok(json!("first"))
                }),
                2,
                false,
                Some(10.0),
                Some(&owner),
            )
        })
    };
    wait_until(
        || scheduler.snapshot()["pendingCount"] == json!(1),
        "shared queued in p",
    );
    let second = {
        let scheduler = scheduler.clone();
        let log = log.clone();
        let owner = second_owner.clone();
        thread::spawn(move || {
            scheduler.execute_with(
                "shared",
                "other",
                job(move || {
                    log.push("second:run");
                    Ok(json!("second"))
                }),
                1,
                false,
                Some(10.0),
                Some(&owner),
            )
        })
    };
    wait_for_stat(&scheduler, "merged", 1);

    // 다른 provider로 병합했으므로 소유자와 콜백을 바꾸지 않는다.
    scheduler.cancel_pending(Some(&second_owner));
    assert_eq!(scheduler.snapshot()["pendingCount"], json!(1));
    assert!(scheduler.in_flight("shared"));
    scheduler.cancel_pending(Some(&first_owner));
    assert_eq!(first.join().unwrap().unwrap_err().reason(), Some("stopped"));
    assert_eq!(
        second.join().unwrap().unwrap_err().reason(),
        Some("stopped")
    );

    gate.open();
    wait_for_stat(&scheduler, "completed", 1);
    assert_eq!(log.events(), vec!["blocker:start", "blocker:end"]);
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["pendingCount"], json!(0));
    assert_eq!(snapshot["inFlight"], json!(0));
    scheduler.close().unwrap();
}

#[test]
fn enqueue_merge_takes_over_an_owned_pending_job() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    let gate = Gate::new();
    let log = Log::new();
    assert!(scheduler
        .enqueue(
            "blocker",
            "p",
            blocking_job(gate.clone(), log.clone(), "blocker", json!("blocker"))
        )
        .unwrap());
    log.wait_for("blocker:start");

    let owner = Owner::new();
    let waiter = {
        let scheduler = scheduler.clone();
        let owner = owner.clone();
        thread::spawn(move || {
            scheduler.execute_with(
                "cache",
                "p",
                job(|| Ok(json!("owned"))),
                5,
                false,
                Some(5.0),
                Some(&owner),
            )
        })
    };
    wait_until(
        || scheduler.snapshot()["pendingCount"] == json!(1),
        "cache queued",
    );

    let added = scheduler
        .enqueue_with_priority("cache", "p", job(|| Ok(json!("cache-fill"))), 2)
        .unwrap();
    assert!(!added);
    assert_eq!(scheduler.snapshot()["merged"], json!(1));
    // 소유가 해제됐으므로 이 취소는 아무것도 취소하지 않는다.
    scheduler.cancel_pending(Some(&owner));
    assert_eq!(scheduler.snapshot()["pendingCount"], json!(1));

    gate.open();
    assert_eq!(expect_ok(waiter.join().unwrap()), json!("cache-fill"));
    wait_for_stat(&scheduler, "completed", 2);
    assert_eq!(scheduler.snapshot()["deferred"], json!(0));
    scheduler.close().unwrap();
}

#[test]
fn wait_timeout_keeps_the_flight_alive() {
    let scheduler = RequestScheduler::new(0.05, 8, Some(60.0));
    let gate = Gate::new();
    let log = Log::new();
    let result = scheduler.execute_with(
        "slow",
        "p",
        blocking_job(gate.clone(), log.clone(), "slow", json!("slow")),
        1,
        false,
        None,
        None,
    );
    assert!(matches!(
        result,
        Err(JobError::QueueBusy(ref busy)) if busy.reason == "wait-timeout"
    ));
    assert_eq!(snapshot_number(&scheduler, "waitTimeout"), 1);
    assert!(scheduler.in_flight("slow"));
    assert_eq!(scheduler.snapshot()["pendingCount"], json!(0));

    gate.open();
    wait_for_stat(&scheduler, "completed", 1);
    wait_until(
        || !scheduler.in_flight("slow"),
        "slow flight removed after completion",
    );
    assert_eq!(scheduler.snapshot()["waitTimeout"], json!(1));
    scheduler.close().unwrap();
}

#[test]
fn independent_lanes_use_independent_workers() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    let gate_one = Gate::new();
    let gate_two = Gate::new();
    let log = Log::new();
    scheduler
        .enqueue(
            "one",
            "lane-a",
            blocking_job(gate_one.clone(), log.clone(), "one", json!(1)),
        )
        .unwrap();
    scheduler
        .enqueue(
            "two",
            "lane-b",
            blocking_job(gate_two.clone(), log.clone(), "two", json!(2)),
        )
        .unwrap();
    log.wait_for("one:start");
    log.wait_for("two:start");
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["inFlight"], json!(2));
    assert_eq!(snapshot["pendingCount"], json!(0));
    assert_eq!(snapshot["lanes"]["workers"], json!(2));
    assert_eq!(snapshot["lanes"]["pending"]["lane-a"], json!(0));
    assert_eq!(snapshot["lanes"]["pending"]["lane-b"], json!(0));

    gate_two.open();
    log.wait_for("two:end");
    gate_one.open();
    log.wait_for("one:end");
    wait_for_stat(&scheduler, "completed", 2);
    assert_eq!(scheduler.snapshot()["lanes"]["workers"], json!(2));
    scheduler.close().unwrap();
}

#[test]
fn expired_waiting_job_counts_as_expired_and_failed() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(0.05));
    let log = Log::new();
    scheduler
        .enqueue(
            "blocker",
            "p",
            job({
                let log = log.clone();
                move || {
                    log.push("blocker:start");
                    thread::sleep(Duration::from_millis(250));
                    log.push("blocker:end");
                    Ok(json!("blocker"))
                }
            }),
        )
        .unwrap();
    log.wait_for("blocker:start");

    let late = {
        let scheduler = scheduler.clone();
        thread::spawn(move || {
            scheduler.execute_with(
                "late",
                "p",
                job(|| Ok(json!("late"))),
                1,
                false,
                Some(5.0),
                None,
            )
        })
    };
    wait_until(
        || scheduler.snapshot()["pendingCount"] == json!(1),
        "late queued behind blocker",
    );
    let error = late.join().unwrap().unwrap_err();
    assert!(matches!(
        error,
        JobError::QueueBusy(ref busy) if busy.reason == "expired"
    ));
    wait_for_stat(&scheduler, "failed", 1);
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["expired"], json!(1));
    assert_eq!(snapshot["completed"], json!(1));
    assert_eq!(snapshot["inFlight"], json!(0));
    scheduler.close().unwrap();
}

#[test]
fn queue_full_is_a_local_rejection_and_keeps_the_lane() {
    let scheduler = RequestScheduler::new(5.0, 1, Some(60.0));
    let gate = Gate::new();
    let log = Log::new();
    scheduler
        .enqueue(
            "blocker",
            "p",
            blocking_job(gate.clone(), log.clone(), "blocker", json!("blocker")),
        )
        .unwrap();
    log.wait_for("blocker:start");

    assert!(scheduler
        .enqueue("queued", "p", job(|| Ok(json!("queued"))))
        .unwrap());
    let enqueue_error = scheduler
        .enqueue("overflow", "p", job(|| Ok(json!(1))))
        .unwrap_err();
    assert!(matches!(
        enqueue_error,
        JobError::QueueBusy(ref busy) if busy.reason == "queue-full"
    ));
    let execute_error = scheduler
        .execute_with(
            "overflow-execute",
            "p",
            job(|| Ok(json!(1))),
            1,
            false,
            None,
            None,
        )
        .unwrap_err();
    assert!(matches!(
        execute_error,
        JobError::QueueBusy(ref busy) if busy.reason == "queue-full"
    ));
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["queueFull"], json!(2));
    assert_eq!(snapshot["pendingCount"], json!(1));
    assert_eq!(snapshot["lanes"]["pending"]["p"], json!(1));

    gate.open();
    wait_for_stat(&scheduler, "completed", 2);
    scheduler.close().unwrap();

    let empty = RequestScheduler::new(5.0, 0, Some(60.0));
    let error = empty
        .enqueue("nothing", "q", job(|| Ok(json!(0))))
        .unwrap_err();
    assert!(matches!(
        error,
        JobError::QueueBusy(ref busy) if busy.reason == "queue-full"
    ));
    let snapshot = empty.snapshot();
    assert_eq!(snapshot["queueFull"], json!(1));
    assert_eq!(snapshot["lanes"]["pending"]["q"], json!(0));
    assert_eq!(snapshot["lanes"]["workers"], json!(0));
    empty.close().unwrap();
}

#[test]
fn cancel_pending_uses_owner_identity_and_leaves_others_alone() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    let gate = Gate::new();
    let log = Log::new();
    scheduler
        .enqueue(
            "blocker",
            "p",
            blocking_job(gate.clone(), log.clone(), "blocker", json!("blocker")),
        )
        .unwrap();
    log.wait_for("blocker:start");

    let owner_one = Owner::new();
    let owner_two = Owner::new();
    let spawn_waiter = |key: &'static str, owner: Option<Owner>| {
        let scheduler = scheduler.clone();
        thread::spawn(move || {
            scheduler.execute_with(
                key,
                "p",
                job(move || Ok(json!(key))),
                2,
                false,
                Some(10.0),
                owner.as_ref(),
            )
        })
    };
    let first = spawn_waiter("first", Some(owner_one.clone()));
    let second = spawn_waiter("second", Some(owner_two.clone()));
    let third = spawn_waiter("third", None);
    wait_until(
        || scheduler.snapshot()["pendingCount"] == json!(3),
        "three queued waiters",
    );

    scheduler.cancel_pending(Some(&owner_two));
    let stopped = second.join().unwrap().unwrap_err();
    assert!(matches!(
        stopped,
        JobError::QueueBusy(ref busy) if busy.reason == "stopped"
    ));
    assert_eq!(scheduler.snapshot()["pendingCount"], json!(2));

    // 복제 토큰은 같은 소유자다. 새로 만든 토큰은 다르다.
    let unrelated = Owner::new();
    scheduler.cancel_pending(Some(&unrelated));
    assert_eq!(scheduler.snapshot()["pendingCount"], json!(2));
    scheduler.cancel_pending(Some(&owner_one.clone()));
    assert!(matches!(
        first.join().unwrap().unwrap_err(),
        JobError::QueueBusy(ref busy) if busy.reason == "stopped"
    ));
    assert_eq!(scheduler.snapshot()["pendingCount"], json!(1));
    scheduler.cancel_pending(None);
    assert_eq!(scheduler.snapshot()["pendingCount"], json!(1));

    assert!(!scheduler.in_flight("first"));
    assert!(!scheduler.in_flight("second"));
    assert!(scheduler.in_flight("third"));
    gate.open();
    assert_eq!(expect_ok(third.join().unwrap()), json!("third"));
    wait_for_stat(&scheduler, "completed", 2);
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["failed"], json!(0));
    assert_eq!(snapshot["merged"], json!(0));
    assert_eq!(snapshot["pendingCount"], json!(0));
    scheduler.close().unwrap();
}

#[test]
fn close_cancels_waiting_work_and_rejects_new_work() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    let gate = Gate::new();
    let log = Log::new();
    scheduler
        .enqueue(
            "blocker",
            "p",
            blocking_job(gate.clone(), log.clone(), "blocker", json!("blocker")),
        )
        .unwrap();
    log.wait_for("blocker:start");
    let waiting = {
        let scheduler = scheduler.clone();
        thread::spawn(move || {
            scheduler.execute_with(
                "waiting",
                "p",
                job(|| Ok(json!("waiting"))),
                1,
                false,
                Some(10.0),
                None,
            )
        })
    };
    wait_until(
        || scheduler.snapshot()["pendingCount"] == json!(1),
        "waiting queued",
    );

    let opener = {
        let gate = gate.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            gate.open();
        })
    };
    scheduler.close().unwrap();
    opener.join().unwrap();

    assert_eq!(
        waiting.join().unwrap().unwrap_err().reason(),
        Some("stopped")
    );
    assert!(matches!(
        scheduler.execute_with(
            "after",
            "p",
            job(|| Ok(json!(1))),
            1,
            false,
            None,
            None,
        ),
        Err(JobError::QueueBusy(ref busy)) if busy.reason == "stopped"
    ));
    assert!(matches!(
        scheduler.enqueue("after", "p", job(|| Ok(json!(1)))),
        Err(JobError::QueueBusy(ref busy)) if busy.reason == "stopped"
    ));
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["pendingCount"], json!(0));
    assert_eq!(snapshot["inFlight"], json!(0));
    assert_eq!(snapshot["lanes"]["pending"]["p"], json!(0));
    assert_eq!(snapshot["lanes"]["workers"], json!(1));
    assert_eq!(snapshot["completed"], json!(1));
    assert_eq!(snapshot["submitted"], json!(2));
    assert_eq!(snapshot["failed"], json!(0));
}

#[test]
fn deferred_job_requeues_behind_interactive_work() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    let gate = Gate::new();
    let log = Log::new();
    let calls = Arc::new(Mutex::new(0usize));
    let deferred = {
        let scheduler = scheduler.clone();
        let gate = gate.clone();
        let log = log.clone();
        let calls = Arc::clone(&calls);
        thread::spawn(move || {
            scheduler.execute_with(
                "deferred",
                "p",
                job(move || {
                    let mut count = calls.lock().unwrap();
                    *count += 1;
                    if *count == 1 {
                        log.push("deferred:start");
                        gate.wait();
                        log.push("deferred:defer");
                        Err(JobError::deferred())
                    } else {
                        log.push("deferred:run");
                        Ok(json!("done"))
                    }
                }),
                0,
                false,
                Some(5.0),
                None,
            )
        })
    };
    log.wait_for("deferred:start");
    assert!(scheduler
        .enqueue_with_priority(
            "interactive",
            "p",
            job({
                let log = log.clone();
                move || {
                    log.push("interactive:run");
                    Ok(json!("interactive"))
                }
            }),
            1,
        )
        .unwrap());
    wait_until(
        || scheduler.snapshot()["pendingCount"] == json!(1),
        "interactive queued",
    );
    gate.open();
    assert_eq!(expect_ok(deferred.join().unwrap()), json!("done"));
    assert_eq!(
        log.events(),
        vec![
            "deferred:start",
            "deferred:defer",
            "interactive:run",
            "deferred:run",
        ]
    );
    wait_for_stat(&scheduler, "deferred", 1);
    wait_for_stat(&scheduler, "completed", 2);
    assert_eq!(*calls.lock().unwrap(), 2);
    scheduler.close().unwrap();
}

#[test]
fn collection_deferred_requeues_the_same_flight() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    let calls = Arc::new(Mutex::new(0usize));
    let calls_job = Arc::clone(&calls);
    let result = scheduler.execute_with(
        "deferred",
        "p",
        job(move || {
            let mut count = calls_job.lock().unwrap();
            *count += 1;
            if *count == 1 {
                Err(JobError::Deferred(CollectionDeferred::new()))
            } else {
                Ok(json!({"attempt": *count}))
            }
        }),
        1,
        false,
        Some(5.0),
        None,
    );
    assert_eq!(expect_ok(result), json!({"attempt": 2}));
    assert_eq!(*calls.lock().unwrap(), 2);
    wait_for_stat(&scheduler, "completed", 1);
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["deferred"], json!(1));
    assert_eq!(snapshot["submitted"], json!(1));
    assert_eq!(snapshot["inFlight"], json!(0));
    assert_eq!(snapshot["pendingCount"], json!(0));
    scheduler.close().unwrap();
}

#[test]
fn any_worker_alive_survives_close_and_detects_the_still_running_callback() {
    let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
    assert!(!scheduler.any_worker_alive());

    let gate = Gate::new();
    let log = Log::new();
    scheduler
        .enqueue(
            "slow",
            "p",
            blocking_job(gate.clone(), log.clone(), "slow", json!("slow")),
        )
        .unwrap();
    log.wait_for("slow:start");
    assert!(scheduler.any_worker_alive());

    scheduler.close().unwrap();
    // close는 워커마다 2초만 기다린다. 콜백은 아직 gate에서 실행 중이다.
    assert!(scheduler.any_worker_alive());
    assert_eq!(log.events(), vec!["slow:start"]);
    assert_eq!(scheduler.snapshot()["lanes"]["workers"], json!(1));

    // 워커가 계속 막혀 있으면 두 번째 호출도 2초를 기다린다.
    let started = Instant::now();
    scheduler.close().unwrap();
    assert!(started.elapsed() >= Duration::from_millis(1950));
    assert!(scheduler.any_worker_alive());

    // 이번에는 재종료 도중 콜백을 해제한다. 닫기가 먼저 끝나서는 안 된다.
    let (ready, entered) = std::sync::mpsc::sync_channel(0);
    let (closed, result) = std::sync::mpsc::channel();
    let closer = scheduler.clone();
    let t = thread::spawn(move || {
        ready.send(()).unwrap();
        closed.send(closer.close()).unwrap();
    });
    entered.recv_timeout(TIMEOUT).unwrap();
    let early = result.recv_timeout(Duration::from_millis(100));
    gate.open();
    assert!(matches!(
        early,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    result.recv_timeout(TIMEOUT).unwrap().unwrap();
    t.join().unwrap();
    assert!(!scheduler.any_worker_alive());
    log.wait_for("slow:end");
    wait_until(
        || !scheduler.any_worker_alive(),
        "worker liveness cleared after the callback returns",
    );
    wait_for_stat(&scheduler, "completed", 1);
    let snapshot = scheduler.snapshot();
    assert_eq!(snapshot["failed"], json!(0));
    assert_eq!(snapshot["pendingCount"], json!(0));
    assert_eq!(snapshot["inFlight"], json!(0));

    scheduler.close().unwrap();
    assert!(!scheduler.any_worker_alive());
}

#[test]
fn self_close_rejects_without_waiting_and_only_uncaught_error_fails_the_job() {
    for caught in [true, false] {
        let scheduler = RequestScheduler::new(5.0, 8, Some(60.0));
        let closer = scheduler.clone();
        let result = scheduler.execute("self", "p", job(move || {
            let started = Instant::now();
            let error = closer.close().unwrap_err();
            assert!(started.elapsed() < Duration::from_secs(1));
            assert_eq!(error.message(), "cannot join current thread");
            assert!(matches!(&error, JobError::Failed(e) if e.is::<chart_request_scheduler::SelfJoin>()));
            if caught { Ok(json!("caught")) } else { Err(error) }
        }));
        if caught {
            assert_eq!(result.unwrap(), json!("caught"));
        } else {
            assert_eq!(result.unwrap_err().message(), "cannot join current thread");
        }
        scheduler.close().unwrap();
        assert!(!scheduler.any_worker_alive());
        let snapshot = scheduler.snapshot();
        assert_eq!(snapshot["completed"], json!(u8::from(caught)));
        assert_eq!(snapshot["failed"], json!(u8::from(!caught)));
        assert_eq!(snapshot["inFlight"], json!(0));
        assert_eq!(snapshot["lanes"]["workers"], json!(1));
    }
}
