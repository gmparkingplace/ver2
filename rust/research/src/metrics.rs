use crate::{Error, Result, value::*};
use chrono::NaiveDate;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) fn day(v: &Value) -> Option<NaiveDate> {
    let s = v.as_str()?;
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(s, "%Y%m%d"))
        .ok()
}
pub(crate) fn delta(a: &Value, b: &Value) -> Option<i64> {
    Some((day(a)? - day(b)?).num_days())
}
fn rows(facts: &[Value], metric: &str, kind: u8) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for f in facts {
        if text(get(f, "metric")?) != metric {
            continue;
        }
        let start = &f["period_start"];
        let duration = delta(&f["period_end"], start);
        let matches = match kind {
            0 => !truth(start),
            1 => truth(start) && duration.is_some_and(|d| (70..=110).contains(&d)),
            _ => truth(start) && duration.is_some_and(|d| (330..=400).contains(&d)),
        };
        if matches {
            get(f, "period_end")?;
            rows.push(f.clone());
        }
    }
    rows.sort_by(|a, b| text(&a["period_end"]).cmp(text(&b["period_end"])));
    Ok(rows)
}
fn four(rows: &[Value]) -> Option<Vec<Value>> {
    if rows.len() < 4 {
        return None;
    }
    let a = &rows[rows.len() - 4..];
    if !(300..=430).contains(&delta(&a[3]["period_end"], &a[0]["period_start"])?) {
        return None;
    }
    for w in a.windows(2) {
        if !(-30..=30).contains(&delta(&w[1]["period_start"], &w[0]["period_end"])?) {
            return None;
        }
    }
    Some(a.to_vec())
}
fn period(rows: &[Value]) -> Value {
    if rows.is_empty() {
        Value::Null
    } else {
        json!({"start":rows[0]["period_start"],"end":rows[rows.len()-1]["period_end"]})
    }
}
#[derive(Clone)]
struct Block {
    value: Value,
    basis: &'static str,
    method: &'static str,
    period: Value,
}
fn ttm(facts: &[Value], metric: &str) -> Result<Option<Block>> {
    let q = rows(facts, metric, 1)?;
    let a = rows(facts, metric, 2)?;
    if let Some(q) = four(&q)
        && (a.is_empty() || text(&q[3]["period_end"]) >= text(&a[a.len() - 1]["period_end"]))
    {
        return Ok(Some(Block {
            value: sum(&q
                .iter()
                .map(|r| get(r, "value").cloned())
                .collect::<Result<Vec<_>>>()?)?,
            basis: "quarters",
            method: "sum-last-4-quarters",
            period: period(&q),
        }));
    }
    Ok(a.last().map(|a| Block {
        value: a["value"].clone(),
        basis: "annual",
        method: "latest-fiscal-year",
        period: period(std::slice::from_ref(a)),
    }))
}
fn aligned<'a>(block: &'a Option<Block>, reference: &Block) -> Option<&'a Block> {
    block.as_ref().filter(|b| {
        b.basis == reference.basis
            && delta(&b.period["end"], &reference.period["end"]).is_some_and(|d| d.abs() <= 12)
    })
}
fn prior(facts: &[Value], metric: &str, block: &Block) -> Result<Value> {
    let q = rows(facts, metric, 1)?;
    let a = rows(facts, metric, 2)?;
    if block.basis == "quarters" {
        if q.len() >= 8
            && let Some(q) = four(&q[q.len() - 8..q.len() - 4])
        {
            return sum(&q
                .iter()
                .map(|f| get(f, "value").cloned())
                .collect::<Result<Vec<_>>>()?);
        }
    } else if a.len() >= 2 {
        return Ok(get(&a[a.len() - 2], "value")?.clone());
    }
    Ok(Value::Null)
}
fn year_ago(rows: &[Value]) -> Option<&Value> {
    let last = rows.last()?;
    rows[..rows.len() - 1].iter().rev().find(|r| {
        delta(&r["period_start"], &last["period_start"])
            .is_some_and(|d| (330..=400).contains(&d.abs()))
    })
}
fn growth(a: &Value, b: &Value) -> Result<Value> {
    if a.is_null() || b.is_null() {
        return Ok(Value::Null);
    }
    let b = num(b)?;
    if b <= 0.0 {
        return Ok(Value::Null);
    }
    Ok(round((num(a)? - b) / b * 100.0, 2))
}
fn ratio(a: &Value, b: &Value) -> Result<Value> {
    if a.is_null() || b.is_null() {
        return Ok(Value::Null);
    }
    let b = num(b)?;
    if b == 0.0 {
        return Ok(Value::Null);
    }
    Ok(round(num(a)? / b * 100.0, 2))
}
fn label(id: &str) -> &str {
    match id {
        "revenue-quarter" => "최근 분기 매출",
        "revenue-yoy" => "분기 매출 전년 대비",
        "revenue-ttm" => "최근 4분기 매출",
        "revenue-ttm-yoy" => "최근 4분기 매출 전년 대비",
        "gross-margin-ttm" => "최근 4분기 매출총이익률",
        "operating-margin-ttm" => "최근 4분기 영업이익률",
        "net-margin-ttm" => "최근 4분기 순이익률",
        "operating-cash-flow-ttm" => "최근 4분기 영업현금흐름",
        "capex-ttm" => "최근 4분기 설비투자",
        "free-cash-flow-ttm" => "최근 4분기 잉여현금흐름(영업현금흐름-설비투자)",
        "free-cash-flow-margin-ttm" => "최근 4분기 잉여현금흐름률",
        "eps-diluted-ttm" => "최근 4분기 희석주당이익 합계",
        "shares-diluted-yoy" => "희석주식수 전년 대비",
        "cash-latest" => "최근 현금성자산",
        "debt-latest" => "최근 장기부채",
        "equity-latest" => "최근 자본",
        _ => id,
    }
}
fn entry(id: &str, value: Value, unit: &str, method: &str, period: Value) -> Value {
    json!({"id":id,"label":label(id),"value":value,"unit":unit,"method":method,"period":period})
}
pub(crate) struct Calculation {
    pub metrics: Vec<Value>,
    pub limitations: Vec<String>,
    pub missing: Vec<String>,
}
pub(crate) fn build(input: &[Value]) -> Result<Calculation> {
    let mut facts: Vec<Value> = Vec::new();
    for f in input {
        let metric = get(f, "metric")?;
        get(f, "period_end")?;
        if let Some(i) = facts.iter().position(|a| {
            a["metric"] == *metric
                && a["period_start"] == f["period_start"]
                && a["period_end"] == f["period_end"]
        }) {
            facts[i] = f.clone();
        } else {
            facts.push(f.clone());
        }
    }
    let mut derived = Vec::new();
    let mut limits = Vec::new();
    let rq = rows(&facts, "revenue", 1)?;
    let rt = ttm(&facts, "revenue")?;
    if let Some(last) = rq.last() {
        derived.push(entry(
            "revenue-quarter",
            get(last, "value")?.clone(),
            "USD",
            "latest-quarter",
            period(std::slice::from_ref(last)),
        ));
        let g = growth(
            get(last, "value")?,
            year_ago(&rq).map(|r| &r["value"]).unwrap_or(&Value::Null),
        )?;
        if !g.is_null() {
            derived.push(entry(
                "revenue-yoy",
                g,
                "%",
                "quarter-year-over-year",
                Value::Null,
            ));
        } else {
            limits.push("분기 매출의 전년 동기 비교값을 확인하지 못했습니다.".into());
        }
    }
    if let Some(rt) = &rt {
        derived.push(entry(
            "revenue-ttm",
            rt.value.clone(),
            "USD",
            rt.method,
            rt.period.clone(),
        ));
        let g = growth(&rt.value, &prior(&facts, "revenue", rt)?)?;
        if !g.is_null() {
            derived.push(entry(
                "revenue-ttm-yoy",
                g,
                "%",
                "ttm-year-over-year",
                Value::Null,
            ));
        } else {
            limits.push("직전 12개월 매출의 전년 비교값을 확인하지 못했습니다.".into());
        }
    } else {
        limits.push("최근 12개월 매출을 만들 분기 또는 회계연도 자료가 부족합니다.".into());
    }
    for (metric, id) in [
        ("gross_profit", "gross-margin-ttm"),
        ("operating_income", "operating-margin-ttm"),
        ("net_income", "net-margin-ttm"),
    ] {
        if let Some(rt) = &rt
            && let Some(b) = aligned(&ttm(&facts, metric)?, rt)
        {
            let v = ratio(&b.value, &rt.value)?;
            if !v.is_null() {
                derived.push(entry(
                    id,
                    v,
                    "%",
                    &format!("{}-ratio", b.method),
                    rt.period.clone(),
                ));
            }
        }
    }
    let ocf = ttm(&facts, "operating_cash_flow")?;
    let capex = ttm(&facts, "capex")?;
    for (block, id) in [(&ocf, "operating-cash-flow-ttm"), (&capex, "capex-ttm")] {
        if let Some(b) = block {
            derived.push(entry(
                id,
                b.value.clone(),
                "USD",
                b.method,
                b.period.clone(),
            ));
        }
    }
    if let Some((o, c)) = ocf
        .as_ref()
        .and_then(|o| aligned(&capex, o).map(|c| (o, c)))
    {
        let free = subtract(&o.value, &c.value)?;
        derived.push(entry(
            "free-cash-flow-ttm",
            free.clone(),
            "USD",
            "operating-cash-flow-minus-capex",
            o.period.clone(),
        ));
        if let Some(r) = aligned(&rt, o) {
            let v = ratio(&free, &r.value)?;
            if !v.is_null() {
                derived.push(entry(
                    "free-cash-flow-margin-ttm",
                    v,
                    "%",
                    "ttm-ratio",
                    o.period.clone(),
                ));
            }
        }
    } else {
        limits.push(
            if ocf.is_none() {
                "최근 12개월 영업현금흐름을 확보하지 못해 잉여현금흐름을 계산하지 않았습니다."
            } else if capex.is_none() {
                "최근 12개월 설비투자를 확보하지 못해 잉여현금흐름을 계산하지 않았습니다."
            } else {
                "영업현금흐름과 설비투자의 기준 기간이 달라 잉여현금흐름을 계산하지 않았습니다."
            }
            .into(),
        );
    }
    if let Some(e) = ttm(&facts, "eps_diluted")? {
        derived.push(entry(
            "eps-diluted-ttm",
            if type_name(&e.value) == "int" {
                e.value.clone()
            } else {
                round(num(&e.value)?, 4)
            },
            "USD/shares",
            e.method,
            e.period,
        ));
    }
    let shares = rows(&facts, "shares_diluted", 1)?;
    if let Some(last) = shares.last() {
        let v = growth(
            get(last, "value")?,
            year_ago(&shares)
                .map(|s| &s["value"])
                .unwrap_or(&Value::Null),
        )?;
        if !v.is_null() {
            derived.push(entry(
                "shares-diluted-yoy",
                v,
                "%",
                "quarter-year-over-year",
                Value::Null,
            ));
        }
    }
    for (metric, id) in [
        ("cash", "cash-latest"),
        ("debt_long_term", "debt-latest"),
        ("equity", "equity-latest"),
    ] {
        if let Some(last) = rows(&facts, metric, 0)?.last() {
            derived.push(entry(
                id,
                get(last, "value")?.clone(),
                "USD",
                "latest-balance",
                json!({"start":null,"end":last["period_end"]}),
            ));
        }
    }
    let present: BTreeSet<_> = facts.iter().map(|f| text(&f["metric"])).collect();
    let missing: Vec<_> = [
        "capex",
        "cash",
        "debt_long_term",
        "net_income",
        "operating_cash_flow",
        "revenue",
        "shares_diluted",
    ]
    .into_iter()
    .filter(|m| !present.contains(m))
    .map(str::to_owned)
    .collect();
    for m in &missing {
        limits.push(format!("{m} 자료가 없어 해당 계산을 생략했습니다."));
    }
    Ok(Calculation {
        metrics: derived,
        limitations: limits,
        missing,
    })
}
pub(crate) fn latest<'a>(facts: &'a [Value], metric: &str) -> Option<&'a Value> {
    facts
        .iter()
        .filter(|f| f["metric"] == metric)
        .max_by(|a, b| text(&a["period_end"]).cmp(text(&b["period_end"])))
}
pub(crate) fn divide(a: f64, b: f64) -> Result<f64> {
    if b == 0.0 {
        Err(Error::new("ZeroDivisionError", "float division by zero"))
    } else {
        Ok(a / b)
    }
}
