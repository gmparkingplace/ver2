//! 원본이 기록한 합성 정상·오류 경계와 실제 카탈로그 변형을 재생한다.

use super::{
    apply_ops, array_at, decode_hex, expect_catalog, fixture, int_at, json_object, load_json,
    text_at, TempDir,
};
use crate::json::{self, Json};
use std::fs;

const SYNTHETIC_NODE: &str = "industry-us-synthetic-sample";

#[test]
fn all_recorded_cases_match_the_original() {
    let root = fixture("original-cases.json");
    let record = root.get("record").expect("record");
    assert_eq!(int_at(record, "runs"), 2);
    assert!(super::bool_at(record, "independent_processes"));
    let base = root.get("base").expect("base");
    let source = crate::default_catalog_path();
    let root_dir = source
        .parent()
        .and_then(std::path::Path::parent)
        .expect("저장소 루트");
    assert_eq!(
        crate::catalog::file_sha256(&root_dir.join("scripts/sector_catalog.py"))
            .expect("원본 모듈 해시"),
        text_at(record, "original_sha256")
    );

    let mut comparisons = 0usize;
    for case in array_at(&root, "cases") {
        let mut value = base.clone();
        apply_ops(&mut value, array_at(case, "ops"));
        let result = load_json(&value, text_at(case, "name"));
        expect_catalog(result, case.get("expect").expect("expect"));
        comparisons += 1;
    }

    let actual_path = crate::default_catalog_path();
    let actual_text = fs::read_to_string(&actual_path).expect("실제 카탈로그");
    let actual = json::parse(&actual_text).expect("실제 카탈로그 구문");
    for case in array_at(&root, "actual_cases") {
        let mut value = actual.clone();
        apply_ops(&mut value, array_at(case, "ops"));
        let result = load_json(&value, text_at(case, "name"));
        expect_catalog(result, case.get("expect").expect("expect"));
        comparisons += 1;
    }

    for case in array_at(&root, "raw_cases") {
        let bytes = decode_hex(text_at(case, "hex"));
        let temp = TempDir::new("raw");
        let path = temp.write("catalog.bin", &bytes);
        crate::clear_cache();
        let result = crate::load(Some(&path));
        expect_catalog(result, case.get("expect").expect("expect"));
        comparisons += 1;
    }

    for case in array_at(&root, "generated_cases") {
        let value = generate(base, case.get("generator").expect("generator"));
        let result = load_json(&value, text_at(case, "name"));
        expect_catalog(result, case.get("expect").expect("expect"));
        comparisons += 1;
    }

    assert_eq!(comparisons, 246, "원본 대조 건수");
    eprintln!("원본 기록 합성·실제 변형 재생: {comparisons}건");
}

fn nodes_mut(value: &mut Json) -> &mut Vec<Json> {
    match value {
        Json::Object(map) => match map.get_mut("nodes") {
            Some(Json::Array(items)) => items,
            _ => panic!("nodes 배열"),
        },
        _ => panic!("카탈로그 객체"),
    }
}

fn memberships_mut(value: &mut Json) -> &mut Vec<Json> {
    match value {
        Json::Object(map) => match map.get_mut("memberships") {
            Some(Json::Array(items)) => items,
            _ => panic!("memberships 배열"),
        },
        _ => panic!("카탈로그 객체"),
    }
}

fn industry(id: String, parent: &str, order: i64, name: String) -> Json {
    json_object(vec![
        ("id", Json::String(id)),
        ("kind", Json::String("industry".to_string())),
        ("parentId", Json::String(parent.to_string())),
        ("name", Json::String(name)),
        ("etfSymbol", Json::Null),
        ("aliases", Json::Array(Vec::new())),
        ("order", Json::Int(order.to_string())),
        (
            "parentRelation",
            Json::String("editorial-navigation".to_string()),
        ),
        ("identitySource", Json::Null),
    ])
}

fn member(node_id: &str, symbol: String) -> Json {
    let source = format!("https://example.test/{}", symbol.to_lowercase());
    json_object(vec![
        ("nodeId", Json::String(node_id.to_string())),
        ("symbol", Json::String(symbol.clone())),
        ("name", Json::String(format!("Synthetic {symbol}"))),
        ("relation", Json::String("editorial-sample".to_string())),
        ("sourceUrl", Json::String(source)),
        ("verifiedOn", Json::String("2026-12-03".to_string())),
    ])
}

fn generate(base: &Json, generator: &Json) -> Json {
    let kind = text_at(generator, "kind");
    let count = int_at(generator, "count") as usize;
    let mut value = base.clone();
    match kind {
        "max_nodes" => {
            let current = nodes_mut(&mut value).len();
            for index in 0..count.saturating_sub(current) {
                let parent = crate::SECTORS[index % crate::SECTORS.len()].0;
                nodes_mut(&mut value).push(industry(
                    format!("industry-us-generated-{index:03}"),
                    &format!("sector-{}", parent.to_ascii_lowercase()),
                    13 + index as i64,
                    format!("생성 업종 {index}"),
                ));
            }
        }
        "industries_per_sector" => {
            for index in 0..count.saturating_sub(1) {
                nodes_mut(&mut value).push(industry(
                    format!("industry-us-generated-{index:03}"),
                    "sector-xlk",
                    13 + index as i64,
                    format!("생성 업종 {index}"),
                ));
            }
        }
        "aliases" => {
            let values: Vec<String> = (0..count)
                .map(|index| format!("alias-{index:03}"))
                .collect();
            match &mut value {
                Json::Object(map) => match map.get_mut("nodes") {
                    Some(Json::Array(nodes)) => match nodes.first_mut() {
                        Some(Json::Object(node)) => {
                            node.insert(
                                "aliases".to_string(),
                                Json::Array(values.into_iter().map(Json::String).collect()),
                            );
                        }
                        _ => panic!("첫 노드"),
                    },
                    _ => panic!("nodes"),
                },
                _ => panic!("카탈로그"),
            }
        }
        "same_node_memberships" => {
            while memberships_mut(&mut value).len() < count {
                let index = memberships_mut(&mut value).len();
                memberships_mut(&mut value).push(member(SYNTHETIC_NODE, format!("SYN{index:03}")));
            }
        }
        "sector_memberships" => {
            nodes_mut(&mut value).push(industry(
                "industry-us-generated-other".to_string(),
                "sector-xlk",
                13,
                "합성 업종 2".to_string(),
            ));
            while memberships_mut(&mut value).len() < count {
                let index = memberships_mut(&mut value).len();
                let node = if index.is_multiple_of(2) {
                    SYNTHETIC_NODE
                } else {
                    "industry-us-generated-other"
                };
                memberships_mut(&mut value).push(member(node, format!("SYN{index:03}")));
            }
        }
        "memberships_count" => {
            let template = memberships_mut(&mut value)
                .first()
                .expect("기준 멤버십")
                .clone();
            let memberships = memberships_mut(&mut value);
            memberships.clear();
            for _ in 0..count {
                memberships.push(template.clone());
            }
        }
        "memberships_1000" => {
            let sectors = [
                "sector-xlk",
                "sector-xlf",
                "sector-xlv",
                "sector-xly",
                "sector-xlp",
            ];
            let mut node_ids = vec![SYNTHETIC_NODE.to_string()];
            for (order, sector) in (13i64..).zip(&sectors[1..]) {
                let suffix = &sector[7..];
                let node_id = format!("industry-us-cap-{suffix}");
                nodes_mut(&mut value).push(industry(
                    node_id.clone(),
                    sector,
                    order,
                    format!("상한 업종 {suffix}"),
                ));
                node_ids.push(node_id);
            }
            memberships_mut(&mut value).clear();
            for (sector_index, node_id) in node_ids.iter().enumerate() {
                for index in 0..200 {
                    memberships_mut(&mut value)
                        .push(member(node_id, format!("M{sector_index}{index:03}")));
                }
            }
        }
        other => panic!("알 수 없는 생성 경계 {other}"),
    }
    value
}

#[test]
fn revision_label_is_outside_the_content_digest() {
    let root = fixture("original-cases.json");
    let mut first_value = root.get("base").expect("base").clone();
    let first = load_json(&first_value, "label-first").expect("첫 라벨");
    match &mut first_value {
        Json::Object(map) => {
            map.insert(
                "catalogRevision".to_string(),
                Json::String("another-label".to_string()),
            );
        }
        _ => panic!("객체"),
    }
    let second = load_json(&first_value, "label-second").expect("둘째 라벨");
    assert_eq!(first.digest, second.digest);
    assert_ne!(first.revision, second.revision);
    assert!(second.revision.starts_with("another-label."));
}
