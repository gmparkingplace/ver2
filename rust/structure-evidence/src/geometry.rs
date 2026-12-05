//! 확정 피벗과 목선. 가격 원문 정수·실수는 봉에서 그대로 가져온다.
use crate::f;
use serde_json::{json, Value};
fn between(rows: &[Value], start: usize, end: usize, down: bool) -> (usize, Value) {
    let key = if down { "low" } else { "high" };
    let mut best = start + 1;
    for j in start + 2..end {
        if if down {
            f(&rows[j][key]) < f(&rows[best][key])
        } else {
            f(&rows[j][key]) > f(&rows[best][key])
        } {
            best = j;
        }
    }
    (best, rows[best][key].clone())
}
pub fn candidates(rows: &[Value], pivots: &[(usize, f64)], kind: &str, atr: f64) -> Vec<Value> {
    let Some(&(right, rv)) = pivots.last() else {
        return vec![];
    };
    let down = matches!(kind, "double-top" | "head-shoulders");
    let head = matches!(kind, "head-shoulders" | "inverse-head-shoulders");
    let key = if down { "high" } else { "low" };
    let mut out = vec![];
    for (x, &(left, lv)) in pivots.iter().enumerate() {
        if !head {
            if !(3..=60).contains(&(right - left)) || (lv - rv).abs() > 0.25 * atr {
                continue;
            }
            let edge = if down {
                lv.max(rv) + 0.25 * atr
            } else {
                lv.min(rv) - 0.25 * atr
            };
            if pivots
                .iter()
                .any(|&(j, v)| left < j && j < right && if down { v > edge } else { v < edge })
            {
                continue;
            }
            let (n, v) = between(rows, left, right, down);
            out.push(json!({"type":kind,"direction":if down {"down"} else {"up"},"sign":if down {-1} else {1},
                "peaks":[[left,rows[left][key]],[right,rows[right][key]]],
                "neckline":[[left,v],[right,v]],"necklineIndexes":[n,n],"flat":true,"spanBars":right-left+1}));
            continue;
        }
        for &(middle, mv) in &pivots[x + 1..] {
            if !(left < middle && middle < right)
                || !(3..=60).contains(&(middle - left))
                || !(3..=60).contains(&(right - middle))
                || right - left + 1 > 90
            {
                continue;
            }
            if if down {
                !(mv - lv > 0.25 * atr && mv - rv > 0.25 * atr)
            } else {
                !(lv - mv > 0.25 * atr && rv - mv > 0.25 * atr)
            } {
                continue;
            }
            if pivots.iter().any(|&(j, v)| {
                left <= j
                    && j <= right
                    && if down {
                        v > mv + 0.25 * atr
                    } else {
                        v < mv - 0.25 * atr
                    }
            }) || (lv - rv).abs() > 0.25 * atr
            {
                continue;
            }
            let (n1, v1) = between(rows, left, middle, down);
            let (n2, v2) = between(rows, middle, right, down);
            out.push(json!({"type":kind,"direction":if down {"down"} else {"up"},"sign":if down {-1} else {1},
                "peaks":[[left,rows[left][key]],[middle,rows[middle][key]],[right,rows[right][key]]],
                "neckline":[[n1,v1],[n2,v2]],"necklineIndexes":[n1,n2],"flat":f(&v1)==f(&v2),"spanBars":right-left+1}));
        }
    }
    out
}
pub fn idx(v: &Value) -> usize {
    v.as_u64().unwrap_or(0) as usize
}
pub fn first(c: &Value) -> usize {
    idx(&c["peaks"][0][0])
}
pub fn last(c: &Value) -> usize {
    idx(&c["peaks"][c["peaks"].as_array().map_or(1, Vec::len) - 1][0])
}
pub fn neckline(c: &Value, index: usize) -> Value {
    let (k1, k2) = (idx(&c["neckline"][0][0]), idx(&c["neckline"][1][0]));
    let (v1, v2) = (&c["neckline"][0][1], &c["neckline"][1][1]);
    if k1 == k2 || f(v1) == f(v2) {
        v1.clone()
    } else {
        json!(f(v1) + (f(v2) - f(v1)) * (index as f64 - k1 as f64) / (k2 - k1) as f64)
    }
}
pub fn points(c: &Value, rows: &[Value]) -> Vec<Value> {
    c["neckline"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| json!({"time":rows[idx(&p[0])]["time"],"price":p[1]}))
        .collect()
}
pub fn geometry(c: &Value, rows: &[Value]) -> Value {
    let mut points: Vec<_> = c["peaks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| json!({"time":rows[idx(&p[0])]["time"],"price":p[1]}))
        .collect();
    for p in c["neckline"].as_array().into_iter().flatten().rev() {
        points.push(json!({"time":rows[idx(&p[0])]["time"],"price":p[1]}));
    }
    json!({"kind":c["type"],"points":points})
}
