//! 원본 두 번 기록 전체 객체를 허용오차 없이 대조한다.
use serde_json::{json, Value};

#[test]
fn 원본_두번과_전체계산이_정확히_같다() {
    let a = include_str!("../verification/expected-a.jsonl");
    assert_eq!(a, include_str!("../verification/expected-b.jsonl"));
    let mut count = 0;
    for line in a.lines() {
        let case: Value = serde_json::from_str(line).expect("합성 원본 JSON");
        let actual = match chart_calc_core::execute(&case["input"]) {
            Ok(v) => json!({"ok":v}),
            Err(e) => json!({"error":e}),
        };
        assert_eq!(actual, case["expected"], "사례 {}", case["input"]["id"]);
        count += 1;
    }
    assert_eq!(count, 2623);
}

#[test]
fn 입력_오류는_프로세스_패닉이_아니다() {
    assert!(chart_calc_core::execute(&json!({"op":"없는연산"})).is_err());
    assert!(chart_calc_core::execute(&json!({"op":"cross_up","a":[1],"b":[]})).is_err());
    assert!(
        chart_calc_core::execute(&json!({"op":"adx","close":[],"high":[],"low":[],"w":0})).is_err()
    );
    assert!(
        chart_calc_core::execute(&json!({"op":"close_stamp","date":"잘못된날짜","tz":"UTC"}))
            .is_err()
    );
}

#[test]
fn 병합은_원본_입력을_수정하지_않는다() {
    let v = json!({"op":"merge","old":[{"t":"2024-12-31","close":1}],"recent":[{"t":"2024-12-31","close":1.0},{"t":"2025-01-01","close":2}],"today":"2025-01-01"});
    let original = v.clone();
    assert_eq!(
        chart_calc_core::execute(&v).expect("순수 병합")["full"],
        false
    );
    assert_eq!(v, original);
}
