// 빌드 생성 파일 — 직접 수정하지 마세요. 재생성: python3 -B tools/embed-ui.py
#![forbid(unsafe_code)]

pub fn get(path: &str) -> Option<(&'static str, &'static [u8])> {
    match path {
        "/apple-workspace.css" => Some((
            "text/css",
            include_bytes!("../assets/dashboard/apple-workspace.css"),
        )),
        "/binance-live.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/binance-live.js"),
        )),
        "/chart-api.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/chart-api.js"),
        )),
        "/chart-control.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/chart-control.js"),
        )),
        "/" | "/index.html" | "/chart-first.html" => Some((
            "text/html",
            include_bytes!("../assets/dashboard/chart-first.html"),
        )),
        "/chart-layout.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/chart-layout.js"),
        )),
        "/chart-legend.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/chart-legend.js"),
        )),
        "/chart-logic-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/chart-logic-panel.js"),
        )),
        "/chart-signal-math.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/chart-signal-math.js"),
        )),
        "/chart-theme.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/chart-theme.js"),
        )),
        "/chart-timing.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/chart-timing.js"),
        )),
        "/chart-util.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/chart-util.js"),
        )),
        "/context-help.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/context-help.js"),
        )),
        "/dark-workspace.css" => Some((
            "text/css",
            include_bytes!("../assets/dashboard/dark-workspace.css"),
        )),
        "/data.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/data.js"),
        )),
        "/entry-model.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/entry-model.js"),
        )),
        "/entry-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/entry-panel.js"),
        )),
        "/flag-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/flag-panel.js"),
        )),
        "/fonts/OFL.txt" => Some((
            "text/plain",
            include_bytes!("../assets/dashboard/fonts/OFL.txt"),
        )),
        "/fonts/PretendardVariable.woff2" => Some((
            "font/woff2",
            include_bytes!("../assets/dashboard/fonts/PretendardVariable.woff2"),
        )),
        "/fonts/SOURCE.txt" => Some((
            "text/plain",
            include_bytes!("../assets/dashboard/fonts/SOURCE.txt"),
        )),
        "/indicator-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/indicator-panel.js"),
        )),
        "/integrated-summary.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/integrated-summary.js"),
        )),
        "/intraday-loading.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/intraday-loading.js"),
        )),
        "/lib/SOURCE.txt" => Some((
            "text/plain",
            include_bytes!("../assets/dashboard/lib/SOURCE.txt"),
        )),
        "/lib/lightweight-charts.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/lib/lightweight-charts.js"),
        )),
        "/live-glass.css" => Some((
            "text/css",
            include_bytes!("../assets/dashboard/live-glass.css"),
        )),
        "/low-entry-context.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/low-entry-context.js"),
        )),
        "/low-entry-model.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/low-entry-model.js"),
        )),
        "/low-structure-cache.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/low-structure-cache.js"),
        )),
        "/low-structure-model.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/low-structure-model.js"),
        )),
        "/low-structure-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/low-structure-panel.js"),
        )),
        "/low-structure-rules.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/low-structure-rules.js"),
        )),
        "/monitor-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/monitor-panel.js"),
        )),
        "/obs-model.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/obs-model.js"),
        )),
        "/pattern-async.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/pattern-async.js"),
        )),
        "/pattern-overlay.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/pattern-overlay.js"),
        )),
        "/pattern-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/pattern-panel.js"),
        )),
        "/pattern-window.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/pattern-window.js"),
        )),
        "/price-indicators.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/price-indicators.js"),
        )),
        "/price-observation-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/price-observation-panel.js"),
        )),
        "/price-observation.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/price-observation.js"),
        )),
        "/price-scale-guard.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/price-scale-guard.js"),
        )),
        "/price-zones-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/price-zones-panel.js"),
        )),
        "/price-zones.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/price-zones.js"),
        )),
        "/quote-display-model.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/quote-display-model.js"),
        )),
        "/research-config.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/research-config.js"),
        )),
        "/research-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/research-panel.js"),
        )),
        "/screener-model.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/screener-model.js"),
        )),
        "/screener-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/screener-panel.js"),
        )),
        "/screener-universe.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/screener-universe.js"),
        )),
        "/screener.css" => Some((
            "text/css",
            include_bytes!("../assets/dashboard/screener.css"),
        )),
        "/sector-explorer.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/sector-explorer.js"),
        )),
        "/sector-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/sector-panel.js"),
        )),
        "/stable-layout.css" => Some((
            "text/css",
            include_bytes!("../assets/dashboard/stable-layout.css"),
        )),
        "/structure-evidence-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/structure-evidence-panel.js"),
        )),
        "/structure-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/structure-panel.js"),
        )),
        "/technical-indicators.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/technical-indicators.js"),
        )),
        "/toss-live.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/toss-live.js"),
        )),
        "/triangle-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/triangle-panel.js"),
        )),
        "/ui-icons.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/ui-icons.js"),
        )),
        "/ui-motion-kit.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/ui-motion-kit.js"),
        )),
        "/ui-overhaul.css" => Some((
            "text/css",
            include_bytes!("../assets/dashboard/ui-overhaul.css"),
        )),
        "/ui-refinement.css" => Some((
            "text/css",
            include_bytes!("../assets/dashboard/ui-refinement.css"),
        )),
        "/verdict-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/verdict-panel.js"),
        )),
        "/verdict.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/verdict.js"),
        )),
        "/volume-profile-panel.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/volume-profile-panel.js"),
        )),
        "/volume-profile.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/volume-profile.js"),
        )),
        "/watchlist-search.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/watchlist-search.js"),
        )),
        "/watchlist.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/watchlist.js"),
        )),
        "/workspace-refresh.css" => Some((
            "text/css",
            include_bytes!("../assets/dashboard/workspace-refresh.css"),
        )),
        "/workspace-refresh.js" => Some((
            "text/javascript",
            include_bytes!("../assets/dashboard/workspace-refresh.js"),
        )),
        _ => None,
    }
}

pub fn paths() -> &'static [&'static str] {
    &[
        "/apple-workspace.css",
        "/binance-live.js",
        "/chart-api.js",
        "/chart-control.js",
        "/chart-first.html",
        "/chart-layout.js",
        "/chart-legend.js",
        "/chart-logic-panel.js",
        "/chart-signal-math.js",
        "/chart-theme.js",
        "/chart-timing.js",
        "/chart-util.js",
        "/context-help.js",
        "/dark-workspace.css",
        "/data.js",
        "/entry-model.js",
        "/entry-panel.js",
        "/flag-panel.js",
        "/fonts/OFL.txt",
        "/fonts/PretendardVariable.woff2",
        "/fonts/SOURCE.txt",
        "/indicator-panel.js",
        "/integrated-summary.js",
        "/intraday-loading.js",
        "/lib/SOURCE.txt",
        "/lib/lightweight-charts.js",
        "/live-glass.css",
        "/low-entry-context.js",
        "/low-entry-model.js",
        "/low-structure-cache.js",
        "/low-structure-model.js",
        "/low-structure-panel.js",
        "/low-structure-rules.js",
        "/monitor-panel.js",
        "/obs-model.js",
        "/pattern-async.js",
        "/pattern-overlay.js",
        "/pattern-panel.js",
        "/pattern-window.js",
        "/price-indicators.js",
        "/price-observation-panel.js",
        "/price-observation.js",
        "/price-scale-guard.js",
        "/price-zones-panel.js",
        "/price-zones.js",
        "/quote-display-model.js",
        "/research-config.js",
        "/research-panel.js",
        "/screener-model.js",
        "/screener-panel.js",
        "/screener-universe.js",
        "/screener.css",
        "/sector-explorer.js",
        "/sector-panel.js",
        "/stable-layout.css",
        "/structure-evidence-panel.js",
        "/structure-panel.js",
        "/technical-indicators.js",
        "/toss-live.js",
        "/triangle-panel.js",
        "/ui-icons.js",
        "/ui-motion-kit.js",
        "/ui-overhaul.css",
        "/ui-refinement.css",
        "/verdict-panel.js",
        "/verdict.js",
        "/volume-profile-panel.js",
        "/volume-profile.js",
        "/watchlist-search.js",
        "/watchlist.js",
        "/workspace-refresh.css",
        "/workspace-refresh.js",
    ]
}
pub fn get_wasm(_path: &str) -> Option<(&'static str, &'static [u8])> {
    None
}

pub fn wasm_paths() -> &'static [&'static str] {
    &[]
}

/// 기존 서비스와 내장 자산을 연결한다. 파일 시스템을 읽거나 자산을 풀지 않는다.
pub struct EmbeddedUi {
    inner: Option<std::sync::Arc<dyn chart_offline_server::ServiceRoutes>>,
    headers: chart_offline_server::OfflineServer,
    lookup: fn(&str) -> Option<(&'static str, &'static [u8])>,
}
impl EmbeddedUi {
    pub fn new(
        inner: Option<std::sync::Arc<dyn chart_offline_server::ServiceRoutes>>,
        wasm_preview: bool,
    ) -> Self {
        Self {
            inner,
            lookup: if wasm_preview { get_wasm } else { get },
            headers: chart_offline_server::OfflineServer::new(env!("CARGO_PKG_VERSION"))
                .with_server_header("SimpleHTTP/0.6 Python/3.14.4"),
        }
    }
    fn asset(
        &self,
        request: &chart_offline_server::Request,
        path: &str,
    ) -> Option<chart_offline_server::Response> {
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
            status: 200,
            reason: "OK".into(),
            headers,
            body: if request.method == "HEAD" {
                vec![]
            } else {
                body.to_vec()
            },
        })
    }
}
impl chart_offline_server::ServiceRoutes for EmbeddedUi {
    fn mode(&self) -> &'static str {
        self.inner.as_ref().map_or("offline", |inner| inner.mode())
    }
    fn body_limit(&self, request: &chart_offline_server::Request, path: &str, port: u16) -> usize {
        self.inner
            .as_ref()
            .map_or(0, |inner| inner.body_limit(request, path, port))
    }
    fn response(
        &self,
        request: &chart_offline_server::Request,
        path: &str,
        query: &str,
        port: u16,
    ) -> Option<chart_offline_server::ServiceReply> {
        if request.method == "GET" {
            if let Some(response) = self.asset(request, path) {
                return Some(chart_offline_server::ServiceReply::Raw(response));
            }
        }
        match &self.inner {
            Some(inner) => inner.response(request, path, query, port),
            // --ui 자체가 기존 오프라인 API의 503 응답을 404로 바꾸지 않는다.
            None if path.starts_with("/api/") => Some(chart_offline_server::ServiceReply::Raw(
                self.headers.handle(request.clone(), port),
            )),
            None => None,
        }
    }
    fn wire(
        &self,
        request: &chart_offline_server::Request,
        path: &str,
        query: &str,
        port: u16,
    ) -> Option<Vec<u8>> {
        if request.method == "HEAD" {
            if let Some(response) = self.asset(request, path) {
                return Some(response.to_bytes());
            }
        }
        self.inner.as_ref()?.wire(request, path, query, port)
    }
    fn stream(
        &self,
        request: &chart_offline_server::Request,
        path: &str,
        query: &str,
        port: u16,
    ) -> Option<chart_offline_server::StreamReply> {
        self.inner.as_ref()?.stream(request, path, query, port)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use chart_offline_server::{OfflineServer, Request};
    use std::sync::Arc;
    fn request(method: &str, target: &str) -> Request {
        Request {
            method: method.into(),
            target: target.into(),
            headers: vec![("Host".into(), "127.0.0.1:12345".into())],
            body: vec![],
            peer_ip: "127.0.0.1".parse().unwrap(),
        }
    }
    #[test]
    fn lookup_is_exact_and_self_contained() {
        assert_eq!(get("/"), get("/chart-first.html"));
        assert_eq!(get("/"), get("/index.html"));
        assert!(get("/pkg/ui_bg.wasm").is_none());
        assert_eq!(
            get("/lib/lightweight-charts.js").unwrap().0,
            "text/javascript"
        );
        assert_eq!(get_wasm("/"), get_wasm("/index.html"));
        assert!(get_wasm("/pkg/ui_bg.wasm").unwrap().1.starts_with(b"\0asm"));
        for path in paths() {
            assert!(!get(path).unwrap().1.is_empty());
        }
        for path in [
            "/missing",
            "/../index.html",
            "/pkg/../index.html",
            "/%2e%2e/index.html",
            "index.html",
            "/index.html/",
        ] {
            assert!(get(path).is_none(), "{path}");
        }
    }
    #[test]
    fn host_checks_offline_api_and_unknown_paths_stay_intact() {
        let server =
            OfflineServer::new("test").with_service(Arc::new(EmbeddedUi::new(None, false)));
        for path in paths() {
            assert_eq!(server.handle(request("GET", path), 12345).status, 200);
        }
        assert_eq!(server.handle(request("GET", "/missing"), 12345).status, 404);
        assert_eq!(
            server.handle(request("GET", "/api/health"), 12345).status,
            503
        );
        let mut invalid = request("GET", "/");
        invalid.headers[0].1 = "evil.example".into();
        assert_eq!(server.handle(invalid, 12345).status, 403);
        let head = server
            .wire_reply(&request("HEAD", "/lib/lightweight-charts.js"), 12345)
            .unwrap();
        assert!(head.ends_with(b"\r\n\r\n"));
    }
}
