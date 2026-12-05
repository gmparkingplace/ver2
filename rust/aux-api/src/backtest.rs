use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Clone, Debug)]
pub struct BacktestError {
    pub message: String,
    pub kind: String,
    pub upstream_status: Option<u16>,
    pub retry_at: Option<Box<Value>>,
    pub last_success_at: Option<Box<Value>>,
}
impl BacktestError {
    pub fn new(message: impl Into<String>) -> Self {
        let message = message.into();
        let kind = if message.contains("시간초과") {
            "timeout"
        } else if message.contains("코드 없음") {
            "invalid"
        } else if message.contains("없음") || message.contains("부족") {
            "nodata"
        } else {
            "provider"
        };
        Self {
            message,
            kind: kind.into(),
            upstream_status: None,
            retry_at: None,
            last_success_at: None,
        }
    }
    pub fn response(self) -> (u16, Value) {
        let status = if self.kind == "queue-busy" {
            503
        } else if self.upstream_status == Some(429) {
            429
        } else if matches!(self.kind.as_str(), "timeout" | "network-or-timeout") {
            504
        } else if self.upstream_status.is_some()
            || matches!(
                self.kind.as_str(),
                "upstream-error" | "market-response-invalid"
            )
        {
            502
        } else {
            400
        };
        (
            status,
            json!({"error":self.message.chars().take(200).collect::<String>(),"kind":self.kind,"upstreamStatus":self.upstream_status.filter(|_|self.kind!="queue-busy"),"retryAt":self.retry_at,"lastSuccessAt":self.last_success_at,"stale":true}),
        )
    }
}
/// Python round와 같이 원래 이진수를 십진 고정 자리로 반올림한다.
pub(crate) fn round(value: f64, digits: usize) -> f64 {
    if !value.is_finite() {
        value
    } else {
        format!("{value:.digits$}").parse().unwrap_or(value)
    }
}
fn number(v: Option<&Value>) -> Result<f64, BacktestError> {
    match v {
        Some(Value::Number(n)) => n
            .as_f64()
            .or_else(|| match n.as_str() {
                "NaN" => Some(f64::NAN),
                "Infinity" => Some(f64::INFINITY),
                "-Infinity" => Some(f64::NEG_INFINITY),
                _ => None,
            })
            .ok_or_else(|| BacktestError::new("float-conversion-failed")),
        Some(Value::Object(m)) if m.len() == 1 => {
            match m.get("__aux_nonfinite_number__").and_then(Value::as_str) {
                Some("NaN") => Ok(f64::NAN),
                Some("Infinity") => Ok(f64::INFINITY),
                Some("-Infinity") => Ok(f64::NEG_INFINITY),
                _ => Err(BacktestError::new(
                    "float() argument must be a string or a real number, not 'dict'",
                )),
            }
        }
        Some(Value::Bool(b)) => Ok(if *b { 1.0 } else { 0.0 }),
        Some(Value::String(s)) => s
            .parse()
            .map_err(|_| BacktestError::new(format!("could not convert string to float: '{s}'"))),
        _ => Err(BacktestError::new(
            "float() argument must be a string or a real number, not 'NoneType'",
        )),
    }
}
fn num(v: f64) -> Result<Value, BacktestError> {
    if !v.is_finite() {
        // Python 대시보드는 allow_nan=True. arbitrary_precision의 원문 숫자로 보존한다.
        return Ok(
            json!({"__aux_nonfinite_number__":if v.is_nan(){"NaN"}else if v.is_sign_positive(){"Infinity"}else{"-Infinity"}}),
        );
    }
    Ok(Value::from(v))
}
fn rows<'a>(v: &'a Value, k: &str) -> Result<&'a Vec<Value>, BacktestError> {
    v.get(k)
        .and_then(Value::as_array)
        .ok_or_else(|| BacktestError::new(format!("'{k}'")))
}
fn division(a: f64, b: f64) -> Result<f64, BacktestError> {
    if b == 0.0 {
        Err(BacktestError::new("float division by zero"))
    } else {
        Ok(a / b)
    }
}

/// `/api/backtest`의 실제 계산 경로인 serve_dashboard.backtest와 trades_p3.build_sized.
/// 입력은 market_lookup의 완성된 합성/저장 프레임이며 수집을 수행하지 않는다.
pub fn backtest(d: &Value) -> Result<Value, BacktestError> {
    let candles = rows(d, "candles")?;
    let states = rows(d, "state")?;
    if candles.len() != states.len() {
        return Err(BacktestError::new("All arrays must be of the same length"));
    }
    let n = candles.len();
    let mut per = serde_json::Map::new();
    let mut trades = serde_json::Map::new();
    for strategy in ["A", "B", "C", "F"] {
        let marks = d
            .get("marks")
            .and_then(|m| m.get(strategy))
            .and_then(Value::as_array)
            .ok_or_else(|| BacktestError::new(format!("'{strategy}'")))?;
        let mut by_time = BTreeMap::new();
        for m in marks {
            let time = m
                .get("time")
                .ok_or_else(|| BacktestError::new("'time'"))?
                .to_string();
            by_time
                .entry(time)
                .or_insert(m.get("side").and_then(Value::as_str).unwrap_or("none"));
        }
        let signals: Vec<&str> = candles
            .iter()
            .map(|c| *by_time.get(&c["time"].to_string()).unwrap_or(&"none"))
            .collect();
        let mut cash = 1.0;
        let mut shares = 0.0;
        let mut holding = false;
        let mut entry_sig = Value::from("");
        let mut entry_date = Value::from("");
        let mut entry_price = 0.0;
        let mut atr_entry = 0.0;
        let mut peak: f64 = 0.0;
        let mut eq = Vec::new();
        let mut held = Vec::new();
        let mut tr = Vec::new();
        for i in 0..n {
            let close = number(candles[i].get("close"))?;
            if holding {
                if close > peak {
                    peak = close;
                }
                eq.push(cash + shares * close);
            } else {
                eq.push(cash);
            }
            held.push(if holding { 1 } else { 0 });
            let sig = signals[i];
            let stop = holding && close < peak - 2.0 * atr_entry;
            if sig != "entry" && sig != "exit" && !stop {
                continue;
            }
            if i + 1 >= n {
                tr.push(json!({"entry_signal_date":if holding{entry_sig.clone()}else{"".into()},"entry_exec_date":if holding{entry_date.clone()}else{"".into()},"entry_price":if holding{num(round(entry_price,4))?}else{"".into()},"exit_signal_date":if sig=="exit"{candles[i]["time"].clone()}else{"".into()},"exit_exec_date":"","exit_price":"","shares":"","pnl":"","ret_pct":"","status":"unfilled"}));
                continue;
            }
            let px = number(candles[i + 1].get("open"))?;
            if sig == "entry" && !holding {
                // DataFrame의 전부 None인 열은 object 형식을 유지한다.
                let atr = match states[i].get("atr14") {
                    None | Some(Value::Null)
                        if states
                            .iter()
                            .any(|s| s.get("atr14").is_some_and(|v| !v.is_null())) =>
                    {
                        f64::NAN
                    }
                    v => number(v)?,
                };
                let dist = 2.0 * atr;
                if dist <= 0.0 {
                    continue;
                }
                let equity = cash + shares * close;
                let buy_px = px * (1.0 + 0.0);
                shares = equity * 0.01 / dist;
                let fees = shares * buy_px * 0.0;
                cash -= shares * buy_px + fees;
                holding = true;
                atr_entry = atr;
                peak = close;
                entry_sig = candles[i]["time"].clone();
                entry_date = candles[i + 1]["time"].clone();
                entry_price = buy_px;
            } else if holding && (sig == "exit" || stop) {
                holding = false;
                let sell_px = px * (1.0 - 0.0);
                let proceeds = shares * sell_px;
                let exit_fees = proceeds * 0.0;
                let cost = entry_price * shares;
                let pnl = (proceeds - exit_fees) - (cost + 0.0);
                tr.push(json!({"entry_signal_date":entry_sig,"entry_exec_date":entry_date,"entry_price":num(round(entry_price,4))?,"exit_signal_date":candles[i]["time"],"exit_exec_date":candles[i+1]["time"],"exit_price":num(round(sell_px,4))?,"shares":num(round(shares,6))?,"pnl":num(round(pnl,2))?,"ret_pct":if cost!=0.0{num(round(pnl/(cost+0.0)*100.0,3))?}else{"".into()},"status":"completed","exit_reason":if stop&&sig!="exit"{"stop"}else{"signal"}}));
                cash = cash + proceeds - exit_fees;
                shares = 0.0;
            }
        }
        if holding {
            let close = number(candles[n - 1].get("close"))?;
            let cost = entry_price * shares;
            let pnl = shares * close - cost;
            tr.push(json!({"entry_signal_date":entry_sig,"entry_exec_date":entry_date,"entry_price":num(round(entry_price,4))?,"exit_signal_date":"","exit_exec_date":"","exit_price":"","shares":num(round(shares,6))?,"pnl":num(round(pnl,2))?,"ret_pct":num(round(if cost==0.0{return Err(BacktestError::new("division by zero"));}else{pnl/cost}*100.0,3))?,"status":"open"}));
            eq[n - 1] = cash + shares * close;
        }
        let mut running_peak = f64::NEG_INFINITY;
        let mut mdd = f64::INFINITY;
        for e in &eq {
            if *e > running_peak {
                running_peak = *e;
            }
            let dd = (e - running_peak) / running_peak;
            if !dd.is_nan() && dd < mdd {
                mdd = dd;
            }
        }
        let completed: Vec<&Value> = tr.iter().filter(|t| t["status"] == "completed").collect();
        let wins = completed
            .iter()
            .filter(|t| t["ret_pct"].as_f64().unwrap_or(0.0) > 0.0)
            .count();
        let count = completed.len();
        let metrics = json!({"ret":num(round(eq.last().map(|v|(v-1.0)*100.0).unwrap_or(0.0),2))?,"mdd":num(round(if eq.is_empty(){0.0}else{mdd*100.0},2))?,"exposure":round(if held.is_empty(){0.0}else{held.iter().sum::<i32>() as f64/held.len() as f64*100.0},1),"completed":count,"winrate":round(if count==0{0.0}else{wins as f64/count as f64*100.0},1)});
        per.insert(strategy.into(), metrics);
        trades.insert(strategy.into(), tr.into());
    }
    if n < 2 {
        return Err(BacktestError::new(
            "single positional indexer is out-of-bounds",
        ));
    }
    let bh = round(
        (division(
            number(candles[n - 1].get("close"))?,
            number(candles[1].get("open"))?,
        )? - 1.0)
            * 100.0,
        2,
    );
    Ok(
        json!({"symbol":d["symbol"],"name":d["name"],"per":per,"trades":trades,"bh":num(bh)?,"note":"즉석 계산·일봉·t+1 시가·1%리스크·2ATR·비용 0 (참고용)"}),
    )
}

#[derive(Clone, Debug)]
pub struct P4Event {
    pub side: String,
    pub price: f64,
}
/// backtest_p4.simulate. zip과 같은 최단 길이까지만 계산한다.
pub fn p4_simulate(
    dates: &[String],
    opens: &[f64],
    closes: &[f64],
    events: &BTreeMap<String, P4Event>,
    commission_bps: f64,
    sell_tax_bps: f64,
    slippage_bps: f64,
) -> Result<(Vec<f64>, Vec<i32>), BacktestError> {
    let comm = commission_bps / 10000.0;
    let tax = sell_tax_bps / 10000.0;
    let slip = slippage_bps / 10000.0;
    let mut cash = 10000.0;
    let mut shares = 0.0;
    let mut equity = Vec::new();
    let mut held = Vec::new();
    for ((d, _), c) in dates.iter().zip(opens).zip(closes) {
        if let Some(e) = events.get(d) {
            if e.side == "buy" && cash > 0.0 {
                let fee = cash * comm;
                shares = division(cash - fee, e.price * (1.0 + slip)).map_err(|mut e| {
                    if e.message == "float division by zero" {
                        e.message = "division by zero".into();
                    }
                    e
                })?;
                cash = 0.0;
            } else if e.side == "sell" && shares > 0.0 {
                let px = e.price * (1.0 - slip);
                let proceeds = shares * px;
                cash = proceeds * (1.0 - comm - tax);
                shares = 0.0;
            }
        }
        equity.push(cash + shares * c);
        held.push(if shares > 0.0 { 1 } else { 0 });
    }
    Ok((equity, held))
}
pub fn p4_metrics(equity: &[f64], held: &[i32]) -> Result<Value, BacktestError> {
    let Some(first) = equity.first() else {
        return Err(BacktestError::new("list index out of range"));
    };
    let mut peak = *first;
    let mut dd: f64 = 0.0;
    for v in equity {
        if *v > peak {
            peak = *v;
        }
        dd = dd.min(division(*v, peak)? - 1.0);
    }
    Ok(
        json!({"net_ret_pct":num(round((division(*equity.last().unwrap_or(first),*first)?-1.0)*100.0,2))?,"mdd_pct":num(round(dd*100.0,2))?,"exposure_pct":round(held.iter().sum::<i32>() as f64/equity.len() as f64*100.0,1)}),
    )
}
