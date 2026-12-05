use serde_json::{json, Value};
use std::io::{self, BufRead};
fn run(
    v: &Value,
    context: &mut chart_low_entry::LowContext,
    cache: &mut chart_low_entry::LowCache,
) -> Result<Value, String> {
    match v["op"].as_str() {
        Some("foundation") => Ok(chart_low_entry::foundation(&v["input"])),
        Some("analyze") => Ok(chart_low_entry::analyze(&v["input"])),
        Some("evaluate") => Ok(chart_low_entry::evaluate(&v["input"])),
        Some("context") => context.evaluate(&v["input"]),
        Some("entryContext") => context.entry_context(&v["input"]),
        Some("chartDecision") => context.chart_decision(&v["input"]),
        Some("panel") => context.panel(&v["input"]),
        Some("cache") => Ok(cache.analyze(&v["input"])),
        Some("stats") => Ok(cache.stats()),
        Some("low") => chart_low_entry::low(&v["frames"], &v["options"]),
        Some("readCache") => chart_low_entry::read_cache(std::path::Path::new(
            v["path"].as_str().ok_or("캐시 경로 문자열이 필요합니다.")?,
        )),
        Some("view") => Ok(
            json!({"visible":chart_low_entry::visible(&v["analysis"]),"markers":chart_low_entry::markers(&v["structure"]),"geometry":chart_low_entry::geometry(&v["structure"])}),
        ),
        _ => Err("알 수 없는 저점 연산".into()),
    }
}
fn main() {
    let mut context = chart_low_entry::LowContext::new();
    let mut cache = chart_low_entry::LowCache::new(20);
    for line in io::stdin().lock().lines() {
        let result = line
            .map_err(|e| e.to_string())
            .and_then(|line| serde_json::from_str::<Value>(&line).map_err(|e| e.to_string()))
            .and_then(|v| run(&v, &mut context, &mut cache));
        match result {
            Ok(v) => println!("{v}"),
            Err(e) => println!("{}", json!({"error":e})),
        }
    }
}
