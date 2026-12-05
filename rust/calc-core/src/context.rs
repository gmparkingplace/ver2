//! pandas 3.0.5의 창별 누적 순서를 보존한 맥락 계산.
use crate::{floats, mean, same_len};
use serde_json::{json, Value};

pub fn trend(c: &[f64]) -> Vec<&'static str> {
    let a = mean(c, 20);
    let b = mean(c, 60);
    (0..c.len())
        .map(|i| {
            if a[i].is_nan() || b[i].is_nan() {
                "undecided"
            } else if c[i] > b[i] && a[i] > b[i] {
                "up"
            } else if c[i] < b[i] && a[i] < b[i] {
                "down"
            } else {
                "mixed"
            }
        })
        .collect()
}
pub fn cumret(c: &[f64], n: usize) -> Vec<f64> {
    (0..c.len())
        .map(|i| {
            if i < n {
                f64::NAN
            } else {
                c[i] / c[i - n] - 1.0
            }
        })
        .collect()
}
#[derive(Default)]
struct Variance {
    n: usize,
    mean: f64,
    ssq: f64,
    add_c: f64,
    remove_c: f64,
    same: usize,
    last: f64,
}
impl Variance {
    fn add(&mut self, v: f64) {
        if !v.is_finite() {
            return;
        }
        self.n += 1;
        self.same = if v == self.last { self.same + 1 } else { 1 };
        self.last = v;
        let prev = self.mean - self.add_c;
        let y = v - self.add_c;
        let delta = y - self.mean;
        self.add_c = delta + self.mean - y;
        self.mean += delta / self.n as f64;
        self.ssq += (v - prev) * (v - self.mean);
    }
    fn remove(&mut self, v: f64) {
        if !v.is_finite() {
            return;
        }
        self.n -= 1;
        if self.n == 0 {
            self.mean = 0.0;
            self.ssq = 0.0;
            return;
        }
        let prev = self.mean - self.remove_c;
        let y = v - self.remove_c;
        let delta = y - self.mean;
        self.remove_c = delta + self.mean - y;
        self.mean -= delta / self.n as f64;
        self.ssq -= (v - prev) * (v - self.mean);
    }
    fn result(&self, w: usize) -> f64 {
        if self.n < w || self.n <= 1 {
            f64::NAN
        } else if self.same >= self.n {
            0.0
        } else {
            self.ssq / (self.n - 1) as f64
        }
    }
}
fn var(x: &[f64], w: usize) -> Vec<f64> {
    let mut state = Variance::default();
    x.iter()
        .enumerate()
        .map(|(i, v)| {
            let previous_ssq = state.ssq;
            if i >= w {
                state.remove(x[i - w]);
            }
            let unstable = state.ssq < 0.0 || state.ssq < 1e-13 * previous_ssq;
            state.add(*v);
            if unstable {
                state = Variance::default();
                for value in &x[(i + 1).saturating_sub(w)..=i] {
                    state.add(*value);
                }
            }
            state.result(w)
        })
        .collect()
}
/// 베타·상관·결정계수·사유를 원본 반환 순서로 보존한다.
pub type BetaCorr = (Vec<f64>, Vec<f64>, Vec<f64>, Vec<&'static str>);
/// 원본의 초기 count=NaN이면 사유도 ok인 특이점을 보존한다.
pub fn beta_corr(a: &[f64], b: &[f64], w: usize) -> Result<BetaCorr, String> {
    same_len(a, b)?;
    if w == 0 {
        return Err("창은 양의 정수여야 합니다".into());
    }
    let vb = var(b, w);
    // rolling cov/corr는 complete pair에 대해 계산한다.
    let pa: Vec<f64> = a
        .iter()
        .zip(b)
        .map(|(a, b)| if b.is_nan() { f64::NAN } else { *a })
        .collect();
    let pb: Vec<f64> = a
        .iter()
        .zip(b)
        .map(|(a, b)| if a.is_nan() { f64::NAN } else { *b })
        .collect();
    let product: Vec<f64> = pa.iter().zip(&pb).map(|(a, b)| a * b).collect();
    let mp = mean(&product, w);
    let pma = mean(&pa, w);
    let pmb = mean(&pb, w);
    let pva = var(&pa, w);
    let pvb = var(&pb, w);
    let mut beta = Vec::new();
    let mut corr = Vec::new();
    let mut r2 = Vec::new();
    let mut reasons = Vec::new();
    for i in 0..a.len() {
        let start = (i + 1).saturating_sub(w);
        let na = a[start..=i].iter().filter(|x| !x.is_nan()).count();
        let pairs = pa[start..=i]
            .iter()
            .zip(&pb[start..=i])
            .filter(|(a, b)| !a.is_nan() && !b.is_nan())
            .count();
        let reason = if i + 1 >= w && na < w {
            "insufficient"
        } else if i + 1 >= w && na >= w && vb[i].abs() < 1e-12 {
            "zero_variance"
        } else {
            "ok"
        };
        let cov = (mp[i] - pma[i] * pmb[i]) * (pairs as f64 / (pairs as f64 - 1.0));
        let bt = if reason == "ok" {
            cov / vb[i]
        } else {
            f64::NAN
        };
        let co = if reason == "ok" {
            cov / (pva[i] * pvb[i]).sqrt()
        } else {
            f64::NAN
        };
        beta.push(bt);
        corr.push(co);
        r2.push(co * co);
        reasons.push(reason);
    }
    Ok((beta, corr, r2, reasons))
}
pub fn beta_corr_json(a: &[f64], b: &[f64], w: usize) -> Result<Value, String> {
    let (b, c, r, why) = beta_corr(a, b, w)?;
    Ok(json!({"beta":floats(&b),"corr":floats(&c),"r2":floats(&r),"reason":why}))
}
