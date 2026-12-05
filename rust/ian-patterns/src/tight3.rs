use crate::common::{time, Context, Detector};
use crate::Candle;
use serde::Serialize;
use serde_json::{json, Value};

pub const RULE: &str = "ian-tight3-v1";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub time: Value,
    pub start_time: Value,
    pub upper: f64,
    pub lower: f64,
    pub level: f64,
    pub confirmed: bool,
}

pub(crate) fn calculate(ctx: &Context<'_>) -> Detector<Point> {
    let mut out = Detector::new(RULE);
    for i in 0..ctx.rows.len() {
        if i - ctx.starts[i] < 2 {
            continue;
        }
        let Some(a) = ctx.previous_atr(i) else {
            continue;
        };
        if (i - 2..=i).any(|j| {
            ctx.atr[j].is_none_or(|a| {
                a <= 0.0
                    || ctx.rows[j].high_f64() - ctx.rows[j].low_f64() > ctx.cfg.tight_range_atr * a
            })
        }) {
            continue;
        }
        let low = ctx.rows[i - 2..=i]
            .iter()
            .map(Candle::low_f64)
            .fold(f64::INFINITY, f64::min);
        let high = ctx.rows[i - 2..=i]
            .iter()
            .map(Candle::high_f64)
            .fold(f64::NEG_INFINITY, f64::max);
        let Some(level) = ctx
            .levels(i)
            .into_iter()
            .filter(|p| (low - p).abs() <= ctx.cfg.level_tolerance_atr * a)
            .min_by(|a, b| (low - a).abs().total_cmp(&(low - b).abs()))
        else {
            continue;
        };
        let point = Point {
            time: time(ctx.rows[i].time),
            start_time: time(ctx.rows[i - 2].time),
            upper: high,
            lower: low,
            level,
            confirmed: ctx.confirmed(i),
        };
        if point.confirmed {
            out.events.push(ctx.event(
                RULE,
                "tight3",
                i,
                json!({"pattern": point,
                "bars": (i-2..=i).map(|j| ctx.snapshot(j)).collect::<Vec<_>>()}),
            ));
        }
        out.points.push(point);
    }
    out
}
