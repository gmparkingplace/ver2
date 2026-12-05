//! `scripts/structure_patterns.py::analyze`의 순수 Rust 이식.
//!
//! 입력 검증·프로필·규칙 버전·분봉 구간 재시작은 `chart_pattern_profiles::run`이
//! 맡는다. 이 크레이트는 확정 피벗 두 개(또는 어깨·머리·어깨)와 수평 목선으로
//! 쌍봉·머리어깨를 찾고, 확정 봉의 종가가 목선을 넘을 때만 사건을 만든다.
//! 네트워크·저장소·사용자 설정을 읽지 않는다.
#![forbid(unsafe_code)]

use chart_market_store::revision;
use chart_pattern_engine::{atr14, pivots, volume_evidence, BarTime, Candle, JsonParams, Timeframe};
use chart_pattern_profiles::Thresholds;
use serde_json::{json, Number, Value};
use std::collections::{HashMap, HashSet};

/// 원본 `structure_patterns.analyze`와 같은 JSON 입구.
///
/// `candles`는 봉 배열, `params`는 종목·주기·확정 기준·잠정 여부·감도다.
/// 원본처럼 `levels`는 읽지 않고 반환 `levels`는 빈 객체다.
pub fn analyze(candles: &Value, params: JsonParams<'_>) -> Result<Value, String> {
    chart_pattern_profiles::run(candles, params, "structure", compute)
}

/// 목선을 찾는 방향. 쌍봉·머리어깨는 저점, 역패턴은 고점 사이를 본다.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Side {
    Low,
    High,
}

impl Side {
    /// 극점 가격의 방향. 쌍바닥·역머리어깨는 저점, 쌍봉·머리어깨는 고점이다.
    fn peak(kind: &str) -> Self {
        if kind == "double-bottom" || kind == "inverse-head-shoulders" {
            Self::Low
        } else {
            Self::High
        }
    }

    /// 목선을 찾을 극값. 쌍봉·머리어깨는 내부 저점, 나머지는 내부 고점이다.
    fn of(kind: &str) -> Self {
        if kind == "double-top" || kind == "head-shoulders" {
            Self::Low
        } else {
            Self::High
        }
    }

    fn price(self, row: &Candle) -> &Number {
        match self {
            Self::Low => &row.low,
            Self::High => &row.high,
        }
    }

    fn number(self, row: &Candle) -> f64 {
        match self {
            Self::Low => row.low_f64(),
            Self::High => row.high_f64(),
        }
    }
}

/// 확정된 구조 하나. `data`는 원본 `_present`가 내보내는 앞부분이다.
struct Pattern {
    data: Value,
    kind: &'static str,
    sign: f64,
    neckline: f64,
    peaks: Vec<(usize, Number)>,
    atr: f64,
    confirmed: usize,
    discovered: BarTime,
}

impl Pattern {
    /// 원본 `_present`: 확정 봉에 고정한 기준·무효·도형과 거래량 근거.
    fn present(&self, rows: &[Candle]) -> Result<Value, String> {
        let end = self.confirmed;
        let point = |index: usize, price: Value| json!({"time": rows[index].time.to_value(), "price": price});
        let mut points =
            self.peaks.iter().map(|(index, price)| point(*index, Value::Number(price.clone()))).collect::<Vec<_>>();
        let first = self.peaks.first().ok_or("invalid-result-object")?.0;
        let last = self.peaks.last().ok_or("invalid-result-object")?.0;
        let neckline = self.data["neckline"].clone();
        points.push(point(last, neckline.clone()));
        points.push(point(first, neckline));
        let (ratio, evidence) = volume_evidence(rows, end).map_err(error_text)?;
        let boundary = self.neckline + self.sign * 0.1 * self.atr;
        let invalidation = self.neckline - self.sign * 0.1 * self.atr;
        if !boundary.is_finite() || !invalidation.is_finite() || ratio.is_some_and(|value| !value.is_finite()) {
            return Err("non-finite-result".into());
        }
        let fields = json!({
            "status": "confirmed",
            "barTime": rows[end].time.to_value(),
            "close": rows[end].close,
            "boundary": boundary,
            "triggerPrice": boundary,
            "invalidationPrice": invalidation,
            "geometry": {"kind": self.kind, "points": points},
            "rvol20Previous": ratio,
            "volumeEvidence": evidence,
        });
        let mut out = self.data.clone();
        let object = out.as_object_mut().ok_or("invalid-result-object")?;
        let fields = fields.as_object().ok_or("invalid-result-object")?;
        object.extend(fields.iter().map(|(key, value)| (key.clone(), value.clone())));
        Ok(out)
    }

    /// 원본 `_confirmed_event`: 확인 봉·사건 식별자와 분봉 주기 표기를 덧붙인다.
    fn confirmed_event(&self, rows: &[Candle], timeframe: Timeframe, rule: &str) -> Result<Value, String> {
        let index = self.confirmed;
        let mut event = self.present(rows)?;
        let event_id = revision(&json!([self.data["patternId"], "confirmed", rows[index].time.to_value(), rule]))
            .map_err(error_text)?;
        let object = event.as_object_mut().ok_or("invalid-result-object")?;
        object.insert("eventType".into(), json!("confirmed"));
        object.insert("confirmedBarTime".into(), rows[index].time.to_value());
        object.insert("eventId".into(), json!(event_id));
        if timeframe != Timeframe::D {
            object.insert("timeframe".into(), json!(timeframe.as_str()));
        }
        Ok(event)
    }
}

/// 목선을 찾는 방향과 두 피벗 인덱스로 만든 캐시 키.
type NeckKey = (usize, usize, Side);

/// 원본 `_neckline`: 두 극점 사이의 같은 쪽 극값. 동률이면 먼저 나온 봉을 쓴다.
fn neckline(rows: &[Candle], left: usize, right: usize, side: Side) -> (Number, f64) {
    // 설정상 min_sep가 3 이상이라 내부 봉이 항상 있다. 공개 상수 밖의 값으로도
    // 패닉하지 않도록 첫 봉을 대신 쓴다.
    if right <= left + 1 {
        return (side.price(&rows[left]).clone(), side.number(&rows[left]));
    }
    let mut best = left + 1;
    for index in left + 2..right {
        let better = match side {
            Side::Low => side.number(&rows[index]) < side.number(&rows[best]),
            Side::High => side.number(&rows[index]) > side.number(&rows[best]),
        };
        if better {
            best = index;
        }
    }
    (side.price(&rows[best]).clone(), side.number(&rows[best]))
}

/// 원본 `analyze`의 가족 계산부. `run`이 검증·구간 분할을 마친 봉만 받는다.
fn compute(
    rows: &[Candle],
    symbol: &str,
    timeframe: Timeframe,
    cutoff: Option<BarTime>,
    _provisional: bool,
    cfg: &Thresholds,
    rule: &str,
) -> Result<Value, String> {
    let structure = cfg.structure;
    let atr = atr14(rows);
    let (high_pivots, low_pivots) =
        if rows.is_empty() { (Vec::new(), Vec::new()) } else { pivots(rows, rows.len() - 1).map_err(error_text)? };
    let mut necklines: HashMap<NeckKey, (Number, f64)> = HashMap::new();
    let mut history: Vec<Pattern> = Vec::new();
    let mut events: Vec<Value> = Vec::new();
    let mut timeline: Vec<Value> = Vec::with_capacity(rows.len());
    let mut seen: HashSet<(u8, usize, usize, usize)> = HashSet::new();

    for (i, row) in rows.iter().enumerate() {
        let confirmed = cutoff.is_some_and(|cutoff| row.time <= cutoff);
        let limit = i.saturating_sub(2);
        let highs = &high_pivots[..high_pivots.partition_point(|(index, _)| *index <= limit)];
        let lows = &low_pivots[..low_pivots.partition_point(|(index, _)| *index <= limit)];
        if confirmed && i >= 3 {
            if let Some(a) = atr[i - 1].filter(|value| *value != 0.0) {
                for (kind, pivots, sign) in [("double-top", highs, -1.0), ("double-bottom", lows, 1.0)] {
                    let side = Side::of(kind);
                    for (x, &(i1, v1)) in pivots.iter().enumerate() {
                        for &(i2, v2) in &pivots[x + 1..] {
                            let span = i2 - i1;
                            if span > structure.max_bars {
                                break;
                            }
                            if span < structure.min_sep
                                || i2 >= i
                                || (v1 - v2).abs() > structure.tolerance * a
                                || seen.contains(&(kind_code(kind), i1, i2, 0))
                            {
                                continue;
                            }
                            let (raw, neckline) = cached_neckline(rows, &mut necklines, i1, i2, side);
                            if sign * (row.close_f64() - neckline) <= 0.0 {
                                continue;
                            }
                            seen.insert((kind_code(kind), i1, i2, 0));
                            let pattern = build(
                                rows,
                                symbol,
                                timeframe,
                                kind,
                                sign,
                                &[i1, i2],
                                a,
                                raw,
                                neckline,
                                structure.tolerance,
                                None,
                                i,
                                rule,
                            )?;
                            events.push(pattern.confirmed_event(rows, timeframe, rule)?);
                            history.push(pattern);
                        }
                    }
                }
                for (kind, pivots, sign) in [("head-shoulders", highs, -1.0), ("inverse-head-shoulders", lows, 1.0)] {
                    let side = Side::of(kind);
                    for (x, &(il, vl)) in pivots.iter().enumerate() {
                        for (y, &(ih, vh)) in pivots.iter().enumerate().skip(x + 1) {
                            if ih - il > structure.max_bars {
                                break;
                            }
                            if ih - il < structure.min_sep {
                                continue;
                            }
                            for &(ir, vr) in &pivots[y + 1..] {
                                if ir - ih > structure.max_bars {
                                    break;
                                }
                                if ir - ih < structure.min_sep || seen.contains(&(kind_code(kind), il, ih, ir)) {
                                    continue;
                                }
                                let extended = if kind == "head-shoulders" {
                                    vh - vl > structure.head_atr * a && vh - vr > structure.head_atr * a
                                } else {
                                    vl - vh > structure.head_atr * a && vr - vh > structure.head_atr * a
                                };
                                if !extended || ir >= i || (vl - vr).abs() > structure.tolerance * a {
                                    continue;
                                }
                                let (raw, neckline) = cached_neckline(rows, &mut necklines, il, ir, side);
                                if sign * (row.close_f64() - neckline) <= 0.0 {
                                    continue;
                                }
                                seen.insert((kind_code(kind), il, ih, ir));
                                let pattern = build(
                                    rows,
                                    symbol,
                                    timeframe,
                                    kind,
                                    sign,
                                    &[il, ih, ir],
                                    a,
                                    raw,
                                    neckline,
                                    structure.tolerance,
                                    Some(structure.head_atr),
                                    i,
                                    rule,
                                )?;
                                events.push(pattern.confirmed_event(rows, timeframe, rule)?);
                                history.push(pattern);
                            }
                        }
                    }
                }
            }
        }
        let mut displayed = history
            .iter()
            .filter(|pattern| i.saturating_sub(pattern.confirmed) <= structure.confirm_bars)
            .map(|pattern| -> Result<(BarTime, Value), String> { Ok((pattern.discovered, pattern.present(rows)?)) })
            .collect::<Result<Vec<_>, _>>()?;
        displayed.sort_by_key(|(discovered, _)| *discovered);
        let mut chosen: Vec<Value> = Vec::new();
        for (_, pattern) in displayed {
            let kind = pattern["type"].as_str().unwrap_or("");
            if !chosen.iter().any(|item: &Value| item["type"].as_str() == Some(kind)) {
                chosen.push(pattern);
            }
        }
        let status = if !chosen.is_empty() || i >= 30 { "ready" } else { "insufficient-data" };
        timeline.push(json!({
            "barTime": row.time.to_value(),
            "confirmed": confirmed,
            "status": status,
            "patterns": chosen,
        }));
    }
    Ok(json!({
        "symbol": symbol,
        "timeframe": timeframe.as_str(),
        "ruleVersion": rule,
        "levels": {},
        "configId": rule,
        "confirmedThrough": cutoff.map(BarTime::to_value),
        "timeline": timeline,
        "events": events,
    }))
}

/// 원본이 `(kind, i1, i2)`·`(kind, il, ih, ir)` 튜플로 중복을 막던 자리.
fn kind_code(kind: &str) -> u8 {
    match kind {
        "double-top" => 0,
        "double-bottom" => 1,
        "head-shoulders" => 2,
        _ => 3,
    }
}

fn cached_neckline(
    rows: &[Candle],
    cache: &mut HashMap<NeckKey, (Number, f64)>,
    left: usize,
    right: usize,
    side: Side,
) -> (Number, f64) {
    let entry = cache.entry((left, right, side)).or_insert_with(|| neckline(rows, left, right, side));
    (entry.0.clone(), entry.1)
}

/// 원본 `p['...']` 필드 순서 그대로 구조 하나를 만든다. 쌍봉은 극점 두 개다.
#[allow(clippy::too_many_arguments)]
fn build(
    rows: &[Candle],
    symbol: &str,
    timeframe: Timeframe,
    kind: &'static str,
    sign: f64,
    indices: &[usize],
    atr: f64,
    neckline_raw: Number,
    neckline: f64,
    tolerance: f64,
    head_atr: Option<f64>,
    confirmed: usize,
    rule: &str,
) -> Result<Pattern, String> {
    let side = Side::peak(kind);
    // 원본 `_geometry`는 고점(또는 저점) 가격과 시각을 그대로 쓴다.
    let peaks = indices.iter().map(|index| (*index, side.price(&rows[*index]).clone())).collect::<Vec<_>>();
    let times = peaks.iter().map(|(index, _)| rows[*index].time.to_value()).collect::<Vec<_>>();
    let mut key = vec![json!(symbol), json!(timeframe.as_str()), json!(kind), json!(rule)];
    key.extend(times.iter().cloned());
    let identifier = revision(&Value::Array(key)).map_err(error_text)?;
    let bars = peaks[peaks.len() - 1].0 - peaks[0].0 + 1;
    let data = json!({
        "patternId": identifier,
        "type": kind,
        "direction": if sign == 1.0 { "up" } else { "down" },
        "ruleVersion": rule,
        "anchorTime": times[0],
        "structureStartTime": times[0],
        "discoveredTime": rows[confirmed].time.to_value(),
        "neckline": neckline_raw,
        "peakPrices": peaks.iter().map(|(_, price)| price).collect::<Vec<_>>(),
        "peakTimes": times,
        "atr14Previous": atr,
        "peakToleranceAtr": tolerance,
        "headExcessAtr": head_atr,
        "structureBars": bars,
    });
    Ok(Pattern { data, kind, sign, neckline, peaks, atr, confirmed, discovered: rows[confirmed].time })
}

fn error_text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
