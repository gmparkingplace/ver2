//! `scripts/triangle_patterns.py::analyze`의 순수 Rust 이식.
//!
//! 입력 검증·감도·규칙 문자열·분봉 결측 구간 분할·구간 병합·`confirmedThrough`
//! 원문 보존은 `chart_pattern_profiles::run`이 맡는다. 이 크레이트는 상승·하락·
//! 대칭 삼각형의 후보·표시·사건 계산만 갖는다. 외부 자료·저장소·공급처·화면·
//! 사용자 설정을 읽지 않는다.
#![forbid(unsafe_code)]

use chart_market_store::revision;
use chart_pattern_engine::{
    atr14, channel_coverage, line, retest_event, volume_evidence, BarTime, Candle, Direction,
    Displayed, JsonParams, Line, PivotPrefix, Retest, RetestPattern, Timeframe,
};
use chart_pattern_profiles::Thresholds;
use serde_json::{json, Map, Number, Value};

/// 원본 `triangle_patterns.analyze`와 같은 위치 인자 입구.
pub fn analyze(candles: &Value, params: JsonParams<'_>) -> Result<Value, String> {
    chart_pattern_profiles::run(candles, params, "triangle", compute)
}

/// 한 후보의 계산 상태. `present`가 만드는 JSON의 키 순서는 원본 `clean` 병합
/// 순서와 같다.
struct Pattern {
    pattern_id: String,
    kind: &'static str,
    direction: &'static str,
    rule: String,
    anchor: BarTime,
    discovered: BarTime,
    upper: Line,
    lower: Line,
    apex: f64,
    start_width: f64,
    atr: f64,
    fit_tolerance: f64,
    minimum_containment: f64,
    max_outside_run: usize,
    pivot_high_times: Vec<BarTime>,
    pivot_low_times: Vec<BarTime>,
    contact_count: usize,
    containment: f64,
    start: usize,
    confirmed: Option<usize>,
    terminal: Option<usize>,
    retested: bool,
    failed: bool,
    status: &'static str,
    reason: Option<&'static str>,
}

impl Pattern {
    /// 원본 `present`. `status`·`direction`은 이미 있는 키의 위치를 유지한다.
    fn present(
        &self,
        rows: &[Candle],
        end: usize,
        status: Option<&str>,
        direction: Option<&str>,
    ) -> Result<Value, String> {
        let fixed = self.confirmed.or(self.terminal);
        let shown = fixed.unwrap_or(end);
        if end >= rows.len() || shown >= rows.len() {
            return Err("index-out-of-range:present".into());
        }
        let upper = line(&self.upper, shown as f64);
        let lower = line(&self.lower, shown as f64);
        let direction = direction.unwrap_or(self.direction);
        let sign = if direction == "up" { 1.0 } else { -1.0 };
        let boundary = if direction == "neutral" {
            None
        } else if sign == 1.0 {
            Some(upper)
        } else {
            Some(lower)
        };
        let (rvol, evidence) = volume_evidence(rows, end).map_err(error_text)?;
        let mut out = Map::new();
        out.insert("patternId".into(), json!(self.pattern_id));
        out.insert("type".into(), json!(self.kind));
        out.insert("direction".into(), json!(direction));
        out.insert("ruleVersion".into(), json!(self.rule));
        out.insert("anchorTime".into(), self.anchor.to_value());
        out.insert("structureStartTime".into(), self.anchor.to_value());
        out.insert("discoveredTime".into(), self.discovered.to_value());
        out.insert("upper".into(), line_json(&self.upper));
        out.insert("lower".into(), line_json(&self.lower));
        out.insert("atr14Previous".into(), number(self.atr)?);
        out.insert("fitToleranceAtr".into(), number(self.fit_tolerance)?);
        out.insert(
            "minimumContainment".into(),
            number(self.minimum_containment)?,
        );
        out.insert("maxOutsideRun".into(), json!(self.max_outside_run));
        out.insert(
            "pivotHighTimes".into(),
            Value::Array(self.pivot_high_times.iter().map(|t| t.to_value()).collect()),
        );
        out.insert(
            "pivotLowTimes".into(),
            Value::Array(self.pivot_low_times.iter().map(|t| t.to_value()).collect()),
        );
        out.insert("contactCount".into(), json!(self.contact_count));
        out.insert("status".into(), json!(status.unwrap_or(self.status)));
        out.insert("containment".into(), number(self.containment)?);
        if let Some(reason) = self.reason {
            out.insert("reason".into(), json!(reason));
        }
        out.insert("barTime".into(), rows[end].time.to_value());
        out.insert("close".into(), Value::Number(rows[end].close.clone()));
        out.insert(
            "geometry".into(),
            json!({
                "kind": "triangle",
                "points": [
                    {"time": self.anchor.to_value(), "price": number(line(&self.upper, self.start as f64))?},
                    {"anchorTime": self.anchor.to_value(),
                     "logicalOffset": number(self.apex - self.start as f64)?,
                     "price": number(line(&self.upper, self.apex))?},
                    {"time": self.anchor.to_value(), "price": number(line(&self.lower, self.start as f64))?}
                ],
                "observedThrough": rows[shown].time.to_value()
            }),
        );
        out.insert("structureBars".into(), json!(shown - self.start + 1));
        out.insert("upperPrice".into(), number(upper)?);
        out.insert("lowerPrice".into(), number(lower)?);
        out.insert("upTrigger".into(), number(upper + 0.1 * self.atr)?);
        out.insert("downTrigger".into(), number(lower - 0.1 * self.atr)?);
        out.insert(
            "boundary".into(),
            match boundary {
                Some(value) => number(value)?,
                None => Value::Null,
            },
        );
        out.insert(
            "triggerPrice".into(),
            match boundary {
                Some(value) => number(value + sign * 0.1 * self.atr)?,
                None => Value::Null,
            },
        );
        out.insert(
            "invalidationPrice".into(),
            match direction {
                "neutral" => Value::Null,
                "up" => number(lower - 0.1 * self.atr)?,
                _ => number(upper + 0.1 * self.atr)?,
            },
        );
        out.insert(
            "convergenceRatio".into(),
            number((upper - lower) / self.start_width)?,
        );
        out.insert(
            "apexRemainingBars".into(),
            number(self.apex - shown as f64)?,
        );
        out.insert(
            "rvol20Previous".into(),
            match rvol {
                Some(value) => number(value)?,
                None => Value::Null,
            },
        );
        out.insert("volumeEvidence".into(), json!(evidence));
        Ok(Value::Object(out))
    }
}

/// CPython 3.12+ `sum`의 정수/실수 누적 규칙. 정수만 있으면 정수 누적,
/// 첫 실수는 정수 누적값에 한 번 더하고, 그 뒤는 Neumaier 보정을 쓴다.
fn py_sum(items: impl IntoIterator<Item = (f64, bool)>) -> f64 {
    let mut integer = Some(0.0_f64);
    let mut hi = 0.0_f64;
    let mut lo = 0.0_f64;
    for (value, is_int) in items {
        if let Some(total) = integer {
            if is_int {
                integer = Some(total + value);
            } else {
                hi = total + value;
                lo = 0.0;
                integer = None;
            }
            continue;
        }
        let next = hi + value;
        if hi.abs() >= value.abs() {
            lo += (hi - next) + value;
        } else {
            lo += (value - next) + hi;
        }
        hi = next;
    }
    match integer {
        Some(total) => total,
        None if lo != 0.0 && lo.is_finite() => hi + lo,
        None => hi,
    }
}

fn is_integer(number: &Number) -> bool {
    !number.as_str().contains(['.', 'e', 'E'])
}

/// 원본 `** 2`는 CPython이 `pow(x, 2.0)`로 계산한다. 상수 지수에 대한 LLVM의
/// `x * x` 변환을 피해야 같은 비트가 나온다.
fn py_square(value: f64) -> f64 {
    value.powf(std::hint::black_box(2.0))
}

/// 원본 `fit`. 공통 `fit`은 단순 f64 합을 쓰므로 CPython의 보정 합과 마지막
/// 비트가 달라질 수 있다. `Line`·`line`은 공통 엔진 것을 그대로 쓴다.
fn model(rows: &[Candle], points: &[(usize, f64)], lower: bool) -> Result<Line, String> {
    let count = points.len() as f64;
    if points.is_empty() {
        return Err("zero-division".into());
    }
    let x_mean = points.iter().map(|(index, _)| *index as f64).sum::<f64>() / count;
    let y_mean = py_sum(points.iter().map(|(index, _)| {
        let value = if lower {
            &rows[*index].low
        } else {
            &rows[*index].high
        };
        (value.as_f64().unwrap_or(f64::NAN), is_integer(value))
    })) / count;
    let denominator = py_sum(
        points
            .iter()
            .map(|(index, _)| (py_square(*index as f64 - x_mean), false)),
    );
    if denominator == 0.0 {
        return Err("zero-division".into());
    }
    let numerator = py_sum(
        points
            .iter()
            .map(|(index, value)| ((*index as f64 - x_mean) * (value - y_mean), false)),
    );
    let slope = numerator / denominator;
    Ok(Line {
        slope,
        intercept: y_mean - slope * x_mean,
    })
}

fn line_json(model: &Line) -> Value {
    json!({"slope": model.slope, "intercept": model.intercept})
}

fn number(value: f64) -> Result<Value, String> {
    if !value.is_finite() {
        return Err("non-finite-result".into());
    }
    Number::from_f64(value)
        .map(Value::Number)
        .ok_or_else(|| "non-finite-result".into())
}

fn error_text(error: chart_pattern_engine::Error) -> String {
    error.to_string()
}

fn numeric(value: &Value, key: &str) -> Result<f64, String> {
    match value.get(key) {
        Some(Value::Number(number)) => number
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| "non-finite-result".into()),
        _ => Err(format!("missing-field:{key}")),
    }
}

/// 원본 `channel_valid`.
fn channel_valid(pattern: &Pattern, rows: &[Candle], end: usize) -> Result<bool, String> {
    let (ratio, run) = channel_coverage(
        rows,
        pattern.start,
        end,
        &pattern.upper,
        &pattern.lower,
        pattern.fit_tolerance * pattern.atr,
    )
    .map_err(error_text)?;
    Ok(ratio >= pattern.minimum_containment
        && (pattern.max_outside_run == 0 || run <= pattern.max_outside_run))
}

/// 원본 `candidate`. 반환한 사전은 내부 상태로만 쓰고 `present`가 다시 만든다.
#[allow(clippy::too_many_arguments)]
fn candidate(
    rows: &[Candle],
    atr: &[Option<f64>],
    start: usize,
    end: usize,
    highs: &[(usize, f64)],
    lows: &[(usize, f64)],
    symbol: &str,
    timeframe: Timeframe,
    cfg: &Thresholds,
    rule: &str,
) -> Result<Option<Pattern>, String> {
    let high: Vec<(usize, f64)> = highs
        .iter()
        .copied()
        .filter(|(index, _)| start <= *index && *index <= end - 2)
        .collect();
    let low: Vec<(usize, f64)> = lows
        .iter()
        .copied()
        .filter(|(index, _)| start <= *index && *index <= end - 2)
        .collect();
    if high.len() < 2 || low.len() < 2 || high.len() + low.len() < cfg.triangle_contacts {
        return Ok(None);
    }
    let start = high[0].0.min(low[0].0);
    let span = end - start + 1;
    if cfg.triangle_min > span || span > 60 {
        return Ok(None);
    }
    let Some(a) = atr[end - 1].filter(|value| *value > 0.0) else {
        return Ok(None);
    };
    let upper = model(rows, &high, false)?;
    let lower = model(rows, &low, true)?;
    let (u, l) = (upper.slope, lower.slope);
    let kind = if u <= -cfg.trend_slope * a && l >= cfg.trend_slope * a {
        "symmetrical-triangle"
    } else if u.abs() <= cfg.flat_slope * a && l >= cfg.trend_slope * a {
        "ascending-triangle"
    } else if u <= -cfg.trend_slope * a && l.abs() <= cfg.flat_slope * a {
        "descending-triangle"
    } else {
        return Ok(None);
    };
    for (points, model) in [(&high, upper), (&low, lower)] {
        if points
            .iter()
            .any(|(index, value)| (value - line(&model, *index as f64)).abs() > cfg.fit_atr * a)
        {
            return Ok(None);
        }
    }
    let width = line(&upper, start as f64) - line(&lower, start as f64);
    let last = line(&upper, end as f64) - line(&lower, end as f64);
    if width <= 0.0 || last <= 0.0 || last / width > cfg.convergence {
        return Ok(None);
    }
    let apex = (lower.intercept - upper.intercept) / (u - l);
    if apex <= end as f64 {
        return Ok(None);
    }
    let high_times = high
        .iter()
        .map(|(index, _)| rows[*index].time.to_value())
        .collect::<Vec<_>>();
    let low_times = low
        .iter()
        .map(|(index, _)| rows[*index].time.to_value())
        .collect::<Vec<_>>();
    let identity = revision(&json!([
        symbol,
        timeframe.as_str(),
        kind,
        rule,
        rows[start].time.to_value(),
        high_times,
        low_times
    ]))
    .map_err(|error| error.to_string())?;
    let (containment, _) =
        channel_coverage(rows, start, end, &upper, &lower, cfg.fit_atr * a).map_err(error_text)?;
    let pattern = Pattern {
        pattern_id: identity,
        kind,
        direction: "neutral",
        rule: rule.to_string(),
        anchor: rows[start].time,
        discovered: rows[end].time,
        upper,
        lower,
        apex,
        start_width: width,
        atr: a,
        fit_tolerance: cfg.fit_atr,
        minimum_containment: cfg.containment,
        max_outside_run: cfg.max_outside_run,
        pivot_high_times: high.iter().map(|(index, _)| rows[*index].time).collect(),
        pivot_low_times: low.iter().map(|(index, _)| rows[*index].time).collect(),
        contact_count: high.len() + low.len(),
        containment,
        start,
        confirmed: None,
        terminal: None,
        retested: false,
        failed: false,
        status: "forming",
        reason: None,
    };
    if !channel_valid(&pattern, rows, end)? {
        return Ok(None);
    }
    Ok(Some(pattern))
}

/// 원본 `crossing`.
fn crossing(row: &Candle, displayed: &Value) -> Result<Option<&'static str>, String> {
    let close = row.close_f64();
    if close > numeric(displayed, "upTrigger")? {
        Ok(Some("up"))
    } else if close < numeric(displayed, "downTrigger")? {
        Ok(Some("down"))
    } else {
        Ok(None)
    }
}

/// 원본 `whipsaw`.
fn whipsaw(row: &Candle, displayed: &Value) -> Result<bool, String> {
    Ok(row.high_f64() > numeric(displayed, "upTrigger")?
        && row.low_f64() < numeric(displayed, "downTrigger")?)
}

fn direction_of(text: &str) -> Result<Direction, String> {
    match text {
        "up" => Ok(Direction::Up),
        "down" => Ok(Direction::Down),
        _ => Err("invalid-direction".into()),
    }
}

/// 원본 `emit`. 사건 키는 `present` 뒤에 붙는다.
fn emit(
    pattern: &Pattern,
    rows: &[Candle],
    index: usize,
    kind: &str,
    timeframe: Timeframe,
    rule: &str,
) -> Result<Value, String> {
    let mut event = pattern.present(rows, index, Some(kind), None)?;
    let identity = revision(&json!([
        pattern.pattern_id,
        kind,
        rows[index].time.to_value(),
        rule
    ]))
    .map_err(|error| error.to_string())?;
    let object = event
        .as_object_mut()
        .ok_or_else(|| "invalid-event-object".to_string())?;
    object.insert("eventType".into(), json!(kind));
    object.insert("confirmedBarTime".into(), rows[index].time.to_value());
    object.insert("eventId".into(), json!(identity));
    if timeframe != Timeframe::D {
        object.insert("timeframe".into(), json!(timeframe.as_str()));
    }
    Ok(event)
}

/// 표시 목록의 원본 `rank`.
fn rank(status: &str) -> u8 {
    match status {
        "confirmed" | "retested" => 0,
        "breakout-pending" => 1,
        "forming" => 2,
        "paused" => 3,
        "failed" => 4,
        "expired" => 5,
        _ => 6,
    }
}

/// 원본 `analyze`의 가족 부분. 봉은 공통 입구가 이미 검증했다.
#[allow(clippy::too_many_arguments)]
fn compute(
    rows: &[Candle],
    symbol: &str,
    timeframe: Timeframe,
    cutoff: Option<BarTime>,
    provisional: bool,
    cfg: &Thresholds,
    rule: &str,
) -> Result<Value, String> {
    let atr = atr14(rows);
    let pivots = PivotPrefix::new(rows);
    let mut timeline = Vec::with_capacity(rows.len());
    let mut events = Vec::new();
    let mut history: Vec<Pattern> = Vec::new();
    let mut active: Option<usize> = None;
    let mut blocked: i64 = -1;
    for (index, row) in rows.iter().enumerate() {
        let confirmed = cutoff.is_some_and(|cutoff| row.time <= cutoff);
        if confirmed {
            if let Some(current) = active {
                let pattern = &history[current];
                let expired = pattern
                    .confirmed
                    .is_some_and(|at| index as i64 - at as i64 > 10);
                if pattern.terminal.is_some() || expired {
                    let stop = pattern
                        .terminal
                        .or(pattern.confirmed)
                        .ok_or_else(|| "invalid-active-pattern".to_string())?;
                    blocked = blocked.max(stop as i64);
                    active = None;
                }
            }
            if active.is_none() {
                let (highs, lows) = pivots.through(index);
                let from = 14_i64.max(blocked + 1).max(index as i64 - 59);
                let to = index as i64 - cfg.triangle_min as i64 + 2;
                for start in from..to {
                    if let Some(pattern) = candidate(
                        rows,
                        &atr,
                        start as usize,
                        index,
                        &highs,
                        &lows,
                        symbol,
                        timeframe,
                        cfg,
                        rule,
                    )? {
                        history.push(pattern);
                        active = Some(history.len() - 1);
                        break;
                    }
                }
            }
            if let Some(current) = active {
                let pattern = &mut history[current];
                if let Some(at) = pattern.confirmed {
                    let age = index as i64 - at as i64;
                    if (1..=10).contains(&age) && !pattern.failed {
                        let displayed = pattern.present(rows, index, None, None)?;
                        let kind = retest_event(
                            RetestPattern {
                                direction: direction_of(pattern.direction)?,
                                atr14_previous: pattern.atr,
                                retested: pattern.retested,
                            },
                            row,
                            Displayed {
                                boundary: numeric(&displayed, "boundary")?,
                                trigger_price: numeric(&displayed, "triggerPrice")?,
                                invalidation_price: numeric(&displayed, "invalidationPrice")?,
                            },
                        );
                        if let Some(kind) = kind {
                            let status = match kind {
                                Retest::Failed => {
                                    pattern.failed = true;
                                    "failed"
                                }
                                Retest::Retested => {
                                    pattern.retested = true;
                                    "retested"
                                }
                            };
                            pattern.status = status;
                            events.push(emit(pattern, rows, index, status, timeframe, rule)?);
                        }
                    }
                } else {
                    let displayed = pattern.present(rows, index, None, None)?;
                    let direction = crossing(row, &displayed)?;
                    let prefix = if direction.is_some() {
                        index - 1
                    } else {
                        index
                    };
                    let two_sided = whipsaw(row, &displayed)?;
                    if (index as f64) < pattern.apex
                        && (two_sided || !channel_valid(pattern, rows, prefix)?)
                    {
                        pattern.status = "failed";
                        pattern.reason = Some(if two_sided {
                            "two-sided-range"
                        } else {
                            "channel-containment"
                        });
                        pattern.terminal = Some(index);
                    } else if index as f64 >= pattern.apex || index - pattern.start + 1 > 60 {
                        pattern.status = "expired";
                        pattern.reason = Some(if index as f64 >= pattern.apex {
                            "apex-reached"
                        } else {
                            "structure-over-60"
                        });
                        pattern.terminal = Some(pattern.start.max(index - 1));
                    } else if let Some(direction) = direction {
                        pattern.status = "confirmed";
                        pattern.direction = direction;
                        pattern.confirmed = Some(index);
                        events.push(emit(pattern, rows, index, "confirmed", timeframe, rule)?);
                    }
                }
            }
        }
        let mut displayed: Vec<(u8, BarTime, Value)> = Vec::new();
        for pattern in &history {
            if pattern
                .confirmed
                .is_some_and(|at| index as i64 - at as i64 > 10)
            {
                continue;
            }
            if pattern
                .terminal
                .is_some_and(|at| index as i64 - at as i64 > 2)
            {
                continue;
            }
            let mut view = pattern.present(rows, index, None, None)?;
            if !confirmed && pattern.confirmed.is_none() && pattern.terminal.is_none() {
                let direction = crossing(row, &view)?;
                let prefix = if direction.is_some() {
                    index - 1
                } else {
                    index
                };
                let invalid = index as f64 >= pattern.apex
                    || index - pattern.start + 1 > 60
                    || whipsaw(row, &view)?
                    || !channel_valid(pattern, rows, prefix)?;
                let status =
                    if provisional && index == rows.len() - 1 && direction.is_some() && !invalid {
                        "breakout-pending"
                    } else if provisional && !invalid {
                        "forming"
                    } else {
                        "paused"
                    };
                if status == "breakout-pending" {
                    view = pattern.present(rows, index, Some(status), direction)?;
                } else {
                    let object = view
                        .as_object_mut()
                        .ok_or_else(|| "invalid-view-object".to_string())?;
                    object.insert("status".into(), json!(status));
                }
                let object = view
                    .as_object_mut()
                    .ok_or_else(|| "invalid-view-object".to_string())?;
                object.insert("provisionalInvalidation".into(), json!(invalid));
            }
            let status = view["status"].as_str().unwrap_or("");
            displayed.push((rank(status), pattern.discovered, view));
        }
        displayed.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        let patterns: Vec<Value> = displayed
            .into_iter()
            .take(1)
            .map(|(_, _, view)| view)
            .collect();
        let status = if !patterns.is_empty() || index >= 30 {
            "ready"
        } else {
            "insufficient-data"
        };
        timeline.push(json!({
            "barTime": row.time.to_value(),
            "confirmed": confirmed,
            "status": status,
            "patterns": patterns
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
        "events": events
    }))
}
