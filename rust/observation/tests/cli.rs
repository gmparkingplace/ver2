//! 독립 실행 계약. 실제 통합 입구의 별도 대조는 상위 앱의 observation_flow에서 수행한다.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(args: &[&str], input: &str) -> (String, String, Option<i32>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_chart-observe"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("chart-observe 실행");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("입력 쓰기");
    let output = child.wait_with_output().expect("출력");
    (
        String::from_utf8(output.stdout).expect("stdout UTF-8"),
        String::from_utf8(output.stderr).expect("stderr UTF-8"),
        output.status.code(),
    )
}

const REQUESTS: &str = concat!(
    "{\"st\":{\"close\":198,\"don_hi\":200,\"atr14\":5,\"sma20\":185,\"sma60\":190},",
    "\"ctx\":{\"symbol\":\"AAPL\",\"timeframe\":\"D\",\"format\":\"chart\",\"confirmed\":true}}\n",
    "{\"st\":{\"close\":72000,\"don_lo\":75000,\"atr14\":1000},",
    "\"ctx\":{\"symbol\":\"005930.KS\",\"timeframe\":\"D\",\"format\":\"chart\"}}\n"
);

#[test]
fn raw_mode_writes_one_model_per_line() {
    let (stdout, stderr, code) = run(&["--raw"], REQUESTS);
    assert_eq!(code, Some(0), "stderr={stderr}");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2);
    let first: serde_json::Value = serde_json::from_str(lines[0]).expect("첫 판정 JSON");
    assert_eq!(first["statusId"], serde_json::json!("watch"));
    assert_eq!(first["symbol"], serde_json::json!("AAPL"));
    let second: serde_json::Value = serde_json::from_str(lines[1]).expect("둘째 판정 JSON");
    assert_eq!(second["statusId"], serde_json::json!("breaklow"));
    assert!(second["reason"].as_str().unwrap_or("").contains("72,000원"));
}

#[test]
fn envelope_mode_matches_other_chart_assistant_commands() {
    let (stdout, stderr, code) = run(&[], REQUESTS);
    assert_eq!(code, Some(0), "stderr={stderr}");
    let first: serde_json::Value = serde_json::from_str(stdout.lines().next().unwrap()).unwrap();
    assert_eq!(first["ok"], serde_json::json!(true));
    assert_eq!(first["value"]["statusId"], serde_json::json!("watch"));
}

#[test]
fn invalid_json_is_reported_per_line() {
    let (stdout, stderr, code) = run(&["--raw"], "{not json}\n");
    assert_eq!(code, Some(0), "stderr={stderr}");
    let line: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(line["ok"], serde_json::json!(false));
    assert!(line["error"].as_str().unwrap_or("").contains("JSON"));
}
