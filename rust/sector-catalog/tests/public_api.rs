//! 크레이트 외부에서 공개 API만으로 기본 계약을 확인한다.

use chart_sector_catalog::{
    catalog_payload, clear_cache, load, load_default, v1_sectors, v1_sectors_json, watch_symbols,
    Catalog, CatalogError, NodeKind, BENCHMARK,
};

#[test]
fn public_surface_reads_the_fixed_catalog() {
    clear_cache();
    let catalog: std::sync::Arc<Catalog> = load(None).expect("기본 카탈로그");
    assert_eq!(catalog.benchmark, BENCHMARK);
    assert_eq!(
        catalog.revision,
        load_default().expect("기본 경로").revision
    );
    assert_eq!(catalog.nodes.len(), 16);
    assert_eq!(catalog.memberships.len(), 6);
    assert_eq!(catalog.sector_nodes().len(), 11);
    assert_eq!(catalog.industry_nodes().len(), 5);
    assert_eq!(catalog.etf_nodes().len(), 1);
    assert_eq!(
        catalog.node("sector-xlk").map(|node| node.kind),
        Some(NodeKind::Sector)
    );
    assert_eq!(catalog.member_count("sector-xlk"), 2);
    assert_eq!(catalog.member_symbols("sector-xli").join(","), "HLIO,TNC");
    assert_eq!(catalog.assets("industry-us-aerospace-defense").len(), 0);
}

#[test]
fn public_lists_have_the_original_shape() {
    clear_cache();
    let catalog = load(None).expect("기본 카탈로그");
    let watch = watch_symbols(Some(&catalog)).expect("watch");
    assert_eq!(
        watch.join(","),
        "IWM,XLK,XLF,XLV,XLY,XLP,XLE,XLI,XLB,XLRE,XLU,XLC,ITA"
    );
    let sectors = v1_sectors(Some(&catalog)).expect("v1");
    assert_eq!(sectors.len(), 11);
    assert_eq!(sectors[0].symbol, "XLK");
    assert_eq!(sectors[0].assets.len(), 2);
    assert!(sectors
        .iter()
        .all(|sector| sector.assets.iter().all(|asset| asset.symbol != "ITA")));
    let body = v1_sectors_json(&sectors);
    assert!(body.starts_with(
        r#"[{"symbol": "XLK", "name": "기술", "groups": [{"name": "반도체 장비·소재""#
    ));
    let payload = catalog_payload(Some(&catalog)).expect("payload");
    assert_eq!(payload.schema, "sector-explorer-v2");
    assert_eq!(payload.nodes.len(), 16);
    assert_eq!(payload.nodes[0].id, "sector-xlk");
    assert!(payload.to_json().contains(r#""mode": "catalog""#));
}

#[test]
fn errors_are_reported_by_reason() {
    let error = CatalogError::new("invalid-test");
    assert_eq!(error.reason(), "invalid-test");
    assert_eq!(error.to_string(), "invalid-test");
    let missing = load(Some(std::path::Path::new(
        "/nonexistent/chart-sector-catalog.json",
    )))
    .expect_err("없는 경로");
    assert_eq!(missing.reason(), "catalog-unavailable");
}
