//! P3 SVG 좌표·경로·눈금·표식 계산. HTML 화면과 거래 표 생성은 포함하지 않는다.
use crate::{float, floats, number, numbers};
use serde_json::{json, Value};

fn fixed(v: f64, digits: usize) -> String {
    if v.is_nan() {
        "nan".into()
    } else if v == f64::INFINITY {
        "inf".into()
    } else if v == f64::NEG_INFINITY {
        "-inf".into()
    } else {
        format!("{v:.digits$}")
    }
}
pub fn svg_paths(xs: &[f64], ys: &[Option<f64>]) -> String {
    let mut d = String::new();
    let mut started = false;
    for (x, y) in xs.iter().zip(ys) {
        if let Some(y) = y {
            d.push(if started { 'L' } else { 'M' });
            d.push_str(&fixed(*x, 1));
            d.push(',');
            d.push_str(&fixed(*y, 1));
            started = true;
        } else {
            started = false;
        }
    }
    d
}
fn python_round(v: f64, digits: usize) -> f64 {
    fixed(v, digits).parse().unwrap_or(v)
}
pub fn calculate(v: &Value) -> Result<Value, String> {
    let close = numbers(&v["close"])?;
    let n = close.len();
    if n == 0 {
        return Err("min() iterable argument is empty".into());
    }
    let mut lo = close[0];
    let mut hi = close[0];
    for x in &close[1..] {
        if *x < lo {
            lo = *x;
        }
        if *x > hi {
            hi = *x;
        }
    }
    let p = (hi - lo) * 0.12;
    let pad = if p == 0.0 { 1.0 } else { p };
    lo -= pad;
    hi += pad;
    let xs: Vec<f64> = (0..n)
        .map(|i| 56.0 + i as f64 * (960.0 - 56.0 - 12.0) / (n - 1).max(1) as f64)
        .collect();
    if hi - lo == 0.0 {
        return Err("division by zero".into());
    }
    let y = |v: f64| 12.0 + (hi - v) / (hi - lo) * (340.0 - 12.0 - 26.0);
    let yc: Vec<f64> = close.iter().map(|v| y(*v)).collect();
    let col = |name: &str| -> Result<Vec<Option<f64>>, String> {
        v[name]
            .as_array()
            .ok_or("지표 배열 필요")?
            .iter()
            .map(|x| {
                let value = number(x)?;
                Ok(if value.is_nan() { None } else { Some(y(value)) })
            })
            .collect()
    };
    let ys20 = col("sma20")?;
    let ys60 = col("sma60")?;
    let dates = v["dates"].as_array().ok_or("날짜 배열 필요")?;
    if dates.len() != n || ys20.len() != n || ys60.len() != n {
        return Err("입력 길이가 다릅니다".into());
    }
    let mut grid = String::new();
    for value in [lo + pad * 0.0, (lo + hi) / 2.0, hi - pad * 0.0] {
        let yy = y(value);
        grid.push_str(&format!("<line x1=\"56\" y1=\"{}\" x2=\"948\" y2=\"{}\" stroke=\"#eee\"/><text x=\"50\" y=\"{}\" font-size=\"11\" text-anchor=\"end\" fill=\"#666\">{}</text>",fixed(yy,0),fixed(yy,0),fixed(yy+4.0,0),fixed(value,1)));
    }
    let mut ticks = String::new();
    for i in (0..n).step_by((n / 6).max(1)) {
        let date = dates[i]
            .as_str()
            .ok_or("날짜 문자열 필요")?
            .chars()
            .take(7)
            .collect::<String>();
        ticks.push_str(&format!("<text x=\"{}\" y=\"332\" font-size=\"11\" text-anchor=\"middle\" fill=\"#666\">{date}</text>",fixed(xs[i],0)));
    }
    let mut marks = serde_json::Map::new();
    if let Some(signals) = v["signals"].as_object() {
        for (strat, signals) in signals {
            let signals = signals.as_array().ok_or("신호 배열 필요")?;
            if signals.len() != n {
                return Err("신호 길이가 다릅니다".into());
            }
            let rows:Vec<Value>=signals.iter().enumerate().filter(|(_,s)|**s==json!("entry")||**s==json!("exit")).map(|(i,s)|json!({"i":i,"side":s,"date":dates[i].as_str().unwrap_or("").chars().take(10).collect::<String>(),"close":float(close[i])})).collect();
            marks.insert(strat.clone(), json!(rows));
        }
    }
    let rounded_col = |key: &str, digits: i32| -> Result<Value, String> {
        Ok(floats(
            &numbers(&v[key])?
                .iter()
                .map(|x| crate::np_round(*x, digits))
                .collect::<Vec<_>>(),
        ))
    };
    let data = json!({"dates":dates.iter().map(|x|x.as_str().unwrap_or("").chars().take(10).collect::<String>()).collect::<Vec<_>>(),"close":floats(&close.iter().map(|x|python_round(*x,4)).collect::<Vec<_>>()),"sma20":rounded_col("sma20",4)?,"sma60":rounded_col("sma60",4)?,"rsi14":rounded_col("rsi14",2)?,"marks":marks,"n":n});
    Ok(
        json!({"data":data,"lo":float(lo),"hi":float(hi),"pad":float(pad),"n":n,"xs":floats(&xs),"yc":floats(&yc),"yc_round":floats(&yc.iter().map(|x|python_round(*x,1)).collect::<Vec<_>>()),"price_d":svg_paths(&xs,&yc.iter().map(|x|Some(*x)).collect::<Vec<_>>()),"sma20_d":svg_paths(&xs,&ys20),"sma60_d":svg_paths(&xs,&ys60),"grid":grid,"ticks":ticks,"marks":marks}),
    )
}
