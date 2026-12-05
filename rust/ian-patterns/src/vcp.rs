use crate::common::{mean_volume, time, Context, Detector};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;

pub const RULE: &str = "ian-vcp-v1";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Contraction {
    pub high_index: usize,
    pub low_index: usize,
    pub upper: f64,
    pub lower: f64,
    pub range: f64,
    pub volume_mean: f64,
    pub prior_volume_mean: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub time: Value,
    pub contractions: Vec<Contraction>,
    pub upper: f64,
    pub lower: f64,
    pub status: &'static str,
    pub confirmed: bool,
}

pub(crate) fn calculate(ctx: &Context<'_>) -> Detector<Point> {
    let mut out = Detector::new(RULE);
    let mut completed = HashSet::new();
    for i in 0..ctx.rows.len() {
        if i - ctx.starts[i] < 25 {
            continue;
        }
        let (highs, lows) = ctx.pivots(i);
        let mut contractions: Vec<Contraction> = Vec::new();
        let mut used_low = None;
        for (h, upper) in highs {
            let Some(&(l, lower)) = lows.iter().find(|(l, _)| *l > h) else {
                continue;
            };
            if used_low.is_some_and(|j| h <= j) {
                continue;
            }
            used_low = Some(l);
            let range = upper - lower;
            if range <= 0.0 || h - ctx.starts[i] < 20 {
                continue;
            }
            let volume = mean_volume(&ctx.rows[h + 1..=l]);
            let prior = mean_volume(&ctx.rows[h - 20..h]);
            let contraction = Contraction {
                high_index: h,
                low_index: l,
                upper,
                lower,
                range,
                volume_mean: volume,
                prior_volume_mean: prior,
            };
            if contractions
                .last()
                .is_some_and(|p| range > p.range * ctx.cfg.contraction_ratio)
            {
                contractions.clear();
            }
            if contractions.is_empty() {
                // 첫 수축 이전 20봉 신고가 돌파가 추세 시작 증거다.
                let initiation = (ctx.starts[i] + 20..=h).any(|j| {
                    ctx.rows[j].close_f64()
                        > ctx.rows[j - 20..j]
                            .iter()
                            .map(|r| r.high_f64())
                            .fold(f64::NEG_INFINITY, f64::max)
                });
                if !initiation {
                    continue;
                }
            }
            contractions.push(contraction);
        }
        if contractions.len() < ctx.cfg.min_contractions {
            continue;
        }
        let last = contractions.last().expect("최소 세 수축");
        let key = last.low_index;
        if completed.contains(&key) {
            continue;
        }
        let upper = last.upper;
        let lower = last.lower;
        let volume_shrunk = contractions.iter().all(|c| {
            c.prior_volume_mean > 0.0
                && c.volume_mean <= ctx.cfg.contraction_volume_ratio * c.prior_volume_mean
        });
        if !volume_shrunk {
            continue;
        }
        // 피벗 우측 확인봉을 포함해 하단 이탈을 놓치지 않는다.
        let invalid = ctx.rows[key + 1..=i].iter().any(|r| r.low_f64() < lower);
        let crossing = ctx.rows[i].close_f64() > upper && ctx.rows[i - 1].close_f64() <= upper;
        let breakout = !invalid
            && crossing
            && ctx
                .rvol(i)
                .is_some_and(|r| r >= ctx.cfg.breakout_volume_ratio);
        let status = if invalid {
            "failed"
        } else if breakout && ctx.confirmed(i) {
            "confirmed"
        } else {
            "pending"
        };
        if breakout && ctx.confirmed(i) {
            out.events.push(ctx.event(RULE, "vcp_breakout", i, json!({"upper": upper, "lower": lower,
                "contractions": contractions, "contractionBars": contractions.iter().map(|c|
                    json!({"high": ctx.snapshot(c.high_index), "low": ctx.snapshot(c.low_index)})).collect::<Vec<_>>()})));
        }
        out.points.push(Point {
            time: time(ctx.rows[i].time),
            contractions,
            upper,
            lower,
            status,
            confirmed: ctx.confirmed(i),
        });
        if invalid || (breakout && ctx.confirmed(i)) {
            completed.insert(key);
        }
    }
    out
}
