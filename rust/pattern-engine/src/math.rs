//! `scripts/pattern_math.py`의 공용 계산. flag·triangle·structure도 재사용한다.
use crate::error::Error;
use crate::input::{Candle, Direction};

/// CPython 3.14 `sum()`의 float 합산(Neumaier 보상)을 그대로 따른다.
///
/// `sum()`은 3.12부터 유한 float 합의 오차 보정항을 유지하고, 마지막에
/// 보정항이 0이 아니고 유한할 때만 합에 더한다. 같은 입력과 같은 순서에서
/// 원본 Python과 같은 f64를 얻기 위해 `Iterator::sum` 대신 이 함수를 쓴다.
/// 호출자가 이미 f64로 바꾼 정수 항목의 2^53 초과 정밀도는 보장하지 않는다.
pub(crate) fn compensated_sum<I>(values: I) -> f64
where
    I: IntoIterator<Item = f64>,
{
    let mut total = 0.0f64;
    let mut correction = 0.0f64;
    for value in values {
        let next = total + value;
        if total.abs() >= value.abs() {
            correction += (total - next) + value;
        } else {
            correction += (value - next) + total;
        }
        total = next;
    }
    if correction != 0.0 && correction.is_finite() {
        total += correction;
    }
    total
}

/// 원본 `atr14`: 첫 14개 TR 평균 뒤 Wilder 갱신. 값은 전체 정밀도다.
pub fn atr14(rows: &[Candle]) -> Vec<Option<f64>> {
    let mut tr = Vec::with_capacity(rows.len());
    let mut values: Vec<Option<f64>> = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let previous_close = if index == 0 {
            row.close_f64()
        } else {
            rows[index - 1].close_f64()
        };
        let high = row.high_f64();
        let low = row.low_f64();
        tr.push(
            (high - low)
                .max((high - previous_close).abs())
                .max((low - previous_close).abs()),
        );
        let value = if index < 13 {
            None
        } else if index == 13 {
            Some(compensated_sum(tr[..14].iter().copied()) / 14.0)
        } else {
            let previous = values[index - 1].expect("14봉 이후 ATR은 항상 존재");
            Some((previous * 13.0 + tr[index]) / 14.0)
        };
        values.push(value);
    }
    values
}

/// 원본 `fit(points)`의 최소제곱 직선.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub slope: f64,
    pub intercept: f64,
}

pub fn fit(points: &[(f64, f64)]) -> Result<Line, Error> {
    if points.is_empty() {
        return Err(Error::ZeroDivision);
    }
    let count = points.len() as f64;
    let x_mean = compensated_sum(points.iter().map(|(x, _)| *x)) / count;
    let y_mean = compensated_sum(points.iter().map(|(_, y)| *y)) / count;
    let denominator = compensated_sum(points.iter().map(|(x, _)| (x - x_mean).powi(2)));
    if denominator == 0.0 {
        return Err(Error::ZeroDivision);
    }
    let numerator = compensated_sum(points.iter().map(|(x, y)| (x - x_mean) * (y - y_mean)));
    let slope = numerator / denominator;
    Ok(Line {
        slope,
        intercept: y_mean - slope * x_mean,
    })
}

pub fn line(model: &Line, index: f64) -> f64 {
    model.intercept + model.slope * index
}

/// 표시된 구간만으로 채널 내부 비율과 최장 연속 이탈 길이를 센다.
pub fn channel_coverage(
    rows: &[Candle],
    start: usize,
    end: usize,
    upper: &Line,
    lower: &Line,
    tolerance: f64,
) -> Result<(f64, usize), Error> {
    if end < start {
        return Ok((0.0, 0));
    }
    if end >= rows.len() {
        return Err(Error::IndexOutOfRange("channel-coverage"));
    }
    let mut inside = 0usize;
    let mut run = 0usize;
    let mut longest = 0usize;
    for (index, row) in rows.iter().enumerate().take(end + 1).skip(start) {
        let good = row.high_f64() <= line(upper, index as f64) + tolerance
            && row.low_f64() >= line(lower, index as f64) - tolerance;
        if good {
            inside += 1;
            run = 0;
        } else {
            run += 1;
            longest = longest.max(run);
        }
    }
    Ok((inside as f64 / (end - start + 1) as f64, longest))
}

/// 고점·저점 피벗 목록 쌍.
pub type PivotSet = (Vec<(usize, f64)>, Vec<(usize, f64)>);

/// 원본 `pivots(rows, through)`. `through`는 마지막으로 볼 인덱스다.
///
/// 왼쪽 두 봉은 같거나 더 큰 고점을 허용하고, 오른쪽 두 봉은 더 큰 고점만
/// 확정으로 본다. 저점은 부등호가 반대다.
pub fn pivots(rows: &[Candle], through: usize) -> Result<PivotSet, Error> {
    if through >= rows.len() {
        return Err(Error::IndexOutOfRange("pivots"));
    }
    let mut high = Vec::new();
    let mut low = Vec::new();
    for index in 2..through.saturating_sub(1) {
        let value_high = rows[index].high_f64();
        let value_low = rows[index].low_f64();
        if rows[index - 2].high_f64() <= value_high
            && rows[index - 1].high_f64() <= value_high
            && rows[index + 1].high_f64() < value_high
            && rows[index + 2].high_f64() < value_high
        {
            high.push((index, value_high));
        }
        if rows[index - 2].low_f64() >= value_low
            && rows[index - 1].low_f64() >= value_low
            && rows[index + 1].low_f64() > value_low
            && rows[index + 2].low_f64() > value_low
        {
            low.push((index, value_low));
        }
    }
    Ok((high, low))
}

/// 같은 입력의 확정 피벗을 한 번만 계산하고 요청 시점까지 잘라 쓴다.
#[derive(Clone, Debug, Default)]
pub struct PivotPrefix {
    high: Vec<(usize, f64)>,
    low: Vec<(usize, f64)>,
    high_indices: Vec<usize>,
    low_indices: Vec<usize>,
}

impl PivotPrefix {
    pub fn new(rows: &[Candle]) -> Self {
        if rows.is_empty() {
            return Self::default();
        }
        let (high, low) = pivots(rows, rows.len() - 1).unwrap_or_default();
        Self {
            high_indices: high.iter().map(|(index, _)| *index).collect(),
            low_indices: low.iter().map(|(index, _)| *index).collect(),
            high,
            low,
        }
    }

    /// `through`까지 확정된 피벗만 반환한다. 오른쪽 두 봉이 필요하므로
    /// `through-2` 이후 피벗은 노출하지 않는다.
    pub fn through(&self, through: usize) -> PivotSet {
        if through < 2 {
            return (Vec::new(), Vec::new());
        }
        let limit = through - 2;
        let high_count = self.high_indices.partition_point(|index| *index <= limit);
        let low_count = self.low_indices.partition_point(|index| *index <= limit);
        (
            self.high[..high_count].to_vec(),
            self.low[..low_count].to_vec(),
        )
    }
}

/// 직전 20봉 평균 대비 현재 봉 거래량 배율과 증거 구분.
pub fn volume_evidence(rows: &[Candle], end: usize) -> Result<(Option<f64>, &'static str), Error> {
    if end >= rows.len() {
        return Err(Error::IndexOutOfRange("volume-evidence"));
    }
    let volume = if end >= 20 {
        compensated_sum(rows[end - 20..end].iter().map(Candle::volume_f64)) / 20.0
    } else {
        0.0
    };
    let ratio = if volume > 0.0 {
        Some(rows[end].volume_f64() / volume)
    } else {
        None
    };
    Ok((ratio, volume_evidence_label(ratio)))
}

/// `volumeEvidence` 문자열. 배율이 없거나 1.2 미만이면 불충분이다.
pub fn volume_evidence_label(ratio: Option<f64>) -> &'static str {
    if ratio.is_some_and(|ratio| ratio >= 1.2) {
        "volume-confirmed"
    } else {
        "volume-insufficient"
    }
}

/// 확정된 패턴의 현재 봉 재시험·이탈 판정 입력.
#[derive(Clone, Copy, Debug)]
pub struct RetestPattern {
    pub direction: Direction,
    pub atr14_previous: f64,
    pub retested: bool,
}

/// 패턴에 고정된 수평선 값.
#[derive(Clone, Copy, Debug)]
pub struct Displayed {
    pub boundary: f64,
    pub trigger_price: f64,
    pub invalidation_price: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retest {
    Failed,
    Retested,
}

/// 실패가 재시험보다 우선한다. 터치는 경계 ±0.1 ATR의 양쪽 꼬리 조건이다.
pub fn retest_event(pattern: RetestPattern, row: &Candle, displayed: Displayed) -> Option<Retest> {
    let sign = pattern.direction.sign();
    let failed = sign * (row.close_f64() - displayed.invalidation_price) < 0.0;
    let touch = row.low_f64() <= displayed.boundary + 0.1 * pattern.atr14_previous
        && row.high_f64() >= displayed.boundary - 0.1 * pattern.atr14_previous;
    let retested =
        touch && sign * (row.close_f64() - displayed.trigger_price) > 0.0 && !pattern.retested;
    if failed {
        Some(Retest::Failed)
    } else if retested {
        Some(Retest::Retested)
    } else {
        None
    }
}
