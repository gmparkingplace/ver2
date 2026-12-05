//! 기존 공유 캐시·단일 실행·달력의 명시적 연결 접점.
use crate::collection::{CollectionResult, MinuteCollection};
use crate::{TossClient, TossError};
use std::sync::Arc;

/// 기존 공유 캐시가 정하는 스냅샷 키를 그대로 재사용한다.
pub fn snapshot_key(symbol: &str, timeframe: &str) -> String {
    chart_market_store::snapshot_key("toss", symbol, timeframe)
}
/// 분봉은 기존 `toss:h4`, 일봉은 `toss` 레인을 쓴다.
pub fn lane(timeframe: &str) -> String {
    chart_market_cache::MarketCache::lane("toss", timeframe)
}

/// 원본 분봉 자체를 담는 최소 수집기 어댑터. H4 집계나 봉 확정으로 가장하지 않는다.
pub fn minute_source(
    collector: Arc<MinuteCollection>,
    code: String,
    timezone: String,
) -> chart_market_cache::Source {
    Arc::new(move |force| {
        collector
            .minute(&code, &timezone, force, false, || false)
            .map(|result| result.cache_payload())
            .map_err(|error| error.into_job())
    })
}

/// 달력 검사는 호출자가 명시적으로 요청해야 하며 시세 수신과 구별한다.
pub fn session_metadata(
    symbol: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<serde_json::Value, TossError> {
    let result = chart_market_calendar::execute_query(
        &serde_json::json!({"op":"market_session","code":symbol,"now":now.to_rfc3339(),"source":"toss"}),
    );
    if result["ok"].as_bool() == Some(true) {
        Ok(result)
    } else {
        Err(TossError::new("exchange-calendar-unavailable"))
    }
}

/// 시세 목록 응답의 필수 가격·통화·시각을 검증한다. 계좌·주문 경로는 없다.
pub fn prices(client: &TossClient, symbols: &[String]) -> Result<serde_json::Value, TossError> {
    let normalized: Vec<_> = symbols
        .iter()
        .map(|value| crate::symbol::toss_symbol(value).map_err(TossError::from))
        .collect::<Result<_, _>>()?;
    let value = client.get(
        "/api/v1/prices",
        &[("symbols".into(), normalized.join(","))],
    )?;
    let rows = value
        .as_array()
        .ok_or_else(|| TossError::new("market-response-invalid"))?;
    for row in rows {
        let price = row["lastPrice"]
            .as_f64()
            .or_else(|| row["lastPrice"].as_str()?.parse().ok())
            .ok_or_else(|| TossError::new("market-response-invalid"))?;
        if !price.is_finite()
            || price <= 0.0
            || !matches!(row["currency"].as_str(), Some("KRW" | "USD"))
            || chrono::DateTime::parse_from_rfc3339(row["timestamp"].as_str().unwrap_or(""))
                .is_err()
        {
            return Err(TossError::new("market-response-invalid"));
        }
    }
    Ok(value)
}

/// 완성된 결과만 캐시로 보낸다. 부분 체크포인트는 여기로 넘기지 않는다.
pub fn payload(result: &CollectionResult) -> serde_json::Value {
    result.cache_payload()
}
