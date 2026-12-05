//! 기준 기록에 없는 Rust 접점의 단위 확인. 원본과의 전체 대조 수에는 더하지 않는다.

use chart_service_policy::{
    default_watch_rules, Attachment, Env, Feature, PatternFamily, Policy, PolicyError, Provider,
};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Root {
    path: PathBuf,
}

impl Root {
    fn new() -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("task60-unit-{}-{}", std::process::id(), id));
        fs::create_dir_all(&path).expect("임시 루트");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, text: &str) {
        fs::write(self.path.join(".local.json"), text).expect("설정");
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn attach_any_includes_evidence_but_not_as_a_gate_family() {
    let root = Root::new();
    let policy = Policy::new(root.path(), Env::new());
    assert!(!policy.pattern_attach_any().unwrap());

    root.write(r#"{"structureEvidenceV2": true}"#);
    assert!(policy.pattern_attach_any().unwrap());
    assert!(!policy.patterns_http().unwrap());

    root.write(r#"{"structurePatterns": true}"#);
    assert!(policy.pattern_attach_any().unwrap());
    assert!(!policy.patterns_http().unwrap());

    root.write(r#"{"flagPatterns": true}"#);
    assert!(policy.pattern_attach_any().unwrap());
    assert!(!policy.patterns_http().unwrap());

    let policy = Policy::new(root.path(), Env::with("CHART_SHARED_CACHE", "1"));
    assert!(policy.patterns_http().unwrap());
}

#[test]
fn attach_any_surfaces_the_first_non_object_error() {
    let root = Root::new();
    root.write("[]");
    let policy = Policy::new(root.path(), Env::new());
    assert_eq!(
        policy.pattern_attach_any(),
        Err(PolicyError::attribute(chart_service_policy::JsonKind::List))
    );
    // 앞선 스위치가 환경값으로 거짓이면 뒤 스위치의 파일 오류가 드러난다.
    let policy = Policy::new(
        root.path(),
        Env::from_pairs([
            ("CHART_HORIZONTAL_PATTERNS", "0"),
            ("CHART_FLAG_PATTERNS", "0"),
            ("CHART_TRIANGLE_PATTERNS", "0"),
            ("CHART_STRUCTURE_PATTERNS", "0"),
        ]),
    );
    assert!(policy.pattern_attach_any().is_err());
    // 구조 패턴까지 거짓이면 마지막 병행 근거 스위치가 오류를 낸다.
    let policy = Policy::new(
        root.path(),
        Env::from_pairs([
            ("CHART_HORIZONTAL_PATTERNS", "0"),
            ("CHART_FLAG_PATTERNS", "0"),
            ("CHART_TRIANGLE_PATTERNS", "0"),
            ("CHART_STRUCTURE_PATTERNS", "0"),
            ("CHART_STRUCTURE_EVIDENCE_V2", "0"),
        ]),
    );
    assert!(!policy.pattern_attach_any().unwrap());
}

#[test]
fn family_and_provider_helpers_follow_the_same_switches() {
    let root = Root::new();
    root.write(
        r#"{"horizontalPatterns": true, "flagPatterns": true,
            "trianglePatterns": false, "structurePatterns": true}"#,
    );
    let policy = Policy::new(root.path(), Env::new());
    assert!(policy.pattern_family(PatternFamily::Horizontal).unwrap());
    assert!(policy.pattern_family(PatternFamily::Flag).unwrap());
    assert!(!policy.pattern_family(PatternFamily::Triangle).unwrap());
    assert!(policy.pattern_family(PatternFamily::Structure).unwrap());

    root.write(r#"{"marketProvider": "toss"}"#);
    assert!(!policy.yahoo_daily_required().unwrap());
    assert_eq!(policy.provider_choice("D").unwrap(), Provider::Toss);
    assert_eq!(
        policy.provider_choice("H4").unwrap(),
        Provider::Yfinance,
        "H4는 별도 키를 쓴다"
    );

    let policy = Policy::new(root.path(), Env::with("CHART_MARKET_PROVIDER", "invalid"));
    assert!(policy.yahoo_daily_required().unwrap());
}

#[test]
fn env_override_skips_a_non_object_file() {
    let root = Root::new();
    fs::create_dir_all(root.path().join(".local.json")).expect("설정 폴더");
    let policy = Policy::new(root.path(), Env::with("CHART_SHARED_CACHE", "1"));
    assert!(policy.shared_cache().unwrap());
    assert!(!policy.sector_explorer_v2(), "읽기 실패는 기본값이 아니다");
    let policy = Policy::new(root.path(), Env::with("CHART_SECTOR_EXPLORER_V2", "1"));
    assert!(policy.sector_explorer_v2());
}

#[cfg(unix)]
#[test]
fn non_utf8_environment_value_is_not_one() {
    use std::os::unix::ffi::OsStringExt;
    let root = Root::new();
    let mut env = Env::new();
    env.set("CHART_SHARED_CACHE", OsString::from_vec(vec![0xff]));
    let policy = Policy::new(root.path(), env);
    assert!(!policy.shared_cache().unwrap());
    assert_eq!(policy.provider_choice("D").unwrap(), Provider::Yfinance);
}

#[test]
fn deep_non_object_is_parsed_without_recursion() {
    let root = Root::new();
    let deep = format!("{}{}", "[".repeat(20_000), "]".repeat(20_000));
    root.write(&deep);
    let policy = Policy::new(root.path(), Env::new());
    assert_eq!(
        policy.opted_in("TASK60_FLAG", "flag"),
        Err(PolicyError::attribute(chart_service_policy::JsonKind::List))
    );
    assert!(!policy.sector_explorer_v2());
}

#[test]
fn reads_never_create_or_change_the_config() {
    let root = Root::new();
    let policy = Policy::new(root.path(), Env::new());
    assert!(!policy.shared_cache().unwrap());
    assert!(!root.path().join(".local.json").exists());

    root.write(r#"{"sharedMarketCache": true}"#);
    let before = fs::read(root.path().join(".local.json")).unwrap();
    assert!(policy.shared_cache().unwrap());
    assert!(policy.sector_explorer_v2());
    assert_eq!(policy.provider_choice("D").unwrap(), Provider::Yfinance);
    let after = fs::read(root.path().join(".local.json")).unwrap();
    assert_eq!(before, after);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn defaults_and_attachment_mapping() {
    assert_eq!(default_watch_rules(false), vec!["flag", "horizontal"]);
    assert_eq!(
        default_watch_rules(true),
        vec!["flag", "horizontal", "triangle"]
    );
    let root = Root::new();
    let policy = Policy::new(root.path(), Env::new());
    assert_eq!(policy.attachment(true, true), Attachment::Deferred);
    assert_eq!(policy.attachment(true, false), Attachment::Deferred);
    assert_eq!(policy.attachment(false, true), Attachment::Shared);
    assert_eq!(policy.attachment(false, false), Attachment::EvidenceOnly);
    assert_eq!(Attachment::Deferred.module(), "pattern_async");
    assert_eq!(Attachment::EvidenceOnly.function(), "attach_evidence");
    assert_eq!(Feature::ALL.len(), 8);
    assert!(Feature::SectorExplorerV2.default_on());
    assert!(!Feature::SharedCache.default_on());
}
