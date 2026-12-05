//! `run` 입구에서 판단 필드와 검색 당시 메타데이터가 요청별로만 쓰이는지 검사한다.
use chart_entry_core::run;
use serde_json::{json, Value};

fn bars() -> Value {
    json!([
        {"timestamp":"2024-07-01","openPrice":100,"highPrice":101,"lowPrice":99,"closePrice":100,"volume":10},
        {"timestamp":"2024-07-02","openPrice":100,"highPrice":102,"lowPrice":100,"closePrice":101,"volume":12}
    ])
}

fn identity() -> Value {
    json!({
        "symbol":"AAPL","tf":"D","source":"toss","basis":"2024-07-02",
        "dataRevision":"rev-1","settingsId":r#"["legacy",["F"],"all",0.5]"#
    })
}

fn meta(revision: &str, with_identity: bool) -> Value {
    let mut m = json!({
        "symbol":"AAPL","tf":"D","source":"toss","lastConfirmedTime":"2024-07-02",
        "dataRevision":revision
    });
    if with_identity {
        m["decisionIdentity"] = identity();
        m["dataRevision"] = json!("rev-1");
    }
    m
}

fn context() -> Value {
    json!({"symbol":"AAPL","tf":"D","historical":true})
}

#[test]
fn evaluate_accepts_search_metadata_without_inventing_it() {
    let req = json!({
        "op":"evaluate","bars":bars(),"meta":meta("rev-1", true),"context":context()
    });
    let out = run(&req).unwrap();
    assert_eq!(out["decisionIdentity"], identity());
    assert_eq!(out["dataRevision"], "rev-1");
    assert_eq!(out["timingReason"], "historical");

    // 메타가 없는 판단도 dataRevision null과 timingReason을 항상 가진다.
    let req = json!({"op":"evaluate","bars":bars(),"context":context()});
    let out = run(&req).unwrap();
    assert_eq!(out["dataRevision"], Value::Null);
    assert!(out.get("decisionIdentity").is_none());
    assert_eq!(out["timingReason"], "historical");
}

#[test]
fn batch_identity_and_revision_do_not_leak_between_requests() {
    let req = json!({
        "op":"batch","bars":bars(),"requests":[
            {"meta":meta("rev-1", true),"context":context()},
            {"meta":meta("rev-2", false),"context":context()},
            {"meta":meta("rev-1", true),"context":context()}
        ]
    });
    let out = run(&req).unwrap();
    let rows = out.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["decisionIdentity"], identity());
    assert_eq!(rows[0]["dataRevision"], "rev-1");
    // 두 번째 요청의 개정은 rev-2이며, 앞 요청의 식별자를 물려받지 않는다.
    assert_eq!(rows[1]["dataRevision"], "rev-2");
    assert!(rows[1].get("decisionIdentity").is_none());
    assert!(!rows[1]
        .as_object()
        .unwrap()
        .contains_key("decisionIdentity"));
    // 세 번째 요청은 자기 메타로 다시 식별자를 받는다.
    assert_eq!(rows[2]["decisionIdentity"], identity());
    assert_eq!(rows[2]["dataRevision"], "rev-1");
}

#[test]
fn decision_keeps_frame_metadata_and_applies_the_same_identity_gate() {
    let mut frame = json!({
        "symbol":"AAPL","tf":"D","source":"toss","lastConfirmedTime":"2024-07-02",
        "dataRevision":"rev-1","decisionIdentity":identity(),
        "candles":[{"time":"2024-07-01","close":100},{"time":"2024-07-02","close":100}],
        "state":[{},{}],
        "lines":{"sma20":[],"sma60":[]},
        "marks":{"A":[],"B":[],"C":[],"F":[]}
    });
    let req = json!({
        "op":"decision","frame":frame,
        "context":{"symbol":"AAPL","tf":"D","historical":true,"index":1}
    });
    let out = run(&req).unwrap();
    assert_eq!(out["decisionIdentity"], identity());
    assert_eq!(out["dataRevision"], "rev-1");
    assert_eq!(out["basis"], "2024-07-02");

    // 조건이 다르면 프레임에 식별자가 있어도 결과에 붙이지 않는다.
    let mut mismatched = req.clone();
    mismatched["context"]["symbol"] = json!("MSFT");
    let out = run(&mismatched).unwrap();
    assert!(out.get("decisionIdentity").is_none());
    assert_eq!(out["dataRevision"], "rev-1");

    // 이미 받은 일봉을 복기하며 화면 설정만 달라지면 판정은 유지하고 식별자만 뗀다.
    let mut switched = req.clone();
    switched["context"]["tf"] = json!("W");
    let out = run(&switched).unwrap();
    assert_eq!(out["code"], "historical");
    assert_eq!(out["dataRevision"], "rev-1");
    assert!(out.get("decisionIdentity").is_none());
    // 원시 일봉을 주봉으로 계산하는 기능은 이 입구의 계약이 아니다.
    assert!(run(&json!({"op":"evaluate","bars":bars(),"meta":meta("rev-1",true),"context":switched["context"]})).is_err());

    // 기준 봉을 바꾸면 같은 프레임의 과거 검색 판정이 아니다.
    let mut earlier = req.clone();
    earlier["context"]["index"] = json!(0);
    assert!(run(&earlier).unwrap().get("decisionIdentity").is_none());

    // dataRevision은 프레임에 남아 있어도 되고, 없으면 null이다.
    frame.as_object_mut().unwrap().remove("dataRevision");
    let mut changed = req.clone();
    changed["frame"] = frame;
    changed["context"]["index"] = json!(1);
    let out = run(&changed).unwrap();
    assert_eq!(out["dataRevision"], Value::Null);
    assert!(out.get("decisionIdentity").is_none());
}

#[test]
fn unknown_meta_keys_stay_errors_and_revision_alone_is_allowed() {
    let bad = json!({
        "op":"evaluate","bars":bars(),"meta":{"state":[]},"context":context()
    });
    assert_eq!(
        run(&bad).unwrap_err(),
        "알 수 없는 시세 상태: state".to_owned()
    );
    let good = json!({
        "op":"evaluate","bars":bars(),"meta":{"dataRevision":"rev-9"},"context":context()
    });
    let out = run(&good).unwrap();
    assert_eq!(out["dataRevision"], "rev-9");
    assert!(out.get("decisionIdentity").is_none());
}

#[test]
fn evaluate_rejects_market_information_at_or_past_its_transition() {
    let mut request = json!({
        "op":"evaluate","bars":bars(),
        "meta":{
            "symbol":"AAPL","tf":"D","source":"toss","fetchedAt":"2024-07-02T16:00:00Z",
            "marketSession":{"state":"closed","nextTransitionAt":"2024-07-02T16:00:00Z"},
            "snapshotEligible":true,"lastConfirmedTime":"2024-07-02"
        },
        "context":{"symbol":"AAPL","tf":"D","now":1719935999999_i64}
    });
    // 경계 1ms 전에는 마감 뒤 확정봉 판정이 유지된다.
    let out = run(&request).unwrap();
    assert_eq!(out["judgmentMode"], "closed-confirmed");
    assert_eq!(out["timingReason"], "closed-confirmed");
    // 경계 정각부터는 현재 판단 근거로 쓰지 않는다.
    request["context"]["now"] = json!(1719936000000_i64);
    let out = run(&request).unwrap();
    assert_eq!(out["judgmentMode"], "blocked");
    assert_eq!(out["timingReason"], "session-expired");
    assert_eq!(out["code"], "blocked");
    // 과거 기준 비교는 같은 시장정보에서도 historical을 유지한다.
    request["context"]["historical"] = json!(true);
    let out = run(&request).unwrap();
    assert_eq!(out["judgmentMode"], "historical");
    assert_eq!(out["timingReason"], "historical");
}
