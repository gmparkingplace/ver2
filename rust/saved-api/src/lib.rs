//! 명시한 파일만 사용하는 저장 일봉·섹터 HTTP 서비스. 수집기나 쓰기 연결을 만들지 않는다.
#![forbid(unsafe_code)]
mod prepare;
use chart_market_calendar::{market_of, Market};
use chart_market_store::{
    read_snapshot, snapshot_key, MarketStore, SnapshotReader, SnapshotStamp, CALCULATION_VERSION,
};
use chart_offline_server::{Request, ServiceReply, ServiceRoutes};
use chart_screener_data::{codes_from_query, Clock, RequestError, ScreenerData};
use chart_sector_explorer::{Context, Request as SectorRequest, SharedExplorer, SharedSource};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Yahoo,
    Toss,
}
impl Provider {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "yfinance" => Some(Self::Yahoo),
            "toss" => Some(Self::Toss),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Yahoo => "yfinance",
            Self::Toss => "toss",
        }
    }
}
/// 명시 쓰기 모드만 제공한다. `opened`는 이미 열린 연결만 돌려주며 생성·이관·수집하지 않는다.
pub trait SharedSaved: Send + Sync {
    fn opened(&self) -> Option<Arc<MarketStore>>;
    fn prepare(&self, code: &str) -> io::Result<Value>;
}
struct Disk {
    path: PathBuf,
    data: ScreenerData,
    reader: Mutex<SnapshotReader>,
    shared: Option<Arc<dyn SharedSaved>>,
}
impl Disk {
    fn opened(&self) -> Option<Arc<MarketStore>> {
        self.shared.as_ref()?.opened()
    }
    fn frames(&self, codes: &[String], provider: &str, now: DateTime<Utc>) -> Value {
        self.data
            .frames_with(codes, provider, now, |code| match self.opened() {
                Some(store) => store.get(&snapshot_key("yfinance", code, "D")),
                None => read_snapshot(&self.path, "yfinance", code, "D"),
            })
    }
}
impl SharedSource for Disk {
    fn rows(&self, codes: &[String], provider: &str, ctx: &Context) -> Result<Vec<Value>, String> {
        match self.frames(codes, provider, ctx.now)["rows"].take() {
            Value::Array(rows) => Ok(rows),
            _ => Err("saved-frame-unreadable".into()),
        }
    }
    fn publication_stamp(&self, codes: &[String]) -> Option<Value> {
        if codes.iter().any(|c| market_of(c) != Market::Us) {
            return None;
        }
        if let Some(store) = self.opened() {
            let stamp = store.publication_stamp().ok()?;
            return Some(json!([
                "store",
                CALCULATION_VERSION,
                [stamp.identity, stamp.total_changes, stamp.data_version]
            ]));
        }
        Some(
            match self.reader.lock().ok()?.snapshot_stamp(&self.path).ok()? {
                SnapshotStamp::Disk {
                    version,
                    identity,
                    data_version,
                } => json!(["disk", version, identity, data_version]),
                // 서비스마다 경로 하나로 고정돼 있어 경로 문자열을 외부에 노출할 필요가 없다.
                SnapshotStamp::Absent { version, .. } => json!(["absent", version]),
            },
        )
    }
}
struct Time {
    now: Box<dyn Fn() -> DateTime<Utc> + Send + Sync>,
    start: Instant,
}
impl Clock for Time {
    fn now(&self) -> DateTime<Utc> {
        (self.now)()
    }
    fn monotonic(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

pub struct SavedApi {
    catalog: Option<PathBuf>,
    provider: Provider,
    time: Time,
    explorer: SharedExplorer<Disk>,
}
impl SavedApi {
    pub fn new(path: PathBuf, catalog: Option<PathBuf>, provider: Provider) -> io::Result<Self> {
        Self::with_clock(path, catalog, provider, Utc::now)
    }
    /// 구성 시점에는 경로 유효성만 검사한다. 목록이나 잘못된 요청 때문에 DB를 열지 않는다.
    pub fn with_clock(
        path: PathBuf,
        catalog: Option<PathBuf>,
        provider: Provider,
        now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::with_shared(path, catalog, provider, now, None)
    }
    pub fn with_shared(
        path: PathBuf,
        catalog: Option<PathBuf>,
        provider: Provider,
        now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static,
        shared: Option<Arc<dyn SharedSaved>>,
    ) -> io::Result<Self> {
        if !path.is_absolute() || catalog.as_ref().is_some_and(|p| !p.is_absolute()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "절대경로가 필요합니다",
            ));
        }
        let explorer = SharedExplorer::native(Disk {
            path,
            data: ScreenerData::new(),
            reader: Mutex::new(SnapshotReader::new()),
            shared,
        });
        Ok(Self {
            catalog,
            provider,
            explorer,
            time: Time {
                now: Box::new(now),
                start: Instant::now(),
            },
        })
    }
    fn frames(&self, method: &str, query: &str) -> Result<Value, RequestError> {
        if method != "GET" {
            return Err(RequestError::new(405, "method-not-allowed"));
        }
        let codes = codes_from_query(query)?;
        Ok(self
            .explorer
            .source
            .frames(&codes, self.provider.name(), self.time.now()))
    }
    fn prepare(&self, req: &Request, query: &str) -> Result<Value, RequestError> {
        let len = prepare::check(req, query)?;
        let code = prepare::code(&req.body[..req.body.len().min(len)])?;
        let source = &self.explorer.source;
        source
            .data
            .prepare_one(&code, self.provider.name(), true, &self.time, |code| {
                source
                    .shared
                    .as_ref()
                    .ok_or_else(|| io::Error::other("prepare-unavailable"))?
                    .prepare(code)
            })
    }
    fn sector_v1(&self, method: &str, path: &str, query: &str) -> Option<ServiceReply> {
        let request =
            match chart_sector_explorer::v1::parse_query(method, &format!("{path}?{query}")) {
                Ok(Some(request)) => request,
                Ok(None) => return None,
                Err(e) => return Some(error(e.status, &e.reason)),
            };
        let unavailable = || error(503, "sector-screener-unavailable");
        let Some(path) = &self.catalog else {
            return Some(unavailable());
        };
        // 원본처럼 v2 검증 실패는 None으로 전달하고 같은 설정 폴더의 구버전 바이트를 읽는다.
        let v2 = chart_sector_catalog::load(Some(path)).ok();
        let fallback = if v2.is_none() {
            use std::io::Read;
            let Some(parent) = path.parent() else {
                return Some(unavailable());
            };
            let Ok(file) = std::fs::File::open(parent.join("sector-catalog.json")) else {
                return Some(unavailable());
            };
            let mut bytes = Vec::new();
            if file.take(256 * 1024 + 1).read_to_end(&mut bytes).is_err() {
                return Some(unavailable());
            }
            bytes
        } else {
            Vec::new()
        };
        let catalog = match chart_sector_explorer::v1::catalog(true, v2.as_deref(), &fallback) {
            Ok(catalog) => catalog,
            Err(e) => return Some(error(e.status, &e.reason)),
        };
        let provider = self.provider.name();
        let context = Context::for_provider(self.time.now(), provider);
        // v2와 동일한 실행 슬롯·분당 예산을 사용하는 바로 그 인스턴스다.
        let reply = self
            .explorer
            .v1_reply(&request, &catalog, provider, &context);
        Some(ServiceReply::DashboardBytes(reply.status, reply.body))
    }
    fn sector(&self, method: &str, path: &str, query: &str) -> Option<ServiceReply> {
        let Some(catalog_path) = &self.catalog else {
            return Some(ServiceReply::Dashboard(
                404,
                json!({"kind":"sector-explorer-disabled"}),
            ));
        };
        let req = match chart_sector_explorer::parse_query(method, &format!("{path}?{query}")) {
            Ok(Some(req)) => req,
            Ok(None) => return None,
            Err(e) => return Some(error(e.status, &e.reason)),
        };
        let invalid = |e: chart_sector_catalog::CatalogError| {
            ServiceReply::Dashboard(
                503,
                json!({"error":"catalog-invalid","kind":"catalog-invalid","reason":e.reason()}),
            )
        };
        if req == SectorRequest::Catalog {
            // 목록에는 장 시각·저장소·엔진이 필요 없다. 느린 상세 조회의 잠금도 기다리지 않는다.
            return Some(
                match chart_sector_catalog::load(Some(catalog_path))
                    .and_then(|c| chart_sector_catalog::catalog_payload(Some(&c)))
                {
                    Ok(value) => {
                        let bytes = value.to_json().into_bytes();
                        if bytes.len() > chart_sector_explorer::MAX_RESPONSE {
                            error(503, "response-too-large")
                        } else {
                            ServiceReply::DashboardBytes(200, bytes)
                        }
                    }
                    Err(e) => invalid(e),
                },
            );
        }
        let provider = self.provider.name();
        let now = self.time.now();
        let catalog = match chart_sector_catalog::load(Some(catalog_path)) {
            Ok(c) => c,
            Err(e) => return Some(invalid(e)),
        };
        let ctx = Context::for_provider(now, provider);
        let reply = self.explorer.reply(&req, &catalog, provider, &ctx);
        Some(ServiceReply::DashboardBytes(reply.status, reply.body))
    }
}
fn error(status: u16, reason: &str) -> ServiceReply {
    ServiceReply::Dashboard(status, json!({"error":reason,"kind":reason}))
}
impl ServiceRoutes for SavedApi {
    fn mode(&self) -> &'static str {
        "saved-frames"
    }
    fn body_limit(&self, req: &Request, path: &str, _: u16) -> usize {
        if path != "/api/screener/prepare" {
            return 0;
        }
        let (_, query) = chart_offline_server::service_target(&req.target);
        prepare::check(req, query).unwrap_or(0)
    }
    fn response(&self, req: &Request, path: &str, query: &str, _: u16) -> Option<ServiceReply> {
        let answer = match path {
            "/api/screener/frames" => self.frames(&req.method, query),
            "/api/screener/prepare" => self.prepare(req, query),
            "/api/sector-screener" => return self.sector_v1(&req.method, path, query),
            p if p.starts_with("/api/sector-explorer/v2/") => {
                return self.sector(&req.method, p, query)
            }
            _ => return None,
        };
        Some(match answer {
            Ok(v) => ServiceReply::Dashboard(200, v),
            Err(e) => ServiceReply::Dashboard(e.status, e.body()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn v1_fallback_preserves_legacy_bytes_and_never_creates_store() {
        let directory = std::env::temp_dir().join(format!(
            "chart-v1-route-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        assert!(directory.is_absolute() && !directory.exists());
        std::fs::create_dir(&directory).unwrap();
        let old_path = directory.join("sector-catalog.json");
        let old = include_bytes!("../../../config/sector-catalog.json");
        std::fs::write(&old_path, old).unwrap();
        let bad_v2 = directory.join("sector-catalog-v2.json");
        std::fs::write(&bad_v2, b"{invalid").unwrap();
        let db = directory.join("absent.sqlite");
        let api = SavedApi::with_clock(db.clone(), Some(bad_v2.clone()), Provider::Yahoo, || {
            DateTime::parse_from_rfc3339("2026-12-02T23:00:00Z")
                .unwrap()
                .to_utc()
        })
        .unwrap();
        let Some(ServiceReply::DashboardBytes(status, body)) =
            api.sector_v1("GET", "/api/sector-screener", "sector=XLK")
        else {
            panic!("v1 본문이 필요합니다");
        };
        assert_eq!(status, 200);
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["schema"], "sector-screener-v1");
        assert_eq!(value["sector"]["symbol"], "XLK");
        assert_eq!(std::fs::read(&old_path).unwrap(), old);
        assert_eq!(std::fs::read(&bad_v2).unwrap(), b"{invalid");
        assert!(!db.exists());
        assert!(matches!(
            api.sector_v1("POST", "/api/sector-screener", ""),
            Some(ServiceReply::Dashboard(405, _))
        ));
        assert!(matches!(
            api.sector_v1("GET", "/api/sector-screener", "sector=xlk"),
            Some(ServiceReply::Dashboard(400, _))
        ));
        drop(api);
        // 이 시험에서 직접 생성한 절대경로 셋만 정리한다.
        assert!(old_path.starts_with(&directory) && bad_v2.starts_with(&directory));
        std::fs::remove_file(old_path).unwrap();
        std::fs::remove_file(bad_v2).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }
}
