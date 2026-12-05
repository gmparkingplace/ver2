use chart_research::{parse, query};
use rusqlite::{Connection, types::Value as Sql};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
fn differences(a: &Value, b: &Value, path: &str) -> String {
    if a == b {
        return String::new();
    }
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => a
            .keys()
            .chain(b.keys())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|k| {
                differences(
                    a.get(k).unwrap_or(&Value::Null),
                    b.get(k).unwrap_or(&Value::Null),
                    &format!("{path}/{k}"),
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .map(|(i, (a, b))| differences(a, b, &format!("{path}/{i}")))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => format!("{path}: 실제 {a} / 기대 {b}"),
    }
}
static SEQ: AtomicU64 = AtomicU64::new(0);
fn temp() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-tmp");
    std::fs::create_dir_all(&root).expect("시험 폴더");
    let p = root.join(format!(
        "{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&p).expect("독립 폴더");
    p
}
fn schema() -> String {
    let source = include_str!("../../../scripts/ai_research/store.py");
    source
        .split("executescript('''")
        .nth(1)
        .expect("스키마 시작")
        .split("''')")
        .next()
        .expect("스키마 끝")
        .to_owned()
}
#[test]
fn 원본_두_기록과_합성_조회_전체값_일치() {
    let first = include_str!("../oracle/first/expected.jsonl");
    assert_eq!(first, include_str!("../oracle/second/expected.jsonl"));
    let cases = include_str!("../oracle/first/cases.jsonl");
    assert_eq!(cases.lines().count(), first.lines().count());
    let mut actual_rows = String::new();
    let mut failed = Vec::new();
    for (i, (case, expected)) in cases.lines().zip(first.lines()).enumerate() {
        let c = parse(case).expect("입력");
        let expected = parse(expected).expect("기대값");
        let dir = temp();
        let path = dir.join("synthetic.sqlite");
        let mode = c["mode"].as_str().unwrap_or("");
        if mode == "corrupt" {
            std::fs::write(&path, b"not a database").expect("손상 합성");
        } else if mode != "missing" {
            let db = Connection::open(&path).expect("합성 DB");
            if mode != "empty-schema" {
                db.execute_batch(&schema()).expect("원본 스키마");
                for row in c["rows"].as_array().expect("행") {
                    let params: Vec<Sql> = row[1]
                        .as_array()
                        .expect("인자")
                        .iter()
                        .map(|p| match p {
                            Value::String(s) => Sql::Text(s.clone()),
                            Value::Null => Sql::Null,
                            _ => Sql::Integer(p.as_i64().expect("정수 인자")),
                        })
                        .collect();
                    db.execute(
                        row[0].as_str().expect("SQL"),
                        rusqlite::params_from_iter(params),
                    )
                    .expect("합성 삽입");
                }
            }
            db.pragma_update(None, "user_version", c["version"].as_i64().unwrap_or(1))
                .expect("스키마 버전");
        }
        #[cfg(unix)]
        if mode == "permission" {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o0))
                .expect("합성 권한");
        }
        let before = std::fs::read(&path).ok();
        let result = query(
            &path,
            c["code"].as_str().expect("종목"),
            c["as_of"].as_str().unwrap_or("2026-11-20T12:34:56Z"),
            "2026-11-20T12:34:56Z",
            "2026-11-20",
        );
        assert_eq!(
            before,
            std::fs::read(&path).ok(),
            "입력 DB는 변경하지 않는다"
        );
        let actual = match result {
            Ok(reply) => json!({"status":reply.status,"payload":reply.payload}),
            Err(e) => json!({"raised":e.class}),
        };
        actual_rows.push_str(&chart_research::dumps(&actual).expect("실제값 기록"));
        actual_rows.push('\n');
        if actual != expected {
            failed.push(format!(
                "{} {}\n{}",
                i + 1,
                c["name"],
                differences(&actual, &expected, "")
            ));
        }
        #[cfg(unix)]
        if mode == "permission" {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .expect("합성 권한 복구");
        }
        // 소유한 정규화 경로와 부모를 확인한 뒤 시험 폴더만 지운다.
        assert_eq!(
            dir.parent(),
            Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("test-tmp")
                    .as_path()
            )
        );
        std::fs::remove_dir_all(&dir).expect("시험 폴더 정리");
    }
    if let Some(path) = std::env::var_os("RESEARCH_ACTUAL") {
        let path = PathBuf::from(path);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        assert!(path.starts_with(&root));
        std::fs::write(path, actual_rows).expect("실제값 보관");
    }
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}
