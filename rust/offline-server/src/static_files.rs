//! `H`와 `LocalOnlyHTTPMixin`의 정적 파일 분기. 디렉터리 목록은 내보내지 않는다.
use crate::{OfflineServer, Request, Response, security_headers};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

impl OfflineServer {
    /// 호출자가 명시한 정적 폴더만 제공한다. 기본값은 없음이며 API가 먼저 처리된다.
    pub fn with_static_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.static_root = Some(root.into());
        self
    }

    pub(crate) fn finish_static(&self, request: &Request, mut response: Response) -> Response {
        if self.static_root.is_some() && response.status != 0 {
            let normalized = crate::normalize_target(&request.target);
            let path = normalized.split('?').next().unwrap_or("");
            if matches!(path, "/" | "/index.html" | "/data.js" | "/chart-first.html")
                || path.ends_with(".js")
                || path.ends_with(".css")
            {
                // 원본 H.end_headers는 오류와 304에도 보안 헤더 앞에 추가한다.
                let at = response
                    .headers
                    .iter()
                    .position(|(k, _)| k == "X-Content-Type-Options")
                    .unwrap_or(response.headers.len());
                response
                    .headers
                    .insert(at, ("Cache-Control".into(), "no-store".into()));
            }
        }
        response
    }

    pub(crate) fn static_response(&self, request: &Request, target: &str) -> Response {
        let head = request.method == "HEAD";
        let missing = || self.error(404, "File not found", head);
        let raw = target.split(['?', '#']).next().unwrap_or("");
        let decoded = decode_path(raw);
        // 원본 pathlib.resolve()는 NUL을 예외로 끝내 HTTP 바이트를 전혀 보내지 않는다.
        if decoded.contains('\0') {
            return Response {
                status: 0,
                reason: String::new(),
                headers: vec![],
                body: vec![],
            };
        }
        let parts: Vec<_> = decoded
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .collect();
        if parts.iter().any(|p| p.starts_with('.')) {
            return missing();
        }
        let Some(root) = self
            .static_root
            .as_ref()
            .and_then(|p| p.canonicalize().ok())
        else {
            return missing();
        };
        let path = parts
            .iter()
            .fold(root.clone(), |path, part| path.join(part));
        // 루트 밖 symlink는 파일을 열기 전에 거절한다.
        if !path.canonicalize().is_ok_and(|p| p.starts_with(&root)) {
            return missing();
        }
        let mut path = path;
        if path.is_dir() {
            if !raw.ends_with('/') && !raw.ends_with("%2f") && !raw.ends_with("%2F") {
                let suffix = &target[raw.len()..];
                let mut headers = self.standard_headers();
                headers.push(("Location".into(), format!("{raw}/{suffix}")));
                headers.push(("Content-Length".into(), "0".into()));
                security_headers(&mut headers);
                return Response {
                    status: 301,
                    reason: "Moved Permanently".into(),
                    headers,
                    body: vec![],
                };
            }
            let Some(index) = ["index.html", "index.htm"]
                .iter()
                .map(|n| path.join(n))
                .find(|p| p.is_file())
            else {
                return self.error(404, "Directory listing disabled", head);
            };
            path = index;
        } else if decoded.ends_with('/') {
            return missing();
        }
        let Ok(mut file) = File::open(&path) else {
            return missing();
        };
        let Ok(meta) = file.metadata() else {
            return missing();
        };
        if !meta.is_file() {
            return missing();
        }
        let Ok(modified) = meta.modified() else {
            return missing();
        };
        let modified = UNIX_EPOCH
            + Duration::from_secs(
                modified
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
            );
        let mut headers = self.standard_headers();
        if request.header("If-None-Match").is_none()
            && request
                .header("If-Modified-Since")
                .and_then(|s| httpdate::parse_http_date(s).ok())
                .is_some_and(|d| modified <= d)
        {
            security_headers(&mut headers);
            return Response {
                status: 304,
                reason: "Not Modified".into(),
                headers,
                body: vec![],
            };
        }
        headers.push(("Content-type".into(), mime_type(&path).into()));
        headers.push(("Content-Length".into(), meta.len().to_string()));
        headers.push(("Last-Modified".into(), httpdate::fmt_http_date(modified)));
        security_headers(&mut headers);
        let mut body = vec![];
        if !head && file.read_to_end(&mut body).is_err() {
            return missing();
        }
        Response {
            status: 200,
            reason: "OK".into(),
            headers,
            body,
        }
    }
}

fn decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(pair) = bytes.get(i + 1..i + 3)
            && let (Some(hi), Some(lo)) = (
                (pair[0] as char).to_digit(16),
                (pair[1] as char).to_digit(16),
            )
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mime_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" | "map" => "application/json",
        "txt" => "text/plain",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/vnd.microsoft.icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}
