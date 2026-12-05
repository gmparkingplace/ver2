//! `scripts/flag_patterns.py::analyze`의 순수 Rust 이식. 외부 자료·저장소를 읽지 않는다.
#![forbid(unsafe_code)]

use chart_market_store::revision;
use chart_pattern_engine::{
    atr14, channel_coverage, fit, line, retest_event, volume_evidence, BarTime, Candle, Direction, Displayed,
    JsonParams, Line, PivotPrefix, Retest, RetestPattern, Timeframe,
};
use chart_pattern_profiles::Thresholds;
use serde_json::{json, Number, Value};
use std::collections::HashSet;

/// 입력 검증·프로필·분봉 구간 병합은 공통 프로필 실행기에 위임한다.
pub fn analyze(candles: &Value, params: JsonParams<'_>) -> Result<Value, String> {
    chart_pattern_profiles::run(candles, params, "flag", compute)
}

struct Pattern {
    data: Value,
    start: usize,
    pole: usize,
    direction: Direction,
    upper: Line,
    lower: Line,
    atr: f64,
    move_size: f64,
    status: &'static str,
    confirmed: Option<usize>,
    retested: bool,
    failed: bool,
}

impl Pattern {
    fn status(&mut self, status: &'static str) {
        self.status = status;
        self.data["status"] = json!(status);
    }

    fn retracement(&self, rows: &[Candle], end: usize) -> Value {
        let extreme = rows[self.start..=end].iter().fold(
            if self.direction == Direction::Up { f64::INFINITY } else { f64::NEG_INFINITY },
            |value, row| {
                if self.direction == Direction::Up {
                    value.min(row.low_f64())
                } else {
                    value.max(row.high_f64())
                }
            },
        );
        let pole_end = rows[self.start - 1].close_f64();
        let ratio =
            if self.direction == Direction::Up { pole_end - extreme } else { extreme - pole_end } / self.move_size;
        // Python max(0, ratio)는 동률과 음수에서 첫 정수 0을 그대로 반환한다.
        if ratio <= 0.0 {
            json!(0)
        } else {
            json!(ratio)
        }
    }

    fn present(&self, rows: &[Candle], end: usize) -> Result<Value, String> {
        let display_end = self.confirmed.unwrap_or(end);
        let upper = line(&self.upper, display_end as f64);
        let lower = line(&self.lower, display_end as f64);
        let sign = self.direction.sign();
        let (boundary, other) = if sign == 1.0 { (upper, lower) } else { (lower, upper) };
        let (rvol, evidence) = volume_evidence(rows, end).map_err(err)?;
        if ![
            upper,
            lower,
            line(&self.upper, self.start as f64),
            line(&self.lower, self.start as f64),
            boundary + sign * 0.1 * self.atr,
            other - sign * 0.1 * self.atr,
        ]
        .iter()
        .all(|n| n.is_finite())
            || rvol.is_some_and(|n| !n.is_finite())
        {
            return Err("non-finite-result".into());
        }
        let point = |index: usize, price: f64| json!({"time": rows[index].time.to_value(), "price": price});
        let geometry = json!({
            "kind": "channel",
            "points": [point(self.start, line(&self.upper, self.start as f64)), point(display_end, upper),
                       point(display_end, lower), point(self.start, line(&self.lower, self.start as f64))],
            "pole": [{"time": rows[self.pole].time.to_value(), "price": rows[self.pole].close},
                     {"time": rows[self.start-1].time.to_value(), "price": rows[self.start-1].close}]
        });
        let mut out = self.data.clone();
        let fields = json!({
            "barTime": rows[end].time.to_value(), "close": rows[end].close,
            "boundary": boundary, "triggerPrice": boundary + sign * 0.1 * self.atr,
            "invalidationPrice": other - sign * 0.1 * self.atr,
            "upperPrice": upper, "lowerPrice": lower, "geometry": geometry,
            "adjustmentBars": display_end-self.start+1, "rvol20Previous": rvol,
            "volumeEvidence": evidence, "retracementRatio": self.retracement(rows, display_end)
        });
        extend(&mut out, fields)?;
        Ok(out)
    }

    fn invalid(&self, rows: &[Candle], end: usize, display: &Value, cfg: &Thresholds) -> Result<bool, String> {
        let sign = self.direction.sign();
        let crossing = sign * (rows[end].close_f64() - numeric(display, "triggerPrice")?) > 0.0;
        let check_end = if crossing && end > self.start { end - 1 } else { end };
        let (covered, run) =
            channel_coverage(rows, self.start, check_end, &self.upper, &self.lower, cfg.fit_atr * self.atr)
                .map_err(err)?;
        Ok(covered < cfg.containment
            || cfg.max_outside_run != 0 && run > cfg.max_outside_run
            || self.retracement(rows, end).as_f64().ok_or("non-finite-result")? > cfg.retracement
            || sign * (rows[end].close_f64() - numeric(display, "invalidationPrice")?) < 0.0
            || numeric(display, "upperPrice")? <= numeric(display, "lowerPrice")?)
    }
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn numeric(value: &Value, key: &str) -> Result<f64, String> {
    value[key].as_f64().filter(|n| n.is_finite()).ok_or_else(|| "non-finite-result".into())
}

fn extend(out: &mut Value, fields: Value) -> Result<(), String> {
    let object = out.as_object_mut().ok_or("invalid-result-object")?;
    let fields = fields.as_object().ok_or("invalid-result-object")?;
    object.extend(fields.iter().map(|(key, value)| (key.clone(), value.clone())));
    Ok(())
}

// 원본의 정수 차는 정수 표기로 남긴다. 산술 계산은 공통 엔진과 같은 f64다.
fn move_value(a: &Number, b: &Number, fallback: f64) -> Value {
    let integer = |n: &Number| {
        let text = n.as_str();
        if text.contains(['.', 'e', 'E']) {
            None
        } else {
            text.parse::<i128>().ok()
        }
    };
    integer(a)
        .zip(integer(b))
        .and_then(|(a, b)| a.checked_sub(b))
        .and_then(i128::checked_abs)
        .and_then(|n| n.to_string().parse::<Number>().ok())
        .map(Value::Number)
        .unwrap_or_else(|| json!(fallback))
}

#[allow(clippy::too_many_arguments)]
fn candidate(
    rows: &[Candle],
    atr: &[Option<f64>],
    start: usize,
    end: usize,
    high: &[(usize, f64)],
    low: &[(usize, f64)],
    symbol: &str,
    tf: Timeframe,
    cfg: &Thresholds,
    rule: &str,
) -> Result<Option<Pattern>, String> {
    let mut choice: Option<(f64, usize, usize, f64)> = None;
    for count in 3..=10 {
        let Some(pole) = start.checked_sub(count).filter(|pole| *pole >= 14) else {
            continue;
        };
        let delta = rows[start - 1].close_f64() - rows[pole].close_f64();
        if atr[pole - 1].is_some_and(|a| a != 0.0 && delta.abs() >= cfg.pole_atr * a)
            && choice.is_none_or(|(movement, _, _, _)| delta.abs() > movement)
        {
            choice = Some((delta.abs(), count, pole, delta));
        }
    }
    let Some((movement, count, pole, delta)) = choice else {
        return Ok(None);
    };
    let direction = if delta > 0.0 { Direction::Up } else { Direction::Down };
    let sign = direction.sign();
    let previous_atr = atr[start - 1].ok_or("missing-atr")?;
    if sign * (rows[start].close_f64() - rows[start - 1].close_f64()) > 0.5 * previous_atr {
        return Ok(None);
    }
    let select = |points: &[(usize, f64)]| {
        points.iter().copied().filter(|(i, _)| start <= *i && *i <= end - 2).collect::<Vec<_>>()
    };
    let high = select(high);
    let low = select(low);
    if high.len() < 2 || low.len() < 2 {
        return Ok(None);
    }
    let Some(a) = atr[end - 1].filter(|a| *a > 0.0) else {
        return Ok(None);
    };
    let model =
        |points: &[(usize, f64)]| fit(&points.iter().map(|(i, v)| (*i as f64, *v)).collect::<Vec<_>>()).map_err(err);
    let upper = model(&high)?;
    let lower = model(&low)?;
    if [upper, lower].iter().any(|model| sign * model.slope > cfg.flag_slope * a)
        || (upper.slope - lower.slope).abs() > cfg.parallel_atr * a
        || [(&high, upper), (&low, lower)]
            .iter()
            .any(|(points, model)| points.iter().any(|(i, v)| (v - line(model, *i as f64)).abs() > cfg.fit_atr * a))
        || (start..=end).any(|i| line(&upper, i as f64) <= line(&lower, i as f64))
    {
        return Ok(None);
    }
    let (contained, run) = channel_coverage(rows, start, end, &upper, &lower, cfg.fit_atr * a).map_err(err)?;
    if contained < cfg.containment || cfg.max_outside_run != 0 && run > cfg.max_outside_run {
        return Ok(None);
    }
    let times = |points: &[(usize, f64)]| points.iter().map(|(i, _)| rows[*i].time.to_value()).collect::<Vec<_>>();
    let high_times = times(&high);
    let low_times = times(&low);
    let kind = if direction == Direction::Up { "bull-flag" } else { "bear-flag" };
    let ident = revision(&json!([
        symbol,
        tf.as_str(),
        kind,
        rule,
        rows[pole].time.to_value(),
        rows[start].time.to_value(),
        high_times,
        low_times
    ]))
    .map_err(err)?;
    let pole_volume = rows[pole..start].iter().map(Candle::volume_f64).sum::<f64>() / count as f64;
    let adj_volume = rows[start..=end].iter().map(Candle::volume_f64).sum::<f64>() / (end - start + 1) as f64;
    if !pole_volume.is_finite() || !adj_volume.is_finite() {
        return Err("non-finite-result".into());
    }
    let data = json!({
        "patternId": ident, "type": kind, "direction": direction.as_str(), "ruleVersion": rule,
        "poleStartTime": rows[pole].time.to_value(), "poleStartPrice": rows[pole].close,
        "poleEndTime": rows[start-1].time.to_value(), "poleEndPrice": rows[start-1].close,
        "poleMove": move_value(&rows[start-1].close,&rows[pole].close,movement), "poleAtr": atr[pole-1],
        "adjustmentStartTime": rows[start].time.to_value(), "discoveredTime": rows[end].time.to_value(),
        "upper": {"slope": upper.slope, "intercept": upper.intercept},
        "lower": {"slope": lower.slope, "intercept": lower.intercept},
        "atr14Previous": a, "anchorTime": rows[start].time.to_value(),
        "fitToleranceAtr": cfg.fit_atr, "minimumContainment": cfg.containment,
        "maxOutsideRun": cfg.max_outside_run, "maxRetracement": cfg.retracement, "maxAdjustmentBars": cfg.flag_max,
        "pivotHighTimes": high_times, "pivotLowTimes": low_times, "containment": contained,
        "adjustmentVolumeRatio": if pole_volume != 0.0 { Some(adj_volume/pole_volume) } else { None }, "status": "forming"
    });
    let pattern = Pattern {
        data,
        start,
        pole,
        direction,
        upper,
        lower,
        atr: a,
        move_size: movement,
        status: "forming",
        confirmed: None,
        retested: false,
        failed: false,
    };
    if pattern.retracement(rows, end).as_f64().ok_or("non-finite-result")? > cfg.retracement {
        return Ok(None);
    }
    Ok(Some(pattern))
}

fn emit(
    pattern: &Pattern,
    rows: &[Candle],
    end: usize,
    kind: &str,
    tf: Timeframe,
    rule: &str,
) -> Result<Value, String> {
    let mut event = pattern.present(rows, end)?;
    event["status"] = json!(kind);
    let id = revision(&json!([pattern.data["patternId"], kind, rows[end].time.to_value(), rule])).map_err(err)?;
    extend(&mut event, json!({"eventType":kind,"confirmedBarTime":rows[end].time.to_value(),"eventId":id}))?;
    if tf != Timeframe::D {
        event["timeframe"] = json!(tf.as_str());
    }
    Ok(event)
}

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

#[allow(clippy::too_many_arguments)]
fn compute(
    rows: &[Candle],
    symbol: &str,
    tf: Timeframe,
    cutoff: Option<BarTime>,
    provisional: bool,
    cfg: &Thresholds,
    rule: &str,
) -> Result<Value, String> {
    let atr = atr14(rows);
    let pivots = PivotPrefix::new(rows);
    let mut patterns: Vec<Pattern> = Vec::new();
    let mut timeline = Vec::with_capacity(rows.len());
    let mut events = Vec::new();
    let mut seen = HashSet::new();
    for (i, row) in rows.iter().enumerate() {
        let confirmed = cutoff.is_some_and(|cutoff| row.time <= cutoff);
        if confirmed {
            let (high, low) = pivots.through(i);
            for start in 17.max((i + 1).saturating_sub(cfg.flag_max))..i.saturating_sub(3) {
                if seen.contains(&start) {
                    continue;
                }
                if let Some(pattern) = candidate(rows, &atr, start, i, &high, &low, symbol, tf, cfg, rule)? {
                    if !patterns.iter().any(|p| {
                        p.direction == pattern.direction
                            && (p.status == "forming" || p.confirmed.is_some_and(|at| i - at <= 10 && !p.failed))
                    }) {
                        seen.insert(start);
                        patterns.push(pattern);
                    }
                }
            }
            for pattern in &mut patterns {
                if let Some(at) = pattern.confirmed {
                    if (1..=10).contains(&(i - at)) && !pattern.failed {
                        let display = pattern.present(rows, i)?;
                        let kind = retest_event(
                            RetestPattern {
                                direction: pattern.direction,
                                atr14_previous: pattern.atr,
                                retested: pattern.retested,
                            },
                            row,
                            Displayed {
                                boundary: numeric(&display, "boundary")?,
                                trigger_price: numeric(&display, "triggerPrice")?,
                                invalidation_price: numeric(&display, "invalidationPrice")?,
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
                            pattern.status(status);
                            events.push(emit(pattern, rows, i, status, tf, rule)?);
                        }
                    }
                    continue;
                }
                if matches!(pattern.status, "failed" | "expired") {
                    continue;
                }
                let display = pattern.present(rows, i)?;
                if pattern.invalid(rows, i, &display, cfg)? {
                    pattern.status("failed");
                    pattern.data["reason"] = json!("structure-invalidated");
                    continue;
                }
                if i - pattern.start + 1 > cfg.flag_max {
                    pattern.status("expired");
                    pattern.data["reason"] = json!(format!("adjustment-over-{}", cfg.flag_max));
                    continue;
                }
                if pattern.direction.sign() * (row.close_f64() - numeric(&display, "triggerPrice")?) > 0.0 {
                    pattern.status("confirmed");
                    pattern.confirmed = Some(i);
                    events.push(emit(pattern, rows, i, "confirmed", tf, rule)?);
                }
            }
        }
        let mut displayed = Vec::new();
        for pattern in &patterns {
            if pattern.confirmed.is_some_and(|at| i - at > 10) {
                continue;
            }
            if matches!(pattern.status, "failed" | "expired") && i - pattern.start > cfg.flag_max + 2 {
                continue;
            }
            let mut display = pattern.present(rows, i)?;
            if !confirmed && pattern.confirmed.is_none() && pattern.status == "forming" {
                let invalid = pattern.invalid(rows, i, &display, cfg)? || i - pattern.start + 1 > cfg.flag_max;
                let crossing = pattern.direction.sign() * (row.close_f64() - numeric(&display, "triggerPrice")?) > 0.0;
                display["status"] = json!(if provisional && i == rows.len() - 1 && !invalid && crossing {
                    "breakout-pending"
                } else if provisional && !invalid {
                    "forming"
                } else {
                    "paused"
                });
                display["provisionalInvalidation"] = json!(invalid);
            }
            displayed.push((pattern.start, pattern.direction, display));
        }
        displayed.sort_by(|a, b| {
            rank(a.2["status"].as_str().unwrap_or(""))
                .cmp(&rank(b.2["status"].as_str().unwrap_or("")))
                .then_with(|| b.0.cmp(&a.0))
        });
        let mut directions = Vec::new();
        let chosen = displayed
            .into_iter()
            .filter_map(|(_, direction, value)| {
                if directions.contains(&direction) {
                    None
                } else {
                    directions.push(direction);
                    Some(value)
                }
            })
            .collect::<Vec<_>>();
        let status = if !chosen.is_empty() || i >= 30 { "ready" } else { "insufficient-data" };
        timeline
            .push(json!({"barTime": row.time.to_value(),"confirmed": confirmed,"status": status,"patterns": chosen}));
    }
    let out = json!({"symbol": symbol,"timeframe": tf.as_str(),"ruleVersion": rule,"levels": {},"configId": rule,
                    "confirmedThrough": cutoff.map(BarTime::to_value),"timeline": timeline,"events": events});
    // json!의 비유한 수 null 변환을 성공으로 오인하지 않도록 전체 계산도 확인한다.
    if atr.iter().flatten().any(|v| !v.is_finite())
        || patterns.iter().any(|p| {
            ![p.upper.slope, p.upper.intercept, p.lower.slope, p.lower.intercept, p.atr, p.move_size]
                .iter()
                .all(|v| v.is_finite())
        })
    {
        return Err("non-finite-result".into());
    }
    Ok(out)
}
