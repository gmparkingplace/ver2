use crate::common::{ema, time, Context, Detector, Snapshot};
use serde::Serialize;
use serde_json::{json, Value};

pub const RULE: &str = "ian-parabolic-v1";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub time: Value,
    pub capitulation_time: Value,
    pub level: f64,
    pub cumulative_atr: f64,
    pub status: &'static str,
    pub confirmed: bool,
}

struct Pending {
    start: usize,
    level: f64,
    atr: f64,
    decline: f64,
    down_high: f64,
    above: usize,
    snapshot: Snapshot,
}

pub(crate) fn calculate(ctx: &Context<'_>) -> Detector<Point> {
    let mut out = Detector::new(RULE);
    let ema100 = ema(ctx, 100);
    let ema200 = ema(ctx, 200);
    let mut pending: Option<Pending> = None;
    for i in 0..ctx.rows.len() {
        if i == ctx.starts[i] {
            pending = None;
        }
        let row = &ctx.rows[i];
        if let Some(p) = &mut pending {
            let age = i - p.start;
            let max_age = ctx.cfg.recovery_bars * 2;
            p.above = if row.close_f64() > p.level {
                p.above + 1
            } else {
                0
            };
            let failed = row.close_f64() < p.level - 2.0 * p.atr || age > max_age;
            let reversal = !failed && (row.close_f64() > p.down_high || p.above >= 2);
            let confirmed = reversal && ctx.confirmed(i);
            let status = if failed || (!reversal && age == max_age) {
                "failed"
            } else if confirmed {
                "confirmed"
            } else {
                "pending"
            };
            out.points.push(Point {
                time: time(row.time),
                capitulation_time: time(ctx.rows[p.start].time),
                level: p.level,
                cumulative_atr: p.decline,
                status,
                confirmed: ctx.confirmed(i),
            });
            if confirmed {
                out.events.push(ctx.event(
                    RULE,
                    "parabolic_reversal",
                    i,
                    json!({"level": p.level,
                    "cumulativeAtr": p.decline, "capitulation": p.snapshot,
                    "previousDownHigh": p.down_high, "consecutiveClosesAbove": p.above}),
                ));
                pending = None;
            } else if status == "failed" {
                pending = None;
            } else if row.close_f64() < row.open_f64() {
                p.down_high = row.high_f64();
            }
            continue;
        }
        let n = ctx.cfg.parabolic_bars;
        if i - ctx.starts[i] < n {
            continue;
        }
        // 급락 자체가 ATR을 부풀려 판정을 숨기지 않도록 급락 직전 ATR을 고정한다.
        let Some(a) = ctx.atr[i - n].filter(|a| *a > 0.0) else {
            continue;
        };
        let decline = (row.close_f64() - ctx.rows[i - n].close_f64()) / a;
        if decline > -ctx.cfg.parabolic_total_atr
            && decline / (n as f64) > -ctx.cfg.parabolic_per_bar_atr
        {
            continue;
        }
        if !ctx
            .rvol(i)
            .is_some_and(|r| r >= ctx.cfg.capitulation_volume_ratio)
        {
            continue;
        }
        let mut levels = ctx.levels(i - 1);
        levels.extend([ema100[i - 1], ema200[i - 1]].into_iter().flatten());
        let Some(level) = levels
            .into_iter()
            .filter(|level| {
                row.low_f64() <= level + ctx.cfg.level_tolerance_atr * a
                    && row.high_f64() >= level - ctx.cfg.level_tolerance_atr * a
            })
            .min_by(|a, b| {
                (row.low_f64() - a)
                    .abs()
                    .total_cmp(&(row.low_f64() - b).abs())
            })
        else {
            continue;
        };
        out.points.push(Point {
            time: time(row.time),
            capitulation_time: time(row.time),
            level,
            cumulative_atr: decline,
            status: "pending",
            confirmed: ctx.confirmed(i),
        });
        pending = Some(Pending {
            start: i,
            level,
            atr: a,
            decline,
            down_high: row.high_f64(),
            above: usize::from(row.close_f64() > level),
            snapshot: ctx.snapshot(i),
        });
    }
    out
}
