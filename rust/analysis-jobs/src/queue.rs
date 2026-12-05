//! 주입 경계(시계·식별자·큐 초과)와 원본 `QueueBusy` 값.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, SecondsFormat, Utc};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// UNIX epoch 초를 돌려주는 시계.
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;
/// 작업 식별자를 만드는 난수원.
pub type IdSource = Arc<dyn Fn() -> String + Send + Sync>;
/// 활성/전체 한도에서 만드는 큐 초과 오류의 생성기.
pub type BusyFactory = Arc<dyn Fn() -> QueueBusy + Send + Sync>;

/// 원본 `AnalysisJobs`가 쓰는 시계·식별자·오류 주입 묶음.
#[derive(Clone)]
pub struct Runtime {
    pub clock: Clock,
    pub ids: IdSource,
    pub busy: BusyFactory,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            clock: Arc::new(system_now),
            ids: Arc::new(random_job_id),
            busy: Arc::new(QueueBusy::system),
        }
    }
}

impl Runtime {
    /// 시계와 식별자만 바꾼다. 큐 초과는 시스템 시계 기준 기본값이다.
    pub fn new(clock: Clock, ids: IdSource) -> Self {
        Self {
            clock,
            ids,
            busy: Arc::new(QueueBusy::system),
        }
    }
}

/// 원본 `request_scheduler.QueueBusy`와 같은 필드·문구·기본값.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueBusy {
    /// `code` 클래스 속성. 원본과 같이 `queue-busy`다.
    pub code: &'static str,
    /// `status` 클래스 속성. 원본과 같이 503이다.
    pub status: u16,
    /// `retry_after`(초). 원본 기본값은 2다.
    pub retry_after: u64,
    /// 경합 종류. 기본값은 `busy`다.
    pub reason: String,
    /// 현재 시각 + `retry_after`의 ISO-8601 UTC 표기.
    pub retry_at: String,
    /// 원본 예외 메시지.
    pub message: String,
}

impl QueueBusy {
    pub const MESSAGE: &'static str = "조회 작업 진행 중 · 잠시 후 다시 확인하세요.";

    /// 주입 시계의 초 값으로 만든다.
    pub fn at(now: f64, retry_after: u64, reason: impl Into<String>) -> Self {
        Self {
            code: "queue-busy",
            status: 503,
            retry_after,
            reason: reason.into(),
            retry_at: iso_utc(now + retry_after as f64),
            message: Self::MESSAGE.to_string(),
        }
    }

    /// 원본 기본값(`reason="busy"`, 2초)으로 만든다.
    pub fn new(reason: impl Into<String>) -> Self {
        Self::at(system_now(), 2, reason)
    }

    /// 시스템 시계와 원본 기본값으로 만든다.
    pub fn system() -> Self {
        Self::new("busy")
    }
}

impl std::fmt::Display for QueueBusy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for QueueBusy {}

/// 원본 `SESSION_TOKEN = token_urlsafe(32)`에 해당하는 43자 URL-안전 토큰.
pub fn random_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(std::io::Error::other)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// 원본 `token_urlsafe(18)`에 해당하는 24자 URL-안전 작업 식별자.
///
/// 난수원이 실패하면 프로세스 안에서만 유일한 대체 값을 쓴다. 작업 식별자는
/// 인증 비밀이 아니다.
pub fn random_job_id() -> String {
    let mut bytes = [0u8; 18];
    if getrandom::fill(&mut bytes).is_ok() {
        return URL_SAFE_NO_PAD.encode(bytes);
    }
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let count = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{:x}-{:x}", system_now().to_bits(), count)
}

/// 원본 `datetime.now(timezone.utc).timestamp()`에 해당한다.
pub fn system_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |duration| duration.as_secs_f64())
}

/// Python `datetime.isoformat()`와 같은 UTC 표기(0 또는 6자리 마이크로초, `+00:00`).
/// request-scheduler와 같은 계약이며, 두 크레이트는 서로 의존하지 않는다.
fn iso_utc(seconds: f64) -> String {
    if !seconds.is_finite() {
        return "1970-01-01T00:00:00+00:00".to_string();
    }
    // 초를 정수부와 소수부로 나눠 소수부만 반올림한다. `seconds * 1e6`을 한 번에
    // 반올림하면 큰 값에서 파이썬과 1마이크로초 어긋난다.
    let whole = seconds.floor();
    let fraction = ((seconds - whole) * 1_000_000.0).round_ties_even();
    let Some(micros) = (whole as i64)
        .checked_mul(1_000_000)
        .and_then(|value| value.checked_add(fraction as i64))
    else {
        return "1970-01-01T00:00:00+00:00".to_string();
    };
    let format = if micros.rem_euclid(1_000_000) == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    DateTime::<Utc>::from_timestamp_micros(micros)
        .map(|stamp| stamp.to_rfc3339_opts(format, false))
        .unwrap_or_else(|| "1970-01-01T00:00:00+00:00".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_at_matches_python_isoformat_shape() {
        // 2026-12-03T22:32:00+00:00
        let now = 1_796_337_120.0;
        let busy = QueueBusy::at(now, 2, "busy");
        assert_eq!(busy.retry_at, "2026-12-03T22:32:02+00:00");
        assert_eq!(busy.code, "queue-busy");
        assert_eq!(busy.status, 503);
        assert_eq!(busy.retry_after, 2);
    }

    #[test]
    fn fractional_second_keeps_python_six_digits() {
        for (now, expected) in [
            (0.0, "1970-01-01T00:00:00+00:00"),
            (0.001, "1970-01-01T00:00:00.001000+00:00"),
            (0.123, "1970-01-01T00:00:00.123000+00:00"),
            (0.123001, "1970-01-01T00:00:00.123001+00:00"),
            (0.999999, "1970-01-01T00:00:00.999999+00:00"),
            (-1.0, "1969-12-31T23:59:59+00:00"),
            (-0.000001, "1969-12-31T23:59:59.999999+00:00"),
            (-0.5, "1969-12-31T23:59:59.500000+00:00"),
            (1_709_164_800.123, "2024-02-29T00:00:00.123000+00:00"),
            (1_796_337_119.999999, "2026-12-03T22:31:59.999999+00:00"),
            (253_402_300_799.0, "9999-12-31T23:59:59+00:00"),
            (253_402_300_799.5, "9999-12-31T23:59:59.500000+00:00"),
            (-62_135_596_800.0, "0001-01-01T00:00:00+00:00"),
            (0.0000005, "1970-01-01T00:00:00+00:00"),
            (0.0000025, "1970-01-01T00:00:00.000002+00:00"),
            (0.1234569, "1970-01-01T00:00:00.123457+00:00"),
            (-0.1234569, "1969-12-31T23:59:59.876543+00:00"),
        ] {
            assert_eq!(
                QueueBusy::at(now, 0, "busy").retry_at,
                expected,
                "now={now}"
            );
        }
    }

    #[test]
    fn retry_after_rolls_second_and_date() {
        assert_eq!(
            QueueBusy::at(1_796_337_120.123, 2, "busy").retry_at,
            "2026-12-03T22:32:02.123000+00:00"
        );
        assert_eq!(
            QueueBusy::at(1_735_689_599.999999, 2, "busy").retry_at,
            "2025-01-01T00:00:01.999999+00:00"
        );
    }

    #[test]
    fn generated_ids_keep_original_lengths() {
        if let Ok(token) = random_token() {
            assert_eq!(token.len(), 43);
            assert!(token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        }
        assert!(!random_job_id().is_empty());
    }
}
