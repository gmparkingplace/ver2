//! 합성 서버 대조를 위한 줄 단위 입력 실행기. 실제 호스트는 거절한다.
use chart_toss::transport::RustHttp;
use chart_toss::{Clock, ManualClock, TossClient};
use serde_json::{json, Value};
use std::io::{self, BufRead};
use std::sync::Arc;
fn main() {
    for line in io::stdin().lock().lines() {
        let result = match line {
            Ok(line) => serde_json::from_str::<Value>(&line)
                .map_err(|e| e.to_string())
                .and_then(run),
            Err(error) => Err(error.to_string()),
        };
        match result {
            Ok(value) => println!("{}", value),
            Err(error) => println!("{}", json!({"검증실행오류":error})),
        }
    }
}
fn run(spec: Value) -> Result<Value, String> {
    let clock = Arc::new(ManualClock::new(100.0, 1796083200.0));
    let op = spec["op"].as_str().unwrap_or("client");
    if op == "pure" {
        let mut output = Vec::new();
        for action in spec["actions"].as_array().ok_or("동작 없음")? {
            let value = match action["kind"].as_str().unwrap_or("") {
                "symbol" => match chart_toss::toss_symbol(action["code"].as_str().unwrap_or("")) {
                    Ok(value) => json!({"ok":value}),
                    Err(code) => json!({"error":code}),
                },
                "canonical" => {
                    json!({"ok":chart_toss::canonical(action["symbol"].as_str().unwrap_or(""),action["market"].as_str().unwrap_or(""))})
                }
                "candles" => match chart_toss::client::normalize_candles(
                    action["rows"].as_array().map(Vec::as_slice).unwrap_or(&[]),
                    action["tz"].as_str().unwrap_or("UTC"),
                    action["interval"].as_str().unwrap_or("1d"),
                ) {
                    Ok(value) => json!({"ok":value}),
                    Err(error) => json!({"error":error.code}),
                },
                "trade" => {
                    json!({"ok":chart_toss::stream::normalize_trade(&action["message"],"2026-12-01T00:00:00+00:00")})
                }
                _ => return Err("알 수 없는 순수 동작".into()),
            };
            output.push(value);
        }
        return Ok(json!(output));
    }
    if op == "sse" {
        let request = chart_toss::transport::HttpRequest {
            method: "GET".into(),
            url: format!("{}/events", spec["base"].as_str().ok_or("주소 없음")?),
            headers: vec![
                ("Accept".into(), "text/event-stream".into()),
                ("Accept-Encoding".into(), "identity".into()),
                ("User-Agent".into(), "Python-urllib/3.14".into()),
                ("Connection".into(), "close".into()),
            ],
            body: vec![],
        };
        let mut events = Vec::new();
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let connections = RustHttp::new(true)
            .reconnect_sse(
                || Ok(request.clone()),
                clock.as_ref(),
                2,
                &cancelled,
                |event| {
                    events.push(json!({"data":event.data,"event":event.event,"id":event.id}));
                    true
                },
            )
            .map_err(str::to_owned)?;
        return Ok(json!({"events":events,"connections":connections,"waits":clock.waits()}));
    }
    if op == "stream" {
        use chart_toss::transport::RustWebSocket;
        use std::collections::BTreeMap;
        let mut hub = chart_toss::stream::TradeHub::default();
        let id = hub.subscribe("NVDA").map_err(str::to_owned)?;
        let headers = BTreeMap::from([
            ("Authorization".into(), "Bearer synthetic-token".into()),
            (
                "Sec-WebSocket-Key".into(),
                "c3ludGhldGljLW5vbmNlIQ==".into(),
            ),
        ]);
        for attempt in 0..2 {
            hub.begin_connect(clock.monotonic());
            let socket =
                RustWebSocket::connect(spec["ws"].as_str().ok_or("WS 주소 없음")?, &headers, true)
                    .map_err(str::to_owned)?;
            hub.attach(Box::new(socket), clock.monotonic());
            let received = if attempt == 0 {
                "2026-12-01T00:00:00+00:00"
            } else {
                "2026-12-01T00:00:01.250000+00:00"
            };
            loop {
                if let Err(code) = hub.drive(clock.monotonic(), received) {
                    hub.connection_failed(code, clock.monotonic(), 0.25);
                    break;
                }
            }
            clock.sleep(hub.next_retry_at() - clock.monotonic());
        }
        let mut messages = Vec::new();
        while let Some(value) = hub.poll(id) {
            messages.push(value);
        }
        let last = hub
            .last_trade("NVDA", clock.monotonic())
            .map_err(str::to_owned)?
            .map(|(value, _)| value);
        let state = hub.status;
        let cached_id = hub.subscribe("NVDA").map_err(str::to_owned)?;
        let mut cached = Vec::new();
        while let Some(value) = hub.poll(cached_id) {
            cached.push(value);
        }
        let mut ages = Vec::new();
        for age in [14.999999, 15.0, 15.000001] {
            ages.push(
                hub.last_trade("NVDA", 101.25 + age)
                    .map_err(str::to_owned)?
                    .map(|(_, fresh)| fresh),
            );
        }
        hub.unsubscribe(id);
        hub.unsubscribe(cached_id);
        return Ok(
            json!({"messages":messages,"last":last,"state":state,"cached":cached,"fresh":ages,"waits":clock.waits(),"after_unsubscribe":hub.status}),
        );
    }
    let client = Arc::new(
        TossClient::new(
            spec["base"].as_str().ok_or("합성 주소 없음")?,
            Arc::new(RustHttp::new(true)),
            clock.clone(),
            TossClient::bearer("synthetic-token".into()),
            Arc::new(|| 0.25),
        )
        .map_err(|e| e.to_string())?,
    );
    if op == "minute" {
        let store = Arc::new(chart_toss::collection::MemoryStore::default());
        let mut collector =
            chart_toss::collection::MinuteCollection::new(client.clone(), store.clone());
        collector.target_bars = spec["target"].as_u64().unwrap_or(260) as usize;
        collector.max_pages = spec["max_pages"].as_u64().unwrap_or(512) as usize;
        let mut output = Vec::new();
        for action in spec["actions"].as_array().ok_or("동작 없음")? {
            if let Some(seconds) = action.get("advance").and_then(Value::as_f64) {
                clock.advance(seconds);
                continue;
            }
            let yield_once = action["yield"].as_bool().unwrap_or(false);
            let reply = collector.minute(
                "NVDA",
                "America/New_York",
                action["force"].as_bool().unwrap_or(false),
                action["audit"].as_bool().unwrap_or(false),
                || yield_once,
            );
            output.push(match reply{Ok(reply)=>json!({"ok":[reply.rows,reply.cached,reply.fetched_at,reply.data_revision,reply.history]}),Err(chart_toss::collection::CollectionError::Deferred)=>json!({"deferred":true}),Err(chart_toss::collection::CollectionError::Toss(error))=>json!({"error":error.to_json()})});
        }
        return Ok(
            json!({"output":output,"waits":clock.waits(),"diagnostics":client.diagnostics(),"status":collector.status("NVDA","America/New_York","H4").map_err(|e|e.to_string())?}),
        );
    }
    if op == "daily" {
        let store = chart_toss::daily::CandleStore::new(client.clone());
        let mut output = Vec::new();
        for action in spec["actions"].as_array().ok_or("동작 없음")? {
            if let Some(seconds) = action["advance"].as_f64() {
                clock.advance(seconds);
                continue;
            }
            output.push(
                match store.daily(
                    "NVDA",
                    "America/New_York",
                    action["force"].as_bool().unwrap_or(false),
                ) {
                    Ok(reply) => json!({"ok":reply}),
                    Err(error) => json!({"error":error.to_json()}),
                },
            );
        }
        return Ok(
            json!({"output":output,"waits":clock.waits(),"diagnostics":client.diagnostics()}),
        );
    }
    if op == "catalog" {
        let catalog = chart_toss::catalog::Catalog::new(client.clone());
        let mut output = Vec::new();
        for action in spec["actions"].as_array().ok_or("동작 없음")? {
            let result = if let Some(query) = action["search"].as_str() {
                catalog.search(query).map(|value| json!(value))
            } else {
                catalog
                    .resolve(action["resolve"].as_str().unwrap_or(""))
                    .map(|value| json!(value))
            };
            output.push(match result {
                Ok(value) => json!({"ok":value}),
                Err(error) => json!({"error":error.to_json()}),
            });
        }
        return Ok(
            json!({"output":output,"waits":clock.waits(),"diagnostics":client.diagnostics()}),
        );
    }
    let mut output = Vec::new();
    for action in spec["actions"].as_array().ok_or("동작 없음")? {
        if let Some(seconds) = action.get("advance").and_then(Value::as_f64) {
            clock.advance(seconds);
            continue;
        }
        let params: Vec<(String, String)> = action["params"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| Some((row[0].as_str()?.into(), row[1].as_str()?.into())))
                    .collect()
            })
            .unwrap_or_default();
        let path = action["path"].as_str().unwrap_or("/api/v1/candles");
        let reply = if action["retry"].as_bool() == Some(true) {
            client.get_with_retry(path, &params, chart_toss::RetryPolicy::default())
        } else {
            client.get(path, &params)
        };
        output.push(match reply {
            Ok(value) => json!({"ok":value}),
            Err(error) => json!({"error":error.to_json()}),
        });
    }
    Ok(
        json!({"output":output,"waits":clock.waits(),"diagnostics":client.diagnostics(),"now":[clock.monotonic(),clock.unix()]}),
    )
}
