use chart_market_store::{epoch, epoch_micros, pattern_window_start, StoreError};
use serde_json::Value;
use std::{path::Path, process::Command};

#[test]
fn distant_source_timestamps_match_reference_bits() {
    let cases: Vec<(String, String)> =
        serde_json::from_slice(include_bytes!("clock-rounding.json")).unwrap();
    assert_eq!(cases.len(), 306);
    for (input, bits) in cases {
        assert_eq!(
            format!("{:016x}", epoch(&input).unwrap().to_bits()),
            bits,
            "{input}"
        );
    }
}
#[test]
fn reference_source_times_and_calendar_windows() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/source_times.py");
    let record = || {
        let p = Command::new("python3")
            .args(["-I", "-B"])
            .arg(&script)
            .output()
            .unwrap();
        assert!(p.status.success(), "{}", String::from_utf8_lossy(&p.stderr));
        p.stdout
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let missing: Vec<_> = ["market_store.py", "pattern_window.py"]
        .into_iter()
        .filter(|name| !root.join("scripts").join(name).exists())
        .collect();
    let expected = include_bytes!("source-times.json");
    if missing.is_empty() {
        let a = record();
        assert_eq!(record(), a);
        assert_eq!(a.as_slice(), expected, "원본 기록이 바뀌었다");
    } else {
        eprintln!("원본 재실행 대조 건너뜀: 기존 언어 삭제됨(백업·동결 기록은 verification에 있음): {missing:?}; 동결 기록과 Rust 대조는 유지");
    }
    let cases: Value = serde_json::from_slice(expected).unwrap();
    let mut failed = Vec::new();
    for c in cases["times"].as_array().unwrap() {
        let s = c[0].as_str().unwrap();
        let native = match epoch_micros(s) {
            Ok(v) => serde_json::json!([v, format!("{:016x}", epoch(s).unwrap().to_bits())]),
            Err(StoreError::InvalidInput("source-timezone-required")) => "naive".into(),
            Err(_) => "invalid".into(),
        };
        if native != c[1] {
            failed.push(format!("{s:?}: {native} != {}", c[1]))
        }
    }
    for c in cases["windows"].as_array().unwrap() {
        let native = pattern_window_start(&c[0]).unwrap_or(Value::Null);
        if native != c[1] {
            failed.push(format!("창 시작 {}: {native} != {}", c[0], c[1]))
        }
    }
    assert!(
        failed.is_empty(),
        "{}건 차이:\n{}",
        failed.len(),
        failed
            .iter()
            .take(35)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
