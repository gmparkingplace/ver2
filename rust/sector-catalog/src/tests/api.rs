//! 공개 API와 목록 응답의 기본 계약.

use crate::model::{Catalog, Node, NodeKind};
use crate::{
    catalog_payload, load, v1_sectors, v1_sectors_json, watch_symbols, BENCHMARK, SCHEMA_VERSION,
    SECTORS, SECTOR_IDS,
};

#[test]
fn constants_match_the_original_module() {
    assert_eq!(SCHEMA_VERSION, 2);
    assert_eq!(BENCHMARK, "IWM");
    assert_eq!(SECTORS.len(), 11);
    assert_eq!(SECTOR_IDS.len(), 11);
    assert_eq!(SECTORS[0], ("XLK", "기술"));
    assert_eq!(SECTORS[10], ("XLC", "커뮤니케이션"));
    assert_eq!(SECTOR_IDS[9], "sector-xlu");
}

#[test]
fn catalog_public_methods_keep_order_and_unknown_behavior() {
    crate::clear_cache();
    let catalog = load(None).expect("기본 카탈로그");
    assert_eq!(
        catalog.node("sector-xlk").map(|node| node.name.as_str()),
        Some("기술")
    );
    assert!(catalog.node("sector-unknown").is_none());
    assert!(catalog.member_symbols("sector-unknown").is_empty());
    assert!(catalog.assets("sector-unknown").is_empty());
    assert!(catalog.groups("sector-unknown").is_empty());
    assert_eq!(catalog.member_count("sector-unknown"), 0);

    let sectors: Vec<&str> = catalog
        .sector_nodes()
        .iter()
        .map(|node| node.etf_symbol.as_deref().unwrap_or(""))
        .collect();
    assert_eq!(
        sectors,
        SECTORS
            .iter()
            .map(|(symbol, _)| *symbol)
            .collect::<Vec<_>>()
    );
    let industries: Vec<&str> = catalog
        .industry_nodes()
        .iter()
        .map(|node| node.id.as_str())
        .collect();
    assert_eq!(
        industries,
        [
            "industry-us-semiconductor-equipment",
            "industry-us-electronics-distribution",
            "industry-us-specialty-industrial-machinery",
            "industry-us-aerospace-defense",
            "industry-us-internet-content-information",
        ]
    );
    assert!(catalog
        .sector_nodes()
        .iter()
        .chain(catalog.industry_nodes().iter())
        .all(|node| node.kind == NodeKind::Sector || node.kind == NodeKind::Industry));
}

#[test]
fn watch_symbols_are_benchmark_eleven_and_ita() {
    let symbols = watch_symbols(None).expect("watch");
    assert_eq!(symbols.len(), 13);
    assert_eq!(symbols[0], "IWM");
    assert_eq!(
        symbols[1..12],
        SECTORS.map(|(symbol, _)| symbol.to_string())[..]
    );
    assert_eq!(symbols[12], "ITA");
}

#[test]
fn v1_projection_keeps_eleven_and_excludes_ita() {
    crate::clear_cache();
    let catalog = load(None).expect("catalog");
    let sectors = v1_sectors(Some(&catalog)).expect("v1");
    assert_eq!(sectors.len(), 11);
    assert_eq!(
        sectors
            .iter()
            .map(|item| item.symbol.as_str())
            .collect::<Vec<_>>(),
        SECTORS
            .iter()
            .map(|(symbol, _)| *symbol)
            .collect::<Vec<_>>()
    );
    let xlk = sectors
        .iter()
        .find(|item| item.symbol == "XLK")
        .expect("XLK");
    assert_eq!(
        xlk.groups
            .iter()
            .map(|group| group.name.as_str())
            .collect::<Vec<_>>(),
        ["반도체 장비·소재", "전자·컴퓨터 유통"]
    );
    assert_eq!(
        xlk.assets
            .iter()
            .map(|asset| asset.symbol.as_str())
            .collect::<Vec<_>>(),
        ["AEHR", "CLMB"]
    );
    assert!(sectors
        .iter()
        .all(|sector| sector.assets.iter().all(|asset| asset.symbol != "ITA")));
    let body = v1_sectors_json(&sectors);
    assert!(body.starts_with("[{\"symbol\": \"XLK\", \"name\": \"기술\""));
}

#[test]
fn catalog_payload_separates_sector_and_industry_identity() {
    crate::clear_cache();
    let catalog = load(None).expect("catalog");
    let payload = catalog_payload(Some(&catalog)).expect("payload");
    assert_eq!(payload.schema, "sector-explorer-v2");
    assert_eq!(payload.mode, "catalog");
    assert_eq!(payload.benchmark_symbol, BENCHMARK);
    assert!(payload
        .catalog_revision
        .starts_with("catalog-2026-12-03.1."));
    assert_eq!(payload.nodes.len(), 16);
    let xlk = payload
        .nodes
        .iter()
        .find(|node| node.id == "sector-xlk")
        .expect("XLK");
    assert_eq!(xlk.kind, NodeKind::Sector);
    assert_eq!(xlk.member_count, 2);
    let ita = payload
        .nodes
        .iter()
        .find(|node| node.id == "industry-us-aerospace-defense")
        .expect("ITA");
    assert_eq!(ita.kind, NodeKind::Industry);
    assert_eq!(ita.etf_symbol.as_deref(), Some("ITA"));
    assert_eq!(ita.member_count, 0);
    assert_eq!(ita.parent_relation.as_deref(), Some("editorial-navigation"));
    let identity = ita.identity_source.as_ref().expect("identity");
    assert_eq!(identity.checked_on, "2026-12-03");
    assert!(identity.url.starts_with("https://www.ishares.com/"));
}

#[test]
fn catalog_is_cloneable_and_read_only_through_shared_handles() {
    crate::clear_cache();
    let first = load(None).expect("first");
    let clone: Catalog = (*first).clone();
    assert_eq!(clone.revision, first.revision);
    assert_eq!(clone.nodes.len(), first.nodes.len());
}

#[test]
fn duplicate_watch_symbols_are_reported_after_valid_catalog_checks() {
    fn sector(id: &str, order: i64) -> Node {
        Node {
            id: id.to_string(),
            kind: NodeKind::Sector,
            parent_id: None,
            name: "합성".to_string(),
            etf_symbol: Some("XLK".to_string()),
            aliases: Vec::new(),
            order,
            parent_relation: None,
            identity_url: None,
            identity_checked_on: None,
        }
    }
    let catalog = Catalog {
        revision: "synthetic".to_string(),
        digest: "0".repeat(64),
        benchmark: "IWM".to_string(),
        nodes: vec![sector("sector-xlk", 1), sector("sector-xlf", 2)],
        memberships: Vec::new(),
    };
    let error = watch_symbols(Some(&catalog)).expect_err("중복 watch");
    assert_eq!(error.reason(), "duplicate-watch-symbol");
}
