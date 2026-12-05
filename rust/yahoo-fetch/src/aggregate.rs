use crate::{Bar, Error, Result};
use chrono::{DateTime, Datelike, NaiveDate, TimeDelta};
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::collections::BTreeMap;

struct Group {
    bars: Vec<Bar>,
}
impl Group {
    fn finish(self, t: Value) -> Option<Bar> {
        let first = self.bars.iter().find(|b| !b.open.is_nan())?;
        let last = self.bars.iter().rev().find(|b| !b.close.is_nan())?;
        let high = self
            .bars
            .iter()
            .map(|b| b.high)
            .filter(|n| !n.is_nan())
            .reduce(f64::max)?;
        let low = self
            .bars
            .iter()
            .map(|b| b.low)
            .filter(|n| !n.is_nan())
            .reduce(f64::min)?;
        // pandas groupby/resample sum의 Kahan 보상 합산 순서를 보존한다.
        let mut sum = 0.0;
        let mut compensation = 0.0;
        for v in self.bars.iter().map(|b| b.volume).filter(|n| !n.is_nan()) {
            let y = v - compensation;
            let next = sum + y;
            compensation = next - sum - y;
            sum = next;
        }
        Some(Bar {
            t,
            open: first.open,
            high,
            low,
            close: last.close,
            volume: sum,
        })
    }
}
fn date(t: &Value) -> Result<NaiveDate> {
    t.as_str()
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .ok_or_else(|| Error::new("date", "봉 날짜 오류"))
}
fn add(groups: &mut BTreeMap<String, Group>, key: String, b: &Bar) {
    groups
        .entry(key)
        .or_insert_with(|| Group { bars: vec![] })
        .bars
        .push(b.clone());
}
pub fn to_weekly(bars: &[Bar]) -> Result<Vec<Bar>> {
    let mut sorted = bars.to_vec();
    sorted.sort_by(|a, b| a.t.as_str().cmp(&b.t.as_str()));
    let mut groups = BTreeMap::new();
    for b in &sorted {
        let day = date(&b.t)?;
        let ahead = (4 - day.weekday().num_days_from_monday() as i64).rem_euclid(7);
        let label = day
            .checked_add_signed(TimeDelta::days(ahead))
            .ok_or_else(|| Error::new("date", "주봉 날짜 범위 오류"))?;
        add(&mut groups, label.to_string(), b);
    }
    Ok(groups
        .into_iter()
        .filter_map(|(t, g)| g.finish(json!(t)))
        .collect())
}
fn month_end(day: NaiveDate) -> Result<NaiveDate> {
    let (y, m) = if day.month() == 12 {
        (day.year() + 1, 1)
    } else {
        (day.year(), day.month() + 1)
    };
    NaiveDate::from_ymd_opt(y, m, 1)
        .and_then(|d| d.pred_opt())
        .ok_or_else(|| Error::new("date", "월봉 날짜 범위 오류"))
}
pub fn to_monthly(bars: &[Bar]) -> Result<(Vec<Bar>, Value)> {
    let mut groups = BTreeMap::new();
    for b in bars {
        add(&mut groups, month_end(date(&b.t)?)?.to_string(), b);
    }
    let dropped = groups
        .first_key_value()
        .and_then(|(_, g)| g.bars.first())
        .is_some_and(|b| date(&b.t).is_ok_and(|d| d.day() != 1));
    if dropped {
        groups.pop_first();
    }
    let rows: Vec<_> = groups
        .into_iter()
        .filter_map(|(t, g)| g.finish(json!(t)))
        .collect();
    let meta =
        json!({"droppedIncompleteFirst":dropped,"dailyBars":bars.len(),"monthlyBars":rows.len()});
    Ok((rows, meta))
}
/// 거래소 현지 날짜마다 첫 원천봉을 기준으로 나누며 UTC는 날짜 자정이 기준이다.
/// 없는 원천봉·단축장 잔여분은 보간하지 않는다. 정규장 밖 봉 제거는 호출자 정책이다.
pub fn to_intraday(bars: &[Bar], tz: &str, minutes: i64) -> Result<Vec<Bar>> {
    if minutes <= 0 || minutes > i64::MAX / 60 {
        return Err(Error::new("minutes", "invalid-intraday-minutes"));
    }
    let zone: Tz = tz
        .parse()
        .map_err(|_| Error::new("timezone", "시간대 오류"))?;
    let mut daily: BTreeMap<NaiveDate, Vec<Bar>> = BTreeMap::new();
    for b in bars {
        let stamp =
            b.t.as_i64()
                .ok_or_else(|| Error::new("timestamp", "야후 비정상 시각"))?;
        let at = DateTime::from_timestamp(stamp, 0)
            .ok_or_else(|| Error::new("timestamp", "야후 비정상 시각"))?;
        daily
            .entry(at.with_timezone(&zone).date_naive())
            .or_default()
            .push(b.clone());
    }
    let mut groups: BTreeMap<i64, Group> = BTreeMap::new();
    for (day, mut rows) in daily {
        rows.sort_by_key(|b| b.t.as_i64());
        let origin = if tz == "UTC" {
            day.and_hms_opt(0, 0, 0)
                .map(|v| v.and_utc().timestamp())
                .ok_or_else(|| Error::new("timestamp", "날짜 범위 오류"))?
        } else {
            rows[0]
                .t
                .as_i64()
                .ok_or_else(|| Error::new("timestamp", "시각 오류"))?
        };
        for b in rows {
            let stamp =
                b.t.as_i64()
                    .ok_or_else(|| Error::new("timestamp", "시각 오류"))?;
            let step = minutes * 60;
            let bucket = origin + (stamp - origin).div_euclid(step) * step;
            groups
                .entry(bucket)
                .or_insert_with(|| Group { bars: vec![] })
                .bars
                .push(b);
        }
    }
    Ok(groups
        .into_iter()
        .filter_map(|(t, g)| g.finish(json!(t)))
        .collect())
}
