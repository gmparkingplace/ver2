//! 원본이 던지는 값과 이 이식이 명시하는 실패. 응답 본문에는 종류만 나간다.

use chart_market_store::StoreError;

#[derive(Debug)]
pub enum Error {
    /// 원본 `ValueError('invalid-pattern-job-limits')`.
    InvalidLimits,
    /// 원본 `ValueError('invalid-pattern-job-id')`.
    InvalidJobId,
    /// 원본이 `payload['symbol']` 등에서 내는 입력 오류.
    InvalidPayload(&'static str),
    /// 주입 콜백이 돌려준 문구. 작업자 안에서는 마스킹된다.
    Message(String),
    Store(StoreError),
    Publisher(chart_pattern_publish::Error),
    /// 기능 동의 파일을 읽다 난 원본 `AttributeError` 계열.
    Policy(String),
    /// 구조 근거 v2 계산기가 아직 주입되지 않았다.
    EvidenceUnavailable,
    /// 뮤텍스가 오염됐다. 원본에는 없는 프로세스 실패다.
    Poisoned,
    /// 작업자 스레드를 만들 수 없다.
    WorkerStart,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidLimits => f.write_str("invalid-pattern-job-limits"),
            Self::InvalidJobId => f.write_str("invalid-pattern-job-id"),
            Self::InvalidPayload(message) => f.write_str(message),
            Self::Message(message) => f.write_str(message),
            Self::Store(error) => error.fmt(f),
            Self::Publisher(error) => error.fmt(f),
            Self::Policy(message) => f.write_str(message),
            Self::EvidenceUnavailable => f.write_str("structure-evidence-unavailable"),
            Self::Poisoned => f.write_str("pattern-async-lock-poisoned"),
            Self::WorkerStart => f.write_str("pattern-worker-start-failed"),
        }
    }
}

impl std::error::Error for Error {}

impl From<StoreError> for Error {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<chart_pattern_publish::Error> for Error {
    fn from(error: chart_pattern_publish::Error) -> Self {
        Self::Publisher(error)
    }
}
