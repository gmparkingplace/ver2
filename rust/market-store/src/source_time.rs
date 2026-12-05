//! 원천 자료의 시간대 필수 ISO 시각. 조회 시각이나 호스트 시간대로 대체하지 않는다.
use super::{Result, StoreError};
use chrono::{Datelike, NaiveDate, Weekday};
fn invalid() -> StoreError {
    StoreError::InvalidInput("source-time-invalid")
}
fn digits(b: &[u8]) -> Option<u32> {
    b.iter().try_fold(0, |n, c| {
        c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0'))
    })
}
/// 원본 date.fromisoformat의 달력일·ISO 주차일. 임의의 한 자리 월·일은 거부한다.
pub(crate) fn date(s: &str) -> Option<NaiveDate> {
    let b = s.as_bytes();
    let year = digits(b.get(..4)?)? as i32;
    if year == 0 {
        return None;
    }
    let d = match b.get(4..)? {
        [b'-', m1, m2, b'-', d1, d2] | [m1, m2, d1, d2] if m1.is_ascii_digit() => {
            NaiveDate::from_ymd_opt(year, digits(&[*m1, *m2])?, digits(&[*d1, *d2])?)
        }
        rest => {
            let (w1, w2, day) = match rest {
                [b'-', b'W', x, y] | [b'W', x, y] => (*x, *y, b'1'),
                [b'-', b'W', x, y, b'-', d] | [b'W', x, y, d] => (*x, *y, *d),
                _ => return None,
            };
            let day = match day {
                b'1' => Weekday::Mon,
                b'2' => Weekday::Tue,
                b'3' => Weekday::Wed,
                b'4' => Weekday::Thu,
                b'5' => Weekday::Fri,
                b'6' => Weekday::Sat,
                b'7' => Weekday::Sun,
                _ => return None,
            };
            NaiveDate::from_isoywd_opt(year, digits(&[w1, w2])?, day)
        }
    }?;
    (1..=9999).contains(&d.year()).then_some(d)
}
fn date_length(b: &[u8]) -> Option<usize> {
    Some(match b.get(4..)? {
        [b'-', b'W', ..] => {
            if b.get(8) == Some(&b'-') && !b.get(10).is_some_and(u8::is_ascii_digit) {
                10
            } else {
                8
            }
        }
        [b'-', ..] => 10,
        [b'W', ..] => {
            let k = 7 + b
                .get(7..)?
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            if k < 9 {
                k
            } else if k.is_multiple_of(2) {
                7
            } else {
                8
            }
        }
        _ => 8,
    })
}
// 시각과 UTC 편차는 같은 쌍을 읽지만 편차 끝에는 단독 잔여 문자를 허용하지 않는다.
fn clock(b: &[u8], offset: bool) -> Option<(u32, u32, u32, u32)> {
    let mut parts = [0; 3];
    let mut i = 0;
    let colon = b.get(2) == Some(&b':');
    let mut us = 0;
    for (j, slot) in parts.iter_mut().enumerate() {
        *slot = digits(b.get(i..i + 2)?)?;
        i += 2;
        let rest = &b[i..];
        if rest.is_empty() {
            break;
        }
        if rest.len() == 1 {
            if offset {
                return None;
            }
            break;
        }
        if j < 2 {
            if colon {
                if rest[0] != b':' {
                    return None;
                }
                i += 1;
            }
            continue;
        }
        let fraction = if matches!(rest[0], b'.' | b',') {
            &rest[1..]
        } else if !colon {
            rest
        } else {
            return None;
        };
        let n = fraction.len().min(6);
        if n == 0 {
            return None;
        }
        us = digits(&fraction[..n])? * 10_u32.pow(6 - n as u32);
        if offset && !fraction[n..].iter().all(u8::is_ascii_digit) {
            return None;
        }
    }
    Some((parts[0], parts[1], parts[2], us))
}
fn instant(s: &str) -> Result<i64> {
    let limit = date_length(s.as_bytes()).ok_or_else(invalid)?;
    let (head, rest) = s.split_at_checked(limit).ok_or_else(invalid)?;
    let mut day = date(head).ok_or_else(invalid)?;
    let text = if let Some(sep) = rest.chars().next() {
        &rest[sep.len_utf8()..]
    } else {
        return Err(StoreError::InvalidInput("source-timezone-required"));
    };
    let (local, zone) = match text.find(['+', '-']) {
        Some(n) => (&text[..n], Some(&text[n..])),
        None => (text, None),
    };
    let (h, m, ss, sub) = clock(local.as_bytes(), zone.is_none()).ok_or_else(invalid)?;
    if m >= 60 || ss >= 60 || h > 24 || h == 24 && (m != 0 || ss != 0 || sub != 0) {
        return Err(invalid());
    }
    let hour = if h == 24 {
        day = day
            .succ_opt()
            .filter(|d| d.year() <= 9999)
            .ok_or_else(invalid)?;
        0
    } else {
        h
    };
    let off = zone.ok_or(StoreError::InvalidInput("source-timezone-required"))?;
    let (oh, om, os, ous) = clock(&off.as_bytes()[1..], true).ok_or_else(invalid)?;
    let seconds = i64::from(oh * 3600 + om * 60 + os);
    let adjustment = if seconds == 0 {
        0
    } else {
        seconds * 1_000_000 + i64::from(ous)
    };
    if adjustment >= 86_400_000_000 {
        return Err(invalid());
    }
    let t = day
        .and_hms_micro_opt(hour, m, ss, sub)
        .ok_or_else(invalid)?
        .and_utc()
        .timestamp_micros();
    Ok(if off.starts_with('-') {
        t + adjustment
    } else {
        t - adjustment
    })
}
pub fn epoch_micros(s: &str) -> Result<i64> {
    if s.contains('Z') {
        instant(&s.replace('Z', "+00:00"))
    } else {
        instant(s)
    }
}
/// 정수 마이크로초를 Python의 timestamp()와 같은 초 단위 부동소수로 바꾼다.
pub fn seconds_from_micros(us: i64) -> f64 {
    if us.unsigned_abs() <= 1 << 53 {
        return us as f64 / 1e6;
    }
    (us / 1_000_000) as f64 + (us % 1_000_000) as f64 / 1e6
}
pub fn epoch(s: &str) -> Result<f64> {
    epoch_micros(s).map(seconds_from_micros)
}
