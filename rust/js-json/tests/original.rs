use chart_js_json::{number_text, stringify};
use serde_json::Value;

#[test]
fn numeric_and_object_spelling_matches_javascript() {
    let lines = include_str!("original.jsonl").lines();
    assert_eq!(lines.clone().count(), 2063);
    for line in lines {
        let [raw, expected]: [String; 2] = serde_json::from_str(line).unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(stringify(&value), expected, "{raw}");
    }
    assert_eq!(number_text(f64::NAN), "NaN");
    assert_eq!(number_text(f64::NEG_INFINITY), "-Infinity");
    assert_eq!(number_text(-0.0), "0");
}
