//! 원본 Yahoo 조회의 수집→프레임→저장→응답 조립. 운영 경로를 자동 탐색하지 않는다.
#![forbid(unsafe_code)]

use chart_market_cache::{CacheError, JobError, LookupOptions, MarketCache, Source};
use chart_market_response::{with_meta_with, Deps, Live};
use chart_yahoo_fetch::{self as yahoo, ParsedChart, Timeframe};
use chrono::{DateTime, SecondsFormat, Utc};
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex};

pub use chart_market_cache::LookupOptions as Options;
pub use chart_yahoo_fetch::Timeframe as Period;

/// 공급처 경계의 오류. HTTP 상태는 yfinance 경계가 실제로 전달한 경우만 지정한다.
#[derive(Clone, Debug)]
pub struct Error {
    pub name: String,
    pub message: String,
    pub status: Option<u16>,
    pub last_success_at: Option<Box<Value>>,
}
impl Error {
    pub fn named(name: &str, message: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            message: message.into(),
            status: None,
            last_success_at: None,
        }
    }
    pub fn to_json(&self) -> Value {
        json!({"name":self.name,"message":self.message,"status":self.status,"lastSuccessAt":self.last_success_at})
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}
impl From<CacheError> for Error {
    fn from(e: CacheError) -> Self {
        let mut out = Self::named(&e.name, e.to_string());
        out.last_success_at = e.last_success_at.map(Box::new);
        if let JobError::Failed(original) = e.error.as_ref() {
            if let Some(source) = original.downcast_ref::<Error>() {
                out.status = source.status;
            }
        }
        out
    }
}
impl From<yahoo::Error> for Error {
    fn from(e: yahoo::Error) -> Self {
        Self::named("ValueError", e.message)
    }
}
pub type Result<T> = std::result::Result<T, Error>;

/// 시각은 호출자가 소유한다. 조회 시작과 실제 수집 완료 시각을 각각 읽는다.
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}
impl<F: Fn() -> DateTime<Utc> + Send + Sync> Clock for F {
    fn now(&self) -> DateTime<Utc> {
        self()
    }
}

/// yfinance.history 대체 경계. 실제 HTTP 구현을 강제하지 않으며 저장 원문도 받을 수 있다.
pub trait YahooClient: Send + Sync {
    fn history(&self, symbol: &str, timeframe: Timeframe) -> Result<Vec<u8>>;
}
/// 판정과 달력의 주입 경계. 기본 구현도 파일·네트워크·설정을 읽지 않는다.
pub trait Calendar: Send + Sync {
    fn dependencies(&self, now: DateTime<Utc>) -> Box<dyn Deps>;
    fn trim_first_session(
        &self,
        chart: &ParsedChart,
        symbol: &str,
    ) -> yahoo::Result<(ParsedChart, Vec<Value>)> {
        yahoo::trim_first_session(chart, symbol)
    }
    fn annotate(&self, candles: &mut Value, symbol: &str, minutes: i64) -> yahoo::Result<()> {
        yahoo::annotate(candles, symbol, minutes)
    }
}
pub struct ExchangeCalendar;
impl Calendar for ExchangeCalendar {
    fn dependencies(&self, now: DateTime<Utc>) -> Box<dyn Deps> {
        Box::new(Live::new(now))
    }
}
/// 저장·대기열의 주입 경계. 원본 공유 캐시 구현을 그대로 재사용한다.
pub trait Store: Send + Sync {
    fn lookup(
        &self,
        symbol: &str,
        timeframe: &str,
        collect: Source,
        options: LookupOptions,
    ) -> std::result::Result<Value, CacheError>;
}
impl Store for MarketCache {
    fn lookup(
        &self,
        symbol: &str,
        timeframe: &str,
        collect: Source,
        options: LookupOptions,
    ) -> std::result::Result<Value, CacheError> {
        MarketCache::lookup(self, "yfinance", symbol, timeframe, collect, options)
    }
}

struct Entry {
    symbol: String,
    timeframe: Timeframe,
    started: f64,
    payload: Value,
}
struct Inner {
    client: Arc<dyn YahooClient>,
    candle_source: &'static str,
    clock: Arc<dyn Clock>,
    calendar: Arc<dyn Calendar>,
    store: Option<Arc<dyn Store>>,
    local: Mutex<VecDeque<Entry>>,
}
/// 일봉 조회는 원본처럼 일·주·월봉 묶음을 반환한다. W/M도 같은 D 조회 경로를 선택한다.
#[derive(Clone)]
pub struct Collector {
    inner: Arc<Inner>,
}
impl Collector {
    pub fn new(
        client: Arc<dyn YahooClient>,
        clock: Arc<dyn Clock>,
        calendar: Arc<dyn Calendar>,
        store: Option<Arc<dyn Store>>,
    ) -> Self {
        Self::with_source(client, clock, calendar, store, "yfinance")
    }
    /// 전송 형식과 원천을 구분한다. 토스 어댑터가 Yahoo 형식으로 넘긴 봉도 토스로 판정한다.
    pub fn with_source(
        client: Arc<dyn YahooClient>,
        clock: Arc<dyn Clock>,
        calendar: Arc<dyn Calendar>,
        store: Option<Arc<dyn Store>>,
        candle_source: &'static str,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                client,
                candle_source,
                clock,
                calendar,
                store,
                local: Mutex::new(VecDeque::new()),
            }),
        }
    }
    /// 한 종목·주기 조회. 패턴 부착·HTTP 라우팅은 이 수집기의 소유 범위가 아니다.
    pub fn lookup(
        &self,
        symbol: &str,
        timeframe: Timeframe,
        options: LookupOptions,
    ) -> Result<Value> {
        let symbol = chart_market_universe::norm_code(symbol);
        if symbol.is_empty() {
            return Err(Error::named("ValueError", "종목 코드 없음"));
        }
        let tf = if timeframe.minutes().is_some() {
            timeframe
        } else {
            Timeframe::D
        };
        let Some(store) = &self.inner.store else {
            return self.source(&symbol, tf, options.force);
        };
        let collector = self.clone();
        let code = symbol.clone();
        let collect: Source = Arc::new(move |force| {
            collector.source(&code, tf, force).map_err(|e| {
                // CacheError를 통해 원본 예외 이름을 저장 캐시에도 전달한다.
                let name = e.name.clone();
                let last_success_at = e.last_success_at.clone().map(|v| *v);
                let mut cache = CacheError::named(&name, &e.message);
                cache.error = Box::new(JobError::from_error(e));
                cache.last_success_at = last_success_at;
                JobError::from_error(cache)
            })
        });
        let payload = store.lookup(&symbol, tf.as_str(), collect, options)?;
        let cache = json!({"cacheHit":payload["cacheHit"],"cacheAge":payload["cacheAge"],"stale":payload["stale"]});
        self.with_meta(&payload, &cache)
    }
    fn with_meta(&self, payload: &Value, cache: &Value) -> Result<Value> {
        let deps = self.inner.calendar.dependencies(self.inner.clock.now());
        with_meta_with(deps.as_ref(), payload, cache)
            .map_err(|e| Error::named("Error", e.to_string()))
    }
    fn source(&self, symbol: &str, tf: Timeframe, force: bool) -> Result<Value> {
        let now = self.inner.clock.now();
        let started = now.timestamp_micros() as f64 / 1_000_000.0;
        let daily = tf == Timeframe::D;
        // Python ttl_cache는 정규화 전 문자열을 키로 받지만 이 호출 경계는 이미 정규화했다.
        let mut entries = self
            .inner
            .local
            .lock()
            .map_err(|_| Error::named("RuntimeError", "수집 캐시 잠금 오류"))?;
        if let Some(hit) = entries
            .iter()
            .find(|e| e.symbol == symbol && e.timeframe == tf)
        {
            let age = started - hit.started;
            // intraday는 원본처럼 force를 무시한다. 미래 시작 시각도 원본의 < 5 조건을 유지한다.
            if age < 5.0 && (!daily || !force) {
                let cache = if daily {
                    json!({"cacheHit":true,"cacheAge":rounded(age),"expiresAt":hit.started+5.0})
                } else {
                    json!({})
                };
                return self.with_meta(&hit.payload, &cache);
            }
        }
        let bytes = self.inner.client.history(symbol, tf).map_err(|mut e| {
            if daily && (e.status == Some(429) || e.name == "YFRateLimitError") {
                e.status = Some(429);
                return e;
            }
            e = Error::named(
                "TimeoutError",
                format!("공급처 조회 시간초과: {symbol} ({})", e.message),
            );
            e
        })?;
        let chart = yahoo::parse_chart(&bytes, symbol)?;
        let fetched = self
            .inner
            .clock
            .now()
            .to_rfc3339_opts(SecondsFormat::Secs, false);
        let payload = self.assemble(&chart, symbol, tf, &fetched)?;
        let max = if daily { 64 } else { 32 };
        let count = entries
            .iter()
            .filter(|e| (e.timeframe == Timeframe::D) == daily)
            .count();
        if count >= max {
            if let Some(i) = entries
                .iter()
                .position(|e| (e.timeframe == Timeframe::D) == daily)
            {
                entries.remove(i);
            }
        }
        if let Some(i) = entries
            .iter()
            .position(|e| e.symbol == symbol && e.timeframe == tf)
        {
            entries[i] = Entry {
                symbol: symbol.into(),
                timeframe: tf,
                started,
                payload: payload.clone(),
            };
        } else {
            entries.push_back(Entry {
                symbol: symbol.into(),
                timeframe: tf,
                started,
                payload: payload.clone(),
            });
        }
        let cache = if daily {
            json!({"cacheHit":false,"cacheAge":0.0,"expiresAt":started+5.0})
        } else {
            json!({})
        };
        self.with_meta(&payload, &cache)
    }
    fn fresh(&self, mut out: Value, symbol: &str, last: Value, tf: &str) -> Result<Value> {
        out["marketAsOf"] = last;
        out["source"] = json!(self.inner.candle_source);
        out["delayStatus"] = json!("unknown");
        out["barAsOf"] = Value::Null;
        let deps = self.inner.calendar.dependencies(self.inner.clock.now());
        Ok(Value::Object(deps.judgment_metadata(
            &out,
            symbol,
            yahoo::timezone(symbol),
            &json!(tf),
            None,
        )))
    }
    fn assemble(
        &self,
        chart: &ParsedChart,
        symbol: &str,
        tf: Timeframe,
        fetched: &str,
    ) -> Result<Value> {
        if chart.bars.len() < 80 {
            let label = tf
                .minutes()
                .map(|_| format!("{} ", label(tf)))
                .unwrap_or_default();
            return Err(Error::named(
                "ValueError",
                format!("{label}데이터 부족: {symbol} ({}행)", chart.bars.len()),
            ));
        }
        if let Some(minutes) = tf.minutes() {
            let (chart, mut partial) = self.inner.calendar.trim_first_session(chart, symbol)?;
            // 원본 signals.to_intraday도 to_adjusted를 호출하므로 조정된 source_bars를 집계한다.
            let aggregate = yahoo::to_intraday(
                &yahoo::source_bars(&chart),
                yahoo::timezone(symbol),
                minutes,
            )?;
            let (mut rows, warnings) = yahoo::latest_valid_segment(&aggregate, 80)?;
            if rows.len() > tf.tail() {
                rows = rows[rows.len() - tf.tail()..].to_vec();
            }
            if rows.is_empty() {
                return Err(Error::named(
                    "ValueError",
                    format!("{} 데이터 부족: {symbol}", label(tf)),
                ));
            }
            let mut out = indicator_frame(&rows);
            self.inner
                .calendar
                .annotate(&mut out["candles"], symbol, minutes)?;
            partial.extend(warnings);
            merge(
                &mut out,
                json!({"symbol":symbol,"name":chart_market_universe::name(symbol),"live":true,"tf":tf.as_str(),"strats":["A","B","C","F"],"trades":{},"fetchedAt":fetched,"sourceInterval":tf.spec().0,"aggregation":format!("exchange-date-first-minute-{minutes}min"),"dataWarnings":partial}),
            );
            let last = rows.last().map(|b| b.t.clone()).unwrap_or(json!(0));
            return self.fresh(out, symbol, last, tf.as_str());
        }
        let (rows, warnings) = yahoo::latest_valid_segment(&yahoo::daily_bars(chart)?, 80)?;
        let mut out = indicator_frame(&rows);
        let weekly = indicator_frame(&yahoo::to_weekly(&rows)?);
        merge(
            &mut out,
            json!({"symbol":symbol,"name":chart_market_universe::name(symbol),"live":true,"strats":["A","B","C","F"],"trades":{},"weekly":weekly,"fetchedAt":fetched,"dataWarnings":warnings}),
        );
        let source_date = rows.last().map(|b| b.t.clone()).unwrap_or(Value::Null);
        merge(
            &mut out["weekly"],
            json!({"fetchedAt":fetched,"sourceDate":source_date,"dataWarnings":warnings}),
        );
        out["weekly"] = self.fresh(
            out["weekly"].clone(),
            symbol,
            last_time(&out["weekly"]),
            "W",
        )?;
        let (monthly, meta) = yahoo::to_monthly(&rows)?;
        out["monthly"] = indicator_frame(&monthly);
        merge(
            &mut out["monthly"],
            json!({"fetchedAt":fetched,"sourceDate":source_date,"dataWarnings":warnings,"monthlyBars":meta["monthlyBars"],"dailyBars":meta["dailyBars"],"droppedIncompleteFirst":meta["droppedIncompleteFirst"]}),
        );
        out["monthly"] = self.fresh(
            out["monthly"].clone(),
            symbol,
            last_time(&out["monthly"]),
            "M",
        )?;
        let mut payload = self.fresh(out, symbol, source_date, "D")?;
        if self.inner.candle_source == "yfinance" && !chart_market_universe::is_coin(symbol) {
            let zone: Tz = yahoo::timezone(symbol)
                .parse()
                .map_err(|_| Error::named("ValueError", "시간대 오류"))?;
            // 품질 단계가 버린 이전 행은 factors와 actions에도 포함하지 않는다.
            let start = chart.bars.len() - rows.len();
            let kept = &chart.bars[start..];
            let factors = chart
                .factor_known
                .then(|| json!(kept.iter().map(|b| b.adj_factor).collect::<Vec<_>>()));
            let mut actions = vec![];
            // 원본 _daily_actions는 배당 전부 다음 분할 전부를 순회한다.
            for kind in ["dividend", "split"] {
                for b in kept {
                    let value = if kind == "dividend" {
                        b.dividends
                    } else {
                        b.split
                    };
                    if value.is_nan() || value == 0.0 {
                        continue;
                    }
                    if let Some(at) = DateTime::from_timestamp(b.timestamp, 0) {
                        actions.push(json!([
                            at.with_timezone(&zone).date_naive().to_string(),
                            kind
                        ]));
                    }
                }
            }
            let deps = self.inner.calendar.dependencies(self.inner.clock.now());
            payload["dailyBasisMeta"] = deps.daily_basis_meta(
                symbol,
                yahoo::timezone(symbol),
                &payload["candles"],
                factors.as_ref(),
                Some(&json!(actions)),
                payload.get("marketSession"),
                "yfinance",
            );
        }
        Ok(payload)
    }
}
// producer의 내부 키 순서와 Python frame의 반환 순서는 다르다. 값은 바꾸지 않는다.
fn indicator_frame(rows: &[yahoo::Bar]) -> Value {
    let mut frame = yahoo::indicator_frame(rows);
    let mut ordered = serde_json::Map::new();
    for key in ["candles", "lines", "marks", "state", "fib", "levels"] {
        if let Some(value) = frame.as_object_mut().and_then(|m| m.shift_remove(key)) {
            ordered.insert(key.into(), value);
        }
    }
    if let Some(rest) = frame.as_object_mut() {
        for (key, value) in std::mem::take(rest) {
            ordered.insert(key, value);
        }
    }
    Value::Object(ordered)
}
fn last_time(v: &Value) -> Value {
    v["candles"]
        .as_array()
        .and_then(|a| a.last())
        .and_then(|v| v.get("time"))
        .cloned()
        .unwrap_or(Value::Null)
}
fn merge(out: &mut Value, fields: Value) {
    if let (Some(target), Value::Object(fields)) = (out.as_object_mut(), fields) {
        for (key, value) in fields {
            target.insert(key, value);
        }
    }
}
fn rounded(n: f64) -> f64 {
    format!("{n:.1}").parse().unwrap_or(n)
}
fn label(tf: Timeframe) -> &'static str {
    match tf {
        Timeframe::M5 => "5분봉",
        Timeframe::M15 => "15분봉",
        Timeframe::M30 => "30분봉",
        Timeframe::H1 => "1시간봉",
        Timeframe::H2 => "2시간봉",
        _ => "4시간봉",
    }
}
/// 원본 HTTP 본문·저장 JSON과 같은 숫자 표기 및 키 순서.
pub fn response_json(payload: &Value) -> serde_json::Result<String> {
    chart_json_compat::dumps(payload, chart_json_compat::Layout::Body)
}
/// 정규화와 계산 버전을 포함한 원본 스냅샷 키.
pub fn snapshot_key(symbol: &str, timeframe: Timeframe) -> String {
    let tf = if timeframe.minutes().is_some() {
        timeframe.as_str()
    } else {
        "D"
    };
    chart_market_store::snapshot_key("yfinance", &chart_market_universe::norm_code(symbol), tf)
}
