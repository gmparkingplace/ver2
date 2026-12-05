//! Embedded, read-only calendar data and its compact binary decoder.
//!
//! The product never reads a file, runs Python, or uses the network for this
//! data: `sessions.bin` is included at compile time.  `data/manifest.json`
//! records the pinned source version, generation command, support range and
//! SHA-256 hashes; `tests/reference.rs` verifies them.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use sha2::{Digest, Sha256};

use crate::error::CalendarError;
use crate::model::{CalendarDays, Interval, Market};

const MAGIC: &[u8; 8] = b"MCALEND1";
const VERSION: u16 = 1;
const BREAK_SENTINEL: u16 = 0xFFFF;
const MAX_SESSIONS: usize = 100_000;
const MAX_ZONES: usize = 32;
const MAX_TRANSITIONS: usize = 100_000;
static RAW: &[u8] = include_bytes!("../data/sessions.bin");
static PARSED: OnceLock<Result<CalendarSet, CalendarError>> = OnceLock::new();

pub(crate) struct SessionRow {
    pub date: NaiveDate,
    pub day_number: i32,
    pub open_minute: u16,
    pub close_minute: u16,
    pub break_start_minute: Option<u16>,
    pub break_end_minute: Option<u16>,
}

pub(crate) struct CalendarData {
    pub code: String,
    pub timezone: String,
    pub first_date: NaiveDate,
    pub last_date: NaiveDate,
    pub sessions: Vec<SessionRow>,
}

pub(crate) struct ZoneData {
    pub name: String,
    transitions: Vec<(i64, i32)>,
}

pub(crate) struct CalendarSet {
    pub calendars: Vec<CalendarData>,
    zones: Vec<ZoneData>,
}

pub fn embedded_bytes() -> &'static [u8] {
    RAW
}

pub fn embedded_sha256() -> String {
    sha256_hex(RAW)
}

pub(crate) fn set() -> Result<&'static CalendarSet, CalendarError> {
    PARSED
        .get_or_init(|| parse(RAW))
        .as_ref()
        .map_err(|error| *error)
}

impl CalendarSet {
    pub(crate) fn calendar(&self, code: &str) -> Option<&CalendarData> {
        self.calendars.iter().find(|calendar| calendar.code == code)
    }

    pub(crate) fn calendar_for_market(
        &self,
        market: Market,
    ) -> Result<&CalendarData, CalendarError> {
        let code = market
            .calendar_code()
            .ok_or(CalendarError::ExchangeCalendarUnavailable)?;
        self.calendar(code)
            .ok_or(CalendarError::DataCorrupt("missing-calendar"))
    }

    pub(crate) fn zone(&self, name: &str) -> Option<&ZoneData> {
        self.zones.iter().find(|zone| zone.name == name)
    }
}

impl CalendarData {
    pub(crate) fn days(&self, date: NaiveDate) -> Result<CalendarDays, CalendarError> {
        if date < self.first_date || date > self.last_date {
            return Err(CalendarError::ExchangeCalendarUnavailable);
        }
        let insertion = self.sessions.partition_point(|row| row.date < date);
        let is_session = insertion < self.sessions.len() && self.sessions[insertion].date == date;
        let previous = insertion
            .checked_sub(1)
            .ok_or(CalendarError::ExchangeCalendarUnavailable)?;
        let next = if is_session { insertion + 1 } else { insertion };
        if next >= self.sessions.len() {
            return Err(CalendarError::ExchangeCalendarUnavailable);
        }

        let query_intervals = if is_session {
            self.intervals(insertion)
        } else {
            Vec::new()
        };
        Ok(CalendarDays::from_ordered(vec![
            (date, query_intervals),
            (self.sessions[previous].date, self.intervals(previous)),
            (self.sessions[next].date, self.intervals(next)),
        ]))
    }

    pub(crate) fn intervals(&self, index: usize) -> Vec<Interval> {
        let row = &self.sessions[index];
        let open = self.instant(row.date, row.open_minute);
        let close = self.instant(row.date, row.close_minute);
        match (row.break_start_minute, row.break_end_minute) {
            (Some(break_start), Some(break_end)) => vec![
                Interval {
                    start: open,
                    end: self.instant(row.date, break_start),
                },
                Interval {
                    start: self.instant(row.date, break_end),
                    end: close,
                },
            ],
            _ => vec![Interval {
                start: open,
                end: close,
            }],
        }
    }

    fn instant(&self, date: NaiveDate, minute: u16) -> DateTime<Utc> {
        let midnight = DateTime::<Utc>::from_naive_utc_and_offset(
            date.and_hms_opt(0, 0, 0)
                .expect("validated calendar date has a midnight"),
            Utc,
        );
        midnight
            .checked_add_signed(TimeDelta::minutes(i64::from(minute)))
            .expect("validated calendar minute is in range")
    }
}

impl ZoneData {
    pub(crate) fn offset_at(&self, epoch_seconds: i64) -> Option<i32> {
        if self.transitions.is_empty() || epoch_seconds < self.transitions[0].0 {
            return None;
        }
        let index = self
            .transitions
            .partition_point(|(epoch, _)| *epoch <= epoch_seconds);
        self.transitions
            .get(index.checked_sub(1)?)
            .map(|(_, offset)| *offset)
    }

    pub(crate) fn local_date(&self, at: DateTime<Utc>) -> Option<NaiveDate> {
        let offset = self.offset_at(at.timestamp())?;
        let shifted = at.timestamp().checked_add(i64::from(offset))?;
        DateTime::from_timestamp(shifted, 0).map(|stamp| stamp.date_naive())
    }
}

pub(crate) fn canonical_table() -> Result<String, CalendarError> {
    use std::fmt::Write;

    let set = set()?;
    let mut output = String::from(
        "market-calendar-table-v1\tcalendar\tdate\topen_epoch\tclose_epoch\tbreak_start_epoch\tbreak_end_epoch\n",
    );
    for calendar in &set.calendars {
        for row in &calendar.sessions {
            let open = epoch_seconds(row.date, row.open_minute);
            let close = epoch_seconds(row.date, row.close_minute);
            let break_start = row
                .break_start_minute
                .map(|minute| epoch_seconds(row.date, minute).to_string())
                .unwrap_or_else(|| "-".into());
            let break_end = row
                .break_end_minute
                .map(|minute| epoch_seconds(row.date, minute).to_string())
                .unwrap_or_else(|| "-".into());
            writeln!(
                output,
                "{}\t{}\t{}\t{}\t{}\t{}",
                calendar.code,
                crate::model::iso_date(row.date),
                open,
                close,
                break_start,
                break_end
            )
            .expect("writing to a String cannot fail");
        }
    }
    Ok(output)
}

pub(crate) fn calendar_table_sha256(code: &str) -> Result<String, CalendarError> {
    use std::fmt::Write;

    let set = set()?;
    let calendar = set
        .calendar(code)
        .ok_or(CalendarError::DataCorrupt("missing-calendar"))?;
    let mut body = String::new();
    for row in &calendar.sessions {
        let open = epoch_seconds(row.date, row.open_minute);
        let close = epoch_seconds(row.date, row.close_minute);
        let break_start = row
            .break_start_minute
            .map(|minute| epoch_seconds(row.date, minute).to_string())
            .unwrap_or_else(|| "-".into());
        let break_end = row
            .break_end_minute
            .map(|minute| epoch_seconds(row.date, minute).to_string())
            .unwrap_or_else(|| "-".into());
        writeln!(
            body,
            "{}\t{}\t{}\t{}\t{}\t{}",
            calendar.code,
            crate::model::iso_date(row.date),
            open,
            close,
            break_start,
            break_end
        )
        .expect("writing to a String cannot fail");
    }
    Ok(sha256_hex(body.as_bytes()))
}

pub(crate) fn table_sha256() -> Result<String, CalendarError> {
    Ok(sha256_hex(canonical_table()?.as_bytes()))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn epoch_seconds(date: NaiveDate, minute: u16) -> i64 {
    DateTime::<Utc>::from_naive_utc_and_offset(
        date.and_hms_opt(0, 0, 0)
            .expect("validated calendar date has a midnight"),
        Utc,
    )
    .timestamp()
        + i64::from(minute) * 60
}

fn day_to_date(day: i64) -> Result<NaiveDate, CalendarError> {
    let base = NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch date");
    base.checked_add_signed(TimeDelta::days(day))
        .ok_or(CalendarError::DataCorrupt("day-out-of-range"))
}

fn parse(bytes: &[u8]) -> Result<CalendarSet, CalendarError> {
    let mut reader = Reader::new(bytes);
    if reader.take(8)? != MAGIC {
        return Err(CalendarError::DataCorrupt("bad-magic"));
    }
    if reader.u16()? != VERSION {
        return Err(CalendarError::DataCorrupt("bad-version"));
    }
    let calendar_count = usize::from(reader.u16()?);
    if calendar_count == 0 || calendar_count > 8 {
        return Err(CalendarError::DataCorrupt("bad-calendar-count"));
    }

    let mut calendars = Vec::with_capacity(calendar_count);
    let mut seen_codes = BTreeMap::new();
    for _ in 0..calendar_count {
        let code = reader.string()?;
        let timezone = reader.string()?;
        let flags = reader.u8()?;
        if flags & !1 != 0 {
            return Err(CalendarError::DataCorrupt("unknown-calendar-flags"));
        }
        let expected_breaks = flags & 1 != 0;
        let first_day = i64::from(reader.i32()?);
        let last_day = i64::from(reader.i32()?);
        let session_count = reader.u32()? as usize;
        if session_count == 0 || session_count > MAX_SESSIONS {
            return Err(CalendarError::DataCorrupt("bad-session-count"));
        }
        if first_day > last_day {
            return Err(CalendarError::DataCorrupt("bad-day-range"));
        }
        if seen_codes.insert(code.clone(), ()).is_some() {
            return Err(CalendarError::DataCorrupt("duplicate-calendar"));
        }

        let mut sessions = Vec::with_capacity(session_count);
        let mut previous_day: i64 = 0;
        let mut actual_breaks = false;
        for index in 0..session_count {
            let delta = i64::try_from(reader.varint()?)
                .map_err(|_| CalendarError::DataCorrupt("day-delta-overflow"))?;
            let day = if index == 0 {
                delta
            } else {
                if delta <= 0 {
                    return Err(CalendarError::DataCorrupt("sessions-not-increasing"));
                }
                previous_day
                    .checked_add(delta)
                    .ok_or(CalendarError::DataCorrupt("day-overflow"))?
            };
            if day < i64::from(i32::MIN) || day > i64::from(i32::MAX) {
                return Err(CalendarError::DataCorrupt("day-out-of-range"));
            }
            previous_day = day;
            let date = day_to_date(day)?;

            let open_minute = reader.u16()?;
            let close_minute = reader.u16()?;
            let break_start = reader.u16()?;
            let break_end = reader.u16()?;
            if open_minute >= 1440 || close_minute >= 1440 {
                return Err(CalendarError::DataCorrupt("minute-out-of-range"));
            }
            if open_minute >= close_minute {
                return Err(CalendarError::DataCorrupt("open-not-before-close"));
            }
            let (break_start, break_end) = match (break_start, break_end) {
                (BREAK_SENTINEL, BREAK_SENTINEL) => (None, None),
                (BREAK_SENTINEL, _) | (_, BREAK_SENTINEL) => {
                    return Err(CalendarError::DataCorrupt("half-break"));
                }
                (start, end) => {
                    if start < open_minute || end > close_minute || start >= end {
                        return Err(CalendarError::DataCorrupt("break-outside-session"));
                    }
                    actual_breaks = true;
                    (Some(start), Some(end))
                }
            };
            sessions.push(SessionRow {
                date,
                day_number: day as i32,
                open_minute,
                close_minute,
                break_start_minute: break_start,
                break_end_minute: break_end,
            });
        }
        if sessions[0].day_number != first_day as i32
            || sessions[session_count - 1].day_number != last_day as i32
        {
            return Err(CalendarError::DataCorrupt("range-mismatch"));
        }
        if actual_breaks != expected_breaks {
            return Err(CalendarError::DataCorrupt("break-flag-mismatch"));
        }
        calendars.push(CalendarData {
            code,
            timezone,
            first_date: sessions[0].date,
            last_date: sessions[session_count - 1].date,
            sessions,
        });
    }

    let zone_count = usize::from(reader.u8()?);
    if zone_count == 0 || zone_count > MAX_ZONES {
        return Err(CalendarError::DataCorrupt("bad-zone-count"));
    }
    let mut zones = Vec::with_capacity(zone_count);
    let mut seen_zones = BTreeMap::new();
    for _ in 0..zone_count {
        let name = reader.string()?;
        if seen_zones.insert(name.clone(), ()).is_some() {
            return Err(CalendarError::DataCorrupt("duplicate-zone"));
        }
        let transition_count = reader.u32()? as usize;
        if transition_count == 0 || transition_count > MAX_TRANSITIONS {
            return Err(CalendarError::DataCorrupt("bad-transition-count"));
        }
        let mut transitions = Vec::with_capacity(transition_count);
        let mut previous: Option<i64> = None;
        for _ in 0..transition_count {
            let epoch = reader.i64()?;
            let offset = reader.i32()?;
            if !(-86_400..=86_400).contains(&offset) {
                return Err(CalendarError::DataCorrupt("offset-out-of-range"));
            }
            if previous.is_some_and(|value| epoch <= value) {
                return Err(CalendarError::DataCorrupt("transitions-not-increasing"));
            }
            previous = Some(epoch);
            transitions.push((epoch, offset));
        }
        zones.push(ZoneData { name, transitions });
    }
    if reader.remaining() != 0 {
        return Err(CalendarError::DataCorrupt("trailing-bytes"));
    }
    for required in ["XNYS", "XKRX"] {
        if !calendars.iter().any(|calendar| calendar.code == required) {
            return Err(CalendarError::DataCorrupt("missing-required-calendar"));
        }
    }
    for required in ["America/New_York", "Asia/Seoul"] {
        if !zones.iter().any(|zone| zone.name == required) {
            return Err(CalendarError::DataCorrupt("missing-required-zone"));
        }
    }

    Ok(CalendarSet { calendars, zones })
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.position)
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], CalendarError> {
        let end = self
            .position
            .checked_add(count)
            .ok_or(CalendarError::DataCorrupt("offset-overflow"))?;
        let slice = self
            .bytes
            .get(self.position..end)
            .ok_or(CalendarError::DataCorrupt("truncated"))?;
        self.position = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, CalendarError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, CalendarError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, CalendarError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn i32(&mut self) -> Result<i32, CalendarError> {
        self.u32().map(|value| value as i32)
    }

    fn i64(&mut self) -> Result<i64, CalendarError> {
        let bytes = self.take(8)?;
        Ok(i64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn string(&mut self) -> Result<String, CalendarError> {
        let length = usize::from(self.u8()?);
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| CalendarError::DataCorrupt("bad-utf8"))
    }

    fn varint(&mut self) -> Result<u64, CalendarError> {
        let mut value = 0u64;
        for index in 0..10 {
            let byte = self.u8()?;
            if index == 9 && byte > 1 {
                return Err(CalendarError::DataCorrupt("varint-overflow"));
            }
            value |= u64::from(byte & 0x7F) << (7 * index);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(CalendarError::DataCorrupt("varint-too-long"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_data_has_pinned_shape() {
        let set = set().expect("embedded data parses");
        assert_eq!(set.calendars.len(), 2);
        let xnys = set.calendar("XNYS").unwrap();
        let xkrx = set.calendar("XKRX").unwrap();
        assert_eq!(xnys.sessions.len(), 5282);
        assert_eq!(xkrx.sessions.len(), 5179);
        assert_eq!(xnys.first_date.to_string(), "2006-12-04");
        assert_eq!(xnys.last_date.to_string(), "2027-12-03");
        assert_eq!(xkrx.first_date.to_string(), "2006-12-04");
        assert_eq!(xkrx.last_date.to_string(), "2027-12-03");
        assert_eq!(set.zones.len(), 2);
    }

    #[test]
    fn table_hash_matches_manifest() {
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../data/manifest.json")).unwrap();
        assert_eq!(
            table_sha256().unwrap(),
            manifest["table"]["sha256"].as_str().unwrap()
        );
        assert_eq!(
            embedded_sha256(),
            manifest["data_file"]["sha256"].as_str().unwrap()
        );
        assert_eq!(
            calendar_table_sha256("XNYS").unwrap(),
            manifest["calendars"][0]["table_sha256"].as_str().unwrap()
        );
        assert_eq!(
            calendar_table_sha256("XKRX").unwrap(),
            manifest["calendars"][1]["table_sha256"].as_str().unwrap()
        );
    }
}
