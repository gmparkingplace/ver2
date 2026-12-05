//! 프록시 환경변수를 사용하지 않고 검증한 루프백 주소에만 연결한다.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct BaseUrl {
    host: String,
    port: u16,
    authority: String,
}
#[derive(Debug)]
pub enum HttpError {
    Status(u16),
    Unavailable,
    InvalidJson(String),
    Security(String),
}
impl BaseUrl {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let raw = raw.trim_end_matches('/');
        let (scheme, rest) = raw
            .split_once("://")
            .ok_or("Only a local chart server URL is allowed")?;
        if !scheme.eq_ignore_ascii_case("http") {
            return Err("Only a local chart server URL is allowed".into());
        }
        if rest.contains(['/', '@', '?', '#', '\\', '\r', '\n', '\t', ' ']) {
            return Err("Only a local chart server URL is allowed".into());
        }
        let (host, port) = if let Some((host, port)) = rest.split_once(':') {
            (
                host,
                if port.is_empty() {
                    80
                } else {
                    port.parse::<u16>()
                        .map_err(|_| "Port could not be cast to integer value")?
                },
            )
        } else {
            (rest, 80)
        };
        let host = host.to_ascii_lowercase();
        if !matches!(host.as_str(), "127.0.0.1" | "localhost") {
            return Err("Only a local chart server URL is allowed".into());
        }
        Ok(Self {
            host,
            port,
            authority: rest.into(),
        })
    }
    pub fn request(
        &self,
        path: &str,
        body: Option<&str>,
        headers: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<crate::json::Value, HttpError> {
        let bytes = self.raw(path, body, headers, timeout)?;
        let s = String::from_utf8(bytes).map_err(|e| HttpError::InvalidJson(e.to_string()))?;
        crate::json::parse(s.trim_start_matches('\u{feff}')).map_err(HttpError::InvalidJson)
    }
    fn raw(
        &self,
        path: &str,
        body: Option<&str>,
        headers: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<Vec<u8>, HttpError> {
        if !path.starts_with('/') || path.contains(['\r', '\n', ' ']) {
            return Err(HttpError::Security("Invalid local request target".into()));
        }
        let addresses: Vec<SocketAddr> = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|_| HttpError::Unavailable)?
            .collect();
        if addresses.is_empty() || addresses.iter().any(|a| !a.ip().is_loopback()) {
            return Err(HttpError::Security(
                "Only a local chart server URL is allowed".into(),
            ));
        }
        let mut stream = None;
        for addr in addresses {
            if let Ok(s) = TcpStream::connect_timeout(&addr, timeout) {
                stream = Some(s);
                break;
            }
        }
        let mut stream = stream.ok_or(HttpError::Unavailable)?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|_| HttpError::Unavailable)?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|_| HttpError::Unavailable)?;
        let mut req=format!("{} {path} HTTP/1.1\r\nAccept-Encoding: identity\r\nHost: {}\r\nUser-Agent: chartctl-rust/0.1\r\nConnection: close\r\n",if body.is_some(){"POST"}else{"GET"},self.authority);
        if let Some(body) = body {
            req.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        for (k, v) in headers {
            if v.contains(['\r', '\n']) {
                return Err(HttpError::Security("Invalid local header value".into()));
            }
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        if let Some(body) = body {
            req.push_str(body);
        }
        stream
            .write_all(req.as_bytes())
            .map_err(|_| HttpError::Unavailable)?;
        let mut response = Vec::new();
        let mut buf = [0; 8192];
        let mut head_end = None;
        let mut length = None;
        let mut chunked = false;
        loop {
            // Python urlopen과 같이 각 소켓 읽기의 유휴 제한을 유지한다.
            let n = stream.read(&mut buf).map_err(|_| HttpError::Unavailable)?;
            if n == 0 {
                break;
            }
            response.extend_from_slice(&buf[..n]);
            if response.len() > 64 * 1024 * 1024 {
                return Err(HttpError::Security(
                    "Local response exceeds 64 MiB safety limit".into(),
                ));
            }
            if head_end.is_none() {
                if let Some(pos) = response.windows(4).position(|w| w == b"\r\n\r\n") {
                    let end = pos + 4;
                    let text = std::str::from_utf8(&response[..pos])
                        .map_err(|_| HttpError::Unavailable)?;
                    let mut lines = text.split("\r\n");
                    let status = lines
                        .next()
                        .and_then(|s| s.split_whitespace().nth(1))
                        .and_then(|s| s.parse::<u16>().ok())
                        .ok_or(HttpError::Unavailable)?;
                    // 리디렉션은 외부 여부와 무관하게 따라가지 않는다. 자격·세션 유출을 막는다.
                    if status >= 300 {
                        return Err(HttpError::Status(status));
                    }
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.eq_ignore_ascii_case("content-length") {
                                length = Some(
                                    v.trim()
                                        .parse::<usize>()
                                        .map_err(|_| HttpError::Unavailable)?,
                                );
                            }
                            if k.eq_ignore_ascii_case("transfer-encoding")
                                && v.trim().eq_ignore_ascii_case("chunked")
                            {
                                chunked = true;
                            }
                        }
                    }
                    head_end = Some(end);
                }
            }
            if let Some(end) = head_end {
                if chunked {
                    if let Some(bytes) = unchunk(&response[end..])? {
                        return Ok(bytes);
                    }
                } else if let Some(n) = length {
                    if response.len() - end >= n {
                        return Ok(response[end..end + n].to_vec());
                    }
                }
            }
        }
        let end = head_end.ok_or(HttpError::Unavailable)?;
        if chunked {
            return unchunk(&response[end..])?.ok_or(HttpError::Unavailable);
        }
        if length.is_some_and(|n| response.len() - end < n) {
            return Err(HttpError::Unavailable);
        }
        Ok(response[end..].to_vec())
    }
}
fn unchunk(raw: &[u8]) -> Result<Option<Vec<u8>>, HttpError> {
    let mut out = vec![];
    let mut i = 0;
    loop {
        let Some(n) = raw[i..].windows(2).position(|w| w == b"\r\n") else {
            return Ok(None);
        };
        let size = std::str::from_utf8(&raw[i..i + n])
            .map_err(|_| HttpError::Unavailable)?
            .split(';')
            .next()
            .ok_or(HttpError::Unavailable)?;
        let size = usize::from_str_radix(size.trim(), 16).map_err(|_| HttpError::Unavailable)?;
        i += n + 2;
        if size == 0 {
            if raw.get(i..i + 2) == Some(b"\r\n") || raw[i..].windows(4).any(|w| w == b"\r\n\r\n") {
                return Ok(Some(out));
            }
            return Ok(None);
        }
        let Some(end) = i.checked_add(size) else {
            return Err(HttpError::Unavailable);
        };
        let Some(next) = end.checked_add(2) else {
            return Err(HttpError::Unavailable);
        };
        if raw.len() < next {
            return Ok(None);
        }
        if &raw[end..end + 2] != b"\r\n" {
            return Err(HttpError::Unavailable);
        }
        out.extend_from_slice(&raw[i..end]);
        i = end + 2;
    }
}
pub fn quote(s: &str, safe_slash: bool) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || (safe_slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn url_boundary() {
        for s in [
            "https://127.0.0.1",
            "http://127.1",
            "http://[::1]",
            "http://localhost.evil",
            "http://user@localhost",
            "http://localhost/path",
            "http://localhost?x",
            "http://localhost#x",
            "http://localhost\\evil",
        ] {
            assert!(BaseUrl::parse(s).is_err(), "{s}");
        }
        for s in [
            "http://127.0.0.1:8735///",
            "http://localhost",
            "http://LOCALHOST:80",
        ] {
            assert!(BaseUrl::parse(s).is_ok(), "{s}");
        }
    }
    #[test]
    fn percent() {
        assert_eq!(quote("가 /+?", true), "%EA%B0%80%20/%2B%3F");
        assert_eq!(quote("a/b", false), "a%2Fb");
    }
    #[test]
    fn chunks() {
        assert_eq!(
            unchunk(b"3\r\nabc\r\n0\r\n\r\n").unwrap(),
            Some(b"abc".to_vec())
        );
        assert_eq!(unchunk(b"3\r\nab").unwrap(), None);
    }
}
