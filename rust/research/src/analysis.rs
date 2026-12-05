use crate::{Error, ResearchStore, Result, metrics, value::*};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
fn path_view(h: &Value) -> Result<Value> {
    let steps = arr(get(h, "path")?)?
        .iter()
        .map(|s| Ok(json!({"step":get(s,"step")?,"status":get(s,"status")?,"note":get(s,"note")?})))
        .collect::<Result<Vec<_>>>()?;
    Ok(
        json!({"id":get(h,"hypothesis_id")?,"claim":get(h,"claim")?,"status":get(h,"status")?,"steps":steps,"assumptions":get(h,"assumptions")?,"verify_by":get(h,"verify_by")?,"invalidation":get(h,"invalidation")?,"evidence_count":arr(get(h,"evidence_for")?)?.len()+arr(get(h,"evidence_against")?)?.len()}),
    )
}
fn verify(db: &ResearchStore, run: &Value, result: &Value) -> Result<Value> {
    let mut problems = Vec::<String>::new();
    let ticker = text(get(run, "company")?);
    let as_of = text(get(run, "as_of")?);
    for id in arr(get(result, "citations")?)? {
        let id = text(id);
        match db.resolve(id)? {
            None => problems.push(format!("citation-missing:{id}")),
            Some(at) if at.as_str() > as_of => problems.push(format!("citation-after-as-of:{id}")),
            _ => {}
        }
    }
    let all = db.hypotheses(ticker)?;
    let known: BTreeSet<_> = all.iter().map(|h| text(&h["hypothesis_id"])).collect();
    let latest = db.latest_hypotheses(ticker)?;
    for id in arr(get(result, "paths")?)? {
        let id = text(id);
        if !known.contains(id) {
            problems.push(format!("path-missing:{id}"));
        }
    }
    for id in arr(get(result, "paths")?)? {
        let id = text(id);
        let Some(h) = latest.iter().find(|h| h["hypothesis_id"] == id) else {
            continue;
        };
        let mut used = arr(get(h, "evidence_for")?)?.clone();
        used.extend(arr(get(h, "evidence_against")?)?.clone());
        for step in arr(get(h, "path")?)? {
            used.extend(arr(get(step, "evidence")?)?.clone());
        }
        let mut found = BTreeMap::new();
        for id2 in &used {
            let id2 = text(id2);
            if let Some(at) = db.resolve(id2)? {
                found.insert(id2.to_owned(), at);
            } else {
                problems.push(format!("path-evidence-missing:{id}:{id2}"));
            }
        }
        for (id2, at) in found {
            if at.as_str() > as_of {
                problems.push(format!("path-evidence-after-as-of:{id}:{id2}"));
            }
        }
    }
    Ok(json!({"ok":problems.is_empty(),"problems":problems}))
}
fn history(
    db: &ResearchStore,
    ticker: &str,
    run: &Value,
    paths: &[Value],
    today: &str,
) -> Result<Value> {
    let runs = db.runs(ticker)?;
    let mut previous = None;
    let mut views = Vec::new();
    for r in &runs {
        views.push(
            json!({"run_id":get(r,"run_id")?,"as_of":get(r,"as_of")?,"status":get(r,"status")?}),
        );
        if previous.is_none()
            && r["run_id"] != run["run_id"]
            && text(&r["as_of"]) < text(&run["as_of"])
        {
            previous = Some(r);
        }
    }
    let due: Vec<_> = paths
        .iter()
        .filter(|p| truth(&p["verify_by"]) && text(&p["verify_by"]) <= today)
        .map(|p| json!({"id":p["id"],"claim":p["claim"],"verify_by":p["verify_by"]}))
        .collect();
    let mut comparison = Value::Null;
    if let Some(prev) = previous {
        let from = crate::timestamp(text(get(prev, "as_of")?))?;
        let to = crate::timestamp(text(get(run, "as_of")?))?;
        if to < from {
            return Err(Error::new("ValueError", "current-before-previous"));
        }
        let old = db.snapshot(ticker, &from)?;
        let new = db.snapshot(ticker, &to)?;
        let business = |v: Vec<Value>| {
            v.into_iter()
                .filter(|f| f["scope"] != "market-price")
                .collect::<Vec<_>>()
        };
        let a = metrics::build(&business(old.facts))?;
        let b = metrics::build(&business(new.facts))?;
        let mut changes = Vec::new();
        let a: BTreeMap<_, _> = a.metrics.iter().map(|m| (text(&m["id"]), m)).collect();
        let b: BTreeMap<_, _> = b.metrics.iter().map(|m| (text(&m["id"]), m)).collect();
        for (id, b) in b {
            if let Some(a) = a.get(id)
                && a["unit"] == b["unit"]
                && a["value"] != b["value"]
            {
                changes.push(json!({"id":id,"label":b["label"],"unit":b["unit"],"previous":a["value"],"current":b["value"],"delta":round(num(&b["value"])?-num(&a["value"])?,4)}));
            }
        }
        let known: BTreeSet<_> = old.events.iter().map(|e| text(&e["event_id"])).collect();
        let events: Vec<_> = new
            .events
            .iter()
            .filter(|e| !known.contains(text(&e["event_id"])))
            .collect();
        let events_view=events.iter().take(8).map(|e|Ok(json!({"event_id":get(e,"event_id")?,"headline":get(e,"headline")?,"kind":get(e,"kind")?,"published_at":get(e,"published_at")?}))).collect::<Result<Vec<_>>>()?;
        comparison = json!({"from":from,"to":to,"new_events":events_view,"metric_changes":changes,"previous_run_id":prev["run_id"],"current_run_id":run["run_id"],"new_event_count":events.len()});
    }
    Ok(json!({"run_count":runs.len(),"runs":views,"due_paths":due,"compare":comparison}))
}
pub(crate) fn build(db: &ResearchStore, ticker: &str, today: &str) -> Result<Value> {
    let Some(run) = db.latest_run(ticker)?.filter(truth) else {
        return Ok(Value::Null);
    };
    let run_id = text(get(&run, "run_id")?);
    let Some(result) = db.result(run_id)?.filter(truth) else {
        return Ok(Value::Null);
    };
    let known = db.latest_hypotheses(ticker)?;
    let mut paths = Vec::new();
    for id in arr(get(&result, "paths")?)? {
        if let Some(h) = known.iter().find(|h| h["hypothesis_id"] == *id) {
            paths.push(path_view(h)?);
        }
    }
    paths.truncate(4);
    let scenarios = if truth(&result["scenarios"]) {
        result["scenarios"].clone()
    } else {
        json!({"status":"legacy","cases":[],"reason":"이전 분석에는 금액 시나리오가 없습니다. 저장된 본문은 그대로 표시합니다."})
    };
    Ok(
        json!({"run_id":run_id,"as_of":get(&run,"as_of")?,"created_at":get(&result,"created_at")?,"headline":get(&result,"headline")?,"summary":get(&result,"summary")?,"paths":paths,"scenarios":scenarios,"limitations":get(&result,"limitations")?,"warnings":if truth(&result["verification"]["warnings"]){result["verification"]["warnings"].clone()}else{json!([])},"verification":verify(db,&run,&result)?,"history":history(db,ticker,&run,&paths,today)?}),
    )
}
