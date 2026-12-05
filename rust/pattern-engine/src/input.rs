//! 봉 입력·주기·시각 검증. 원본 `pattern_math.validated`의 순서와 문구를 보존한다.
use crate::error::Error;
use chart_market_universe::is_coin;
use chrono::{DateTime, Datelike, NaiveDate};
use serde_json::{Number, Value};

/// 차트 주기. 원본 `intraday_timeframes`가 받는 일봉·분봉·시간봉 전체.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Timeframe {
    D,
    M5,
    M15,
    M30,
    H1,
    H2,
    H4,
}

impl Timeframe {
    pub const ALL: [Self; 7] = [
        Self::D,
        Self::M5,
        Self::M15,
        Self::M30,
        Self::H1,
        Self::H2,
        Self::H4,
    ];

    /// 원본과 같은 대소문자 구분 문자열만 받는다.
    pub fn parse(value: &str) -> Result<Self, Error> {
        match value {
            "D" => Ok(Self::D),
            "M5" => Ok(Self::M5),
            "M15" => Ok(Self::M15),
            "M30" => Ok(Self::M30),
            "H1" => Ok(Self::H1),
            "H2" => Ok(Self::H2),
            "H4" => Ok(Self::H4),
            _ => Err(Error::UnsupportedPatternTimeframe),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::D => "D",
            Self::M5 => "M5",
            Self::M15 => "M15",
            Self::M30 => "M30",
            Self::H1 => "H1",
            Self::H2 => "H2",
            Self::H4 => "H4",
        }
    }

    pub fn is_intraday(self) -> bool {
        self != Self::D
    }

    /// 분 단위. 일봉은 `None`이다.
    pub fn minutes(self) -> Option<i64> {
        match self {
            Self::D => None,
            Self::M5 => Some(5),
            Self::M15 => Some(15),
            Self::M30 => Some(30),
            Self::H1 => Some(60),
            Self::H2 => Some(120),
            Self::H4 => Some(240),
        }
    }

    /// 초 단위. 일봉은 `None`이다.
    pub fn seconds(self) -> Option<i64> {
        self.minutes().map(|minutes| minutes * 60)
    }
}

/// 원본이 허용하는 두 시각 표현. 일봉은 정규 ISO 문자열, 분봉은 양의 정수 초.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BarTime {
    Daily(NaiveDate),
    Intraday(i64),
}

impl BarTime {
    pub fn to_value(self) -> Value {
        match self {
            Self::Daily(date) => Value::String(date.format("%Y-%m-%d").to_string()),
            Self::Intraday(stamp) => Value::Number(Number::from(stamp)),
        }
    }

    pub fn as_daily(self) -> Option<NaiveDate> {
        match self {
            Self::Daily(date) => Some(date),
            Self::Intraday(_) => None,
        }
    }

    pub fn as_intraday(self) -> Option<i64> {
        match self {
            Self::Intraday(stamp) => Some(stamp),
            Self::Daily(_) => None,
        }
    }
}

/// 수평선 방향. 상승선은 위, 하락선은 아래를 본다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

impl Direction {
    pub fn sign(self) -> f64 {
        match self {
            Self::Up => 1.0,
            Self::Down => -1.0,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

/// 원본 봉 하나. 가격·거래량의 JSON 숫자 원문을 보존해 결과의 정수/실수 표기를 유지한다.
#[derive(Clone, Debug, PartialEq)]
pub struct Candle {
    pub time: BarTime,
    pub open: Number,
    pub high: Number,
    pub low: Number,
    pub close: Number,
    pub volume: Number,
    pub missing_bars_before: Option<i64>,
}

impl Candle {
    /// 유한한 f64로 봉을 만든다. 시각·주기 검사는 `analyze`가 다시 한다.
    pub fn new(
        time: BarTime,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
    ) -> Result<Self, Error> {
        let number = |value: f64| Number::from_f64(value).ok_or(Error::InvalidOhlcv);
        Self::from_numbers(
            time,
            number(open)?,
            number(high)?,
            number(low)?,
            number(close)?,
            number(volume)?,
        )
    }

    /// JSON 숫자 원문을 유지한 채 봉을 만든다.
    pub fn from_numbers(
        time: BarTime,
        open: Number,
        high: Number,
        low: Number,
        close: Number,
        volume: Number,
    ) -> Result<Self, Error> {
        let candle = Self {
            time,
            open,
            high,
            low,
            close,
            volume,
            missing_bars_before: None,
        };
        validate_numbers(&candle)?;
        Ok(candle)
    }

    pub fn with_missing_bars_before(mut self, missing: Option<i64>) -> Self {
        self.missing_bars_before = missing;
        self
    }

    pub fn open_f64(&self) -> f64 {
        self.open.as_f64().unwrap_or(f64::NAN)
    }

    pub fn high_f64(&self) -> f64 {
        self.high.as_f64().unwrap_or(f64::NAN)
    }

    pub fn low_f64(&self) -> f64 {
        self.low.as_f64().unwrap_or(f64::NAN)
    }

    pub fn close_f64(&self) -> f64 {
        self.close.as_f64().unwrap_or(f64::NAN)
    }

    pub fn volume_f64(&self) -> f64 {
        self.volume.as_f64().unwrap_or(f64::NAN)
    }
}

/// 정규 일봉 문자열만 허용한다. `date.fromisoformat(s).isoformat()==s`와 같다.
pub fn parse_daily_stamp(value: &str) -> Option<NaiveDate> {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return None;
    }
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
    if !(1..=9999).contains(&date.year()) {
        return None;
    }
    (date.format("%Y-%m-%d").to_string() == value).then_some(date)
}

/// 원본 `pattern_math.validated`와 같은 전체 봉 검증.
pub fn validate_candles(
    candles: &[Candle],
    confirmed_through: Option<BarTime>,
    timeframe: Timeframe,
    symbol: &str,
) -> Result<(), Error> {
    let stock_intraday = timeframe.is_intraday() && !is_coin(symbol);
    let mut previous = None;
    for candle in candles {
        validate_time(candle, timeframe, stock_intraday)?;
        if let Some(previous) = previous {
            if candle.time <= previous {
                return Err(Error::InvalidBarOrder);
            }
        }
        validate_numbers(candle)?;
        previous = Some(candle.time);
    }
    if let Some(cutoff) = confirmed_through {
        if !candles.iter().any(|candle| candle.time == cutoff) {
            return Err(Error::InvalidConfirmedCutoff);
        }
    }
    Ok(())
}

/// JSON 봉 목록을 원본 검사 순서대로 해석한다.
pub fn decode_candles(
    candles: &[Value],
    timeframe: Timeframe,
    symbol: &str,
) -> Result<Vec<Candle>, Error> {
    let stock_intraday = timeframe.is_intraday() && !is_coin(symbol);
    let mut output = Vec::with_capacity(candles.len());
    let mut previous = None;
    for row in candles {
        let object = row.as_object().ok_or(Error::InvalidRow)?;
        let stamp = object.get("time").ok_or(Error::MissingField("time"))?;
        let time = decode_time(stamp, timeframe)?;
        let missing = if stock_intraday {
            match object.get("missingBarsBefore") {
                Some(value) => Some(
                    value
                        .as_i64()
                        .filter(|value| *value >= 0)
                        .ok_or(Error::InvalidBarOrder)?,
                ),
                None => return Err(Error::InvalidBarOrder),
            }
        } else {
            None
        };
        if !time_valid(time, timeframe, stock_intraday, missing) {
            return Err(Error::InvalidBarOrder);
        }
        if let Some(previous) = previous {
            if time <= previous {
                return Err(Error::InvalidBarOrder);
            }
        }
        let candle = Candle {
            time,
            open: decode_number(object, "open")?,
            high: decode_number(object, "high")?,
            low: decode_number(object, "low")?,
            close: decode_number(object, "close")?,
            volume: decode_number(object, "volume")?,
            missing_bars_before: missing,
        };
        validate_numbers(&candle)?;
        previous = Some(time);
        output.push(candle);
    }
    Ok(output)
}

/// `confirmed_through`를 주기에 맞는 시각으로 해석한다. 원본은 값의 타입이 아니라
/// 봉 목록과의 동등성만 확인하므로, 분봉의 정수값 실수 표기도 받아들인다.
pub fn decode_confirmed(
    value: Option<&Value>,
    timeframe: Timeframe,
) -> Result<Option<BarTime>, Error> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    match timeframe {
        Timeframe::D => value
            .as_str()
            .and_then(parse_daily_stamp)
            .map(BarTime::Daily)
            .map(Some)
            .ok_or(Error::InvalidConfirmedCutoff),
        _ => {
            let stamp = match value {
                Value::Number(number) => {
                    if let Some(stamp) = number.as_i64() {
                        stamp
                    } else {
                        let value = number.as_f64().ok_or(Error::InvalidConfirmedCutoff)?;
                        if !value.is_finite()
                            || value.fract() != 0.0
                            || value < i64::MIN as f64
                            || value > i64::MAX as f64
                        {
                            return Err(Error::InvalidConfirmedCutoff);
                        }
                        value as i64
                    }
                }
                // Python의 `True == 1` 동등성과 맞춘다.
                Value::Bool(true) => 1,
                Value::Bool(false) => 0,
                _ => return Err(Error::InvalidConfirmedCutoff),
            };
            Ok(Some(BarTime::Intraday(stamp)))
        }
    }
}

fn decode_time(value: &Value, timeframe: Timeframe) -> Result<BarTime, Error> {
    match timeframe {
        Timeframe::D => {
            let text = value.as_str().ok_or(Error::InvalidBarOrder)?;
            decode_daily_stamp(text).map(BarTime::Daily)
        }
        _ => {
            let stamp = value.as_i64().ok_or(Error::InvalidBarOrder)?;
            Ok(BarTime::Intraday(stamp))
        }
    }
}

/// 원본 `date.fromisoformat`가 받아들이는 표기 중 정규 표기만 유효하다.
/// 파싱 자체가 실패하면 원본은 `invalid-bar-order`가 아닌 CPython 메시지의
/// `ValueError`를 올리므로 그 구분을 유지한다.
fn decode_daily_stamp(value: &str) -> Result<NaiveDate, Error> {
    let date = python_date(value)
        .map_err(|_| Error::InvalidDate(format!("Invalid isoformat string: '{value}'")))?;
    if date.format("%Y-%m-%d").to_string() == value {
        Ok(date)
    } else {
        Err(Error::InvalidBarOrder)
    }
}

/// Python 3.11+ `date.fromisoformat`가 받는 세 가지 계열(정규·압축·ISO 주차)을
/// 근사한다. 정규 표기 여부는 호출자가 따로 비교한다.
fn python_date(value: &str) -> Result<NaiveDate, ()> {
    let bytes = value.as_bytes();
    if bytes.len() == 10 && bytes[4] == b'-' && bytes[7] == b'-' {
        let year = number(&bytes[0..4])?;
        let month = number(&bytes[5..7])?;
        let day = number(&bytes[8..10])?;
        if year == 0 {
            return Err(());
        }
        return NaiveDate::from_ymd_opt(year as i32, month, day).ok_or(());
    }
    if bytes.len() == 8 && bytes.iter().all(u8::is_ascii_digit) {
        let year = number(&bytes[0..4])?;
        let month = number(&bytes[4..6])?;
        let day = number(&bytes[6..8])?;
        if year == 0 {
            return Err(());
        }
        return NaiveDate::from_ymd_opt(year as i32, month, day).ok_or(());
    }
    let (year, week, day) =
        if bytes.len() == 10 && bytes[4] == b'-' && bytes[5] == b'W' && bytes[8] == b'-' {
            (
                number(&bytes[0..4])?,
                number(&bytes[6..8])?,
                weekday(bytes[9])?,
            )
        } else if bytes.len() == 8 && bytes[4] == b'W' {
            (
                number(&bytes[0..4])?,
                number(&bytes[5..7])?,
                weekday(bytes[7])?,
            )
        } else {
            return Err(());
        };
    if year == 0 {
        return Err(());
    }
    NaiveDate::from_isoywd_opt(year as i32, week, day).ok_or(())
}

fn number(bytes: &[u8]) -> Result<u32, ()> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(());
    }
    bytes
        .iter()
        .try_fold(0u32, |value, byte| {
            value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))
        })
        .ok_or(())
}

fn weekday(value: u8) -> Result<chrono::Weekday, ()> {
    use chrono::Weekday;
    match value {
        b'1' => Ok(Weekday::Mon),
        b'2' => Ok(Weekday::Tue),
        b'3' => Ok(Weekday::Wed),
        b'4' => Ok(Weekday::Thu),
        b'5' => Ok(Weekday::Fri),
        b'6' => Ok(Weekday::Sat),
        b'7' => Ok(Weekday::Sun),
        _ => Err(()),
    }
}

fn decode_number(
    object: &serde_json::Map<String, Value>,
    key: &'static str,
) -> Result<Number, Error> {
    match object.get(key) {
        None => Err(Error::MissingField(key)),
        Some(Value::Number(number)) => Ok(number.clone()),
        Some(_) => Err(Error::InvalidOhlcv),
    }
}

fn validate_time(candle: &Candle, timeframe: Timeframe, stock_intraday: bool) -> Result<(), Error> {
    if !time_valid(
        candle.time,
        timeframe,
        stock_intraday,
        candle.missing_bars_before,
    ) {
        return Err(Error::InvalidBarOrder);
    }
    Ok(())
}

fn time_valid(
    time: BarTime,
    timeframe: Timeframe,
    stock_intraday: bool,
    missing: Option<i64>,
) -> bool {
    if timeframe.is_intraday() {
        let BarTime::Intraday(stamp) = time else {
            return false;
        };
        if stamp <= 0 {
            return false;
        }
        let divisor = if stock_intraday {
            60
        } else {
            match timeframe.seconds() {
                Some(seconds) => seconds,
                None => return false,
            }
        };
        if stamp % divisor != 0 {
            return false;
        }
        if stock_intraday && !matches!(missing, Some(value) if value >= 0) {
            return false;
        }
        match DateTime::from_timestamp(stamp, 0) {
            Some(stamp) => (1..=9999).contains(&stamp.year()),
            None => false,
        }
    } else {
        let BarTime::Daily(date) = time else {
            return false;
        };
        (1..=9999).contains(&date.year())
    }
}

fn validate_numbers(candle: &Candle) -> Result<(), Error> {
    let open = candle.open.as_f64().ok_or(Error::InvalidOhlcv)?;
    let high = candle.high.as_f64().ok_or(Error::InvalidOhlcv)?;
    let low = candle.low.as_f64().ok_or(Error::InvalidOhlcv)?;
    let close = candle.close.as_f64().ok_or(Error::InvalidOhlcv)?;
    let volume = candle.volume.as_f64().ok_or(Error::InvalidOhlcv)?;
    if ![open, high, low, close, volume]
        .into_iter()
        .all(f64::is_finite)
    {
        return Err(Error::InvalidOhlcv);
    }
    if open.min(high).min(low).min(close) <= 0.0 || volume < 0.0 {
        return Err(Error::InvalidOhlcv);
    }
    if high < open.max(low).max(close) || low > open.min(high).min(close) {
        return Err(Error::InvalidOhlcv);
    }
    Ok(())
}
