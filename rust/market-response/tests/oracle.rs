//! 동결된 원본 기록(`oracle/expected.jsonl`)과의 값·순서·바이트·오류 대조.
//!
//! 기록은 `oracle/record.py`가 고정 시계·빈 합성 홈에서 두 번 실행되어 같은
//! SHA-256을 낸 파일이다. 이 시험은 Python을 실행하지 않는다.
//!
//! 두 방향을 따로 검사한다.
//!
//! 1. `recorded_composition_matches_*`: 원본이 실제로 낸 단위 결과를 재생해
//!    **조립**만 비교한다. 호출 순서·인자·병합 키 순서까지 본다.
//! 2. `live_*`: `chart-market-calendar`·`chart-frame-meta`를 실제로 호출한
//!    제품 경로를 같은 기록과 비교한다. 가짜 기준값을 쓰지 않는다.

use std::cell::RefCell;

use chart_json_compat::{dumps, Layout};
use chart_market_response::{with_meta, with_meta_with, Deps};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

const EXPECTED: &str = include_str!("../oracle/expected.jsonl");

fn records() -> Vec<Value> {
    EXPECTED
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("valid oracle record"))
        .collect()
}

fn body(value: &Value) -> String {
    dumps(value, Layout::Body).expect("finite body")
}

fn now_of(record: &Value) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(record["input"]["now"].as_str().expect("now"))
        .expect("rfc3339")
        .with_timezone(&Utc)
}

fn payload(record: &Value) -> &Value {
    &record["input"]["payload"]
}

fn cache(record: &Value) -> &Value {
    &record["input"]["cache"]
}

/// 기록된 단위 결과를 호출 순서대로 돌려주고, 조립이 넘긴 인자를 기록한다.
struct Recorded {
    calls: Vec<Value>,
    cursor: RefCell<usize>,
    log: RefCell<Vec<Value>>,
}

impl Recorded {
    fn new(calls: Vec<Value>) -> Self {
        Self {
            calls,
            cursor: RefCell::new(0),
            log: RefCell::new(Vec::new()),
        }
    }

    fn take(&self, function: &str) -> Value {
        let mut cursor = self.cursor.borrow_mut();
        let call = self
            .calls
            .get(*cursor)
            .unwrap_or_else(|| panic!("{function}: 조립이 기록보다 많이 호출했다"));
        assert_eq!(call["fn"], function, "호출 순서가 기록과 다르다");
        *cursor += 1;
        call.clone()
    }

    fn push(&self, entry: Value) {
        self.log.borrow_mut().push(entry);
    }

    fn log(&self) -> Vec<Value> {
        self.log.borrow().clone()
    }

    fn used(&self) -> usize {
        *self.cursor.borrow()
    }
}

impl Deps for Recorded {
    fn market_of(&self, code: &str) -> String {
        let call = self.take("market_of");
        self.push(json!({"fn": "market_of", "args": {"code": code}}));
        call["result"].as_str().expect("tz string").to_owned()
    }

    fn market_session(&self, code: &str, source: Option<&Value>) -> Value {
        let call = self.take("market_session");
        self.push(json!({
            "fn": "market_session",
            "args": {"code": code, "source": source},
        }));
        call["result"].clone()
    }

    fn judgment_metadata(
        &self,
        out: &Value,
        code: &str,
        tz: &str,
        tf: &Value,
        session: Option<&Value>,
    ) -> serde_json::Map<String, Value> {
        let call = self.take("judgment_metadata");
        self.push(json!({
            "fn": "judgment_metadata",
            "args": {"out": out, "code": code, "tz": tz, "tf": tf, "session": session},
        }));
        call["result"].as_object().expect("object result").clone()
    }

    fn daily_basis_meta(
        &self,
        code: &str,
        tz: &str,
        candles: &Value,
        factors: Option<&Value>,
        actions: Option<&Value>,
        session: Option<&Value>,
        source: &str,
    ) -> Value {
        let call = self.take("daily_basis_meta");
        self.push(json!({
            "fn": "daily_basis_meta",
            "args": {"code": code, "tz": tz, "candles": candles,
                     "factors": factors, "actions": actions,
                     "session": session, "source": source},
        }));
        call["result"].clone()
    }
}

fn expected_log(record: &Value) -> Value {
    Value::Array(
        record["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .map(|call| json!({"fn": call["fn"].clone(), "args": call["args"].clone()}))
            .collect(),
    )
}

#[test]
fn recorded_composition_matches_objects_bytes_and_call_arguments() {
    let records = records();
    assert!(!records.is_empty(), "기록이 비어 있다");
    let mut success = 0;
    let mut failures = 0;
    for record in &records {
        let id = record["id"].as_str().expect("id");
        let deps = Recorded::new(record["calls"].as_array().expect("calls").clone());
        let actual = with_meta_with(&deps, payload(record), cache(record));

        match record["error"].as_str() {
            Some(expected_error) => {
                failures += 1;
                let error = actual.expect_err("원본이 실패한 입력은 실패해야 한다");
                assert_eq!(error.to_string(), expected_error, "{id}: 예외 문구");
            }
            None => {
                success += 1;
                let actual = actual.expect("원본이 성공한 입력은 성공해야 한다");
                assert_eq!(&actual, &record["result"], "{id}: 값");
                assert_eq!(
                    body(&actual),
                    record["wire"].as_str().expect("wire"),
                    "{id}: 바이트"
                );
            }
        }
        assert_eq!(
            deps.used(),
            record["calls"].as_array().expect("calls").len(),
            "{id}: 기록된 호출을 모두 소비하지 않았다"
        );
        assert_eq!(
            body(&Value::Array(deps.log())),
            body(&expected_log(record)),
            "{id}: 호출 인자(키 순서 포함)"
        );
    }
    assert_eq!((success, failures), (24, 11), "기록된 성공·실패 수");
}

#[test]
fn each_case_selects_the_session_once_from_payload_source() {
    for record in records() {
        let id = record["id"].as_str().expect("id");
        let calls = record["calls"].as_array().expect("calls");
        let sessions: Vec<&Value> = calls
            .iter()
            .filter(|call| call["fn"] == "market_session")
            .collect();
        let expected = match record["id"].as_str().expect("id") {
            // payload·symbol 오류는 세션 선택 전에 끝난다.
            id if id.starts_with("error-payload-") || id.starts_with("error-symbol-") => 0,
            _ => 1,
        };
        assert_eq!(sessions.len(), expected, "{id}: 세션 선택 횟수");
        if expected == 1 {
            let expected_source = payload(&record)
                .get("source")
                .cloned()
                .unwrap_or(Value::Null);
            assert_eq!(
                sessions[0]["args"]["source"], expected_source,
                "{id}: 세션은 payload.source로 고른다"
            );
            let session = &sessions[0]["result"];
            for call in calls {
                if call["fn"] == "judgment_metadata" {
                    assert_eq!(&call["args"]["session"], session, "{id}: 루트 세션 재사용");
                }
            }
        }
    }
}

#[test]
fn live_dependencies_reproduce_the_recorded_original() {
    let records = records();
    let mut success = 0;
    let mut failures = 0;
    for record in &records {
        let id = record["id"].as_str().expect("id");
        let actual = with_meta(payload(record), cache(record), now_of(record));
        match record["error"].as_str() {
            Some(expected_error) => {
                failures += 1;
                let error = actual.expect_err("원본이 실패한 입력은 실패해야 한다");
                assert_eq!(error.to_string(), expected_error, "{id}: 예외 문구");
            }
            None => {
                success += 1;
                let actual = actual.expect("원본이 성공한 입력은 성공해야 한다");
                assert_eq!(
                    body(&actual),
                    record["wire"].as_str().expect("wire"),
                    "{id}: 실제 달력·판정·기준 결과"
                );
            }
        }
    }
    assert_eq!((success, failures), (24, 11), "실제 의존성 대조 수");
}

#[test]
fn toss_without_credentials_is_unconfigured_and_never_verified() {
    let records = records();
    let daily = records
        .iter()
        .find(|record| record["id"] == "toss-daily")
        .expect("toss-daily 기록");
    let result = with_meta(payload(daily), cache(daily), now_of(daily)).expect("성공");
    let session = &result["marketSession"];
    assert_eq!(
        session["state"], "unknown",
        "Toss 세션은 인증 없이 unknown이다"
    );
    assert_eq!(session["source"], "toss");
    assert_eq!(session["scope"], "integrated");
    let basis = &result["dailyBasisMeta"];
    assert_eq!(basis["reason"], "toss-basis-not-supported");
    assert_eq!(basis["priceScaleVerified"], false);
    assert_eq!(basis["adjustment"]["method"], "unknown");
}

#[test]
fn live_daily_basis_is_the_frame_meta_function_output() {
    // 실제 연결 확인: 기준 계산은 chart-frame-meta의 공개 함수 결과와 같아야 한다.
    let records = records();
    let record = records
        .iter()
        .find(|record| record["id"] == "toss-daily")
        .expect("toss-daily 기록");
    let payload = payload(record);
    let result = with_meta(payload, cache(record), now_of(record)).expect("성공");
    let candles = &payload["candles"];
    let session = &result["marketSession"];
    let direct = chart_frame_meta::daily_basis_meta(
        "AAPL",
        "America/New_York",
        Some(candles),
        None,
        None,
        Some(session),
        Some("toss"),
    );
    assert_eq!(
        result["dailyBasisMeta"], direct,
        "실제 함수 직접 호출과 다르다"
    );
}

#[test]
fn ids_are_unique() {
    let records = records();
    let mut ids: Vec<&str> = records
        .iter()
        .map(|record| record["id"].as_str().expect("id"))
        .collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count, "중복된 기록 id");
}
