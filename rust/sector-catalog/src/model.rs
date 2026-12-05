//! 원본 `Node`, `Membership`, `Catalog`와 검증 순서.

use crate::json::{self, Json};
use crate::validate::{aliases, date, optional_text, symbol, text, url};
use crate::{
    CatalogError, BENCHMARK, MAX_GROUPS_PER_SECTOR, MAX_MEMBERSHIPS, MAX_MEMBERS_PER_NODE,
    MAX_MEMBERS_PER_SECTOR, MAX_NODES, SCHEMA_VERSION, SECTORS,
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

/// 노드 종류. 원본의 `kind` 문자열과 같다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Sector,
    Industry,
}

impl NodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            NodeKind::Sector => "sector",
            NodeKind::Industry => "industry",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "sector" => Some(NodeKind::Sector),
            "industry" => Some(NodeKind::Industry),
            _ => None,
        }
    }
}

impl std::fmt::Display for NodeKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub parent_id: Option<String>,
    pub name: String,
    pub etf_symbol: Option<String>,
    pub aliases: Vec<String>,
    pub order: i64,
    pub parent_relation: Option<String>,
    pub identity_url: Option<String>,
    pub identity_checked_on: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Membership {
    pub node_id: String,
    pub symbol: String,
    pub name: String,
    pub relation: String,
    pub source_url: String,
    pub verified_on: Option<String>,
    pub review_note: Option<String>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub symbol: String,
    pub name: String,
    pub kind: String,
    pub group: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub symbols: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    pub revision: String,
    pub digest: String,
    pub benchmark: String,
    pub nodes: Vec<Node>,
    pub memberships: Vec<Membership>,
}

impl Catalog {
    pub fn node(&self, node_id: &str) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == node_id)
    }

    pub fn sector_nodes(&self) -> Vec<&Node> {
        let mut nodes: Vec<&Node> = self
            .nodes
            .iter()
            .filter(|node| node.kind == NodeKind::Sector)
            .collect();
        nodes.sort_by_key(|node| node.order);
        nodes
    }

    pub fn industry_nodes(&self) -> Vec<&Node> {
        let mut nodes: Vec<&Node> = self
            .nodes
            .iter()
            .filter(|node| node.kind == NodeKind::Industry)
            .collect();
        nodes.sort_by_key(|node| node.order);
        nodes
    }

    pub fn children(&self, node_id: &str) -> Vec<&Node> {
        let mut nodes: Vec<&Node> = self
            .nodes
            .iter()
            .filter(|node| {
                node.kind == NodeKind::Industry && node.parent_id.as_deref() == Some(node_id)
            })
            .collect();
        nodes.sort_by_key(|node| node.order);
        nodes
    }

    pub fn members(&self, node_id: &str) -> Vec<&Membership> {
        self.memberships
            .iter()
            .filter(|item| item.node_id == node_id)
            .collect()
    }

    /// 업종은 직접 연결, 광역은 하위 업종을 합친 뒤 코드로 중복 제거한다.
    pub fn member_symbols(&self, node_id: &str) -> Vec<String> {
        let Some(node) = self.node(node_id) else {
            return Vec::new();
        };
        if node.kind == NodeKind::Industry {
            return self
                .members(node_id)
                .into_iter()
                .map(|item| item.symbol.clone())
                .collect();
        }
        let mut seen = HashSet::new();
        let mut symbols = Vec::new();
        for child in self.children(node_id) {
            for item in self.members(&child.id) {
                if seen.insert(item.symbol.clone()) {
                    symbols.push(item.symbol.clone());
                }
            }
        }
        symbols
    }

    pub fn member_count(&self, node_id: &str) -> usize {
        self.member_symbols(node_id).len()
    }

    /// 그룹 이름을 포함한 등록 종목. 광역은 하위 업종 순서를 보존한다.
    pub fn assets(&self, node_id: &str) -> Vec<Asset> {
        let Some(node) = self.node(node_id) else {
            return Vec::new();
        };
        if node.kind == NodeKind::Industry {
            return self
                .members(node_id)
                .into_iter()
                .map(|item| Asset {
                    symbol: item.symbol.clone(),
                    name: item.name.clone(),
                    kind: "stock".to_string(),
                    group: node.name.clone(),
                })
                .collect();
        }
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for child in self.children(node_id) {
            for item in self.members(&child.id) {
                if seen.insert(item.symbol.clone()) {
                    result.push(Asset {
                        symbol: item.symbol.clone(),
                        name: item.name.clone(),
                        kind: "stock".to_string(),
                        group: child.name.clone(),
                    });
                }
            }
        }
        result
    }

    /// 엔진 bundle에 보낼 비어 있지 않은 그룹만 만든다.
    pub fn groups(&self, node_id: &str) -> Vec<Group> {
        let Some(node) = self.node(node_id) else {
            return Vec::new();
        };
        if node.kind == NodeKind::Industry {
            let symbols: Vec<String> = self
                .members(node_id)
                .into_iter()
                .map(|item| item.symbol.clone())
                .collect();
            if symbols.is_empty() {
                return Vec::new();
            }
            return vec![Group {
                name: node.name.clone(),
                symbols,
            }];
        }
        let mut result = Vec::new();
        for child in self.children(node_id) {
            let symbols: Vec<String> = self
                .members(&child.id)
                .into_iter()
                .map(|item| item.symbol.clone())
                .collect();
            if !symbols.is_empty() {
                result.push(Group {
                    name: child.name.clone(),
                    symbols,
                });
            }
        }
        result
    }

    pub fn etf_nodes(&self) -> Vec<&Node> {
        self.industry_nodes()
            .into_iter()
            .filter(|node| node.etf_symbol.is_some())
            .collect()
    }
}

/// 검증된 JSON 객체에서 카탈로그를 만든다.
pub(crate) fn parse_catalog(value: &Json) -> Result<Catalog, CatalogError> {
    let map = value
        .as_object()
        .ok_or_else(|| CatalogError::new("invalid-catalog"))?;
    let allowed = [
        "schemaVersion",
        "catalogRevision",
        "benchmarkSymbol",
        "updatedAt",
        "nodes",
        "memberships",
    ];
    if map.keys().any(|key| !allowed.contains(&key.as_str()))
        || ["schemaVersion", "benchmarkSymbol", "nodes", "memberships"]
            .iter()
            .any(|key| !map.contains_key(*key))
    {
        return Err(CatalogError::new("invalid-catalog-fields"));
    }
    let schema = map
        .get("schemaVersion")
        .ok_or_else(|| CatalogError::new("invalid-catalog-fields"))?;
    if !schema.equals_number(SCHEMA_VERSION as f64) {
        return Err(CatalogError::new("unsupported-schema-version"));
    }
    if map.get("benchmarkSymbol").and_then(Json::as_str) != Some(BENCHMARK) {
        return Err(CatalogError::new("invalid-benchmark"));
    }
    let label = match map.get("catalogRevision") {
        None | Some(Json::Null) => None,
        Some(value) => Some(text(Some(value), "catalog-revision", 80)?),
    };
    match map.get("updatedAt") {
        None | Some(Json::Null) => {}
        Some(value) => {
            date(Some(value), "updated-at")?;
        }
    }

    let raw_nodes = map
        .get("nodes")
        .and_then(Json::as_array)
        .ok_or_else(|| CatalogError::new("invalid-nodes"))?;
    if !(11..=MAX_NODES).contains(&raw_nodes.len()) {
        return Err(CatalogError::new("invalid-nodes"));
    }
    let mut nodes = Vec::with_capacity(raw_nodes.len());
    for raw in raw_nodes {
        nodes.push(parse_node(raw)?);
    }
    let ids: HashSet<&str> = nodes.iter().map(|node| node.id.as_str()).collect();
    if ids.len() != nodes.len() {
        return Err(CatalogError::new("duplicate-node-id"));
    }
    let orders: HashSet<i64> = nodes.iter().map(|node| node.order).collect();
    if orders.len() != nodes.len() {
        return Err(CatalogError::new("duplicate-node-order"));
    }

    let sectors: Vec<&Node> = nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Sector)
        .collect();
    let industries: Vec<&Node> = nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Industry)
        .collect();
    let mut sorted_sectors = sectors.clone();
    sorted_sectors.sort_by_key(|node| node.order);
    let expected_symbols: Vec<&str> = SECTORS.iter().map(|(symbol, _)| *symbol).collect();
    let actual_symbols: Vec<&str> = sorted_sectors
        .iter()
        .map(|node| node.etf_symbol.as_deref().unwrap_or(""))
        .collect();
    if sectors.len() != 11 || actual_symbols != expected_symbols {
        return Err(CatalogError::new("invalid-sector-set"));
    }
    for (node, (symbol, name)) in sorted_sectors.iter().zip(SECTORS.iter()) {
        let expected_id = format!("sector-{}", symbol.to_ascii_lowercase());
        if node.id != expected_id
            || node.etf_symbol.as_deref() != Some(*symbol)
            || node.name != *name
        {
            return Err(CatalogError::new("invalid-sector"));
        }
    }

    let sector_ids: HashSet<&str> = sectors.iter().map(|node| node.id.as_str()).collect();
    for node in &industries {
        match node.parent_id.as_deref() {
            Some(parent) if sector_ids.contains(parent) => {}
            _ => return Err(CatalogError::new("missing-industry-parent")),
        }
        if !node.id.starts_with("industry-") {
            return Err(CatalogError::new("invalid-industry-id"));
        }
    }
    let mut group_counts: HashMap<&str, usize> = HashMap::new();
    for node in &industries {
        let parent = node.parent_id.as_deref().unwrap_or("");
        let count = group_counts.entry(parent).or_insert(0);
        *count += 1;
    }
    if group_counts
        .values()
        .any(|count| *count > MAX_GROUPS_PER_SECTOR)
    {
        return Err(CatalogError::new("too-many-industries"));
    }
    let etf_symbols: Vec<&str> = nodes
        .iter()
        .filter_map(|node| node.etf_symbol.as_deref())
        .collect();
    if etf_symbols.iter().collect::<HashSet<_>>().len() != etf_symbols.len() {
        return Err(CatalogError::new("duplicate-etf-symbol"));
    }

    let raw_memberships = map
        .get("memberships")
        .and_then(Json::as_array)
        .ok_or_else(|| CatalogError::new("invalid-memberships"))?;
    if raw_memberships.len() > MAX_MEMBERSHIPS {
        return Err(CatalogError::new("invalid-memberships"));
    }
    let node_by_id: HashMap<&str, &Node> =
        nodes.iter().map(|node| (node.id.as_str(), node)).collect();
    let etf_set: HashSet<&str> = etf_symbols.into_iter().collect();
    let mut memberships = Vec::with_capacity(raw_memberships.len());
    for raw in raw_memberships {
        memberships.push(parse_membership(raw, &node_by_id, &etf_set)?);
    }
    let pairs: HashSet<(&str, &str)> = memberships
        .iter()
        .map(|item| (item.node_id.as_str(), item.symbol.as_str()))
        .collect();
    if pairs.len() != memberships.len() {
        return Err(CatalogError::new("duplicate-member"));
    }

    let mut by_node: HashMap<&str, usize> = HashMap::new();
    let mut by_sector: HashMap<&str, HashSet<&str>> = HashMap::new();
    for item in &memberships {
        let count = by_node.entry(item.node_id.as_str()).or_insert(0);
        *count += 1;
        let parent = node_by_id
            .get(item.node_id.as_str())
            .and_then(|node| node.parent_id.as_deref())
            .ok_or_else(|| CatalogError::new("missing-industry-parent"))?;
        by_sector
            .entry(parent)
            .or_default()
            .insert(item.symbol.as_str());
    }
    if by_node.values().any(|count| *count > MAX_MEMBERS_PER_NODE) {
        return Err(CatalogError::new("too-many-members"));
    }
    if by_sector
        .values()
        .any(|symbols| symbols.len() > MAX_MEMBERS_PER_SECTOR)
    {
        return Err(CatalogError::new("too-many-sector-members"));
    }
    let mut sector_member_nodes: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    for item in &memberships {
        let parent = node_by_id
            .get(item.node_id.as_str())
            .and_then(|node| node.parent_id.as_deref())
            .ok_or_else(|| CatalogError::new("missing-industry-parent"))?;
        let seen = sector_member_nodes.entry(parent).or_default();
        if let Some(existing) = seen.get(item.symbol.as_str()) {
            if *existing != item.node_id.as_str() {
                return Err(CatalogError::new("duplicate-member-in-sector"));
            }
        }
        seen.insert(item.symbol.as_str(), item.node_id.as_str());
    }

    let core = value
        .without_key("catalogRevision")
        .ok_or_else(|| CatalogError::new("invalid-catalog"))?;
    let canonical = json::canonical(&core)?;
    let digest = sha256_hex(canonical.as_bytes());
    let revision = match label {
        Some(label) => format!("{label}.{}", &digest[..8]),
        None => format!("catalog-{}", &digest[..12]),
    };
    Ok(Catalog {
        revision,
        digest,
        benchmark: BENCHMARK.to_string(),
        nodes,
        memberships,
    })
}

enum RawParent {
    Missing,
    Text(String),
    Other,
}

fn parse_node(raw: &Json) -> Result<Node, CatalogError> {
    let map = raw
        .as_object()
        .ok_or_else(|| CatalogError::new("invalid-node"))?;
    let allowed = [
        "id",
        "kind",
        "parentId",
        "name",
        "etfSymbol",
        "aliases",
        "order",
        "parentRelation",
        "identitySource",
    ];
    if map.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(CatalogError::new("invalid-node-field"));
    }
    let id = text(map.get("id"), "node-id", 80)?;
    if !valid_node_id(&id) {
        return Err(CatalogError::new("invalid-node-id"));
    }
    let kind = map
        .get("kind")
        .and_then(Json::as_str)
        .and_then(NodeKind::parse)
        .ok_or_else(|| CatalogError::new("invalid-node-kind"))?;
    let name = text(map.get("name"), "node-name", 100)?;
    let aliases = aliases(map.get("aliases"))?;
    let order = map
        .get("order")
        .and_then(Json::as_i64)
        .ok_or_else(|| CatalogError::new("invalid-node-order"))?;
    if !(1..=999).contains(&order) {
        return Err(CatalogError::new("invalid-node-order"));
    }
    let etf_symbol = match map.get("etfSymbol") {
        None | Some(Json::Null) => None,
        Some(value) => {
            let symbol = symbol(Some(value), "etf-symbol")?;
            if symbol == BENCHMARK {
                return Err(CatalogError::new("benchmark-not-a-sector-etf"));
            }
            Some(symbol)
        }
    };
    let parent_id = match map.get("parentId") {
        None | Some(Json::Null) => RawParent::Missing,
        Some(Json::String(value)) => RawParent::Text(value.clone()),
        Some(_) => RawParent::Other,
    };
    let parent_relation_present = match map.get("parentRelation") {
        None | Some(Json::Null) => None,
        Some(value) => Some(value),
    };
    let identity = match map.get("identitySource") {
        None | Some(Json::Null) => None,
        Some(Json::Object(identity)) => {
            if identity.len() != 2
                || !identity.contains_key("url")
                || !identity.contains_key("checkedOn")
            {
                return Err(CatalogError::new("invalid-identity-source"));
            }
            let url = url(identity.get("url"), "identity-source")?;
            let checked = date(identity.get("checkedOn"), "identity-checked-on")?;
            Some((url, checked))
        }
        Some(_) => return Err(CatalogError::new("invalid-identity-source")),
    };
    match kind {
        NodeKind::Sector => {
            if !matches!(parent_id, RawParent::Missing)
                || parent_relation_present.is_some()
                || identity.is_some()
            {
                return Err(CatalogError::new("invalid-sector-node"));
            }
            if etf_symbol.is_none() {
                return Err(CatalogError::new("missing-sector-etf"));
            }
        }
        NodeKind::Industry => {
            if !matches!(parent_id, RawParent::Text(_)) {
                return Err(CatalogError::new("missing-industry-parent"));
            }
            if parent_relation_present.and_then(Json::as_str) != Some("editorial-navigation") {
                return Err(CatalogError::new("invalid-parent-relation"));
            }
            if etf_symbol.is_some() && identity.is_none() {
                return Err(CatalogError::new("missing-etf-identity"));
            }
            if etf_symbol.is_none() && identity.is_some() {
                return Err(CatalogError::new("unexpected-etf-identity"));
            }
        }
    }
    let (identity_url, identity_checked_on) = match identity {
        Some((url, checked)) => (Some(url), Some(checked)),
        None => (None, None),
    };
    let parent_id = match parent_id {
        RawParent::Text(value) if kind == NodeKind::Industry => Some(value),
        _ => None,
    };
    Ok(Node {
        id,
        kind,
        parent_id,
        name,
        etf_symbol,
        aliases,
        order,
        parent_relation: if kind == NodeKind::Industry {
            Some("editorial-navigation".to_string())
        } else {
            None
        },
        identity_url,
        identity_checked_on,
    })
}

fn parse_membership(
    raw: &Json,
    node_by_id: &HashMap<&str, &Node>,
    etf_symbols: &HashSet<&str>,
) -> Result<Membership, CatalogError> {
    let map = raw
        .as_object()
        .ok_or_else(|| CatalogError::new("invalid-membership"))?;
    let allowed = [
        "nodeId",
        "symbol",
        "name",
        "relation",
        "sourceUrl",
        "verifiedOn",
        "reviewNote",
        "validFrom",
        "validTo",
    ];
    if map.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(CatalogError::new("invalid-membership-field"));
    }
    let node_id = text(map.get("nodeId"), "membership-node", 80)?;
    let node = node_by_id
        .get(node_id.as_str())
        .ok_or_else(|| CatalogError::new("membership-node-not-industry"))?;
    if node.kind != NodeKind::Industry {
        return Err(CatalogError::new("membership-node-not-industry"));
    }
    let symbol = symbol(map.get("symbol"), "symbol")?;
    if symbol == BENCHMARK || etf_symbols.contains(symbol.as_str()) {
        return Err(CatalogError::new("etf-cannot-be-member"));
    }
    let name = text(map.get("name"), "member-name", 200)?;
    if map.get("relation").and_then(Json::as_str) != Some("editorial-sample") {
        return Err(CatalogError::new("invalid-relation"));
    }
    let source_url = url(map.get("sourceUrl"), "source-url")?;
    let verified_on = match map.get("verifiedOn") {
        None => return Err(CatalogError::new("missing-verified-on")),
        Some(Json::Null) => None,
        Some(value) => Some(date(Some(value), "verified-on")?),
    };
    let review_note = optional_text(map.get("reviewNote"), "review-note", 200)?;
    if verified_on.is_none() && review_note.is_none() {
        return Err(CatalogError::new("unverified-member-needs-note"));
    }
    let valid_from = match map.get("validFrom") {
        None | Some(Json::Null) => None,
        Some(value) => Some(date(Some(value), "valid-from")?),
    };
    let valid_to = match map.get("validTo") {
        None | Some(Json::Null) => None,
        Some(value) => Some(date(Some(value), "valid-to")?),
    };
    if let (Some(from), Some(to)) = (&valid_from, &valid_to) {
        if from > to {
            return Err(CatalogError::new("invalid-validity-range"));
        }
    }
    Ok(Membership {
        node_id,
        symbol,
        name,
        relation: "editorial-sample".to_string(),
        source_url,
        verified_on,
        review_note,
        valid_from,
        valid_to,
    })
}

fn valid_node_id(value: &str) -> bool {
    let rest = if let Some(rest) = value.strip_prefix("sector-") {
        rest
    } else if let Some(rest) = value.strip_prefix("industry-") {
        rest
    } else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    let mut after_separator = false;
    for ch in rest.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            after_separator = false;
        } else if ch == '-' {
            if after_separator {
                return false;
            }
            after_separator = true;
        } else {
            return false;
        }
    }
    !after_separator
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

/// 테스트와 목록 투영에서 같은 정렬 규칙을 쓰기 위한 노드 요약 정렬.
pub(crate) fn sorted_nodes(catalog: &Catalog) -> Vec<&Node> {
    let mut nodes: Vec<&Node> = catalog.nodes.iter().collect();
    nodes.sort_by_key(|node| node.order);
    nodes
}
