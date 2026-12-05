//! 공개 내장 자료(`results/dashboard/data.js`)에서 오프라인 차트 자산을 만든다.
//!
//! - `data.js`의 `DASHBOARD_DATA`(공개 내장 실험) 가운데 심볼이 가장 많은 실험을
//!   고르고, 각 심볼의 **마지막 N봉만** 잘라 `chart-entry-core::produce`에 넣는다.
//! - 지표·판단은 새로 계산하지 않는다. 검증된 produce 출력(sma20/sma60, A/B/C/F
//!   표식)을 그대로 담는다.
//! - 원본 36MB 전체를 복사하지 않고, 렌더러가 필요로 하는 캔들·선·표식만 남긴다.
//!
//! 사용:
//!   cargo run --example gen_builtin_data -- <data.js> <출력.json> [봉수]
//!   (기본 봉수 160)

use chart_entry_core::producer::produce;
use chart_entry_core::Bar;
use serde_json::Value;

fn parse_dashboard(source: &str) -> Result<Value, String> {
    let marker = "DASHBOARD_DATA";
    let start = source
        .find(marker)
        .ok_or_else(|| "DASHBOARD_DATA를 찾지 못했습니다".to_owned())?;
    let after = &source[start + marker.len()..];
    let value_start = after
        .find('=')
        .ok_or_else(|| "DASHBOARD_DATA 대입을 찾지 못했습니다".to_owned())?;
    let json_text = after[value_start + 1..].trim_start();
    let mut stream = serde_json::Deserializer::from_str(json_text).into_iter::<Value>();
    stream
        .next()
        .transpose()
        .map_err(|error| format!("DASHBOARD_DATA JSON 오류: {error}"))?
        .ok_or_else(|| "DASHBOARD_DATA JSON이 비어 있습니다".to_owned())
}

fn bars_from(value: &Value, last: usize) -> Option<(String, Vec<Bar>)> {
    let symbol = value.get("symbol")?.as_str()?.to_owned();
    let candles = value.get("candles")?.as_array()?;
    let start = candles.len().saturating_sub(last);
    let mut bars = Vec::with_capacity(candles.len() - start);
    for candle in &candles[start..] {
        let time = candle.get("time")?.as_str()?.to_owned();
        let number = |key: &str| candle.get(key).and_then(Value::as_f64);
        bars.push(Bar {
            time,
            open: number("open")?,
            high: number("high")?,
            low: number("low")?,
            close: number("close")?,
            volume: number("volume")?,
        });
    }
    (!bars.is_empty()).then_some((symbol, bars))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("사용: gen_builtin_data <data.js> <출력.json> [봉수]");
        std::process::exit(2);
    }
    let source_path = &args[1];
    let output_path = &args[2];
    let last: usize = args
        .get(3)
        .and_then(|value| value.parse().ok())
        .unwrap_or(160);
    let source = std::fs::read_to_string(source_path).expect("data.js 읽기");
    let dashboard = parse_dashboard(&source).expect("DASHBOARD_DATA 파싱");
    let experiments = dashboard
        .get("exps")
        .and_then(Value::as_array)
        .expect("exps 배열");
    let best = experiments
        .iter()
        .max_by_key(|experiment| {
            experiment
                .get("symbols")
                .and_then(Value::as_object)
                .map(|symbols| symbols.len())
                .unwrap_or(0)
        })
        .expect("실험");
    let experiment_id = best
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("?")
        .to_owned();
    let symbols = best
        .get("symbols")
        .and_then(Value::as_object)
        .expect("symbols 객체");
    let mut frames = Vec::with_capacity(symbols.len());
    for value in symbols.values() {
        let Some((symbol, bars)) = bars_from(value, last) else {
            continue;
        };
        let produced = produce(&bars);
        frames.push(serde_json::json!({
            "symbol": symbol,
            "tf": "D",
            "confirmed": true,
            "candles": produced["candles"].clone(),
            "lines": produced["lines"].clone(),
            "marks": produced["marks"].clone(),
        }));
    }
    frames.sort_by(|left, right| {
        left.get("symbol")
            .and_then(Value::as_str)
            .cmp(&right.get("symbol").and_then(Value::as_str))
    });
    let source_name = std::path::Path::new(source_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("data.js");
    let payload = serde_json::json!({
        "source": {
            // 원본 위치를 새 코드에 하드코딩하지 않는다. 호출자가 넘긴 파일 이름과
            // 실험 식별자, 사용한 봉 수만 기록하고 전체 경로는 남기지 않는다.
            "file": source_name,
            "experiment": experiment_id,
            "candlesPerSymbol": last,
        },
        "symbols": frames,
    });
    let text = serde_json::to_string(&payload).expect("직렬화");
    std::fs::write(output_path, text).expect("출력 쓰기");
    eprintln!(
        "내장 자료: 심볼 {}개, 실험 {}, 봉/심볼 {}, 출력 {} bytes",
        payload["symbols"].as_array().map(Vec::len).unwrap_or(0),
        payload["source"]["experiment"].as_str().unwrap_or("?"),
        last,
        std::fs::metadata(output_path)
            .map(|meta| meta.len())
            .unwrap_or(0)
    );
}
