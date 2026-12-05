//! 내보내기: 현재 화면 PNG(WebKitGTK 스냅샷)와 서버 자료 CSV.
//!
//! PNG는 wry 가 만든 WebKitGTK 뷰에서 `webkit_web_view_get_snapshot`(보이는 영역)을
//! 호출해 cairo 서피스를 PNG로 쓴다. 화면 캡처를 위해 X11 스크린샷을 쓰지 않는다.
//! CSV는 자식 Rust 서버의 HTTP 응답(기본 `/api/package`)을 받아 key,value 행으로
//! 펼쳐 쓴다. 출력 폴더는 `--export-dir`로만 받는다.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};

use crate::log;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Png,
    Csv,
}

impl ExportKind {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "png" => Some(Self::Png),
            "csv" => Some(Self::Csv),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Csv => "csv",
        }
    }
}

/// 같은 실행 안에서 PNG·CSV 파일 이름을 묶는 태그(밀리초-프로세스 id).
pub fn new_tag() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0);
    format!("{millis}-{}", std::process::id())
}

/// 보이는 영역 스냅샷을 비동기로 요청한다. 완료·실패는 로그로만 남긴다.
pub fn start_png(webview: &webkit2gtk::WebView, dir: &Path, tag: &str) {
    let path = dir.join(format!("screen-{tag}.png"));
    log::info(format!("내보내기 PNG 요청 path={}", path.display()));
    let path_for_callback = path.clone();
    webview.snapshot(
        SnapshotRegion::Visible,
        SnapshotOptions::NONE,
        None::<&webkit2gtk::gio::Cancellable>,
        move |result| match result {
            Ok(surface) => {
                let mut file = match File::create(&path_for_callback) {
                    Ok(file) => file,
                    Err(err) => {
                        log::error(format!(
                            "내보내기 PNG 실패 path={} 오류={err}",
                            path_for_callback.display()
                        ));
                        return;
                    }
                };
                match surface.write_to_png(&mut file) {
                    Ok(()) => {
                        if let Err(err) = file.flush() {
                            log::error(format!(
                                "내보내기 PNG flush 실패 path={} 오류={err}",
                                path_for_callback.display()
                            ));
                            return;
                        }
                        match fs::metadata(&path_for_callback) {
                            Ok(meta) => log::info(format!(
                                "내보내기 PNG 완료 path={} bytes={}",
                                path_for_callback.display(),
                                meta.len()
                            )),
                            Err(err) => log::error(format!(
                                "내보내기 PNG 크기 확인 실패 path={} 오류={err}",
                                path_for_callback.display()
                            )),
                        }
                    }
                    Err(err) => log::error(format!(
                        "내보내기 PNG 쓰기 실패 path={} 오류={err}",
                        path_for_callback.display()
                    )),
                }
            }
            Err(err) => log::error(format!("내보내기 PNG 스냅샷 실패: {err}")),
        },
    );
}

/// 서버 HTTP 응답을 CSV로 쓴다. 반환값은 (경로, 바이트, 행 수).
pub fn write_csv(
    server_url: &str,
    endpoint: &str,
    dir: &Path,
    tag: &str,
) -> Result<(PathBuf, u64, usize), String> {
    let body = http_get(server_url, endpoint)?;
    let value: serde_json::Value = serde_json::from_str(&body).map_err(|err| {
        format!(
            "서버 응답이 JSON 이 아닙니다: {err} (앞 200바이트: {:?})",
            truncate(&body, 200)
        )
    })?;
    let mut rows = Vec::new();
    flatten_json(&value, "", &mut rows);
    if rows.is_empty() {
        return Err("서버 응답에서 CSV로 만들 값이 없습니다".to_owned());
    }
    let mut text = String::from("key,value\n");
    for (key, value) in &rows {
        text.push_str(&csv_field(key));
        text.push(',');
        text.push_str(&csv_field(value));
        text.push('\n');
    }
    let path = dir.join(format!("data-{tag}.csv"));
    fs::write(&path, text.as_bytes())
        .map_err(|err| format!("CSV 파일을 쓰지 못했습니다: {}: {err}", path.display()))?;
    let bytes = fs::metadata(&path)
        .map_err(|err| format!("CSV 크기를 확인하지 못했습니다: {err}"))?
        .len();
    Ok((path, bytes, rows.len()))
}

/// 서버 기준 주소에 HTTP/1.0 GET을 보내 본문을 읽는다. 루프백 서버 전용.
fn http_get(server_url: &str, endpoint: &str) -> Result<String, String> {
    let rest = server_url
        .strip_prefix("http://")
        .ok_or_else(|| format!("서버 주소가 http:// 가 아닙니다: {server_url}"))?;
    let (host, port) = split_host_port(rest)?;
    let host = if host == "localhost" {
        "127.0.0.1".to_owned()
    } else {
        host
    };
    let address = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let target = address
        .to_socket_addrs()
        .map_err(|err| format!("서버 주소를 해석하지 못했습니다: {err}"))?
        .next()
        .ok_or_else(|| "서버 주소에 해당하는 소켓 주소가 없습니다".to_owned())?;
    let mut stream = TcpStream::connect_timeout(&target, CONNECT_TIMEOUT)
        .map_err(|err| format!("서버에 연결하지 못했습니다({address}): {err}"))?;
    stream
        .set_read_timeout(Some(READ_TIMEOUT))
        .map_err(|err| format!("읽기 제한 시간을 설정하지 못했습니다: {err}"))?;
    let request =
        format!("GET {endpoint} HTTP/1.0\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|err| format!("서버 요청을 보내지 못했습니다: {err}"))?;
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|err| format!("서버 응답을 읽지 못했습니다: {err}"))?;
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| "서버 응답에 헤더 구분자가 없습니다".to_owned())?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let status = head.lines().next().unwrap_or("");
    if !status.contains(" 200 ") {
        return Err(format!("서버가 200 이 아닌 응답을 보냈습니다: {status}"));
    }
    Ok(String::from_utf8_lossy(&raw[split + 4..]).into_owned())
}

fn split_host_port(rest: &str) -> Result<(String, u16), String> {
    let rest = rest.trim_end_matches('/');
    if let Some(after_bracket) = rest.strip_prefix('[') {
        let (inner, tail) = after_bracket
            .split_once(']')
            .ok_or_else(|| "IPv6 주소의 대괄호가 닫히지 않았습니다".to_owned())?;
        let port = tail
            .strip_prefix(':')
            .ok_or_else(|| "포트가 없습니다".to_owned())?;
        let port = port
            .parse::<u16>()
            .map_err(|_| format!("포트가 정수가 아닙니다: {port:?}"))?;
        return Ok((inner.to_owned(), port));
    }
    let (host, port) = rest
        .rsplit_once(':')
        .ok_or_else(|| "호스트:포트 형식이 아닙니다".to_owned())?;
    let port = port
        .parse::<u16>()
        .map_err(|_| format!("포트가 정수가 아닙니다: {port:?}"))?;
    Ok((host.to_owned(), port))
}

fn flatten_json(value: &serde_json::Value, prefix: &str, rows: &mut Vec<(String, String)>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_json(value, &path, rows);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, value) in items.iter().enumerate() {
                flatten_json(value, &format!("{prefix}[{index}]"), rows);
            }
        }
        other => rows.push((prefix.to_owned(), scalar_text(other))),
    }
}

fn scalar_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "null".to_owned(),
        serde_json::Value::Bool(value) => value.to_string(),
        serde_json::Value::Number(value) => value.to_string(),
        serde_json::Value::String(value) => value.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

fn truncate(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        text.to_owned()
    } else {
        let mut end = limit;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &text[..end])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn flattens_package_json() {
        let value: serde_json::Value =
            serde_json::from_str(r#"{"app":"chart-assistant","version":"0.6.3","mode":"offline"}"#)
                .expect("json");
        let mut rows = Vec::new();
        flatten_json(&value, "", &mut rows);
        assert_eq!(
            rows,
            vec![
                ("app".to_owned(), "chart-assistant".to_owned()),
                ("mode".to_owned(), "offline".to_owned()),
                ("version".to_owned(), "0.6.3".to_owned()),
            ]
        );
    }

    #[test]
    fn flattens_nested_and_array_values() {
        let value: serde_json::Value =
            serde_json::from_str(r#"{"a":{"b":[1,true,null]}}"#).expect("json");
        let mut rows = Vec::new();
        flatten_json(&value, "", &mut rows);
        assert_eq!(
            rows,
            vec![
                ("a.b[0]".to_owned(), "1".to_owned()),
                ("a.b[1]".to_owned(), "true".to_owned()),
                ("a.b[2]".to_owned(), "null".to_owned()),
            ]
        );
    }

    #[test]
    fn escapes_csv_fields() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("a\nb"), "\"a\nb\"");
    }

    #[test]
    fn parses_export_kinds() {
        assert_eq!(ExportKind::parse("png"), Some(ExportKind::Png));
        assert_eq!(ExportKind::parse("csv"), Some(ExportKind::Csv));
        assert_eq!(ExportKind::parse("pdf"), None);
    }

    #[test]
    fn http_get_reads_local_response() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("리스너");
        let port = listener.local_addr().expect("주소").port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("연결");
            let mut request = [0u8; 512];
            let _ = stream.read(&mut request);
            let body = r#"{"app":"chart-assistant","version":"0.6.3","mode":"offline"}"#;
            let response = format!(
                "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).expect("응답");
        });
        let url = format!("http://127.0.0.1:{port}");
        let body = http_get(&url, "/api/package").expect("GET");
        handle.join().expect("스레드");
        assert_eq!(
            body,
            r#"{"app":"chart-assistant","version":"0.6.3","mode":"offline"}"#
        );
    }

    #[test]
    fn http_get_rejects_non_200() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("리스너");
        let port = listener.local_addr().expect("주소").port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("연결");
            let mut request = [0u8; 512];
            let _ = stream.read(&mut request);
            stream
                .write_all(b"HTTP/1.0 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n")
                .expect("응답");
        });
        let url = format!("http://127.0.0.1:{port}");
        let err = http_get(&url, "/api/package").expect_err("503은 실패");
        handle.join().expect("스레드");
        assert!(err.contains("503"), "{err}");
    }

    #[test]
    fn csv_written_to_disk() {
        let dir =
            std::env::temp_dir().join(format!("chart-desktop-export-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("폴더");
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("리스너");
        let port = listener.local_addr().expect("주소").port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("연결");
            let mut request = [0u8; 512];
            let _ = stream.read(&mut request);
            let body = r#"{"app":"chart-assistant","version":"0.6.3","mode":"offline"}"#;
            let response = format!(
                "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).expect("응답");
        });
        let url = format!("http://127.0.0.1:{port}");
        let (path, bytes, rows) = write_csv(&url, "/api/package", &dir, "test").expect("CSV");
        handle.join().expect("스레드");
        assert_eq!(rows, 3);
        assert!(bytes > 0);
        let text = std::fs::read_to_string(&path).expect("읽기");
        assert_eq!(text.lines().next(), Some("key,value"));
        assert!(text.contains("app,chart-assistant"), "{text}");
        assert!(text.contains("version,0.6.3"), "{text}");
        assert!(text.contains("mode,offline"), "{text}");
        std::fs::remove_file(&path).ok();
    }
}
