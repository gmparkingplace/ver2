//! 원본 frame의 `fib`·`levels` 꼬리. 핵심 지표·신호는 기존 producer가 계산한다.
use crate::{round, Bar};
use serde_json::{json, Map, Value};
fn rounded(n: f64) -> Value {
    if n.is_nan() {
        Value::Null
    } else {
        json!(round(n, 4))
    }
}
fn means(values: &[f64], window: usize) -> Vec<f64> {
    let mut output = vec![f64::NAN; values.len()];
    let (mut sum, mut add, mut remove) = (0.0, 0.0, 0.0);
    let mut count = 0;
    let mut same = 0;
    let mut last = f64::NAN;
    for (i, &n) in values.iter().enumerate() {
        if i >= window && !values[i - window].is_nan() {
            let y = -values[i - window] - remove;
            let next = sum + y;
            remove = (next - sum) - y;
            sum = next;
            count -= 1;
        }
        if !n.is_nan() {
            let y = n - add;
            let next = sum + y;
            add = (next - sum) - y;
            sum = next;
            count += 1;
            same = if n == last { same + 1 } else { 1 };
            last = n;
        }
        if count >= window {
            output[i] = if same >= count {
                last
            } else {
                sum / count as f64
            };
        }
    }
    output
}
pub(crate) fn append(out: &mut Value, bars: &[Bar]) {
    if bars.is_empty() {
        return;
    }
    let close: Vec<_> = bars.iter().map(|b| b.close).collect();
    let volume: Vec<_> = bars.iter().map(|b| b.volume).collect();
    let sma20 = means(&close, 20);
    let sma60 = means(&close, 60);
    let vol20 = means(&volume, 20);
    let mut gain = vec![f64::NAN; bars.len()];
    let mut loss = gain.clone();
    let mut tr = vec![f64::NAN; bars.len()];
    for i in 0..bars.len() {
        if i > 0 {
            let delta = close[i] - close[i - 1];
            gain[i] = delta.max(0.0);
            loss[i] = (-delta).max(0.0);
        }
        let previous = if i == 0 { f64::NAN } else { close[i - 1] };
        tr[i] = (bars[i].high - bars[i].low)
            .max((bars[i].high - previous).abs())
            .max((bars[i].low - previous).abs());
    }
    let mut ag = means(&gain, 14);
    let mut al = means(&loss, 14);
    let mut atr = means(&tr, 14);
    for i in 15..bars.len() {
        if !ag[i - 1].is_nan() && !gain[i].is_nan() {
            ag[i] = (ag[i - 1] * 13.0 + gain[i]) / 14.0;
            al[i] = (al[i - 1] * 13.0 + loss[i]) / 14.0;
        }
        if !atr[i - 1].is_nan() && !tr[i].is_nan() {
            atr[i] = (atr[i - 1] * 13.0 + tr[i]) / 14.0;
        }
    }
    let n = bars.len() - 1;
    let rsi = if al[n] == 0.0 {
        100.0
    } else {
        100.0 - 100.0 / (1.0 + ag[n] / al[n])
    };
    let dh = if n >= 20 {
        bars[n - 20..n]
            .iter()
            .map(|b| b.high)
            .fold(f64::NEG_INFINITY, f64::max)
    } else {
        f64::NAN
    };
    let dl = if n >= 10 {
        bars[n - 10..n]
            .iter()
            .map(|b| b.low)
            .fold(f64::INFINITY, f64::min)
    } else {
        f64::NAN
    };
    out["levels"] = json!({"close":rounded(close[n]),"sma20":rounded(sma20[n]),"sma60":rounded(sma60[n]),"don_hi":rounded(dh),"don_lo":rounded(dl),"atr14":rounded(atr[n]),"rsi14":rounded(rsi),"vol_ratio":rounded(volume[n]/vol20[n])});
    let start = bars.len().saturating_sub(120);
    let last = &bars[start..];
    let high = last
        .iter()
        .map(|b| b.high)
        .fold(f64::NEG_INFINITY, f64::max);
    let low = last.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let range = if high - low == 0.0 { 1.0 } else { high - low };
    let mut levels = Map::new();
    for (label, r) in [
        ("0", 0.0),
        ("0.236", 0.236),
        ("0.382", 0.382),
        ("0.5", 0.5),
        ("0.618", 0.618),
        ("0.786", 0.786),
        ("1", 1.0),
        ("1.272", 1.272),
        ("1.618", 1.618),
    ] {
        levels.insert(label.into(), json!(round(low + range * r, 4)));
    }
    let stamp = |v: &Value| {
        v.as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| v.to_string())
    };
    out["fib"] = json!({"from":stamp(&last[0].t),"to":stamp(&last[last.len()-1].t),"high":high,"low":low,"levels":levels});
}
