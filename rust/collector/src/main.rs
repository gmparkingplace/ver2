//! 저장 원문만 읽는 검증 실행기. 실제 공급처 클라이언트를 만들지 않는다.
use chart_collector::{Collector, Error, ExchangeCalendar, Options, Period, YahooClient};
use chart_market_cache::{CacheConfig, MarketCache, QueueBusy};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{json, Value};
use std::io::{self, BufRead};
use std::sync::{Arc, Mutex};

struct Replay {
    body: Mutex<Vec<u8>>,
    failure: Mutex<Option<Value>>,
    calls: Mutex<u64>,
}
impl YahooClient for Replay {
    fn history(&self, _: &str, _: Period) -> chart_collector::Result<Vec<u8>> {
        *self
            .calls
            .lock()
            .map_err(|_| Error::named("RuntimeError", "호출 잠금 오류"))? += 1;
        if let Some(v) = &*self
            .failure
            .lock()
            .map_err(|_| Error::named("RuntimeError", "오류 잠금 오류"))?
        {
            let mut e = Error::named(
                v["name"].as_str().unwrap_or("RuntimeError"),
                v["message"].as_str().unwrap_or("합성 공급처 오류"),
            );
            e.status = v["status"].as_u64().map(|n| n as u16);
            return Err(e);
        }
        let body = self
            .body
            .lock()
            .map_err(|_| Error::named("RuntimeError", "원문 잠금 오류"))?;
        if serde_json::from_slice::<Value>(&body).is_err() && !body.is_empty() {
            return Err(Error::named("ValueError", "저장 원문 해석 실패"));
        }
        if body.is_empty() {
            return Ok(b"{\"chart\":{\"result\":null,\"error\":null}}".to_vec());
        }
        Ok(body.clone())
    }
}
fn run(v: Value) -> Result<Value, Box<dyn std::error::Error>> {
    let at =
        DateTime::parse_from_rfc3339(v["now"].as_str().ok_or("시각 없음")?)?.with_timezone(&Utc);
    let clock = Arc::new(Mutex::new(at));
    let source = Arc::new(Replay {
        body: Mutex::new(std::fs::read(v["raw"].as_str().ok_or("원문 없음")?)?),
        failure: Mutex::new(None),
        calls: Mutex::new(0),
    });
    let shared = v["shared"].as_bool().unwrap_or(false);
    let path = v["database"].as_str().ok_or("검증 DB 경로 없음")?;
    // 각 사례는 새 명시 경로를 쓴다. 파일 삭제나 기존 사용자 DB 접근이 없다.
    if std::path::Path::new(path).exists() {
        return Err("새 검증 DB 경로 필요".into());
    }
    let cache = if shared {
        let c = clock.clone();
        let busy_clock = clock.clone();
        Some(Arc::new(MarketCache::open(
            std::path::Path::new(path),
            CacheConfig {
                clock: Arc::new(move || {
                    c.lock()
                        .map(|t| t.timestamp_micros() as f64 / 1e6)
                        .unwrap_or(0.0)
                }),
                busy_factory: Arc::new(move |reason| {
                    let mut e = QueueBusy::new(reason);
                    if let Ok(t) = busy_clock.lock() {
                        e.retry_at = (*t + TimeDelta::seconds(2))
                            .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, false);
                    }
                    e
                }),
                ..CacheConfig::default()
            },
        )?))
    } else {
        None
    };
    let c = clock.clone();
    let collector = Collector::new(
        source.clone(),
        Arc::new(move || c.lock().map(|v| *v).unwrap_or(at)),
        Arc::new(ExchangeCalendar),
        cache.clone().map(|c| c as Arc<dyn chart_collector::Store>),
    );
    let mut responses = vec![];
    for step in v["steps"].as_array().ok_or("단계 없음")? {
        *clock.lock().map_err(|_| "시각 잠금 오류")? =
            at + TimeDelta::milliseconds(step["offset"].as_i64().unwrap_or(0));
        *source.failure.lock().map_err(|_| "오류 잠금 오류")? = step.get("failure").cloned();
        if let Some(path) = step["raw"].as_str() {
            *source.body.lock().map_err(|_| "원문 잠금 오류")? = std::fs::read(path)?;
        }
        if step["stop"].as_bool() == Some(true) {
            if let Some(c) = &cache {
                c.scheduler().close()?;
            }
        }
        let tf = Period::parse(v["tf"].as_str().unwrap_or("D"))?;
        let result = collector.lookup(
            v["symbol"].as_str().unwrap_or("AAPL"),
            tf,
            Options {
                force: step["force"].as_bool().unwrap_or(false),
                background: step["background"].as_bool().unwrap_or(false),
                prefer_stale: step["prefer_stale"].as_bool().unwrap_or(false),
                ..Options::default()
            },
        );
        responses.push(match result {
            Ok(value) => value,
            Err(e) => json!({"error":e.to_json()}),
        });
    }
    let mut entries = vec![];
    let mut revisions = vec![];
    if let Some(cache) = &cache {
        cache.close()?;
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        for (table, target) in [("entries", &mut entries), ("revisions", &mut revisions)] {
            let sql = if table == "entries" {
                "SELECT key,value FROM entries ORDER BY key"
            } else {
                "SELECT key,value FROM revisions ORDER BY rowid"
            };
            let mut statement = db.prepare(sql)?;
            let rows = statement.query_map([], |r| {
                Ok(json!([r.get::<_, String>(0)?, r.get::<_, String>(1)?]))
            })?;
            for row in rows {
                target.push(row?);
            }
        }
    }
    let calls = *source.calls.lock().map_err(|_| "호출 잠금 오류")?;
    Ok(json!({"responses":responses,"entries":entries,"revisions":revisions,"calls":calls}))
}
fn main() {
    for line in io::stdin().lock().lines() {
        let result = line
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
            .and_then(|v| run(v).map_err(|e| e.to_string()));
        let value = result.unwrap_or_else(|e| json!({"runnerError":e}));
        match chart_collector::response_json(&value) {
            Ok(text) => println!("{text}"),
            Err(e) => eprintln!("검증 직렬화 실패: {e}"),
        }
    }
}
