#[allow(dead_code)]
#[path = "../verification/replay.rs"]
mod replay;
use chart_sector_watch::{calendar_target, decode_state, reset, validate};
use serde_json::{Value, json};

#[test]
fn 원본_두_기록과_반환_전체가_같다() {
    let first = include_bytes!("../verification/original-1.json");
    let second = include_bytes!("../verification/original-2.json");
    assert_eq!(first, second, "원본 두 번의 기록 바이트가 달라졌습니다");
    let original: Value = serde_json::from_slice(first).unwrap();
    let inputs: Value = serde_json::from_str(include_str!("../verification/inputs.json")).unwrap();
    let actual = replay::replay(&inputs);
    assert_eq!(
        original, actual,
        "필드 제외 없는 전체 JSON과 수치 타입 대조"
    );
    let bytes = serde_json::to_string_pretty(&actual).unwrap() + "\n";
    assert_eq!(
        first.as_slice(),
        bytes.as_bytes(),
        "원본과 Rust 전체 기록 바이트 대조"
    );
    for (index, (a, b)) in original["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .zip(actual["scenarios"].as_array().unwrap())
        .enumerate()
    {
        for (step, (x, y)) in a["observations"]
            .as_array()
            .unwrap()
            .iter()
            .zip(b["observations"].as_array().unwrap())
            .enumerate()
        {
            assert_eq!(x, y, "시나리오 {index} 반복 {step}: {}", a["name"]);
        }
    }
    assert_eq!(
        original["http"], actual["http"],
        "HTTP 본문 바이트를 포함한 응답 전체"
    );
    assert_eq!(
        original["functions"], actual["functions"],
        "레이트리밋 판별과 재시도 시각"
    );
}

#[test]
fn 서비스_처리기를_오프라인_서버에_조합한다() {
    replay::route_smoke();
}

#[test]
fn 원본_반일장_확정_직전과_정확한_경계() {
    let boundary = 1795804200.0;
    assert_eq!(calendar_target(boundary - 1.0).unwrap().day, "2026-11-25");
    let target = calendar_target(boundary).unwrap();
    assert_eq!(target.day, "2026-11-27");
    assert_eq!(target.sessions.len(), 64);
    assert_eq!(
        target.sessions.last().map(String::as_str),
        Some("2026-11-27")
    );
}

#[test]
fn 저장_기본값과_중복_키와_크기_상한() {
    let data = reset();
    let bytes = serde_json::to_vec(&data).unwrap();
    assert_eq!(decode_state(&bytes).unwrap(), data);
    assert!(decode_state(br#"{"version":1,"version":1}"#).is_err());
    let mut boundary = bytes.clone();
    boundary.resize(32768, b' ');
    assert_eq!(decode_state(&boundary).unwrap(), data);
    boundary.push(b' ');
    assert!(decode_state(&boundary).is_err());
}
#[test]
fn 저장_슬롯_타입과_예산_경계() {
    let mut data = reset();
    data["enabled"] = json!(1);
    assert!(validate(&data).is_err());
    let mut data = reset();
    data["day"] = json!("2026-11-27");
    for code in ["IWM", "BRK.B", "A-B", "A1"] {
        data["slots"][code] =
            json!({"tries":2,"due":0,"done":false,"reason":null,"fetchedAt":null});
        assert!(validate(&data).is_ok());
    }
    for code in ["1A", "A..B", "A--B", "A.", "a", "A_", "A-."] {
        let mut bad = data.clone();
        bad["slots"][code] = data["slots"]["IWM"].clone();
        assert!(validate(&bad).is_err(), "{code}");
    }
    let mut bad = data.clone();
    bad["slots"]["IWM"]["tries"] = json!(true);
    assert!(validate(&bad).is_err());
    let mut bad = data.clone();
    bad["slots"]["IWM"]["tries"] = json!(2.0);
    assert!(validate(&bad).is_err());
    let mut bad = data.clone();
    bad["slots"]["IWM"]["due"] = json!(253402300799_u64);
    assert!(validate(&bad).is_err());
    let mut bad = data.clone();
    bad["slots"]["IWM"]["due"] = json!(true);
    assert!(validate(&bad).is_err());
    for i in 0..14 {
        data["slots"][format!("X{i}")] =
            json!({"tries":2,"due":0,"done":false,"reason":null,"fetchedAt":null});
    }
    assert_eq!(validate(&data).unwrap_err().message, "watch-budget-invalid");
}
