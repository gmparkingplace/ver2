//! 원본 Python 예외의 계산 오류 문구를 보존하는 오류형.
use std::fmt;

/// 원본 `ValueError` 문구와 호출자 분류용 코드를 함께 유지한다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// `horizontal_patterns.settings`의 `invalid-levels`.
    InvalidLevels,
    /// 지지선이 저항선 이상일 때의 `support-must-be-below-resistance`.
    SupportMustBeBelowResistance,
    /// 지원하지 않는 패턴 주기.
    UnsupportedPatternTimeframe,
    /// 원본의 비객체 봉 `TypeError`에 해당하는 입력형 오류.
    InvalidRow,
    /// 봉 시각 형식·순서 오류.
    InvalidBarOrder,
    /// OHLCV 값 오류.
    InvalidOhlcv,
    /// 일봉 문자열이 Python `date.fromisoformat` 단계에서 거부된 경우.
    /// 원본은 세 가지 안정 문구가 아닌 CPython 메시지를 그대로 올린다.
    InvalidDate(String),
    /// 원본의 `KeyError`에 해당하는 필드 누락. `ValueError` 세 문구와 구분한다.
    MissingField(&'static str),
    /// 확정 기준 시각이 봉 목록에 없다.
    InvalidConfirmedCutoff,
    /// 원본의 `ZeroDivisionError`에 해당하는 퇴화 기하.
    ZeroDivision,
    /// 인덱스가 봉 범위를 벗어남.
    IndexOutOfRange(&'static str),
    /// 계산 결과가 유한한 JSON 수를 벗어남. 원본의 `allow_nan=False` 직렬화 실패에
    /// 해당하며, 값을 `null`로 바꾸어 통과시키지 않는다.
    NonFiniteResult,
    /// 개정 지문 계산 실패. 유한하지 않은 결과 수가 원인이다.
    Revision(String),
}

impl Error {
    /// 호출자가 원본과 같은 방식으로 분류할 수 있는 안정된 코드.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidLevels => "invalid-levels",
            Self::SupportMustBeBelowResistance => "support-must-be-below-resistance",
            Self::UnsupportedPatternTimeframe => "unsupported-pattern-timeframe",
            Self::InvalidRow => "invalid-row",
            Self::InvalidBarOrder => "invalid-bar-order",
            Self::InvalidOhlcv => "invalid-ohlcv",
            Self::InvalidDate(_) => "invalid-date",
            Self::MissingField(_) => "missing-field",
            Self::InvalidConfirmedCutoff => "invalid-confirmed-cutoff",
            Self::ZeroDivision => "zero-division",
            Self::IndexOutOfRange(_) => "index-out-of-range",
            Self::NonFiniteResult => "non-finite-result",
            Self::Revision(_) => "revision-error",
        }
    }

    /// 누락 필드 이름. `MissingField`가 아니면 `None`.
    pub fn missing_field(&self) -> Option<&'static str> {
        match self {
            Self::MissingField(name) => Some(name),
            _ => None,
        }
    }

    /// 인덱스 오류가 발생한 함수 이름. 해당하지 않으면 `None`.
    pub fn index_context(&self) -> Option<&'static str> {
        match self {
            Self::IndexOutOfRange(context) => Some(context),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingField(name) => write!(f, "missing-field:{name}"),
            Self::InvalidDate(detail) => f.write_str(detail),
            Self::IndexOutOfRange(context) => write!(f, "index-out-of-range:{context}"),
            Self::Revision(detail) => write!(f, "revision-error:{detail}"),
            other => f.write_str(other.code()),
        }
    }
}

impl std::error::Error for Error {}
