//! 실제 공개 카탈로그 전체 필드·해시·순서를 두 원본 기록과 대조한다.

use super::{array_at, bool_at, fixture, int_at, object_at, string_field, strings, text_at};
use crate::json;
use crate::model::NodeKind;
use crate::{Asset, Catalog, Group};
use std::fs;

#[test]
fn actual_catalog_matches_two_independent_original_runs() {
    let root = fixture("original-contract.json");
    let record = root.get("record").expect("record");
    assert_eq!(int_at(record, "runs"), 2);
    assert!(bool_at(record, "independent_processes"));

    let path = crate::default_catalog_path();
    let source = fs::read(&path).expect("실제 카탈로그 읽기");
    let source_sha = crate::catalog::file_sha256(&path).expect("카탈로그 해시");
    assert_eq!(source_sha, text_at(record, "source_sha256"));
    let root_dir = path
        .parent()
        .and_then(std::path::Path::parent)
        .expect("저장소 루트");
    assert_eq!(
        crate::catalog::file_sha256(&root_dir.join("scripts/sector_catalog.py"))
            .expect("원본 모듈 해시"),
        text_at(record, "original_sha256")
    );
    assert_eq!(
        source.len() as i64,
        fs::metadata(&path).expect("메타데이터").len() as i64
    );

    let constants = root.get("constants").expect("constants");
    assert_eq!(int_at(constants, "schema_version"), crate::SCHEMA_VERSION);
    assert_eq!(text_at(constants, "benchmark"), crate::BENCHMARK);
    assert_eq!(int_at(constants, "max_file"), crate::MAX_FILE as i64);
    assert_eq!(int_at(constants, "max_nodes"), crate::MAX_NODES as i64);
    assert_eq!(int_at(constants, "max_aliases"), crate::MAX_ALIASES as i64);
    assert_eq!(
        int_at(constants, "max_groups_per_sector"),
        crate::MAX_GROUPS_PER_SECTOR as i64
    );
    assert_eq!(
        int_at(constants, "max_members_per_node"),
        crate::MAX_MEMBERS_PER_NODE as i64
    );
    assert_eq!(
        int_at(constants, "max_members_per_sector"),
        crate::MAX_MEMBERS_PER_SECTOR as i64
    );
    assert_eq!(
        int_at(constants, "max_memberships"),
        crate::MAX_MEMBERSHIPS as i64
    );
    assert_eq!(int_at(constants, "max_text"), crate::MAX_TEXT as i64);
    assert_eq!(int_at(constants, "max_source"), crate::MAX_SOURCE as i64);
    let sectors: Vec<(String, String)> = array_at(constants, "sectors")
        .iter()
        .map(|item| {
            let pair = item.as_array().expect("섹터 쌍");
            (
                pair[0].as_str().expect("코드").to_string(),
                pair[1].as_str().expect("이름").to_string(),
            )
        })
        .collect();
    let expected_sectors: Vec<(String, String)> = crate::SECTORS
        .iter()
        .map(|(symbol, name)| ((*symbol).to_string(), (*name).to_string()))
        .collect();
    assert_eq!(sectors, expected_sectors);
    let sector_ids: Vec<String> = crate::SECTOR_IDS
        .iter()
        .map(|id| (*id).to_string())
        .collect();
    assert_eq!(
        strings(constants.get("sector_ids").expect("sector_ids")),
        sector_ids
    );

    crate::clear_cache();
    let catalog = crate::load(Some(&path)).expect("실제 카탈로그 검증");
    let expected = root.get("catalog").expect("catalog");
    assert_eq!(catalog.revision, text_at(expected, "revision"));
    assert_eq!(catalog.digest, text_at(expected, "digest"));
    assert_eq!(catalog.benchmark, text_at(expected, "benchmark"));

    let mut checks = 0usize;
    compare_nodes(&catalog, expected, &mut checks);
    compare_memberships(&catalog, expected, &mut checks);
    compare_node_lists(&catalog, expected, &mut checks);
    compare_node_methods(&catalog, expected, &mut checks);
    compare_watch(&catalog, expected, &mut checks);
    compare_v1(&catalog, expected, &mut checks);
    compare_payload(&catalog, expected, &mut checks);
    compare_canonical(
        &path,
        &source,
        expected_canonical(&root),
        &catalog,
        &mut checks,
    );
    compare_bodies(&catalog, root.get("bodies").expect("bodies"), &mut checks);
    assert!(
        checks >= 500,
        "실제 카탈로그 필드 대조가 부족하다: {checks}"
    );
    eprintln!("실제 카탈로그 원본 대조: {checks}개 필드/목록 값");
}

fn node_kind(value: &str) -> NodeKind {
    match value {
        "sector" => NodeKind::Sector,
        "industry" => NodeKind::Industry,
        other => panic!("알 수 없는 노드 종류 {other}"),
    }
}

fn compare_nodes(catalog: &Catalog, expected: &crate::json::Json, checks: &mut usize) {
    let nodes = array_at(expected, "nodes");
    assert_eq!(catalog.nodes.len(), nodes.len());
    for (actual, expected) in catalog.nodes.iter().zip(nodes.iter()) {
        assert_eq!(actual.id, text_at(expected, "id"));
        assert_eq!(actual.kind, node_kind(text_at(expected, "kind")));
        assert_eq!(actual.parent_id, string_field(expected, "parent_id"));
        assert_eq!(actual.name, text_at(expected, "name"));
        assert_eq!(actual.etf_symbol, string_field(expected, "etf_symbol"));
        assert_eq!(
            actual.aliases,
            strings(expected.get("aliases").expect("aliases"))
        );
        assert_eq!(actual.order, int_at(expected, "order"));
        assert_eq!(
            actual.parent_relation,
            string_field(expected, "parent_relation")
        );
        assert_eq!(actual.identity_url, string_field(expected, "identity_url"));
        assert_eq!(
            actual.identity_checked_on,
            string_field(expected, "identity_checked_on")
        );
        *checks += 10;
    }
}

fn compare_memberships(catalog: &Catalog, expected: &crate::json::Json, checks: &mut usize) {
    let memberships = array_at(expected, "memberships");
    assert_eq!(catalog.memberships.len(), memberships.len());
    for (actual, expected) in catalog.memberships.iter().zip(memberships.iter()) {
        assert_eq!(actual.node_id, text_at(expected, "node_id"));
        assert_eq!(actual.symbol, text_at(expected, "symbol"));
        assert_eq!(actual.name, text_at(expected, "name"));
        assert_eq!(actual.relation, text_at(expected, "relation"));
        assert_eq!(actual.source_url, text_at(expected, "source_url"));
        assert_eq!(actual.verified_on, string_field(expected, "verified_on"));
        assert_eq!(actual.review_note, string_field(expected, "review_note"));
        assert_eq!(actual.valid_from, string_field(expected, "valid_from"));
        assert_eq!(actual.valid_to, string_field(expected, "valid_to"));
        *checks += 9;
    }
}

fn compare_node_lists(catalog: &Catalog, expected: &crate::json::Json, checks: &mut usize) {
    assert_eq!(
        catalog
            .nodes
            .iter()
            .map(|node| node.id.clone())
            .collect::<Vec<_>>(),
        strings(expected.get("node_ids").expect("node_ids"))
    );
    assert_eq!(
        catalog
            .sector_nodes()
            .iter()
            .map(|node| node.id.clone())
            .collect::<Vec<_>>(),
        strings(expected.get("sector_nodes").expect("sector_nodes"))
    );
    assert_eq!(
        catalog
            .industry_nodes()
            .iter()
            .map(|node| node.id.clone())
            .collect::<Vec<_>>(),
        strings(expected.get("industry_nodes").expect("industry_nodes"))
    );
    assert_eq!(
        catalog
            .etf_nodes()
            .iter()
            .map(|node| node.id.clone())
            .collect::<Vec<_>>(),
        strings(expected.get("etf_nodes").expect("etf_nodes"))
    );
    *checks += 4;
}

fn compare_node_methods(catalog: &Catalog, expected: &crate::json::Json, checks: &mut usize) {
    let children = object_at(expected, "children");
    let members = object_at(expected, "members");
    let symbols = object_at(expected, "member_symbols");
    let counts = object_at(expected, "member_count");
    let assets = object_at(expected, "assets");
    let groups = object_at(expected, "groups");
    for node in &catalog.nodes {
        assert_eq!(
            catalog
                .children(&node.id)
                .iter()
                .map(|child| child.id.clone())
                .collect::<Vec<_>>(),
            strings(children.get(&node.id).expect("children")),
            "{}",
            node.id
        );
        assert_eq!(
            catalog
                .members(&node.id)
                .iter()
                .map(|member| member.symbol.clone())
                .collect::<Vec<_>>(),
            strings(members.get(&node.id).expect("members")),
            "{}",
            node.id
        );
        assert_eq!(
            catalog.member_symbols(&node.id),
            strings(symbols.get(&node.id).expect("member_symbols")),
            "{}",
            node.id
        );
        assert_eq!(
            catalog.member_count(&node.id) as i64,
            counts
                .get(&node.id)
                .and_then(crate::json::Json::as_i64)
                .expect("member_count"),
            "{}",
            node.id
        );
        assert_eq!(
            catalog.assets(&node.id),
            asset_list(assets.get(&node.id).expect("assets")),
            "{}",
            node.id
        );
        assert_eq!(
            catalog.groups(&node.id),
            group_list(groups.get(&node.id).expect("groups")),
            "{}",
            node.id
        );
        *checks += 6;
    }
}

fn asset_list(value: &crate::json::Json) -> Vec<Asset> {
    value
        .as_array()
        .expect("assets")
        .iter()
        .map(|item| Asset {
            symbol: text_at(item, "symbol").to_string(),
            name: text_at(item, "name").to_string(),
            kind: text_at(item, "kind").to_string(),
            group: text_at(item, "group").to_string(),
        })
        .collect()
}

fn group_list(value: &crate::json::Json) -> Vec<Group> {
    value
        .as_array()
        .expect("groups")
        .iter()
        .map(|item| Group {
            name: text_at(item, "name").to_string(),
            symbols: strings(item.get("symbols").expect("symbols")),
        })
        .collect()
}

fn compare_watch(catalog: &Catalog, expected: &crate::json::Json, checks: &mut usize) {
    let watch = crate::watch_symbols(Some(catalog)).expect("watch symbols");
    assert_eq!(
        watch,
        strings(expected.get("watch_symbols").expect("watch"))
    );
    assert_eq!(watch.len(), 13);
    assert_eq!(watch.first().map(String::as_str), Some("IWM"));
    assert_eq!(watch.last().map(String::as_str), Some("ITA"));
    *checks += 3;
}

fn compare_v1(catalog: &Catalog, expected: &crate::json::Json, checks: &mut usize) {
    let sectors = crate::v1_sectors(Some(catalog)).expect("v1 sectors");
    let expected = array_at(expected, "v1_sectors");
    assert_eq!(sectors.len(), 11);
    assert_eq!(sectors.len(), expected.len());
    for (actual, expected) in sectors.iter().zip(expected.iter()) {
        assert_eq!(actual.symbol, text_at(expected, "symbol"));
        assert_eq!(actual.name, text_at(expected, "name"));
        assert_eq!(
            actual.groups,
            group_list(expected.get("groups").expect("groups"))
        );
        assert_eq!(
            actual.assets,
            asset_list(expected.get("assets").expect("assets"))
        );
        *checks += 4;
    }
}

fn compare_payload(catalog: &Catalog, expected: &crate::json::Json, checks: &mut usize) {
    let actual = crate::catalog_payload(Some(catalog)).expect("catalog payload");
    let expected = expected.get("catalog_payload").expect("catalog_payload");
    assert_eq!(actual.schema, text_at(expected, "schema"));
    assert_eq!(actual.mode, text_at(expected, "mode"));
    assert_eq!(
        actual.catalog_revision,
        text_at(expected, "catalogRevision")
    );
    assert_eq!(
        actual.benchmark_symbol,
        text_at(expected, "benchmarkSymbol")
    );
    let nodes = array_at(expected, "nodes");
    assert_eq!(actual.nodes.len(), nodes.len());
    for (actual, expected) in actual.nodes.iter().zip(nodes.iter()) {
        assert_eq!(actual.id, text_at(expected, "id"));
        assert_eq!(actual.kind.as_str(), text_at(expected, "kind"));
        assert_eq!(actual.parent_id, string_field(expected, "parentId"));
        assert_eq!(actual.name, text_at(expected, "name"));
        assert_eq!(actual.etf_symbol, string_field(expected, "etfSymbol"));
        assert_eq!(
            actual.aliases,
            strings(expected.get("aliases").expect("aliases"))
        );
        assert_eq!(actual.member_count as i64, int_at(expected, "memberCount"));
        assert_eq!(actual.order, int_at(expected, "order"));
        assert_eq!(
            actual.parent_relation,
            string_field(expected, "parentRelation")
        );
        match (&actual.identity_source, expected.get("identitySource")) {
            (None, None) => {}
            (Some(actual), Some(expected)) => {
                assert_eq!(actual.url, text_at(expected, "url"));
                assert_eq!(actual.checked_on, text_at(expected, "checkedOn"));
            }
            (actual, expected) => panic!("identitySource 불일치 {actual:?} {expected:?}"),
        }
        *checks += 10;
    }
    *checks += 4;
}

fn expected_canonical(root: &crate::json::Json) -> &crate::json::Json {
    root.get("canonical").expect("canonical")
}

fn compare_canonical(
    path: &std::path::Path,
    source: &[u8],
    expected: &crate::json::Json,
    catalog: &Catalog,
    checks: &mut usize,
) {
    let text = String::from_utf8(source.to_vec()).expect("UTF-8");
    let parsed = json::parse(&text).expect("실제 카탈로그 JSON");
    let core = parsed.without_key("catalogRevision").expect("core");
    let canonical = json::canonical(&core).expect("canonical");
    assert_eq!(canonical, text_at(expected, "text"));
    let digest = crate::model::sha256_hex(canonical.as_bytes());
    assert_eq!(digest, text_at(expected, "sha256"));
    assert_eq!(digest, catalog.digest);
    assert_eq!(
        source.len() as i64,
        fs::metadata(path).expect("metadata").len() as i64
    );
    *checks += 4;
}

fn compare_bodies(catalog: &Catalog, bodies: &crate::json::Json, checks: &mut usize) {
    let payload = crate::catalog_payload(Some(catalog)).expect("payload");
    assert_eq!(payload.to_json(), text_at(bodies, "catalog_payload"));
    let sectors = crate::v1_sectors(Some(catalog)).expect("v1");
    assert_eq!(
        crate::v1_sectors_json(&sectors),
        text_at(bodies, "v1_sectors")
    );
    *checks += 2;
}
