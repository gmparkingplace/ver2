//! 승인된 단일 조회 콜백과 실패 마스킹 값.

use crate::QueueBusy;
use serde_json::{Map, Value};
use std::fmt;

/// 원본 작업 스레드가 잡은 예외 속성(`code`, `status`, `retry_at`,
/// `last_success_at`)을 형으로 고정한 값. 메시지는 상태 본문에 쓰지 않는다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LookupError {
    pub code: Option<String>,
    pub status: Option<i64>,
    pub retry_at: Option<String>,
    pub last_success_at: Option<String>,
    pub message: String,
}

impl LookupError {
    /// 코드가 없는 일반 공급처 오류. 마스킹에서 `kind="provider"`가 된다.
    pub fn provider(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }

    /// 원본 `QueueBusy`를 작업 실패 값으로 바꾼다.
    pub fn queue_busy(busy: &QueueBusy) -> Self {
        Self {
            code: Some(busy.code.to_string()),
            status: Some(i64::from(busy.status)),
            retry_at: Some(busy.retry_at.clone()),
            last_success_at: None,
            message: busy.message.clone(),
        }
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    pub fn with_status(mut self, status: i64) -> Self {
        self.status = Some(status);
        self
    }

    pub fn with_retry_at(mut self, retry_at: impl Into<String>) -> Self {
        self.retry_at = Some(retry_at.into());
        self
    }

    pub fn with_last_success_at(mut self, last_success_at: impl Into<String>) -> Self {
        self.last_success_at = Some(last_success_at.into());
        self
    }

    /// 원본 `_run`의 `failed.error`와 같은 키 순서·값.
    pub fn failure_payload(&self) -> Value {
        let mut map = Map::new();
        map.insert(
            "kind".to_string(),
            Value::String(self.code.clone().unwrap_or_else(|| "provider".to_string())),
        );
        map.insert(
            "upstreamStatus".to_string(),
            if self.code.as_deref() == Some("queue-busy") {
                Value::Null
            } else {
                self.status.map_or(Value::Null, Value::from)
            },
        );
        map.insert(
            "retryAt".to_string(),
            self.retry_at.clone().map_or(Value::Null, Value::String),
        );
        map.insert(
            "lastSuccessAt".to_string(),
            self.last_success_at
                .clone()
                .map_or(Value::Null, Value::String),
        );
        map.insert("stale".to_string(), Value::Bool(true));
        Value::Object(map)
    }
}

impl From<QueueBusy> for LookupError {
    fn from(busy: QueueBusy) -> Self {
        Self::queue_busy(&busy)
    }
}

impl From<&QueueBusy> for LookupError {
    fn from(busy: &QueueBusy) -> Self {
        Self::queue_busy(busy)
    }
}

impl fmt::Display for LookupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for LookupError {}

/// 호출자가 승인한 단일 조회 콜백. 등록부가 작업 스레드에서 한 번 호출한다.
pub trait Lookup: Send + Sync {
    /// 원본은 항상 `background=True`로 조회한다. `timeframe`은 검증을 통과한 값이며
    /// `H4`만 분봉 조회를 고르는 판단은 구현이 맡는다.
    fn lookup(
        &self,
        symbol: &str,
        timeframe: &str,
        force: bool,
        background: bool,
    ) -> Result<Value, LookupError>;
}

impl<F> Lookup for F
where
    F: Fn(&str, &str, bool, bool) -> Result<Value, LookupError> + Send + Sync,
{
    fn lookup(
        &self,
        symbol: &str,
        timeframe: &str,
        force: bool,
        background: bool,
    ) -> Result<Value, LookupError> {
        self(symbol, timeframe, force, background)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_payload_preserves_key_order_and_queue_busy_mask() {
        let busy = QueueBusy::at(1_796_337_120.0, 2, "busy");
        let failed = LookupError::from(busy).failure_payload();
        assert_eq!(
            serde_json::to_string(&failed).unwrap_or_default(),
            r#"{"kind":"queue-busy","upstreamStatus":null,"retryAt":"2026-12-03T22:32:02+00:00","lastSuccessAt":null,"stale":true}"#
        );
    }

    #[test]
    fn provider_failure_keeps_code_status_and_timestamps() {
        let failed = LookupError::provider("boom")
            .with_code("network-or-timeout")
            .with_status(429)
            .with_retry_at("2026-12-03T22:40:00+00:00")
            .with_last_success_at("2026-12-03T20:00:00+00:00")
            .failure_payload();
        assert_eq!(
            serde_json::to_string(&failed).unwrap_or_default(),
            r#"{"kind":"network-or-timeout","upstreamStatus":429,"retryAt":"2026-12-03T22:40:00+00:00","lastSuccessAt":"2026-12-03T20:00:00+00:00","stale":true}"#
        );
    }

    #[test]
    fn plain_error_becomes_provider_kind() {
        assert_eq!(
            serde_json::to_string(&LookupError::provider("boom").failure_payload())
                .unwrap_or_default(),
            r#"{"kind":"provider","upstreamStatus":null,"retryAt":null,"lastSuccessAt":null,"stale":true}"#
        );
    }
}
