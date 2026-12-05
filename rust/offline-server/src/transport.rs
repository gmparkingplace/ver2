use crate::{
    MAX_COMMAND_BYTES, MAX_SNAPSHOT_BYTES, OfflineServer, Request, control_path, normalize_target,
    parse_length,
};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

impl OfflineServer {
    /// 이미 바인딩한 루프백 소켓을 같은 프로세스에서 처리한다. 포트 0을 지원한다.
    pub fn serve(self: Arc<Self>, listener: TcpListener, stop: Arc<AtomicBool>) -> io::Result<()> {
        serve(self, listener, stop)
    }
}

pub fn serve(
    server: Arc<OfflineServer>,
    listener: TcpListener,
    stop: Arc<AtomicBool>,
) -> io::Result<()> {
    if !listener.local_addr()?.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "loopback listener required",
        ));
    }
    listener.set_nonblocking(true)?;
    let mut workers = Vec::new();
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                // 완료된 연결 스레드는 주기적으로 회수한다.
                let mut remaining = Vec::new();
                for worker in workers.drain(..) {
                    let worker: std::thread::JoinHandle<()> = worker;
                    if worker.is_finished() {
                        let _ = worker.join();
                    } else {
                        remaining.push(worker);
                    }
                }
                workers = remaining;
                let server = server.clone();
                workers.push(std::thread::spawn(move || {
                    let _ = serve_connection(&server, stream);
                }));
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                std::thread::park_timeout(Duration::from_millis(10))
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    for worker in workers {
        let _ = worker.join();
    }
    Ok(())
}

/// 요청 한 건을 처리하고 연결을 닫는다. 원본 HTTP/1.0 기본 종료 계약을 따른다.
pub fn serve_connection(server: &OfflineServer, mut stream: TcpStream) -> io::Result<()> {
    let addr = stream.local_addr()?;
    if !addr.ip().is_loopback() || !stream.peer_addr()?.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "loopback connection required",
        ));
    }
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut head = Vec::new();
    loop {
        let before = head.len();
        let count = reader.by_ref().take(65_537).read_until(b'\n', &mut head)?;
        if count == 0 && head.is_empty() {
            return Ok(());
        }
        if count > 65_536 {
            let response = server.error(
                if before == 0 { 414 } else { 431 },
                if before == 0 {
                    "Request-URI Too Long"
                } else {
                    "Line too long"
                },
                false,
            );
            return stream.write_all(&response.to_bytes());
        }
        if before != 0 && (head[before..] == *b"\r\n" || head[before..] == *b"\n") {
            break;
        }
        if count == 0 || head.iter().filter(|&&b| b == b'\n').count() > 101 {
            return stream.write_all(&server.error(431, "Too many headers", false).to_bytes());
        }
    }
    let mut headers = [httparse::EMPTY_HEADER; 100];
    let mut parsed = httparse::Request::new(&mut headers);
    let request = match parsed.parse(&head) {
        Ok(httparse::Status::Complete(_)) => Request {
            method: parsed.method.unwrap_or("").into(),
            target: parsed.path.unwrap_or("").into(),
            headers: parsed
                .headers
                .iter()
                .map(|h| (h.name.into(), latin1(h.value)))
                .collect(),
            body: Vec::new(),
            peer_ip: stream.peer_addr()?.ip(),
        },
        _ => return stream.write_all(&server.error(400, "Bad request syntax", false).to_bytes()),
    };
    if let Some(response) = server.check_request(&request, addr.port()) {
        return stream.write_all(&server.finish_static(&request, response).to_bytes());
    }
    if let Some(bytes) = server.wire_reply(&request, addr.port()) {
        // 원본 처리기의 상태선·헤더·본문을 재구성 없이 그대로 쓴다.
        stream.write_all(&bytes)?;
        return stream.flush();
    }
    if let Some(reply) = server.stream_reply(&request, addr.port()) {
        // 원본 SSE처럼 Content-Length 없이 헤더를 보낸 뒤 본문을 이어 쓴다.
        let mut head = format!(
            "HTTP/1.0 {} {}\r\n",
            reply.status,
            crate::reason(reply.status)
        )
        .into_bytes();
        for (key, value) in server
            .stream_headers()
            .into_iter()
            .chain(reply.headers.iter().cloned())
        {
            head.extend_from_slice(format!("{key}: {value}\r\n").as_bytes());
        }
        head.extend_from_slice(b"\r\n");
        stream.write_all(&head)?;
        (reply.write)(&mut stream)?;
        return stream.flush();
    }
    let mut request = request;
    let normalized = normalize_target(&request.target);
    let path = control_path(normalized.split('?').next().unwrap_or(""));
    let limit = if request.method == "POST" && path.starts_with("/api/control/") {
        if request.header("X-Chart-Control") != Some("1") {
            0
        } else if matches!(path, "/api/control/poll" | "/api/control/result") {
            MAX_SNAPSHOT_BYTES
        } else {
            MAX_COMMAND_BYTES
        }
    } else {
        server.service.as_ref().map_or(0, |routes| {
            routes.body_limit(&request, crate::service_target(&normalized).0, addr.port())
        })
    };
    if let Some(length) = request
        .header("Content-Length")
        .and_then(parse_length)
        .filter(|&n| n > 0 && n <= limit)
    {
        // rfile.read(n)은 정상이든 짧은 EOF든 받은 바이트만 돌려준다. 덜 온 채
        // 열린 연결은 기존처럼 시간 제한에서 거절하고, 상한 밖은 읽지 않는다.
        if let Err(error) = reader.take(length as u64).read_to_end(&mut request.body) {
            if !matches!(
                error.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) {
                return Err(error);
            }
            request.body.clear();
        }
    }
    let response = server.handle(request, addr.port());
    if response.status == 0 {
        // 원본 처리기 예외 전파 자리: 상태 줄·헤더·본문 없이 연결만 닫는다.
        return Ok(());
    }
    stream.write_all(&response.to_bytes())
}
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}
