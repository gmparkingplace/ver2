//! 공유 실시간 허브의 결정적 상태와 하향 SSE 인코더.
//!
//! 상향 소켓 구현은 `TradeConnection`으로 주입한다. 이 모듈은 인증 정보나
//! 기본 호스트를 소유하지 않는다. `close`와 마지막 구독 해제는 소켓을 정리한다.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub type ListenerId = u64;
pub const LISTENER_CAPACITY: usize = 32;
pub const MAX_TOPICS: usize = 20;
pub const FRESH_SECONDS: f64 = 15.0;

/// 상향 소켓의 최소 계약. 읽기 시간 제한과 인증은 연결 생성자가 설정한다.
pub trait TradeConnection: Send {
    fn send_text(&mut self, text: &str) -> Result<(), &'static str>;
    fn receive_text(&mut self) -> Result<Option<String>, &'static str>;
    fn close(&mut self);
}

#[derive(Clone, Debug)]
struct Listener {
    topic: String,
    pending: VecDeque<Value>,
}

/// 상태 전이 한 번씩 실행하는 허브. 시각·재접속 지터는 호출자가 주입한다.
///
/// 배경 작업자가 임의로 수명을 연장하지 않으며 소유자가 주기적으로
/// `drive`를 호출한다. 마지막 구독 해제나 드롭 시 상향 연결을 닫는다.
pub struct TradeHub {
    listeners: BTreeMap<ListenerId, Listener>,
    next_listener: ListenerId,
    last: BTreeMap<String, (Value, f64)>,
    accepted: BTreeSet<String>,
    declared: Option<BTreeSet<String>>,
    socket: Option<Box<dyn TradeConnection>>,
    pub status: &'static str,
    backoff: f64,
    retry_at: f64,
    heartbeat: f64,
    closed: bool,
}

impl Default for TradeHub {
    fn default() -> Self {
        Self {
            listeners: BTreeMap::new(),
            next_listener: 0,
            last: BTreeMap::new(),
            accepted: BTreeSet::new(),
            declared: None,
            socket: None,
            status: "idle",
            backoff: 1.0,
            retry_at: 0.0,
            heartbeat: 0.0,
            closed: false,
        }
    }
}

impl TradeHub {
    pub fn subscribe(&mut self, code: &str) -> Result<ListenerId, &'static str> {
        if self.closed {
            return Err("stream-closed");
        }
        let topic = crate::symbol::topic_for(code)?;
        let mut topics = self.topics();
        topics.insert(topic.clone());
        if topics.len() > MAX_TOPICS {
            return Err("subscription-limit");
        }
        let id = self.next_listener;
        self.next_listener = self
            .next_listener
            .checked_add(1)
            .ok_or("subscription-limit")?;
        let state = if self.status == "connected" && self.accepted.contains(&topic) {
            "subscribed"
        } else {
            "connecting"
        };
        let mut pending = VecDeque::from([json!({"kind":"status", "state":state})]);
        if let Some((value, _)) = self.last.get(&topic) {
            let mut cached = value.clone();
            cached["cached"] = json!(true);
            pending.push_back(cached);
        }
        self.listeners.insert(id, Listener { topic, pending });
        Ok(id)
    }

    pub fn unsubscribe(&mut self, id: ListenerId) {
        self.listeners.remove(&id);
        if self.listeners.is_empty() {
            self.disconnect();
            self.status = "idle";
        }
    }

    pub fn topics(&self) -> BTreeSet<String> {
        self.listeners
            .values()
            .map(|value| value.topic.clone())
            .collect()
    }

    pub fn poll(&mut self, id: ListenerId) -> Option<Value> {
        self.listeners.get_mut(&id)?.pending.pop_front()
    }

    /// 마지막 체결은 만료되어도 지우지 않는다. 신선 여부를 별도 필드로 판정한다.
    pub fn last_trade(&self, code: &str, now: f64) -> Result<Option<(Value, bool)>, &'static str> {
        let topic = crate::symbol::topic_for(code)?;
        Ok(self.last.get(&topic).map(|(value, received)| {
            let age = now - received;
            (value.clone(), (0.0..FRESH_SECONDS).contains(&age))
        }))
    }

    pub fn next_retry_at(&self) -> f64 {
        self.retry_at
    }

    pub fn attach(&mut self, socket: Box<dyn TradeConnection>, now: f64) {
        self.disconnect();
        self.socket = Some(socket);
        self.status = "connected";
        self.heartbeat = now;
    }

    /// 연결 실패를 원본처럼 1,2,4,8,16,30초+지터로 재접속 예약한다.
    /// 인증 갱신은 호출자가 제어된 오류를 보고 처리한다.
    pub fn connection_failed(&mut self, code: &'static str, now: f64, jitter: f64) {
        self.disconnect();
        self.status = "reconnecting";
        self.publish(
            json!({"kind":"status","state":"reconnecting","code":code}),
            None,
        );
        self.retry_at = now + self.backoff + jitter.clamp(0.0, 1.0);
        self.backoff = (self.backoff * 2.0).min(30.0);
    }

    /// 연결 생성 전 상태를 발행한다. 호출자는 `now >= next_retry_at()`일 때만 연결한다.
    pub fn begin_connect(&mut self, now: f64) -> bool {
        if self.closed || self.listeners.is_empty() || self.socket.is_some() || now < self.retry_at
        {
            return false;
        }
        self.publish(json!({"kind":"status","state":"connecting"}), None);
        true
    }

    /// 구독 변화·60초 심장박동·수신 한 건을 처리한다. `None` 수신은 시간 제한이다.
    pub fn drive(&mut self, now: f64, received_at: &str) -> Result<(), &'static str> {
        if self.closed || self.listeners.is_empty() {
            self.disconnect();
            self.status = "idle";
            return Ok(());
        }
        let topics = self.topics();
        let Some(socket) = self.socket.as_mut() else {
            return Ok(());
        };
        if self.declared.as_ref() != Some(&topics) {
            let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for topic in &topics {
                let Some((channel, code)) = topic.rsplit_once(':') else {
                    continue;
                };
                groups
                    .entry(channel.to_owned())
                    .or_default()
                    .push(code.to_owned());
            }
            let declarations: Vec<Value> = groups
                .into_iter()
                .map(|(kind, codes)| json!({"type":kind,"codes":codes}))
                .collect();
            // Python json.dumps의 기본 공백까지 보존한다.
            let text = python_json_spaces(&json!(declarations));
            socket.send_text(&text)?;
            self.declared = Some(topics);
        }
        if now - self.heartbeat >= 60.0 {
            socket.send_text("PING")?;
            self.heartbeat = now;
        }
        if let Some(text) = socket.receive_text()? {
            let message: Value = serde_json::from_str(&text).map_err(|_| "stream-disconnected")?;
            self.ingest(&message, now, received_at)?;
        }
        Ok(())
    }

    pub fn ingest(
        &mut self,
        message: &Value,
        now: f64,
        received_at: &str,
    ) -> Result<(), &'static str> {
        match message.get("type").and_then(Value::as_str) {
            Some("subscriptions") => {
                self.backoff = 1.0;
                self.accepted = message
                    .get("subscribed")
                    .and_then(Value::as_array)
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                for topic in self.accepted.clone() {
                    self.publish(json!({"kind":"status","state":"subscribed"}), Some(&topic));
                }
                if let Some(rejected) = message.get("rejected").and_then(Value::as_array) {
                    for value in rejected {
                        let target = value.get("target").and_then(Value::as_str);
                        self.publish(json!({"kind":"status","state":"rejected","code":"subscription-rejected"}), target);
                    }
                }
            }
            Some("error") => return Err("stream-server-error"),
            _ => {
                let Some(tick) = normalize_trade(message, received_at) else {
                    return Ok(());
                };
                let Some(topic) = tick.get("topic").and_then(Value::as_str) else {
                    return Ok(());
                };
                if !self.topics().contains(topic) {
                    return Ok(());
                }
                if let Some((previous, _)) = self.last.get(topic) {
                    let current = timestamp(&tick["timestamp"]);
                    let old = timestamp(&previous["timestamp"]);
                    if current < old {
                        return Ok(());
                    }
                }
                self.last.insert(topic.to_owned(), (tick.clone(), now));
                self.publish(tick.clone(), Some(topic));
            }
        }
        Ok(())
    }

    pub fn close(&mut self) {
        self.disconnect();
        self.listeners.clear();
        self.closed = true;
        self.status = "idle";
    }

    fn disconnect(&mut self) {
        if let Some(mut socket) = self.socket.take() {
            socket.close();
        }
        self.accepted.clear();
        self.declared = None;
    }

    fn publish(&mut self, value: Value, topic: Option<&str>) {
        for listener in self.listeners.values_mut() {
            if topic.is_some_and(|topic| topic != listener.topic) {
                continue;
            }
            if listener.pending.len() >= LISTENER_CAPACITY {
                listener.pending.pop_front();
            }
            listener.pending.push_back(value.clone());
        }
    }
}
impl Drop for TradeHub {
    fn drop(&mut self) {
        self.close();
    }
}

fn timestamp(value: &Value) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?).ok()
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .or_else(|| {
            value
                .as_bool()
                .map(|boolean| if boolean { 1.0 } else { 0.0 })
        })
}

/// 원본 `normalize_trade`. 오류 입력은 공개하지 않고 버린다.
pub fn normalize_trade(message: &Value, received_at: &str) -> Option<Value> {
    if message.get("type")?.as_str()? != "message" {
        return None;
    }
    let topic = message.get("topic")?.as_str()?;
    if !topic.starts_with("trade:kr:") && !topic.starts_with("trade:us:") {
        return None;
    }
    let data = message.get("data")?;
    let price = number(data.get("price")?)?;
    let volume = number(data.get("volume")?)?;
    let stamp = data.get("timestamp")?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(stamp).ok()?;
    if !price.is_finite() || price <= 0.0 || !volume.is_finite() || volume < 0.0 {
        return None;
    }
    let currency = data.get("currency")?.as_str()?;
    if !matches!(currency, "KRW" | "USD") {
        return None;
    }
    Some(
        json!({"kind":"trade","topic":topic,"price":price,"volume":volume,
        "timestamp":stamp,"currency":currency,"receivedAt":received_at,"source":"toss-websocket"}),
    )
}

/// 하향 SSE 이벤트 한 건. 연결 상태와 체결 모두 같은 자료 형식을 쓴다.
pub fn encode_sse(value: &Value) -> String {
    format!("data: {}\n\n", python_json_spaces(value))
}

/// SSE의 여러 줄 data와 주석·id·retry를 보존하는 순차 파서.
#[derive(Default)]
pub struct SseDecoder {
    buffered: String,
    data: Vec<String>,
    event: Option<String>,
    id: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseEvent {
    pub data: String,
    pub event: Option<String>,
    pub id: Option<String>,
}
impl SseDecoder {
    pub fn push(&mut self, chunk: &str) -> Vec<SseEvent> {
        self.buffered.push_str(chunk);
        let mut events = Vec::new();
        while let Some(end) = self.buffered.find('\n') {
            let line = self.buffered[..end].trim_end_matches('\r').to_owned();
            self.buffered.drain(..=end);
            if line.is_empty() {
                if !self.data.is_empty() {
                    events.push(SseEvent {
                        data: self.data.join("\n"),
                        event: self.event.take(),
                        id: self.id.clone(),
                    });
                    self.data.clear();
                }
                self.event = None;
                continue;
            }
            if line.starts_with(':') {
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((&line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "data" => self.data.push(value.to_owned()),
                "event" => self.event = Some(value.to_owned()),
                "id" if !value.contains('\0') => self.id = Some(value.to_owned()),
                _ => {}
            }
        }
        events
    }
}

fn python_json_spaces(value: &Value) -> String {
    match value {
        Value::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(python_json_spaces)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(values) => format!(
            "{{{}}}",
            values
                .iter()
                .map(|(key, value)| {
                    format!(
                        "{}: {}",
                        serde_json::to_string(key).unwrap_or_default(),
                        python_json_spaces(value)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tick(stamp: &str) -> Value {
        json!({"type":"message","topic":"trade:us:NVDA","data":{
        "price":"100","volume":2,"timestamp":stamp,"currency":"USD"}})
    }

    #[test]
    fn 체결_신선도_경계와_지난_체결을_구별한다() {
        let mut hub = TradeHub::default();
        let id = hub.subscribe("NVDA").unwrap();
        assert_eq!(
            hub.poll(id),
            Some(json!({"kind":"status","state":"connecting"}))
        );
        hub.ingest(
            &tick("2026-12-01T10:00:00Z"),
            100.0,
            "2026-12-01T10:00:00+00:00",
        )
        .unwrap();
        assert!(hub.last_trade("NVDA", 114.999999).unwrap().unwrap().1);
        assert!(!hub.last_trade("NVDA", 115.0).unwrap().unwrap().1);
        assert!(!hub.last_trade("NVDA", 115.000001).unwrap().unwrap().1);
        hub.ingest(&tick("2026-12-01T09:59:59Z"), 120.0, "나중")
            .unwrap();
        assert_eq!(
            hub.last_trade("NVDA", 120.0).unwrap().unwrap().0["receivedAt"],
            "2026-12-01T10:00:00+00:00"
        );
    }

    #[test]
    fn 구독_제한은_구독자_수가_아닌_주제_수다() {
        let mut hub = TradeHub::default();
        for _ in 0..40 {
            hub.subscribe("NVDA").unwrap();
        }
        for index in 0..19 {
            hub.subscribe(&format!("T{index}")).unwrap();
        }
        assert_eq!(hub.subscribe("OVER"), Err("subscription-limit"));
        hub.close();
        assert_eq!(hub.subscribe("NVDA"), Err("stream-closed"));
    }

    #[test]
    fn 큐가_차면_오래된_항목만_버린다() {
        let mut hub = TradeHub::default();
        let id = hub.subscribe("NVDA").unwrap();
        for index in 0..40 {
            hub.publish(json!(index), None);
        }
        assert_eq!(hub.poll(id), Some(json!(8)));
    }

    #[test]
    fn 재접속_백오프와_승인_초기화를_확인한다() {
        let mut hub = TradeHub::default();
        hub.subscribe("NVDA").unwrap();
        hub.connection_failed("stream-disconnected", 100.0, 0.25);
        assert_eq!(hub.next_retry_at(), 101.25);
        assert!(!hub.begin_connect(101.0));
        assert!(hub.begin_connect(101.25));
        hub.connection_failed("stream-disconnected", 101.25, 0.25);
        assert_eq!(hub.next_retry_at(), 103.5);
        hub.ingest(
            &json!({"type":"subscriptions","subscribed":["trade:us:NVDA"]}),
            0.0,
            "",
        )
        .unwrap();
        hub.connection_failed("stream-disconnected", 200.0, 0.25);
        assert_eq!(hub.next_retry_at(), 201.25);
    }

    #[test]
    fn 여러_줄과_분할된_sse를_합친다() {
        let mut decoder = SseDecoder::default();
        assert!(decoder.push(": 주석\nid: 1\ndata: 가").is_empty());
        assert_eq!(
            decoder.push("\r\ndata: 나\n\n"),
            vec![SseEvent {
                data: "가\n나".into(),
                event: None,
                id: Some("1".into())
            }]
        );
    }
}
