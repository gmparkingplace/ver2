//! `scripts/signals.py::frame` 가운데 진입 판단에 쓰는 `candles`, `state`,
//! `lines`, `marks` 네 결과를 옮긴 순수 계산 모듈이다.
//!
//! 원본은 pandas/numpy 로 계산한다. 여기서는 같은 입력 계약(양수 유효 OHLC,
//! 오름차순 날짜, 음수 아닌 거래량)을 상위에서 이미 검사했다고 보고, 같은
//! 시드·재귀·비교 순서를 f64 로 재현한다. `live=False` 호출이므로 표식의
//! `info` 는 빈 문자열이다. `fib`·`levels` 는 진입 입력이 아니므로 넣지 않는다.
//!
//! 전송 계약과 같은 자릿수로 반올림한다: 봉과 선은 4자리, 상태는 RSI/ATR/도치
//! 고저가 2자리, 거래량 비율 3자리. 반올림은 CPython `round(float, n)` 과 같은
//! 정확 소수 반올림이며 동점은 짝수로 간다. 결측(NaN·무한)은 상태에서 `null`,
//! 선에서는 점 생략이다(원본 JSON 수송에서 유한하지 않은 수는 실을 수 없다).

use serde_json::{json, Value};

/// 단기 이동평균 창.
const FAST: usize = 20;
/// 장기 이동평균 창.
const SLOW: usize = 60;
/// Wilder RSI 기간.
const RSI_PERIOD: usize = 14;
/// B 진입 기준선.
const RSI_ENTRY: f64 = 30.0;
/// B 이탈 기준선.
const RSI_EXIT: f64 = 70.0;
/// C 진입 도치 고점 창(직전 봉 기준).
const C_ENTRY_LOOKBACK: usize = 20;
/// C 이탈 도치 저점 창(직전 봉 기준).
const C_EXIT_LOOKBACK: usize = 10;
/// Wilder ATR 기간.
const ATR_PERIOD: usize = 14;
/// 거래량 비율 창.
const VOLUME_WINDOW: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Signal {
    None,
    Entry,
    Exit,
}

impl Signal {
    fn as_str(self) -> &'static str {
        match self {
            Signal::None => "none",
            Signal::Entry => "entry",
            Signal::Exit => "exit",
        }
    }

    fn is_mark(self) -> bool {
        self != Signal::None
    }
}

/// 봉 목록 하나를 `frame(d, live=False)` 의 진입용 네 결과로 바꾼다.
///
/// 빈 입력은 빈 `candles`/`state`/`lines`/`marks` 를 낸다. 값이 모자라는
/// 앞 구간은 원본과 같이 지표가 `null`(또는 선 생략)이고 신호는 `none` 이다.
pub fn produce(bars: &[crate::Bar]) -> Value {
    let n = bars.len();
    let mut close = Vec::with_capacity(n);
    let mut high = Vec::with_capacity(n);
    let mut low = Vec::with_capacity(n);
    let mut volume = Vec::with_capacity(n);
    for bar in bars {
        close.push(bar.close);
        high.push(bar.high);
        low.push(bar.low);
        volume.push(bar.volume);
    }

    let sma20 = rolling_mean(&close, FAST, FAST);
    let sma60 = rolling_mean(&close, SLOW, SLOW);
    let rsi = wilder_rsi(&close, RSI_PERIOD);
    // `high.shift(1).rolling(20, min_periods=20).max()`
    let don_hi = shifted_rolling_extreme(&high, C_ENTRY_LOOKBACK, true);
    // `low.shift(1).rolling(10, min_periods=10).min()`
    let don_lo = shifted_rolling_extreme(&low, C_EXIT_LOOKBACK, false);
    let atr = atr_wilder(&high, &low, &close, ATR_PERIOD);
    let vol_mean = rolling_mean(&volume, VOLUME_WINDOW, VOLUME_WINDOW);
    let vol_ratio: Vec<f64> = volume
        .iter()
        .zip(vol_mean.iter())
        .map(|(value, mean)| value / mean)
        .collect();

    let mut sig_a = vec![Signal::None; n];
    let mut sig_b = vec![Signal::None; n];
    let mut sig_c = vec![Signal::None; n];
    let mut sig_f = vec![Signal::None; n];

    // 원본 `frame` 의 대입 순서를 그대로 지킨다. 마지막 대입이 이긴다.
    for i in 0..n {
        let cross_up = i > 0 && sma20[i - 1] <= sma60[i - 1] && sma20[i] > sma60[i];
        let cross_down = i > 0 && sma20[i - 1] >= sma60[i - 1] && sma20[i] < sma60[i];
        let ready =
            !sma60[i].is_nan() && !rsi[i].is_nan() && !don_hi[i].is_nan() && !don_lo[i].is_nan();

        if cross_up && ready {
            sig_a[i] = Signal::Entry;
        }
        if cross_down && ready {
            sig_a[i] = Signal::Exit;
        }

        if i > 0 && rsi[i - 1] <= RSI_ENTRY && rsi[i] > RSI_ENTRY && ready {
            sig_b[i] = Signal::Entry;
        }
        if i > 0 && rsi[i - 1] >= RSI_EXIT && rsi[i] < RSI_EXIT && ready {
            sig_b[i] = Signal::Exit;
        }

        if close[i] > don_hi[i] && ready {
            sig_c[i] = Signal::Entry;
        }
        if close[i] < don_lo[i] && ready {
            sig_c[i] = Signal::Exit;
        }

        let gate = close[i] > sma60[i] && sma20[i] > sma60[i] && ready;
        if close[i] > don_hi[i]
            && gate
            && vol_ratio[i] > 1.0
            && (close[i] - don_hi[i]) / atr[i] > 0.1
        {
            sig_f[i] = Signal::Entry;
        }
        if (close[i] < don_lo[i] || cross_down) && ready {
            sig_f[i] = Signal::Exit;
        }
    }

    let candles: Vec<Value> = bars
        .iter()
        .map(|bar| {
            json!({
                "time": bar.time.as_str(),
                "open": round_value(bar.open, 4),
                "high": round_value(bar.high, 4),
                "low": round_value(bar.low, 4),
                "close": round_value(bar.close, 4),
                "volume": volume_value(bar.volume),
            })
        })
        .collect();

    let mut state = Vec::with_capacity(n);
    for i in 0..n {
        state.push(json!({
            "rsi14": round_value(rsi[i], 2),
            "atr14": round_value(atr[i], 2),
            "vol_ratio": round_value(vol_ratio[i], 3),
            "don_hi": round_value(don_hi[i], 2),
            "don_lo": round_value(don_lo[i], 2),
            "sigA": sig_a[i].as_str(),
            "sigB": sig_b[i].as_str(),
            "sigC": sig_c[i].as_str(),
            "sigF": sig_f[i].as_str(),
        }));
    }

    let mut mark_a = Vec::new();
    let mut mark_b = Vec::new();
    let mut mark_c = Vec::new();
    let mut mark_f = Vec::new();
    for (i, bar) in bars.iter().enumerate() {
        for (signal, marks) in [
            (sig_a[i], &mut mark_a),
            (sig_b[i], &mut mark_b),
            (sig_c[i], &mut mark_c),
            (sig_f[i], &mut mark_f),
        ] {
            if signal.is_mark() {
                marks.push(json!({
                    "time": bar.time.as_str(),
                    "side": signal.as_str(),
                    "info": "",
                }));
            }
        }
    }

    json!({
        "candles": candles,
        "state": state,
        "lines": {
            "sma20": line_points(bars, &sma20),
            "sma60": line_points(bars, &sma60),
        },
        "marks": {
            "A": mark_a,
            "B": mark_b,
            "C": mark_c,
            "F": mark_f,
        },
    })
}

/// `rolling(...).mean()` 과 같은 값: 창 안의 비결측 개수가 `min_periods` 이상일 때
/// 보정 누적합을 개수로 나눈다.
///
/// pandas 3.0 의 `roll_mean(values, start, end, minp)` 는 창이 움직일 때 나가는
/// 값을 먼저 빼고 들어오는 값을 더하며, **나가는 쪽과 들어오는 쪽의 Kahan 보정을
/// 따로** 유지한다. 이 순서와 두 보정을 그대로 재현해야 4자리 반올림 경계에서
/// 같은 배정도 값이 나온다(실제 12종목 선 32,712점 대조로 확인).
fn rolling_mean(values: &[f64], window: usize, min_periods: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if window == 0 {
        return out;
    }
    let mut sum = 0.0_f64;
    let mut add_compensation = 0.0_f64;
    let mut remove_compensation = 0.0_f64;
    let mut count = 0_usize;
    let mut same = 0_usize;
    let mut last = f64::NAN;
    for (i, &value) in values.iter().enumerate() {
        if i >= window {
            kahan_remove(
                values[i - window],
                &mut sum,
                &mut remove_compensation,
                &mut count,
            );
        }
        kahan_add(value, &mut sum, &mut add_compensation, &mut count);
        if !value.is_nan() {
            same = if value == last { same + 1 } else { 1 };
            last = value;
        }
        if count >= min_periods && count > 0 {
            // 창의 유효값이 모두 같으면 pandas는 누적 오차가 남은 평균 대신 그 값 자체를 쓴다.
            out[i] = if same >= count {
                last
            } else {
                sum / count as f64
            };
        }
    }
    out
}

#[inline]
fn kahan_add(value: f64, sum: &mut f64, compensation: &mut f64, count: &mut usize) {
    if value.is_nan() {
        return;
    }
    *count += 1;
    let y = value - *compensation;
    let t = *sum + y;
    *compensation = (t - *sum) - y;
    *sum = t;
}

#[inline]
fn kahan_remove(value: f64, sum: &mut f64, compensation: &mut f64, count: &mut usize) {
    if value.is_nan() {
        return;
    }
    *count -= 1;
    let y = -value - *compensation;
    let t = *sum + y;
    *compensation = (t - *sum) - y;
    *sum = t;
}

/// `series.shift(1).rolling(window, min_periods=window).max()` (또는 `.min())`.
///
/// 직전 `window` 개 봉만 보며, 창 안에 결측이 하나라도 있으면 결과도 결측이다.
fn shifted_rolling_extreme(values: &[f64], window: usize, want_max: bool) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if window == 0 || values.len() < window + 1 {
        return out;
    }
    for i in window..values.len() {
        // shift(1) 이므로 창은 values[i - window .. i] 이다.
        let start = i - window;
        let mut count = 0_usize;
        let mut acc = if want_max {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
        for &value in &values[start..i] {
            if !value.is_nan() {
                count += 1;
                acc = if want_max {
                    acc.max(value)
                } else {
                    acc.min(value)
                };
            }
        }
        if count == window {
            out[i] = acc;
        }
    }
    out
}

/// Wilder RSI. 첫 평균은 `period` 개 단순평균, 이후 재귀 평활이며 평평하면 100 이다.
fn wilder_rsi(close: &[f64], period: usize) -> Vec<f64> {
    let n = close.len();
    let mut gain = vec![f64::NAN; n];
    let mut loss = vec![f64::NAN; n];
    for i in 1..n {
        let delta = close[i] - close[i - 1];
        if !delta.is_nan() {
            gain[i] = delta.max(0.0);
            loss[i] = (-delta).max(0.0);
        }
    }

    // 원본과 같이 `gain/loss` 의 rolling 평균을 시드로 쓴다. delta[0] 이 결측이라
    // 첫 유효 창은 period번째 봉이고, 재귀는 그다음 봉부터 시작한다.
    let mut avg_gain = rolling_mean(&gain, period, period);
    let mut avg_loss = rolling_mean(&loss, period, period);
    let p = period as f64;
    let p_minus_one = (period - 1) as f64;
    for i in (period + 1)..n {
        // 원본은 avg_gain 과 gain 만 확인하고 avg_loss/loss 는 함께 갱신한다.
        if !avg_gain[i - 1].is_nan() && !gain[i].is_nan() {
            avg_gain[i] = (avg_gain[i - 1] * p_minus_one + gain[i]) / p;
            avg_loss[i] = (avg_loss[i - 1] * p_minus_one + loss[i]) / p;
        }
    }

    let mut rsi = vec![f64::NAN; n];
    for i in 0..n {
        rsi[i] = if avg_loss[i] == 0.0 {
            100.0
        } else {
            100.0 - 100.0 / (1.0 + avg_gain[i] / avg_loss[i])
        };
    }
    rsi
}

/// Wilder ATR. TR 의 `period` 개 단순평균을 시드로 두고 재귀 평활한다.
fn atr_wilder(high: &[f64], low: &[f64], close: &[f64], period: usize) -> Vec<f64> {
    let n = close.len();
    let mut tr = vec![f64::NAN; n];
    for i in 0..n {
        let prev_close = if i == 0 { f64::NAN } else { close[i - 1] };
        // pandas `concat(...).max(axis=1)` 처럼 결측 항을 건너뛰고 최댓값을 고른다.
        tr[i] = (high[i] - low[i])
            .max((high[i] - prev_close).abs())
            .max((low[i] - prev_close).abs());
    }

    let mut atr = rolling_mean(&tr, period, period);
    let p = period as f64;
    let p_minus_one = (period - 1) as f64;
    for i in (period + 1)..n {
        if !atr[i - 1].is_nan() && !tr[i].is_nan() {
            atr[i] = (atr[i - 1] * p_minus_one + tr[i]) / p;
        }
    }
    atr
}

/// `[{"time": ..., "value": ...}]`. 원본은 NaN 점을 빼고, 유한하지 않은 수는
/// JSON 수송에 실을 수 없으므로 함께 뺀다.
fn line_points(bars: &[crate::Bar], values: &[f64]) -> Vec<Value> {
    bars.iter()
        .zip(values.iter())
        .filter(|(_, value)| value.is_finite())
        .map(|(bar, value)| {
            json!({
                "time": bar.time.as_str(),
                "value": Value::from(round_to(*value, 4)),
            })
        })
        .collect()
}

/// 상태 값 하나. 유한하지 않으면 `null` 이다.
fn round_value(value: f64, digits: usize) -> Value {
    if value.is_finite() {
        Value::from(round_to(value, digits))
    } else {
        Value::Null
    }
}

/// CPython `round(float, digits)` 와 같은 반올림.
///
/// Rust 의 소수 자릿수 서식은 이진 값을 정확한 십진수로 편 뒤 동점을 짝수로
/// 반올림하고, 다시 f64 로 읽으면 CPython 과 같은 double 이 된다.
fn round_to(value: f64, digits: usize) -> f64 {
    let text = format!("{:.*}", digits, value);
    text.parse::<f64>().unwrap_or(value)
}

/// 원본 `int(v) if v == v else 0`. f64 는 0 방향 절단이며, i64/u64 범위를 넘는
/// 값만 f64 그대로 둔다(원본은 임의 정밀도 정수를 내지만 실제 거래량은 범위 안이다).
fn volume_value(value: f64) -> Value {
    const I64_MIN: f64 = -9_223_372_036_854_775_808.0;
    const I64_MAX_EXCLUSIVE: f64 = 9_223_372_036_854_775_808.0;
    const U64_MAX_EXCLUSIVE: f64 = 18_446_744_073_709_551_616.0;

    if value.is_nan() {
        return json!(0);
    }
    let truncated = value.trunc();
    if (I64_MIN..I64_MAX_EXCLUSIVE).contains(&truncated) {
        json!(truncated as i64)
    } else if (0.0..U64_MAX_EXCLUSIVE).contains(&truncated) {
        json!(truncated as u64)
    } else {
        json!(truncated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bar;
    use std::path::PathBuf;

    fn bar(
        time: impl Into<String>,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
    ) -> Bar {
        Bar {
            time: time.into(),
            open,
            high,
            low,
            close,
            volume,
        }
    }

    /// 결정적인 합성 봉. 날짜 문자열은 사전순으로 증가한다.
    fn synthetic(n: usize) -> Vec<Bar> {
        (0..n)
            .map(|i| {
                let wave = ((i * 7) % 23) as f64 * 0.37;
                let step = ((i / 5) % 3) as f64 * 0.61;
                let close = 100.0 + wave - step;
                let open = close - 0.13;
                bar(
                    format!("2020-{:02}-{:02}", i / 28 + 1, i % 28 + 1),
                    open,
                    close.max(open) + 0.5,
                    close.min(open) - 0.5,
                    close,
                    1000.0 + i as f64 * 13.0,
                )
            })
            .collect()
    }

    fn mark_times(frame: &Value) -> Vec<String> {
        let mut times = Vec::new();
        for key in ["A", "B", "C", "F"] {
            for mark in frame["marks"][key].as_array().unwrap() {
                times.push(mark["time"].as_str().unwrap().to_string());
            }
        }
        times
    }

    fn truncate_frame(full: &Value, bars: &[Bar], len: usize) -> Value {
        let cut = bars[len - 1].time.as_str();
        let lines = json!({
            "sma20": full["lines"]["sma20"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|point| point["time"].as_str().unwrap() <= cut)
                .cloned()
                .collect::<Vec<_>>(),
            "sma60": full["lines"]["sma60"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|point| point["time"].as_str().unwrap() <= cut)
                .cloned()
                .collect::<Vec<_>>(),
        });
        let marks = json!({
            "A": full["marks"]["A"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|mark| mark["time"].as_str().unwrap() <= cut)
                .cloned()
                .collect::<Vec<_>>(),
            "B": full["marks"]["B"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|mark| mark["time"].as_str().unwrap() <= cut)
                .cloned()
                .collect::<Vec<_>>(),
            "C": full["marks"]["C"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|mark| mark["time"].as_str().unwrap() <= cut)
                .cloned()
                .collect::<Vec<_>>(),
            "F": full["marks"]["F"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|mark| mark["time"].as_str().unwrap() <= cut)
                .cloned()
                .collect::<Vec<_>>(),
        });
        json!({
            "candles": full["candles"].as_array().unwrap()[..len].to_vec(),
            "state": full["state"].as_array().unwrap()[..len].to_vec(),
            "lines": lines,
            "marks": marks,
        })
    }

    /// 첫 불일치를 짧은 경로로 알려 준다(전체 Value 를 출력하지 않는다).
    fn first_diff(left: &Value, right: &Value, path: &str) -> Option<String> {
        match (left, right) {
            (Value::Object(a), Value::Object(b)) => {
                for (key, value) in a {
                    match b.get(key) {
                        Some(other) => {
                            if let Some(diff) = first_diff(value, other, &format!("{path}.{key}")) {
                                return Some(diff);
                            }
                        }
                        None => return Some(format!("{path}.{key}: 기대에 없음")),
                    }
                }
                for key in b.keys() {
                    if !a.contains_key(key) {
                        return Some(format!("{path}.{key}: 결과에 없음"));
                    }
                }
                None
            }
            (Value::Array(a), Value::Array(b)) => {
                if a.len() != b.len() {
                    return Some(format!("{path}: 길이 {} vs {}", a.len(), b.len()));
                }
                for (index, (value, other)) in a.iter().zip(b.iter()).enumerate() {
                    if let Some(diff) = first_diff(value, other, &format!("{path}[{index}]")) {
                        return Some(diff);
                    }
                }
                None
            }
            (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) if x == y => None,
                _ => Some(format!("{path}: {a} vs {b}")),
            },
            _ => {
                if left == right {
                    None
                } else {
                    Some(format!("{path}: {left} vs {right}"))
                }
            }
        }
    }

    fn assert_frame_eq(left: &Value, right: &Value, context: &str) {
        if let Some(diff) = first_diff(left, right, "$") {
            panic!("{context}: {diff}");
        }
    }

    /// 외부 참조 자료는 명시적으로 지정했을 때만 사용한다. 인접 경로를 탐색하지 않는다.
    fn workspace_root() -> Option<PathBuf> {
        std::env::var_os("CHART_ENTRY_WORKSPACE").map(PathBuf::from)
    }

    #[test]
    fn empty_bars_make_empty_frame() {
        let got = produce(&[]);
        assert_eq!(
            got,
            json!({
                "candles": [],
                "state": [],
                "lines": {"sma20": [], "sma60": []},
                "marks": {"A": [], "B": [], "C": [], "F": []},
            })
        );
    }

    #[test]
    fn single_bar_has_no_indicators_or_signals() {
        let bars = vec![bar("2020-01-01", 10.0, 11.0, 9.0, 10.5, 1000.0)];
        let frame = produce(&bars);
        assert_eq!(frame["candles"][0]["time"], json!("2020-01-01"));
        assert_eq!(frame["candles"][0]["volume"], json!(1000));
        for key in ["rsi14", "atr14", "vol_ratio", "don_hi", "don_lo"] {
            assert!(frame["state"][0][key].is_null(), "{key}");
        }
        for key in ["sigA", "sigB", "sigC", "sigF"] {
            assert_eq!(frame["state"][0][key], json!("none"), "{key}");
        }
        for key in ["sma20", "sma60"] {
            assert!(frame["lines"][key].as_array().unwrap().is_empty());
        }
        assert!(mark_times(&frame).is_empty());
        assert_eq!(frame.as_object().unwrap().len(), 4);
    }

    #[test]
    fn warmup_boundaries_match_pandas_windows() {
        let bars = synthetic(80);
        let frame = produce(&bars);
        assert_eq!(frame["candles"].as_array().unwrap().len(), 80);
        assert_eq!(frame["state"].as_array().unwrap().len(), 80);

        // ATR 시드: tr[0] 이 유효하므로 13번째 봉부터.
        assert!(frame["state"][12]["atr14"].is_null());
        assert!(!frame["state"][13]["atr14"].is_null());
        // RSI 시드: delta[0] 이 결측이라 14번째 봉부터.
        assert!(frame["state"][13]["rsi14"].is_null());
        assert!(!frame["state"][14]["rsi14"].is_null());
        // don_lo(10), vol_ratio(20), don_hi(20).
        assert!(frame["state"][9]["don_lo"].is_null());
        assert!(!frame["state"][10]["don_lo"].is_null());
        assert!(frame["state"][18]["vol_ratio"].is_null());
        assert!(!frame["state"][19]["vol_ratio"].is_null());
        assert!(frame["state"][19]["don_hi"].is_null());
        assert!(!frame["state"][20]["don_hi"].is_null());

        assert_eq!(frame["lines"]["sma20"].as_array().unwrap().len(), 61);
        assert_eq!(frame["lines"]["sma60"].as_array().unwrap().len(), 21);
        assert_eq!(frame["lines"]["sma20"][0]["time"], json!(bars[19].time));

        // 공통 준비 조건은 sma60 이 서는 60번째 봉(index 59)부터 참이다.
        let earliest = bars[SLOW - 1].time.as_str();
        for time in mark_times(&frame) {
            assert!(time.as_str() >= earliest, "{time} < {earliest}");
        }
    }

    #[test]
    fn flat_series_gives_rsi_100_and_empty_signals() {
        let bars: Vec<Bar> = (0..80)
            .map(|i| {
                bar(
                    format!("2020-01-{:02}", i + 1),
                    50.0,
                    51.0,
                    49.0,
                    50.0,
                    1000.0,
                )
            })
            .collect();
        let frame = produce(&bars);

        assert_eq!(frame["state"][14]["rsi14"], json!(100.0));
        assert_eq!(frame["state"][79]["rsi14"], json!(100.0));
        assert_eq!(frame["state"][13]["atr14"], json!(2.0));
        assert_eq!(frame["state"][79]["atr14"], json!(2.0));
        assert_eq!(frame["state"][19]["vol_ratio"], json!(1.0));
        assert_eq!(frame["state"][20]["don_hi"], json!(51.0));
        assert_eq!(frame["state"][20]["don_lo"], json!(49.0));
        assert!(mark_times(&frame).is_empty());

        assert_eq!(frame["lines"]["sma20"].as_array().unwrap().len(), 61);
        assert_eq!(frame["lines"]["sma60"].as_array().unwrap().len(), 21);
        for point in frame["lines"]["sma20"].as_array().unwrap() {
            assert_eq!(point["value"], json!(50.0));
        }
    }

    #[test]
    fn alternating_series_seeds_rsi_at_fifty() {
        let bars: Vec<Bar> = (0..80)
            .map(|i| {
                let close = if i % 2 == 0 { 10.0 } else { 10.5 };
                bar(
                    format!("2020-02-{:02}", i + 1),
                    close,
                    close + 0.25,
                    close - 0.25,
                    close,
                    1000.0,
                )
            })
            .collect();
        let frame = produce(&bars);
        // 창 1..14 의 상승 7회·하락 7회가 정확히 0.25/0.25 가 되어 50 이다.
        assert_eq!(frame["state"][14]["rsi14"], json!(50.0));
        // 재귀는 15번째 봉부터. 마지막 변화가 상승이므로 50 위로 간다.
        assert!(frame["state"][15]["rsi14"].as_f64().unwrap() > 50.0);
    }

    #[test]
    fn atr_seed_is_rolling_mean_and_recursion_starts_after_index_14() {
        let mut bars = Vec::new();
        for i in 0..20 {
            let (high, low, close) = if i == 0 {
                (102.0, 99.0, 100.0)
            } else if i >= 14 {
                (111.0, 109.0, 110.0)
            } else {
                (101.0, 99.0, 100.0)
            };
            bars.push(bar(
                format!("2020-03-{:02}", i + 1),
                close,
                high,
                low,
                close,
                1000.0,
            ));
        }
        let frame = produce(&bars);

        // tr = [3, 2×13, 11, 2...]. 원본은 14번째 봉을 재귀로 덮지 않고
        // 15번째 봉부터 (a[14] × 13 + tr[15]) / 14 로 평활한다.
        let seed_13 = (3.0 + 13.0 * 2.0) / 14.0;
        let seed_14 = (13.0 * 2.0 + 11.0) / 14.0;
        let recursive_15 = (seed_14 * 13.0 + 2.0) / 14.0;
        assert_eq!(frame["state"][13]["atr14"], json!(round_to(seed_13, 2)));
        assert_eq!(frame["state"][14]["atr14"], json!(round_to(seed_14, 2)));
        assert_eq!(
            frame["state"][15]["atr14"],
            json!(round_to(recursive_15, 2))
        );
    }

    #[test]
    fn rounding_matches_cpython_ties_even_and_missing_is_null() {
        assert_eq!(round_to(0.125, 2), 0.12);
        assert_eq!(round_to(0.375, 2), 0.38);
        assert_eq!(round_to(-0.125, 2), -0.12);
        assert_eq!(round_to(1.0625, 3), 1.062);
        assert_eq!(round_to(2.5, 0), 2.0);
        assert_eq!(round_to(-2.5, 0), -2.0);
        assert_eq!(round_to(14.7875, 4), 14.7875);
        assert!(round_value(f64::NAN, 2).is_null());
        assert!(round_value(f64::INFINITY, 2).is_null());
        assert_eq!(volume_value(f64::NAN), json!(0));
        assert_eq!(volume_value(1234.75), json!(1234));
    }

    #[test]
    fn nan_inputs_stay_null_and_drop_line_points() {
        let mut bars = synthetic(120);
        bars[70].close = f64::NAN;
        let frame = produce(&bars);
        assert!(frame["candles"][70]["close"].is_null());
        assert!(frame["state"][70]["rsi14"].is_null());
        let sma20 = frame["lines"]["sma20"].as_array().unwrap();
        assert!(!sma20
            .iter()
            .any(|point| point["time"] == json!(bars[70].time)));
        // 정상 101개 중 결측 봉을 품은 20개 창이 빠진다.
        assert_eq!(sma20.len(), 120 - 19 - 20);
        // 결측 봉 뒤에도 계산은 계속되고, 창이 벗어나면 다시 값이 선다.
        assert!(!frame["state"][100]["rsi14"].is_null());
    }

    #[test]
    fn flat_tail_uses_the_observed_value_not_an_old_sum_residue() {
        let x: Vec<f64> = (0..109)
            .map(|i| {
                if i < 60 {
                    ((i + 1) * 137 % 4583) as f64 / 7.0 + 1.0
                } else {
                    123.43215
                }
            })
            .collect();
        let result = rolling_mean(&x, 20, 20);
        assert_eq!(result[80].to_bits(), x[80].to_bits());
        assert_eq!(round_to(result[80], 4), 123.4321);
    }

    #[test]
    fn zero_volume_gives_missing_ratio_not_infinity() {
        let bars: Vec<Bar> = (0..40)
            .map(|i| bar(format!("2020-04-{:02}", i + 1), 10.0, 10.5, 9.5, 10.0, 0.0))
            .collect();
        let frame = produce(&bars);
        assert!(frame["state"][19]["vol_ratio"].is_null());
        assert!(frame["state"][39]["vol_ratio"].is_null());
        assert_eq!(frame["candles"][39]["volume"], json!(0));
    }

    #[test]
    fn prefix_frames_are_exact_truncations() {
        let bars = synthetic(160);
        let full = produce(&bars);
        for len in [
            1_usize, 2, 12, 13, 14, 15, 19, 20, 21, 58, 59, 60, 61, 100, 160,
        ] {
            let partial = produce(&bars[..len]);
            let expected = truncate_frame(&full, &bars, len);
            assert_frame_eq(&partial, &expected, &format!("합성 접두부 {len}"));
        }
    }

    #[test]
    #[ignore = "외부 참조 자료: 명시적으로 지정한 별도 검증에서만 실행한다"]
    fn matches_python_reference_on_all_16824_bars() {
        let root = workspace_root().expect("참조 작업공간을 명시해야 합니다.");

        let frames_path = root.join("strategy-comparison-us26/chart/frames.json");
        let frames_text = std::fs::read_to_string(&frames_path)
            .unwrap_or_else(|error| panic!("{}: {error}", frames_path.display()));
        let frames: Value = serde_json::from_str(&frames_text).expect("frames.json 파싱");
        let panels = frames["panels"].as_object().expect("panels 객체");

        let mut total_bars = 0_usize;
        let mut total_marks = 0_usize;
        for (symbol, panel) in panels {
            let raw_path = root
                .join("accuracy/data_us26")
                .join(format!("{symbol}.json"));
            let raw_text = std::fs::read_to_string(&raw_path)
                .unwrap_or_else(|error| panic!("{}: {error}", raw_path.display()));
            let raw: Value = serde_json::from_str(&raw_text).expect("원본 JSON 파싱");
            let rows = raw.as_array().expect("원본 배열");

            let bars: Vec<Bar> = rows
                .iter()
                .map(|row| {
                    let number = |key: &str| {
                        row[key]
                            .as_f64()
                            .unwrap_or_else(|| panic!("{symbol}: {key} 누락"))
                    };
                    Bar {
                        time: row["timestamp"]
                            .as_str()
                            .unwrap_or_else(|| panic!("{symbol}: timestamp 누락"))
                            .to_string(),
                        open: number("openPrice"),
                        high: number("highPrice"),
                        low: number("lowPrice"),
                        close: number("closePrice"),
                        volume: number("volume"),
                    }
                })
                .collect();

            // 원본 입력 계약: 1,402봉, 오름차순, 양수 OHLC, 음수 아닌 유한 거래량.
            assert_eq!(
                bars.len(),
                panel["input"]["count"].as_u64().unwrap() as usize,
                "{symbol}"
            );
            for pair in bars.windows(2) {
                assert!(pair[0].time < pair[1].time, "{symbol}: 날짜 순서");
            }
            for row in &bars {
                assert!(
                    row.open.is_finite()
                        && row.high.is_finite()
                        && row.low.is_finite()
                        && row.close.is_finite(),
                    "{symbol}: OHLC 유한"
                );
                assert!(row.low > 0.0, "{symbol}: 양수 저가");
                assert!(
                    row.low <= row.open.min(row.close) && row.open.max(row.close) <= row.high,
                    "{symbol}: OHLC 범위"
                );
                assert!(
                    row.volume.is_finite() && row.volume >= 0.0,
                    "{symbol}: 거래량"
                );
            }

            let got = produce(&bars);
            assert_frame_eq(&got, &panel["frame"], symbol);

            // 경계 합성: 원본 전체 프레임의 절단과 접두부 결과가 같아야 한다.
            for len in [1_usize, 13, 14, 15, 19, 20, 21, 59, 60, 61, 120] {
                let partial = produce(&bars[..len]);
                let expected = truncate_frame(&panel["frame"], &bars, len);
                assert_frame_eq(&partial, &expected, &format!("{symbol} 접두부 {len}"));
            }

            for series in ["A", "B", "C", "F"] {
                for mark in got["marks"][series].as_array().unwrap() {
                    assert_eq!(mark["info"], json!(""), "{symbol} {series} info");
                    assert!(
                        mark["side"] == json!("entry") || mark["side"] == json!("exit"),
                        "{symbol} {series} side"
                    );
                    total_marks += 1;
                }
            }

            total_bars += bars.len();
        }

        assert_eq!(panels.len(), 12, "종목 수");
        assert_eq!(total_bars, 16_824, "전체 봉 수");
        assert!(total_marks > 0, "표식이 하나도 없다");
    }
}
