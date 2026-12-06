//! 명시한 DB 한 곳에 저장 프레임·패턴·작업을 연결한다. Yahoo 수집은 명시 동의로만 켠다.
use crate::toss_live::TossLive;
use chart_analysis_jobs::{random_token, AnalysisApi, AnalysisJobs, LookupError, Runtime};
use chart_market_cache::{CacheConfig, CacheError, JobError, LookupOptions, MarketCache};
use chart_market_store::{seconds_from_micros, MarketStore, StoreError};
use chart_market_universe::norm_code;
use chart_offline_server::{Request, ServiceReply, ServiceRoutes, StreamReply};
use chart_pattern_api::{Features, PatternApi};
use chart_pattern_async::{
    AsyncPatterns, Error as AsyncError, Family, PatternExecutor, PatternJobsApi, PatternServices,
    ServiceStack,
};
use chart_pattern_publish::{FamilyEngines, PatternPublisher};
use chart_realtime::{
    MarketContextInput, RealtimeRoutes, RouteError, RouteReply, Sources, Subscription,
};
use chart_research::{Clock as ResearchClock, ResearchRoutes};
use chart_saved_api::{Provider, SavedApi, SharedSaved};
use chart_sector_watch::WatchRoutes;
use chart_service_policy::{Env, Feature, Policy};
use chart_trades_journal::trades;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

type Now = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// 명시 인자로만 여는 선택 라우트. 기본값은 연구·감시 모두 미연결이다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub research_db: Option<PathBuf>,
    pub monitor: bool,
    /// `--yahoo-live`일 때 이 프로세스가 보낼 수 있는 Yahoo 요청 수 상한.
    /// 기본값은 검증 당시와 같은 3이며, 데스크톱 실행기는 명시적으로 올린다.
    pub yahoo_budget: u32,
}
/// 원본 `Handler.api`가 붙이는 `servedAt` 형식(초 단위, +00:00).
fn utc_iso(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(SecondsFormat::Secs, false)
}
/// 연구 조회 시계. as_of는 `Z`, servedAt은 `+00:00` 표기라는 원본 계약을 나눈다.
struct ResearchClockAdapter(Now);
impl ResearchClock for ResearchClockAdapter {
    fn now(&self) -> String {
        utc_iso((self.0)())
    }
    fn today(&self) -> String {
        (self.0)().format("%Y-%m-%d").to_string()
    }
}

/// 자료가 없을 때 원본의 공급처 실패·수집기 없음 분기를 사용한다.
/// 외부 호출·키·설정 탐색은 없고 Toss 활성화는 제품에서 항상 꺼져 있다.
#[derive(Default)]
pub struct RealtimeData {
    pub market_context: Option<MarketContextInput>,
    pub minute_progress: Option<Result<Option<Value>, RouteError>>,
}
impl Sources for RealtimeData {
    fn enabled(&self) -> bool {
        false
    }
    fn subscribe(&self, _: &str) -> Result<Box<dyn Subscription>, RouteError> {
        Err(RouteError::new("Toss not configured"))
    }
    fn snapshot(&self, _: &str) -> Result<Vec<Value>, RouteError> {
        Err(RouteError::new("Toss not configured"))
    }
    fn market_context(&self, _: &str) -> MarketContextInput {
        self.market_context.clone().unwrap_or(MarketContextInput {
            provider_failed: true,
            ..Default::default()
        })
    }
    fn minute_progress(&self, _: &str, _: &str) -> Result<Option<Value>, RouteError> {
        self.minute_progress.clone().unwrap_or(Ok(None))
    }
}
fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Toss => "toss",
        Provider::Yahoo => "yfinance",
    }
}

impl chart_realtime::Clock for ResearchClockAdapter {
    fn unix_seconds(&self) -> f64 {
        seconds_from_micros((self.0)().timestamp_micros())
    }
    fn iso_now(&self) -> String {
        utc_iso((self.0)())
    }
}
/// `StreamSession`은 전체 HTTP 헤더를 쓰지만 앱 전송 계층은 헤더를 이미 쓴다.
/// 한 번의 헤더 블록만 버리고 이후 SSE 바이트·flush·오류는 그대로 전달한다.
struct StreamBody<'a> {
    output: &'a mut dyn io::Write,
    matched: usize,
    body: bool,
}
impl io::Write for StreamBody<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut start = 0;
        if !self.body {
            for (index, byte) in bytes.iter().enumerate() {
                self.matched = if *byte == b"\r\n\r\n"[self.matched] {
                    self.matched + 1
                } else {
                    usize::from(*byte == b'\r')
                };
                if self.matched == 4 {
                    self.body = true;
                    start = index + 1;
                    break;
                }
            }
            if !self.body {
                return Ok(bytes.len());
            }
        }
        self.output.write_all(&bytes[start..])?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

/// 검증된 HTTPS 구현만 연결한다. 키·홈·설정·프록시 자동 탐색이나 자동 재시도는 없다.
/// 한 프로세스의 실제 Yahoo 요청은 최대 3회이며 명시 User-Agent는 하위 클라이언트가 붙인다.
pub struct LiveYahoo(Mutex<chart_yahoo_fetch::Client>);
impl LiveYahoo {
    /// `request_budget`은 이 프로세스가 보낼 수 있는 공급처 요청 수다.
    pub fn new(request_budget: u32) -> io::Result<Self> {
        chart_yahoo_fetch::Client::new(chart_yahoo_fetch::ClientOptions {
            max_attempts: 1,
            request_budget: request_budget.max(1) as usize,
            ..Default::default()
        })
        .map(|client| Self(Mutex::new(client)))
        .map_err(io::Error::other)
    }
    /// 명시 검산 호출자가 원문과 함께 기록할 전송 시도. 제품은 기록 경로를 찾지 않는다.
    pub fn attempts(&self) -> io::Result<Vec<chart_yahoo_fetch::Attempt>> {
        self.0
            .lock()
            .map(|client| client.attempts.clone())
            .map_err(|_| io::Error::other("공급처 잠금 오류"))
    }
}
impl chart_collector::YahooClient for LiveYahoo {
    fn history(
        &self,
        symbol: &str,
        timeframe: chart_collector::Period,
    ) -> chart_collector::Result<Vec<u8>> {
        self.0
            .lock()
            .map_err(|_| chart_collector::Error::named("RuntimeError", "공급처 잠금 오류"))?
            .fetch(symbol, timeframe)
            .map(|reply| reply.body)
            .map_err(|error| {
                let mut out = chart_collector::Error::named(
                    if error.status == Some(429) {
                        "YFRateLimitError"
                    } else {
                        "RuntimeError"
                    },
                    error.message,
                );
                out.status = error.status;
                out
            })
    }
}

struct Opened {
    cache: MarketCache,
    store: Arc<MarketStore>,
    publisher: Arc<PatternPublisher>,
}
type CandleClient = Arc<dyn chart_collector::YahooClient>;

#[derive(Default)]
pub struct CandleClients {
    pub yahoo: Option<CandleClient>,
    pub toss: Option<CandleClient>,
}

struct Services {
    path: PathBuf,
    provider: Provider,
    features: Features,
    now: Now,
    clients: CandleClients,
    // 읽기 전용 조회는 생성 중에도 기다리지 않는다. 성공한 초기화만 공유하고 실패는 재시도한다.
    current: OnceLock<Opened>,
    opening: Mutex<()>,
}
impl Services {
    fn instance(&self) -> Result<&Opened, CacheError> {
        if let Some(v) = self.current.get() {
            return Ok(v);
        }
        let _guard = self
            .opening
            .lock()
            .map_err(|_| CacheError::named("RuntimeError", "shared-cache-lock"))?;
        if let Some(v) = self.current.get() {
            return Ok(v);
        }
        let now = self.now.clone();
        let retry_clock = self.now.clone();
        let cache = MarketCache::open(
            &self.path,
            CacheConfig {
                clock: Arc::new(move || seconds_from_micros(now().timestamp_micros())),
                busy_factory: Arc::new(move |reason| {
                    let mut error = chart_market_cache::QueueBusy::new(reason);
                    error.retry_at = (retry_clock() + chrono::TimeDelta::seconds(2))
                        .to_rfc3339_opts(SecondsFormat::AutoSi, false);
                    error
                }),
                ..Default::default()
            },
        )?;
        let store = cache.store()?;
        // 세 계열 계산기를 실제 Rust 구현으로 주입한다. 없으면 가짜 성공을 만들지 않는다.
        let publisher = Arc::new(PatternPublisher::with_engines(
            store.clone(),
            FamilyEngines::new(
                chart_flag_patterns::analyze,
                chart_triangle_patterns::analyze,
                chart_structure_patterns::analyze,
            ),
        ));
        Ok(self.current.get_or_init(|| Opened {
            cache,
            store,
            publisher,
        }))
    }
    fn lookup(
        &self,
        code: &str,
        tf: &str,
        force: bool,
        background: bool,
    ) -> Result<Value, CacheError> {
        self.lookup_options(
            code,
            tf,
            LookupOptions {
                force,
                background,
                ..Default::default()
            },
        )
    }
    fn lookup_options(
        &self,
        code: &str,
        tf: &str,
        options: LookupOptions,
    ) -> Result<Value, CacheError> {
        let provider =
            if tf == "D" && !code.starts_with('^') && !chart_market_universe::is_coin(code) {
                self.provider
            } else {
                Provider::Yahoo
            };
        self.lookup_from(provider, code, tf, options)
    }

    fn lookup_from(
        &self,
        provider: Provider,
        code: &str,
        tf: &str,
        mut options: LookupOptions,
    ) -> Result<Value, CacheError> {
        let client = match provider {
            Provider::Yahoo => &self.clients.yahoo,
            Provider::Toss => &self.clients.toss,
        };
        let source = provider_name(provider);
        // 이전 빌드가 다른 공급처의 키에 쓴 저장본은 원천이 일치할 때만 읽는다.
        options.cache_source = Some(source);
        let collect: chart_market_cache::Source = match client {
            None => Arc::new(|_| Err(JobError::failed("collector-unavailable"))),
            Some(client) => {
                let (client, now, code, tf) = (
                    client.clone(),
                    self.now.clone(),
                    code.to_owned(),
                    tf.to_owned(),
                );
                Arc::new(move |force| {
                    let period =
                        chart_collector::Period::parse(&tf).map_err(JobError::from_error)?;
                    let clock = now.clone();
                    chart_collector::Collector::with_source(
                        client.clone(),
                        Arc::new(move || clock()),
                        Arc::new(chart_collector::ExchangeCalendar),
                        None,
                        source,
                    )
                    .lookup(
                        &code,
                        period,
                        LookupOptions {
                            force,
                            ..Default::default()
                        },
                    )
                    .map_err(|error| {
                        let mut cache = CacheError::named(&error.name, &error.message);
                        cache.error = Box::new(JobError::from_error(error));
                        JobError::from_error(cache)
                    })
                })
            }
        };
        self.instance()?
            .cache
            .lookup(source, code, tf, collect, options)
    }
    /// 원본 `_cached_market`이 조회값에 붙이는 응답 시점 메타와 패턴 발행.
    fn enrich(&self, payload: &Value) -> Result<Value, LookupError> {
        let cache = json!({"cacheHit":payload["cacheHit"],"cacheAge":payload["cacheAge"],"stale":payload["stale"]});
        let out = chart_market_response::with_meta(payload, &cache, (self.now)())
            .map_err(|e| LookupError::provider(e.to_string()))?;
        if !self.features.any() {
            return Ok(out);
        }
        self.instance()
            .map_err(lookup_error)?
            .publisher
            .attach_features(&out, (self.now)(), self.features, true)
            .map_err(|e| LookupError::provider(e.to_string()))
    }
    fn analysis(
        &self,
        code: &str,
        tf: &str,
        force: bool,
        background: bool,
    ) -> Result<Value, LookupError> {
        let payload = self
            .lookup(code, if tf == "H4" { tf } else { "D" }, force, background)
            .map_err(lookup_error)?;
        self.enrich(&payload)
    }
}
/// 원본 `parse_qs`의 첫 값 규칙과 퍼센트 디코딩만 재현한다. 빈 값은 기본값으로 본다.
fn query_value(query: &str, key: &str) -> String {
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if decode(name) == key && !value.is_empty() {
            return decode(value);
        }
    }
    String::new()
}
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(byte) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn curated_discover_basket(preset: &str) -> Option<(&'static str, &'static [(&'static str, &'static str, &'static str)])> {
    match preset {
        "curated_ai_semi" => Some((
            "US",
            &[
                ("NVDA", "NVIDIA", "stock"),
                ("AMD", "AMD", "stock"),
                ("AVGO", "Broadcom", "stock"),
                ("TSM", "TSMC", "stock"),
                ("MU", "Micron", "stock"),
                ("MRVL", "Marvell", "stock"),
                ("ASML", "ASML", "stock"),
                ("SMCI", "Super Micro", "stock"),
                ("ARM", "Arm Holdings", "stock"),
                ("PLTR", "Palantir", "stock"),
                ("MSFT", "Microsoft", "stock"),
                ("GOOGL", "Alphabet", "stock"),
                ("META", "Meta Platforms", "stock"),
                ("AMZN", "Amazon", "stock"),
                ("ANET", "Arista Networks", "stock"),
                ("VRT", "Vertiv", "stock"),
                ("ALAB", "Astera Labs", "stock"),
                ("CRDO", "Credo Technology", "stock"),
                ("NBIS", "Nebius Group", "stock"),
                ("IONQ", "IonQ", "stock"),
            ],
        )),
        "curated_space_defense" => Some((
            "US",
            &[
                ("RKLB", "Rocket Lab", "stock"),
                ("ASTS", "AST SpaceMobile", "stock"),
                ("LUNR", "Intuitive Machines", "stock"),
                ("PL", "Planet Labs", "stock"),
                ("SATL", "Satellogic", "stock"),
                ("BKSY", "BlackSky", "stock"),
                ("RDW", "Redwire", "stock"),
                ("SPIR", "Spire Global", "stock"),
                ("KTOS", "Kratos Defense", "stock"),
                ("AVAV", "AeroVironment", "stock"),
                ("LMT", "Lockheed Martin", "stock"),
                ("RTX", "RTX Corp", "stock"),
                ("NOC", "Northrop Grumman", "stock"),
                ("LHX", "L3Harris", "stock"),
                ("GD", "General Dynamics", "stock"),
                ("JOBY", "Joby Aviation", "stock"),
                ("ACHR", "Archer Aviation", "stock"),
                ("RCAT", "Red Cat", "stock"),
                ("ONDS", "Ondas Holdings", "stock"),
                ("UMAC", "Unusual Machines", "stock"),
            ],
        )),
        "curated_energy_nuclear" => Some((
            "US",
            &[
                ("CEG", "Constellation Energy", "stock"),
                ("VST", "Vistra", "stock"),
                ("GEV", "GE Vernova", "stock"),
                ("OKLO", "Oklo", "stock"),
                ("SMR", "NuScale Power", "stock"),
                ("NNE", "Nano Nuclear", "stock"),
                ("CCJ", "Cameco", "stock"),
                ("UEC", "Uranium Energy", "stock"),
                ("UUUU", "Energy Fuels", "stock"),
                ("ETN", "Eaton", "stock"),
                ("PWR", "Quanta Services", "stock"),
                ("EME", "EMCOR Group", "stock"),
                ("FIX", "Comfort Systems", "stock"),
                ("MOD", "Modine Manufacturing", "stock"),
                ("CLS", "Celestica", "stock"),
                ("FLNC", "Fluence Energy", "stock"),
                ("FSLR", "First Solar", "stock"),
                ("ENPH", "Enphase Energy", "stock"),
                ("BE", "Bloom Energy", "stock"),
                ("NRG", "NRG Energy", "stock"),
            ],
        )),
        "curated_kr_leaders" => Some((
            "KR",
            &[
                ("005930.KS", "삼성전자", "stock"),
                ("000660.KS", "SK하이닉스", "stock"),
                ("373220.KS", "LG에너지솔루션", "stock"),
                ("207940.KS", "삼성바이오로직스", "stock"),
                ("005380.KS", "현대차", "stock"),
                ("000270.KS", "기아", "stock"),
                ("035420.KS", "NAVER", "stock"),
                ("035720.KS", "카카오", "stock"),
                ("012450.KS", "한화에어로스페이스", "stock"),
                ("064350.KS", "현대로템", "stock"),
                ("329180.KS", "HD현대중공업", "stock"),
                ("010120.KS", "LS ELECTRIC", "stock"),
                ("267260.KS", "HD현대일렉트릭", "stock"),
                ("009540.KS", "HD한국조선해양", "stock"),
                ("034020.KS", "두산에너빌리티", "stock"),
                ("196170.KQ", "알테오젠", "stock"),
                ("247540.KQ", "에코프로비엠", "stock"),
                ("086520.KQ", "에코프로", "stock"),
                ("042700.KS", "한미반도체", "stock"),
                ("006400.KS", "삼성SDI", "stock"),
            ],
        )),
        "curated_crypto_major" => Some((
            "CRYPTO",
            &[
                ("BTC-USD", "Bitcoin", "crypto"),
                ("ETH-USD", "Ethereum", "crypto"),
                ("SOL-USD", "Solana", "crypto"),
                ("XRP-USD", "XRP", "crypto"),
                ("DOGE-USD", "Dogecoin", "crypto"),
                ("ADA-USD", "Cardano", "crypto"),
                ("LINK-USD", "Chainlink", "crypto"),
                ("AVAX-USD", "Avalanche", "crypto"),
                ("BNB-USD", "BNB", "crypto"),
                ("SUI20947-USD", "Sui", "crypto"),
                ("COIN", "Coinbase", "stock"),
                ("MSTR", "Strategy (MSTR)", "stock"),
                ("MARA", "MARA Holdings", "stock"),
                ("CLSK", "CleanSpark", "stock"),
                ("IREN", "IREN", "stock"),
                ("HOOD", "Robinhood", "stock"),
            ],
        )),
        _ => None,
    }
}

/// Toss 비활성 원본 검색. 코인 검색 결과가 있으면 일반 목록보다 먼저 반환한다.
fn discover_yahoo_us(
    preset: &str,
    count: usize,
    now: DateTime<Utc>,
) -> Result<Value, (u16, String, &'static str)> {
    if let Some((market, rows)) = curated_discover_basket(preset) {
        let assets: Vec<Value> = rows
            .iter()
            .take(count.max(1))
            .map(|(sym, name, kind)| {
                json!({
                    "symbol": sym,
                    "name": name,
                    "kind": kind,
                    "market": market,
                })
            })
            .collect();
        return Ok(json!({
            "preset": preset,
            "source": "curated-theme",
            "fetchedAt": now.to_rfc3339(),
            "assets": assets,
        }));
    }
    const ALLOWED: &[&str] = &[
        "day_gainers",
        "most_actives",
        "small_cap_gainers",
        "growth_technology_stocks",
        "undervalued_growth_stocks",
        "undervalued_large_caps",
        "aggressive_small_caps",
        "most_shorted_stocks",
    ];
    if !ALLOWED.contains(&preset) {
        return Err((400, format!("지원하지 않는 추천 프리셋: {preset}"), "invalid"));
    }
    type CacheMap = std::collections::HashMap<(String, usize), (DateTime<Utc>, Value)>;
    static CACHE: OnceLock<Mutex<CacheMap>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(CacheMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((at, value)) = guard.get(&(preset.to_owned(), count)) {
            if (now - *at).num_seconds().abs() < 60 {
                return Ok(value.clone());
            }
        }
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .build()
        .map_err(|e| (502, format!("HTTP 클라이언트 오류: {e}"), "provider"))?;
    let fetch_count = (count * 2).min(60);
    let url = format!(
        "https://query1.finance.yahoo.com/v1/finance/screener/predefined/saved?formatted=false&scrIds={preset}&count={fetch_count}"
    );
    let resp = client
        .get(&url)
        .send()
        .map_err(|e| (502, format!("Yahoo 추천 조회 실패: {e}"), "provider"))?;
    let status = resp.status().as_u16();
    if status == 429 {
        return Err((429, "Yahoo 요청 한도에 도달했어요. 잠시 후 다시 시도해 주세요.".into(), "rate-limit"));
    }
    if !resp.status().is_success() {
        return Err((502, format!("Yahoo 추천 응답 오류 (HTTP {status})"), "provider"));
    }
    let raw = resp
        .bytes()
        .map_err(|e| (502, format!("Yahoo 추천 응답 읽기 오류: {e}"), "provider"))?;
    let body: Value = serde_json::from_slice(&raw)
        .map_err(|e| (502, format!("Yahoo 추천 JSON 파싱 오류: {e}"), "provider"))?;
    let quotes = body
        .pointer("/finance/result/0/quotes")
        .and_then(Value::as_array)
        .ok_or_else(|| (502, "Yahoo 추천 목록을 찾지 못했어요.".into(), "provider"))?;
    let mut assets = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for q in quotes {
        let Some(sym) = q.get("symbol").and_then(Value::as_str) else {
            continue;
        };
        let sym = sym.trim().to_ascii_uppercase();
        // 미국 일반 상장 티커만 선별 (해외 거래소 접미사 '.' 제외, 워런트/유닛 과도한 길이 제외)
        if sym.is_empty()
            || sym.len() > 6
            || sym.contains('.')
            || !sym.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
            || !sym.as_bytes()[0].is_ascii_uppercase()
            || !seen.insert(sym.clone())
        {
            continue;
        }
        let price = q.get("regularMarketPrice").and_then(Value::as_f64).unwrap_or(0.0);
        let volume = q.get("regularMarketVolume").and_then(Value::as_f64).unwrap_or(0.0);
        if price < 3.0 || volume <= 0.0 {
            continue;
        }
        let name = q
            .get("shortName")
            .or_else(|| q.get("longName"))
            .and_then(Value::as_str)
            .unwrap_or(&sym)
            .to_owned();
        let change_pct = q.get("regularMarketChangePercent").and_then(Value::as_f64);
        let market_cap = q.get("marketCap").and_then(Value::as_f64);
        assets.push(json!({
            "symbol": sym,
            "name": name,
            "kind": "stock",
            "price": price,
            "changePct": change_pct,
            "volume": volume,
            "marketCap": market_cap,
        }));
        if assets.len() >= count {
            break;
        }
    }
    let out = json!({
        "preset": preset,
        "source": "yfinance-screener",
        "fetchedAt": utc_iso(now),
        "count": assets.len(),
        "assets": assets,
    });
    if let Ok(mut guard) = cache.lock() {
        guard.insert((preset.to_owned(), count), (now, out.clone()));
    }
    Ok(out)
}

const EXTRA_COINS: &[(&str, &str)] = &[
    ("BTC-USD", "비트코인 (BTC)"),
    ("ETH-USD", "이더리움 (ETH)"),
    ("SOL-USD", "솔라나 (SOL)"),
    ("XRP-USD", "리플 (XRP)"),
    ("BNB-USD", "바이낸스코인 (BNB)"),
    ("DOGE-USD", "도지코인 (DOGE)"),
    ("ADA-USD", "에이다 (ADA)"),
    ("SUI-USD", "수이 (SUI)"),
    ("AVAX-USD", "아발란체 (AVAX)"),
    ("LINK-USD", "체인링크 (LINK)"),
    ("TAO-USD", "비텐서 (TAO)"),
    ("PEPE-USD", "페페 (PEPE)"),
    ("RENDER-USD", "렌더 (RENDER)"),
    ("ONDO-USD", "온도 (ONDO)"),
    ("NEAR-USD", "니어프로토콜 (NEAR)"),
    ("ARB-USD", "아비트럼 (ARB)"),
];

const EXTRA_EQUITIES: &[(&str, &str)] = &[
    ("AMZN", "아마존"),
    ("GOOGL", "알파벳 A"),
    ("META", "메타 플랫폼스"),
    ("AMD", "AMD"),
    ("AVGO", "브로드컴"),
    ("PLTR", "팔란티어"),
    ("TSM", "TSMC"),
    ("MU", "마이크론"),
    ("RKLB", "로켓랩"),
    ("ASTS", "AST 스페이스모바일"),
    ("PL", "플래닛 랩스"),
    ("CEG", "콘스텔레이션 에너지"),
    ("VST", "비스트라"),
    ("SOXX", "미국 반도체 ETF"),
    ("GLD", "금 현물 ETF"),
    ("TLT", "미국 장기채 20Y ETF"),
    ("012450.KS", "한화에어로스페이스"),
    ("064350.KS", "현대로템"),
    ("267260.KS", "HD현대일렉트릭"),
    ("034020.KS", "두산에너빌리티"),
    ("035720.KS", "카카오"),
];

fn expanded_universe_entries() -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for &s in chart_market_universe::UNIVERSE {
        if seen.insert(s) {
            out.push(json!({"symbol": s, "name": chart_market_universe::name(s)}));
        }
    }
    for &(s, name) in EXTRA_EQUITIES {
        if seen.insert(s) {
            out.push(json!({"symbol": s, "name": name}));
        }
    }
    for &(s, name) in EXTRA_COINS {
        if seen.insert(s) {
            out.push(json!({"symbol": s, "name": name, "market": "코인 · Binance", "source": "binance"}));
        }
    }
    out
}

fn search_assets(query: &str) -> Value {
    let q = query
        .trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
        .to_uppercase();
    let is_coin_kw = matches!(q.as_str(), "코인" | "COIN" | "CRYPTO" | "크립토" | "암호화폐" | "가상화폐");
    let mut seen_coins = std::collections::HashSet::new();
    let mut coins: Vec<Value> = Vec::new();
    for &(s, name) in EXTRA_COINS {
        if (is_coin_kw || (!q.is_empty() && format!("{s}{name}").to_uppercase().contains(&q)))
            && seen_coins.insert(s)
        {
            coins.push(json!({"symbol": s, "name": name, "market": "코인 · Binance", "source": "binance"}));
        }
    }
    for &s in chart_market_universe::COINS {
        let name = chart_market_universe::name(s);
        if (is_coin_kw || (!q.is_empty() && format!("{s}{name}").to_uppercase().contains(&q)))
            && seen_coins.insert(s)
        {
            coins.push(json!({"symbol": s, "name": name, "market": "코인 · Binance", "source": "binance"}));
        }
    }
    if !coins.is_empty() {
        return json!({"results": coins});
    }
    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();
    for &s in chart_market_universe::UNIVERSE {
        let name = chart_market_universe::name(s);
        if !q.is_empty() && format!("{s}{name}").to_uppercase().contains(&q) && seen.insert(s) {
            results.push(json!({"symbol": s, "name": name}));
        }
    }
    for &(s, name) in EXTRA_EQUITIES {
        if !q.is_empty() && format!("{s}{name}").to_uppercase().contains(&q) && seen.insert(s) {
            results.push(json!({"symbol": s, "name": name}));
        }
    }
    json!({"results": results})
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn search_yahoo_remote(query: &str, now: DateTime<Utc>) -> Vec<Value> {
    type SearchCache = std::collections::HashMap<String, (DateTime<Utc>, Vec<Value>)>;
    static CACHE: OnceLock<Mutex<SearchCache>> = OnceLock::new();
    let trimmed = query
        .trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c));
    if trimmed.is_empty() {
        return Vec::new();
    }
    let key = trimmed.to_uppercase();
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((ts, cached)) = guard.get(&key) {
            if (now - *ts).num_seconds() < 120 {
                return cached.clone();
            }
        }
    }
    let client = match reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/126.0 Safari/537.36")
        .build()
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let url = format!(
        "https://query2.finance.yahoo.com/v1/finance/search?q={}&quotesCount=10&newsCount=0",
        percent_encode_query(trimmed)
    );
    let raw = match client.get(&url).send().and_then(|r| if r.status().is_success() { r.bytes() } else { Ok(Default::default()) }) {
        Ok(b) if !b.is_empty() => b,
        _ => return Vec::new(),
    };
    let body: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for q in body.get("quotes").and_then(Value::as_array).into_iter().flatten() {
        let Some(sym) = q.get("symbol").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let qtype = q.get("quoteType").and_then(Value::as_str).unwrap_or("");
        if !matches!(qtype, "EQUITY" | "ETF" | "INDEX" | "CRYPTOCURRENCY" | "MUTUALFUND") {
            continue;
        }
        let upper = sym.to_uppercase();
        if !seen.insert(upper.clone()) {
            continue;
        }
        let name = q
            .get("shortname")
            .or_else(|| q.get("longname"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&upper);
        let exch = q
            .get("exchDisp")
            .or_else(|| q.get("exchange"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let market = if exch.is_empty() {
            qtype.to_owned()
        } else {
            format!("{exch} · {qtype}")
        };
        out.push(json!({
            "symbol": upper,
            "name": name,
            "market": market,
            "source": "yfinance",
        }));
        if out.len() >= 10 {
            break;
        }
    }
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 128 {
            guard.clear();
        }
        guard.insert(key, (now, out.clone()));
    }
    out
}

fn search_assets_with_remote(query: &str, now: DateTime<Utc>) -> Value {
    let mut base = search_assets(query);
    let q = query
        .trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c));
    if q.is_empty() {
        return base;
    }
    let mut list = base
        .get_mut("results")
        .and_then(Value::as_array_mut)
        .cloned()
        .unwrap_or_default();
    let mut seen: std::collections::HashSet<String> = list
        .iter()
        .filter_map(|v| v.get("symbol").and_then(Value::as_str).map(|s| s.to_uppercase()))
        .collect();
    for item in search_yahoo_remote(q, now) {
        if let Some(sym) = item.get("symbol").and_then(Value::as_str) {
            if seen.insert(sym.to_uppercase()) {
                list.push(item);
            }
        }
    }
    json!({"results": list})
}
/// 원본 `Handler.api`의 오류 객체·상태 분류. 키 순서까지 그대로 만든다.
fn api_error(
    status: u16,
    message: &str,
    kind: &str,
    upstream_status: Option<i64>,
    retry_at: Option<String>,
    last_success_at: Option<Value>,
) -> ServiceReply {
    let body = json!({
        "error": message.chars().take(200).collect::<String>(),
        "kind": kind,
        "upstreamStatus": upstream_status,
        "retryAt": retry_at,
        "lastSuccessAt": last_success_at,
        "stale": true,
    });
    ServiceReply::Api(status, body)
}
fn failure_kind(message: &str) -> String {
    if message.contains("시간초과") {
        "timeout"
    } else if message.contains("코드 없음") {
        "invalid"
    } else if message.contains("없음") || message.contains("부족") {
        "nodata"
    } else {
        "provider"
    }
    .into()
}
/// 캐시 조회 예외를 원본 `Handler.api`의 상태·본문으로 옮긴다.
fn cache_failure(error: &CacheError) -> ServiceReply {
    let message = error.to_string();
    let (code, upstream, retry_at) = match error.error.as_ref() {
        JobError::QueueBusy(busy) => (
            Some(busy.code.clone()),
            Some(i64::from(busy.status)),
            Some(busy.retry_at.clone()),
        ),
        JobError::Failed(original) => (
            None,
            original
                .downcast_ref::<chart_collector::Error>()
                .and_then(|e| e.status)
                .map(i64::from),
            None,
        ),
        _ => (None, None, None),
    };
    let kind = code.unwrap_or_else(|| failure_kind(&message));
    let upstream = if kind == "queue-busy" { None } else { upstream };
    let status = if kind == "queue-busy" {
        503
    } else if upstream == Some(429) {
        429
    } else if matches!(kind.as_str(), "timeout" | "network-or-timeout") {
        504
    } else if upstream.is_some()
        || matches!(kind.as_str(), "upstream-error" | "market-response-invalid")
    {
        502
    } else {
        400
    };
    api_error(
        status,
        &message,
        &kind,
        upstream,
        retry_at,
        error.last_success_at.clone(),
    )
}
/// 패턴 발행 경계의 예외를 원본 `Handler.api` 오류 객체로 옮긴다.
fn lookup_failure(error: &LookupError) -> ServiceReply {
    let kind = error
        .code
        .clone()
        .unwrap_or_else(|| failure_kind(&error.message));
    let upstream = if kind == "queue-busy" {
        None
    } else {
        error.status
    };
    let status = if kind == "queue-busy" {
        503
    } else if upstream == Some(429) {
        429
    } else if matches!(kind.as_str(), "timeout" | "network-or-timeout") {
        504
    } else if upstream.is_some()
        || matches!(kind.as_str(), "upstream-error" | "market-response-invalid")
    {
        502
    } else {
        400
    };
    api_error(
        status,
        &error.message,
        &kind,
        upstream,
        error.retry_at.clone(),
        Some(
            error
                .last_success_at
                .clone()
                .map_or(Value::Null, Value::String),
        ),
    )
}
/// `trades::backtest`가 낸 Python 예외 문구를 원본 `str(e)`처럼 다룬다.
fn trades_failure(message: &str) -> ServiceReply {
    let text = message
        .split_once(": ")
        .filter(|(class, _)| !class.is_empty() && class.chars().all(|c| c.is_ascii_alphanumeric()))
        .map_or(message, |(_, text)| text);
    api_error(400, text, &failure_kind(text), None, None, None)
}
/// 연구 응답은 원본 `Handler.api` 헤더 계약(`Api`)으로 보낸다.
fn research_reply(reply: ServiceReply) -> ServiceReply {
    match reply {
        // 연구 직렬화기는 비유한 수를 원본 토큰으로 되돌리므로 바이트를 그대로 넘긴다.
        ServiceReply::DashboardBytes(status, body) => ServiceReply::ApiBytes(status, body),
        ServiceReply::Analysis(status, payload) | ServiceReply::Dashboard(status, payload) => {
            ServiceReply::Api(status, payload)
        }
        other => other,
    }
}

fn lookup_error(e: CacheError) -> LookupError {
    let mut error = LookupError::provider(e.to_string());
    if let JobError::QueueBusy(b) = e.error.as_ref() {
        error = error
            .with_code(&b.code)
            .with_status(i64::from(b.status))
            .with_retry_at(&b.retry_at);
    }
    if let JobError::Failed(original) = e.error.as_ref() {
        if let Some(status) = original
            .downcast_ref::<chart_collector::Error>()
            .and_then(|e| e.status)
        {
            error = error.with_status(i64::from(status));
        }
    }
    error.last_success_at = e
        .last_success_at
        .as_ref()
        .and_then(Value::as_str)
        .map(str::to_owned);
    error
}
impl SharedSaved for Services {
    fn opened(&self) -> Option<Arc<MarketStore>> {
        Some(self.current.get()?.store.clone())
    }
    fn prepare(&self, code: &str) -> io::Result<Value> {
        self.lookup_from(
            Provider::Yahoo,
            code,
            "D",
            LookupOptions {
                force: true,
                background: true,
                ..Default::default()
            },
        )
        .map_err(io::Error::other)
    }
}
impl Drop for Services {
    fn drop(&mut self) {
        if let Some(instance) = self.current.get() {
            let _ = instance.cache.close();
        }
    }
}

/// Python의 참/거짓 판정. 문자열·배열·객체의 빈 값도 거짓으로 취급한다.
fn evidence_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|n| n != 0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

/// 원본 `evaluate_structure_evidence`: 저장·게시 없이 확정 일봉의 구조 근거만 평가한다.
/// 시계는 반드시 호출자가 주입하며 기능 동의는 비동기 서비스의 정책이 맡는다.
pub fn structure_evidence(payload: &Value, now: DateTime<Utc>) -> Result<Value, AsyncError> {
    let symbol = payload
        .get("symbol")
        .and_then(Value::as_str)
        .ok_or(AsyncError::InvalidPayload("symbol"))?;
    let default_tf = json!("D");
    let tf = payload.get("tf").unwrap_or(&default_tf);
    if tf != "D" || symbol.starts_with('^') || chart_market_universe::is_coin(symbol) {
        return Ok(json!({"enabled":true,"symbol":symbol,"timeframe":tf,
            "sourceStatus":"unsupported","reason":"stock-daily-only"}));
    }
    let session = payload.get("marketSession").filter(|v| evidence_truthy(v));
    if session.is_some_and(|v| !v.is_object()) {
        return Err(AsyncError::InvalidPayload("marketSession"));
    }
    let state = session.and_then(|v| v.get("state")).unwrap_or(&Value::Null);
    let cutoff = payload
        .get("lastConfirmedTime")
        .filter(|v| evidence_truthy(v));
    let eligible = !state.is_null()
        && state != "unknown"
        && !evidence_truthy(&payload["stale"])
        && !evidence_truthy(&payload["lastError"])
        && (cutoff.is_some() || evidence_truthy(&payload["snapshotEligible"]));
    let default_adjustment = json!("provider-adjusted");
    // dict.get의 기본값은 키가 없을 때만 쓴다. 명시한 null·빈 문자열은 보존한다.
    let adjustment = payload
        .get("adjustmentPolicy")
        .unwrap_or(&default_adjustment);
    let mut result = chart_structure_evidence::analyze_with_context(
        payload
            .get("candles")
            .ok_or(AsyncError::InvalidPayload("candles"))?,
        chart_structure_evidence::JsonParams {
            symbol,
            timeframe: "D",
            confirmed_through: cutoff,
            provisional: false,
            levels: None,
            profile: "baseline",
        },
        payload.get("dataRevision"),
        adjustment.as_str().unwrap_or(""),
    )
    .map_err(AsyncError::Message)?;
    // 엔진의 문자열 인수 경계 밖 JSON도 원본처럼 그대로 표시한다.
    if !adjustment.is_string() {
        if let Some(eligibility) = result.get_mut("dataEligibility") {
            eligibility["adjustmentPolicy"] = adjustment.clone();
        }
        if let Some(patterns) = result["patterns"].as_array_mut() {
            for pattern in patterns {
                pattern["dataEligibility"]["adjustmentPolicy"] = adjustment.clone();
            }
        }
    }
    result["sourceFetchedAt"] = payload["fetchedAt"].clone();
    let precision = if now.timestamp_subsec_micros() == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    result["evaluatedAt"] = json!(now.to_rfc3339_opts(precision, false));
    result["provisionalEligible"] = json!(false);
    if !eligible {
        result["sourceStatus"] = json!("paused");
        result["reason"] = json!("data-paused");
        if let Some(patterns) = result["patterns"].as_array_mut() {
            for pattern in patterns {
                pattern["dataEligibility"]["state"] = json!("paused");
                pattern["dataEligibility"]["reason"] = json!("data-paused");
            }
        }
    }
    Ok(result)
}

/// 게시자에 앱 시계를 전달하는 경계. 기본 PublisherExecutor의 벽시계를 복제하지 않는다.
struct ClockedPublisher {
    publisher: Arc<PatternPublisher>,
    now: Now,
}
impl PatternExecutor for ClockedPublisher {
    fn evaluate(
        &self,
        family: Family,
        payload: &Value,
        levels: Option<&Value>,
    ) -> Result<Value, AsyncError> {
        self.publisher
            .evaluate_family_with_levels(
                family
                    .publishable()
                    .ok_or(AsyncError::EvidenceUnavailable)?,
                payload,
                (self.now)(),
                levels,
            )
            .map_err(AsyncError::Publisher)
    }
}
/// 저장소는 원본처럼 첫 실제 제출까지 열지 않는다. 실행기와 설정은 같은 열린 인스턴스에서 고정한다.
struct DeferredPatterns {
    services: Arc<Services>,
    policy: Arc<Policy>,
}
impl DeferredPatterns {
    fn stack(&self) -> Result<ServiceStack, AsyncError> {
        let opened = self
            .services
            .instance()
            .map_err(|e| AsyncError::Message(e.to_string()))?;
        let now = self.services.now.clone();
        Ok(ServiceStack::new(
            self.policy.clone(),
            opened.store.clone(),
            opened.publisher.clone(),
            Some(Arc::new(move |payload| structure_evidence(payload, now()))),
        ))
    }
}
impl PatternServices for DeferredPatterns {
    fn gate(&self, family: Family) -> Result<bool, AsyncError> {
        let feature = match family {
            Family::Horizontal => Feature::HorizontalPatterns,
            Family::Flag => Feature::FlagPatterns,
            Family::Triangle => Feature::TrianglePatterns,
            Family::Structure => Feature::StructurePatterns,
            Family::Evidence => Feature::StructureEvidenceV2,
        };
        self.policy
            .feature(feature)
            .map_err(|e| AsyncError::Policy(e.to_string()))
    }
    fn shared_enabled(&self) -> Result<bool, AsyncError> {
        self.policy
            .shared_cache()
            .map_err(|e| AsyncError::Policy(e.to_string()))
    }
    fn supported(&self, symbol: &str, timeframe: &str, family: Family) -> bool {
        !family.is_evidence() && chart_pattern_api::supported(symbol, timeframe, family.name())
    }
    fn evidence_supported(&self, symbol: &str, timeframe: &str) -> bool {
        timeframe == "D" && !symbol.starts_with('^') && !chart_market_universe::is_coin(symbol)
    }
    fn freeze(&self) -> Result<Arc<dyn PatternExecutor>, AsyncError> {
        let opened = self
            .services
            .instance()
            .map_err(|e| AsyncError::Message(e.to_string()))?;
        Ok(Arc::new(ClockedPublisher {
            publisher: opened.publisher.clone(),
            now: self.services.now.clone(),
        }))
    }
    fn settings(&self, symbol: &str, timeframe: &str) -> Result<Value, AsyncError> {
        self.stack()?.settings(symbol, timeframe)
    }
    fn evaluate_evidence(&self, payload: &Value) -> Result<Value, AsyncError> {
        self.stack()?.evaluate_evidence(payload)
    }
}
/// 명령행의 명시 동의만 정책에 넣는다. 모든 스위치를 덮어 사용자 설정을 탐색하지 않는다.
fn explicit_policy(
    path: PathBuf,
    features: Features,
    monitor: bool,
    evidence: bool,
) -> Arc<Policy> {
    let mut env = Env::new();
    for feature in Feature::ALL {
        let enabled = match feature {
            Feature::SharedCache | Feature::SectorExplorerV2 => true,
            Feature::HorizontalPatterns => features.enabled("horizontal"),
            Feature::FlagPatterns => features.enabled("flag"),
            Feature::TrianglePatterns => features.enabled("triangle"),
            Feature::StructurePatterns => features.enabled("structure"),
            Feature::ServerMonitor => monitor,
            Feature::StructureEvidenceV2 => evidence,
        };
        env.set(feature.env_key(), if enabled { "1" } else { "0" });
    }
    Arc::new(Policy::new(path, env))
}

pub struct SharedApi {
    services: Arc<Services>,
    policy: Arc<Policy>,
    toss_realtime: Option<Arc<TossLive>>,
    saved: SavedApi,
    patterns: PatternApi,
    analysis: AnalysisApi,
    pattern_jobs: PatternJobsApi,
    async_patterns: Arc<AsyncPatterns>,
    aux: chart_aux_api::AuxApi,
    research: Option<ResearchRoutes>,
    realtime: RealtimeRoutes,
    /// 원본 기본 상태(감시 워커 없음)와 같은 503 계약을 그대로 쓴다.
    watch: WatchRoutes,
}
impl SharedApi {
    pub fn new(
        path: PathBuf,
        catalog: Option<PathBuf>,
        provider: Provider,
        features: Features,
    ) -> io::Result<Self> {
        Self::with_options(path, catalog, provider, features, Options::default())
    }
    /// 명시 인자로만 여는 선택 라우트를 받는다. 인자가 없으면 기존 계약 그대로다.
    pub fn with_options(
        path: PathBuf,
        catalog: Option<PathBuf>,
        provider: Provider,
        features: Features,
        options: Options,
    ) -> io::Result<Self> {
        Self::with_clock_options(path, catalog, provider, features, Utc::now, options)
    }
    /// 시계만 주입한다. 검산도 실제 난수·스레드·캐시·저장소를 사용한다.
    pub fn with_clock(
        path: PathBuf,
        catalog: Option<PathBuf>,
        provider: Provider,
        features: Features,
        now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::with_clock_options(path, catalog, provider, features, now, Options::default())
    }
    /// 시계와 선택 라우트를 함께 주입한다. 연구 저장소는 절대경로만 받는다.
    pub fn with_clock_options(
        path: PathBuf,
        catalog: Option<PathBuf>,
        provider: Provider,
        features: Features,
        now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static,
        options: Options,
    ) -> io::Result<Self> {
        Self::with_clock_and_sources(
            path,
            catalog,
            provider,
            features,
            now,
            options,
            CandleClients::default(),
        )
    }
    pub fn with_sources(
        path: PathBuf,
        catalog: Option<PathBuf>,
        provider: Provider,
        features: Features,
        options: Options,
        clients: CandleClients,
    ) -> io::Result<Self> {
        Self::with_clock_and_sources(
            path,
            catalog,
            provider,
            features,
            Utc::now,
            options,
            clients,
        )
    }
    /// 검산 시계와 공급처 경계를 주입해도 동일 Services·캐시·라우트를 실행한다.
    pub fn with_clock_and_sources(
        path: PathBuf,
        catalog: Option<PathBuf>,
        provider: Provider,
        features: Features,
        now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static,
        options: Options,
        clients: CandleClients,
    ) -> io::Result<Self> {
        if options
            .research_db
            .as_ref()
            .is_some_and(|p| !p.is_absolute())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "연구 저장소는 절대경로가 필요합니다",
            ));
        }
        let now: Now = Arc::new(now);
        let services = Arc::new(Services {
            path: path.clone(),
            provider,
            features,
            now: now.clone(),
            clients,
            current: OnceLock::new(),
            opening: Mutex::new(()),
        });
        let token = random_token()?;
        let policy = explicit_policy(path.clone(), features, options.monitor, false);
        let time = now.clone();
        let async_patterns = Arc::new(
            AsyncPatterns::with_options(
                Arc::new(DeferredPatterns {
                    services: services.clone(),
                    policy: policy.clone(),
                }),
                chart_pattern_async::Options {
                    clock: Arc::new(move || seconds_from_micros(time().timestamp_micros())),
                    ..Default::default()
                },
            )
            .map_err(io::Error::other)?,
        );
        let pattern_jobs = PatternJobsApi::new(async_patterns.clone());
        let time = now.clone();
        let monitor_source = services.clone();
        let monitor_policy = policy.clone();
        let cache_policy = policy.clone();
        let aux = chart_aux_api::AuxApi::new(
            Arc::new(move || seconds_from_micros(time().timestamp_micros())),
            Arc::new(|_| Err(chart_aux_api::BacktestError::new("backtest-unavailable"))),
            token.clone(),
            Arc::new(move || monitor_policy.server_monitor().unwrap_or(false)),
            Arc::new(move || cache_policy.shared_cache().unwrap_or(false)),
            Arc::new(move || {
                let opened = monitor_source
                    .instance()
                    .map_err(|e| chart_aux_api::MonitorError::Storage(e.to_string()))?;
                let time = monitor_source.now.clone();
                chart_aux_api::Monitor::new(
                    opened.store.clone(),
                    Arc::new(move || seconds_from_micros(time().timestamp_micros())),
                    features.enabled("triangle"),
                )
            }),
            200,
        );
        let source = services.clone();
        let time = now.clone();
        // 스크리너와 섹터는 확정 Yahoo 일봉만 읽고 준비한다.
        let saved = SavedApi::with_shared(
            path,
            catalog,
            Provider::Yahoo,
            move || time(),
            Some(services.clone()),
        )?;
        let time = now.clone();
        let patterns = PatternApi::with_lazy_store(
            move || {
                source
                    .instance()
                    .map(|s| s.store.clone())
                    .map_err(|e| StoreError::Io(io::Error::other(e)))
            },
            features,
            token.clone(),
            move || time(),
        );
        let time = now.clone();
        let jobs = Arc::new(AnalysisJobs::with_runtime(Runtime {
            clock: Arc::new(move || seconds_from_micros(time().timestamp_micros())),
            ..Default::default()
        }));
        let source = services.clone();
        let analysis = AnalysisApi::new(
            jobs,
            token,
            || true,
            Arc::new(move |code: &str, tf: &str, force, background| {
                source.analysis(code, tf, force, background)
            }),
        );
        let research = options
            .research_db
            .map(|db| ResearchRoutes::new(db, Arc::new(ResearchClockAdapter(now.clone()))));
        let realtime = RealtimeRoutes::new(
            Arc::new(RealtimeData::default()),
            Arc::new(ResearchClockAdapter(now)),
            "SimpleHTTP/0.6 Python/3.14.4",
        );
        Ok(Self {
            services,
            policy,
            toss_realtime: None,
            saved,
            patterns,
            analysis,
            pattern_jobs,
            async_patterns,
            aux,
            research,
            realtime,
            watch: WatchRoutes { watch: None },
        })
    }
    pub fn with_toss_realtime(mut self, client: Option<Arc<TossLive>>) -> Self {
        self.toss_realtime = client;
        self
    }
    /// 검산 또는 명시 자료 공급 경계만 바꾼다. 제품 CLI는 이 주입을 노출하지 않는다.
    /// 외부 공급처 연결 권한을 주는 기능이 아니며 제품 기본값은 계속 비활성이다.
    pub fn with_realtime_sources(mut self, sources: Arc<dyn Sources>) -> Self {
        self.realtime = RealtimeRoutes::new(
            sources,
            Arc::new(ResearchClockAdapter(self.services.now.clone())),
            "SimpleHTTP/0.6 Python/3.14.4",
        );
        self
    }
    /// 구조 근거만 명시적으로 켠다. 다른 패턴·연구·감시 동의는 바꾸지 않는다.
    /// 요청을 받기 전에 호출하는 구성 단계이며 기존 Options 리터럴 계약도 유지한다.
    pub fn with_evidence(mut self) -> io::Result<Self> {
        self.policy = explicit_policy(
            self.services.path.clone(),
            self.services.features,
            self.policy.server_monitor().map_err(io::Error::other)?,
            true,
        );
        let now = self.services.now.clone();
        self.with_pattern_runtime(chart_pattern_async::Options {
            clock: Arc::new(move || seconds_from_micros(now().timestamp_micros())),
            ..Default::default()
        })
    }
    /// 검산 전용 작업 시계·식별자 주입. 계산·저장·비동기 경계는 제품과 같다.
    pub fn with_pattern_runtime(
        mut self,
        options: chart_pattern_async::Options,
    ) -> io::Result<Self> {
        let jobs = Arc::new(
            AsyncPatterns::with_options(
                Arc::new(DeferredPatterns {
                    services: self.services.clone(),
                    policy: self.policy.clone(),
                }),
                options,
            )
            .map_err(io::Error::other)?,
        );
        self.pattern_jobs = PatternJobsApi::new(jobs.clone());
        self.async_patterns = jobs;
        Ok(self)
    }
    /// 원본 `backtest(code)`: 조회 프레임을 이미 이식된 `trades::backtest`에 넘긴다.
    fn backtest(&self, request: &Request, query: &str) -> Option<ServiceReply> {
        if request.method != "GET" {
            return None;
        }
        let code = norm_code(&query_value(query, "code"));
        let reply = if code.is_empty() {
            // 원본 market_lookup은 정규화 뒤 빈 코드를 ValueError로 거절한다.
            api_error(400, "종목 코드 없음", "invalid", None, None, None)
        } else {
            match self.services.lookup(&code, "D", false, false) {
                Ok(fetched) => match self.services.enrich(&fetched) {
                    Ok(frame) => match trades::backtest(&frame) {
                        Ok(mut payload) => {
                            payload["servedAt"] = json!(utc_iso((self.services.now)()));
                            ServiceReply::Api(200, payload)
                        }
                        Err(message) => trades_failure(&message),
                    },
                    Err(error) => lookup_failure(&error),
                },
                Err(error) => cache_failure(&error),
            }
        };
        Some(reply)
    }
    /// 원본 `/api/research`: 명시 절대경로 저장소가 있을 때만 연결한다.
    fn research(&self, request: &Request, path: &str, query: &str) -> Option<ServiceReply> {
        let research = self.research.as_ref()?;
        match research.response_checked(request, path, query) {
            // 원본은 저장소 생성 예외를 do_GET 밖으로 전파해 응답 없이 연결을 닫는다.
            Err(_) => Some(ServiceReply::Abort),
            Ok(None) => None,
            Ok(Some(reply)) => Some(research_reply(reply)),
        }
    }
    /// 원본 화면 GET 경로. 동기 패턴 발행을 거치지 않고 기존 비동기 첨부에 넘긴다.
    fn market_get(&self, path: &str, query: &str) -> Option<ServiceReply> {
        let realtime = self.toss_realtime.is_some();
        let quote_provider = if realtime { "toss" } else { "yfinance" };
        let payload = match path {
            "/api/health" => {
                json!({"status":"ok","version":env!("CARGO_PKG_VERSION"),"provider":quote_provider,"realtime":realtime})
            }
            "/api/market-provider" => {
                json!({"provider":quote_provider,"realtime":realtime,"dailyProvider":provider_name(self.services.provider),"intradayProvider":"yfinance","realtimeScope":"all"})
            }
            "/api/search" => {
                search_assets_with_remote(
                    &query_value(query, "q").chars().take(80).collect::<String>(),
                    (self.services.now)(),
                )
            }
            "/api/universe" => {
                json!({"universe": expanded_universe_entries()})
            }
            "/api/screener/discover" => {
                let preset = query_value(query, "preset");
                let preset = if preset.is_empty() {
                    "day_gainers".to_owned()
                } else {
                    preset
                };
                let count = query_value(query, "count")
                    .parse::<usize>()
                    .unwrap_or(20)
                    .clamp(1, 30);
                match discover_yahoo_us(&preset, count, (self.services.now)()) {
                    Ok(value) => value,
                    Err((status, msg, kind)) => {
                        return Some(api_error(status, &msg, kind, None, None, None));
                    }
                }
            }
            "/api/package" => {
                return Some(ServiceReply::Api(
                    200,
                    json!({"app":"chart-assistant","version":env!("CARGO_PKG_VERSION"),"mode":"live"}),
                ))
            }
            "/api/lookup" | "/api/intraday" => {
                let code = norm_code(&query_value(query, "code"));
                if code.is_empty() {
                    return Some(api_error(
                        400,
                        "종목 코드 없음",
                        "invalid",
                        None,
                        None,
                        None,
                    ));
                }
                let tf = if path == "/api/lookup" {
                    "D".to_owned()
                } else {
                    let value = query_value(query, "tf");
                    if value.is_empty() {
                        "H4".into()
                    } else {
                        value
                    }
                };
                if path == "/api/intraday"
                    && !matches!(tf.as_str(), "M5" | "M15" | "M30" | "H1" | "H2" | "H4")
                {
                    return Some(api_error(
                        400,
                        "unsupported-intraday-timeframe",
                        "provider",
                        None,
                        None,
                        None,
                    ));
                }
                let force = query_value(query, "force") == "1";
                let fetched = match self.services.lookup_options(
                    &code,
                    &tf,
                    LookupOptions {
                        force,
                        prefer_stale: !force,
                        ..Default::default()
                    },
                ) {
                    Ok(payload) => payload,
                    Err(error) => {
                        let retry = match error.error.as_ref() {
                            JobError::QueueBusy(busy) => Some(busy.retry_after.to_string()),
                            _ => None,
                        };
                        return Some(self.market_failure(cache_failure(&error), retry));
                    }
                };
                let cache = json!({"cacheHit":fetched["cacheHit"],"cacheAge":fetched["cacheAge"],"stale":fetched["stale"]});
                let enriched =
                    match chart_market_response::with_meta(&fetched, &cache, (self.services.now)())
                    {
                        Ok(value) => value,
                        Err(error) => return Some(trades_failure(&error.to_string())),
                    };
                match self.async_patterns.attach(&enriched) {
                    Ok(value) => value,
                    Err(error) => return Some(trades_failure(&error.to_string())),
                }
            }
            _ => return None,
        };
        let mut payload = payload;
        payload["servedAt"] = json!(utc_iso((self.services.now)()));
        Some(ServiceReply::Api(200, payload))
    }
    /// 임의 Retry-After는 Content-Type 앞에 보존한다. 502/504 이유도 원본 표기다.
    fn market_failure(&self, reply: ServiceReply, retry: Option<String>) -> ServiceReply {
        let ServiceReply::Api(status, value) = reply else {
            return reply;
        };
        let Ok(body) = chart_offline_server::json_bytes(&value) else {
            return ServiceReply::Abort;
        };
        let mut headers = vec![
            ("Server".into(), "SimpleHTTP/0.6 Python/3.14.4".into()),
            (
                "Date".into(),
                (self.services.now)()
                    .format("%a, %d %b %Y %H:%M:%S GMT")
                    .to_string(),
            ),
        ];
        if let Some(retry) = retry {
            headers.push(("Retry-After".into(), retry));
        }
        headers.extend([
            (
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            ),
            ("Content-Length".into(), body.len().to_string()),
            ("X-Content-Type-Options".into(), "nosniff".into()),
            ("X-Frame-Options".into(), "DENY".into()),
            ("Referrer-Policy".into(), "no-referrer".into()),
        ]);
        ServiceReply::Raw(chart_offline_server::Response {
            status,
            reason: match status {
                400 => "Bad Request",
                429 => "Too Many Requests",
                502 => "Bad Gateway",
                503 => "Service Unavailable",
                504 => "Gateway Timeout",
                _ => "???",
            }
            .into(),
            headers,
            body,
        })
    }
    fn routes(&self) -> [&dyn ServiceRoutes; 4] {
        [
            &self.saved,
            &self.patterns,
            &self.analysis,
            &self.pattern_jobs,
        ]
    }
    fn session_wiki_root() -> PathBuf {
        if let Ok(env_dir) = std::env::var("CHART_SESSION_WIKI_DIR") {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let desktop_wiki = PathBuf::from(&home).join("바탕화면").join("session-wiki");
            if desktop_wiki.is_dir() {
                return desktop_wiki;
            }
            let en_desktop_wiki = PathBuf::from(&home).join("Desktop").join("session-wiki");
            if en_desktop_wiki.is_dir() {
                return en_desktop_wiki;
            }
            return PathBuf::from(&home)
                .join(".local")
                .join("state")
                .join("chart-assistant")
                .join("session-wiki");
        }
        std::env::temp_dir().join("chart-assistant-session-wiki")
    }
    fn sanitize_session_id(raw: &str) -> String {
        let cleaned: String = raw
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(64)
            .collect();
        if cleaned.is_empty() {
            format!("ca-{}", Utc::now().format("%Y%m%d-%H%M%S"))
        } else {
            cleaned
        }
    }
    fn persist_session_wiki_turn(
        session_id: &str,
        user_msg: &str,
        user_meta: &str,
        reply: &str,
        reasoning: &str,
        provider: &str,
        model: &str,
    ) {
        let root = Self::session_wiki_root();
        let raw_dir = root.join("raw").join("chart-assistant-sessions");
        let wiki_sessions_dir = root.join("wiki").join("sessions");
        if std::fs::create_dir_all(&raw_dir).is_err() {
            return;
        }
        let _ = std::fs::create_dir_all(&wiki_sessions_dir);
        let raw_path = raw_dir.join(format!("{session_id}.jsonl"));
        let is_new = !raw_path.exists();
        let ts = Utc::now().to_rfc3339();
        let user_row = json!({
            "ts": ts,
            "role": "user",
            "meta": user_meta,
            "content": user_msg,
        });
        let asst_row = json!({
            "ts": Utc::now().to_rfc3339(),
            "role": "assistant",
            "meta": format!("{provider} · {model}"),
            "content": reply,
            "reasoning": reasoning,
        });
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&raw_path)
        {
            let _ = std::io::Write::write_all(
                &mut f,
                format!("{}\n{}\n", user_row, asst_row).as_bytes(),
            );
        }
        // wiki/sessions/chart-assistant-<id>.md 카드 생성/갱신
        let card_path = wiki_sessions_dir.join(format!("chart-assistant-{session_id}.md"));
        let mut turns = Vec::new();
        if let Ok(text) = std::fs::read_to_string(&raw_path) {
            for line in text.lines() {
                if let Ok(v) = serde_json::from_str::<Value>(line) {
                    turns.push(v);
                }
            }
        }
        let first_q = turns
            .iter()
            .find(|v| v.get("role").and_then(Value::as_str) == Some("user"))
            .and_then(|v| v.get("content").and_then(Value::as_str))
            .unwrap_or("차트 분석 대화");
        let title_short: String = first_q.chars().take(48).collect();
        let mut md = format!(
            "---\nharness: chart-assistant\nid: {session_id}\nts: {ts}\ncwd: chart-assistant\nraw: raw/chart-assistant-sessions/{session_id}.jsonl\nstatus: enriched\n---\n\n# [chart-assistant] {title_short}\n\n"
        );
        for t in &turns {
            let role = t.get("role").and_then(Value::as_str).unwrap_or("");
            let meta = t.get("meta").and_then(Value::as_str).unwrap_or("");
            let content = t.get("content").and_then(Value::as_str).unwrap_or("");
            let label = if role == "user" { "사용자" } else { "AI 분석가" };
            if meta.is_empty() {
                md.push_str(&format!("### {label}\n{content}\n\n"));
            } else {
                md.push_str(&format!("### {label} ({meta})\n{content}\n\n"));
            }
        }
        let _ = std::fs::write(&card_path, md);
        if is_new {
            let log_path = root.join("wiki").join("log.md");
            if log_path.exists() {
                let day = Utc::now().format("%Y-%m-%d");
                if let Ok(mut lf) = std::fs::OpenOptions::new().append(true).open(&log_path) {
                    let _ = std::io::Write::write_all(
                        &mut lf,
                        format!("\n## [{day}] ingest | chart-assistant session {session_id}: {title_short}\n")
                            .as_bytes(),
                    );
                }
            }
        }
    }
    fn chat_sessions_get(&self, query: &str) -> ServiceReply {
        let root = Self::session_wiki_root();
        let raw_dir = root.join("raw").join("chart-assistant-sessions");
        let wanted_id = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == "id")
            .map(|(_, v)| Self::sanitize_session_id(v));
        if let Some(id) = wanted_id {
            let raw_path = raw_dir.join(format!("{id}.jsonl"));
            let mut messages = Vec::new();
            if let Ok(text) = std::fs::read_to_string(&raw_path) {
                for line in text.lines() {
                    if let Ok(v) = serde_json::from_str::<Value>(line) {
                        messages.push(v);
                    }
                }
            }
            return Self::chat_json(
                200,
                json!({
                    "ok": true,
                    "id": id,
                    "wikiRoot": root.to_string_lossy(),
                    "messages": messages
                }),
            );
        }
        let mut sessions = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&raw_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                    continue;
                }
                let id = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if id.is_empty() {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap_or_default();
                let mut title = String::new();
                let mut updated = String::new();
                let mut count = 0usize;
                for line in text.lines() {
                    if let Ok(v) = serde_json::from_str::<Value>(line) {
                        count += 1;
                        if let Some(ts) = v.get("ts").and_then(Value::as_str) {
                            updated = ts.to_string();
                        }
                        if title.is_empty()
                            && v.get("role").and_then(Value::as_str) == Some("user")
                        {
                            if let Some(c) = v.get("content").and_then(Value::as_str) {
                                title = c.chars().take(36).collect();
                            }
                        }
                    }
                }
                if title.is_empty() {
                    title = id.clone();
                }
                sessions.push(json!({
                    "id": id,
                    "title": title,
                    "updatedAt": updated,
                    "count": count
                }));
            }
        }
        sessions.sort_by(|a, b| {
            let ta = a.get("updatedAt").and_then(Value::as_str).unwrap_or("");
            let tb = b.get("updatedAt").and_then(Value::as_str).unwrap_or("");
            tb.cmp(ta)
        });
        Self::chat_json(
            200,
            json!({
                "ok": true,
                "wikiRoot": root.to_string_lossy(),
                "sessions": sessions
            }),
        )
    }
    fn chat_json(status: u16, value: Value) -> ServiceReply {
        let body = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
        let headers = vec![
            ("Content-Type".into(), "application/json; charset=utf-8".into()),
            ("Content-Length".into(), body.len().to_string()),
            ("Cache-Control".into(), "no-store".into()),
            ("X-Content-Type-Options".into(), "nosniff".into()),
            ("X-Frame-Options".into(), "DENY".into()),
            ("Referrer-Policy".into(), "no-referrer".into()),
        ];
        ServiceReply::Raw(chart_offline_server::Response {
            status,
            reason: match status {
                200 => "OK",
                400 => "Bad Request",
                405 => "Method Not Allowed",
                500 => "Internal Server Error",
                502 => "Bad Gateway",
                _ => "OK",
            }
            .into(),
            headers,
            body,
        })
    }
    fn split_thinking_reply(raw: &str) -> (String, String) {
        let mut s = raw.to_string();
        let mut thoughts = Vec::new();
        while let (Some(start), Some(end_rel)) = (s.find("<think>"), s.find("</think>")) {
            if end_rel >= start {
                let inner = s[start + "<think>".len()..end_rel].trim();
                if !inner.is_empty() {
                    thoughts.push(inner.to_string());
                }
                let end = end_rel + "</think>".len();
                s.replace_range(start..end, "");
            } else {
                break;
            }
        }
        if let Some(start) = s.find("<think>") {
            let inner = s[start + "<think>".len()..].trim();
            if !inner.is_empty() {
                thoughts.push(inner.to_string());
            }
            s.truncate(start);
        }
        (thoughts.join("\n\n"), s.trim().to_string())
    }
    fn extract_chart_actions(raw: &str) -> (String, Vec<Value>) {
        let marker = "```chart-actions";
        let Some(start) = raw.find(marker) else {
            return (raw.trim().to_string(), Vec::new());
        };
        let after_marker = &raw[start + marker.len()..];
        let Some(end_rel) = after_marker.find("```") else {
            return (raw.trim().to_string(), Vec::new());
        };
        let json_body = after_marker[..end_rel].trim();
        let mut clean = String::new();
        clean.push_str(raw[..start].trim_end());
        let tail = after_marker[end_rel + 3..].trim_start();
        if !tail.is_empty() {
            if !clean.is_empty() {
                clean.push_str("\n\n");
            }
            clean.push_str(tail);
        }
        let allowed = [
            "set_symbol",
            "set_tf",
            "set_layer",
            "set_scale",
            "set_signal_scope",
            "set_strategy_mode",
            "open_details",
            "refresh",
        ];
        let mut valid = Vec::new();
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json_body) {
            for item in items.into_iter().take(12) {
                if let Some(act) = item.get("action").and_then(Value::as_str) {
                    if allowed.contains(&act) {
                        valid.push(item);
                    }
                }
            }
        }
        (clean.trim().to_string(), valid)
    }
    fn build_analyzer_system_prompt(chart_ctx: &str) -> String {
        let base = concat!(
            "당신은 '초보자 차트 보조기'의 시니어 기술적 분석가 겸 차트 조작 에이전트 LLM입니다.\n",
            "단순히 숫자를 되풀이하지 말고, 제공된 차트 데이터 간의 인과관계와 구조적 맥락을 깊이 추론해 통찰력 있게 답하세요.\n",
            "[분석 및 엄수 규칙]\n",
            "1. 근거 고정(환각 금지): 아래 [현재 차트 컨텍스트]에 있는 가격·지표·캔들·매물대·시그널 수치만 사용하세요. 없는 수치는 절대 지어내지 말고 '차트 데이터 미제공'으로 명시하세요.\n",
            "2. 다요인 교차 추론: ① 최근 봉의 캔들 형태·거래량 증감(힘의 방향), ② 이평선 배열과 이격(추세 건강도), ③ 지지·저항·최다 매물대(POC)와의 거리(매물 저항/공백), ④ 손익비와 ADR/ATR 대비 손절 폭(노이즈 이탈 가능성)을 교차 해석하세요.\n",
            "3. 판정 정합성 & 시나리오 분기: 시스템 판정이 '관망'·'조건 대기'·'보류'·'추격 주의'·'이탈'이면 성급한 진입을 경계하고, [상승 전환/진입 시나리오]와 [하락·무효화 시나리오]를 구체적 가격 조건으로 나누어 제시하세요.\n",
            "4. 언어·표현: 자연스러운 한국어만 사용하세요(한자·중국어 혼입 금지). 핵심 결론을 먼저 제시하고, 불필요한 서론 없이 밀도 있게 정리하세요.\n",
            "5. 범위 제한: 투자 권유·수익 보장이 아닌 기술적 조건·리스크 검토 관점을 유지하세요.\n",
            "[자체 차트 조작 기능]\n",
            "사용자가 종목 변경, 주기 변경, 로그/변화율 스케일, 차트 레이어(이평선·매물대·지지저항·진입구간·추세채널·프라이스액션) ON/OFF, 시그널 범위(최근 3일/전체), 전략 모드(추세추종/저점매수), 상세 판단근거 열기, 새로고침을 요청하면 답변 맨 마지막에 아래 형식의 JSON 블록을 포함해 직접 조작하세요(조작 요청이 없으면 생략):\n",
            "```chart-actions\n",
            "[{\"action\":\"set_symbol\",\"symbol\":\"NVDA\"},{\"action\":\"set_tf\",\"tf\":\"W\"},{\"action\":\"set_scale\",\"mode\":\"log\"},{\"action\":\"set_layer\",\"layer\":\"vol\",\"on\":true},{\"action\":\"set_signal_scope\",\"recentOnly\":false},{\"action\":\"set_strategy_mode\",\"mode\":\"low\"},{\"action\":\"open_details\",\"open\":true},{\"action\":\"refresh\"}]\n",
            "```\n",
            "- 허용 tf: M5, M15, M30, H1, H2, H4, D, W, M\n",
            "- 허용 layer: sma(이평선), vol(매물대), sr(지지·저항·갭), entryBand(진입구간), trend(추세채널), pa(프라이스액션)\n",
            "- 허용 scale mode: normal, log, pct, auto / strategy mode: trend, low"
        );
        if chart_ctx.is_empty() {
            base.to_string()
        } else {
            format!("{base}\n\n[현재 차트 컨텍스트]\n{chart_ctx}")
        }
    }
    fn ai_chat(&self, r: &Request) -> ServiceReply {
        if r.method != "POST" {
            return Self::chat_json(
                405,
                json!({ "ok": false, "error": "POST 요청만 지원합니다." }),
            );
        }
        let body: Value = match serde_json::from_slice(&r.body) {
            Ok(v) => v,
            Err(_) => {
                return Self::chat_json(
                    400,
                    json!({ "ok": false, "error": "요청 JSON 형식이 올바르지 않습니다." }),
                )
            }
        };
        let provider = body
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("local")
            .trim()
            .to_ascii_lowercase();
        let chart_ctx = body
            .get("chartContext")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let raw_msgs = body
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut history: Vec<(String, String)> = Vec::new();
        for m in raw_msgs.iter().rev().take(12).rev() {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("");
            let content = m.get("content").and_then(Value::as_str).unwrap_or("").trim();
            if (role == "user" || role == "assistant") && !content.is_empty() {
                history.push((role.to_string(), content.to_string()));
            }
        }
        if history.is_empty() || history.last().map(|(r, _)| r.as_str()) != Some("user") {
            return Self::chat_json(
                400,
                json!({ "ok": false, "error": "질문 내용을 입력해 주세요." }),
            );
        }
        let session_id = body
            .get("sessionId")
            .and_then(Value::as_str)
            .map(Self::sanitize_session_id)
            .unwrap_or_else(|| Self::sanitize_session_id(""));
        let user_meta = body
            .get("userMeta")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let last_user_msg = history.last().map(|(_, c)| c.clone()).unwrap_or_default();
        let sys_prompt = Self::build_analyzer_system_prompt(chart_ctx);

        match provider.as_str() {
            "local" | "external" => {
                let env_url = std::env::var("CHART_CHAT_BASE_URL").ok();
                let default_url = if provider == "local" {
                    env_url.as_deref().unwrap_or("http://127.0.0.1:8102/v1")
                } else {
                    "https://api.openai.com/v1"
                };
                let base_url = body
                    .get("baseUrl")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(default_url)
                    .trim_end_matches('/');
                if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
                    return Self::chat_json(
                        400,
                        json!({ "ok": false, "error": "Base URL은 http:// 또는 https://로 시작해야 합니다." }),
                    );
                }
                let env_model = std::env::var("CHART_CHAT_MODEL").ok();
                let default_model = if provider == "local" {
                    env_model
                        .as_deref()
                        .unwrap_or("qwen4-35b-a3b-ud-q4_k_xl")
                } else {
                    "gpt-4o-mini"
                };
                let model = body
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(default_model);
                let api_key = body
                    .get("apiKey")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        if provider == "external" {
                            std::env::var("CHART_CHAT_API_KEY")
                                .ok()
                                .or_else(|| std::env::var("OPENAI_API_KEY").ok())
                                .filter(|s| !s.trim().is_empty())
                        } else {
                            None
                        }
                    });
                if provider == "external" && api_key.is_none() {
                    return Self::chat_json(
                        400,
                        json!({ "ok": false, "error": "외부 API 키를 설정(⚙)에 입력하거나 CHART_CHAT_API_KEY 환경변수를 지정해 주세요." }),
                    );
                }
                let mut oa_msgs = vec![json!({ "role": "system", "content": sys_prompt })];
                for (role, content) in &history {
                    oa_msgs.push(json!({ "role": role, "content": content }));
                }
                let endpoint = if base_url.ends_with("/chat/completions") {
                    base_url.to_string()
                } else {
                    format!("{base_url}/chat/completions")
                };
                let is_qwen_local = provider == "local"
                    && model.to_ascii_lowercase().contains("qwen");
                let enable_thinking = body
                    .get("thinking")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let req_body = if is_qwen_local {
                    json!({
                        "model": model,
                        "messages": oa_msgs,
                        "temperature": if enable_thinking { 0.45 } else { 0.2 },
                        "top_p": if enable_thinking { 0.90 } else { 0.85 },
                        "max_tokens": if enable_thinking { 4096 } else { 1024 },
                        "chat_template_kwargs": { "enable_thinking": enable_thinking }
                    })
                } else {
                    json!({
                        "model": model,
                        "messages": oa_msgs,
                        "temperature": 0.3,
                        "max_tokens": 1400
                    })
                };
                let payload = serde_json::to_vec(&req_body).unwrap_or_default();
                let client = match reqwest::blocking::Client::builder()
                    .timeout(std::time::Duration::from_secs(90))
                    .build()
                {
                    Ok(c) => c,
                    Err(e) => {
                        return Self::chat_json(
                            500,
                            json!({ "ok": false, "error": format!("HTTP 클라이언트 초기화 실패: {e}") }),
                        )
                    }
                };
                let mut req = client
                    .post(&endpoint)
                    .header("Content-Type", "application/json")
                    .body(payload);
                if let Some(key) = api_key {
                    req = req.bearer_auth(key);
                }
                match req.send() {
                    Ok(resp) => {
                        let status = resp.status();
                        let txt = match resp.text() {
                            Ok(t) => t,
                            Err(e) => {
                                return Self::chat_json(
                                    502,
                                    json!({ "ok": false, "error": format!("모델 응답 읽기 실패 ({status}): {e}") }),
                                )
                            }
                        };
                        let val: Value = match serde_json::from_str(&txt) {
                            Ok(v) => v,
                            Err(e) => {
                                return Self::chat_json(
                                    502,
                                    json!({ "ok": false, "error": format!("모델 응답 JSON 파싱 실패 ({status}): {e}") }),
                                )
                            }
                        };
                        if !status.is_success() {
                            let err_msg = val
                                .get("error")
                                .and_then(|e| e.get("message").or(Some(e)))
                                .and_then(Value::as_str)
                                .unwrap_or("모델 서버 오류");
                            return Self::chat_json(
                                502,
                                json!({ "ok": false, "error": format!("API 오류 ({status}): {err_msg}") }),
                            );
                        }
                        let msg_obj = val
                            .get("choices")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(|c| c.get("message"));
                        let raw_reply = msg_obj
                            .and_then(|m| m.get("content"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let field_reasoning = msg_obj
                            .and_then(|m| m.get("reasoning_content").or_else(|| m.get("reasoning")))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        let (tag_reasoning, reply_raw) = Self::split_thinking_reply(raw_reply);
                        let (reply, actions) = Self::extract_chart_actions(&reply_raw);
                        let reasoning = if !field_reasoning.is_empty() {
                            field_reasoning.to_string()
                        } else {
                            tag_reasoning
                        };
                        if reply.is_empty() && actions.is_empty() {
                            return Self::chat_json(
                                502,
                                json!({ "ok": false, "error": "모델에서 빈 응답이 반환되었습니다." }),
                            );
                        }
                        let final_reply = if reply.is_empty() {
                            "요청하신 차트 조작을 실행했습니다.".to_string()
                        } else {
                            reply
                        };
                        Self::persist_session_wiki_turn(
                            &session_id,
                            &last_user_msg,
                            &user_meta,
                            &final_reply,
                            &reasoning,
                            &provider,
                            model,
                        );
                        Self::chat_json(
                            200,
                            json!({
                                "ok": true,
                                "sessionId": session_id,
                                "reply": final_reply,
                                "reasoning": reasoning,
                                "actions": actions,
                                "provider": provider,
                                "model": model
                            }),
                        )
                    }
                    Err(e) => {
                        let hint = if provider == "local" {
                            format!("로컬 모델 서버({base_url})에 연결할 수 없습니다. Strata/Ollama 실행 여부와 모델명을 확인해 주세요. ({e})")
                        } else {
                            format!("외부 API 요청 실패: {e}")
                        };
                        Self::chat_json(502, json!({ "ok": false, "error": hint }))
                    }
                }
            }
            "codex" => {
                let mut prompt = format!("{sys_prompt}\n\n[대화 기록]\n");
                for (role, content) in &history {
                    let tag = if role == "user" { "사용자" } else { "어시스턴트" };
                    prompt.push_str(&format!("{tag}: {content}\n"));
                }
                prompt.push_str("\n어시스턴트 답변만 간결하게 작성하세요.");
                let model = body
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let stamp = Utc::now().timestamp_millis();
                let out_path = std::env::temp_dir()
                    .join(format!("chart-chat-codex-{}-{stamp}.txt", std::process::id()));
                let mut cmd = std::process::Command::new("codex");
                cmd.args(["exec", "--skip-git-repo-check", "--color", "never", "-o"])
                    .arg(&out_path);
                if let Some(m) = model {
                    cmd.args(["-m", m]);
                }
                cmd.arg("-")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                let mut child = match cmd.spawn() {
                    Ok(c) => c,
                    Err(e) => {
                        return Self::chat_json(
                            502,
                            json!({ "ok": false, "error": format!("Codex CLI를 실행할 수 없습니다: {e}") }),
                        )
                    }
                };
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = std::io::Write::write_all(&mut stdin, prompt.as_bytes());
                }
                match child.wait_with_output() {
                    Ok(output) => {
                        let file_reply = std::fs::read_to_string(&out_path).ok();
                        let _ = std::fs::remove_file(&out_path);
                        let reply = file_reply
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| {
                                String::from_utf8_lossy(&output.stdout).trim().to_string()
                            });
                        if !output.status.success() && reply.is_empty() {
                            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
                            return Self::chat_json(
                                502,
                                json!({ "ok": false, "error": format!("Codex CLI 실행 오류: {err}") }),
                            );
                        }
                        let (clean_codex_raw, actions) = Self::extract_chart_actions(reply.trim());
                        let clean_codex = if clean_codex_raw.is_empty() && !actions.is_empty() {
                            "요청하신 차트 조작을 실행했습니다.".to_string()
                        } else {
                            clean_codex_raw
                        };
                        Self::persist_session_wiki_turn(
                            &session_id,
                            &last_user_msg,
                            &user_meta,
                            &clean_codex,
                            "",
                            "codex",
                            model.unwrap_or("codex-default"),
                        );
                        Self::chat_json(
                            200,
                            json!({
                                "ok": true,
                                "sessionId": session_id,
                                "reply": clean_codex,
                                "actions": actions,
                                "provider": "codex",
                                "model": model.unwrap_or("codex-default")
                            }),
                        )
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&out_path);
                        Self::chat_json(
                            502,
                            json!({ "ok": false, "error": format!("Codex CLI 대기 실패: {e}") }),
                        )
                    }
                }
            }
            _ => Self::chat_json(
                400,
                json!({ "ok": false, "error": "지원하지 않는 AI 공급자입니다. (local / codex / external)" }),
            ),
        }
    }
}
impl Drop for SharedApi {
    fn drop(&mut self) {
        self.async_patterns.shutdown(true, None);
    }
}
impl ServiceRoutes for SharedApi {
    fn mode(&self) -> &'static str {
        "shared-saved"
    }
    fn body_limit(&self, r: &Request, path: &str, port: u16) -> usize {
        if path == "/api/chat" && r.method == "POST" {
            return 256 * 1024;
        }
        if path.starts_with("/api/sector-watch/") {
            return self.watch.body_limit(r, path, port);
        }
        if path == "/api/signal-snapshot"
            || chart_offline_server::parsed_path(path).starts_with("/api/monitor/")
        {
            return self.aux.body_limit(r, path, port);
        }
        self.routes()
            .into_iter()
            .map(|api| api.body_limit(r, path, port))
            .find(|n| *n > 0)
            .unwrap_or(0)
    }
    fn stream(&self, r: &Request, _: &str, query: &str, port: u16) -> Option<StreamReply> {
        if let Some(client) = self
            .toss_realtime
            .as_ref()
            .filter(|_| r.method == "GET" && r.target.split('?').next() == Some("/api/toss/stream"))
        {
            let code = query
                .split('&')
                .filter_map(|part| part.split_once('='))
                .find(|(key, _)| *key == "code")
                .map(|(_, value)| value.to_owned())
                .unwrap_or_default();
            let origin = r.header("Origin").map(str::to_owned);
            if let Some(reply) =
                crate::toss_stream::stream_reply(client, &code, port, origin.as_deref())
            {
                return Some(reply);
            }
        }
        let RouteReply::Stream(session) = self.realtime.prepare(r, port)? else {
            // JSON·비활성 SSE·구독 오류는 response()가 원문 응답으로 처리한다.
            return None;
        };
        let headers = session
            .response
            .headers
            .iter()
            .filter(|(name, _)| {
                !name.eq_ignore_ascii_case("Server") && !name.eq_ignore_ascii_case("Date")
            })
            .cloned()
            .collect();
        Some(StreamReply {
            status: session.response.status,
            headers,
            write: Box::new(move |output| {
                session.write_to(&mut StreamBody {
                    output,
                    matched: 0,
                    body: false,
                })
            }),
        })
    }
    fn response(&self, r: &Request, path: &str, query: &str, port: u16) -> Option<ServiceReply> {
        if path.starts_with("/api/sector-watch/") {
            return self.watch.response(r, path, query, port);
        }
        if r.method == "GET" {
            let parsed = chart_offline_server::parsed_path(path);
            // package는 run.Handler의 물음표 분할을 쓰고 다른 경로만 H의 urlparse를 쓴다.
            if !(parsed == "/api/package" && path != parsed) {
                if let Some(reply) = self.market_get(parsed, query) {
                    return Some(reply);
                }
            }
        }
        if let Some(reply) = self.realtime.prepare(r, port) {
            return match reply {
                RouteReply::Response(response) => Some(ServiceReply::Raw(response)),
                // 스트림을 Abort·JSON으로 변환하지 않는다. stream()이 소유한다.
                RouteReply::Stream(_) => None,
            };
        }
        // 보조 단위의 별도 백테스트는 원본 대시보드 경로를 대신하지 않는다.
        if path == "/api/signal-snapshot"
            || chart_offline_server::parsed_path(path).starts_with("/api/monitor/")
        {
            return self.aux.response(r, path, query, port);
        }
        if path == "/api/backtest" {
            return self.backtest(r, query);
        }
        if path == "/api/research" {
            return self.research(r, path, query);
        }
        if path == "/api/chat/sessions" {
            return Some(self.chat_sessions_get(query));
        }
        if path == "/api/chat" {
            return Some(self.ai_chat(r));
        }
        self.routes()
            .into_iter()
            .find_map(|api| api.response(r, path, query, port))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::Barrier};

    fn request(target: &str) -> Request {
        Request {
            method: "GET".into(),
            target: target.into(),
            headers: vec![("Host".into(), "127.0.0.1:18761".into())],
            body: Vec::new(),
            peer_ip: "127.0.0.1".parse().unwrap(),
        }
    }
    #[test]
    fn 구조근거는_주입시계와_확정기준을_보존한다() {
        let now = DateTime::parse_from_rfc3339("2026-12-03T00:00:00.123000+00:00")
            .unwrap()
            .to_utc();
        let source = json!({"symbol":"AAPL","candles":[],"marketSession":{"state":"closed"},
            "snapshotEligible":true,"fetchedAt":"합성 조회","dataRevision":"개정"});
        let result = structure_evidence(&source, now).unwrap();
        assert_eq!(result["reason"], "unconfirmed-cutoff");
        assert_eq!(result["evaluatedAt"], "2026-12-03T00:00:00.123000+00:00");
        assert_eq!(result["sourceFetchedAt"], "합성 조회");
        assert_eq!(result["dataRevision"], "개정");
        assert_eq!(result["provisionalEligible"], false);
        assert!(source.get("evaluatedAt").is_none());
        for change in [
            json!({"stale":true}),
            json!({"lastError":"실패"}),
            json!({"marketSession":{"state":"unknown"}}),
            json!({"snapshotEligible":false}),
        ] {
            let mut paused = source.clone();
            for (key, value) in change.as_object().unwrap() {
                paused[key] = value.clone();
            }
            assert_eq!(
                structure_evidence(&paused, now).unwrap()["reason"],
                "data-paused"
            );
        }
        for (symbol, tf) in [("BTC-USD", "D"), ("^GSPC", "D"), ("AAPL", "H4")] {
            let result = structure_evidence(&json!({"symbol":symbol,"tf":tf}), now).unwrap();
            assert_eq!(
                result,
                json!({"enabled":true,"symbol":symbol,"timeframe":tf,
                "sourceStatus":"unsupported","reason":"stock-daily-only"})
            );
        }
    }
    #[test]
    fn 구조근거_명시동의와_작업시계교체가_정책을_유지한다() {
        let base = temporary("evidence");
        let db = base.join("미생성.sqlite");
        let api = SharedApi::with_options(
            db.clone(),
            None,
            Provider::Yahoo,
            Features::default(),
            Options {
                monitor: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!api.policy.structure_evidence_v2().unwrap());
        let api = api
            .with_evidence()
            .unwrap()
            .with_pattern_runtime(chart_pattern_async::Options::default())
            .unwrap();
        assert!(api.policy.structure_evidence_v2().unwrap());
        assert!(api.policy.server_monitor().unwrap());
        assert!(!api.policy.structure_patterns().unwrap());
        assert!(!api.async_patterns.worker_started());
        assert!(!db.exists());
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn 주조회는_잘못된입력을_저장소전에_거절한다() {
        let base = temporary("조회입력");
        let db = base.join("미생성.sqlite");
        let api = SharedApi::new(db.clone(), None, Provider::Yahoo, Features::default()).unwrap();
        for (path, query, message) in [
            ("/api/lookup", "", "종목 코드 없음"),
            (
                "/api/intraday",
                "code=AAPL&tf=D",
                "unsupported-intraday-timeframe",
            ),
        ] {
            let Some(ServiceReply::Api(400, payload)) =
                api.response(&request(path), path, query, 18761)
            else {
                panic!("원본 입력 오류 봉투가 필요합니다")
            };
            assert_eq!(payload["error"], message);
        }
        assert!(!db.exists());
        assert!(!api.async_patterns.worker_started());
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn 주조회_기본값은_가짜성공없이_수집기없음이다() {
        let base = temporary("조회기본");
        let api = SharedApi::new(
            base.join("market.sqlite"),
            None,
            Provider::Yahoo,
            Features::default(),
        )
        .unwrap();
        let Some(ServiceReply::Raw(reply)) = api.response(
            &request("/api/lookup?code=AAPL"),
            "/api/lookup",
            "code=AAPL",
            18761,
        ) else {
            panic!("원본 오류 응답이 필요합니다")
        };
        assert_eq!(reply.status, 400);
        let payload: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(payload["error"], "collector-unavailable");
        assert_eq!(payload["kind"], "provider");
        assert_eq!(payload["stale"], true);
        assert!(!api.async_patterns.worker_started());
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn 검색은_코인을_우선하고_빈검색을_비운다() {
        assert_eq!(search_assets("")["results"], json!([]));
        let result = search_assets(" btc ");
        assert_eq!(result["results"][0]["symbol"], "BTC-USD");
        assert_eq!(result["results"][0]["market"], "코인 · yfinance");
        assert_eq!(search_assets("AAPL")["results"][0]["symbol"], "AAPL");
    }
    #[test]
    fn 재시도헤더는_원본위치와_상태이유를_지킨다() {
        let base = temporary("조회재시도");
        let api = SharedApi::new(
            base.join("미생성.sqlite"),
            None,
            Provider::Yahoo,
            Features::default(),
        )
        .unwrap();
        let ServiceReply::Raw(reply) = api.market_failure(
            api_error(504, "시간초과", "timeout", None, None, None),
            Some("임의 재시도".into()),
        ) else {
            panic!("원문 응답이 필요합니다")
        };
        assert_eq!(reply.reason, "Gateway Timeout");
        assert_eq!(
            reply.headers[2],
            ("Retry-After".into(), "임의 재시도".into())
        );
        assert!(!api.services.path.exists());
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn 실시간_기본값은_외부공급처없이_원본실패를_낸다() {
        let base = temporary("realtime");
        let db = base.join("미생성.sqlite");
        let api = SharedApi::new(db.clone(), None, Provider::Yahoo, Features::default()).unwrap();
        let stream = request("/api/toss/stream?code=NVDA");
        assert!(api
            .stream(&stream, "/api/toss/stream", "code=NVDA", 18761)
            .is_none());
        let Some(ServiceReply::Raw(response)) =
            api.response(&stream, "/api/toss/stream", "code=NVDA", 18761)
        else {
            panic!("원문 응답이 필요합니다");
        };
        assert_eq!(response.status, 503);
        assert_eq!(response.reason, "Toss not configured");
        assert_eq!(
            response.header("Content-Type"),
            Some("text/html;charset=utf-8")
        );
        assert!(!db.exists());
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn 실시간_임의재시도헤더를_원문그대로_보존한다() {
        let base = temporary("realtime-retry");
        let mut error = RouteError::new("합성 한도");
        error.upstream_status = Some(429);
        error.retry_after = Some("Thu, 03 Dec 2026 00:00:02 GMT".into());
        let api = SharedApi::new(
            base.join("미생성.sqlite"),
            None,
            Provider::Yahoo,
            Features::default(),
        )
        .unwrap()
        .with_realtime_sources(Arc::new(RealtimeData {
            market_context: None,
            minute_progress: Some(Err(error)),
        }));
        let r = request("/api/intraday-status?code=NVDA");
        let Some(ServiceReply::Raw(response)) =
            api.response(&r, "/api/intraday-status", "code=NVDA", 18761)
        else {
            panic!("원문 응답이 필요합니다");
        };
        assert_eq!(response.status, 429);
        assert_eq!(
            response.header("Retry-After"),
            Some("Thu, 03 Dec 2026 00:00:02 GMT")
        );
        assert_eq!(response.headers[2].0, "Retry-After");
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn 스트림_헤더를_조각경계와_무관하게_한번만_제거한다() {
        use std::io::Write;
        let mut output = Vec::new();
        let mut body = StreamBody {
            output: &mut output,
            matched: 0,
            body: false,
        };
        for fragment in [
            b"HTTP/1.0 200 OK\r\nX: x\r".as_slice(),
            b"\n\r",
            b"\ndata: 1\n\n",
            b": heartbeat\n\n",
        ] {
            body.write_all(fragment).unwrap();
        }
        body.flush().unwrap();
        assert_eq!(output, b"data: 1\n\n: heartbeat\n\n");
    }
    #[test]
    fn new_read_routes_do_not_create_a_database() {
        let path = std::env::temp_dir().join(format!(
            "chart-new-routes-{}-{}.sqlite",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        assert!(path.is_absolute() && !path.exists());
        let api = SharedApi::new(path.clone(), None, Provider::Yahoo, Features::default()).unwrap();
        for (target, route, query, status) in [
            (
                "/api/pattern-jobs?id=bad",
                "/api/pattern-jobs",
                "id=bad",
                400,
            ),
            (
                "/api/pattern-jobs?id=00000000000000000000000000000000",
                "/api/pattern-jobs",
                "id=00000000000000000000000000000000",
                404,
            ),
            ("/api/monitor/status", "/api/monitor/status", "", 503),
        ] {
            let Some(ServiceReply::Analysis(actual, _)) =
                api.response(&request(target), route, query, 18761)
            else {
                panic!("분석 응답이 필요합니다");
            };
            assert_eq!(actual, status);
        }
        // 백테스트는 조회 전에 빈 코드를 거절하므로 저장소를 만들지 않는다.
        let Some(ServiceReply::Api(400, payload)) =
            api.response(&request("/api/backtest"), "/api/backtest", "", 18761)
        else {
            panic!("Handler.api 오류 응답이 필요합니다");
        };
        assert_eq!(payload["error"], "종목 코드 없음");
        assert_eq!(payload["kind"], "invalid");
        // 연구 저장소 인자가 없으면 원본 라우트를 연결하지 않는다.
        assert!(api
            .response(
                &request("/api/research?code=ABC"),
                "/api/research",
                "code=ABC",
                18761
            )
            .is_none());
        assert!(!api.async_patterns.worker_started());
        assert!(!path.exists());
        drop(api);
        assert!(!path.exists());
    }
    fn temporary(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "chart-route-{label}-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&path).unwrap();
        path
    }
    #[test]
    fn research_route_requires_an_explicit_store() {
        let base = temporary("research");
        let market = base.join("market.sqlite3");
        let absent = base.join("absent.sqlite");
        let api = SharedApi::with_options(
            market.clone(),
            None,
            Provider::Yahoo,
            Features::default(),
            Options {
                research_db: Some(absent),
                yahoo_budget: 3,
                monitor: false,
            },
        )
        .unwrap();
        let Some(ServiceReply::ApiBytes(200, body)) = api.response(
            &request("/api/research?code=ABC"),
            "/api/research",
            "code=ABC",
            18761,
        ) else {
            panic!("연구 응답이 필요합니다");
        };
        // 연구 직렬화 바이트를 재직렬화 없이 그대로 전송한다.
        let payload: Value = serde_json::from_slice(&body).expect("연구 본문");
        assert_eq!(payload["reason"], "no-store");
        assert_eq!(payload["ticker"], "ABC");
        assert!(payload["servedAt"]
            .as_str()
            .is_some_and(|value| value.ends_with("+00:00")));
        drop(api);
        // 손상 저장소는 원본처럼 응답 없이 연결을 닫는다.
        let broken = base.join("broken.sqlite");
        fs::write(&broken, b"not a sqlite database").unwrap();
        let api = SharedApi::with_options(
            market,
            None,
            Provider::Yahoo,
            Features::default(),
            Options {
                research_db: Some(broken),
                yahoo_budget: 3,
                monitor: false,
            },
        )
        .unwrap();
        assert!(matches!(
            api.response(
                &request("/api/research?code=ABC"),
                "/api/research",
                "code=ABC",
                18761
            ),
            Some(ServiceReply::Abort)
        ));
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn monitor_flag_exposes_state_contract_without_a_worker() {
        let base = temporary("monitor");
        let db = base.join("market.sqlite3");
        let api = SharedApi::with_options(
            db,
            None,
            Provider::Yahoo,
            Features::default(),
            Options {
                research_db: None,
                monitor: true,
                yahoo_budget: 3,
            },
        )
        .unwrap();
        let Some(ServiceReply::Analysis(200, payload)) = api.response(
            &request("/api/monitor/status"),
            "/api/monitor/status",
            "",
            18761,
        ) else {
            panic!("감시 상태 응답이 필요합니다");
        };
        assert_eq!(payload["workerState"], "paused");
        assert_eq!(payload["featureEnabled"], true);
        // 실제 감시 작업자는 시작하지 않는다.
        assert!(!api.async_patterns.worker_started());
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn explicit_policy_never_requires_configuration() {
        let policy = explicit_policy(
            PathBuf::from("/설정이-없는-시험-경로"),
            Features::parse("horizontal,structure").unwrap(),
            false,
            false,
        );
        assert!(policy.shared_cache().unwrap());
        assert!(policy.horizontal_patterns().unwrap());
        assert!(policy.structure_patterns().unwrap());
        assert!(!policy.flag_patterns().unwrap());
        assert!(!policy.server_monitor().unwrap());
        assert!(!policy.structure_evidence_v2().unwrap());
        // 명시 플래그만 감시 계약을 켠다.
        let monitor = explicit_policy(
            PathBuf::from("/설정이-없는-시험-경로"),
            Features::default(),
            true,
            false,
        );
        assert!(monitor.server_monitor().unwrap());
        assert!(monitor.shared_cache().unwrap());
    }
    #[test]
    fn collector_rate_limit_status_survives_both_http_error_adapters() {
        let mut source = chart_collector::Error::named("YFRateLimitError", "Yahoo HTTP 429");
        source.status = Some(429);
        let mut error = CacheError::named(&source.name, &source.message);
        error.error = Box::new(JobError::from_error(source));
        assert!(matches!(cache_failure(&error), ServiceReply::Api(429, _)));
        let analysis = lookup_error(error);
        assert_eq!(analysis.status, Some(429));
        assert!(matches!(
            lookup_failure(&analysis),
            ServiceReply::Api(429, _)
        ));
    }
    #[test]
    fn yahoo_collection_keeps_the_shared_cache_as_the_only_ttl_owner() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Replay(AtomicUsize);
        impl chart_collector::YahooClient for Replay {
            fn history(
                &self,
                _: &str,
                _: chart_collector::Period,
            ) -> chart_collector::Result<Vec<u8>> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(include_bytes!("../../yahoo-fetch/verification/responses/AAPL-D.json").to_vec())
            }
        }
        let base = temporary("collector");
        let time = Arc::new(Mutex::new(
            DateTime::parse_from_rfc3339("2026-12-03T16:28:20+00:00")
                .unwrap()
                .to_utc(),
        ));
        let clock = time.clone();
        let client = Arc::new(Replay(AtomicUsize::new(0)));
        let services = Services {
            path: base.join("market.sqlite3"),
            provider: Provider::Yahoo,
            features: Features::default(),
            now: Arc::new(move || *clock.lock().unwrap()),
            clients: CandleClients {
                yahoo: Some(client.clone()),
                toss: None,
            },
            current: OnceLock::new(),
            opening: Mutex::new(()),
        };
        assert_eq!(
            services.lookup("AAPL", "D", false, false).unwrap()["cacheHit"],
            false
        );
        assert_eq!(client.0.load(Ordering::SeqCst), 1);
        *time.lock().unwrap() += chrono::TimeDelta::seconds(1);
        // 강제도 기존 10초 캐시에는 적중한다. 수집기의 강제 규칙으로 바꾸지 않는다.
        assert_eq!(
            services.lookup("AAPL", "D", true, false).unwrap()["cacheHit"],
            true
        );
        assert_eq!(client.0.load(Ordering::SeqCst), 1);
        *time.lock().unwrap() += chrono::TimeDelta::seconds(10);
        assert_eq!(
            services.lookup("AAPL", "D", true, false).unwrap()["cacheHit"],
            false
        );
        assert_eq!(client.0.load(Ordering::SeqCst), 2);
        *time.lock().unwrap() += chrono::TimeDelta::seconds(29);
        assert_eq!(
            services.lookup("AAPL", "D", false, false).unwrap()["cacheHit"],
            true
        );
        assert_eq!(client.0.load(Ordering::SeqCst), 2);
        *time.lock().unwrap() += chrono::TimeDelta::seconds(2);
        assert_eq!(
            services.lookup("AAPL", "D", false, false).unwrap()["cacheHit"],
            false
        );
        assert_eq!(client.0.load(Ordering::SeqCst), 3);
        drop(services);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn daily_toss_and_yahoo_intraday_and_screener_keep_separate_sources() {
        use chart_collector::{Period, YahooClient};
        #[derive(Default)]
        struct Replay(Mutex<Vec<Period>>);
        impl YahooClient for Replay {
            fn history(&self, symbol: &str, period: Period) -> chart_collector::Result<Vec<u8>> {
                assert_eq!(symbol, "AAPL");
                self.0.lock().unwrap().push(period);
                match period {
                    Period::D => Ok(include_bytes!(
                        "../../yahoo-fetch/verification/responses/AAPL-D.json"
                    )
                    .to_vec()),
                    Period::M15 => {
                        // 공급처 배선 시험에는 거래 세션과 일치하는 15분봉만 넣는다.
                        // 기록 응답의 비정규장·현재가 행에 대한 제품 검증은 완화하지 않는다.
                        let start = DateTime::parse_from_rfc3339("2026-11-30T14:30:00Z")
                            .unwrap()
                            .timestamp();
                        let ts: Vec<_> = (0..4)
                            .flat_map(|day| {
                                (0..26).map(move |bar| start + 86_400 * day + 900 * bar)
                            })
                            .collect();
                        Ok(serde_json::to_vec(&json!({"chart":{"error":null,"result":[{
                            "timestamp":ts,
                            "indicators":{"quote":[{"open":vec![100;ts.len()],"high":vec![102;ts.len()],
                                "low":vec![98;ts.len()],"close":vec![101;ts.len()],"volume":vec![300;ts.len()]}]}
                        }]}})).unwrap())
                    }
                    _ => panic!("unexpected period {period:?}"),
                }
            }
        }
        let base = temporary("separate-sources");
        let path = base.join("market.sqlite3");
        let now = DateTime::parse_from_rfc3339("2026-12-04T02:00:00Z")
            .unwrap()
            .to_utc();
        let yahoo = Arc::new(Replay::default());
        let toss = Arc::new(Replay::default());
        let api = SharedApi::with_clock_and_sources(
            path,
            None,
            Provider::Toss,
            Features::default(),
            move || now,
            Options::default(),
            CandleClients {
                yahoo: Some(yahoo.clone()),
                toss: Some(toss.clone()),
            },
        )
        .unwrap();
        let get = |path: &str, query: &str| match api.response(
            &request(&format!("{path}?{query}")),
            path,
            query,
            18761,
        ) {
            Some(ServiceReply::Api(200, body) | ServiceReply::Dashboard(200, body)) => body,
            Some(ServiceReply::Raw(reply)) => panic!(
                "{path}: {} {}",
                reply.status,
                String::from_utf8_lossy(&reply.body)
            ),
            _ => panic!("응답 실패: {path}"),
        };
        let opened = api.services.instance().unwrap();
        // 오래된 빌드가 잘못된 키에 넣은 프레임은 새 조회로 교체하기 전까지 사용하지 않는다.
        opened
            .store
            .put(
                &opened.cache.key("toss", "AAPL", "D"),
                &json!({
                    "source": "yfinance", "fetchedAt": utc_iso(now), "candles": [],
                    "dataRevision": "wrong-provider"
                }),
            )
            .unwrap();
        let daily = get("/api/lookup", "code=AAPL");
        assert_eq!(daily["source"], "toss");
        assert_eq!(daily["marketSession"]["source"], "toss");
        assert!(!daily["marks"]["F"].as_array().unwrap().is_empty());
        assert_eq!(daily["weekly"]["source"], "toss");
        let intraday = get("/api/intraday", "code=AAPL&tf=M15");
        assert_eq!(intraday["source"], "yfinance");
        assert_eq!(intraday["marketSession"]["source"], "exchange-calendar");
        assert_eq!(intraday["tf"], "M15");
        assert_eq!(
            get("/api/screener/frames", "codes=AAPL")["rows"][0]["status"],
            "missing"
        );
        let target = "/api/screener/prepare";
        let mut req = request(target);
        req.method = "POST".into();
        req.body = br#"{"symbol":"AAPL"}"#.to_vec();
        req.headers.extend([
            ("X-Chart-Screener".into(), "1".into()),
            ("Content-Type".into(), "application/json".into()),
            ("Content-Length".into(), req.body.len().to_string()),
        ]);
        let Some(ServiceReply::Dashboard(200, prepared)) = api.response(&req, target, "", 18761)
        else {
            panic!("Yahoo 일봉 준비 실패");
        };
        assert_eq!(prepared["rows"][0]["status"], "ready");
        assert_eq!(prepared["rows"][0]["frame"]["source"], "yfinance");
        assert_eq!(
            get("/api/screener/frames", "codes=AAPL")["rows"][0]["status"],
            "ready"
        );
        assert_eq!(*toss.0.lock().unwrap(), vec![Period::D]);
        assert_eq!(*yahoo.0.lock().unwrap(), vec![Period::M15, Period::D]);
        assert_eq!(
            opened
                .store
                .get(&opened.cache.key("toss", "AAPL", "D"))
                .unwrap()
                .unwrap()["source"],
            "toss"
        );
        assert_eq!(
            opened
                .store
                .get(&opened.cache.key("yfinance", "AAPL", "D"))
                .unwrap()
                .unwrap()["source"],
            "yfinance"
        );
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn creation_retries_and_shares_one_store() {
        let directory = std::env::temp_dir().join(format!(
            "chart-shared-store-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        assert!(directory.is_absolute());
        fs::create_dir(&directory).unwrap();
        let before = directory.join("not-a-directory");
        let services = Services {
            path: before.join("test.sqlite3"),
            provider: Provider::Yahoo,
            features: Features::default(),
            now: Arc::new(Utc::now),
            clients: CandleClients::default(),
            current: OnceLock::new(),
            opening: Mutex::new(()),
        };
        assert!(services.opened().is_none());
        assert!(!before.exists());
        fs::write(&before, b"fixture").unwrap();
        assert!(services.instance().is_err());
        assert!(services.opened().is_none());
        assert_eq!(fs::read(&before).unwrap(), b"fixture");
        fs::remove_file(&before).unwrap();

        let start = Barrier::new(8);
        let stores = std::thread::scope(|scope| {
            let calls: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        services.instance().unwrap().store.clone()
                    })
                })
                .collect();
            calls
                .into_iter()
                .map(|call| call.join().unwrap())
                .collect::<Vec<_>>()
        });
        let store = services.opened().unwrap();
        assert!(stores.iter().all(|s| Arc::ptr_eq(s, &store)));
        assert!(Arc::ptr_eq(
            &store,
            &services.instance().unwrap().cache.store().unwrap()
        ));
        assert!(services.path.is_file());
        let path = services.path.clone();
        drop((stores, store, services));
        fs::remove_file(path).unwrap();
        fs::remove_dir(&before).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn 섹터감시_기본은_워커없음_계약이다() {
        let base = temporary("섹터감시");
        let db = base.join("미생성.sqlite");
        let api = SharedApi::new(db.clone(), None, Provider::Yahoo, Features::default()).unwrap();
        let Some(ServiceReply::Dashboard(503, payload)) = api.response(
            &request("/api/sector-watch/status"),
            "/api/sector-watch/status",
            "",
            18761,
        ) else {
            panic!("워커 없음 503이 필요합니다")
        };
        assert_eq!(payload["error"], "watch-runtime-unavailable");
        assert_eq!(payload["kind"], "watch-runtime-unavailable");
        // 원본은 워커 확인 전에 메서드를 먼저 본다.
        let Some(ServiceReply::Dashboard(405, payload)) = api.response(
            &request("/api/sector-watch/settings"),
            "/api/sector-watch/settings",
            "",
            18761,
        ) else {
            panic!("메서드 불일치 405가 필요합니다")
        };
        assert_eq!(payload["error"], "method-not-allowed");
        let Some(ServiceReply::Dashboard(400, payload)) = api.response(
            &request("/api/sector-watch/status?x=1"),
            "/api/sector-watch/status",
            "x=1",
            18761,
        ) else {
            panic!("쿼리 거절 400이 필요합니다")
        };
        assert_eq!(payload["error"], "invalid-query");
        let mut post = request("/api/sector-watch/settings");
        post.method = "POST".into();
        assert_eq!(
            api.body_limit(&post, "/api/sector-watch/settings", 18761),
            64
        );
        assert_eq!(api.body_limit(&post, "/api/sector-watch/status", 18761), 0);
        assert!(!db.exists());
        drop(api);
        fs::remove_dir_all(base).unwrap();
    }
}
