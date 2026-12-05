//! 원본 이유 문구와 서술 근거. 근거는 패턴을 차단하거나 승격하지 않는다.
use crate::{
    f,
    geometry::{first, last, neckline},
    sum,
};
use serde_json::{json, Value};
pub const REASONS: &[(&str, &str)] = &[
    (
        "candidate-detected",
        "극점과 목선이 확인되어 후보로 기록했습니다.",
    ),
    (
        "breakout-confirmed",
        "종가가 기준가를 넘어 구조 확인 사건을 기록했습니다.",
    ),
    (
        "close-beyond-trigger",
        "종가가 기준가를 넘어 확인 조건을 충족했습니다.",
    ),
    (
        "close-at-trigger",
        "종가가 기준가와 같아 다음 확정 봉을 기다립니다.",
    ),
    (
        "close-short-of-trigger",
        "종가가 기준가에 미달해 아직 확인 전입니다.",
    ),
    (
        "close-back-inside-trigger",
        "확인 뒤 종가가 기준가 안쪽으로 돌아왔습니다.",
    ),
    (
        "volume-supported",
        "해당 봉 거래량이 직전 평균을 뚜렷이 넘었습니다.",
    ),
    (
        "volume-weak",
        "해당 봉 거래량이 직전 평균을 뚜렷이 넘지 않았습니다.",
    ),
    ("volume-unknown", "비교할 거래량 표본이 부족합니다."),
    (
        "volume-boosted-later",
        "확인 뒤 거래량을 동반한 재돌파가 나타났습니다.",
    ),
    ("prior-trend-up", "구조 형성 전 흐름은 상승이었습니다."),
    ("prior-trend-down", "구조 형성 전 흐름은 하락이었습니다."),
    (
        "prior-trend-flat",
        "구조 형성 전 흐름은 뚜렷하지 않았습니다.",
    ),
    (
        "prior-trend-unknown",
        "구조 형성 전 흐름을 판단할 봉이 부족합니다.",
    ),
    (
        "reversal-context",
        "형성 전 흐름과 반대 방향의 확인이라 반전 구조로 볼 수 있습니다.",
    ),
    (
        "continuation-risk",
        "형성 전 흐름과 같은 방향의 확인이라 추세 지속일 수 있습니다.",
    ),
    ("retest-in-progress", "기준선을 다시 시험하는 중입니다."),
    ("retest-held", "기준선 재시험 뒤 방향을 유지했습니다."),
    (
        "breakout-failed",
        "종가가 무효 기준을 넘어 구조가 무효화됐습니다.",
    ),
    ("candidate-invalidated", "확인 전에 구조가 무효화됐습니다."),
    ("candidate-expired", "확인 전 후보 기한이 끝났습니다."),
    ("tracking-expired", "확인 뒤 추적 기한이 끝났습니다."),
];
pub fn describe(code: &str) -> &str {
    REASONS
        .iter()
        .find(|(k, _)| *k == code)
        .map_or(code, |(_, v)| *v)
}
pub fn reasons(codes: &[String]) -> Value {
    json!(codes
        .iter()
        .map(|code| json!({"code":code,"text":describe(code)}))
        .collect::<Vec<_>>())
}
pub fn context(c: &Value) -> Vec<String> {
    let t = &c["base"]["priorTrend"];
    if t["available"] != true {
        return vec!["prior-trend-unknown".into()];
    }
    let mut out = vec![format!(
        "prior-trend-{}",
        t["direction"].as_str().unwrap_or("unknown")
    )];
    if t["reversalContext"] == true {
        out.push("reversal-context".into());
    } else if t["reversalContext"] == false {
        out.push("continuation-risk".into());
    }
    out
}
pub fn base(rows: &[Value], c: &Value) -> Value {
    let (start, end) = (first(c), last(c));
    let extreme = c["peaks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| f(&p[1]))
        .reduce(|a, b| {
            if f(&c["sign"]) < 0.0 {
                a.max(b)
            } else {
                a.min(b)
            }
        })
        .unwrap_or(0.0);
    let anchor = neckline(c, end);
    let gap = (extreme - f(&anchor)).abs();
    let extreme_value = c["peaks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| &p[1])
        .find(|p| f(p) == extreme);
    let gap_value = match (extreme_value.and_then(Value::as_i64), anchor.as_i64()) {
        (Some(a), Some(b)) => json!((i128::from(a) - i128::from(b)).abs()),
        _ => json!(gap),
    };
    let begin = start.saturating_sub(30);
    let count = start - begin;
    let mut trend = json!({"available":false,"bars":count,"returnPct":null,"slopePctPerBar":null,"direction":"unknown","reversalContext":null});
    if count >= 10 && f(&rows[begin]["close"]) > 0.0 {
        let ret = (f(&rows[start - 1]["close"]) - f(&rows[begin]["close"]))
            / f(&rows[begin]["close"])
            * 100.0;
        let xm = (count - 1) as f64 / 2.0;
        let ym = sum(rows[begin..start].iter().map(|r| f(&r["close"]))) / count as f64;
        let den = sum((0..count).map(|x| (x as f64 - xm).powi(2)));
        let slope = if den != 0.0 {
            sum((0..count).map(|x| (x as f64 - xm) * (f(&rows[begin + x]["close"]) - ym))) / den
        } else {
            0.0
        };
        let direction = if ret >= 2.0 {
            "up"
        } else if ret <= -2.0 {
            "down"
        } else {
            "flat"
        };
        let reversal = if direction == "flat" {
            Value::Null
        } else {
            json!(
                (f(&c["sign"]) < 0.0 && direction == "up")
                    || (f(&c["sign"]) > 0.0 && direction == "down")
            )
        };
        trend = json!({"available":true,"bars":count,"returnPct":ret,"slopePctPerBar":if ym!=0.0 {json!(slope/ym*100.0)} else {Value::Null},"direction":direction,"reversalContext":reversal});
    }
    let middle = (start + end) / 2;
    let m1 =
        sum(rows[start..=middle].iter().map(|r| f(&r["volume"]))) / (middle - start + 1) as f64;
    let m2 = sum(rows[middle + 1..=end].iter().map(|r| f(&r["volume"]))) / (end - middle) as f64;
    let ratio = if m1 > 0.0 {
        json!(m2 / m1)
    } else {
        Value::Null
    };
    let peaks = c["peaks"].as_array().cloned().unwrap_or_default();
    json!({"structureBars":c["spanBars"],"separations":peaks.windows(2).map(|p|super::geometry::idx(&p[1][0])-super::geometry::idx(&p[0][0])).collect::<Vec<_>>(),
        "depth":{"abs":gap_value,"pct":gap/extreme*100.0,"atr":gap/f(&c["atr0"])},"priorTrend":trend,
        "formationVolume":{"firstHalfMean":m1,"secondHalfMean":m2,"ratio":ratio,"status":if m1>0.0 {"measured"} else {"unknown"}}})
}
pub fn volume(rows: &[Value], index: usize) -> (Value, &'static str) {
    if index < 20 {
        return (Value::Null, "unknown");
    }
    let baseline = sum(rows[index - 20..index].iter().map(|r| f(&r["volume"]))) / 20.0;
    if baseline <= 0.0 {
        return (Value::Null, "unknown");
    }
    let ratio = f(&rows[index]["volume"]) / baseline;
    (
        json!(ratio),
        if ratio >= 1.2 { "supported" } else { "weak" },
    )
}
