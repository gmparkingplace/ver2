//! 표시 페이지: `--page` 로컬 HTML 또는 내장 최소 HTML.
//!
//! 업무 로직 JS를 새로 작성하지 않는다는 제약에 따라 내장 HTML에는
//! 스크립트가 없다. 서버 주소는 텍스트로만 보여 준다.
//!
//! `--page` 로컬 HTML은 `file://` 대신 **전용 스킴 `chart://localhost/<파일>`** 으로
//! 띄운다. WebKitGTK에서 `file://` 페이지의 `fetch()`가 CORS로 막혀 렌더러의
//! ES 모듈·wasm(`pkg/renderer.js`, `pkg/renderer_bg.wasm`)을 읽지 못했기 때문이다
//! (실측: `failed to fetch Wasm: 0 fetching 'file:///…/renderer_bg.wasm'`).
//! 스킴은 페이지 파일이 있는 폴더만 읽고 `..` 탈출·폴더 밖 경로는 거부한다.
//! 파일 주소 뒤에는 `?server=<서버 주소>` 질의가 붙는다.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

pub const PAGE_SCHEME: &str = "chart";

pub fn builtin_html(server_url: Option<&str>) -> String {
    let url = match server_url {
        Some(url) => escape_html(url),
        None => "서버 없음(오프라인 모드)".to_owned(),
    };
    format!(
        r#"<!DOCTYPE html>
<html lang="ko">
<head>
<meta charset="utf-8">
<title>차트 보조기 · Rust 데스크톱 셸</title>
<style>
  :root {{ color-scheme: light dark; }}
  html, body {{ margin: 0; padding: 0; }}
  body {{
    font-family: system-ui, "Noto Sans CJK KR", sans-serif;
    line-height: 1.6;
    padding: 2.5rem 3rem;
  }}
  main {{ max-width: 52rem; }}
  h1 {{ font-size: 1.6rem; margin: 0 0 0.5rem; }}
  .lead {{ margin: 0 0 1.5rem; }}
  dl {{ display: grid; grid-template-columns: max-content 1fr; gap: 0.25rem 1.25rem; }}
  dt {{ font-weight: 600; }}
  dd {{ margin: 0; }}
  code {{ font-size: 0.95rem; }}
  .note {{
    margin-top: 2rem;
    padding-top: 1rem;
    border-top: 1px solid rgba(127, 127, 127, 0.35);
    font-size: 0.9rem;
  }}
</style>
</head>
<body>
<main>
  <h1>차트 보조기 · Rust 데스크톱 셸</h1>
  <p class="lead">Rust 셸이 Rust 서버를 자식 프로세스로 띄우고 주소를 읽었습니다.</p>
  <dl>
    <dt>서버 주소</dt><dd><code>{url}</code></dd>
    <dt>표시 페이지</dt><dd>내장 최소 HTML (<code>--page</code>를 주면 로컬 HTML로 교체)</dd>
    <dt>이번 단계 범위</dt><dd>창·서버 기동·주소 파싱·페이지 로드·창 닫기 정리·서버 1회 재기동</dd>
  </dl>
  <p class="note">이 화면은 검증용이다. 차트 렌더러(WASM) 페이지는 다른 담당이
  만들고 있으며, 준비되면 <code>--page</code>로 그 <code>index.html</code>을 넘긴다.
  단일 인스턴스·내보내기는 <code>--state-dir</code>·<code>--export-dir</code>로 켠다.</p>
</main>
</body>
</html>
"#
    )
}

/// `--page` 파일이 있는 폴더와 파일 이름을 구한다. 폴더 밖 접근 차단의 기준점이다.
pub fn page_root(page: &Path) -> Result<(PathBuf, String), String> {
    let canonical = std::fs::canonicalize(page).map_err(|err| {
        format!(
            "--page 파일의 실제 경로를 확인하지 못했습니다: {}: {err}",
            page.display()
        )
    })?;
    if !canonical.is_file() {
        return Err(format!(
            "--page 는 파일이어야 합니다: {}",
            canonical.display()
        ));
    }
    let root = canonical
        .parent()
        .ok_or_else(|| "--page 파일의 상위 폴더가 없습니다".to_owned())?
        .to_path_buf();
    let name = canonical
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "--page 파일 이름이 UTF-8 이 아닙니다".to_owned())?
        .to_owned();
    Ok((root, name))
}

/// 오프라인 모드용 file:// URL. 단일 파일 페이지(예: offline.html)를 서버 없이 연다.
pub fn local_file_url(page: &Path, params: &[(String, String)]) -> Result<String, String> {
    let canonical = std::fs::canonicalize(page).map_err(|err| {
        format!(
            "--page 파일의 실제 경로를 확인하지 못했습니다: {}: {err}",
            page.display()
        )
    })?;
    #[cfg(unix)]
    let path_bytes = {
        use std::os::unix::ffi::OsStrExt;
        canonical.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let path_bytes = canonical.to_string_lossy().into_owned().into_bytes();
    let mut url = format!("file://{}", percent_encode(&path_bytes, true));
    let mut separator = '?';
    for (key, value) in params {
        url.push(separator);
        separator = '&';
        url.push_str(&percent_encode(key.as_bytes(), false));
        url.push('=');
        url.push_str(&percent_encode(value.as_bytes(), false));
    }
    Ok(url)
}

/// 페이지 URL. 예: `chart://localhost/index.html?server=http%3A%2F%2F127.0.0.1%3A1234`
/// `params`는 `--page-param`으로 받은 추가 질의다(예: `code=005930`).
pub fn page_url(
    page: &Path,
    server_url: &str,
    params: &[(String, String)],
) -> Result<String, String> {
    let (_root, name) = page_root(page)?;
    let encoded_name = percent_encode(name.as_bytes(), false);
    let encoded_server = percent_encode(server_url.as_bytes(), false);
    let mut url = format!("{PAGE_SCHEME}://localhost/{encoded_name}?server={encoded_server}");
    for (key, value) in params {
        url.push('&');
        url.push_str(&percent_encode(key.as_bytes(), false));
        url.push('=');
        url.push_str(&percent_encode(value.as_bytes(), false));
    }
    Ok(url)
}

/// 서버 질의 없이 비-http 스킴에서 내장 자료 모드로 여는 UI URL.
pub fn offline_chart_url(page: &Path, params: &[(String, String)]) -> Result<String, String> {
    let (_, name) = page_root(page)?;
    let mut url = format!(
        "{PAGE_SCHEME}://localhost/{}",
        percent_encode(name.as_bytes(), false)
    );
    for (index, (key, value)) in params.iter().enumerate() {
        url.push(if index == 0 { '?' } else { '&' });
        url.push_str(&percent_encode(key.as_bytes(), false));
        url.push('=');
        url.push_str(&percent_encode(value.as_bytes(), false));
    }
    Ok(url)
}

/// `chart://` 요청 경로를 페이지 폴더 안의 파일로 바꾼다.
/// 반환값은 (HTTP 상태, Content-Type, 본문).
pub fn serve_request(root: &Path, url_path: &str) -> (u16, &'static str, Vec<u8>) {
    let decoded = match percent_decode(url_path) {
        Ok(decoded) => decoded,
        Err(_) => {
            return (
                400,
                "text/plain; charset=utf-8",
                b"bad percent encoding".to_vec(),
            )
        }
    };
    let relative = decoded.trim_start_matches('/');
    if relative.is_empty() {
        return (404, "text/plain; charset=utf-8", b"not found".to_vec());
    }
    let mut candidate = root.to_path_buf();
    for segment in relative.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return (403, "text/plain; charset=utf-8", b"forbidden".to_vec());
        }
        candidate.push(segment);
    }
    let canonical = match std::fs::canonicalize(&candidate) {
        Ok(canonical) => canonical,
        Err(_) => return (404, "text/plain; charset=utf-8", b"not found".to_vec()),
    };
    if !canonical.starts_with(root) {
        return (403, "text/plain; charset=utf-8", b"forbidden".to_vec());
    }
    if !canonical.is_file() {
        return (404, "text/plain; charset=utf-8", b"not found".to_vec());
    }
    match std::fs::read(&canonical) {
        Ok(body) => (200, mime_for(&canonical), body),
        Err(_) => (500, "text/plain; charset=utf-8", b"read failed".to_vec()),
    }
}

/// wry 커스텀 프로토콜 응답을 만든다. 본문은 항상 소유 버퍼다.
pub fn protocol_response(
    (status, mime, body): (u16, &'static str, Vec<u8>),
) -> wry::http::Response<Cow<'static, [u8]>> {
    wry::http::Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Access-Control-Allow-Origin", "*")
        .body(Cow::Owned(body))
        .unwrap_or_else(|_| {
            wry::http::Response::builder()
                .status(500)
                .body(Cow::Owned(Vec::new()))
                .expect("빈 응답")
        })
}

fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "json" | "map" => "application/json; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// 퍼센트 인코딩. `keep_slashes` 면 경로 구분자 `/` 를 남긴다.
pub fn percent_encode(input: &[u8], keep_slashes: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &byte in input {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            b'/' if keep_slashes => out.push('/'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn percent_decode(input: &str) -> Result<String, ()> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(());
            }
            let high = hex_value(bytes[index + 1]).ok_or(())?;
            let low = hex_value(bytes[index + 2]).ok_or(())?;
            out.push(high * 16 + low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "chart-desktop-page-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pkg")).expect("폴더");
        dir
    }

    #[test]
    fn encodes_paths_and_query() {
        assert_eq!(percent_encode(b"/tmp/a b.html", true), "/tmp/a%20b.html");
        assert_eq!(percent_encode(b"a/b?c", false), "a%2Fb%3Fc");
        assert_eq!(
            percent_encode(b"http://127.0.0.1:8734", false),
            "http%3A%2F%2F127.0.0.1%3A8734"
        );
        assert_eq!(
            percent_encode("한글".as_bytes(), false),
            "%ED%95%9C%EA%B8%80"
        );
    }

    #[test]
    fn builds_custom_scheme_url_with_server_query() {
        let dir = temp_dir("url");
        let page = dir.join("index.html");
        std::fs::write(&page, b"<html></html>").expect("페이지");
        let url = page_url(&page, "http://127.0.0.1:4321", &[]).expect("url");
        assert_eq!(
            url,
            "chart://localhost/index.html?server=http%3A%2F%2F127.0.0.1%3A4321"
        );
        let url = page_url(
            &page,
            "http://127.0.0.1:4321",
            &[("code".to_owned(), "005930".to_owned())],
        )
        .expect("url");
        assert_eq!(
            url,
            "chart://localhost/index.html?server=http%3A%2F%2F127.0.0.1%3A4321&code=005930"
        );
    }

    #[test]
    fn serves_page_directory_files() {
        let dir = temp_dir("serve");
        std::fs::write(dir.join("index.html"), b"<html>hi</html>").expect("html");
        std::fs::write(dir.join("pkg/renderer.js"), b"export default 1;").expect("js");
        std::fs::write(dir.join("pkg/renderer_bg.wasm"), b"\0asm").expect("wasm");
        let root = std::fs::canonicalize(&dir).expect("root");
        let (status, mime, body) = serve_request(&root, "/index.html");
        assert_eq!(status, 200);
        assert_eq!(mime, "text/html; charset=utf-8");
        assert_eq!(body, b"<html>hi</html>");
        let (status, mime, _) = serve_request(&root, "/pkg/renderer.js");
        assert_eq!(status, 200);
        assert_eq!(mime, "text/javascript; charset=utf-8");
        let (status, mime, _) = serve_request(&root, "/pkg/renderer_bg.wasm");
        assert_eq!(status, 200);
        assert_eq!(mime, "application/wasm");
    }

    #[test]
    fn blocks_traversal_and_outside_paths() {
        let dir = temp_dir("block");
        std::fs::write(dir.join("index.html"), b"x").expect("html");
        let root = std::fs::canonicalize(&dir).expect("root");
        for path in ["/../secret", "/pkg/../../secret", "/%2e%2e/secret", "/"] {
            let (status, _, _) = serve_request(&root, path);
            assert!(
                status == 403 || status == 404,
                "차단해야 함: {path} => {status}"
            );
        }
        let outside = temp_dir("outside");
        std::fs::write(outside.join("secret.txt"), b"secret").expect("secret");
        // root 밖 절대 경로는 경로 탈출 없이도 접근할 수 없어야 한다.
        let (status, _, _) =
            serve_request(&root, &format!("{}", outside.join("secret.txt").display()));
        assert!(status == 403 || status == 404, "밖 경로 차단: {status}");
    }

    #[test]
    fn decodes_percent_encoded_names() {
        let dir = temp_dir("decode");
        std::fs::write(dir.join("a b.html"), b"space").expect("파일");
        let root = std::fs::canonicalize(&dir).expect("root");
        let (status, _, body) = serve_request(&root, "/a%20b.html");
        assert_eq!(status, 200);
        assert_eq!(body, b"space");
    }

    #[test]
    fn builds_offline_file_url() {
        let dir = temp_dir("offline-url");
        let page = dir.join("offline.html");
        std::fs::write(&page, b"<html></html>").expect("페이지");
        let url = local_file_url(&page, &[]).expect("url");
        assert!(url.starts_with("file:///"), "{url}");
        assert!(url.ends_with("offline.html"), "{url}");
        let url = local_file_url(&page, &[("demo".to_owned(), "1".to_owned())]).expect("url");
        assert!(url.ends_with("offline.html?demo=1"), "{url}");
    }

    #[test]
    fn offline_chart_url_has_no_server_query() {
        let dir = temp_dir("offline-chart");
        let page = dir.join("index.html");
        std::fs::write(&page, b"html").expect("페이지");
        assert_eq!(
            offline_chart_url(&page, &[]).unwrap(),
            "chart://localhost/index.html"
        );
        assert_eq!(
            offline_chart_url(&page, &[("x".into(), "a b".into())]).unwrap(),
            "chart://localhost/index.html?x=a%20b"
        );
    }

    #[cfg(unix)]
    #[test]
    fn custom_scheme_blocks_symlink_escape() {
        let dir = temp_dir("symlink-root");
        let outside = temp_dir("symlink-outside");
        std::fs::write(outside.join("secret"), b"secret").expect("파일");
        std::os::unix::fs::symlink(outside.join("secret"), dir.join("escape")).expect("링크");
        let root = std::fs::canonicalize(dir).expect("root");
        assert_eq!(serve_request(&root, "/escape").0, 403);
        assert_eq!(serve_request(&root, "/%2e%2e%2fsecret").0, 403);
    }

    #[test]
    fn builtin_html_escapes_and_has_no_script() {
        let html = builtin_html(Some("http://127.0.0.1:1/?<x>"));
        assert!(html.contains("http://127.0.0.1:1/?&lt;x&gt;"), "{html}");
        assert!(
            !html.to_lowercase().contains("<script"),
            "내장 HTML에 스크립트 금지"
        );
        let offline = builtin_html(None);
        assert!(offline.contains("서버 없음(오프라인 모드)"), "{offline}");
    }
}
