//! 파일 읽기·크기 한도·바이트 해시 캐시 교체.

use super::{array_at, fixture, text_at, TempDir};
use crate::json::{self, Json};
use crate::{CatalogError, MAX_FILE};
use std::fs::{self, File, FileTimes};

fn base() -> Json {
    fixture("original-cases.json")
        .get("base")
        .expect("base")
        .clone()
}

fn body(value: &Json) -> Vec<u8> {
    json::body(value).expect("본문").into_bytes()
}

#[test]
fn unavailable_missing_and_directory_are_errors() {
    crate::clear_cache();
    let temp = TempDir::new("unavailable");
    let missing = temp.path().join("missing.json");
    let error = crate::load(Some(&missing)).expect_err("없는 파일");
    assert_eq!(error.reason(), "catalog-unavailable");
    let error = crate::load(Some(temp.path())).expect_err("폴더");
    assert_eq!(error.reason(), "catalog-unavailable");
}

#[test]
fn oversized_file_is_rejected_before_parsing() {
    let temp = TempDir::new("size");
    let mut text = body(&base());
    text.resize(MAX_FILE, b' ');
    let path = temp.write("exact.json", &text);
    crate::clear_cache();
    assert!(crate::load(Some(&path)).is_ok());

    let mut too_large = body(&base());
    too_large.resize(MAX_FILE + 1, b' ');
    let path = temp.write("large.json", &too_large);
    crate::clear_cache();
    let error = crate::load(Some(&path)).expect_err("한도 초과");
    assert_eq!(error.reason(), "catalog-too-large");
}

#[test]
fn invalid_utf8_is_invalid_json() {
    let temp = TempDir::new("utf8");
    let mut bytes = body(&base());
    bytes.push(0xff);
    let path = temp.write("bad.json", &bytes);
    crate::clear_cache();
    let error = crate::load(Some(&path)).expect_err("UTF-8");
    assert_eq!(error.reason(), "invalid-json");
}

#[test]
fn cache_rechecks_bytes_even_when_size_and_mtime_are_unchanged() {
    let temp = TempDir::new("cache");
    let path = temp.path().join("catalog.json");
    let first_value = base();
    let first_text = body(&first_value);
    fs::write(&path, &first_text).expect("첫 쓰기");
    let first_mtime = fs::metadata(&path)
        .expect("첫 메타데이터")
        .modified()
        .expect("첫 수정 시각");
    crate::clear_cache();
    let first = crate::load(Some(&path)).expect("첫 검증");
    let first_revision = first.revision.clone();

    let mut second_value = first_value;
    match &mut second_value {
        Json::Object(map) => {
            map.insert(
                "catalogRevision".to_string(),
                Json::String("synthetic-2026-12-03.2".to_string()),
            );
        }
        _ => panic!("객체"),
    }
    let second_text = body(&second_value);
    assert_eq!(first_text.len(), second_text.len(), "같은 크기 교체");
    fs::write(&path, &second_text).expect("둘째 쓰기");
    let file = File::options().write(true).open(&path).expect("열기");
    file.set_times(FileTimes::new().set_modified(first_mtime))
        .expect("mtime 복원");
    drop(file);

    let second = crate::load(Some(&path)).expect("둘째 검증");
    assert_ne!(second.revision, first_revision);
    assert!(second.revision.starts_with("synthetic-2026-12-03.2."));

    fs::write(&path, &first_text).expect("되돌리기");
    let restored = crate::load(Some(&path)).expect("복원 검증");
    assert_eq!(restored.revision, first_revision);
    let again = crate::load(Some(&path)).expect("같은 내용");
    assert_eq!(again.revision, first_revision);
}

#[test]
fn default_path_is_the_fixed_project_catalog() {
    let path = crate::default_catalog_path();
    assert!(path.ends_with("config/sector-catalog-v2.json"));
    crate::clear_cache();
    let catalog = crate::load_default().expect("기본 카탈로그");
    assert_eq!(catalog.benchmark, crate::BENCHMARK);
    assert_eq!(catalog.nodes.len(), 16);
    assert_eq!(catalog.memberships.len(), 6);
}

#[test]
fn catalog_error_reason_is_public() {
    let error = CatalogError::new("invalid-test");
    assert_eq!(error.reason(), "invalid-test");
    assert_eq!(error.to_string(), "invalid-test");
}

#[test]
fn fixture_counts_are_the_recorded_ones() {
    let root = fixture("original-cases.json");
    assert_eq!(array_at(&root, "cases").len(), 191);
    assert_eq!(array_at(&root, "actual_cases").len(), 18);
    assert_eq!(array_at(&root, "raw_cases").len(), 26);
    assert_eq!(array_at(&root, "generated_cases").len(), 11);
    let record = root.get("record").expect("record");
    assert_eq!(text_at(record, "original"), "scripts/sector_catalog.py");
}
