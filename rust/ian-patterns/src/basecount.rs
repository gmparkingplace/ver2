use crate::common::{time, Context, Detector};
use crate::{ema_respect, tight3, BarTime, Candle, Params, Timeframe};
use chrono::Datelike;
use serde::Serialize;
use serde_json::{json, Value};

pub const RULE: &str = "ian-basecount-v1";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub time: Value,
    pub initiation_time: Value,
    pub base: usize,
    pub upper: f64,
    pub lower: f64,
    pub mature: bool,
    pub sweet_spot: bool,
    pub weekly_base: Option<usize>,
    pub htf_ltf_confluence: bool,
    pub confirmed: bool,
}

#[derive(Clone)]
struct State {
    initiation: usize,
    base: usize,
    upper: f64,
    lower: f64,
    clustered: bool,
    broken: bool,
    after: usize,
}

/// 첫 20봉 신고가 종가 돌파를 B0 시작으로 삼고, 같은 높이 고점 피벗 두 개와
/// 그 사이 저점이 확인되면 횡보를 고정한다. 상단 종가 돌파 뒤 새 클러스터에서만
/// 카운트를 올린다. 하단 종가 이탈은 추세 종료로 초기화한다.
fn sequence(ctx: &Context<'_>) -> Vec<Option<State>> {
    let mut points = Vec::with_capacity(ctx.rows.len());
    let mut active: Option<State> = None;
    for i in 0..ctx.rows.len() {
        if i == ctx.starts[i] {
            active = None;
        }
        let Some(a) = ctx.previous_atr(i) else {
            points.push(None);
            continue;
        };
        if active.as_ref().is_some_and(|s| {
            s.clustered && ctx.rows[i].close_f64() < s.lower - ctx.cfg.base_cluster_atr * a
        }) {
            active = None;
        }
        if active.is_none()
            && i - ctx.starts[i] >= 20
            && ctx.rows[i].close_f64()
                > ctx.rows[i - 20..i]
                    .iter()
                    .map(Candle::high_f64)
                    .fold(f64::NEG_INFINITY, f64::max)
        {
            active = Some(State {
                initiation: i,
                base: 0,
                upper: ctx.rows[i].high_f64(),
                lower: ctx.rows[i].low_f64(),
                clustered: false,
                broken: false,
                after: i,
            });
        }
        if let Some(s) = &mut active {
            if s.clustered
                && !s.broken
                && ctx.rows[i].close_f64() > s.upper + ctx.cfg.base_cluster_atr * a
            {
                s.broken = true;
                s.after = i;
            }
            if !s.clustered || s.broken {
                let (highs, lows) = ctx.pivots(i);
                let highs: Vec<_> = highs.into_iter().filter(|(j, _)| *j >= s.after).collect();
                let mut cluster = None;
                for pair in highs.windows(2) {
                    let [(first, p), (last, q)] = pair else {
                        continue;
                    };
                    if (p - q).abs() > ctx.cfg.base_cluster_atr * a {
                        continue;
                    }
                    let low = lows
                        .iter()
                        .filter(|(j, _)| first < j && j < last)
                        .map(|(_, p)| *p)
                        .min_by(f64::total_cmp);
                    if let Some(low) = low {
                        cluster = Some((p.max(*q), low));
                    }
                }
                if let Some((upper, lower)) = cluster {
                    if s.broken {
                        s.base += 1;
                    }
                    s.upper = upper;
                    s.lower = lower;
                    s.clustered = true;
                    s.broken = false;
                }
            }
        }
        points.push(active.clone());
    }
    points
}

/// 일봉을 ISO 달력 주로 집계한다. 다음 주의 첫 확정 일봉을 본 시점에만 전주를
/// 사용할 수 있다. 마지막 진행 주를 완성된 주봉으로 가정하지 않는다.
fn weekly(ctx: &Context<'_>) -> Result<Vec<(BarTime, Option<usize>)>, String> {
    if ctx.params.timeframe != Timeframe::D {
        return Ok(Vec::new());
    }
    let mut rows: Vec<Candle> = Vec::new();
    let mut available = Vec::new();
    let mut group: Option<Candle> = None;
    let mut week = None;
    for (i, row) in ctx.rows.iter().enumerate() {
        if !ctx.confirmed(i) {
            break;
        }
        let date = row.time.as_daily().ok_or("일봉 시각이 필요합니다")?;
        let current = date.iso_week();
        if week.is_some_and(|w| w != current) {
            rows.push(group.take().expect("이전 주 집계"));
            available.push(row.time);
        }
        if let Some(g) = &mut group {
            g.time = row.time;
            if row.high_f64() > g.high_f64() {
                g.high = row.high.clone();
            }
            if row.low_f64() < g.low_f64() {
                g.low = row.low.clone();
            }
            g.close = row.close.clone();
            g.volume = serde_json::Number::from_f64(g.volume_f64() + row.volume_f64())
                .ok_or("주봉 거래량 합계가 유한하지 않습니다")?;
        } else {
            group = Some(row.clone());
        }
        week = Some(current);
    }
    let params = Params {
        symbol: ctx.params.symbol,
        timeframe: Timeframe::D,
        confirmed_through: rows.last().map(|r| r.time),
        provisional: false,
        levels: ctx.params.levels,
    };
    let weekly_ctx = Context::new(&rows, params, ctx.cfg, ctx.config_id);
    Ok(sequence(&weekly_ctx)
        .iter()
        .zip(available)
        .map(|(s, t)| (t, s.as_ref().map(|s| s.base)))
        .collect())
}

pub(crate) fn calculate(
    ctx: &Context<'_>,
    tight: &Detector<tight3::Point>,
    ema: &Detector<ema_respect::Point>,
) -> Result<Detector<Point>, String> {
    let mut out = Detector::new(RULE);
    let weekly = weekly(ctx)?;
    let states = sequence(ctx);
    let tight_times: std::collections::HashSet<String> =
        tight.points.iter().map(|p| p.time.to_string()).collect();
    let respected_times: std::collections::HashSet<String> = ema
        .points
        .iter()
        .filter(|p| p.respected)
        .map(|p| p.time.to_string())
        .collect();
    let mut prior_base = None;
    let mut prior_sweet = false;
    for (i, s) in states.iter().enumerate() {
        let Some(s) = s else {
            prior_base = None;
            prior_sweet = false;
            continue;
        };
        let t = time(ctx.rows[i].time);
        let t_key = t.to_string();
        let sweet = s.base <= 2
            && tight_times.contains(&t_key)
            && respected_times.contains(&t_key);
        let weekly_base = weekly
            .iter()
            .rev()
            .find(|(at, _)| *at <= ctx.rows[i].time)
            .and_then(|(_, b)| *b);
        let point = Point {
            time: t,
            initiation_time: time(ctx.rows[s.initiation].time),
            base: s.base,
            upper: s.upper,
            lower: s.lower,
            mature: s.base >= 3,
            sweet_spot: sweet,
            weekly_base,
            htf_ltf_confluence: weekly_base.is_some_and(|w| s.base == w + 1),
            confirmed: ctx.confirmed(i),
        };
        if point.confirmed && prior_base != Some((s.initiation, s.base)) {
            out.events
                .push(ctx.event(RULE, "base_started", i, json!({"base": point})));
        }
        if point.confirmed && sweet && !prior_sweet {
            out.events
                .push(ctx.event(RULE, "sweet_spot", i, json!({"base": point})));
        }
        prior_base = Some((s.initiation, s.base));
        prior_sweet = sweet;
        out.points.push(point);
    }
    Ok(out)
}
