use crate::common::{time, Context, Detector};
use crate::Candle;
use serde::Serialize;
use serde_json::{json, Value};

pub const RULE: &str = "ian-overheat-v1";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub time: Value,
    pub mult: f64,
    pub basis: &'static str,
    pub sma50: f64,
    pub atr14: f64,
    pub overheat: bool,
    pub cooled: bool,
    pub confirmed: bool,
}

pub(crate) fn calculate(ctx: &Context<'_>) -> Detector<Point> {
    let mut out = Detector::new(RULE);
    let mut armed = false;
    for i in 0..ctx.rows.len() {
        if i == ctx.starts[i] {
            armed = false;
        }
        if i - ctx.starts[i] < 49 {
            continue;
        }
        let Some(a) = ctx.atr[i].filter(|a| *a > 0.0) else {
            continue;
        };
        let sma = ctx.rows[i - 49..=i]
            .iter()
            .map(Candle::close_f64)
            .sum::<f64>()
            / 50.0;
        let mult = (ctx.rows[i].close_f64() - sma) / a;
        let hot = mult >= ctx.cfg.overheat_threshold();
        let cooled = armed && mult <= ctx.cfg.cool_threshold;
        if ctx.confirmed(i) && (hot && !armed || cooled) {
            out.events.push(ctx.event(RULE, if cooled { "overheat_cooled" } else { "overheat" }, i,
                json!({"mult": mult, "sma50": sma, "atr14": a, "threshold": ctx.cfg.overheat_threshold()})));
        }
        if hot {
            armed = true;
        } else if cooled {
            armed = false;
        }
        out.points.push(Point {
            time: time(ctx.rows[i].time),
            mult,
            basis: "SMA50",
            sma50: sma,
            atr14: a,
            overheat: hot,
            cooled,
            confirmed: ctx.confirmed(i),
        });
    }
    out
}
