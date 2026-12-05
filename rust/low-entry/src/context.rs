use crate::*;
use chrono::{DateTime, Months, Timelike};
use std::collections::VecDeque;
#[derive(Clone)]
struct CachedFrame {
    key: String,
    prefixes: VecDeque<(String, Value)>,
}
#[derive(Clone)]
struct Prior {
    key: String,
    signature: String,
    first: Value,
    structures: Vec<Value>,
}
/// 원천과 접두 구간을 분리한 LRU. 반환값은 독립 소유이므로 호출자 수정이 캐시에 전파되지 않는다.
pub struct LowCache {
    limit: usize,
    frames: VecDeque<CachedFrame>,
    previous: VecDeque<Prior>,
    hits: usize,
    calculations: usize,
}
impl LowCache {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            frames: VecDeque::new(),
            previous: VecDeque::new(),
            hits: 0,
            calculations: 0,
        }
    }
    pub fn clear(&mut self) {
        self.frames.clear();
        self.previous.clear();
    }
    pub fn stats(&self) -> Value {
        json!({"frames":self.frames.len(),"hits":self.hits,"calculations":self.calculations,"prefixes":self.frames.iter().map(|f|f.prefixes.len()).sum::<usize>()})
    }
    pub fn analyze(&mut self, input: &Value) -> Value {
        let version = input
            .get("version")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(json!(VERSION));
        let params = input
            .get("params")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(json!({}));
        let revision = input.get("sourceRevision").cloned().unwrap_or(Value::Null);
        let key = js(&json!([
            input["symbol"],
            input["timeframe"],
            version,
            params,
            revision,
            input["candles"]
        ]));
        let prefix = js(&json!([
            input["observedThrough"],
            input["confirmedThrough"]
        ]));
        let provenance = js(&json!([
            input["symbol"],
            input["timeframe"],
            version,
            params,
            input["observedThrough"],
            input["confirmedThrough"]
        ]));
        let bars = arr(&input["candles"]);
        let end = bars
            .iter()
            .position(|b| eq(&b["time"], &input["observedThrough"]));
        let rows = end.map_or(&[][..], |i| &bars[..=i]);
        let signature = js(&json!(rows));
        let prior = self.previous.iter().find(|p| p.key == provenance).cloned();
        let fi = self.frames.iter().position(|f| f.key == key);
        let mut frame = fi
            .and_then(|i| self.frames.remove(i))
            .unwrap_or(CachedFrame {
                key,
                prefixes: VecDeque::new(),
            });
        if let Some((_, v)) = frame.prefixes.iter().find(|(p, _)| *p == prefix) {
            if prior.as_ref().is_none_or(|p| p.signature == signature) {
                self.hits += 1;
                let out = v.clone();
                self.frames.push_back(frame);
                while self.frames.len() > self.limit {
                    self.frames.pop_front();
                }
                return out;
            }
        }
        let mut out = analyze(input);
        out["sourceRevision"] = revision;
        out["confirmedIndex"] = json!(arr(&out["series"])
            .iter()
            .rposition(|b| truth(&b["confirmed"]))
            .map_or(-1, |i| i as i64));
        if let Some(o) = out.as_object_mut() {
            o.remove("series");
            o.remove("pivots");
        }
        if let Some(prior) = prior.filter(|p| p.signature != signature) {
            let structures = arr(&out["structures"]);
            let changed: Vec<_> = structures
                .iter()
                .filter(|s| {
                    prior
                        .structures
                        .iter()
                        .any(|p| p["id"] == s["id"] && js(p) != js(s))
                })
                .map(|s| s["id"].clone())
                .collect();
            let superseded:Vec<_>=prior.structures.iter().filter(|p|!structures.iter().any(|s|s["id"]==p["id"])).map(|p|json!({"id":p["id"],"phase":"superseded","reason":"원천 정정","replacedBy":out["current"][s(&p["family"])].get("id").cloned().unwrap_or(Value::Null)})).collect();
            out["revision"] = json!({"kind":"source-correction","firstBarChanged":prior.first!=rows.first().map_or(Value::Null,|b|b["time"].clone()),"changedIds":changed,"superseded":superseded,"notify":false});
        }
        self.previous.retain(|p| p.key != provenance);
        self.previous.push_back(Prior {
            key: provenance,
            signature,
            first: rows.first().map_or(Value::Null, |b| b["time"].clone()),
            structures: arr(&out["structures"]).to_vec(),
        });
        while self.previous.len() > 640 {
            self.previous.pop_front();
        }
        self.calculations += 1;
        frame.prefixes.retain(|(p, _)| *p != prefix);
        frame.prefixes.push_back((prefix, out.clone()));
        if frame.prefixes.len() > 32 {
            frame.prefixes.pop_front();
        }
        self.frames.push_back(frame);
        while self.frames.len() > self.limit {
            self.frames.pop_front();
        }
        out
    }
}
impl Default for LowCache {
    fn default() -> Self {
        Self::new(20)
    }
}
pub struct LowContext {
    pub cache: LowCache,
}
impl Default for LowContext {
    fn default() -> Self {
        Self::new()
    }
}
impl LowContext {
    pub fn new() -> Self {
        Self {
            cache: LowCache::default(),
        }
    }
    /// 전략군 어댑터의 저점 변형. 검색 식별자와 원천 개정은 원본과 같은 조건으로 보존한다.
    pub fn entry_context(&mut self, input: &Value) -> Result<Value, String> {
        let mut q = input.clone();
        q["selected"] = input
            .get("lowSelected")
            .cloned()
            .unwrap_or(json!(["R", "H"]));
        let x = self.evaluate(&q)?;
        if x.is_null() {
            return Ok(x);
        }
        let mut out = x["decision"].clone();
        out["timingReason"] = x["timing"]["reason"].clone();
        let mut selected = arr(&out["selected"]).to_vec();
        selected.sort_by(|a, b| s(a).cmp(s(b)));
        let settings = js(&json!([
            "low",
            selected,
            "any",
            input
                .get("maxAtr")
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or(json!(0.5))
        ]));
        let frame = &input["frame"];
        let identity = &frame["decisionIdentity"];
        let revision = frame.get("dataRevision").cloned().unwrap_or(Value::Null);
        if input["historical"] == true
            && !identity.is_null()
            && identity["symbol"] == input["symbol"]
            && identity["symbol"] == frame["symbol"]
            && identity["tf"] == input["tf"]
            && identity["tf"] == frame["tf"]
            && identity["source"] == frame["source"]
            && identity["basis"] == out["basis"]
            && identity["basis"] == frame["lastConfirmedTime"]
            && identity["dataRevision"] == revision
            && identity["settingsId"] == settings
        {
            out["decisionIdentity"] = identity.clone();
        }
        out["family"] = json!("low");
        out["settingsId"] = json!(settings);
        out["dataRevision"] = revision;
        Ok(out)
    }
    /// 현재 차트의 관찰 기준일 덮어쓰기 변형. 판단 기준일은 바꾸지 않는다.
    pub fn chart_decision(&mut self, input: &Value) -> Result<Value, String> {
        let mut out = self.entry_context(input)?;
        if !out.is_null() {
            if let Some(basis) = input.get("observationAsOf") {
                out["observationBasis"] = basis.clone();
            }
        }
        Ok(out)
    }
    pub fn evaluate(&mut self, input: &Value) -> Result<Value, String> {
        let frame = &input["frame"];
        let bars = arr(&frame["candles"]);
        if bars.is_empty() {
            return Ok(Value::Null);
        }
        let historical = truth(&input["historical"]);
        let mut idx = input.get("index").cloned().unwrap_or(json!(bars.len() - 1));
        let mut confirmed = bars
            .iter()
            .position(|b| match (b.get("time"), frame.get("lastConfirmedTime")) {
                (Some(a), Some(b)) => eq(a, b),
                (None, None) => true,
                _ => false,
            })
            .map_or(-1, |i| i as i64);
        if !historical && frame["marketSession"]["state"] == "closed" {
            idx = json!(confirmed);
        }
        if historical && confirmed < 0 && frame["source"] != "toss" && frame["source"] != "yfinance"
        {
            confirmed = bars.len() as i64 - if frame["confirmed"] == false { 2 } else { 1 };
        }
        let index_number = if idx.is_null() {
            0.0
        } else if let Some(v) = idx.as_str() {
            v.parse::<f64>().unwrap_or(f64::NAN)
        } else {
            n(&idx)
        };
        let confirmed_number = if index_number.is_nan() {
            f64::NAN
        } else {
            (confirmed as f64).min(index_number)
        };
        let bar_time = |index: f64| {
            if index.is_finite() && index >= 0.0 && index.fract() == 0.0 {
                bars.get(index as usize)
                    .map_or(Value::Null, |b| b["time"].clone())
            } else {
                Value::Null
            }
        };
        let basis = if idx.is_null() {
            Value::Null
        } else {
            bar_time(index_number)
        };
        let through = bar_time(confirmed_number);
        let same_index = idx.is_number() && n(&idx) == confirmed_number;
        let symbol = if truth(&input["symbol"]) {
            input["symbol"].clone()
        } else {
            frame["symbol"].clone()
        };
        let tf = if truth(&input["tf"]) {
            input["tf"].clone()
        } else if truth(&frame["tf"]) {
            frame["tf"].clone()
        } else {
            json!("D")
        };
        let max = input.get("maxAtr").cloned().unwrap_or(json!(0.5));
        let analysis=self.cache.analyze(&json!({"symbol":symbol,"timeframe":tf,"candles":bars,"observedThrough":basis,"confirmedThrough":through,"sourceRevision":frame.get("sourceRevision").filter(|v|!v.is_null()).or_else(||frame.get("priceBasis")).cloned().unwrap_or(Value::Null),"params":{"maxAtr":max}}));
        let now = input.get("now").ok_or("now 밀리초가 필요합니다.")?;
        let timing = chart_entry_core::timing::assess(
            &json!({"symbol":input["symbol"],"tf":input["tf"],"historical":historical,"basis":basis,"quote":input["quote"],"source":frame["source"],"barAsOf":frame.get("barAsOf").cloned().unwrap_or(Value::Null),"now":now,"marketSession":frame["marketSession"],"fetchedAt":frame["fetchedAt"],"snapshotEligible":frame["snapshotEligible"],"confirmed":index_number>=0.0&&same_index,"lastError":input["lastError"],"enabled":input.get("enabled").cloned().unwrap_or(json!(true))}),
        );
        let mut decision = evaluate(
            &json!({"analysis":analysis,"selected":input.get("selected").cloned().unwrap_or(json!(["R","H"])),"timing":timing,"historical":historical,"provisional":!same_index}),
        );
        decision["index"] = json!(idx);
        decision["observationBasis"] = basis;
        for key in ["fetchedAt", "source"] {
            if let Some(v) = frame.get(key) {
                decision[key] = v.clone();
            }
        }
        Ok(json!({"analysis":analysis,"decision":decision,"timing":timing}))
    }
    pub fn panel(&mut self, input: &Value) -> Result<Value, String> {
        let x = self.evaluate(input)?;
        if x.is_null() {
            return Ok(x);
        }
        let a = &x["analysis"];
        let structures = visible(a);
        let selection = choose(
            &structures,
            &x["decision"],
            input.get("selected").unwrap_or(&json!(["R", "H"])),
            input
                .get("choice")
                .and_then(Value::as_str)
                .unwrap_or("auto"),
        );
        let events: Vec<_> = arr(&a["events"])
            .iter()
            .filter(|e| arr(&structures).iter().any(|s| s["id"] == e["structureId"]))
            .cloned()
            .collect();
        let mut out = json!({"version":a["version"],"status":a["status"],"basis":a["basis"],"observedThrough":a["observedThrough"],"confirmedThrough":a["confirmedThrough"],"parameters":a["parameters"],"sourceRevision":a["sourceRevision"],"revision":a.get("revision").cloned().unwrap_or(Value::Null),"dataWarnings":a["dataWarnings"],"decision":x["decision"],"selected":selection["structure"],"manual":selection["manual"],"structures":structures,"events":events});
        if a.get("sourceRevision").is_none() {
            out.as_object_mut().map(|o| o.remove("sourceRevision"));
        }
        Ok(out)
    }
}
pub fn window_start(reference: &Value) -> Value {
    let (date, seconds) = if let Some(t) = reference.as_f64() {
        if t <= 0.0 || t.fract() != 0.0 {
            return Value::Null;
        }
        let Some(d) = DateTime::from_timestamp(t as i64, 0) else {
            return Value::Null;
        };
        (d.date_naive(), Some(d.num_seconds_from_midnight()))
    } else {
        let Ok(d) = NaiveDate::parse_from_str(s(reference), "%Y-%m-%d") else {
            return Value::Null;
        };
        (d, None)
    };
    let Some(d) = date.checked_sub_months(Months::new(3)) else {
        return Value::Null;
    };
    if let Some(seconds) = seconds {
        d.and_hms_opt(0, 0, 0).map_or(Value::Null, |t| {
            json!(t.and_utc().timestamp() + seconds as i64)
        })
    } else {
        json!(d.format("%Y-%m-%d").to_string())
    }
}
pub fn visible(a: &Value) -> Value {
    let from = window_start(&a["observedThrough"]);
    json!(arr(&a["structures"])
        .iter()
        .filter(|s| !from.is_null() && le(&from, &s["startedAt"]))
        .cloned()
        .collect::<Vec<_>>())
}
pub fn choose(structures: &Value, decision: &Value, selected: &Value, choice: &str) -> Value {
    if choice != "auto" {
        if let Some(st) = arr(structures).iter().find(|s| s["id"] == choice) {
            return json!({"structure":st,"manual":true});
        }
    }
    let eligible: Vec<_> = arr(structures)
        .iter()
        .filter(|s| arr(selected).contains(&s["family"]))
        .collect();
    let st = eligible
        .iter()
        .find(|s| s["id"] == decision["structureId"])
        .copied()
        .or_else(|| {
            eligible
                .iter()
                .rev()
                .find(|s| {
                    !["invalidated", "expired", "superseded"].contains(&crate::s(&s["phase"]))
                })
                .copied()
        });
    json!({"structure":st,"manual":false})
}
pub fn geometry(st: &Value) -> Value {
    if st.is_null() {
        return json!([]);
    }
    let mut points = if st["family"] == "H" {
        vec![
            json!({"time":st["anchorTimes"][0],"price":st["previousLow"]}),
            json!({"time":st["testTime"],"price":st["testPrice"]}),
        ]
    } else {
        vec![
            json!({"time":st["anchorTimes"][0],"price":st["supportPrice"]}),
            json!({"time":st["springTime"],"price":st["springLow"]}),
        ]
    };
    if st["family"] != "H" && truth(&st["testTime"]) {
        points.push(json!({"time":st["testTime"],"price":st["testPrice"]}));
    }
    json!(points
        .into_iter()
        .filter(|p| !p["time"].is_null() && n(&p["price"]).is_finite())
        .collect::<Vec<_>>())
}
fn format_time(t: &Value) -> String {
    if t.is_number() {
        if let Some(d) = DateTime::from_timestamp(n(t) as i64, 0) {
            let d = d + chrono::Duration::hours(9);
            return format!(
                "{}. {}. {}. {}시 {}분 {}초",
                d.year(),
                d.month(),
                d.day(),
                d.hour(),
                d.minute(),
                d.second()
            );
        }
    }
    s(t).to_owned()
}
pub fn markers(st: &Value) -> Value {
    if st.is_null() {
        return json!([]);
    }
    let points = if st["family"] == "H" {
        vec![
            (&st["anchorTimes"][0], "저점 1", &st["knownAt"]),
            (&st["testTime"], "높아진 저점", &st["testKnownAt"]),
        ]
    } else {
        vec![
            (&st["anchorTimes"][0], "기준 지지", &st["supportKnownAt"]),
            (&st["springTime"], "이탈·회복 저점", &st["recoveredAt"]),
            (&st["testTime"], "재시험 저점", &st["testKnownAt"]),
        ]
    };
    let mut result:Vec<_>=points.iter().filter(|(t,_,_)|!t.is_null()).map(|(t,text,known)|{let time=format_time(known);json!({"time":t,"position":"belowBar","shape":"circle","color":"#a4afc0","size":1,"text":format!("{text} (확인 {})",if time.is_empty(){"대기"}else{&time})})}).collect();
    if !st["signalAt"].is_null() {
        result.push(json!({"time":st["signalAt"],"position":"aboveBar","shape":"arrowUp","color":"#69d39b","size":1,"text":"저점 구조 · 확정 조건 충족"}));
    }
    json!(result)
}
/// 원본 저장 캐시 선택을 읽기 전용 트랜잭션으로 수행한다.
pub fn read_cache(path: &std::path::Path) -> Result<Value, String> {
    use rusqlite::{Connection, OpenFlags};
    let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("읽기 전용 캐시 조회 실패: {e}"))?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut stmt = tx
        .prepare("SELECT key,value FROM entries WHERE key LIKE 'toss|%' OR key LIKE 'yfinance|%'")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?;
    let mut frames: Vec<Value> = Vec::new();
    for row in rows {
        let v: Value =
            serde_json::from_str(&row.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let tf = v.get("tf").and_then(Value::as_str).unwrap_or("D");
        if !truth(&v["symbol"])
            || !["D", "H4"].contains(&tf)
            || arr(&v["candles"]).is_empty()
            || tf == "H4" && !s(&v["symbol"]).ends_with("-USD")
        {
            continue;
        }
        if let Some(i) = frames.iter().position(|f| {
            f["symbol"] == v["symbol"] && f.get("tf").and_then(Value::as_str).unwrap_or("D") == tf
        }) {
            if s(&v["fetchedAt"]) > s(&frames[i]["fetchedAt"]) {
                frames[i] = v;
            }
        } else {
            frames.push(v);
        }
    }
    Ok(json!(frames))
}
/// `chartctl low` 배열 어댑터. 자료 선택과 계산만 하며 수집·제품 자식 프로세스가 없다.
pub fn low(loaded: &Value, options: &Value) -> Result<Value, String> {
    let frames = loaded
        .as_array()
        .cloned()
        .or_else(|| loaded["frames"].as_array().cloned())
        .unwrap_or_else(|| vec![loaded.clone()]);
    let symbol = options["symbol"].as_str().map(str::to_uppercase);
    let tf = options["tf"].as_str();
    let frames: Vec<_> = frames
        .iter()
        .filter(|f| {
            symbol.as_ref().is_none_or(|s| f["symbol"] == *s)
                && tf.is_none_or(|t| f.get("tf").and_then(Value::as_str).unwrap_or("D") == t)
        })
        .collect();
    if frames.is_empty() {
        return Err("저장된 종목·주기 자료 없음".into());
    }
    let strategy = options
        .get("strategy")
        .and_then(Value::as_str)
        .unwrap_or("both");
    if !["R", "H", "both"].contains(&strategy) {
        return Err("전략은 R/H/both".into());
    }
    let max = options.get("maxAtr").map_or(0.5, n);
    if ![0.25, 0.5, 1.0].contains(&max) {
        return Err("추격 폭은 0.25/0.5/1 ATR".into());
    }
    let now = options
        .get("now")
        .ok_or("now 밀리초 또는 ISO 시각이 필요합니다.")?;
    let now = if now.is_number() {
        now.clone()
    } else {
        num(DateTime::parse_from_rfc3339(s(now)).map_or(f64::NAN, |t| t.timestamp_millis() as f64))
    };
    let as_of = options.get("asOf").cloned().unwrap_or(json!("latest"));
    let selected = if strategy == "both" {
        json!(["R", "H"])
    } else {
        json!([strategy])
    };
    let mut context = LowContext::new();
    let mut result = Vec::new();
    for frame in frames {
        let tf = frame.get("tf").cloned().unwrap_or(json!("D"));
        let time = if as_of == "latest" {
            arr(&frame["candles"])
                .last()
                .map_or(Value::Null, |b| b["time"].clone())
        } else if tf == "H4" {
            if let Some(v) = as_of.as_f64() {
                num(v)
            } else {
                num(s(&as_of).trim().parse::<f64>().unwrap_or(f64::NAN))
            }
        } else {
            as_of.clone()
        };
        let index = arr(&frame["candles"])
            .iter()
            .position(|b| eq(&b["time"], &time))
            .ok_or("해당 시각의 봉 없음")?;
        let x=context.evaluate(&json!({"frame":frame,"index":index,"symbol":frame["symbol"],"tf":tf,"maxAtr":max,"selected":selected,"historical":as_of!="latest","now":now}))?;
        if truth(&options["detail"]) {
            result.push(json!({"symbol":frame["symbol"],"timeframe":tf,"analysis":x["analysis"],"decision":x["decision"],"timing":x["timing"]}));
            continue;
        }
        let a = &x["analysis"];
        let from = window_start(&a["observedThrough"]);
        let events: Vec<_> = arr(&a["events"])
            .iter()
            .filter(|e| le(&from, &e["time"]))
            .cloned()
            .collect();
        let mut row = json!({"symbol":frame["symbol"],"timeframe":tf,"version":a["version"],"status":a["status"],"observedThrough":a["observedThrough"],"confirmedThrough":a["confirmedThrough"],"dataWarnings":a["dataWarnings"],"scope":"stored snapshot judgment; not current realtime quotes","priceAdjustment":"source consistency unverified","decision":x["decision"],"lowStructures":{"current":a["current"],"comparison":a["comparison"],"events":events}});
        for key in ["source", "fetchedAt"] {
            if let Some(v) = frame.get(key) {
                row[key] = v.clone();
            }
        }
        result.push(row);
    }
    Ok(json!(result))
}
