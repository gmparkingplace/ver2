//! 명시적으로 만들어 전달한 캐시만 사용한다. 저장소·설정·홈 경로를 탐색하지 않는다.
use crate::{build_frame, normalize_symbol, parse_chart, Client, Timeframe};
use chart_market_cache::{CacheError, JobError, LookupOptions, MarketCache, Source};
use serde_json::Value;
use std::sync::{Arc, Mutex};

pub fn snapshot_key(symbol: &str, tf: Timeframe) -> crate::Result<String> {
    Ok(chart_market_store::snapshot_key(
        "yfinance",
        &normalize_symbol(symbol)?,
        tf.as_str(),
    ))
}
/// 이미 열린 캐시의 단일 조회·작업 대기열을 재사용한다. 네트워크 클라이언트는 호출자가 소유한다.
pub fn cached_lookup(
    cache: &MarketCache,
    client: Arc<Mutex<Client>>,
    symbol: &str,
    tf: Timeframe,
    options: LookupOptions,
) -> std::result::Result<Value, CacheError> {
    let symbol =
        normalize_symbol(symbol).map_err(|e| CacheError::named("ValueError", e.to_string()))?;
    let code = symbol.clone();
    let source: Source = Arc::new(move |_force| {
        let mut client = client
            .lock()
            .map_err(|_| JobError::failed("Yahoo 클라이언트 잠금 오류"))?;
        let response = client.fetch(&code, tf).map_err(JobError::from_error)?;
        let parsed = parse_chart(&response.body, &code).map_err(JobError::from_error)?;
        build_frame(
            &parsed,
            &code,
            tf,
            &response.fetched_at,
            chrono::Utc::now(),
            80,
        )
        .map_err(JobError::from_error)
    });
    cache.lookup("yfinance", &symbol, tf.as_str(), source, options)
}
