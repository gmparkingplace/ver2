#!/usr/bin/env python3
"""원본 차트와 비교용 WASM 화면을 서버 실행 파일에 넣을 자산으로 만든다.

저장소 루트에서 python3 -B tools/embed-ui.py. 화면 원본과 동결 자료는 읽기만 한다.
"""
from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
DASHBOARD = ROOT / "results/dashboard"
WASM = ROOT / "rust/ui/web"
OUTPUT = ROOT / "rust/ui-assets"
BANNER = "// 빌드 생성 파일 — 직접 수정하지 마세요. 재생성: python3 -B tools/embed-ui.py\n"
MIMES = {
    ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript",
    ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json",
    ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2",
    ".txt": "text/plain",
}

# 어댑터도 생성물이다. 기존 전송 계층의 동일 출처 검사를 그대로 통과한 요청만 받는다.
ADAPTER = r'''
/// 기존 서비스와 내장 자산을 연결한다. 파일 시스템을 읽거나 자산을 풀지 않는다.
pub struct EmbeddedUi {
    inner: Option<std::sync::Arc<dyn chart_offline_server::ServiceRoutes>>,
    headers: chart_offline_server::OfflineServer,
    lookup: fn(&str) -> Option<(&'static str, &'static [u8])>,
}
impl EmbeddedUi {
    pub fn new(inner: Option<std::sync::Arc<dyn chart_offline_server::ServiceRoutes>>, wasm_preview: bool) -> Self {
        Self {
            inner,
            lookup: if wasm_preview { get_wasm } else { get },
            headers: chart_offline_server::OfflineServer::new(env!("CARGO_PKG_VERSION"))
                .with_server_header("SimpleHTTP/0.6 Python/3.14.4"),
        }
    }
    fn asset(&self, request: &chart_offline_server::Request, path: &str) -> Option<chart_offline_server::Response> {
        let (mime, body) = (self.lookup)(path)?;
        let mut headers = self.headers.stream_headers();
        headers.extend([
            ("Content-Type".into(), mime.into()),
            ("Content-Length".into(), body.len().to_string()),
            ("Cache-Control".into(), "no-store".into()),
            ("X-Content-Type-Options".into(), "nosniff".into()),
            ("Referrer-Policy".into(), "no-referrer".into()),
        ]);
        if std::env::var("CHART_ALLOW_FRAME").as_deref() != Ok("1") {
            headers.push(("X-Frame-Options".into(), "DENY".into()));
        }
        Some(chart_offline_server::Response {
            status: 200, reason: "OK".into(), headers,
            body: if request.method == "HEAD" { vec![] } else { body.to_vec() },
        })
    }
}
impl chart_offline_server::ServiceRoutes for EmbeddedUi {
    fn mode(&self) -> &'static str {
        self.inner.as_ref().map_or("offline", |inner| inner.mode())
    }
    fn body_limit(&self, request: &chart_offline_server::Request, path: &str, port: u16) -> usize {
        self.inner.as_ref().map_or(0, |inner| inner.body_limit(request, path, port))
    }
    fn response(&self, request: &chart_offline_server::Request, path: &str, query: &str, port: u16) -> Option<chart_offline_server::ServiceReply> {
        if request.method == "GET" {
            if let Some(response) = self.asset(request, path) {
                return Some(chart_offline_server::ServiceReply::Raw(response));
            }
        }
        match &self.inner {
            Some(inner) => inner.response(request, path, query, port),
            // --ui 자체가 기존 오프라인 API의 503 응답을 404로 바꾸지 않는다.
            None if path.starts_with("/api/") => Some(chart_offline_server::ServiceReply::Raw(self.headers.handle(request.clone(), port))),
            None => None,
        }
    }
    fn wire(&self, request: &chart_offline_server::Request, path: &str, query: &str, port: u16) -> Option<Vec<u8>> {
        if request.method == "HEAD" {
            if let Some(response) = self.asset(request, path) {
                return Some(response.to_bytes());
            }
        }
        self.inner.as_ref()?.wire(request, path, query, port)
    }
    fn stream(&self, request: &chart_offline_server::Request, path: &str, query: &str, port: u16) -> Option<chart_offline_server::StreamReply> {
        self.inner.as_ref()?.stream(request, path, query, port)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use chart_offline_server::{OfflineServer, Request};
    use std::sync::Arc;
    fn request(method: &str, target: &str) -> Request {
        Request { method: method.into(), target: target.into(),
            headers: vec![("Host".into(), "127.0.0.1:12345".into())],
            body: vec![], peer_ip: "127.0.0.1".parse().unwrap() }
    }
    #[test]
    fn lookup_is_exact_and_self_contained() {
        assert_eq!(get("/"), get("/chart-first.html"));
        assert_eq!(get("/"), get("/index.html"));
        assert!(get("/pkg/ui_bg.wasm").is_none());
        assert_eq!(get("/lib/lightweight-charts.js").unwrap().0, "text/javascript");
        assert_eq!(get_wasm("/"), get_wasm("/index.html"));
        assert!(get_wasm("/pkg/ui_bg.wasm").unwrap().1.starts_with(b"\0asm"));
        for path in paths() { assert!(!get(path).unwrap().1.is_empty()); }
        for path in ["/missing", "/../index.html", "/pkg/../index.html", "/%2e%2e/index.html", "index.html", "/index.html/"] {
            assert!(get(path).is_none(), "{path}");
        }
    }
    #[test]
    fn host_checks_offline_api_and_unknown_paths_stay_intact() {
        let server = OfflineServer::new("test").with_service(Arc::new(EmbeddedUi::new(None, false)));
        for path in paths() { assert_eq!(server.handle(request("GET", path), 12345).status, 200); }
        assert_eq!(server.handle(request("GET", "/missing"), 12345).status, 404);
        assert_eq!(server.handle(request("GET", "/api/health"), 12345).status, 503);
        let mut invalid = request("GET", "/");
        invalid.headers[0].1 = "evil.example".into();
        assert_eq!(server.handle(invalid, 12345).status, 403);
        let head = server.wire_reply(&request("HEAD", "/lib/lightweight-charts.js"), 12345).unwrap();
        assert!(head.ends_with(b"\r\n\r\n"));
    }
}
'''


def read_asset(root: Path, relative: str) -> bytes:
    path = root / relative
    if path.is_symlink() or not path.resolve().is_relative_to(root.resolve()):
        raise SystemExit(f"자산 경로가 원본 폴더를 벗어납니다: {path}")
    return path.read_bytes()


def dashboard_assets() -> dict[str, bytes]:
    page = read_asset(DASHBOARD, "chart-first.html")
    # 다른 실험 HTML과 로컬 연구 설정을 함께 내보내지 않는다.
    dependencies = set(re.findall(r'(?:<script src|<link rel="stylesheet" href)="([^"]+)"',
                                  page.decode("utf-8")))
    assets = {name: read_asset(DASHBOARD, name)
              for name in dependencies - {"data.js", "research-config.js"}}
    for name in ("fonts/PretendardVariable.woff2", "fonts/OFL.txt", "fonts/SOURCE.txt", "lib/SOURCE.txt"):
        assets[name] = read_asset(DASHBOARD, name)
    assets["chart-first.html"] = page
    # 원래 데이터의 첫 실험만 이 페이지가 읽는다. 표시하지 않는 모의 체결·성과는 빼고
    # 봉과 지표는 전체를 남겨 오프라인에서도 200봉 평균과 전체 기간을 볼 수 있게 한다.
    raw = read_asset(DASHBOARD, "data.js").decode("utf-8")
    first = json.loads(raw.removeprefix("const DASHBOARD_DATA = ").strip().removesuffix(";"))["exps"][0]
    for symbol in first["symbols"].values():
        for frame in (symbol, *(symbol[key] for key in ("weekly", "monthly", "h4") if key in symbol)):
            frame.pop("trades", None)
    data = {"exps": [{"id": first["id"], "label": first["label"], "symbols": first["symbols"]}]}
    assets["data.js"] = ("const DASHBOARD_DATA = " + json.dumps(data, ensure_ascii=False,
                                                            separators=(",", ":")) + ";\n").encode()
    # Python 서버에서 만들던 선택 스크립트. 별도 로컬 분석 도구의 기존 기본 주소를 사용한다.
    assets["research-config.js"] = b"window.CHART_RESEARCH_URL = '';\n"
    return assets


def embed(assets: dict[str, bytes], folder: str, lookup: str, root: str, path_list: str) -> tuple[str, list[dict]]:
    code = f"pub fn {lookup}(path: &str) -> Option<(&'static str, &'static [u8])> {{\n    match path {{\n"
    records = []
    for relative, body in sorted(assets.items()):
        path = "/" + relative
        mime = MIMES.get(Path(relative).suffix.lower(), "application/octet-stream")
        target = OUTPUT / "assets" / folder / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(body)
        records.append({"path": path, "mime": mime, "bytes": len(body), "sha256": hashlib.sha256(body).hexdigest()})
        aliases = ('"/" | "/index.html" | ' if root == "chart-first.html" else '"/" | ') if relative == root else ""
        include = json.dumps("../assets/" + (folder + "/" if folder else "") + relative)
        code += f'        {aliases}{json.dumps(path)} => Some(({json.dumps(mime)}, include_bytes!({include}))),\n'
    code += "        _ => None,\n    }\n}\n\n"
    code += f"pub fn {path_list}() -> &'static [&'static str] {{\n    &[\n"
    code += "".join(f'        {json.dumps(r["path"])},\n' for r in records)
    return code + "    ]\n}\n", records


def main() -> None:
    wasm = {path.relative_to(WASM).as_posix(): read_asset(WASM, path.relative_to(WASM).as_posix())
            for path in WASM.rglob("*") if path.is_file()} if WASM.is_dir() else {}
    has_wasm = {"index.html", "pkg/ui.js", "pkg/ui_bg.wasm"} <= wasm.keys()
    dashboard, dashboard_records = embed(dashboard_assets(), "dashboard", "get", "chart-first.html", "paths")
    if has_wasm:
        preview, wasm_records = embed(wasm, "", "get_wasm", "index.html", "wasm_paths")
    else:
        preview = (
            "pub fn get_wasm(_path: &str) -> Option<(&'static str, &'static [u8])> {\n"
            "    None\n"
            "}\n\n"
            "pub fn wasm_paths() -> &'static [&'static str] {\n"
            "    &[]\n"
            "}\n\n"
        )
        wasm_records = []
    code = BANNER + '#![forbid(unsafe_code)]\n\n' + dashboard + preview + ADAPTER
    # 생성 직후부터 cargo fmt --check와 같은 표기다. 캐시에 있는 rustfmt만 사용한다.
    formatted = subprocess.run(["rustfmt", "--edition", "2021", "--emit", "stdout"],
                               input=code, text=True, capture_output=True, check=True).stdout
    (OUTPUT / "src").mkdir(parents=True, exist_ok=True)
    (OUTPUT / "src/lib.rs").write_text(formatted, encoding="utf-8")
    (OUTPUT / "Cargo.toml").write_text('''# 빌드 생성 파일 — 재생성: python3 -B tools/embed-ui.py
[package]
name = "chart-ui-assets"
version = "0.6.3"
edition = "2021"
publish = false

[workspace]

[dependencies]
chart-offline-server = { path = "../offline-server" }
''', encoding="utf-8")
    (OUTPUT / "manifest.json").write_text(json.dumps({"banner": "빌드 생성 파일",
        "source": "results/dashboard/", "wasmSource": "rust/ui/web/", "regenerate": "python3 -B tools/embed-ui.py",
        "assets": dashboard_records, "wasmAssets": wasm_records}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    (OUTPUT / "README.md").write_text("""# 빌드 생성 파일 — 서버 내장 화면

저장소 루트에서 `python3 -B tools/embed-ui.py`로 재생성합니다.
`--ui`는 `results/dashboard/`의 최신 다크 화면과 기존 TradingView Lightweight Charts를 제공합니다.
`--wasm-preview`는 `rust/ui/web/`의 비교 화면입니다. 두 모드는 서로 또는 `--static`과 함께 쓸 수 없습니다.
기본 화면의 `/`와 `/index.html`은 `/chart-first.html`의 별칭입니다.
동결 자료는 첫 실험의 화면 입력만 복사하며 개인 설정·캐시 DB는 포함하지 않습니다.
""", encoding="utf-8")
    print(json.dumps({"기본 자산": len(dashboard_records), "비교 자산": len(wasm_records)}, ensure_ascii=False))


if __name__ == "__main__":
    main()
