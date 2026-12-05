use crate::{array, field, float, number, text, Result};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};

// NumPy의 작은 연속 배열 합산 순서. NaN은 pandas skipna와 같이 0으로 바꾼다.
fn sum(a: &[f64]) -> f64 {
    if a.len() < 8 {
        a.iter()
            .fold(-0.0, |s, x| s + if x.is_nan() { 0.0 } else { *x })
    } else if a.len() <= 128 {
        let mut r = [0.0; 8];
        for i in 0..8 {
            r[i] = if a[i].is_nan() { 0.0 } else { a[i] };
        }
        let n = a.len() - a.len() % 8;
        for i in (8..n).step_by(8) {
            for j in 0..8 {
                r[j] += if a[i + j].is_nan() { 0.0 } else { a[i + j] };
            }
        }
        let mut s = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        for x in &a[n..] {
            s += if x.is_nan() { 0.0 } else { *x };
        }
        s
    } else {
        let m = (a.len() / 2) / 8 * 8;
        sum(&a[..m]) + sum(&a[m..])
    }
}
fn fmt(v: f64) -> String {
    if v.is_nan() {
        "nan".into()
    } else if v.is_infinite() {
        if v.is_sign_positive() { "inf" } else { "-inf" }.into()
    } else {
        format!("{v:.1}")
    }
}
fn date(s: &str) -> String {
    if s.len() == 10 {
        format!("{s}T00:00:00")
    } else {
        s.into()
    }
}
/// 날짜·평가자본을 가진 종목별 배열을 받는다. CSV·디렉터리 조회는 없다.
/// 반환값 `rows`는 CSV 열과 같고 `summary`는 원본 출력 한 줄이다.
pub fn evaluate(series: &Value, strategy: &str) -> Result<Value> {
    let series = series
        .as_object()
        .ok_or("TypeError: 종목별 객체가 필요합니다")?;
    let mut calendar = BTreeSet::new();
    let mut assets = Vec::new();
    for (_, rows) in series {
        let mut rows = array(rows)?.to_vec();
        rows.sort_by_key(|r| r.get("date").map(text).unwrap_or_default());
        if rows.is_empty() {
            return Err("IndexError: single positional indexer is out-of-bounds".into());
        }
        let first = float(field(&rows[0], "equity")?)?;
        let mut values = Vec::new();
        let mut seen = HashSet::new();
        for row in rows {
            let d = text(field(&row, "date")?);
            if !seen.insert(d.clone()) {
                return Err("ValueError: cannot reindex on an axis with duplicate labels".into());
            }
            calendar.insert(d.clone());
            values.push((d, float(field(&row, "equity")?)? / first));
        }
        assets.push(values);
    }
    let cal: Vec<_> = calendar.into_iter().collect();
    if cal.is_empty() {
        return Err("IndexError: single positional indexer is out-of-bounds".into());
    }
    let mut previous = vec![f64::NAN; assets.len()];
    let mut eq = 1.0;
    let mut peak = f64::NEG_INFINITY;
    let mut mdd = f64::NAN;
    let (mut out, mut means) = (Vec::new(), Vec::new());
    for d in cal {
        let mut returns = Vec::new();
        let mut count = 0;
        for (i, asset) in assets.iter().enumerate() {
            let v = asset
                .iter()
                .find(|(date, _)| date == &d)
                .map_or(f64::NAN, |(_, v)| *v);
            let available = !v.is_nan();
            if available {
                count += 1;
            }
            let filled = if v.is_nan() { previous[i] } else { v };
            let daily = filled / previous[i] - 1.0;
            let daily = if daily.is_nan() { 0.0 } else { daily };
            returns.push(daily * if available { 1.0 } else { 0.0 });
            previous[i] = filled;
        }
        let mean = sum(&returns) / count as f64;
        means.push(mean);
        if mean.is_nan() {
            out.push(json!({"date":date(&d),"equity":number(f64::NAN),"n":count}));
            continue;
        }
        eq *= 1.0 + mean;
        if eq > peak {
            peak = eq;
        }
        let dd = (eq - peak) / peak;
        if mdd.is_nan() || dd < mdd {
            mdd = dd;
        }
        out.push(json!({"date":date(&d),"equity":number((eq*10000.0*100.0).round_ties_even()/100.0),"n":count}));
    }
    let valid: Vec<_> = means.iter().copied().filter(|x| !x.is_nan()).collect();
    let mean = sum(&valid) / valid.len() as f64;
    let diffs: Vec<_> = valid.iter().map(|x| (*x - mean) * (*x - mean)).collect();
    let vol = if valid.len() < 2 || valid.iter().any(|v| v.is_infinite()) {
        f64::NAN
    } else {
        (sum(&diffs) / (valid.len() - 1) as f64).sqrt() * (252.0_f64).sqrt() * 100.0
    };
    let final_eq = if means.last().is_some_and(|x| x.is_nan()) {
        f64::NAN
    } else {
        eq
    };
    Ok(
        json!({"rows":out,"summary":format!("{strategy}: 순수익 {}% MDD {}% 연변동성 {}% rows={}\n",fmt((final_eq-1.0)*100.0),fmt(mdd*100.0),fmt(vol),means.len())}),
    )
}
