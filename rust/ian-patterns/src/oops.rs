use crate::common::{time, Context, Detector, Snapshot};
use serde::Serialize;
use serde_json::{json, Value};

pub const RULE: &str = "ian-oops-v1";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub time: Value,
    pub undercut_time: Value,
    pub level: f64,
    pub lod_stop: f64,
    pub status: &'static str,
    pub confirmed: bool,
}

struct Pending {
    start: usize,
    level: f64,
    atr: f64,
    lod: f64,
    last_down_high: f64,
    origin: Snapshot,
}

pub(crate) fn calculate(ctx: &Context<'_>) -> Detector<Point> {
    let mut out = Detector::new(RULE);
    let mut pending: Vec<Pending> = Vec::new();
    for i in 0..ctx.rows.len() {
        if i == ctx.starts[i] {
            pending.clear();
        }
        let row = &ctx.rows[i];
        pending.retain_mut(|p| {
            let age = i - p.start;
            p.lod = p.lod.min(row.low_f64());
            let failed = row.low_f64() < p.level - ctx.cfg.undercut_atr * p.atr
                || age > ctx.cfg.recovery_bars;
            let recovered = !failed
                && age >= 1
                && row.close_f64() > p.level
                && row.close_f64() > p.last_down_high;
            let status = if failed {
                "failed"
            } else if recovered {
                if ctx.confirmed(i) {
                    "confirmed"
                } else {
                    "pending"
                }
            } else if age == ctx.cfg.recovery_bars {
                "failed"
            } else {
                "pending"
            };
            out.points.push(Point {
                time: time(row.time),
                undercut_time: time(ctx.rows[p.start].time),
                level: p.level,
                lod_stop: p.lod,
                status,
                confirmed: ctx.confirmed(i),
            });
            if recovered && ctx.confirmed(i) {
                out.events.push(ctx.event(
                    RULE,
                    "oops_reversal",
                    i,
                    json!({"level": p.level, "lodStop": p.lod, "undercut": p.origin,
                        "previousDownHigh": p.last_down_high, "recoveryBars": age}),
                ));
            }
            if row.close_f64() < row.open_f64() {
                p.last_down_high = row.high_f64();
            }
            !failed && !(recovered && ctx.confirmed(i)) && age < ctx.cfg.recovery_bars
        });
        let Some(a) = ctx.previous_atr(i) else {
            continue;
        };
        if i == ctx.starts[i] {
            continue;
        }
        for level in ctx.levels(i - 1) {
            if ctx.rows[i - 1].low_f64() >= level
                && row.low_f64() < level
                && row.low_f64() >= level - ctx.cfg.undercut_atr * a
                && !pending.iter().any(|p| p.level == level)
            {
                out.points.push(Point {
                    time: time(row.time),
                    undercut_time: time(row.time),
                    level,
                    lod_stop: row.low_f64(),
                    status: "pending",
                    confirmed: ctx.confirmed(i),
                });
                pending.push(Pending {
                    start: i,
                    level,
                    atr: a,
                    lod: row.low_f64(),
                    last_down_high: if row.close_f64() < row.open_f64() {
                        row.high_f64()
                    } else {
                        ctx.rows[i - 1].high_f64()
                    },
                    origin: ctx.snapshot(i),
                });
            }
        }
    }
    out
}
