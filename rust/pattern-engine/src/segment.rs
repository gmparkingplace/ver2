//! 분봉 연속 구간 분할. 원본 `pattern_math.analyze_contiguous`의 재시작 경계와
//! 경고 문구를 보존하며, 엔진별 결과 병합은 호출자가 맡는다.
use crate::input::{BarTime, Candle, Timeframe};
use chart_market_universe::is_coin;
use serde_json::{Map, Value};

/// 결측 구간 경고. 원본 `dataWarnings` 항목과 같은 키 순서.
#[derive(Clone, Debug, PartialEq)]
pub struct DataWarning {
    pub code: &'static str,
    pub previous: BarTime,
    pub next: BarTime,
    pub missing_bars: i64,
}

impl DataWarning {
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("code".into(), Value::String(self.code.into()));
        object.insert("previous".into(), self.previous.to_value());
        object.insert("next".into(), self.next.to_value());
        object.insert("missingBars".into(), Value::from(self.missing_bars));
        Value::Object(object)
    }
}

/// 한 연속 구간. 인덱스는 전체 봉 목록 기준이다.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub start: usize,
    pub end: usize,
    pub cutoff: Option<BarTime>,
    pub provisional: bool,
}

/// 구간 목록과 결측 경고.
#[derive(Clone, Debug, PartialEq)]
pub struct SegmentSet {
    pub segments: Vec<Segment>,
    pub warnings: Vec<DataWarning>,
}

/// 원본 `analyze_contiguous`의 분할 조건.
///
/// 분봉이 아니거나 `legacy` 프로필이면 `None`이다. 코인은 시각 간격이 주기와
/// 다를 때, 주식은 공급자가 표시한 `missingBarsBefore > 0`일 때 새 구간이다.
/// 주식의 시각 간격만으로는 자동 분할하지 않는다.
pub fn split_segments(
    rows: &[Candle],
    symbol: &str,
    timeframe: Timeframe,
    confirmed_through: Option<BarTime>,
    provisional: bool,
    legacy: bool,
) -> Option<SegmentSet> {
    if !timeframe.is_intraday() || legacy {
        return None;
    }
    let coin = is_coin(symbol);
    let step = timeframe.seconds().expect("분봉 주기는 초를 가진다");
    let mut starts = vec![0usize];
    for index in 1..rows.len() {
        let boundary = if coin {
            intraday(rows[index].time) - intraday(rows[index - 1].time) != step
        } else {
            rows[index]
                .missing_bars_before
                .is_some_and(|missing| missing > 0)
        };
        if boundary {
            starts.push(index);
        }
    }
    if starts.len() == 1 {
        return None;
    }
    let mut segments = Vec::with_capacity(starts.len());
    let mut warnings = Vec::new();
    for (segment_index, start) in starts.iter().copied().enumerate() {
        let end = starts.get(segment_index + 1).copied().unwrap_or(rows.len());
        let cutoff = segment_cutoff(&rows[start..end], confirmed_through);
        segments.push(Segment {
            start,
            end,
            cutoff,
            provisional: provisional && end == rows.len(),
        });
        if start > 0 {
            let previous = rows[start - 1].time;
            let next = rows[start].time;
            let missing_bars = if coin {
                (intraday(next) - intraday(previous)) / step - 1
            } else {
                rows[start].missing_bars_before.unwrap_or(0)
            };
            warnings.push(DataWarning {
                code: if timeframe == Timeframe::H4 {
                    "missing-h4-bars"
                } else {
                    "missing-intraday-bars"
                },
                previous,
                next,
                missing_bars,
            });
        }
    }
    Some(SegmentSet { segments, warnings })
}

fn intraday(time: BarTime) -> i64 {
    time.as_intraday().unwrap_or(0)
}

/// 원본처럼 확정 기준 이하의 마지막 봉을 구간 확정 시각으로 쓴다.
pub fn segment_cutoff(rows: &[Candle], confirmed_through: Option<BarTime>) -> Option<BarTime> {
    confirmed_through.and_then(|cutoff| {
        rows.iter()
            .rev()
            .find(|row| row.time <= cutoff)
            .map(|row| row.time)
    })
}
