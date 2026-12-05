//! 고정 카탈로그 읽기·바이트 해시 캐시·목록 투영.

use crate::json;
use crate::model::{self, Asset, Catalog, Group};
use crate::payload::V1Sector;
use crate::{CatalogError, MAX_FILE};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

struct CacheEntry {
    path: PathBuf,
    digest: String,
    catalog: Arc<Catalog>,
}

static CACHE: Mutex<Vec<CacheEntry>> = Mutex::new(Vec::new());

fn cache() -> MutexGuard<'static, Vec<CacheEntry>> {
    match CACHE.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// 저장소의 고정 카탈로그 경로. 개인 홈·설정·설치 경로를 탐색하지 않는다.
pub fn default_catalog_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("config")
        .join("sector-catalog-v2.json")
}

/// 원본 `load(path=None)`과 같은 읽기. `None`이면 고정 프로젝트 카탈로그다.
///
/// 매번 파일의 SHA-256을 확인하므로 mtime이 같은 교체나 같은 크기의 수정도
/// 이전 검증본을 재사용하지 않는다. 내용이 같으면 같은 revision을 유지한다.
pub fn load(path: Option<&Path>) -> Result<Arc<Catalog>, CatalogError> {
    let target = match path {
        Some(path) => path.to_path_buf(),
        None => default_catalog_path(),
    };
    let file = File::open(&target).map_err(|_| CatalogError::new("catalog-unavailable"))?;
    let mut reader = file.take((MAX_FILE + 1) as u64);
    let mut raw = Vec::new();
    reader
        .read_to_end(&mut raw)
        .map_err(|_| CatalogError::new("catalog-unavailable"))?;
    if raw.len() > MAX_FILE {
        return Err(CatalogError::new("catalog-too-large"));
    }
    let digest = model::sha256_hex(&raw);
    {
        let entries = cache();
        if let Some(entry) = entries
            .iter()
            .find(|entry| entry.path == target && entry.digest == digest)
        {
            return Ok(Arc::clone(&entry.catalog));
        }
    }
    let text = std::str::from_utf8(&raw).map_err(|_| CatalogError::new("invalid-json"))?;
    let value = json::parse(text)?;
    let catalog = Arc::new(model::parse_catalog(&value)?);
    {
        let mut entries = cache();
        if let Some(entry) = entries.iter_mut().find(|entry| entry.path == target) {
            // CPython dict와 같이 기존 키의 위치는 그대로 두고 값만 바꾼다.
            entry.digest = digest;
            entry.catalog = Arc::clone(&catalog);
        } else {
            entries.push(CacheEntry {
                path: target,
                digest,
                catalog: Arc::clone(&catalog),
            });
        }
        while entries.len() > 8 {
            entries.remove(0);
        }
    }
    Ok(catalog)
}

/// 원본 `load()`의 기본 경로 호출.
pub fn load_default() -> Result<Arc<Catalog>, CatalogError> {
    load(None)
}

/// `Option` 없이 명시 경로를 읽는 편의 함수.
pub fn load_path(path: impl AsRef<Path>) -> Result<Arc<Catalog>, CatalogError> {
    load(Some(path.as_ref()))
}

pub fn clear_cache() {
    cache().clear();
}

/// 검증된 IWM+광역 11+등록 업종 ETF 목록. 순서와 중복 없음.
pub fn watch_symbols(catalog: Option<&Catalog>) -> Result<Vec<String>, CatalogError> {
    let owned: Arc<Catalog>;
    let catalog: &Catalog = match catalog {
        Some(value) => value,
        None => {
            owned = load(None)?;
            owned.as_ref()
        }
    };
    let mut symbols = Vec::new();
    symbols.push(catalog.benchmark.clone());
    for node in catalog.sector_nodes() {
        if let Some(symbol) = &node.etf_symbol {
            symbols.push(symbol.clone());
        }
    }
    for node in catalog.etf_nodes() {
        if let Some(symbol) = &node.etf_symbol {
            symbols.push(symbol.clone());
        }
    }
    let unique: HashSet<&str> = symbols.iter().map(String::as_str).collect();
    if unique.len() != symbols.len() {
        return Err(CatalogError::new("duplicate-watch-symbol"));
    }
    Ok(symbols)
}

/// v2에서 기존 `/api/sector-screener` 형식으로 투영한다.
///
/// 광역 11개와 비어 있지 않은 주식 그룹만 내보내며 업종 ETF는 12번째 줄이나
/// 그룹의 주식으로 넣지 않는다. v1 응답의 코드·순서·그룹 이름을 유지한다.
pub fn v1_sectors(catalog: Option<&Catalog>) -> Result<Vec<V1Sector>, CatalogError> {
    let owned: Arc<Catalog>;
    let catalog: &Catalog = match catalog {
        Some(value) => value,
        None => {
            owned = load(None)?;
            owned.as_ref()
        }
    };
    let mut result = Vec::new();
    for sector in catalog.sector_nodes() {
        let symbol = sector
            .etf_symbol
            .clone()
            .ok_or_else(|| CatalogError::new("missing-sector-etf"))?;
        let mut groups: Vec<Group> = Vec::new();
        let mut assets: Vec<Asset> = Vec::new();
        for child in catalog.children(&sector.id) {
            let members = catalog.members(&child.id);
            if members.is_empty() {
                continue;
            }
            groups.push(Group {
                name: child.name.clone(),
                symbols: members.iter().map(|item| item.symbol.clone()).collect(),
            });
            assets.extend(members.into_iter().map(|item| Asset {
                symbol: item.symbol.clone(),
                name: item.name.clone(),
                kind: "stock".to_string(),
                group: child.name.clone(),
            }));
        }
        result.push(V1Sector {
            symbol,
            name: sector.name.clone(),
            groups,
            assets,
        });
    }
    Ok(result)
}

/// 테스트에서 임의 경로의 원본 바이트 SHA를 확인할 때 쓴다.
#[cfg(test)]
pub(crate) fn file_sha256(path: &Path) -> Result<String, CatalogError> {
    let bytes = std::fs::read(path).map_err(|_| CatalogError::new("catalog-unavailable"))?;
    Ok(model::sha256_hex(&bytes))
}
