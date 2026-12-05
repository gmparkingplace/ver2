//! 원본 두 번 기록과의 대조, 합성 경계, 파일 캐시 시험.

mod api;
mod cases;
mod contract;
mod load;

use crate::json::{self, Json};
use crate::model::Catalog;
use crate::CatalogError;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "chart-sector-catalog-{}-{}-{}",
            tag,
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("임시 폴더 생성");
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path.join(name);
        fs::write(&path, bytes).expect("임시 파일 쓰기");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub(crate) fn fixture(name: &str) -> Json {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name);
    let text = fs::read_to_string(&path).expect("원본 대조 자료 읽기");
    json::parse(&text).expect("원본 대조 자료 구문")
}

pub(crate) fn text_at<'a>(value: &'a Json, key: &str) -> &'a str {
    value
        .get(key)
        .and_then(Json::as_str)
        .unwrap_or_else(|| panic!("문자열 필드 {key}"))
}

pub(crate) fn int_at(value: &Json, key: &str) -> i64 {
    value
        .get(key)
        .and_then(Json::as_i64)
        .unwrap_or_else(|| panic!("정수 필드 {key}"))
}

pub(crate) fn bool_at(value: &Json, key: &str) -> bool {
    match value.get(key) {
        Some(Json::Bool(value)) => *value,
        _ => panic!("불리언 필드 {key}"),
    }
}

pub(crate) fn array_at<'a>(value: &'a Json, key: &str) -> &'a [Json] {
    value
        .get(key)
        .and_then(Json::as_array)
        .unwrap_or_else(|| panic!("배열 필드 {key}"))
}

pub(crate) fn object_at<'a>(value: &'a Json, key: &str) -> &'a BTreeMap<String, Json> {
    value
        .get(key)
        .and_then(Json::as_object)
        .unwrap_or_else(|| panic!("객체 필드 {key}"))
}

pub(crate) fn strings(value: &Json) -> Vec<String> {
    value
        .as_array()
        .expect("문자열 배열")
        .iter()
        .map(|item| item.as_str().expect("문자열").to_string())
        .collect()
}

pub(crate) fn string_field(value: &Json, key: &str) -> Option<String> {
    value.get(key).and_then(Json::as_str).map(str::to_string)
}

/// 원본 `json.dumps` 본문으로 임시 파일을 쓰고 `load`한다.
pub(crate) fn load_json(value: &Json, tag: &str) -> Result<Arc<Catalog>, CatalogError> {
    let temp = TempDir::new(tag);
    let text = json::body(value).expect("본문 직렬화");
    let path = temp.write("catalog.json", text.as_bytes());
    crate::clear_cache();
    crate::load(Some(&path))
}

pub(crate) fn expect_catalog(
    result: Result<Arc<Catalog>, CatalogError>,
    expect: &Json,
) -> Arc<Catalog> {
    if let Some(error) = expect.get("error") {
        let expected = error.as_str().expect("오류 이유");
        match result {
            Ok(catalog) => panic!("오류 {expected} 대신 성공 {}", catalog.revision),
            Err(error) => {
                assert_eq!(error.reason(), expected);
                return Arc::new(Catalog {
                    revision: String::new(),
                    digest: String::new(),
                    benchmark: String::new(),
                    nodes: Vec::new(),
                    memberships: Vec::new(),
                });
            }
        }
    }
    if let Some(unexpected) = expect.get("unexpected") {
        panic!(
            "원본 기록의 예상 밖 실패: {}",
            text_at(unexpected, "unexpected")
        );
    }
    let catalog = result.unwrap_or_else(|error| panic!("성공 대신 오류 {}", error.reason()));
    if let Some(revision) = expect.get("revision").and_then(Json::as_str) {
        assert_eq!(catalog.revision, revision);
    }
    if let Some(digest) = expect.get("digest").and_then(Json::as_str) {
        assert_eq!(catalog.digest, digest);
    }
    if let Some(nodes) = expect.get("nodes").and_then(Json::as_i64) {
        assert_eq!(catalog.nodes.len() as i64, nodes);
    }
    if let Some(memberships) = expect.get("memberships").and_then(Json::as_i64) {
        assert_eq!(catalog.memberships.len() as i64, memberships);
    }
    catalog
}

enum Part {
    Key(String),
    Index(usize),
}

fn parts(path: &[Json]) -> Vec<Part> {
    path.iter()
        .map(|part| match part {
            Json::String(key) => Part::Key(key.clone()),
            Json::Int(index) => Part::Index(
                index
                    .parse::<usize>()
                    .unwrap_or_else(|_| panic!("경로 색인 {index}")),
            ),
            _ => panic!("경로 요소는 문자열 또는 정수"),
        })
        .collect()
}

fn target_mut<'a>(value: &'a mut Json, parts: &[Part]) -> Option<&'a mut Json> {
    let Some((head, rest)) = parts.split_first() else {
        return Some(value);
    };
    let next = match head {
        Part::Key(key) => match value {
            Json::Object(map) => map.get_mut(key)?,
            _ => return None,
        },
        Part::Index(index) => match value {
            Json::Array(items) => items.get_mut(*index)?,
            _ => return None,
        },
    };
    target_mut(next, rest)
}

fn set_at(value: &mut Json, parts: &[Part], new_value: &Json) {
    if parts.is_empty() {
        *value = new_value.clone();
        return;
    }
    let (last, parents) = parts.split_last().expect("마지막 경로");
    let target = target_mut(value, parents).expect("설정 경로");
    match last {
        Part::Key(key) => match target {
            Json::Object(map) => {
                map.insert(key.clone(), new_value.clone());
            }
            _ => panic!("객체 키 설정"),
        },
        Part::Index(index) => match target {
            Json::Array(items) => {
                items[*index] = new_value.clone();
            }
            _ => panic!("배열 색인 설정"),
        },
    }
}

fn delete_at(value: &mut Json, parts: &[Part]) {
    let (last, parents) = parts.split_last().expect("마지막 경로");
    let target = target_mut(value, parents).expect("삭제 경로");
    match last {
        Part::Key(key) => match target {
            Json::Object(map) => {
                map.remove(key);
            }
            _ => panic!("객체 키 삭제"),
        },
        Part::Index(index) => match target {
            Json::Array(items) => {
                items.remove(*index);
            }
            _ => panic!("배열 색인 삭제"),
        },
    }
}

fn append_at(value: &mut Json, parts: &[Part], new_value: &Json) {
    match target_mut(value, parts).expect("추가 경로") {
        Json::Array(items) => items.push(new_value.clone()),
        _ => panic!("배열 추가"),
    }
}

fn insert_at(value: &mut Json, parts: &[Part], index: usize, new_value: &Json) {
    match target_mut(value, parts).expect("삽입 경로") {
        Json::Array(items) => items.insert(index, new_value.clone()),
        _ => panic!("배열 삽입"),
    }
}

fn truncate_at(value: &mut Json, parts: &[Part], length: usize) {
    match target_mut(value, parts).expect("자르기 경로") {
        Json::Array(items) => items.truncate(length),
        _ => panic!("배열 자르기"),
    }
}

pub(crate) fn apply_ops(value: &mut Json, ops: &[Json]) {
    for op in ops {
        let kind = text_at(op, "op");
        let path = parts(array_at(op, "path"));
        match kind {
            "set" => set_at(value, &path, op.get("value").expect("set 값")),
            "delete" => delete_at(value, &path),
            "append" => append_at(value, &path, op.get("value").expect("append 값")),
            "insert" => insert_at(
                value,
                &path,
                int_at(op, "index") as usize,
                op.get("value").expect("insert 값"),
            ),
            "truncate" => truncate_at(value, &path, int_at(op, "len") as usize),
            other => panic!("알 수 없는 원본 변형 {other}"),
        }
    }
}

pub(crate) fn decode_hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2));
    let mut bytes = Vec::with_capacity(text.len() / 2);
    let raw = text.as_bytes();
    for index in (0..raw.len()).step_by(2) {
        let high = hex_digit(raw[index]);
        let low = hex_digit(raw[index + 1]);
        bytes.push(high * 16 + low);
    }
    bytes
}

fn hex_digit(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => panic!("16진수"),
    }
}

pub(crate) fn json_object(items: Vec<(&str, Json)>) -> Json {
    Json::Object(
        items
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect(),
    )
}
