//! 부작용을 주입 경계에 한정한 원본 진단·관련 종목 응답.
#![forbid(unsafe_code)]
mod live;
mod metrics;
pub use live::{CheckOutput, IndicatorRow, LiveCheck, LiveCheckIo, LiveCheckResult};
pub use metrics::{Clock, LatencyBuckets, PerfProbe, RequestMetrics, Span};

use chart_market_cache::MarketCache;
use chart_market_universe::{is_coin, is_kr, name, norm_code, COINS, UNIVERSE};
use chart_offline_server::{parsed_path, query_fields, Request, ServiceReply, ServiceRoutes};
use serde_json::{json, Value};
use std::sync::Arc;

/// 기존 시장 분류·목록·표시 이름을 재사용한다. 빈 코드도 원본처럼 맨 앞에 남는다.
pub fn related(code: &str) -> Value {
    let code = norm_code(code);
    let mut group: Vec<&str> = if is_coin(&code) {
        COINS.to_vec()
    } else {
        UNIVERSE
            .iter()
            .copied()
            .filter(|s| is_kr(s) == is_kr(&code))
            .collect()
    };
    if !group.contains(&code.as_str()) {
        group.insert(0, &code);
    }
    json!({"symbol":code,"related":group.iter().map(|s|json!({"symbol":s,"name":name(s)})).collect::<Vec<_>>()})
}

/// `/api/diagnostics` 본문. 순서와 숫자 자료형을 유지하며 캐시의 기존 공개 API를 호출한다.
pub fn diagnostics(
    api: &RequestMetrics,
    toss: &RequestMetrics,
    perf: &PerfProbe,
    collection_enabled: bool,
    collection: Option<&MarketCache>,
) -> Value {
    json!({"api":api.snapshot(),"toss":toss.snapshot(),"perf":perf.snapshot(),
        "scope":"current-process","collection":chart_market_cache::diagnostics(collection_enabled, collection)})
}

/// 주입된 인스턴스만 사용하는 선택적 `ServiceRoutes` 접점. 앱 전역 연결은 하지 않는다.
pub struct DiagnosticRoutes {
    pub api: Arc<RequestMetrics>,
    pub toss: Arc<RequestMetrics>,
    pub perf: Arc<PerfProbe>,
    pub clock: Arc<dyn Clock>,
    pub collection_enabled: bool,
    pub collection: Option<Arc<MarketCache>>,
}
impl ServiceRoutes for DiagnosticRoutes {
    fn response(
        &self,
        request: &Request,
        path: &str,
        query: &str,
        _port: u16,
    ) -> Option<ServiceReply> {
        if request.method != "GET" {
            return None;
        }
        let endpoint = match parsed_path(path) {
            "/api/diagnostics" => "diagnostics",
            "/api/related" => "related",
            _ => return None,
        };
        let started = self.api.start(endpoint, self.clock.as_ref());
        let span = self.perf.span("request", endpoint, self.clock.as_ref());
        let mut payload = if endpoint == "diagnostics" {
            diagnostics(
                &self.api,
                &self.toss,
                &self.perf,
                self.collection_enabled,
                self.collection.as_deref(),
            )
        } else {
            let code = query_fields(query)
                .into_iter()
                .find(|(key, value)| key == "code" && !value.is_empty())
                .map(|(_, v)| v)
                .unwrap_or_default();
            related(&code)
        };
        span.finish(false);
        payload["servedAt"] = Value::String(self.clock.utc_now());
        self.api
            .finish(
                endpoint,
                started,
                Some(200),
                None,
                false,
                self.clock.as_ref(),
            )
            .ok()?;
        Some(ServiceReply::Api(200, payload))
    }
}
