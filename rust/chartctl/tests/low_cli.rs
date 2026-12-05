//! 제품 실행기는 HOME/PATH나 기존 런타임에 의존하지 않는다.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "chartctl-low-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(p.join("home")).unwrap();
        std::fs::create_dir_all(p.join("empty")).unwrap();
        Self(p)
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_chartctl"))
            .args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("HOME", self.0.join("home"))
            .env("PATH", self.0.join("empty"))
            .output()
            .unwrap()
    }
    fn input(&self) -> PathBuf {
        let p = self.0.join("input.json");
        std::fs::write(&p,r#"{"symbol":"SYNTH","tf":"D","source":"archive","fetchedAt":"2026-01-01T00:00:00Z","lastConfirmedTime":"2026-01-01","marketSession":{"state":"closed"},"candles":[{"time":"2026-01-01","open":10,"high":12,"low":9,"close":11,"volume":100}]}"#).unwrap();
        p
    }
    fn assert_home_empty(&self) {
        assert_eq!(std::fs::read_dir(self.0.join("home")).unwrap().count(), 0);
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // 이 시험이 직접 생성한 고정 접두 경로만 정리한다.
        let expected = std::env::temp_dir();
        assert_eq!(self.0.parent(), Some(expected.as_path()));
        assert!(self
            .0
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("chartctl-low-"));
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}
#[test]
fn explicit_input_wins_without_project_or_runtime() {
    let f = Fixture::new();
    let p = f.input();
    let output = f.run(&[
        "low",
        "--symbol",
        "synth",
        "--input",
        s(&p),
        "--cache",
        "absent.sqlite3",
        "--project",
        "absent-project",
        "--as-of",
        "2026-01-01",
    ]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v[0]["symbol"], "SYNTH");
    assert_eq!(v[0]["decision"]["code"], "historical");
    assert_eq!(v[0]["observedThrough"], "2026-01-01");
    assert!(output.stderr.is_empty());
    f.assert_home_empty();
}
#[test]
fn project_default_reads_only_and_missing_cache_stays_missing() {
    let f = Fixture::new();
    std::fs::create_dir_all(f.0.join("project/logs")).unwrap();
    let output = f.run(&["low", "--symbol", "SYNTH", "--project", "project"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr)
        .starts_with("저점 구조 계산 실패: 읽기 전용 캐시 조회 실패:"));
    assert!(!f.0.join("project/logs/market-cache.sqlite3").exists());
    f.assert_home_empty();
}
#[test]
fn cache_wins_over_nonexistent_project() {
    let f = Fixture::new();
    let output = f.run(&[
        "low",
        "--symbol",
        "SYNTH",
        "--cache",
        "explicit.sqlite3",
        "--project",
        "absent-project",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("읽기 전용 캐시 조회 실패:"));
    assert!(!f.0.join("explicit.sqlite3").exists());
    f.assert_home_empty();
}
#[test]
fn missing_input_never_falls_back() {
    let f = Fixture::new();
    let p = f.input();
    let out = f.run(&[
        "low",
        "--symbol",
        "SYNTH",
        "--input",
        "absent.json",
        "--cache",
        s(&p),
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("ENOENT:"));
    f.assert_home_empty();
}
#[test]
fn invalid_json_is_explicit_error_not_success() {
    let f = Fixture::new();
    let p = f.input();
    std::fs::write(&p, "{bad").unwrap();
    let out = f.run(&["low", "--symbol", "SYNTH", "--input", s(&p)]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("입력 JSON 오류:"));
    assert!(out.stdout.is_empty());
    f.assert_home_empty();
}
