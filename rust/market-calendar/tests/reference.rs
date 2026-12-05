//! Cross-checks against the two independent original runs.
//!
//! No Python is executed at test time.  The fixtures were produced by:
//!   ./.venv/bin/python -I -B rust/market-calendar/tools/reference_table.py
//!   ./.venv/bin/python -I -B rust/market-calendar/tools/reference_queries.py

use chart_market_calendar::{
    canonical_table, embedded_sha256, execute_query, sha256_hex, table_sha256,
};
use serde_json::Value;

#[test]
fn rust_table_is_byte_identical_to_the_independent_python_table() {
    let python = include_str!("../verification/python-table.txt");
    let rust = canonical_table().expect("embedded table is valid");
    assert_eq!(rust, python);
    assert_eq!(table_sha256().unwrap(), sha256_hex(python.as_bytes()));
}

#[test]
fn every_reference_query_matches() {
    let queries: Value =
        serde_json::from_str(include_str!("../verification/queries.json")).expect("query JSON");
    let expected: Value = serde_json::from_str(include_str!("../verification/python-queries.json"))
        .expect("expected JSON");
    let queries = queries.as_array().expect("query array");
    let expected = expected.as_array().expect("expected array");
    assert_eq!(queries.len(), expected.len());
    assert!(!queries.is_empty());

    for (index, (query, expected)) in queries.iter().zip(expected).enumerate() {
        let actual = execute_query(query);
        assert_eq!(
            &actual, expected,
            "query {index} failed\nquery={}\nexpected={}\nactual={}",
            query, expected, actual
        );
    }
}

#[test]
fn provenance_hashes_and_ranges_match_the_manifest() {
    let manifest: Value =
        serde_json::from_str(include_str!("../data/manifest.json")).expect("manifest JSON");
    assert_eq!(manifest["schema"], "chart-market-calendar-data/1");
    assert_eq!(manifest["source_package"]["version"], "4.13.2");
    assert_eq!(manifest["source_package"]["license"], "Apache-2.0");
    assert_eq!(
        manifest["data_file"]["sha256"].as_str().unwrap(),
        embedded_sha256()
    );
    assert_eq!(
        manifest["table"]["sha256"].as_str().unwrap(),
        table_sha256().unwrap()
    );
    assert_eq!(
        manifest["calendars"][0]["session_count"].as_u64(),
        Some(5282)
    );
    assert_eq!(
        manifest["calendars"][1]["session_count"].as_u64(),
        Some(5179)
    );
    for calendar in manifest["calendars"].as_array().unwrap() {
        assert_eq!(calendar["first_session"], "2006-12-04");
        assert_eq!(calendar["last_session"], "2027-12-03");
        assert_eq!(calendar["break_session_count"], 0);
    }

    let license = include_bytes!("../THIRD_PARTY_LICENSES/exchange_calendars-4.13.2-LICENSE");
    assert_eq!(
        sha256_hex(license),
        manifest["source_package"]["license_sha256"]
            .as_str()
            .unwrap()
    );
}

#[test]
fn no_reference_query_was_silently_skipped() {
    let summary: Value =
        serde_json::from_str(include_str!("../verification/python-query-summary.json"))
            .expect("summary JSON");
    assert_eq!(summary["query_count"], 188);
    assert_eq!(summary["ok_count"], 156);
    assert_eq!(summary["error_count"], 32);
    assert_eq!(
        summary["result_sha256"],
        "e797996f91d0faaa856b1fe2b18e070d03fcfc28f2b43156e493464354978cbd"
    );
}
