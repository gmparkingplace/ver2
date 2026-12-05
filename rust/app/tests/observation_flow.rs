use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// 실제 앱 입구에서 관찰 원문의 숫자·키 순서·누락까지 비교한다.
#[test]
fn all_observations_match_on_the_application_process() {
    let cases = include_bytes!("../../observation/oracle/cases.jsonl");
    let expected = include_str!("../../observation/oracle/expected.jsonl");
    let isolated = std::env::temp_dir().join(format!("chart-app-observe-{}", std::process::id()));
    assert!(isolated.is_absolute());
    std::fs::create_dir(&isolated).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_chart-assistant"))
        .arg("observe")
        .current_dir(&isolated)
        .env_clear()
        .env("HOME", &isolated)
        .env("PATH", Path::new(""))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let sender = std::thread::spawn(move || {
        stdin.write_all(b"{\n")?;
        stdin.write_all(cases)
    });
    let result = child.wait_with_output().unwrap();
    sender.join().unwrap().unwrap();
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    let actual = std::str::from_utf8(&result.stdout).unwrap();
    let mut rows = actual.lines();
    assert_eq!(
        rows.next(),
        Some(r#"{"ok":false,"error":"유효한 JSON 입력이 필요합니다."}"#)
    );
    assert_eq!(rows.clone().count(), expected.lines().count());
    assert_eq!(expected.lines().count(), 481);
    for (i, (got, original)) in rows.zip(expected.lines()).enumerate() {
        assert_eq!(
            got,
            format!(r#"{{"ok":true,"value":{original}}}"#),
            "{}번째 관찰",
            i + 1
        );
    }
    assert_eq!(isolated.read_dir().unwrap().count(), 0);
    std::fs::remove_dir(&isolated).unwrap();
}
