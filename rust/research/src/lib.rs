//! 연구 조회 전용. AI·수집·Python 실행·기본 경로 탐색·DB 쓰기는 없다.
#![forbid(unsafe_code)]
mod analysis;
mod market;
mod metrics;
mod store;
mod value;
mod zone;
use chart_offline_server::{Request, ServiceReply, ServiceRoutes};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
pub use store::{ResearchStore, Snapshot};
use value::*;
pub use value::{dumps, parse};

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub class: &'static str,
    pub message: String,
}
impl Error {
    pub fn new(class: &'static str, message: impl Into<String>) -> Self {
        Self {
            class,
            message: message.into(),
        }
    }
    pub(crate) fn json(message: &str) -> Self {
        Self::new("JSONDecodeError", message)
    }
    pub(crate) fn sqlite(e: rusqlite::Error) -> Self {
        let class = match &e {
            rusqlite::Error::SqliteFailure(code, _)
                if matches!(
                    code.code,
                    rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
                ) =>
            {
                "DatabaseError"
            }
            _ => "OperationalError",
        };
        Self::new(class, e.to_string())
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.class, self.message)
    }
}
impl std::error::Error for Error {}

pub fn normalize_ticker(code: &str) -> String {
    code.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
        .to_uppercase()
        .chars()
        .take(12)
        .collect()
}
fn check_ticker(ticker: &str) -> Result<()> {
    if ticker.is_empty() {
        return Err(Error::new("ContractError", "ticker-empty"));
    }
    let mut chars = ticker.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_uppercase())
        || !chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.' || c == '-')
    {
        return Err(Error::new("ContractError", "ticker-invalid"));
    }
    Ok(())
}
pub(crate) fn timestamp(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(Error::new("ContractError", "as_of-empty"));
    }
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|t| {
            t.with_timezone(&chrono::Utc)
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string()
        })
        .map_err(|_| {
            Error::new(
                "ContractError",
                if raw.contains('T') && !raw.ends_with('Z') && !raw[10..].contains(['+', '-']) {
                    "as_of-timezone-required"
                } else {
                    "as_of-invalid"
                },
            )
        })
}
fn chart() -> Value {
    json!({"available":false,"reason":"not-requested","note":"기술적 분석 · 펀더멘털 미반영"})
}
const CHART_LIMIT: &str =
    "차트 앱의 기술적 판단을 연결하지 못했습니다(앱 미실행 또는 스냅샷 없음).";

/// 정규화된 종목과 명시 시계로 summary 전체값을 계산한다. 예외 이름·문구를 보존한다.
pub fn summary(db: &ResearchStore, ticker: &str, as_of: &str, today: &str) -> Result<Value> {
    let ticker = ticker.to_uppercase();
    check_ticker(&ticker)?;
    let when = timestamp(as_of)?;
    let snap = db.snapshot(&ticker, &when)?;
    for f in &snap.facts {
        if !f.is_object() {
            return Err(Error::new(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", type_name(f)),
            ));
        }
    }
    let business: Vec<_> = snap
        .facts
        .iter()
        .filter(|f| f["scope"] != "market-price")
        .cloned()
        .collect();
    let prices: Vec<_> = snap
        .facts
        .iter()
        .filter(|f| f["scope"] == "market-price")
        .cloned()
        .collect();
    let mut calculation = metrics::build(&business)?;
    let vix = db.snapshot("VIX", &when)?.facts;
    let short = snap
        .facts
        .iter()
        .filter(|f| f["metric"] == "short_interest_shares" || f["metric"] == "days_to_cover")
        .cloned()
        .collect::<Vec<_>>();
    let mut market = market::market(&vix, &short)?;
    let spy = db.snapshot("SPY", &when)?.facts;
    let etf = db
        .meta(&format!("sector:{ticker}"))?
        .filter(|s| !s.is_empty());
    let sector = if let Some(etf) = &etf {
        db.snapshot(etf, &when)?.facts
    } else {
        vec![]
    };
    let relative = market::relative(&prices, &spy, &sector, etf.as_deref())?;
    let valuation = market::valuation(&business, &prices, &calculation.metrics)?;
    let zone = zone::build(&valuation, &calculation.metrics, &business)?;
    for source in [&market, &relative, &valuation, &zone] {
        calculation.limitations.extend(
            arr(&source["limitations"])?
                .iter()
                .map(|v| text(v).to_owned()),
        );
        if std::ptr::eq(source, &market) {
            if truth(&market["short_interest"]) {
                calculation.limitations.push("공매도 잔고는 결제일 기준이며 공개 지연이 있어 현재 포지션과 다를 수 있습니다.".into());
            }
            if truth(&market["vix"]) {
                calculation.limitations.push(
                    "VIX는 S&P 500의 약 30일 변동성 기대이며 개별 기업의 방향 지표가 아닙니다."
                        .into(),
                );
            }
        }
        if std::ptr::eq(source, &relative) && truth(&relative["excess"]) {
            calculation.limitations.push(
                "상대 성과는 같은 기간 수익률 차이이며 향후 방향을 보장하지 않습니다.".into(),
            );
        }
    }
    if snap.excerpts.is_empty() {
        calculation
            .limitations
            .push("8-K 발표 자료 문단 근거가 없어 경영진 설명을 직접 인용하지 못했습니다.".into());
    }
    calculation.limitations.push(CHART_LIMIT.into());
    // packet이 반환하기 전에 읽는 필수 인용 필드도 검증한다.
    for e in &snap.excerpts {
        get(e, "excerpt_id")?;
    }
    for f in &business {
        get(f, "fact_id")?;
        get(f, "source_doc_id")?;
    }
    for f in vix.iter().chain(spy.iter()).chain(sector.iter()) {
        get(f, "source_doc_id")?;
    }
    for e in &snap.events {
        get(e, "event_id")?;
        get(e, "published_at")?;
        arr(get(e, "source_doc_ids")?)?;
    }
    if snap
        .excerpts
        .iter()
        .any(|e| e["publisher"] == "사용자 자료")
    {
        calculation.limitations.push(
            "사용자 제공 자료가 포함되어 있습니다. 원문 출처·시점·정확성은 직접 확인해야 합니다."
                .into(),
        );
    }
    if business.is_empty() && snap.events.is_empty() {
        return Ok(
            json!({"available":false,"ticker":ticker,"as_of":when,"reason":"no-evidence","metrics":[],"analysis":null,"chart":chart()}),
        );
    }
    let analysis = analysis::build(db, &ticker, today)?;
    let mut filings = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for f in &business {
        let doc_id = get(f, "source_doc_id")?;
        if seen.insert(text(doc_id).to_owned()) {
            let doc = db.document(text(doc_id))?.unwrap_or(Value::Null);
            filings.push(json!({"doc_id":doc_id,"published_at":doc.get("published_at").cloned().unwrap_or(json!("")),"form":if truth(&doc["form"]){doc["form"].clone()}else if truth(&doc["title"]){doc["title"].clone()}else{json!("")}}));
        }
    }
    filings.sort_by(|a, b| text(&b["published_at"]).cmp(text(&a["published_at"])));
    filings.truncate(3);
    let excerpts = db.excerpts(&ticker)?;
    calculation.limitations.extend(
        calculation
            .missing
            .iter()
            .map(|m| format!("{m} 자료가 없습니다.")),
    );
    calculation.limitations.push(CHART_LIMIT.into());
    market["relative"] = relative;
    market["valuation"] = valuation;
    Ok(
        json!({"available":true,"ticker":ticker,"as_of":when,"coverage":{"documents":seen.len(),"facts":business.len(),"events":snap.events.len().min(15),"excerpts":excerpts.len(),"userExcerpts":excerpts.iter().filter(|e|e["publisher"]=="사용자 자료").count()},"metrics":calculation.metrics,"market":market,"chart":chart(),"priceZone":zone,"limitations":calculation.limitations,"filings":filings,"analysis":analysis}),
    )
}
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub payload: Value,
}
impl Reply {
    pub fn body(&self) -> Result<Vec<u8>> {
        Ok(dumps(&self.payload)?.into_bytes())
    }
}
fn failure(e: &Error) -> Reply {
    let msg: String = e.message.chars().take(200).collect();
    let kind = if e.class == "TimeoutError" || msg.contains("시간초과") {
        "timeout"
    } else if msg.contains("코드 없음") {
        "invalid"
    } else if msg.contains("없음") || msg.contains("부족") {
        "nodata"
    } else {
        "provider"
    };
    Reply {
        status: if kind == "timeout" { 504 } else { 400 },
        payload: json!({"error":msg,"kind":kind,"upstreamStatus":null,"retryAt":null,"lastSuccessAt":null,"stale":true}),
    }
}
/// Handler.api까지 포함한 실제 /api/research 값. 열기 예외는 원본처럼 Err로 전파한다.
pub fn query(path: &Path, code: &str, as_of: &str, served_at: &str, today: &str) -> Result<Reply> {
    let ticker = normalize_ticker(code);
    if !path.is_file() {
        return Ok(Reply {
            status: 200,
            payload: json!({"available":false,"reason":"no-store","ticker":ticker,"metrics":[],"analysis":null,"servedAt":served_at}),
        });
    }
    let db = ResearchStore::open(path)?;
    let value = summary(&db, &ticker, as_of, today);
    db.close()?;
    match value {
        Ok(mut payload) => {
            payload["servedAt"] = json!(served_at);
            Ok(Reply {
                status: 200,
                payload,
            })
        }
        Err(e) => Ok(failure(&e)),
    }
}
/// 원본의 별도 연구 서비스 계약에 필요한 순수 envelope.
pub fn envelope(payload: &Value, ticker: Option<&str>) -> Value {
    let mut p = payload.clone();
    p["contract"] = json!("momentum-v1");
    if let Some(t) = ticker {
        p["ticker"] = json!(t);
    }
    if p.get("servedAt").is_none() {
        p["servedAt"] = p["as_of"].clone();
    }
    p
}

pub trait Clock: Send + Sync {
    fn now(&self) -> String;
    fn today(&self) -> String;
}
pub struct ResearchRoutes {
    path: PathBuf,
    clock: std::sync::Arc<dyn Clock>,
}
impl ResearchRoutes {
    pub fn new(path: PathBuf, clock: std::sync::Arc<dyn Clock>) -> Self {
        Self { path, clock }
    }
    pub fn response_checked(
        &self,
        request: &Request,
        path: &str,
        query_string: &str,
    ) -> Result<Option<ServiceReply>> {
        if request.method != "GET" || path != "/api/research" {
            return Ok(None);
        }
        let code = query_code(query_string);
        let now = self.clock.now();
        let reply = query(&self.path, &code, &now, &now, &self.clock.today())?;
        Ok(Some(ServiceReply::DashboardBytes(
            reply.status,
            reply.body()?,
        )))
    }
}
impl ServiceRoutes for ResearchRoutes {
    fn mode(&self) -> &'static str {
        "research-read-only"
    }
    fn response(&self, r: &Request, path: &str, q: &str, _port: u16) -> Option<ServiceReply> {
        match self.response_checked(r, path, q) {
            Ok(v) => v,
            Err(_) => Some(ServiceReply::DashboardBytes(500, Vec::new())),
        }
    }
}
fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            };
            if let Some(n) = hex(bytes[i + 1])
                .zip(hex(bytes[i + 2]))
                .map(|(a, b)| a * 16 + b)
            {
                out.push(n);
                i += 3;
                continue;
            } else {
                out.push(bytes[i]);
            }
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn query_code(query: &str) -> String {
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find_map(|(k, v)| (decode(k) == "code" && !v.is_empty()).then(|| decode(v)))
        .unwrap_or_default()
}
