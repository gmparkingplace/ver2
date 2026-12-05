//! 카탈로그를 소비하는 목록 응답의 카탈로그 부분만 투영한다.
//!
//! `scripts/sector_explorer.py`의 `catalog_payload`와 `scripts/sector_screener.py`가
//! 쓰는 v1 목록 형식 중 카탈로그에서 결정되는 필드만 다룬다. 저장 자료·엔진·
//! 시각·HTTP 상태는 이 라이브러리의 범위가 아니다.

use crate::json::Out;
use crate::model::{sorted_nodes, Asset, Catalog, Group, Node, NodeKind};
use crate::CatalogError;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentitySource {
    pub url: String,
    pub checked_on: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogNodeSummary {
    pub id: String,
    pub kind: NodeKind,
    pub parent_id: Option<String>,
    pub name: String,
    pub etf_symbol: Option<String>,
    pub aliases: Vec<String>,
    pub member_count: usize,
    pub order: i64,
    pub parent_relation: Option<String>,
    pub identity_source: Option<IdentitySource>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogPayload {
    pub schema: String,
    pub mode: String,
    pub catalog_revision: String,
    pub benchmark_symbol: String,
    pub nodes: Vec<CatalogNodeSummary>,
}

/// v2에서 기존 `/api/sector-screener` 형식으로 투영한 한 줄.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V1Sector {
    pub symbol: String,
    pub name: String,
    pub groups: Vec<Group>,
    pub assets: Vec<Asset>,
}

/// `sector-explorer-v2` 카탈로그 목록 응답.
pub fn catalog_payload(catalog: Option<&Catalog>) -> Result<CatalogPayload, CatalogError> {
    let owned: Arc<Catalog>;
    let catalog: &Catalog = match catalog {
        Some(value) => value,
        None => {
            owned = crate::load(None)?;
            owned.as_ref()
        }
    };
    let nodes = sorted_nodes(catalog)
        .into_iter()
        .map(|node| summary(catalog, node))
        .collect();
    Ok(CatalogPayload {
        schema: "sector-explorer-v2".to_string(),
        mode: "catalog".to_string(),
        catalog_revision: catalog.revision.clone(),
        benchmark_symbol: catalog.benchmark.clone(),
        nodes,
    })
}

fn summary(catalog: &Catalog, node: &Node) -> CatalogNodeSummary {
    CatalogNodeSummary {
        id: node.id.clone(),
        kind: node.kind,
        parent_id: node.parent_id.clone(),
        name: node.name.clone(),
        etf_symbol: node.etf_symbol.clone(),
        aliases: node.aliases.clone(),
        member_count: catalog.member_count(&node.id),
        order: node.order,
        parent_relation: node.parent_relation.clone(),
        identity_source: match (&node.identity_url, &node.identity_checked_on) {
            (Some(url), Some(checked_on)) => Some(IdentitySource {
                url: url.clone(),
                checked_on: checked_on.clone(),
            }),
            _ => None,
        },
    }
}

impl CatalogPayload {
    /// CPython `json.dumps(payload, ensure_ascii=False)`와 같은 본문.
    pub fn to_json(&self) -> String {
        let nodes = self.nodes.iter().map(CatalogNodeSummary::to_out).collect();
        Out::object(vec![
            ("schema", Out::text(self.schema.as_str())),
            ("mode", Out::text(self.mode.as_str())),
            ("catalogRevision", Out::text(self.catalog_revision.as_str())),
            ("benchmarkSymbol", Out::text(self.benchmark_symbol.as_str())),
            ("nodes", Out::array(nodes)),
        ])
        .to_body()
    }
}

impl CatalogNodeSummary {
    fn to_out(&self) -> Out {
        let mut fields = vec![
            ("id", Out::text(self.id.as_str())),
            ("kind", Out::text(self.kind.as_str())),
            (
                "parentId",
                self.parent_id
                    .as_ref()
                    .map_or(Out::Null, |value| Out::text(value.as_str())),
            ),
            ("name", Out::text(self.name.as_str())),
            (
                "etfSymbol",
                self.etf_symbol
                    .as_ref()
                    .map_or(Out::Null, |value| Out::text(value.as_str())),
            ),
            (
                "aliases",
                Out::array(
                    self.aliases
                        .iter()
                        .map(|value| Out::text(value.as_str()))
                        .collect(),
                ),
            ),
            ("memberCount", Out::Int(self.member_count as i64)),
            ("order", Out::Int(self.order)),
        ];
        if let Some(relation) = &self.parent_relation {
            fields.push(("parentRelation", Out::text(relation.as_str())));
        }
        if let Some(identity) = &self.identity_source {
            fields.push((
                "identitySource",
                Out::object(vec![
                    ("url", Out::text(identity.url.as_str())),
                    ("checkedOn", Out::text(identity.checked_on.as_str())),
                ]),
            ));
        }
        Out::object(fields)
    }
}

impl V1Sector {
    fn to_out(&self) -> Out {
        Out::object(vec![
            ("symbol", Out::text(self.symbol.as_str())),
            ("name", Out::text(self.name.as_str())),
            (
                "groups",
                Out::array(self.groups.iter().map(Group::to_out).collect()),
            ),
            (
                "assets",
                Out::array(self.assets.iter().map(Asset::to_out).collect()),
            ),
        ])
    }
}

impl Group {
    fn to_out(&self) -> Out {
        Out::object(vec![
            ("name", Out::text(self.name.as_str())),
            (
                "symbols",
                Out::array(
                    self.symbols
                        .iter()
                        .map(|value| Out::text(value.as_str()))
                        .collect(),
                ),
            ),
        ])
    }
}

impl Asset {
    fn to_out(&self) -> Out {
        Out::object(vec![
            ("symbol", Out::text(self.symbol.as_str())),
            ("name", Out::text(self.name.as_str())),
            ("kind", Out::text(self.kind.as_str())),
            ("group", Out::text(self.group.as_str())),
        ])
    }
}

/// v1 목록 전체의 CPython `json.dumps(..., ensure_ascii=False)` 본문.
pub fn v1_sectors_json(sectors: &[V1Sector]) -> String {
    Out::array(sectors.iter().map(V1Sector::to_out).collect()).to_body()
}
