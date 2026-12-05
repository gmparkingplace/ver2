use crate::{cli::Args, deployment, json, value};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn nonempty<'a>(args: &'a Args, key: &str) -> Option<&'a str> {
    args.value(key).filter(|s| !s.is_empty())
}
fn input(args: &Args) -> Result<Value, String> {
    // 명시 입력은 배치 탐색조차 필요 없다. 읽기 실패 시 캐시로 대체하지 않는다.
    if let Some(path) = nonempty(args, "input") {
        let path = PathBuf::from(path);
        let raw = std::fs::read_to_string(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                let absolute = if path.is_absolute() {
                    path.clone()
                } else {
                    std::env::current_dir().unwrap_or_default().join(&path)
                };
                format!(
                    "ENOENT: no such file or directory, open '{}'",
                    absolute.display()
                )
            } else {
                format!("입력 읽기 실패: {e}")
            }
        })?;
        return serde_json::from_str(&raw).map_err(|e| format!("입력 JSON 오류: {e}"));
    }
    let path = if let Some(path) = nonempty(args, "cache") {
        PathBuf::from(path)
    } else {
        let project = nonempty(args, "project")
            .map(PathBuf::from)
            .map(Ok)
            .unwrap_or_else(deployment::project)?;
        project.join("logs/market-cache.sqlite3")
    };
    chart_low_entry::read_cache(&path)
}
// JS 결과만 공통 표기로 바꾼다. 밖의 명령 봉투는 원래 Python 표기를 유지한다.
use chart_js_json::stringify as js_json;
fn original_order(v: Value) -> Value {
    let Some(rows) = v.as_array() else { return v };
    Value::Array(
        rows.iter()
            .map(|row| {
                let mut out = serde_json::Map::new();
                for k in [
                    "symbol",
                    "timeframe",
                    "version",
                    "status",
                    "observedThrough",
                    "confirmedThrough",
                    "source",
                    "fetchedAt",
                    "dataWarnings",
                    "scope",
                    "priceAdjustment",
                    "decision",
                    "lowStructures",
                ] {
                    if let Some(v) = row.get(k) {
                        out.insert(k.into(), v.clone());
                    }
                }
                Value::Object(out)
            })
            .collect(),
    )
}
pub fn run(args: &Args) -> Result<json::Value, String> {
    // 원본 설치 배치의 프로젝트 누락은 계산 오류 봉투 밖의 안내다.
    if ["input", "cache", "project"]
        .iter()
        .all(|key| nonempty(args, key).is_none())
    {
        deployment::project()?;
    }
    let execute = || {
        let frames = input(args)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_millis();
        let max = value(args, "max-atr")?
            .parse::<f64>()
            .map_err(|e| e.to_string())?;
        let options = json!({"symbol":value(args,"symbol")?,"tf":value(args,"tf")?,"asOf":value(args,"as-of")?,"maxAtr":max,"strategy":value(args,"strategy")?,"now":now as u64});
        let result = chart_low_entry::low(&frames, &options)?;
        json::parse(&js_json(&original_order(result)))
    };
    execute().map_err(|e: String| {
        let chars: Vec<char> = e.trim().chars().collect();
        format!(
            "저점 구조 계산 실패: {}",
            chars[chars.len().saturating_sub(300)..]
                .iter()
                .collect::<String>()
        )
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn js_number_boundary_and_output_order() {
        let v = json!([{"symbol":"SYNTH","timeframe":"D","source":"archive","fetchedAt":"2026-01-01","version":"v","decision":{"index":1.0,"n":0.00001}}]);
        let out = json::parse(&js_json(&original_order(v))).unwrap().pretty();
        assert!(out.find("version").unwrap() < out.find("source").unwrap());
        assert!(out.contains("\"index\": 1,"));
        assert!(out.contains("1e-05"));
    }
}
