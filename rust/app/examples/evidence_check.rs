//! 검산 전용: 표준 입력 JSONL의 payload를 `structure_evidence`로 평가해 JSONL로 낸다.
//! 제품 실행 경로가 아니며 시계는 고정값이다.
use chart_assistant::shared::structure_evidence;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let now: DateTime<Utc> = "2026-12-04T00:00:00Z".parse()?;
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let item: Value = serde_json::from_str(&line)?;
        let record = match structure_evidence(&item["payload"], now) {
            Ok(value) => json!({"name": item["name"], "ok": true, "value": value}),
            Err(error) => json!({
                "name": item["name"],
                "ok": false,
                "error": {"message": error.to_string()},
            }),
        };
        writeln!(out, "{record}")?;
    }
    Ok(())
}
