//! 원본 CPython 예외 문구 복원.
//!
//! `chart_pattern_engine`의 오류형은 안정된 코드와 일부 세부만 남긴다. 이 모듈은
//! 원본 `pattern_math.validated`와 같은 순서로 봉을 훑어 원본이 그 자리에서 냈을
//! 예외 문구를 되살린다. 엔진이 오류를 보고한 뒤에만 호출하고, 봉 목록을 앞질러
//! 훑어 다른 오류를 앞세우지 않는다. 원본이 낼 첫 번째 예외에서 멈춘다.
//!
//! 원본은 봉마다 `row['time']`을 먼저 읽고, 일봉이면
//! `date.fromisoformat(stamp).isoformat() == stamp`와 순서를 본다. `open`·`high`·
//! `low`·`close`·`volume`은 그다음이다. 엔진이 봉·시각 오류를 보고한 시점에서
//! 앞선 봉은 엔진의 OHLCV 검사까지 통과했으므로, 여기서 OHLCV를 다시 보지 않아도
//! 원본의 첫 예외 순서가 유지된다.
//!
//! 분봉 시각 검사는 모두 안정 문구(`invalid-bar-order`)라 원문 복원 대상이 아니다.
//! 분봉에서 원문이 필요한 것은 비객체 봉의 `TypeError`뿐이다.

use chart_pattern_engine::{Error, Timeframe};
use serde_json::{Number, Value};

/// 비객체 봉을 문자열 키로 읽을 때의 CPython `TypeError` 문구.
const LIST_INDEX: &str = "list indices must be integers or slices, not str";
/// 문자열 봉을 문자열 키로 읽을 때의 CPython `TypeError` 문구.
const STRING_INDEX: &str = "string indices must be integers, not 'str'";
/// 원본 `validated`가 내는 안정 `ValueError`. 일봉 표기 검사 자리에서도 쓴다.
const INVALID_BAR_ORDER: &str = "invalid-bar-order";

/// 원본 예외 문구. 복원할 수 없으면 `None`이고 호출자가 안정 코드로 되돌린다.
///
/// `MissingField`는 필드 이름을 그대로 남기므로 `KeyError`의 `repr`만 만들면 된다.
/// `InvalidDate`의 세부는 CPython 메시지를 완전히 담지 못하므로 쓰지 않고, 원본과
/// 같은 순서로 봉을 다시 훑어 문구를 만든다. `InvalidBarOrder`는 원본도 같은 안정
/// 문구를 내는 경우가 대부분이지만, 엔진이 받아들인 ISO 주차 표기가 CPython에서
/// 연도 범위를 넘기는 경우가 있어 함께 확인한다.
///
/// 일봉에서 원본이 내는 안정 문구(`invalid-bar-order`)도 그대로 돌려준다. 엔진의
/// 일봉 표기 해석이 CPython보다 좁아, 원본이 정상 파싱 뒤 비정규로 판정하는
/// `2022-W10`·`2026010100` 같은 표기를 엔진은 날짜 오류로 본다. 이때 원본 문구는
/// `invalid-bar-order`이므로 안정 코드로 되돌리지 않고 여기서 바로잡는다.
pub(crate) fn message(error: &Error, candles: &Value, timeframe: Timeframe) -> Option<String> {
    if let Error::MissingField(field) = error {
        return Some(python_repr(field));
    }
    if !matches!(
        error,
        Error::InvalidRow | Error::InvalidDate(_) | Error::InvalidBarOrder
    ) {
        return None;
    }
    let rows = candles.as_array()?;
    if timeframe.is_intraday() {
        return match error {
            Error::InvalidRow => rows
                .iter()
                .find(|row| !row.is_object())
                .map(subscript_message),
            _ => None,
        };
    }
    daily_exception(rows)
}

/// 최상위 값이 배열이 아닐 때의 원본 `TypeError` 문구.
///
/// 원본 `validated`는 `deepcopy(candles)`를 `for row in rows`로 훑는다. 문자열은
/// 문자마다, 사전은 키마다 첨자 읽기를 시도하고, 그 밖의 값은 반복 자체가 실패한다.
/// 빈 문자열과 빈 사전은 반복할 것이 없어 원본이 **정상 결과**를 내므로 문구가 없다.
pub(crate) fn non_array_message(candles: &Value) -> Option<String> {
    match candles {
        Value::Array(_) => None,
        Value::Null => Some("'NoneType' object is not iterable".into()),
        Value::Bool(_) => Some("'bool' object is not iterable".into()),
        Value::Number(number) => Some(format!("'{}' object is not iterable", number_type(number))),
        Value::String(text) if text.is_empty() => None,
        Value::String(_) => Some(STRING_INDEX.into()),
        Value::Object(object) if object.is_empty() => None,
        Value::Object(_) => Some(STRING_INDEX.into()),
    }
}

/// 원본 일봉 루프를 그대로 훑어 첫 예외 문구를 찾는다.
///
/// 원본은 봉마다 `row['time']` → `date.fromisoformat` 표기 → 순서를 보고, 그
/// 자리에서 예외를 낸다. 안정 문구도 원본 판정이므로 그대로 돌려준다. 끝까지
/// 통과하면 `None`이다.
fn daily_exception(rows: &[Value]) -> Option<String> {
    let mut previous: Option<&str> = None;
    for row in rows {
        let Some(object) = row.as_object() else {
            return Some(subscript_message(row));
        };
        let Some(stamp) = object.get("time") else {
            return Some(python_repr("time"));
        };
        let Some(text) = stamp.as_str() else {
            // 원본은 문자열이 아닌 시각을 `invalid-bar-order`로 처리한다.
            return Some(INVALID_BAR_ORDER.into());
        };
        match parse_iso_date(text) {
            Ok((year, month, day)) => {
                if !is_canonical(year, month, day, text) {
                    // `date.fromisoformat`는 받아들이지만 표기가 비정규다.
                    return Some(INVALID_BAR_ORDER.into());
                }
            }
            Err(failure) => return Some(failure.message(text)),
        }
        if previous.is_some_and(|previous| text <= previous) {
            return Some(INVALID_BAR_ORDER.into());
        }
        previous = Some(text);
    }
    None
}

/// 봉이 객체가 아닐 때 `row['time']`이 내는 `TypeError`.
fn subscript_message(row: &Value) -> String {
    match row {
        Value::Array(_) => LIST_INDEX.into(),
        Value::String(_) => STRING_INDEX.into(),
        Value::Null => "'NoneType' object is not subscriptable".into(),
        Value::Bool(_) => "'bool' object is not subscriptable".into(),
        Value::Number(number) => {
            format!("'{}' object is not subscriptable", number_type(number))
        }
        // 호출자는 객체가 아닌 봉에서만 이 함수를 부른다.
        Value::Object(_) => STRING_INDEX.into(),
    }
}

/// JSON 숫자의 CPython 타입 이름. `preserve_order`·`arbitrary_precision`이라
/// 원문 리터럴을 보고 정수와 실수를 가른다.
fn number_type(number: &Number) -> &'static str {
    let text = number.to_string();
    if text.contains(['.', 'e', 'E']) {
        "float"
    } else {
        "int"
    }
}

/// `date.fromisoformat`가 받아들인 표기가 그대로 `isoformat()`인지.
fn is_canonical(year: i32, month: u32, day: u32, text: &str) -> bool {
    format!("{year:04}-{month:02}-{day:02}") == text
}

/// CPython `date.fromisoformat`의 예외 문구.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DateFailure {
    /// `Invalid isoformat string: <repr>`.
    InvalidIsoformat,
    /// `year must be in 1..9999, not <연도>`.
    Year(i32),
    /// `month must be in 1..12, not <월>`.
    Month(u32),
    /// `day <일> must be in range 1..<그 달의 마지막 날> for month <월> in year <연도>`.
    Day {
        day: u32,
        max: u32,
        month: u32,
        year: i32,
    },
}

impl DateFailure {
    fn message(self, text: &str) -> String {
        match self {
            Self::InvalidIsoformat => format!("Invalid isoformat string: {}", python_repr(text)),
            Self::Year(year) => format!("year must be in 1..9999, not {year}"),
            Self::Month(month) => format!("month must be in 1..12, not {month}"),
            Self::Day {
                day,
                max,
                month,
                year,
            } => format!("day {day} must be in range 1..{max} for month {month} in year {year}"),
        }
    }
}

/// CPython 3.14 `date.fromisoformat`가 받는 일곱·여덟·열 글자 표기를 그대로 해석한다.
///
/// 원본은 앞에서부터 고정 폭으로 읽고 남는 글자를 무시한다. 그래서
/// `2026010100`과 `2026W01123`도 통과한다. 폭이 모자라거나 구분자가 어긋나면
/// `Invalid isoformat string`이다. 연·월·일 범위 검사는 달력 표기에서만
/// `year` → `month` → `day` 순서이고, 주차 표기는 연도 0과 범위 밖 주차를
/// `Invalid isoformat string`으로, 그레고리력으로 바꾼 연도가 9999를 넘으면
/// 연도 문구로 처리한다.
fn parse_iso_date(text: &str) -> Result<(i32, u32, u32), DateFailure> {
    if !text.is_ascii() {
        return Err(DateFailure::InvalidIsoformat);
    }
    let bytes = text.as_bytes();
    let length = bytes.len();
    if !matches!(length, 7 | 8 | 10) {
        return Err(DateFailure::InvalidIsoformat);
    }
    let year = four_digits(bytes)?;
    let separated = bytes[4] == b'-';
    let mut position = if separated { 5 } else { 4 };
    if bytes[position] == b'W' {
        position += 1;
        let week = two_digits(bytes, position, length)?;
        position += 2;
        let mut day = 1;
        if length > position {
            if (bytes[position] == b'-') != separated {
                return Err(DateFailure::InvalidIsoformat);
            }
            if separated {
                position += 1;
            }
            if position >= length || !bytes[position].is_ascii_digit() {
                return Err(DateFailure::InvalidIsoformat);
            }
            day = u32::from(bytes[position] - b'0');
        }
        return iso_week_date(year, week, day);
    }
    let month = two_digits(bytes, position, length)?;
    position += 2;
    if position >= length {
        if separated {
            return Err(DateFailure::InvalidIsoformat);
        }
    } else if (bytes[position] == b'-') != separated {
        return Err(DateFailure::InvalidIsoformat);
    }
    if separated {
        position += 1;
    }
    let day = two_digits(bytes, position, length)?;
    calendar_date(year, month, day)
}

fn four_digits(bytes: &[u8]) -> Result<i32, DateFailure> {
    let mut value = 0i32;
    for byte in &bytes[..4] {
        if !byte.is_ascii_digit() {
            return Err(DateFailure::InvalidIsoformat);
        }
        value = value * 10 + i32::from(byte - b'0');
    }
    Ok(value)
}

fn two_digits(bytes: &[u8], position: usize, length: usize) -> Result<u32, DateFailure> {
    if position + 2 > length {
        return Err(DateFailure::InvalidIsoformat);
    }
    let high = bytes[position];
    let low = bytes[position + 1];
    if !high.is_ascii_digit() || !low.is_ascii_digit() {
        return Err(DateFailure::InvalidIsoformat);
    }
    Ok(u32::from(high - b'0') * 10 + u32::from(low - b'0'))
}

fn calendar_date(year: i32, month: u32, day: u32) -> Result<(i32, u32, u32), DateFailure> {
    if !(1..=9999).contains(&year) {
        return Err(DateFailure::Year(year));
    }
    if !(1..=12).contains(&month) {
        return Err(DateFailure::Month(month));
    }
    let max = days_in_month(year, month);
    if !(1..=max).contains(&day) {
        return Err(DateFailure::Day {
            day,
            max,
            month,
            year,
        });
    }
    Ok((year, month, day))
}

fn iso_week_date(year: i32, week: u32, day: u32) -> Result<(i32, u32, u32), DateFailure> {
    if year == 0 || !(1..=53).contains(&week) || !(1..=7).contains(&day) {
        return Err(DateFailure::InvalidIsoformat);
    }
    if week > iso_weeks_in_year(year) {
        return Err(DateFailure::InvalidIsoformat);
    }
    let (year, month, day) = iso_to_civil(year, week, day);
    if !(1..=9999).contains(&year) {
        return Err(DateFailure::Year(year));
    }
    Ok((year, month, day))
}

fn iso_weeks_in_year(year: i32) -> u32 {
    let first = days_from_civil(year, 1, 1);
    match iso_weekday(first) {
        4 => 53,
        3 if is_leap(year) => 53,
        _ => 52,
    }
}

/// ISO 주차를 그레고리력으로 바꾼다. 1월 4일은 언제나 첫 주에 든다.
fn iso_to_civil(year: i32, week: u32, day: u32) -> (i32, u32, u32) {
    let january_fourth = days_from_civil(year, 1, 4);
    let week_one_monday = january_fourth - i64::from(iso_weekday(january_fourth)) + 1;
    let ordinal = week_one_monday + (i64::from(week) - 1) * 7 + i64::from(day) - 1;
    civil_from_days(ordinal)
}

/// 1970-01-01을 0으로 하는 일수. 월요일이 1, 일요일이 7이다.
fn iso_weekday(days: i64) -> u32 {
    (days + 3).rem_euclid(7) as u32 + 1
}

/// 하워드 히넌트의 `days_from_civil`.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(if month <= 2 { year - 1 } else { year });
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = i64::from((month + 9) % 12);
    let day_of_year = (153 * month_index + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// 하워드 히넌트의 `civil_from_days`.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    (year as i32, month as u32, day as u32)
}

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// CPython `repr(str)`.
///
/// 작은따옴표가 있고 큰따옴표가 없으면 큰따옴표로 감싼다. 역슬래시와
/// `\t`·`\n`·`\r`, 인쇄할 수 없는 문자를 이스케이프한다. 인쇄 가능 판정은
/// 유니코드 범주표 없이 근사한다(아래 `is_printable` 참조).
pub(crate) fn python_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for character in text.chars() {
        if character == quote || character == '\\' {
            out.push('\\');
            out.push(character);
            continue;
        }
        match character {
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ if is_printable(character) => out.push(character),
            _ => push_escape(&mut out, character),
        }
    }
    out.push(quote);
    out
}

fn push_escape(out: &mut String, character: char) {
    use std::fmt::Write;
    let code = u32::from(character);
    if code < 0x100 {
        let _ = write!(out, "\\x{code:02x}");
    } else if code < 0x1_0000 {
        let _ = write!(out, "\\u{code:04x}");
    } else {
        let _ = write!(out, "\\U{code:08x}");
    }
}

/// CPython `str.isprintable`의 근사.
///
/// ASCII는 정확하다. 비ASCII는 인쇄 가능으로 보고, 제어 문자(`Cc`)·구분자
/// (`Zs`·`Zl`·`Zp`, 공백 제외)·자주 쓰는 서식 문자(`Cf`)만 제외한다. 유니코드
/// 범주표를 넣지 않으므로 사유 영역(`Co`)과 미할당(`Cn`) 문자는 원본과 다를 수
/// 있다. 검증 사례에는 그런 시각 표기가 없다.
fn is_printable(character: char) -> bool {
    let code = u32::from(character);
    if code < 0x7f {
        return (0x20..0x7f).contains(&code);
    }
    if code < 0xa0 {
        return false;
    }
    if matches!(
        code,
        0xa0 | 0x1680 | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000
    ) || (0x2000..=0x200a).contains(&code)
    {
        return false;
    }
    if matches!(code, 0xad | 0x61c | 0x6dd | 0x70f | 0x180e | 0xfeff) {
        return false;
    }
    !((0x0600..=0x0605).contains(&code)
        || (0x200b..=0x200f).contains(&code)
        || (0x202a..=0x202e).contains(&code)
        || (0x2060..=0x206f).contains(&code)
        || (0xfff9..=0xfffb).contains(&code)
        || (0x1d173..=0x1d17a).contains(&code)
        || (0xe0000..=0xe007f).contains(&code))
}
