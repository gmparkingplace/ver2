use crate::{Result, metrics::latest, value::*};
use serde_json::{Value, json};
fn finite(v: &Value) -> Option<f64> {
    num(v).ok().filter(|n| n.is_finite())
}
fn rounded(v: Option<f64>) -> Value {
    v.map(|n| round(n, 2)).unwrap_or(Value::Null)
}
pub(crate) fn build(valuation: &Value, derived: &[Value], facts: &[Value]) -> Result<Value> {
    let mut r = json!({"price":null,"technical":null,"valuation":null,"overlap":null,"invalidation":null,"assumptions":[],"limitations":[]});
    let mut limits = vec!["차트 지지·저항 수준을 받지 못해 기술적 가격대를 계산하지 않았습니다."];
    let price = finite(&valuation["price"]["close"]);
    r["price"] = rounded(price);
    let metric = |id: &str| {
        derived
            .iter()
            .find(|d| d["id"] == id)
            .and_then(|d| finite(&d["value"]))
    };
    let fact = |id: &str| latest(facts, id).and_then(|f| finite(&f["value"]));
    let shares = fact("shares_outstanding").or_else(|| fact("shares_diluted"));
    let per = |v: Option<f64>| {
        v.filter(|n| *n != 0.0)
            .zip(shares.filter(|s| *s > 0.0))
            .map(|(v, s)| v / s)
    };
    let eps = metric("eps-diluted-ttm");
    let fcf = per(metric("free-cash-flow-ttm"));
    let book = per(fact("equity"));
    let cash = per(fact("cash"));
    let revenue = per(metric("revenue-ttm"));
    r["psr"] = if let Some(rev) = revenue.filter(|n| *n > 0.0) {
        json!({"revenuePerShare":round(rev,2),"current":rounded(price.filter(|p|*p!=0.0).map(|p|p/rev)),"table":([1,2,3,5,10].map(|m|json!({"multiple":m,"price":round(rev*m as f64,2)})))})
    } else {
        Value::Null
    };
    let mut prices = Vec::new();
    let mut methods = Vec::new();
    if let Some(e) = eps.filter(|e| *e > 0.0) {
        prices.extend([15.0, 20.0, 25.0].map(|n| e * n));
        methods.push("P/E 15~25배");
    }
    if let Some(f) = fcf.filter(|f| *f > 0.0) {
        prices.extend([0.05, 0.04, 0.03].map(|n| f / n));
        methods.push("FCF 수익률 3~5%");
    }
    if prices.is_empty()
        && let Some(rev) = revenue.filter(|n| *n > 0.0)
    {
        prices.extend([rev, rev * 5.0]);
        methods.push("PSR 1~5배");
    }
    if prices.is_empty() {
        if let Some(b) = book.filter(|b| *b > 0.0) {
            prices.extend([b, b * 2.0, b * 3.0]);
            methods.push("자본 1~3배");
        }
        if let Some(c) = cash.filter(|c| *c > 0.0) {
            prices.push(c);
            methods.push("주당 현금");
        }
    }
    if prices.is_empty() {
        limits.push("주당이익·현금흐름·자본·현금이 부족해 가치 기준 가격대를 만들지 못했습니다.");
    } else {
        r["valuation"] = json!({"low":round(prices.iter().copied().fold(f64::INFINITY,f64::min),2),"high":round(prices.iter().copied().fold(f64::NEG_INFINITY,f64::max),2),"eps":rounded(eps),"fcfPerShare":rounded(fcf),"bookPerShare":rounded(book),"cashPerShare":rounded(cash),"methods":methods});
    }
    r["assumptions"] = json!([
        "이익이 나는 기업은 P/E 15~25배, FCF 수익률 3~5%를 가정했습니다.",
        "적자·초기 기업은 PSR 1~5배를 가정하고, PSR 배수표를 함께 표시합니다.",
        "기술적 구간은 최근 10봉 저점과 20·60봉 평균을 지지 후보로 사용했습니다."
    ]);
    limits.extend([
        "가정을 바꾸면 값이 달라집니다.",
        "과거 배수 범위·성장률·할인율을 반영하지 않았습니다.",
        "최근 10봉 저점 아래로 종가가 이탈하면 기술적 지지 가정을 다시 검토해야 합니다.",
    ]);
    r["limitations"] = json!(limits);
    // Python round(int, n)는 int를 그대로 반환한다.
    if let Some(p) = valuation
        .get("price")
        .and_then(|p| p.get("close"))
        .filter(|v| type_name(v) == "int")
    {
        r["price"] = p.clone();
    }
    if let Some(e) = derived
        .iter()
        .find(|d| d["id"] == "eps-diluted-ttm")
        .map(|d| &d["value"])
        .filter(|v| type_name(v) == "int")
        && !r["valuation"].is_null()
    {
        r["valuation"]["eps"] = e.clone();
        if methods.len() == 1 && methods[0] == "P/E 15~25배" {
            let e = num(e)?;
            r["valuation"]["low"] = parse(&format!("{:.0}", e * 15.0))?;
            r["valuation"]["high"] = parse(&format!("{:.0}", e * 25.0))?;
        }
    }
    Ok(r)
}
