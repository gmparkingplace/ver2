use crate::{array, field, float, number, round, text, Result};
use serde_json::{json, Value};
use std::collections::HashSet;

/// 원본 `clean`: NaN만 null로 바꾸며 무한대는 남긴다.
pub fn clean(v: &Value) -> Value {
    match v {
        Value::Object(m) if m.get("__float__") == Some(&Value::from("NaN")) => Value::Null,
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), clean(v))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(clean).collect()),
        _ => v.clone(),
    }
}
/// 신호 원장. 원본의 파일 조회·해시 계산·병합을 주입 경계로 분리한다.
/// `rows`는 날짜 병합이 끝난 행, `code_hash`·`data_hash`·`seen`도 호출자 소유다.
/// 같은 실행 안의 중복 event_id는 제거하지 않는 원본 동작을 보존한다.
pub fn build(input: &Value) -> Result<Value> {
    let rows = array(field(input, "rows")?)?;
    let hash = text(field(input, "code_hash")?);
    let data = text(field(input, "data_hash")?);
    let target = input
        .get("target")
        .map(text)
        .unwrap_or_else(|| "SATL".into());
    let eval = input
        .get("eval_start")
        .and_then(Value::as_str)
        .unwrap_or("2022-09-01");
    let run = format!(
        "exp002-{}-{}",
        data.chars().take(8).collect::<String>(),
        hash
    );
    let version = data.chars().take(12).collect::<String>();
    let mut positions = [0; 3];
    let mut events = Vec::new();
    for row in rows {
        let date = text(field(row, "date_s")?);
        if date.as_str() < eval {
            continue;
        }
        for (i, (strat, col, cols)) in [
            ("A", "sigA", vec!["sma20", "sma60"]),
            ("B", "sigB", vec!["rsi14"]),
            ("C", "sigC", vec!["don_hi20", "don_lo10"]),
        ]
        .iter()
        .enumerate()
        {
            let side = field(row, col)?.as_str().unwrap_or("");
            if !["entry", "exit"].contains(&side) {
                continue;
            }
            let (code, desc) = match (*strat, side) {
                ("A", "entry") => ("A_ENTRY_SMA_CROSS_UP", "SMA20이 SMA60을 상향 교차"),
                ("A", _) => ("A_EXIT_SMA_CROSS_DOWN", "SMA20이 SMA60을 하향 교차"),
                ("B", "entry") => ("B_ENTRY_RSI_UP_30", "RSI14가 30을 상향 교차"),
                ("B", _) => ("B_EXIT_RSI_DOWN_70", "RSI14가 70을 하향 교차"),
                ("C", "entry") => ("C_ENTRY_DONCHIAN_BREAK", "종가가 직전 20봉 최고가 초과"),
                _ => ("C_EXIT_DONCHIAN_BREAK", "종가가 직전 10봉 최저가 하회"),
            };
            let before = positions[i];
            let repeated = (side == "entry" && before == 1) || (side == "exit" && before == 0);
            positions[i] = if side == "entry" { 1 } else { 0 };
            let mut ind = json!({});
            for col in cols {
                ind[*col] = field(row, col)?.clone();
            }
            events.push(clean(&json!({"event_id":format!("{run}|{strat}|{target}|{date}|{side}"),"run_id":run,"strategy":strat,"rule_version":"research-2026-09-03","symbol":target,"market":"USA","timeframe":"1D","signal_bar_close":format!("{date}T16:00:00-04:00"),"record_type":"historical_reconstruction","side":side,"reason_code":code,"reason_desc":desc,"indicator_now":ind,"signal_price":number(round(float(field(row,"close")?)?,4)),"position_before":before,"repeated_signal":repeated,"filter":null,"filter_decision":"allowed","execution":null,"market_ref":{"id":"IWM","type":"ETF","trend":field(row,"trend_mkt")?,"beta_60":field(row,"beta_mkt_60")?,"corr_60":field(row,"corr_mkt_60")?,"r2_60":field(row,"r2_mkt_60")?},"sector_ref":{"id":"ITA","type":"ETF","trend":field(row,"trend_sec")?,"beta_60":field(row,"beta_sec_60")?,"corr_60":field(row,"corr_sec_60")?,"r2_60":field(row,"r2_sec_60")?},"rel_pp":{"stock_mkt":field(row,"rel_stock_mkt_pp")?,"stock_sec":field(row,"rel_stock_sec_pp")?},"estimation":{"window":60,"na_reason_mkt":field(row,"na_mkt_60")?,"na_reason_sec":field(row,"na_sec_60")?},"data_version":version,"code_hash":hash,"source":"yfinance"})));
        }
    }
    let seen: HashSet<String> = input
        .get("seen")
        .map(array)
        .transpose()?
        .unwrap_or(&[])
        .iter()
        .map(text)
        .collect();
    let new: Vec<_> = events
        .iter()
        .filter(|e| !seen.contains(&text(&e["event_id"])))
        .cloned()
        .collect();
    let mut table=String::from("# P2c 근거 열람표 (저장값, 재계산값 아님)\n\n| 봉 | 전략 | 방향 | 근거 | 지표값 | 시장/섹터 추세 | 베타m60/s60 |\n| --- | --- | --- | --- | --- | --- | ---: |\n");
    for e in &events {
        table.push_str(&format!(
            "| {} | {} | {} | {} | {} | {}/{} | {}/{} |\n",
            text(&e["signal_bar_close"])
                .chars()
                .take(10)
                .collect::<String>(),
            text(&e["strategy"]),
            if e["side"] == "entry" {
                "매수"
            } else {
                "청산"
            },
            text(&e["reason_desc"]),
            crate::repr(&e["indicator_now"]),
            text(&e["market_ref"]["trend"]),
            text(&e["sector_ref"]["trend"]),
            text(&e["market_ref"]["beta_60"]),
            text(&e["sector_ref"]["beta_60"])
        ));
    }
    Ok(
        json!({"events":events,"new":new,"table":table,"summary":format!("run_id={run} events={} appended={} ledger_total={}\n",events.len(),new.len(),seen.len()+new.len())}),
    )
}
