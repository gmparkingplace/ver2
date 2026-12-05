//! 토스 실시간 체결 → 브라우저 SSE 허브.
//!
//! 원본 `scripts/toss_stream.py`의 계약만 옮긴다: 업스트림 WebSocket 하나를 구독자들이
//! 공유하고, 체결 메시지는 `{kind:"trade",...}`로, 연결 상태는 `{kind:"status",...}`로
//! 내보낸다. 업스트림 본문·토큰은 화면에 남기지 않는다.

use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::toss_live::TossLive;
use tungstenite::client::IntoClientRequest;

const WS_URL: &str = "wss://openapi-ws.tossinvest.com/ws/v1";

struct Hub {
    clients: Mutex<HashMap<u64, (String, mpsc::Sender<Value>)>>,
    last: Mutex<HashMap<String, Value>>,
    started: Mutex<bool>,
    next_id: AtomicU64,
}

fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| Hub {
        clients: Mutex::new(HashMap::new()),
        last: Mutex::new(HashMap::new()),
        started: Mutex::new(false),
        next_id: AtomicU64::new(1),
    })
}

fn toss_symbol(code: &str) -> Result<String, ()> {
    let code = code.trim().to_ascii_uppercase();
    if code.len() == 9 && (code.ends_with(".KS") || code.ends_with(".KQ")) {
        return Ok(code[..6].to_owned());
    }
    if code.starts_with('^') || code.ends_with("-USD") {
        return Err(());
    }
    if code.is_empty()
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err(());
    }
    Ok(code)
}

fn topic_for(code: &str) -> Result<String, ()> {
    let symbol = toss_symbol(code)?;
    let market = if symbol.len() == 6 && symbol.bytes().all(|b| b.is_ascii_digit()) {
        "kr"
    } else {
        "us"
    };
    Ok(format!("trade:{market}:{symbol}"))
}

struct Subscriber {
    id: u64,
    rx: mpsc::Receiver<Value>,
    cached: Option<Value>,
}

impl Hub {
    fn subscribe(&self, code: &str, client: &Arc<TossLive>) -> Result<Subscriber, String> {
        let topic = topic_for(code).map_err(|_| "unsupported-symbol".to_owned())?;
        {
            let clients = self.clients.lock().map_err(|_| "hub".to_owned())?;
            let mut topics = std::collections::BTreeSet::new();
            for (target, _) in clients.values() {
                topics.insert(target.clone());
            }
            topics.insert(topic.clone());
            if topics.len() > 20 {
                return Err("subscription-limit".to_owned());
            }
        }
        let (tx, rx) = mpsc::channel();
        let cached = self
            .last
            .lock()
            .ok()
            .and_then(|last| last.get(&topic).cloned())
            .map(|mut tick| {
                if let Some(map) = tick.as_object_mut() {
                    map.insert("cached".to_owned(), json!(true));
                }
                tick
            });
        let _ = tx.send(json!({"kind":"status","state":"connecting"}));
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.clients
            .lock()
            .map_err(|_| "hub".to_owned())?
            .insert(id, (topic, tx));
        self.ensure_thread(client);
        Ok(Subscriber { id, rx, cached })
    }

    fn unsubscribe(&self, id: u64) {
        if let Ok(mut clients) = self.clients.lock() {
            clients.remove(&id);
        }
    }

    fn topics(&self) -> Vec<String> {
        let clients = self.clients.lock().ok();
        let mut topics = BTreeSet::new();
        if let Some(clients) = clients {
            for (topic, _) in clients.values() {
                topics.insert(topic.clone());
            }
        }
        topics.into_iter().collect()
    }

    fn broadcast(&self, topic: Option<&str>, value: &Value) {
        if let Ok(mut clients) = self.clients.lock() {
            clients.retain(|_, (target, tx)| {
                if topic.is_none_or(|topic| topic == target) {
                    tx.send(value.clone()).is_ok()
                } else {
                    true
                }
            });
        }
    }

    fn ensure_thread(&self, client: &Arc<TossLive>) {
        let mut started = match self.started.lock() {
            Ok(started) => started,
            Err(_) => return,
        };
        if *started {
            return;
        }
        let client = client.clone();
        *started = std::thread::Builder::new()
            .name("toss-stream".to_owned())
            .spawn(move || run_loop(hub(), &client))
            .is_ok();
    }
}

fn run_loop(hub: &'static Hub, client: &TossLive) {
    let mut backoff = 1u64;
    loop {
        let topics = hub.topics();
        if topics.is_empty() {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let token = match client.access_token() {
            Ok(token) => token,
            Err(code) => {
                hub.broadcast(
                    None,
                    &json!({"kind":"status","state":"reconnecting","code":code}),
                );
                std::thread::sleep(Duration::from_secs(backoff));
                backoff = (backoff * 2).min(30);
                continue;
            }
        };
        let mut request = match WS_URL.into_client_request() {
            Ok(request) => request,
            Err(_) => return,
        };
        if let Ok(value) = format!("Bearer {token}").parse::<tungstenite::http::HeaderValue>() {
            request.headers_mut().insert("Authorization", value);
        }
        let connected = tungstenite::connect(request);
        let Ok((mut socket, _)) = connected else {
            hub.broadcast(
                None,
                &json!({"kind":"status","state":"reconnecting","code":"stream-disconnected"}),
            );
            std::thread::sleep(Duration::from_secs(backoff));
            backoff = (backoff * 2).min(30);
            continue;
        };
        hub.broadcast(None, &json!({"kind":"status","state":"connected"}));
        set_read_timeout(&mut socket);
        let mut declared: Vec<String> = Vec::new();
        let mut heartbeat = Instant::now();
        loop {
            let topics = hub.topics();
            if topics.is_empty() {
                break;
            }
            if topics != declared {
                let mut groups: HashMap<String, Vec<String>> = HashMap::new();
                for topic in &topics {
                    if let Some((channel, code)) = topic.rsplit_once(':') {
                        groups
                            .entry(channel.to_owned())
                            .or_default()
                            .push(code.to_owned());
                    }
                }
                let payload: Vec<Value> = groups
                    .into_iter()
                    .map(|(kind, codes)| json!({"type": kind, "codes": codes}))
                    .collect();
                if socket
                    .send(tungstenite::Message::Text(
                        serde_json::to_string(&payload)
                            .unwrap_or_else(|_| "[]".to_owned())
                            .into(),
                    ))
                    .is_err()
                {
                    break;
                }
                declared = topics.clone();
            }
            if heartbeat.elapsed() >= Duration::from_secs(60) {
                let _ = socket.send(tungstenite::Message::Text("PING".into()));
                heartbeat = Instant::now();
            }
            match socket.read() {
                Ok(tungstenite::Message::Text(text)) => {
                    if let Ok(message) = serde_json::from_str::<Value>(&text) {
                        if handle_message(hub, &message, &topics) {
                            break;
                        }
                    }
                }
                Ok(tungstenite::Message::Ping(payload)) => {
                    let _ = socket.send(tungstenite::Message::Pong(payload));
                }
                Ok(tungstenite::Message::Close(_)) => break,
                Ok(_) => {}
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        hub.broadcast(
            None,
            &json!({"kind":"status","state":"reconnecting","code":"stream-disconnected"}),
        );
        std::thread::sleep(Duration::from_secs(backoff));
        backoff = (backoff * 2).min(30);
    }
}

fn set_read_timeout(
    socket: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>,
) {
    use tungstenite::stream::MaybeTlsStream;
    let timeout = Some(Duration::from_millis(400));
    match socket.get_mut() {
        MaybeTlsStream::Plain(stream) => {
            let _ = stream.set_read_timeout(timeout);
        }
        MaybeTlsStream::Rustls(stream) => {
            let _ = stream.get_ref().set_read_timeout(timeout);
        }
        _ => {}
    }
}

/// 서버 오류 등 재연결이 필요한 메시지면 true.
fn handle_message(hub: &Hub, message: &Value, topics: &[String]) -> bool {
    match message.get("type").and_then(Value::as_str) {
        Some("subscriptions") => {
            for topic in message
                .get("subscribed")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(topic) = topic.as_str() {
                    hub.broadcast(Some(topic), &json!({"kind":"status","state":"subscribed"}));
                }
            }
            for rejected in message
                .get("rejected")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let target = rejected.get("target").and_then(Value::as_str).unwrap_or("");
                hub.broadcast(
                    Some(target),
                    &json!({"kind":"status","state":"rejected","code":"subscription-rejected"}),
                );
            }
        }
        Some("error") => {
            hub.broadcast(
                None,
                &json!({"kind":"status","state":"reconnecting","code":"stream-server-error"}),
            );
            return true;
        }
        Some("message") => {
            let Some(topic) = message.get("topic").and_then(Value::as_str) else {
                return false;
            };
            if !topics.iter().any(|target| target == topic) {
                return false;
            }
            let Some(data) = message.get("data") else {
                return false;
            };
            let price = data.get("price").and_then(value_number);
            let volume = data.get("volume").and_then(value_number);
            let currency = data.get("currency").and_then(Value::as_str).unwrap_or("");
            let timestamp = data.get("timestamp").and_then(Value::as_str).unwrap_or("");
            let (Some(price), Some(volume)) = (price, volume) else {
                return false;
            };
            if price <= 0.0
                || volume < 0.0
                || !matches!(currency, "KRW" | "USD")
                || timestamp.is_empty()
            {
                return false;
            }
            let tick = json!({
                "kind": "trade",
                "topic": topic,
                "price": price,
                "volume": volume,
                "timestamp": timestamp,
                "currency": currency,
                "source": "toss-websocket",
            });
            if let Ok(mut last) = hub.last.lock() {
                last.insert(topic.to_owned(), tick.clone());
            }
            hub.broadcast(Some(topic), &tick);
            return false;
        }
        _ => {}
    }
    false
}

fn value_number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

/// `/api/toss/stream` SSE. 다른 스트림과 같은 전송 계층(StreamReply)을 쓴다.
pub fn stream_reply(
    client: &Arc<TossLive>,
    code: &str,
    port: u16,
    origin: Option<&str>,
) -> Option<chart_offline_server::StreamReply> {
    let allowed = [
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ];
    if let Some(origin) = origin {
        if !allowed.iter().any(|allowed| allowed == origin) {
            return None;
        }
    }
    let subscriber = hub().subscribe(code, client).ok()?;
    let subscriber = std::sync::Arc::new(std::sync::Mutex::new(Some(subscriber)));
    let write: chart_offline_server::StreamWriter = Box::new(move |writer: &mut dyn Write| {
        let Some(subscriber) = subscriber.lock().ok().and_then(|mut slot| slot.take()) else {
            return Ok(());
        };
        let hub = hub();
        let send = |writer: &mut dyn Write, value: &Value| -> std::io::Result<()> {
            writeln!(writer, "data: {value}\n")?;
            writer.flush()
        };
        let result = (|| {
            if let Some(cached) = &subscriber.cached {
                send(writer, cached)?;
            }
            loop {
                match subscriber.rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(value) => send(writer, &value)?,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        writer.write_all(b": heartbeat\n\n")?;
                        writer.flush()?;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                }
            }
        })();
        hub.unsubscribe(subscriber.id);
        result
    });
    Some(chart_offline_server::StreamReply {
        status: 200,
        headers: vec![
            (
                "Content-Type".to_owned(),
                "text/event-stream; charset=utf-8".to_owned(),
            ),
            ("Cache-Control".to_owned(), "no-cache".to_owned()),
            ("X-Accel-Buffering".to_owned(), "no".to_owned()),
        ],
        write,
    })
}
