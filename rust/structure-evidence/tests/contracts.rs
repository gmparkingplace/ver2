//! 함수 주입·입력 불변성·사건 추가 전용 계약의 별도 검산.
use chart_structure_evidence::{analyze, analyze_with_context, describe, JsonParams, REASONS};
use serde_json::{json, Value};
fn cases() -> Vec<Value> {
    include_str!("../verification/cases.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).expect("합성 JSON"))
        .collect()
}
fn params(cutoff: Option<&Value>) -> JsonParams<'_> {
    JsonParams {
        symbol: "AAPL",
        timeframe: "D",
        confirmed_through: cutoff,
        provisional: false,
        levels: None,
        profile: "baseline",
    }
}
#[test]
fn 함수포인터_주입과_입력_불변성() {
    let entry: fn(&Value, JsonParams<'_>) -> Result<Value, String> = analyze;
    let empty = json!([]);
    let original = empty.clone();
    let value = entry(&empty, params(None)).expect("빈 미확정 분석");
    assert_eq!(value["reason"], "unconfirmed-cutoff");
    assert_eq!(empty, original);
}
#[test]
fn 접두재생과_미래봉은_과거사건을_바꾸지않음() {
    let c = cases()
        .into_iter()
        .find(|c| c["name"] == "double-top-up-True-재교차-거래량")
        .expect("합성 수명 사례");
    let rows = c["candles"].as_array().expect("봉 배열");
    let full = analyze(&c["candles"], params(rows.last().map(|r| &r["time"]))).expect("전체 분석");
    for end in 14..rows.len() {
        let cutoff = &rows[end]["time"];
        let prefix = json!(&rows[..=end]);
        let short = analyze(&prefix, params(Some(cutoff))).expect("접두 분석");
        let raw = analyze(&c["candles"], params(Some(cutoff))).expect("원본 길이 유지 분석");
        assert_eq!(
            short, raw,
            "미래 봉을 포함해도 확정 기준 뒤는 평가하지 않음"
        );
        for event in short["events"].as_array().expect("사건 배열") {
            let retained = full["events"]
                .as_array()
                .expect("사건 배열")
                .iter()
                .find(|e| e["eventId"] == event["eventId"])
                .expect("과거 사건 보존");
            assert_eq!(event, retained);
        }
    }
}
#[test]
fn 개정은_사건값에_전파하지만_사건식별자는_고정() {
    let c = cases()
        .into_iter()
        .find(|c| c["name"] == "double-top-up-True")
        .expect("합성 확인 사례");
    let cutoff = &c["params"]["confirmed_through"];
    let rev = json!("두번째-개정");
    let first = analyze(&c["candles"], params(Some(cutoff))).expect("첫 분석");
    let second = analyze_with_context(
        &c["candles"],
        params(Some(cutoff)),
        Some(&rev),
        "provider-adjusted",
    )
    .expect("개정 분석");
    for (a, b) in first["events"]
        .as_array()
        .expect("사건 배열")
        .iter()
        .zip(second["events"].as_array().expect("사건 배열"))
    {
        assert_eq!(a["eventId"], b["eventId"]);
        assert_eq!(b["dataRevision"], rev);
        let keys: Vec<_> = b
            .as_object()
            .expect("사건 객체")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "eventId",
                "patternId",
                "eventType",
                "observedAt",
                "effectiveBarTime",
                "dataRevision",
                "snapshot"
            ]
        );
    }
}
#[test]
fn 이유표와_알수없는코드_대체() {
    assert_eq!(REASONS.len(), 22);
    for (code, text) in REASONS {
        assert_eq!(describe(code), *text);
    }
    assert_eq!(describe("알수없는코드"), "알수없는코드");
}
