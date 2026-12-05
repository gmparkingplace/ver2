//! 원본 두 번 기록과 Rust 후보의 전체 반환·예외·파일 무변경 대조.

use chart_service_policy::{Attachment, Env, Feature, PatternFamily, Policy};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new() -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("task60-rust-{}-{}", std::process::id(), id));
        fs::create_dir_all(&path).expect("임시 루트 생성");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn read_oracle(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("oracle")
        .join(name);
    fs::read(&path).unwrap_or_else(|error| panic!("{} 읽기: {error}", path.display()))
}

fn write_config(root: &Path, config: &Value) {
    let path = root.join(".local.json");
    if path.exists() {
        if path.is_dir() {
            fs::remove_dir_all(&path).expect("설정 폴더 제거");
        } else {
            fs::remove_file(&path).expect("설정 파일 제거");
        }
    }
    match config {
        Value::Null => {}
        Value::Object(map) if map.contains_key("directory") => {
            fs::create_dir_all(&path).expect("설정 폴더 생성");
        }
        Value::Object(map) if map.contains_key("text") => {
            fs::write(&path, map["text"].as_str().expect("text")).expect("설정 쓰기");
        }
        Value::Object(map) if map.contains_key("hex") => {
            let raw = map["hex"].as_str().expect("hex");
            let mut bytes = Vec::with_capacity(raw.len() / 2);
            for index in (0..raw.len()).step_by(2) {
                bytes.push(u8::from_str_radix(&raw[index..index + 2], 16).expect("hex"));
            }
            fs::write(&path, bytes).expect("설정 쓰기");
        }
        other => panic!("알 수 없는 설정 형식: {other}"),
    }
}

fn env_from(case: &Value) -> Env {
    let mut env = Env::new();
    for (key, value) in case["env"].as_object().expect("env 객체") {
        env.set(key.as_str(), value.as_str().expect("env 문자열"));
    }
    env
}

fn feature(name: &str) -> Feature {
    match name {
        "SharedCache" => Feature::SharedCache,
        "ServerMonitor" => Feature::ServerMonitor,
        "HorizontalPatterns" => Feature::HorizontalPatterns,
        "FlagPatterns" => Feature::FlagPatterns,
        "TrianglePatterns" => Feature::TrianglePatterns,
        "StructurePatterns" => Feature::StructurePatterns,
        "StructureEvidenceV2" => Feature::StructureEvidenceV2,
        "SectorExplorerV2" => Feature::SectorExplorerV2,
        other => panic!("알 수 없는 feature: {other}"),
    }
}

fn family(name: &str) -> PatternFamily {
    match name {
        "horizontal" => PatternFamily::Horizontal,
        "flag" => PatternFamily::Flag,
        "triangle" => PatternFamily::Triangle,
        "structure" => PatternFamily::Structure,
        other => panic!("알 수 없는 family: {other}"),
    }
}

fn attachment_value(attachment: Attachment) -> Value {
    json!({"module": attachment.module(), "function": attachment.function()})
}

fn monitor_http_value(allowed: bool) -> Value {
    if allowed {
        json!({"status": 200, "payload": {"marker": "status"}, "services": true})
    } else {
        json!({
            "status": 503,
            "payload": {"kind": "server-monitor-disabled"},
            "services": false
        })
    }
}

fn patterns_http_value(allowed: bool) -> Value {
    if allowed {
        json!({"status": null, "payload": null, "gate": "passed"})
    } else {
        json!({
            "status": 503,
            "payload": {"kind": "patterns-disabled"},
            "gate": "blocked"
        })
    }
}

fn observed(policy: &Policy, case: &Value) -> Value {
    let name = case["fn"].as_str().expect("fn");
    let result = match name {
        "opted_in" => policy
            .opted_in(
                case["env_key"].as_str().expect("env_key"),
                case["config_key"].as_str().expect("config_key"),
            )
            .map(|value| json!({"value": value})),
        "feature" => {
            let feature = feature(case["feature"].as_str().expect("feature"));
            policy.feature(feature).map(|value| json!({"value": value}))
        }
        "provider_choice" => policy
            .provider_choice(case["timeframe"].as_str().expect("timeframe"))
            .map(|provider| json!({"value": provider.as_str()})),
        "sector_watch_gate" => policy
            .sector_watch_gate()
            .map(|gate| json!({"value": gate.map(|gate| gate.reason())})),
        "monitor_start" => policy
            .monitor_start()
            .map(|started| json!({"started": started})),
        "monitor_http" => policy.monitor_http().map(monitor_http_value),
        "patterns_http" => policy.patterns_http().map(patterns_http_value),
        "pattern_family" => {
            let family = family(case["family"].as_str().expect("family"));
            policy
                .pattern_family(family)
                .map(|value| json!({"value": value}))
        }
        "attachment" => Ok(attachment_value(policy.attachment(
            case["defer"].as_bool().expect("defer"),
            case["shared"].as_bool().expect("shared"),
        ))),
        "monitor_default_rules" => policy
            .default_watch_rules()
            .map(|rules| json!({"rules": rules, "skipped": []})),
        other => panic!("알 수 없는 fn: {other}"),
    };
    match result {
        Ok(value) => json!({"kind": "ok", "value": value}),
        Err(error) => json!({
            "kind": "error",
            "type": error.python_type(),
            "message": error.message()
        }),
    }
}

fn snapshot(root: &Path) -> Vec<(String, bool, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, bool, Vec<u8>)>) {
        let mut paths: Vec<PathBuf> = fs::read_dir(dir)
            .expect("읽기")
            .map(|entry| entry.expect("항목").path())
            .collect();
        paths.sort();
        for path in paths {
            let relative = path
                .strip_prefix(root)
                .expect("상대 경로")
                .to_string_lossy()
                .replace('\\', "/");
            let metadata = fs::symlink_metadata(&path).expect("메타데이터");
            if metadata.is_dir() {
                out.push((relative, true, Vec::new()));
                walk(root, &path, out);
            } else {
                out.push((relative, false, fs::read(&path).expect("파일 읽기")));
            }
        }
    }

    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn original_two_runs_and_rust_candidate_match() {
    let first = read_oracle("original-1.json");
    let second = read_oracle("original-2.json");
    assert_eq!(first, second, "원본 두 번 기록이 바이트 단위로 달라");
    let document: Value = serde_json::from_slice(&first).expect("원본 기록 JSON");
    assert_eq!(document["task"], "task-60");
    let cases = document["cases"].as_array().expect("cases");
    assert_eq!(
        document["case_count"].as_u64().expect("case_count"),
        cases.len() as u64
    );

    let mut candidate = Vec::new();
    for case in cases {
        let id = case["id"].as_str().expect("id");
        let root = TempRoot::new();
        write_config(root.path(), &case["config"]);
        let before = snapshot(root.path());
        let policy = Policy::new(root.path(), env_from(case));
        let actual = observed(&policy, case);
        let after = snapshot(root.path());
        assert_eq!(before, after, "{id}: 설정 파일·폴더가 바뀜");
        assert_eq!(
            case["files"]["unchanged"], true,
            "{id}: 원본 기록의 파일 무변경 표식"
        );
        assert_eq!(
            case["files"]["before"], case["files"]["after"],
            "{id}: 원본 기록의 전후 스냅숏"
        );
        let expected = &case["observed"];
        assert_eq!(
            &actual, expected,
            "{id}: 원본과 후보가 다름\n원본: {expected}\n후보: {actual}"
        );
        candidate.push(json!({
            "id": id,
            "observed": actual,
            "files": {"unchanged": true}
        }));
    }

    assert_eq!(candidate.len(), cases.len());
    if let Ok(path) = std::env::var("TASK60_CANDIDATE_OUTPUT") {
        let output = json!({
            "task": "task-60",
            "note": "Rust 후보가 재현한 관찰값. 파일 무변경은 시험 중 스냅숏으로 확인했다.",
            "case_count": candidate.len(),
            "cases": candidate
        });
        fs::write(path, serde_json::to_vec_pretty(&output).expect("후보 JSON")).expect("후보 기록");
    }

    // 사례 수가 줄거나 늘면 전체 대조가 아니다.
    assert_eq!(candidate.len(), 240);
}

#[test]
fn empty_config_and_env_are_independent() {
    let root = TempRoot::new();
    let policy = Policy::new(root.path(), Env::new());
    assert!(!policy.shared_cache().unwrap());
    assert!(policy.sector_explorer_v2());
    assert_eq!(
        policy.provider_choice("D").unwrap(),
        chart_service_policy::Provider::Yfinance
    );

    let policy = Policy::new(root.path(), Env::with("CHART_SHARED_CACHE", "1"));
    assert!(policy.shared_cache().unwrap());
}
