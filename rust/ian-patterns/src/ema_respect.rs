use crate::common::{ema, time, Context, Detector};
use serde::Serialize;
use serde_json::{json, Value};

pub const RULE: &str = "ian-ema-respect-v1";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub time: Value,
    pub key_ema: usize,
    pub ema: f64,
    pub respect_count: usize,
    pub respected: bool,
    pub bounced: bool,
    pub confirmed: bool,
}

pub(crate) fn calculate(ctx: &Context<'_>) -> Detector<Point> {
    let mut out = Detector::new(RULE);
    for period in [20, 50] {
        let values = ema(ctx, period);
        let mut count = 0;
        let mut touching = false;
        for i in 0..ctx.rows.len() {
            if i == ctx.starts[i] {
                count = 0;
                touching = false;
            }
            let Some((value, a)) = values[i].zip(ctx.previous_atr(i)) else {
                continue;
            };
            let previous = values[i - 1].unwrap_or(value);
            let trend = value > previous && ctx.rows[i - 1].close_f64() > previous;
            let touch = (ctx.rows[i].low_f64() - value).abs() <= ctx.cfg.ema_tolerance_atr * a;
            let bounce = trend
                && touch
                && !touching
                && ctx.rows[i].close_f64() > value
                && ctx.rows[i].close_f64() > ctx.rows[i].open_f64();
            if ctx.rows[i].close_f64() < value - ctx.cfg.ema_tolerance_atr * a {
                count = 0;
            }
            if bounce {
                count += 1;
            }
            touching = touch;
            let respected = count >= ctx.cfg.ema_min_bounces
                && ctx.rows[i].close_f64() > value
                && value > previous;
            if bounce && respected && ctx.confirmed(i) {
                out.events.push(ctx.event(
                    RULE,
                    "ema_respect",
                    i,
                    json!({"keyEma": period, "ema": value, "respectCount": count}),
                ));
            }
            out.points.push(Point {
                time: time(ctx.rows[i].time),
                key_ema: period,
                ema: value,
                respect_count: count,
                respected,
                bounced: bounce,
                confirmed: ctx.confirmed(i),
            });
        }
    }
    out
}
