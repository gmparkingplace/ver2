//! 남은 ADX·교차 및 P2/P5 표 구성. SMA·RSI·ATR·Donchian은 기존 생산기를 호출한다.
use crate::{existing, float, mean, np_round, numbers, same_len};
use chrono::{NaiveDate, Offset, TimeZone};
use serde_json::{json, Value};

pub fn cross(a: &[f64], b: &[f64], up: bool) -> Result<Vec<bool>, String> {
    same_len(a, b)?;
    Ok((0..a.len())
        .map(|i| {
            i > 0
                && if up {
                    a[i - 1] <= b[i - 1] && a[i] > b[i]
                } else {
                    a[i - 1] >= b[i - 1] && a[i] < b[i]
                }
        })
        .collect())
}
/// 원본에서 재귀 시작은 period+1이며 ADX 재귀는 2*period-1이다.
pub fn wilder_adx(h: &[f64], l: &[f64], c: &[f64], p: usize) -> Result<Vec<f64>, String> {
    same_len(h, l)?;
    same_len(h, c)?;
    if p == 0 {
        return Err("창은 양의 정수여야 합니다".into());
    }
    let n = c.len();
    let mut plus = vec![0.0; n];
    let mut minus = vec![0.0; n];
    let mut tr = vec![f64::NAN; n];
    for i in 0..n {
        if i > 0 {
            let up = h[i] - h[i - 1];
            let dn = -(l[i] - l[i - 1]);
            if up > dn && up > 0.0 {
                plus[i] = up;
            }
            if dn > up && dn > 0.0 {
                minus[i] = dn;
            }
        }
        let prev = if i == 0 { f64::NAN } else { c[i - 1] };
        tr[i] = (h[i] - l[i])
            .max((h[i] - prev).abs())
            .max((l[i] - prev).abs());
    }
    let mut a = mean(&tr, p);
    let mut pv = mean(&plus, p);
    let mut mv = mean(&minus, p);
    for i in p.saturating_add(1)..n {
        if a[i - 1].is_nan() || tr[i].is_nan() {
            continue;
        }
        a[i] = (a[i - 1] * (p - 1) as f64 + tr[i]) / p as f64;
        pv[i] = (pv[i - 1] * (p - 1) as f64 + plus[i]) / p as f64;
        mv[i] = (mv[i - 1] * (p - 1) as f64 + minus[i]) / p as f64;
    }
    let dx: Vec<f64> = (0..n)
        .map(|i| {
            let pdi = 100.0 * pv[i] / a[i];
            let mdi = 100.0 * mv[i] / a[i];
            if pdi + mdi == 0.0 {
                0.0
            } else {
                100.0 * (pdi - mdi).abs() / (pdi + mdi)
            }
        })
        .collect();
    let mut av = mean(&dx, p);
    for i in (2 * p - 1)..n {
        if i == 0 || av[i - 1].is_nan() || dx[i].is_nan() {
            continue;
        }
        av[i] = (av[i - 1] * (p - 1) as f64 + dx[i]) / p as f64;
    }
    Ok(av)
}
/// P5 장 마감 문자열. 휴장 여부를 판단하지 않으며 날짜의 시간대 오프셋만 사용한다.
pub fn close_stamp(date: &str, tz: &str) -> Result<String, String> {
    if tz == "Asia/Seoul" {
        return Ok(format!("{date}T15:30:00+09:00"));
    }
    let zone: chrono_tz::Tz = tz.parse().map_err(|_| "시간대 오류")?;
    let date_value = NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|e| e.to_string())?;
    let midnight = date_value.and_hms_opt(0, 0, 0).ok_or("시각 오류")?;
    let dt = zone
        .from_local_datetime(&midnight)
        .single()
        .ok_or("모호한 시각")?;
    let hours = dt.offset().fix().local_minus_utc().div_euclid(3600);
    Ok(format!(
        "{date}T16:00:00{}{:02}:00",
        if hours < 0 { "-" } else { "+" },
        hours.abs()
    ))
}
/// 프레임의 정렬·CSV·심볼 선택은 호출자가 맡고 이미 정렬된 열만 받는다.
pub fn table(v: &Value, p5: bool) -> Result<Value, String> {
    let c = numbers(&v["close"])?;
    let h = numbers(&v["high"])?;
    let l = numbers(&v["low"])?;
    let volume = numbers(&v["volume"])?;
    for x in [&h, &l, &volume] {
        same_len(&c, x)?;
    }
    let dates = v["dates"].as_array().ok_or("날짜 배열 필요")?;
    if dates.len() != c.len() {
        return Err("날짜 길이가 다릅니다".into());
    }
    let s20 = mean(&c, 20);
    let s60 = mean(&c, 60);
    let rsi = existing::rsi(&c, 14);
    // pandas rolling의 입력 준비에서 무한수는 결측이다. 비교용 가격은 바꾸지 않는다.
    let rolling_h: Vec<f64> = h
        .iter()
        .map(|x| if x.is_infinite() { f64::NAN } else { *x })
        .collect();
    let rolling_l: Vec<f64> = l
        .iter()
        .map(|x| if x.is_infinite() { f64::NAN } else { *x })
        .collect();
    let hi = existing::extreme(&rolling_h, 20, true);
    let lo = existing::extreme(&rolling_l, 10, false);
    let atr = existing::atr(&h, &l, &c, 14);
    let vm = mean(&volume, 20);
    let up = cross(&s20, &s60, true)?;
    let down = cross(&s20, &s60, false)?;
    let gate = v["gate"].as_bool().unwrap_or(false);
    let eval = v["evalStart"].as_str().unwrap_or("2022-09-01");
    let mut rows = Vec::new();
    for i in 0..c.len() {
        let ready = !s60[i].is_nan() && !rsi[i].is_nan() && !hi[i].is_nan() && !lo[i].is_nan();
        let mut a = "none";
        let mut b = "none";
        let mut cc = "none";
        let mut f = "none";
        if up[i] && ready {
            a = "entry";
        }
        if down[i] && ready {
            a = "exit";
        }
        if i > 0 && rsi[i - 1] <= 30.0 && rsi[i] > 30.0 && ready {
            b = "entry";
        }
        if i > 0 && rsi[i - 1] >= 70.0 && rsi[i] < 70.0 && ready {
            b = "exit";
        }
        if c[i] > hi[i] && ready {
            cc = "entry";
        }
        if c[i] < lo[i] && ready {
            cc = "exit";
        }
        let ratio = volume[i] / vm[i];
        if c[i] > hi[i]
            && c[i] > s60[i]
            && s20[i] > s60[i]
            && ready
            && ratio > 1.0
            && (c[i] - hi[i]) / atr[i] > 0.1
        {
            f = "entry";
        }
        if (c[i] < lo[i] || down[i]) && ready {
            f = "exit";
        }
        let digits = if p5 { 2 } else { 4 };
        let mut row = json!({"date": dates[i].as_str().ok_or("날짜 문자열 필요")?.chars().take(10).collect::<String>(), "close": float(np_round(c[i],digits)), "sma20": float(np_round(s20[i],digits)), "sma60": float(np_round(s60[i],digits)), "rsi14": float(np_round(rsi[i],digits)), "don_hi20": float(np_round(hi[i],digits)), "don_lo10": float(np_round(lo[i],digits))});
        if p5 {
            row["atr14"] = float(np_round(atr[i], 2));
            row["vol_ratio"] = float(np_round(ratio, 3));
        }
        row["sigA"] = json!(a);
        row["sigB"] = json!(b);
        row["sigC"] = json!(cc);
        if p5 && gate {
            row["sigF"] = json!(f);
        }
        row["in_eval"] = json!(dates[i].as_str().ok_or("날짜 문자열 필요")? >= eval);
        rows.push(row);
    }
    Ok(json!(rows))
}
