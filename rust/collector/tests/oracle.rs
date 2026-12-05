//! 원본 두 번 기록의 전체 응답·저장 JSON 바이트를 실제 Rust 실행기로 재생한다.
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn 원본전체기록과허용오차없이일치한다() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cases: Vec<serde_json::Value> =
        serde_json::from_reader(std::fs::File::open(root.join("verification/cases.json")).unwrap())
            .unwrap();
    let expected = std::fs::File::open(root.join("verification/python-1.jsonl")).unwrap();
    let directory = root.join("verification/runs").join(format!(
        "시험-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let mut process = Command::new(env!("CARGO_BIN_EXE_collector-replay"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = process.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        for (index, mut case) in cases.into_iter().enumerate() {
            case["database"] = serde_json::json!(directory.join(format!("{index}.sqlite3")));
            serde_json::to_writer(&mut input, &case).unwrap();
            writeln!(input).unwrap();
        }
    });
    let mut output = BufReader::new(process.stdout.take().unwrap()).lines();
    let mut count = 0;
    for line in BufReader::new(expected).lines() {
        let expected = line.unwrap();
        let actual = output.next().unwrap().unwrap();
        assert!(expected == actual, "사례 {count} 전체 원문 불일치");
        count += 1;
    }
    assert!(output.next().is_none(), "예상 밖 추가 응답");
    writer.join().unwrap();
    assert!(process.wait().unwrap().success());
    assert!(count >= 47);
}
