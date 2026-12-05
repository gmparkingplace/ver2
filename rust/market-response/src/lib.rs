//! `scripts/serve_dashboard.py:294-312`의 `_with_meta` 요청 조립을 옮긴 라이브러리.
//!
//! 원본 함수는 네 개의 다른 단위를 조립한다.
//!
//! * `universe.market_of(symbol)[0]` — 표준 시간대
//! * `time_contract.market_session(symbol, source=payload.source)` — 세션 한 번 선택
//! * `time_contract.judgment_metadata(...)` — 루트·주봉·월봉 판정 메타
//! * `time_contract.daily_basis_meta(...)` — Toss 일봉 기준 계산
//!
//! 시장 분류·달력·판정·기준 계산은 이 crate가 다시 구현하지 않는다.
//! [`Live`]가 `chart-market-calendar`와 `chart-frame-meta`의 실제 함수를 호출하고,
//! 이 crate는 원본의 조립 규칙만 소유한다.
//!
//! 고정한 계약:
//!
//! * `payload.symbol`로 시간대를 정한다. 문자열이 아니면 원본과 같이 실패한다.
//! * 세션은 `payload.source`로 **항상 정확히 한 번** 고른다. 주·월봉도 그 세션을 재사용한다.
//! * `cache`는 `{**payload, **cache}` 얕은 병합이며 원본 키 순서를 보존한다.
//! * `tf`는 없을 때만 `"D"`이고, 주·월봉은 항상 `"W"`/`"M"`이다.
//! * `dailyBasisMeta`는 `payload`에서만 읽는다. `null`·없음 + `source == "toss"` +
//!   `tf == "D"`일 때만 계산하고, `false`·`{}` 같은 기존 값은 그대로 보존한다.
//! * `weekly`/`monthly`는 `payload`의 키 존재 여부로 판단하며 원래 위치를 유지한다.
//!
//! 부작용이 없다. 시계·환경 변수·파일·네트워크를 읽지 않으며 현재 시각은 인자다.
//! 허용 범위 밖 입력(객체가 아닌 payload·cache·weekly·monthly, 문자열이 아닌 symbol)은
//! 원본 예외와 같은 문구의 [`Error`]로 돌려준다.

#![forbid(unsafe_code)]

use std::fmt;

use chart_market_calendar::{
    judgment_metadata as calendar_judgment_metadata, market_of as calendar_market_of,
    market_session as calendar_market_session,
};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value};

/// 원본 조립 함수의 위치. fixtures와 문서가 같은 줄을 가리킨다.
pub const ORIGINAL_SOURCE: &str = "scripts/serve_dashboard.py:294-312";

/// 원본이 예외로 끝나는 경계 입력. 문구는 CPython 3.14.4의 실제 메시지와 같다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// `payload`가 매핑이 아니어서 `payload.get`이 실패한다.
    PayloadNotMapping(&'static str),
    /// `symbol`이 문자열이 아니어서 `market_of`의 `str.endswith`가 실패한다.
    SymbolNotString(&'static str),
    /// `cache`가 매핑이 아니어서 `{**payload, **cache}`가 실패한다.
    CacheNotMapping(&'static str),
    /// `payload["weekly"]`가 매핑이 아니어서 병합이 실패한다.
    WeeklyNotMapping(&'static str),
    /// `payload["monthly"]`가 매핑이 아니어서 병합이 실패한다.
    MonthlyNotMapping(&'static str),
}

impl Error {
    /// 원본 예외를 `"<클래스>: <메시지>"` 한 줄로 적은 값. fixture와 바이트 비교한다.
    pub fn python_message(&self) -> String {
        match self {
            Error::PayloadNotMapping(kind) => {
                format!("AttributeError: '{kind}' object has no attribute 'get'")
            }
            Error::SymbolNotString(kind) => {
                format!("AttributeError: '{kind}' object has no attribute 'endswith'")
            }
            Error::CacheNotMapping(kind)
            | Error::WeeklyNotMapping(kind)
            | Error::MonthlyNotMapping(kind) => {
                format!("TypeError: '{kind}' object is not a mapping")
            }
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.python_message())
    }
}

impl std::error::Error for Error {}

/// 조립이 호출하는 네 단위. [`Live`]가 제품 구현이고, 시험은 기록된 결과를 재생한다.
///
/// 인자는 원본 호출과 같은 JSON 값으로 넘긴다. 예를 들어 `tf`는 없을 때만 `"D"`로
/// 바뀌고 `null`은 그대로 전달되며, `source`도 문자열 변환 없이 넘긴다.
pub trait Deps {
    /// `market_of(code)[0]`. 시간대만 쓴다.
    fn market_of(&self, code: &str) -> String;
    /// `market_session(code, source=source)`. 조립은 인스턴스마다 한 번만 부른다.
    fn market_session(&self, code: &str, source: Option<&Value>) -> Value;
    /// `judgment_metadata(out, code, tz, tf, session=session)`.
    fn judgment_metadata(
        &self,
        out: &Value,
        code: &str,
        tz: &str,
        tf: &Value,
        session: Option<&Value>,
    ) -> Map<String, Value>;
    /// `daily_basis_meta(code, tz, candles, factors, actions, session, source)`.
    #[allow(clippy::too_many_arguments)]
    fn daily_basis_meta(
        &self,
        code: &str,
        tz: &str,
        candles: &Value,
        factors: Option<&Value>,
        actions: Option<&Value>,
        session: Option<&Value>,
        source: &str,
    ) -> Value;
}

/// 원본과 같은 조립을 수행한다. 호출 순서와 인자도 원본과 같다.
///
/// `cache`가 매핑이 아닌 경우 원본은 세션을 고른 뒤 병합에서 실패하므로, 이 함수도
/// 세션 호출 다음에 `cache`를 검사한다.
pub fn with_meta_with<D: Deps + ?Sized>(
    deps: &D,
    payload: &Value,
    cache: &Value,
) -> Result<Value, Error> {
    let payload = payload
        .as_object()
        .ok_or_else(|| Error::PayloadNotMapping(python_type_name(payload)))?;

    let symbol = match payload.get("symbol") {
        None => "",
        Some(Value::String(text)) => text.as_str(),
        Some(other) => return Err(Error::SymbolNotString(python_type_name(other))),
    };

    let tz = deps.market_of(symbol);
    let source = payload.get("source");
    let session = deps.market_session(symbol, source);

    let cache = cache
        .as_object()
        .ok_or_else(|| Error::CacheNotMapping(python_type_name(cache)))?;

    // `payload.get("tf", "D")`: 키가 없을 때만 기본값을 만들고 null은 그대로 넘긴다.
    let default_tf = Value::String("D".to_owned());
    let tf = payload.get("tf").unwrap_or(&default_tf);
    let merged = merge(payload, cache);
    let mut result = deps.judgment_metadata(&merged, symbol, &tz, tf, Some(&session));

    // `dailyBasisMeta`는 병합 결과가 아니라 원래 payload에서 읽는다.
    let basis = match payload.get("dailyBasisMeta") {
        None | Some(Value::Null) => {
            if payload.get("source").and_then(Value::as_str) == Some("toss")
                && tf.as_str() == Some("D")
            {
                // 원본은 키가 없을 때 빈 목록을 넘긴다. null과 같은 결과지만 인자가 다르다.
                let empty = Value::Array(Vec::new());
                let candles = payload.get("candles").unwrap_or(&empty);
                Some(deps.daily_basis_meta(
                    symbol,
                    &tz,
                    candles,
                    None,
                    None,
                    Some(&session),
                    "toss",
                ))
            } else {
                None
            }
        }
        Some(existing) => Some(existing.clone()),
    };
    if let Some(basis) = basis {
        result.insert("dailyBasisMeta".to_owned(), basis);
    }

    if let Some(weekly) = payload.get("weekly") {
        let weekly = weekly
            .as_object()
            .ok_or_else(|| Error::WeeklyNotMapping(python_type_name(weekly)))?;
        let frame = Value::Object(deps.judgment_metadata(
            &merge(weekly, cache),
            symbol,
            &tz,
            &Value::String("W".to_owned()),
            Some(&session),
        ));
        result.insert("weekly".to_owned(), frame);
    }
    if let Some(monthly) = payload.get("monthly") {
        let monthly = monthly
            .as_object()
            .ok_or_else(|| Error::MonthlyNotMapping(python_type_name(monthly)))?;
        let frame = Value::Object(deps.judgment_metadata(
            &merge(monthly, cache),
            symbol,
            &tz,
            &Value::String("M".to_owned()),
            Some(&session),
        ));
        result.insert("monthly".to_owned(), frame);
    }

    Ok(Value::Object(result))
}

/// 제품 호출. [`Live`]로 실제 달력·판정·기준 함수를 부른다.
pub fn with_meta(payload: &Value, cache: &Value, now: DateTime<Utc>) -> Result<Value, Error> {
    with_meta_with(&Live::new(now), payload, cache)
}

/// `chart-market-calendar`와 `chart-frame-meta`를 직접 호출하는 제품 구현.
#[derive(Debug, Clone, Copy)]
pub struct Live {
    now: DateTime<Utc>,
}

impl Live {
    pub fn new(now: DateTime<Utc>) -> Self {
        Self { now }
    }
}

impl Deps for Live {
    fn market_of(&self, code: &str) -> String {
        calendar_market_of(code).timezone().to_owned()
    }

    fn market_session(&self, code: &str, source: Option<&Value>) -> Value {
        calendar_market_session(code, self.now, source_text(source)).to_json()
    }

    fn judgment_metadata(
        &self,
        out: &Value,
        code: &str,
        tz: &str,
        tf: &Value,
        session: Option<&Value>,
    ) -> Map<String, Value> {
        // `out`은 항상 병합된 객체이므로 결과도 객체다. 계약 밖 구현을 위해 기본값을 둔다.
        calendar_judgment_metadata(out, code, tz, timeframe_text(tf), self.now, session)
            .as_object()
            .cloned()
            .unwrap_or_default()
    }

    fn daily_basis_meta(
        &self,
        code: &str,
        tz: &str,
        candles: &Value,
        factors: Option<&Value>,
        actions: Option<&Value>,
        session: Option<&Value>,
        source: &str,
    ) -> Value {
        chart_frame_meta::daily_basis_meta(
            code,
            tz,
            Some(candles),
            factors,
            actions,
            session,
            Some(source),
        )
    }
}

/// `{**payload, **cache}`: 기존 키는 자리를 지키고 새 키만 뒤에 붙는다.
fn merge(base: &Map<String, Value>, cache: &Map<String, Value>) -> Value {
    let mut merged = base.clone();
    for (key, value) in cache {
        merged.insert(key.clone(), value.clone());
    }
    Value::Object(merged)
}

/// 문자열이 아닌 JSON 값의 CPython 타입 이름. 예외 문구를 그대로 만들기 위한 것뿐이다.
fn python_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(number) => {
            if number.is_i64() || number.is_u64() {
                "int"
            } else {
                "float"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// 원본 `_calendar_source`는 문자열이 아닌 source를 거부하고 unknown 세션을 만든다.
/// 달력 crate는 그 경우를 `Err`로 표현하므로 빈 라벨을 넘긴다.
fn source_text(source: Option<&Value>) -> Option<&str> {
    match source {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text),
        Some(_) => Some(""),
    }
}

/// `judgment_metadata`는 `tf`를 문자열로 받는다. 원본은 문자열이 아닌 값을
/// W/M/분봉 검사에서 모두 거짓으로 보아 일봉으로 처리하므로 `"D"`와 같다.
fn timeframe_text(tf: &Value) -> &str {
    tf.as_str().unwrap_or("D")
}
