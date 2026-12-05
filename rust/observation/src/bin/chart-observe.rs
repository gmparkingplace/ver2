//! `chart-observe` — 요청 JSONL 한 줄에 판정 한 줄.
//!
//! 기본 출력은 `chart-assistant`의 다른 계산 명령과 같은 `{"ok":...,"value":...}`
//! 봉투다. `--raw`는 원문 `JSON.stringify`와 같은 판정 텍스트만 쓴다.

use serde_json::{Map, Value};
use std::io::{self, BufRead, BufWriter, Write};

fn main() -> io::Result<()> {
    let raw = std::env::args().skip(1).any(|arg| arg == "--raw");
    let mut writer = BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let request: Result<Value, _> = serde_json::from_str(&line);
        let output = match request {
            Ok(request) => match chart_observation_core::observe_model(&request) {
                Ok(model) if raw => model.to_js_json(),
                Ok(model) => envelope(Value::Bool(true), "value", model.to_value()),
                Err(error) => envelope(Value::Bool(false), "error", Value::String(error)),
            },
            Err(_) => envelope(
                Value::Bool(false),
                "error",
                Value::String("유효한 JSON 입력이 필요합니다.".to_owned()),
            ),
        };
        writer.write_all(output.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()?;
    }
    Ok(())
}

fn envelope(ok: Value, key: &str, value: Value) -> String {
    let mut map = Map::new();
    map.insert("ok".to_owned(), ok);
    map.insert(key.to_owned(), value);
    chart_observation_core::json_text(&Value::Object(map))
}
