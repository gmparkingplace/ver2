//! 미국 섹터·업종 탐색 카탈로그 v2의 단일 검증 원본을 옮긴 순수 Rust 라이브러리.
//!
//! 원본 `scripts/sector_catalog.py`처럼 목록·서버 허용 목록·수집 대상의 근거만
//! 만들고 가격·차트·엔진·파일 쓰기를 다루지 않는다. 잘못된 카탈로그는 정상 0개로
//! 축소하지 않고 [`CatalogError`]로 거절한다.
//!
//! 공개 경로는 원본과 같다.
//!
//! - [`load`]·[`load_default`]·[`load_path`]·[`clear_cache`]
//! - [`watch_symbols`]·[`v1_sectors`]·[`v1_sectors_json`]
//! - [`Catalog`]의 `node`, `sector_nodes`, `industry_nodes`, `children`, `members`,
//!   `member_symbols`, `member_count`, `assets`, `groups`, `etf_nodes`
//! - [`catalog_payload`] (탐색 목록 응답의 카탈로그 부분만 투영)
//!
//! 고정 프로젝트 카탈로그 외의 개인 저장소·설정·네트워크·설치 경로를 읽지 않는다.
//! 파일은 호출자가 넘긴 경로 또는 [`default_catalog_path`]만 읽는다.

#![forbid(unsafe_code)]

mod casefold;
mod catalog;
mod json;
mod model;
mod payload;
mod validate;

pub use catalog::{
    clear_cache, default_catalog_path, load, load_default, load_path, v1_sectors, watch_symbols,
};
pub use model::{Asset, Catalog, Group, Membership, Node, NodeKind};
pub use payload::{
    catalog_payload, v1_sectors_json, CatalogNodeSummary, CatalogPayload, IdentitySource, V1Sector,
};

/// 검증되지 않은 카탈로그. `reason`은 공개 가능한 짧은 코드다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogError {
    reason: String,
}

impl CatalogError {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }

    /// 원본 `CatalogError.reason`과 같은 짧은 코드.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.reason)
    }
}

impl std::error::Error for CatalogError {}

/// 필드 이름으로 `invalid-<field>` 이유를 만든다.
pub(crate) fn invalid(field: &str) -> CatalogError {
    CatalogError::new(format!("invalid-{field}"))
}

pub const SCHEMA_VERSION: i64 = 2;
pub const BENCHMARK: &str = "IWM";
pub const MAX_FILE: usize = 256 * 1024;
pub const MAX_NODES: usize = 128;
pub const MAX_ALIASES: usize = 20;
pub const MAX_GROUPS_PER_SECTOR: usize = 20;
pub const MAX_MEMBERS_PER_NODE: usize = 200;
pub const MAX_MEMBERS_PER_SECTOR: usize = 200;
pub const MAX_MEMBERSHIPS: usize = 1000;
pub const MAX_TEXT: usize = 100;
pub const MAX_SOURCE: usize = 500;

/// 기존 `config/sector-catalog.json`의 광역 11개 코드·순서·한글명.
pub const SECTORS: [(&str, &str); 11] = [
    ("XLK", "기술"),
    ("XLF", "금융"),
    ("XLV", "헬스케어"),
    ("XLY", "경기소비재"),
    ("XLP", "필수소비재"),
    ("XLE", "에너지"),
    ("XLI", "산업재"),
    ("XLB", "소재"),
    ("XLRE", "부동산"),
    ("XLU", "유틸리티"),
    ("XLC", "커뮤니케이션"),
];

/// 광역 섹터의 고정 노드 식별자. `SECTORS`와 같은 순서다.
pub const SECTOR_IDS: [&str; 11] = [
    "sector-xlk",
    "sector-xlf",
    "sector-xlv",
    "sector-xly",
    "sector-xlp",
    "sector-xle",
    "sector-xli",
    "sector-xlb",
    "sector-xlre",
    "sector-xlu",
    "sector-xlc",
];

#[cfg(test)]
mod tests;
