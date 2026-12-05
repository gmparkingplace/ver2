use crate::{
    Result,
    metrics::{delta, divide, latest},
    value::*,
};
use serde_json::{Value, json};

fn sorted(facts: &[Value], metric: Option<&str>) -> Vec<Value> {
    let mut v: Vec<_> = facts
        .iter()
        .filter(|f| metric.is_none_or(|m| f["metric"] == m))
        .cloned()
        .collect();
    v.sort_by(|a, b| text(&a["period_end"]).cmp(text(&b["period_end"])));
    v
}
pub(crate) fn market(vix: &[Value], short: &[Value]) -> Result<Value> {
    let mut result = json!({"vix":null,"short_interest":null,"limitations":[]});
    let mut limits = Vec::new();
    let v = sorted(vix, None);
    if let Some(last) = v.last() {
        let x = num(get(last, "value")?)?;
        let change = if v.len() > 20 && truth(&v[v.len() - 21]["value"]) {
            round(
                (divide(x, num(&v[v.len() - 21]["value"])?)? - 1.0) * 100.0,
                2,
            )
        } else {
            Value::Null
        };
        let recent = &v[v.len().saturating_sub(252)..];
        let mut below = 0;
        for f in recent {
            if num(get(f, "value")?)? <= x {
                below += 1;
            }
        }
        result["vix"] = json!({"date":last["period_end"],"close":round(x,2),"change_20d":change,"percentile_1y":round(below as f64/recent.len() as f64*100.0,1)});
    } else {
        limits.push("VIX 자료가 없어 시장 변동성 환경을 확인하지 못했습니다.");
    }
    let shares = sorted(short, Some("short_interest_shares"));
    let cover = sorted(short, Some("days_to_cover"));
    if let Some(s) = shares.last() {
        result["short_interest"] = json!({"settlement":get(s,"period_end")?,"shares":get(s,"value")?,"days_to_cover":cover.last().map(|f|f["value"].clone()),"fact_id":get(s,"fact_id")?,"source_doc_id":get(s,"source_doc_id")?});
    } else {
        limits.push("공매도 잔고가 없어 수급 보조 지표를 생략했습니다.");
    }
    result["limitations"] = json!(limits);
    Ok(result)
}
fn returns(rows: &[Value]) -> Result<Value> {
    let mut m = serde_json::Map::new();
    for d in [21, 63, 252] {
        let v = if rows.len() > d && truth(&rows[rows.len() - d - 1]["value"]) {
            round(
                (divide(
                    num(&rows[rows.len() - 1]["value"])?,
                    num(&rows[rows.len() - d - 1]["value"])?,
                )? - 1.0)
                    * 100.0,
                2,
            )
        } else {
            Value::Null
        };
        m.insert(d.to_string(), v);
    }
    Ok(Value::Object(m))
}
fn excess(a: &Value, b: &Value) -> Result<Value> {
    let mut m = serde_json::Map::new();
    for d in ["21", "63", "252"] {
        if !a[d].is_null() && !b[d].is_null() {
            m.insert(d.into(), round(num(&a[d])? - num(&b[d])?, 2));
        }
    }
    Ok(Value::Object(m))
}
pub(crate) fn relative(
    stock: &[Value],
    spy: &[Value],
    sector: &[Value],
    etf: Option<&str>,
) -> Result<Value> {
    let mut r = json!({"benchmark":"SPY","sector_etf":etf,"excess":{},"limitations":[]});
    let stock = sorted(stock, Some("close"));
    let spy = sorted(spy, Some("close"));
    if stock.is_empty() || spy.is_empty() {
        r["limitations"] = json!(["가격 자료가 없어 시장 대비 성과를 계산하지 않았습니다."]);
        return Ok(r);
    }
    let a = returns(&stock)?;
    let b = returns(&spy)?;
    r["excess"] = excess(&a, &b)?;
    r["stock_returns"] = a.clone();
    r["benchmark_returns"] = b;
    if sector.is_empty() {
        r["limitations"] = json!(["업종 비교 자료가 없어 시장 전체 비교만 제공합니다."]);
    } else {
        let c = returns(&sorted(sector, Some("close")))?;
        r["sector_returns"] = c.clone();
        r["sector_excess"] = excess(&a, &c)?;
    }
    Ok(r)
}
fn metric(
    id: &str,
    label: &str,
    value: Value,
    unit: &str,
    method: &str,
    sources: Vec<Value>,
) -> Value {
    json!({"id":id,"label":label,"value":value,"unit":unit,"method":method,"sources":sources})
}
fn ids(facts: &[Value], derived: &[Value], id: &str) -> Vec<Value> {
    let name = match id {
        "eps-diluted-ttm" => "eps_diluted",
        "free-cash-flow-ttm" => "operating_cash_flow",
        _ => "revenue",
    };
    let Some(d) = derived.iter().find(|d| d["id"] == id) else {
        return vec![];
    };
    let mut rows: Vec<_> = facts
        .iter()
        .filter(|f| {
            f["metric"] == name
                && text(&f["period_end"]) <= text(&d["period"]["end"])
                && text(&f["period_end"]) >= text(&d["period"]["start"])
        })
        .collect();
    rows.sort_by(|a, b| text(&a["period_end"]).cmp(text(&b["period_end"])));
    let mut ids: Vec<Value> = rows.iter().map(|f| f["fact_id"].clone()).collect();
    if id == "free-cash-flow-ttm" {
        let mut capex: Vec<_> = facts
            .iter()
            .filter(|f| {
                f["metric"] == "capex"
                    && text(&f["period_end"]) <= text(&d["period"]["end"])
                    && text(&f["period_end"]) >= text(&d["period"]["start"])
            })
            .collect();
        capex.sort_by(|a, b| text(&a["period_end"]).cmp(text(&b["period_end"])));
        ids.extend(capex.iter().map(|f| f["fact_id"].clone()));
    }
    ids
}
pub(crate) fn valuation(facts: &[Value], prices: &[Value], derived: &[Value]) -> Result<Value> {
    let mut r = json!({"price":null,"metrics":[],"limitations":[],"sources":[]});
    let mut metrics = Vec::new();
    let mut limits = Vec::<String>::new();
    let mut sources = Vec::new();
    let price = latest(prices, "close");
    let Some(p) = price else {
        r["limitations"] = json!(["가격 자료가 없어 가격 대비 지표를 계산하지 않았습니다."]);
        return Ok(r);
    };
    r["price"] = json!({"date":get(p,"period_end")?,"close":get(p,"value")?,"fact_id":get(p,"fact_id")?,"source_doc_id":get(p,"source_doc_id")?});
    sources.extend([p["fact_id"].clone(), p["source_doc_id"].clone()]);
    let Some(s) = latest(facts, "shares_outstanding").or_else(|| latest(facts, "shares_diluted"))
    else {
        r["limitations"] = json!(["주식수 자료가 없어 시가총액을 계산하지 않았습니다."]);
        r["sources"] = json!(sources);
        return Ok(r);
    };
    let note = if s["metric"] == "shares_outstanding" {
        "발행주식수"
    } else {
        limits.push("발행주식수 대신 희석주식수 가중평균을 사용해 시가총액이 근사값입니다.".into());
        "희석주식수(가중평균)"
    };
    let price = num(get(p, "value")?)?;
    let shares = num(get(s, "value")?)?;
    let cap = price * shares;
    sources.extend([s["fact_id"].clone(), s["source_doc_id"].clone()]);
    let base = vec![p["fact_id"].clone(), s["fact_id"].clone()];
    // 두 입력이 정수면 곱셈도 정수다. 큰 정수는 별도 십진 곱셈으로 보존한다.
    let market_cap = product(get(p, "value")?, get(s, "value")?)?;
    metrics.push(metric(
        "market-cap",
        "시가총액(근사)",
        market_cap.clone(),
        "USD",
        &format!("price×{note}"),
        base.clone(),
    ));
    let eps = derived.iter().find(|d| d["id"] == "eps-diluted-ttm");
    if let Some(e) = eps {
        let eps = num(&e["value"])?;
        if eps > 0.0 {
            let mut src = vec![p["fact_id"].clone()];
            src.extend(ids(facts, derived, "eps-diluted-ttm"));
            metrics.push(metric(
                "pe-ttm",
                "주가수익비율(최근 12개월)",
                round(divide(price, eps)?, 1),
                "ratio",
                "price/eps-ttm",
                src.clone(),
            ));
            metrics.push(metric(
                "earnings-yield-ttm",
                "이익수익률(최근 12개월)",
                round(divide(eps, price)? * 100.0, 2),
                "%",
                "eps-ttm/price",
                src,
            ));
        } else {
            limits
                .push("최근 12개월 주당이익이 0 이하라 주가수익비율을 계산하지 않았습니다.".into());
        }
    }
    let fcf = derived.iter().find(|d| d["id"] == "free-cash-flow-ttm");
    if let Some(f) = fcf
        && cap != 0.0
    {
        let fv = num(&f["value"])?;
        let mut src = base.clone();
        src.extend(ids(facts, derived, "free-cash-flow-ttm"));
        metrics.push(metric(
            "fcf-yield-ttm",
            "잉여현금흐름 수익률",
            round(fv / cap * 100.0, 2),
            "%",
            "fcf-ttm/market-cap",
            src,
        ));
        if fv <= 0.0 {
            limits
                .push("최근 12개월 잉여현금흐름이 0 이하라 수익률 해석에 주의해야 합니다.".into());
        }
    }
    if let (Some(c), Some(d)) = (latest(facts, "cash"), latest(facts, "debt_long_term")) {
        let enterprise = subtract(
            &sum(&[market_cap, get(d, "value")?.clone()])?,
            get(c, "value")?,
        )?;
        let src = vec![
            p["fact_id"].clone(),
            s["fact_id"].clone(),
            c["fact_id"].clone(),
            d["fact_id"].clone(),
        ];
        metrics.push(metric(
            "enterprise-value",
            "기업가치(근사)",
            enterprise.clone(),
            "USD",
            "market-cap+debt-cash",
            src.clone(),
        ));
        sources.extend([c["fact_id"].clone(), d["fact_id"].clone()]);
        if let Some(f) = fcf
            && num(&f["value"])? > 0.0
            && num(&enterprise)? > 0.0
        {
            let mut src = src;
            src.extend(ids(facts, derived, "free-cash-flow-ttm"));
            metrics.push(metric(
                "ev-fcf",
                "기업가치/잉여현금흐름",
                round(num(&enterprise)? / num(&f["value"])?, 1),
                "ratio",
                "enterprise-value/fcf-ttm",
                src,
            ));
        }
    } else {
        limits.push("현금·부채 자료가 함께 있지 않아 기업가치를 계산하지 않았습니다.".into());
    }
    if let Some(e) = latest(facts, "equity").filter(|e| num(&e["value"]).is_ok_and(|n| n > 0.0)) {
        let book = divide(num(&e["value"])?, shares)?;
        metrics.push(metric(
            "price-to-book",
            "주가순자산비율",
            round(divide(price, book)?, 1),
            "ratio",
            "price/book-value-per-share",
            vec![
                p["fact_id"].clone(),
                e["fact_id"].clone(),
                s["fact_id"].clone(),
            ],
        ));
        sources.extend([e["fact_id"].clone(), e["source_doc_id"].clone()]);
    } else {
        limits.push("자본이 0 이하라 주가순자산비율을 계산하지 않았습니다.".into());
    }
    if delta(&p["period_end"], &s["period_end"]).is_some_and(|d| d.abs() > 120) {
        limits.push(format!(
            "가격 기준일({})과 주식수 기준일({})이 달라 시가총액이 근사값입니다.",
            text(&p["period_end"]),
            text(&s["period_end"])
        ));
    }
    limits.extend([
        "배수는 현재 가격과 과거 공시 실적의 비교이며 미래 성장·할인율을 반영하지 않습니다.".into(),
        "배수는 과거 실적과 현재 가격의 비교입니다.".into(),
    ]);
    r["metrics"] = json!(metrics);
    r["limitations"] = json!(limits);
    r["sources"] = json!(sources);
    Ok(r)
}
fn product(a: &Value, b: &Value) -> Result<Value> {
    if type_name(a) == "int" && type_name(b) == "int" {
        let a = a.to_string();
        let b = b.to_string();
        let negative = a.starts_with('-') != b.starts_with('-');
        let a = a.trim_start_matches('-').as_bytes();
        let b = b.trim_start_matches('-').as_bytes();
        let mut digits = vec![0u32; a.len() + b.len()];
        for (i, x) in a.iter().rev().enumerate() {
            for (j, y) in b.iter().rev().enumerate() {
                digits[i + j] += u32::from(x - b'0') * u32::from(y - b'0');
            }
        }
        for i in 0..digits.len() - 1 {
            digits[i + 1] += digits[i] / 10;
            digits[i] %= 10;
        }
        while digits.len() > 1 && digits.last() == Some(&0) {
            digits.pop();
        }
        let s: String = digits
            .into_iter()
            .rev()
            .map(|n| (b'0' + n as u8) as char)
            .collect();
        Ok(Value::Number(serde_json::Number::from_string_unchecked(
            format!("{}{s}", if negative && s != "0" { "-" } else { "" }),
        )))
    } else {
        Ok(float(num(a)? * num(b)?))
    }
}
