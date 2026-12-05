#![forbid(unsafe_code)]
use chart_yahoo_fetch::*;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::time::Duration;

fn execute(v: &Value) -> Result<Value> {
    let op = v["op"].as_str().unwrap_or("");
    let symbol = normalize_symbol(v["symbol"].as_str().unwrap_or("AAPL"))?;
    match op {
        "spec" => {
            let tf = Timeframe::parse(v["tf"].as_str().unwrap_or("D"))?;
            Ok(
                json!({"symbol":symbol,"timezone":timezone(&symbol),"interval":tf.spec().0,"period":tf.spec().1,"url":Client::chart_url(&symbol,tf)?}),
            )
        }
        "parse" => {
            let bytes =
                serde_json::to_vec(&v["raw"]).map_err(|e| Error::new("json", e.to_string()))?;
            let parsed = parse_chart(&bytes, &symbol)?;
            Ok(json!({"source":parsed,"daily":daily_bars(&parsed)?}))
        }
        "aggregate" => {
            let bars: Vec<Bar> = serde_json::from_value(v["bars"].clone())
                .map_err(|e| Error::new("input", e.to_string()))?;
            match v["tf"].as_str().unwrap_or("D") {
                "W" => Ok(json!({"bars":to_weekly(&bars)?})),
                "M" => {
                    let (bars, meta) = to_monthly(&bars)?;
                    Ok(json!({"bars":bars,"meta":meta}))
                }
                _ => Ok(
                    json!({"bars":to_intraday(&bars,v["tz"].as_str().unwrap_or("UTC"),v["minutes"].as_i64().unwrap_or(240))?}),
                ),
            }
        }
        "quality" => {
            let bars: Vec<Bar> = serde_json::from_value(v["bars"].clone())
                .map_err(|e| Error::new("input", e.to_string()))?;
            let (bars, warnings) =
                latest_valid_segment(&bars, v["minimum"].as_u64().unwrap_or(80) as usize)?;
            Ok(json!({"bars":bars,"warnings":warnings}))
        }
        "judgment" => {
            let now = chrono::DateTime::parse_from_rfc3339(v["now"].as_str().unwrap_or(""))
                .map_err(|e| Error::new("time", e.to_string()))?
                .with_timezone(&chrono::Utc);
            judgment_metadata(
                &v["out"],
                &symbol,
                Timeframe::parse(v["tf"].as_str().unwrap_or("D"))?,
                now,
            )
        }
        "frame" => {
            let bars: Vec<Bar> = serde_json::from_value(v["bars"].clone())
                .map_err(|e| Error::new("input", e.to_string()))?;
            Ok(indicator_frame(&bars))
        }
        "build" => {
            let parsed = parse_chart(
                &serde_json::to_vec(&v["raw"]).map_err(|e| Error::new("json", e.to_string()))?,
                &symbol,
            )?;
            let now = chrono::DateTime::parse_from_rfc3339(v["now"].as_str().unwrap_or(""))
                .map_err(|e| Error::new("time", e.to_string()))?
                .with_timezone(&chrono::Utc);
            build_frame(
                &parsed,
                &symbol,
                Timeframe::parse(v["tf"].as_str().unwrap_or("D"))?,
                v["fetchedAt"].as_str().unwrap_or(""),
                now,
                v["minimum"].as_u64().unwrap_or(80) as usize,
            )
        }
        "status" => intraday_status(&symbol, Timeframe::parse(v["tf"].as_str().unwrap_or("H4"))?),
        "context" => {
            let closes = v["closes"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|n| n.as_f64().unwrap_or(f64::NAN))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Ok(market_context(
                &symbol,
                &closes,
                v["asOf"].as_str().unwrap_or(""),
                v["fetchedAt"].as_str().unwrap_or(""),
                v["providerFailed"].as_bool().unwrap_or(false),
            ))
        }
        "fetch" => {
            let opts = ClientOptions {
                max_attempts: v["maxAttempts"].as_u64().unwrap_or(1) as usize,
                timeout: Duration::from_millis(v["timeoutMillis"].as_u64().unwrap_or(20000)),
                minimum_spacing: Duration::from_millis(v["spacingMillis"].as_u64().unwrap_or(1100)),
                request_budget: v["budget"].as_u64().unwrap_or(30) as usize,
                max_body_bytes: v["maxBodyBytes"].as_u64().unwrap_or(16777216) as usize,
                ..ClientOptions::default()
            };
            let mut client = Client::new(opts)?;
            let result = match v["url"].as_str() {
                Some(url) => client.fetch_url(url),
                None => client.fetch(&symbol, Timeframe::parse(v["tf"].as_str().unwrap_or("D"))?),
            };
            match result {
                Ok(r) => Ok(
                    json!({"body":String::from_utf8_lossy(&r.body),"attempts":r.attempts,"fetchedAt":r.fetched_at,"status":r.status}),
                ),
                Err(e) => Ok(json!({"error":e,"attempts":client.attempts})),
            }
        }
        _ => Err(Error::new("operation", "지원하지 않는 연산")),
    }
}
fn main() {
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for line in std::io::stdin().lock().lines() {
        let result = match line {
            Ok(line) => match serde_json::from_str::<Value>(&line) {
                Ok(v) => execute(&v),
                Err(e) => Err(Error::new("json", e.to_string())),
            },
            Err(e) => Err(Error::new("io", e.to_string())),
        };
        let value = match result {
            Ok(v) => v,
            Err(e) => json!({"error":e}),
        };
        let text = chart_json_compat::dumps(&value, chart_json_compat::Layout::Body);
        match text {
            Ok(s) => {
                if writeln!(out, "{s}").and_then(|_| out.flush()).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}
