//! 순수 Rust HTTP·SSE·WS 전송. 주소와 인증 헤더는 호출자가 지정한다.
use crate::stream::{SseDecoder, SseEvent, TradeConnection};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

pub type Headers = Vec<(String, String)>;
#[derive(Clone, Debug)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Headers,
    pub body: Vec<u8>,
}
#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}
pub trait HttpTransport: Send + Sync {
    fn execute(&self, request: &HttpRequest) -> Result<HttpResponse, &'static str>;
}

/// 기본 헤더를 Python urllib와 맞추고 리다이렉트를 금지한다.
/// 호출자는 별도 접근 정책으로 합성 루프백 주소만 허용할 수 있다.
pub struct RustHttp {
    agent: ureq::Agent,
    loopback_only: bool,
}
impl RustHttp {
    pub fn new(loopback_only: bool) -> Self {
        Self {
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(20))
                .redirects(0)
                .user_agent("")
                .build(),
            loopback_only,
        }
    }
    fn validate(&self, url: &str) -> Result<(), &'static str> {
        validate_url(url, self.loopback_only, false)
    }
    /// 끊긴 SSE를 최대 연결 수만큼 재연결한다. 취소 시 새 연결을 만들지 않는다.
    /// 대기는 주입 시계에 위임하며 인증 헤더는 매 연결마다 호출자가 새로 제공한다.
    pub fn reconnect_sse(
        &self,
        mut request: impl FnMut() -> Result<HttpRequest, &'static str>,
        clock: &dyn crate::client::Clock,
        max_connections: usize,
        cancelled: &std::sync::atomic::AtomicBool,
        mut consume: impl FnMut(SseEvent) -> bool,
    ) -> Result<usize, &'static str> {
        use std::sync::atomic::Ordering;
        let mut connections = 0;
        let mut backoff = 1.0;
        let mut stopped = false;
        while connections < max_connections && !cancelled.load(Ordering::Acquire) {
            let request = request()?;
            connections += 1;
            let result = self.consume_sse(&request, |event| {
                let keep = !cancelled.load(Ordering::Acquire) && consume(event);
                if !keep {
                    stopped = true;
                }
                keep
            });
            if stopped || cancelled.load(Ordering::Acquire) {
                break;
            }
            if let Err(code) = result {
                if code == "endpoint-not-enabled" {
                    return Err(code);
                }
            }
            if connections < max_connections {
                clock.sleep(backoff);
                backoff = (backoff * 2.0).min(30.0);
            }
        }
        Ok(connections)
    }

    /// SSE를 끝까지 순차 소비한다. `false` 반환으로 호출자가 수신을 종료한다.
    pub fn consume_sse(
        &self,
        request: &HttpRequest,
        mut consume: impl FnMut(SseEvent) -> bool,
    ) -> Result<(), &'static str> {
        self.validate(&request.url)?;
        let mut call = self.agent.request(&request.method, &request.url);
        for (name, value) in &request.headers {
            call = call.set(name, value);
        }
        let response = call.call().map_err(|_| "stream-disconnected")?;
        let mut reader = BufReader::new(response.into_reader());
        let mut decoder = SseDecoder::default();
        let mut line = String::new();
        loop {
            line.clear();
            if reader
                .read_line(&mut line)
                .map_err(|_| "stream-disconnected")?
                == 0
            {
                break;
            }
            for event in decoder.push(&line) {
                if !consume(event) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}
impl HttpTransport for RustHttp {
    fn execute(&self, request: &HttpRequest) -> Result<HttpResponse, &'static str> {
        self.validate(&request.url)?;
        let mut call = self.agent.request(&request.method, &request.url);
        for (name, value) in &request.headers {
            call = call.set(name, value);
        }
        let response = if request.body.is_empty() {
            call.call()
        } else {
            call.send_bytes(&request.body)
        };
        let response = match response {
            Ok(response) | Err(ureq::Error::Status(_, response)) => response,
            Err(_) => return Err("network-or-timeout"),
        };
        let status = response.status();
        let mut headers = Vec::new();
        for name in response.headers_names() {
            for value in response.all(&name) {
                headers.push((name.clone(), value.to_owned()));
            }
        }
        let mut body = Vec::new();
        response
            .into_reader()
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut body)
            .map_err(|_| "network-or-timeout")?;
        if body.len() > 16 * 1024 * 1024 {
            return Err("market-response-invalid");
        }
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

pub fn validate_url(value: &str, loopback_only: bool, websocket: bool) -> Result<(), &'static str> {
    let url = url::Url::parse(value).map_err(|_| "endpoint-not-enabled")?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("endpoint-not-enabled");
    }
    if !if websocket {
        matches!(url.scheme(), "ws" | "wss")
    } else {
        matches!(url.scheme(), "http" | "https")
    } {
        return Err("endpoint-not-enabled");
    }
    if matches!(url.port_or_known_default(), Some(8734 | 8735)) {
        return Err("endpoint-not-enabled");
    }
    if loopback_only && !matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "::1")) {
        return Err("endpoint-not-enabled");
    }
    Ok(())
}

pub struct RustWebSocket {
    socket: tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>,
}
impl RustWebSocket {
    pub fn connect(
        url: &str,
        headers: &BTreeMap<String, String>,
        loopback_only: bool,
    ) -> Result<Self, &'static str> {
        use tungstenite::client::IntoClientRequest;
        validate_url(url, loopback_only, true)?;
        let mut request = url
            .into_client_request()
            .map_err(|_| "stream-disconnected")?;
        for (name, value) in headers {
            let name = tungstenite::http::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| "authentication-failed")?;
            let value = tungstenite::http::header::HeaderValue::from_str(value)
                .map_err(|_| "authentication-failed")?;
            request.headers_mut().insert(name, value);
        }
        request.headers_mut().insert(
            "User-Agent",
            tungstenite::http::header::HeaderValue::from_static("Python/3.14 websockets/15.0.1"),
        );
        let (socket, _) = tungstenite::connect(request).map_err(|error| match error {
            tungstenite::Error::Http(response) if response.status().as_u16() == 401 => {
                "authentication-failed"
            }
            tungstenite::Error::Http(response) if response.status().as_u16() == 403 => {
                "permission-or-ip-denied"
            }
            _ => "stream-disconnected",
        })?;
        match socket.get_ref() {
            tungstenite::stream::MaybeTlsStream::Plain(stream) => {
                stream
                    .set_read_timeout(Some(Duration::from_millis(500)))
                    .map_err(|_| "stream-disconnected")?;
            }
            tungstenite::stream::MaybeTlsStream::Rustls(stream) => {
                stream
                    .sock
                    .set_read_timeout(Some(Duration::from_millis(500)))
                    .map_err(|_| "stream-disconnected")?;
            }
            _ => {}
        }
        Ok(Self { socket })
    }
}
impl TradeConnection for RustWebSocket {
    fn send_text(&mut self, text: &str) -> Result<(), &'static str> {
        self.socket
            .send(tungstenite::Message::Text(text.into()))
            .map_err(|_| "stream-disconnected")
    }
    fn receive_text(&mut self) -> Result<Option<String>, &'static str> {
        match self.socket.read() {
            Ok(tungstenite::Message::Text(text)) => Ok(Some(text.to_string())),
            Ok(tungstenite::Message::Close(_)) => Err("stream-disconnected"),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(_) => Err("stream-disconnected"),
        }
    }
    fn close(&mut self) {
        let _ = self.socket.close(None);
    }
}
