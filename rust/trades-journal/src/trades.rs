use crate::{array, div, field, float, number, round, Result};
use serde_json::{json, Value};

/// 원본 전역 초기자본도 인자로 주입한다. 실제 API 경로는 1.0, 연구 기본은 10000.0.
#[derive(Clone, Debug)]
pub struct Options {
    pub initial_capital: f64,
    pub commission_bps: f64,
    pub sell_tax_bps: f64,
    pub slippage_bps: f64,
    pub include_fees: bool,
    pub risk: f64,
    pub k: f64,
    pub atr_col: String,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            initial_capital: 10000.0,
            commission_bps: 0.0,
            sell_tax_bps: 0.0,
            slippage_bps: 0.0,
            include_fees: false,
            risk: 0.01,
            k: 2.0,
            atr_col: "atr14".into(),
        }
    }
}
impl Options {
    pub fn from_value(v: &Value) -> Result<Self> {
        let mut o = Self::default();
        for (key, target) in [
            ("initial_capital", &mut o.initial_capital),
            ("commission_bps", &mut o.commission_bps),
            ("sell_tax_bps", &mut o.sell_tax_bps),
            ("slippage_bps", &mut o.slippage_bps),
            ("risk", &mut o.risk),
            ("k", &mut o.k),
        ] {
            if let Some(v) = v.get(key) {
                *target = float(v)?;
            }
        }
        if let Some(v) = v.get("include_fees") {
            o.include_fees = crate::truth(v);
        }
        if let Some(v) = v.get("atr_col").and_then(Value::as_str) {
            o.atr_col = v.into();
        }
        Ok(o)
    }
}
fn inc(st: &mut Value, key: &str) {
    st[key] = Value::from(st[key].as_u64().unwrap_or(0) + 1);
}
fn r(v: f64, d: usize) -> Value {
    number(round(v, d))
}

/// `trades_p3.build_sized` 또는 `build`: RangeIndex 순서의 행을 받는다.
/// 체결 수량은 반올림 전 값으로 계산하고 표시값만 원본 자리수로 반올림한다.
pub fn build(rows: &[Value], sig_col: &str, o: &Options, sized: bool) -> Result<Value> {
    // pandas가 숫자 열의 None을 NaN으로 승격하는 입력 경계도 보존한다.
    let mut normalized = rows.to_vec();
    for col in ["open", "close", o.atr_col.as_str()] {
        let numeric = rows
            .iter()
            .filter_map(|r| r.get(col))
            .filter(|v| !v.is_null())
            .all(|v| v.is_number() || v.is_boolean() || v.get("__float__").is_some());
        let any = rows
            .iter()
            .any(|r| r.get(col).is_some_and(|v| !v.is_null()));
        if numeric && any {
            for row in &mut normalized {
                if row.get(col).is_none_or(Value::is_null) {
                    row[col] = number(f64::NAN);
                }
            }
        }
    }
    let rows = normalized.as_slice();
    let (comm, tax, slip) = (
        o.commission_bps / 10000.0,
        o.sell_tax_bps / 10000.0,
        o.slippage_bps / 10000.0,
    );
    let (mut cash, mut shares, mut holding) = (o.initial_capital, 0.0, false);
    let (mut entry_sig, mut entry_date) = (Value::from(""), Value::from(""));
    let (mut entry_price, mut entry_fees, mut atr_entry, mut peak) = (0.0, 0.0, 0.0, 0.0);
    let mut trades = Vec::new();
    let mut stats = json!({"completed":0,"open":0,"unfilled":0,"skip_dup_entry":0,"skip_exit_flat":0,"fees_paid":0.0});
    if sized {
        stats["stop_exit"] = 0.into();
    }
    let (mut eq, mut held) = (Vec::new(), Vec::new());
    for (i, row) in rows.iter().enumerate() {
        let close = if sized {
            float(field(row, "close")?)?
        } else {
            0.0
        };
        if sized {
            if holding {
                if close > peak {
                    peak = close;
                }
                eq.push(cash + shares * close);
            } else {
                eq.push(cash);
            }
            held.push(if holding { 1 } else { 0 });
        }
        let sig = field(row, sig_col)?.as_str().unwrap_or("");
        let stop_hit = sized && holding && close < peak - o.k * atr_entry;
        if sig != "entry" && sig != "exit" && !stop_hit {
            continue;
        }
        if i + 1 >= rows.len() {
            inc(&mut stats, "unfilled");
            trades.push(json!({"entry_signal_date":if sized {if holding {entry_sig.clone()} else {"".into()}} else if sig=="entry" {field(row,"date_s")?.clone()} else {"".into()},"entry_exec_date":if sized&&holding {entry_date.clone()} else {"".into()},"entry_price":if sized&&holding {r(entry_price,4)} else {"".into()},"exit_signal_date":if sig=="exit" {field(row,"date_s")?.clone()} else {"".into()},"exit_exec_date":"","exit_price":"","shares":"","pnl":"","ret_pct":"","status":"unfilled"}));
            continue;
        }
        let nxt = &rows[i + 1];
        let px = float(field(nxt, "open")?)?;
        if sig == "entry" && !holding {
            if sized {
                let dist = o.k * float(field(row, &o.atr_col)?)?;
                if dist <= 0.0 {
                    continue;
                }
                let equity = cash + shares * close;
                let buy_px = px * (1.0 + slip);
                shares = div(equity * o.risk, dist)?;
                entry_fees = shares * buy_px * comm;
                cash -= shares * buy_px + entry_fees;
                atr_entry = float(field(row, &o.atr_col)?)?;
                peak = close;
                entry_price = buy_px;
            } else {
                entry_price = px * (1.0 + slip);
                entry_fees = cash * comm;
                shares = div(cash - entry_fees, entry_price)?;
                cash = 0.0;
            }
            holding = true;
            entry_sig = field(row, "date_s")?.clone();
            entry_date = field(nxt, "date_s")?.clone();
        } else if holding && (sig == "exit" || stop_hit) {
            if stop_hit && sig != "exit" {
                inc(&mut stats, "stop_exit");
            }
            holding = false;
            let sell_px = px * (1.0 - slip);
            let proceeds = shares * sell_px;
            let exit_fees = proceeds * (comm + tax);
            stats["fees_paid"] = number(float(&stats["fees_paid"])? + (entry_fees + exit_fees));
            let cost = entry_price * shares;
            let pnl = (proceeds - exit_fees) - (cost + entry_fees);
            let mut tr = json!({"entry_signal_date":entry_sig,"entry_exec_date":entry_date,"entry_price":r(entry_price,4),"exit_signal_date":field(row,"date_s")?,"exit_exec_date":field(nxt,"date_s")?,"exit_price":r(sell_px,4),"shares":r(shares,6),"pnl":r(pnl,2),"ret_pct":if cost!=0.0 {r(div(pnl,cost+entry_fees)?*100.0,3)} else {"".into()},"status":"completed"});
            if sized {
                tr["exit_reason"] = if stop_hit && sig != "exit" {
                    "stop"
                } else {
                    "signal"
                }
                .into();
            }
            if o.include_fees {
                tr["fees"] = r(entry_fees + exit_fees, 2);
            }
            trades.push(tr);
            inc(&mut stats, "completed");
            cash = if sized {
                cash + proceeds - exit_fees
            } else {
                proceeds - exit_fees
            };
            shares = 0.0;
        } else if sig == "entry" {
            inc(&mut stats, "skip_dup_entry");
        } else if sig == "exit" {
            inc(&mut stats, "skip_exit_flat");
        }
    }
    if holding {
        let last_close = float(field(&rows[rows.len() - 1], "close")?)?;
        let cost = entry_price * shares;
        let upnl = shares * last_close - cost;
        trades.push(json!({"entry_signal_date":entry_sig,"entry_exec_date":entry_date,"entry_price":r(entry_price,4),"exit_signal_date":"","exit_exec_date":"","exit_price":"","shares":r(shares,6),"pnl":r(upnl,2),"ret_pct":r(div(upnl,cost)?*100.0,3),"status":"open"}));
        inc(&mut stats, "open");
        if sized {
            let last = eq.len() - 1;
            eq[last] = cash + shares * last_close;
        }
    }
    Ok(if sized {
        json!([
            trades,
            stats,
            eq.into_iter().map(number).collect::<Vec<_>>(),
            held
        ])
    } else {
        json!([trades, stats])
    })
}

pub fn build_sized(rows: &[Value], sig_col: &str, options: &Options) -> Result<Value> {
    build(rows, sig_col, options, true)
}

/// `serve_dashboard.py` 255~291행. 프레임 조회는 호출자가 주입한다.
pub fn backtest(frame: &Value) -> Result<Value> {
    let candles = array(field(frame, "candles")?)?;
    let state = array(field(frame, "state")?)?;
    if candles.len() != state.len() {
        return Err("ValueError: All arrays must be of the same length".into());
    }
    let (mut per, mut all_trades) = (json!({}), json!({}));
    for strat in ["A", "B", "C", "F"] {
        let marks = array(field(field(frame, "marks")?, strat)?)?;
        let mut rows = Vec::new();
        for (c, s) in candles.iter().zip(state) {
            let t = field(c, "time")?;
            let side = marks
                .iter()
                .find(|m| m.get("time") == Some(t))
                .and_then(|m| m.get("side"))
                .cloned()
                .unwrap_or_else(|| "none".into());
            rows.push(json!({"date_s":t,"open":field(c,"open")?,"close":field(c,"close")?,"atr14":s.get("atr14").cloned().unwrap_or(Value::Null),"sig":side}));
        }
        let out = build_sized(
            &rows,
            "sig",
            &Options {
                initial_capital: 1.0,
                ..Options::default()
            },
        )?;
        let eq = array(&out[2])?
            .iter()
            .map(float)
            .collect::<Result<Vec<_>>>()?;
        let held = array(&out[3])?;
        let mut peak = f64::NEG_INFINITY;
        let mut mdd = f64::NAN;
        for x in &eq {
            if x.is_nan() {
                continue;
            }
            if *x > peak {
                peak = *x;
            }
            let dd = (x - peak) / peak;
            if mdd.is_nan() || dd < mdd {
                mdd = dd;
            }
        }
        let done: Vec<_> = array(&out[0])?
            .iter()
            .filter(|t| t["status"] == "completed")
            .collect();
        let wins = done
            .iter()
            .filter(|t| float(&t["ret_pct"]).is_ok_and(|x| x > 0.0))
            .count();
        per[strat] = json!({"ret":r(eq.last().map_or(0.0,|v|(v-1.0)*100.0),2),"mdd":r(if eq.is_empty(){0.0}else{mdd*100.0},2),"exposure":r(if held.is_empty(){0.0}else{held.iter().filter(|v|**v==1).count() as f64 /held.len() as f64*100.0},1),"completed":done.len(),"winrate":r(if done.is_empty(){0.0}else{wins as f64/done.len() as f64*100.0},1)});
        all_trades[strat] = out[0].clone();
    }
    if candles.len() < 2 {
        return Err("IndexError: single positional indexer is out-of-bounds".into());
    }
    let bh = r(
        (div(
            float(field(&candles[candles.len() - 1], "close")?)?,
            if candles[1]["open"].is_null()
                && candles
                    .iter()
                    .any(|c| c.get("open").is_some_and(|v| v.is_number()))
            {
                f64::NAN
            } else {
                float(field(&candles[1], "open")?)?
            },
        )? - 1.0)
            * 100.0,
        2,
    );
    Ok(
        json!({"symbol":field(frame,"symbol")?,"name":field(frame,"name")?,"per":per,"trades":all_trades,"bh":bh,"note":"즉석 계산·일봉·t+1 시가·1%리스크·2ATR·비용 0 (참고용)"}),
    )
}
