//! 후보·확인·재시험·실패·만료의 순차 수명과 추가 전용 사건.
use crate::{evidence as ev, f, geometry as geo, sum, JsonParams, RULE_VERSION};
use chart_pattern_engine::{atr14, Candle, PivotPrefix};
use serde_json::{json, Value};
fn terminal(c: &Value) -> bool {
    matches!(
        c["phase"].as_str(),
        Some("failed" | "expired" | "invalidated")
    )
}
fn price(close: f64, trigger: f64, sign: f64) -> String {
    if close == trigger {
        "close-at-trigger"
    } else if sign * (close - trigger) > 0.0 {
        "close-beyond-trigger"
    } else {
        "close-short-of-trigger"
    }
    .into()
}
fn invalidation(c: &Value) -> f64 {
    let extreme = c["peaks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| f(&p[1]))
        .reduce(|a, b| {
            if f(&c["sign"]) < 0.0 {
                a.max(b)
            } else {
                a.min(b)
            }
        })
        .unwrap_or(0.0);
    extreme - f(&c["sign"]) * 0.3 * f(&c["atr0"])
}
fn codes(c: &Value, initial: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut v: Vec<_> = initial.into_iter().collect();
    v.extend(ev::context(c));
    v
}
fn emit(
    c: &mut Value,
    rows: &[Value],
    i: usize,
    kind: &str,
    snapshot: Value,
) -> Result<(), String> {
    let count = c["events"].as_array().map_or(0, Vec::len);
    let id = chart_market_store::revision(&json!([c["patternId"], kind, rows[i]["time"], count]))
        .map_err(|e| e.to_string())?;
    let event = json!({"eventId":id,"patternId":c["patternId"],"eventType":kind,"observedAt":rows[i]["time"],"effectiveBarTime":rows[i]["time"],"dataRevision":c["dataRevision"],"snapshot":snapshot});
    c["events"]
        .as_array_mut()
        .ok_or("invalid-events")?
        .push(event);
    Ok(())
}
// 원본 _snapshot의 인수 순서와 공개 스냅샷 구성 순서를 그대로 유지한다.
#[allow(clippy::too_many_arguments)]
fn snapshot(
    close: &Value,
    neck: &Value,
    trigger: f64,
    inv: f64,
    ratio: &Value,
    status: &str,
    phase: &str,
    reasons: &[String],
) -> Value {
    json!({"close":close,"neckline":neck,"triggerPrice":trigger,"invalidationPrice":inv,"volumeRatio":ratio,"volumeStatus":status,"phaseAfter":phase,"reasons":ev::reasons(reasons)})
}
fn evaluate(c: &mut Value, i: usize, rows: &[Value]) -> Result<(), String> {
    let (sign, atr) = (f(&c["sign"]), f(&c["atr0"]));
    let neck = geo::neckline(c, i);
    let close = &rows[i]["close"];
    let trigger = f(&neck) + sign * 0.1 * atr;
    let inv = f(&neck) - sign * 0.3 * atr;
    let phase = c["phase"].as_str().unwrap_or("candidate").to_owned();
    let shown = if phase == "candidate" {
        invalidation(c)
    } else {
        inv
    };
    let beyond = sign * (f(close) - trigger) > 0.0;
    let previous = c["lastBeyond"].clone();
    c["lastBeyond"] = json!(beyond);
    c["last"] = json!({"index":i,"time":rows[i]["time"],"neckline":neck,"triggerPrice":trigger,"invalidationPrice":shown,"close":close});
    let (ratio, status) = ev::volume(rows, i);
    c["latestVolume"] = json!({"ratio":ratio,"status":status});
    let reasons = codes(
        c,
        [price(f(close), trigger, sign), format!("volume-{status}")],
    );
    let mut snap = snapshot(
        close, &neck, trigger, shown, &ratio, status, &phase, &reasons,
    );
    if phase == "candidate" {
        if beyond {
            c["phase"] = json!("confirmed");
            c["confirmedIndex"] = json!(i);
            c["confirmedAt"] = rows[i]["time"].clone();
            c["triggerAtEvent"] = json!(trigger);
            c["necklineAtEvent"] = neck.clone();
            c["invalidationAtEvent"] = json!(inv);
            c["breakoutVolume"] = json!({"ratio":ratio,"status":status});
            c["last"]["invalidationPrice"] = json!(inv);
            snap["phaseAfter"] = json!("confirmed");
            let mut r = reasons;
            r.push("breakout-confirmed".into());
            snap["reasons"] = ev::reasons(&r);
            snap["triggerPriceAtEvent"] = json!(trigger);
            snap["necklineAtEvent"] = neck;
            snap["invalidationPriceAtEvent"] = json!(inv);
            snap["invalidationPrice"] = json!(inv);
            emit(c, rows, i, "breakout-confirmed", snap)?;
        } else if sign * (f(close) - shown) < 0.0 {
            c["phase"] = json!("invalidated");
            c["closedAt"] = rows[i]["time"].clone();
            snap["phaseAfter"] = json!("invalidated");
            snap["reasons"] = ev::reasons(&codes(c, ["candidate-invalidated".into()]));
            emit(c, rows, i, "candidate-invalidated", snap)?;
        } else if i - geo::idx(&c["discoveredIndex"]) > 20 {
            c["phase"] = json!("expired");
            c["closedAt"] = rows[i]["time"].clone();
            c["expiredBeforeConfirmation"] = json!(true);
            snap["phaseAfter"] = json!("expired");
            snap["reasons"] = ev::reasons(&codes(c, ["candidate-expired".into()]));
            emit(c, rows, i, "expired", snap)?;
        }
        return Ok(());
    }
    if terminal(c) {
        return Ok(());
    }
    if sign * (f(close) - inv) < 0.0 {
        c["phase"] = json!("failed");
        c["closedAt"] = rows[i]["time"].clone();
        snap["phaseAfter"] = json!("failed");
        snap["reasons"] = ev::reasons(&codes(c, ["breakout-failed".into()]));
        emit(c, rows, i, "breakout-failed", snap)?;
        return Ok(());
    }
    if i - geo::idx(&c["confirmedIndex"]) > 30 {
        c["phase"] = json!("expired");
        c["closedAt"] = rows[i]["time"].clone();
        snap["phaseAfter"] = json!("expired");
        snap["reasons"] = ev::reasons(&codes(c, ["tracking-expired".into()]));
        emit(c, rows, i, "expired", snap)?;
        return Ok(());
    }
    let band = 0.15 * atr;
    let touch = f(&rows[i]["low"]) <= f(&neck) + band && f(&rows[i]["high"]) >= f(&neck) - band;
    if matches!(phase.as_str(), "confirmed" | "holding")
        && i != geo::idx(&c["confirmedIndex"])
        && touch
    {
        c["phase"] = json!("retesting");
        c["retestVolumes"] = json!([]);
        let baseline = if i >= 20 {
            sum(rows[i - 20..i].iter().map(|r| f(&r["volume"]))) / 20.0
        } else {
            0.0
        };
        c["retestBaselineVolume"] = if baseline > 0.0 {
            json!(baseline)
        } else {
            Value::Null
        };
        c["retestIndex"] = json!(i);
        snap["phaseAfter"] = json!("retesting");
        snap["reasons"] = ev::reasons(&codes(c, ["retest-in-progress".into()]));
        emit(c, rows, i, "retest-started", snap.clone())?;
    } else if phase == "retesting" && beyond && previous == false {
        c["phase"] = json!("holding");
        snap["phaseAfter"] = json!("holding");
        snap["reasons"] = ev::reasons(&codes(c, ["retest-held".into()]));
        emit(c, rows, i, "retest-held", snap.clone())?;
    }
    if c["phase"] == "retesting" && touch {
        c["retestVolumes"]
            .as_array_mut()
            .ok_or("invalid-retest-volumes")?
            .push(rows[i]["volume"].clone());
        let baseline = f(&c["retestBaselineVolume"]);
        if baseline > 0.0 {
            let volumes = c["retestVolumes"]
                .as_array()
                .ok_or("invalid-retest-volumes")?;
            c["retestVolume"] = json!({"ratio":(sum(volumes.iter().map(f))/volumes.len() as f64)/baseline,"bars":volumes.len(),"baselineBars":20});
        }
    }
    if c["boosted"] != true
        && matches!(
            c["phase"].as_str(),
            Some("confirmed" | "retesting" | "holding")
        )
        && beyond
        && status == "supported"
    {
        c["boosted"] = json!(true);
        c["boostedAt"] = rows[i]["time"].clone();
        snap["phaseAfter"] = c["phase"].clone();
        snap["reasons"] = ev::reasons(&codes(c, ["volume-boosted-later".into()]));
        emit(c, rows, i, "volume-supported", snap)?;
    }
    Ok(())
}
fn public(c: &Value, rows: &[Value], eligibility: &Value, revision: &Value) -> Value {
    let last = &c["last"];
    let points = geo::points(c, rows);
    let mut price_code = price(f(&last["close"]), f(&last["triggerPrice"]), f(&c["sign"]));
    if c["phase"] == "confirmed" && price_code == "close-short-of-trigger" {
        price_code = "close-back-inside-trigger".into();
    }
    let status = c["latestVolume"]["status"].as_str().unwrap_or("unknown");
    let initial = match c["phase"].as_str().unwrap_or("") {
        "retesting" => vec!["retest-in-progress".into(), format!("volume-{status}")],
        "holding" => vec!["retest-held".into(), format!("volume-{status}")],
        "failed" => vec!["breakout-failed".into()],
        "invalidated" => vec!["candidate-invalidated".into()],
        "expired" => vec![if c["expiredBeforeConfirmation"] == true {
            "candidate-expired"
        } else {
            "tracking-expired"
        }
        .into()],
        _ => vec![price_code, format!("volume-{status}")],
    };
    let mut eligibility = eligibility.clone();
    eligibility["evaluatedThrough"] = last["time"].clone();
    let mut evidence = c["base"].clone();
    evidence["breakoutVolume"] = if c["breakoutVolume"].is_null() {
        json!({"ratio":null,"status":"unknown","baselineBars":20})
    } else {
        json!({"ratio":c["breakoutVolume"]["ratio"],"status":c["breakoutVolume"]["status"],"baselineBars":20})
    };
    evidence["latestVolume"] = c["latestVolume"].clone();
    evidence["volumeBoostedAt"] = c["boostedAt"].clone();
    evidence["retestVolume"] = c["retestVolume"].clone();
    json!({"patternId":c["patternId"],"type":c["type"],"direction":c["direction"],"ruleVersion":c["ruleVersion"],"configId":c["configId"],"dataRevision":revision,"lifecycleState":c["phase"],"dataEligibility":eligibility,
        "structureStartTime":rows[geo::first(c)]["time"],"structureEndTime":rows[geo::last(c)]["time"],"discoveredAt":c["discoveredAt"],"confirmedAt":c["confirmedAt"],"evaluatedAt":last["time"],"barTime":last["time"],"confirmedBarTime":c["confirmedAt"],"structureBars":c["spanBars"],"atr14Previous":c["atr0"],
        "barsSinceDiscovery":geo::idx(&last["index"])-geo::idx(&c["discoveredIndex"]),"barsSinceConfirmation":if c["confirmedIndex"].is_null(){Value::Null}else{json!(geo::idx(&last["index"])-geo::idx(&c["confirmedIndex"]))},"expiredBeforeConfirmation":c["expiredBeforeConfirmation"]==true,
        "anchors":{"peakTimes":c["peaks"].as_array().into_iter().flatten().map(|p|rows[geo::idx(&p[0])]["time"].clone()).collect::<Vec<_>>(),"peakPrices":c["peaks"].as_array().into_iter().flatten().map(|p|p[1].clone()).collect::<Vec<_>>(),"neckline":points,"structureStart":rows[geo::first(c)]["time"],"structureEnd":rows[geo::last(c)]["time"]},
        "neckline":{"points":points,"atEvaluation":last["neckline"],"flat":c["flat"],"anchorTimes":c["necklineIndexes"].as_array().into_iter().flatten().map(|p|rows[geo::idx(p)]["time"].clone()).collect::<Vec<_>>(),"anchorPrices":[c["neckline"][0][1],c["neckline"][1][1]]},
        "triggerPriceAtEvaluation":last["triggerPrice"],"triggerPriceAtEvent":c["triggerAtEvent"],"invalidationPrice":last["invalidationPrice"],"invalidationPriceAtEvent":c["invalidationAtEvent"],"close":last["close"],"geometry":geo::geometry(c,rows),"evidence":evidence,"reasons":ev::reasons(&codes(c,initial)),"events":c["events"]})
}
#[allow(clippy::too_many_arguments)]
pub fn analyze(
    raw: &[Value],
    validated: &[Candle],
    p: &JsonParams<'_>,
    cfg: Value,
    cid: &str,
    revision: Value,
    adjustment: &str,
) -> Result<Value, String> {
    let confirmed = p
        .confirmed_through
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(Value::Null);
    if confirmed.is_null() {
        return Ok(
            json!({"enabled":true,"symbol":p.symbol,"timeframe":"D","ruleVersion":RULE_VERSION,"configId":cid,"dataRevision":revision,"sourceStatus":"paused","reason":"unconfirmed-cutoff","confirmedThrough":null,"evaluatedThrough":null,"patterns":[],"events":[]}),
        );
    }
    let cutoff = raw
        .iter()
        .position(|r| r["time"] == confirmed)
        .ok_or("invalid-confirmed-cutoff")?;
    let mut eligibility = json!({"state":"eligible","adjustmentPolicy":adjustment});
    if adjustment != "provider-adjusted" {
        eligibility["state"] = json!("adjustment-unknown");
        eligibility["reason"] = json!("adjustment-policy-unknown");
    }
    let mut gap = 0;
    for (i, r) in raw.iter().enumerate().take(cutoff + 1).skip(1) {
        let v = &r["missingBarsBefore"];
        if !v.is_null()
            && v != false
            && v != 0
            && v != ""
            && !v.as_array().is_some_and(Vec::is_empty)
            && !v.as_object().is_some_and(serde_json::Map::is_empty)
        {
            let missing = match v {
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                Value::Number(_) => f(v),
                _ => {
                    return Err(format!(
                        "'>' not supported between instances of '{}' and 'int'",
                        if v.is_string() {
                            "str"
                        } else if v.is_array() {
                            "list"
                        } else {
                            "dict"
                        }
                    ))
                }
            };
            if missing > 0.0 {
                gap = i;
            }
        }
    }
    if gap > 0 {
        eligibility["state"] = json!("reprepared");
        eligibility["reason"] = json!("missing-bars");
        eligibility["missingBarsBefore"] = raw[gap]["missingBarsBefore"].clone();
        eligibility["repreparedAt"] = raw[gap]["time"].clone();
    }
    let rows = &raw[gap..=cutoff];
    let validated = &validated[gap..=cutoff];
    if rows.len() < 15 {
        return Ok(
            json!({"enabled":true,"symbol":p.symbol,"timeframe":"D","ruleVersion":RULE_VERSION,"configId":cid,"dataRevision":revision,"sourceStatus":"paused","reason":"insufficient-history","dataEligibility":eligibility,"confirmedThrough":confirmed,"evaluatedThrough":rows.last().map(|r|r["time"].clone()),"patterns":[],"events":[]}),
        );
    }
    let atr = atr14(validated);
    let prefix = PivotPrefix::new(validated);
    let mut all: Vec<Value> = vec![];
    for i in 0..rows.len() {
        if i < 3 {
            continue;
        }
        let Some(atr) = atr[i - 1].filter(|a| *a != 0.0) else {
            continue;
        };
        let (highs, lows) = prefix.through(i);
        for (pivots, kinds) in [
            (&highs, ["double-top", "head-shoulders"]),
            (&lows, ["double-bottom", "inverse-head-shoulders"]),
        ] {
            if pivots.last().is_none_or(|p| p.0 != i - 2) {
                continue;
            }
            for kind in kinds {
                for mut c in geo::candidates(rows, pivots, kind, atr) {
                    if all
                        .iter()
                        .any(|x| x["type"] == kind && geo::last(x) == geo::last(&c))
                    {
                        continue;
                    }
                    let times: Vec<_> = c["peaks"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|v| rows[geo::idx(&v[0])]["time"].clone())
                        .collect();
                    c["patternId"] = json!(chart_market_store::revision(&json!([
                        p.symbol,
                        "D",
                        kind,
                        times,
                        RULE_VERSION,
                        cid
                    ]))
                    .map_err(|e| e.to_string())?);
                    c["ruleVersion"] = json!(RULE_VERSION);
                    c["configId"] = json!(cid);
                    c["discoveredIndex"] = json!(i);
                    c["discoveredAt"] = rows[i]["time"].clone();
                    c["atr0"] = json!(atr);
                    c["phase"] = json!("candidate");
                    c["confirmedIndex"] = Value::Null;
                    c["confirmedAt"] = Value::Null;
                    c["events"] = json!([]);
                    c["latestVolume"] = Value::Null;
                    c["dataRevision"] = revision.clone();
                    c["base"] = ev::base(rows, &c);
                    let neck = geo::neckline(&c, i);
                    let trigger = f(&neck) + f(&c["sign"]) * (0.1 * atr);
                    let snap = snapshot(
                        &rows[i]["close"],
                        &neck,
                        trigger,
                        invalidation(&c),
                        &Value::Null,
                        "unknown",
                        "candidate",
                        &["candidate-detected".into()],
                    );
                    emit(&mut c, rows, i, "candidate-detected", snap)?;
                    all.push(c);
                }
            }
        }
        for c in &mut all {
            if !terminal(c) {
                evaluate(c, i, rows)?;
            }
        }
    }
    let mut patterns: Vec<_> = all
        .iter()
        .map(|c| public(c, rows, &eligibility, &revision))
        .collect();
    let mut events: Vec<Value> = patterns
        .iter()
        .flat_map(|p| p["events"].as_array().into_iter().flatten().cloned())
        .collect();
    events.sort_by(|a, b| {
        a["effectiveBarTime"]
            .as_str()
            .cmp(&b["effectiveBarTime"].as_str())
    });
    patterns.sort_by(|a, b| {
        for k in ["structureEndTime", "discoveredAt", "patternId"] {
            let order = b[k].as_str().cmp(&a[k].as_str());
            if !order.is_eq() {
                return order;
            }
        }
        std::cmp::Ordering::Equal
    });
    Ok(
        json!({"enabled":true,"symbol":p.symbol,"timeframe":"D","sourceStatus":"ready","ruleVersion":RULE_VERSION,"configId":cid,"dataRevision":revision,"confirmedThrough":confirmed,"evaluatedThrough":rows.last().map(|r|r["time"].clone()),"dataEligibility":eligibility,"config":cfg,"patterns":patterns,"events":events}),
    )
}
