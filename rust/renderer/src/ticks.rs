//! 축 눈금 계산: y축 가격 눈금(1·2·5 배수)과 x축 시간 라벨 선택.
//!
//! **원본 대조 불가 표시**: lightweight-charts의 축 눈금·라벨 선택 규칙은
//! 공개 API로 기록할 수 없다. 아래 규칙은 렌더러 자체 결정이며, 검증은 결정성과
//! 기하 관계(정렬·간격·경계·0폭 범위·큰/작은 가격)로 한다.

use crate::frame::{Candle, TimeValue};
use crate::geom::{price_to_y, Plot, Viewport};

pub const MAX_PRICE_TICKS: usize = 64;
pub const MAX_TIME_LABELS: usize = 32;
/// 시간 라벨 사이 최소 여백(px).
pub const TIME_LABEL_GAP: f64 = 12.0;

/// y축 한 눈금.
#[derive(Clone, Debug, PartialEq)]
pub struct PriceTick {
    pub value: f64,
    pub y: f64,
    pub label: String,
}

/// x축 시간 라벨.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeLabel {
    pub index: usize,
    pub x: f64,
    pub text: String,
}

/// 1·2·5 배수로 반올림한 눈금 간격.
pub fn nice_step(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    let magnitude = 10f64.powf(raw.log10().floor());
    if !magnitude.is_finite() || magnitude <= 0.0 {
        // 비정상 범위(subnormal·overflow)에서는 원래 간격을 그대로 쓴다.
        return raw;
    }
    let normalized = raw / magnitude;
    // 0.02/3처럼 나눗셈 오차로 2.0000000000000018이 되는 경계는 2배수로 본다.
    const BOUNDARY_EPSILON: f64 = 1e-9;
    let nice = if normalized <= 1.0 + BOUNDARY_EPSILON {
        1.0
    } else if normalized <= 2.0 + BOUNDARY_EPSILON {
        2.0
    } else if normalized <= 5.0 + BOUNDARY_EPSILON {
        5.0
    } else {
        10.0
    };
    let step = nice * magnitude;
    if step.is_finite() && step > 0.0 {
        step
    } else {
        raw
    }
}

/// 가격 범위를 [`MAX_PRICE_TICKS`] 이하의 눈금 값으로 나눈다.
/// 0폭이거나 비유한 범위는 결정적으로 넓힌 뒤 계산한다.
pub fn price_tick_values(min: f64, max: f64, target: usize) -> Vec<f64> {
    let (low, high) = widen_for_ticks(min, max);
    let span = high - low;
    if !span.is_finite() || span <= 0.0 {
        return Vec::new();
    }
    let target = target.clamp(2, 10);
    let mut step = nice_step(span / target as f64);
    if !step.is_finite() || step <= 0.0 {
        step = span;
    }
    let mut first = (low / step).ceil() * step;
    if !first.is_finite() {
        first = low;
    }
    let tolerance = step.abs() * 1e-9;
    let mut ticks = Vec::new();
    let mut previous: Option<f64> = None;
    for k in 0..MAX_PRICE_TICKS {
        let value = first + k as f64 * step;
        if !value.is_finite() {
            break;
        }
        if value > high + tolerance {
            break;
        }
        if value < low - tolerance {
            continue;
        }
        if previous.is_some_and(|last| (value - last).abs() <= tolerance) {
            continue;
        }
        previous = Some(value);
        ticks.push(value);
    }
    ticks
}

fn widen_for_ticks(min: f64, max: f64) -> (f64, f64) {
    if !min.is_finite() && !max.is_finite() {
        return (0.0, 1.0);
    }
    let (mut low, mut high) = if min.is_finite() && max.is_finite() {
        (min, max)
    } else if min.is_finite() {
        (min, min)
    } else {
        (max, max)
    };
    if high < low {
        std::mem::swap(&mut low, &mut high);
    }
    if high == low {
        let span = if low == 0.0 {
            1.0
        } else {
            let relative = low.abs() * 0.02;
            if relative.is_finite() && relative > 0.0 {
                relative
            } else {
                1.0
            }
        };
        low -= span;
        high += span;
        if low.is_nan() || high.is_nan() || low >= high {
            low -= 1.0;
            high += 1.0;
        }
    }
    (low, high)
}

/// 눈금 간격에 맞는 소수 자릿수.
pub fn price_decimals(step: f64) -> i32 {
    if !step.is_finite() || step <= 0.0 {
        return 2;
    }
    let log = step.log10();
    if log >= 0.0 {
        0
    } else {
        ((-log).ceil() as i32).min(8)
    }
}

/// 가격 눈금 문자열. 아주 큰/작은 값은 지수 표기로 고정한다.
pub fn format_price(value: f64, step: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    if !value.is_finite() {
        return "null".to_owned();
    }
    if value.abs() >= 1e9 || (value != 0.0 && value.abs() < 1e-6) {
        return format!("{value:.3e}");
    }
    let decimals = price_decimals(step).clamp(0, 8) as usize;
    format!("{value:.decimals$}")
}

pub fn price_ticks(plot: Plot, min: f64, max: f64, target: usize) -> Vec<PriceTick> {
    let values = price_tick_values(min, max, target);
    let step = if values.len() >= 2 {
        values[1] - values[0]
    } else {
        (max - min) / 5.0
    };
    values
        .into_iter()
        .map(|value| PriceTick {
            value,
            y: price_to_y(plot, min, max, value),
            label: format_price(value, step),
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CivilDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub has_time: bool,
}

/// epoch 일수(1970-01-01 = 0)를 달력 날짜로 바꾼다(Howard Hinnant 알고리즘).
pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year as i32, month as u32, day as u32)
}

fn parse_digits(text: &[u8], start: usize, len: usize) -> Option<u32> {
    let mut value = 0u32;
    for offset in 0..len {
        let byte = *text.get(start + offset)?;
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + (byte - b'0') as u32;
    }
    Some(value)
}

/// 봉 시각을 달력 값으로 읽는다. 읽을 수 없으면 `None`(조용히 대체하지 않는다).
pub fn parse_time_value(time: &TimeValue) -> Option<CivilDate> {
    match time {
        TimeValue::Text(text) => parse_civil_text(text),
        TimeValue::Number(seconds) => {
            if !seconds.is_finite() {
                return None;
            }
            let days = (seconds / 86_400.0).floor();
            if !days.is_finite() || days.abs() > 100_000_000.0 {
                return None;
            }
            let remainder = seconds - days * 86_400.0;
            let (year, month, day) = civil_from_days(days as i64);
            let hour = (remainder / 3_600.0).floor().clamp(0.0, 23.0) as u32;
            let minute = ((remainder % 3_600.0) / 60.0).floor().clamp(0.0, 59.0) as u32;
            Some(CivilDate {
                year,
                month,
                day,
                hour,
                minute,
                has_time: remainder > 0.5,
            })
        }
        TimeValue::Other(_) => None,
    }
}

fn parse_civil_text(text: &str) -> Option<CivilDate> {
    let bytes = text.trim().as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    if !matches!(bytes[4], b'-' | b'/') || bytes.get(7) != Some(&bytes[4]) {
        return None;
    }
    let year = parse_digits(bytes, 0, 4)? as i32;
    let month = parse_digits(bytes, 5, 2)?;
    let day = parse_digits(bytes, 8, 2)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut has_time = false;
    let mut hour = 0;
    let mut minute = 0;
    if bytes.len() >= 16 && matches!(bytes[10], b'T' | b' ') && bytes[13] == b':' {
        let parsed_hour = parse_digits(bytes, 11, 2)?;
        let parsed_minute = parse_digits(bytes, 14, 2)?;
        if parsed_hour > 23 || parsed_minute > 59 {
            return None;
        }
        hour = parsed_hour;
        minute = parsed_minute;
        has_time = true;
    }
    Some(CivilDate {
        year,
        month,
        day,
        hour,
        minute,
        has_time,
    })
}

/// 보이는 구간의 시간 폭(일). 읽을 수 없는 시각이 있으면 `None`.
pub fn span_days(first: Option<&TimeValue>, last: Option<&TimeValue>) -> Option<f64> {
    let first = parse_time_value(first?)?;
    let last = parse_time_value(last?)?;
    let first_seconds = days_from_civil(first.year, first.month, first.day) as f64 * 86_400.0
        + first.hour as f64 * 3_600.0
        + first.minute as f64 * 60.0;
    let last_seconds = days_from_civil(last.year, last.month, last.day) as f64 * 86_400.0
        + last.hour as f64 * 3_600.0
        + last.minute as f64 * 60.0;
    let span = (last_seconds - first_seconds) / 86_400.0;
    span.is_finite().then_some(span.abs())
}

const fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year } as i64;
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = if month > 2 { month - 3 } else { month + 9 } as i64;
    let day_of_year = (153 * month + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// x축 라벨 문자열. 달력으로 읽히면 구간 폭에 따라 형식을 고르고, 아니면 원문을
/// 짧게 보인다(한글·이모지 라벨도 결정적으로 자른다).
pub fn format_time_label(time: &TimeValue, span_days: Option<f64>) -> String {
    match parse_time_value(time) {
        Some(date) => {
            let span = span_days.unwrap_or(0.0);
            if date.has_time {
                format!(
                    "{:02}.{:02} {:02}:{:02}",
                    date.month, date.day, date.hour, date.minute
                )
            } else if span >= 400.0 {
                format!("{:04}.{:02}", date.year, date.month)
            } else {
                format!("{:02}.{:02}", date.month, date.day)
            }
        }
        None => {
            let text = time.display();
            let mut shortened: String = text.chars().take(16).collect();
            if shortened.is_empty() {
                shortened = "?".to_owned();
            }
            shortened
        }
    }
}

/// 화면에 들어가고 서로 겹치지 않는 시간 라벨을 고른다. 오른쪽(최신)에서
/// 왼쪽으로 훑으며 라벨 폭의 절반 + 여백을 확보한 지점만 남긴다.
pub fn time_labels<M>(viewport: &Viewport, candles: &[Candle], measure: M) -> Vec<TimeLabel>
where
    M: Fn(&str) -> f64,
{
    let Some((first, last)) = viewport.visible_indices() else {
        return Vec::new();
    };
    let first_time = candles.get(first).and_then(|candle| candle.time.as_ref());
    let last_time = candles.get(last).and_then(|candle| candle.time.as_ref());
    let span = span_days(first_time, last_time);
    let mut chosen: Vec<(usize, f64, String, f64)> = Vec::new();
    for index in (first..=last).rev() {
        if chosen.len() >= MAX_TIME_LABELS {
            break;
        }
        let Some(time) = candles.get(index).and_then(|candle| candle.time.as_ref()) else {
            continue;
        };
        let text = format_time_label(time, span);
        let width = {
            let measured = measure(&text);
            if measured.is_finite() {
                measured.max(1.0)
            } else {
                1.0
            }
        };
        let x = viewport.x_for_index(index as f64);
        if !x.is_finite() {
            continue;
        }
        if x - width / 2.0 < viewport.plot.left + 2.0 || x + width / 2.0 > viewport.plot.right - 2.0
        {
            continue;
        }
        if let Some((_, previous_x, _, previous_width)) = chosen.last() {
            if previous_x - x < previous_width / 2.0 + width / 2.0 + TIME_LABEL_GAP {
                continue;
            }
        }
        chosen.push((index, x, text, width));
    }
    chosen.reverse();
    chosen
        .into_iter()
        .map(|(index, x, text, _)| TimeLabel { index, x, text })
        .collect()
}
