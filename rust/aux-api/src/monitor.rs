use crate::{lock, stamp, truth, Clock};
use chart_market_store::{epoch, revision, MarketStore};
use chart_market_universe::{is_coin, norm_code};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
pub const MONITOR_KEY: &str = "monitor|settings-v1";
#[derive(Debug)]
pub enum MonitorError {
    Invalid,
    Conflict,
    Storage(String),
}
impl From<chart_market_store::StoreError> for MonitorError {
    fn from(e: chart_market_store::StoreError) -> Self {
        Self::Storage(e.to_string())
    }
}
/// 감시 스레드 없는 영속 상태·제어. 저장소를 명시적으로 주입하며 생성자는 초기 상태를 저장한다.
pub struct Monitor {
    store: Arc<MarketStore>,
    state: Mutex<Value>,
    clock: Clock,
    triangles: bool,
}
impl Monitor {
    pub fn new(
        store: Arc<MarketStore>,
        clock: Clock,
        triangles: bool,
    ) -> Result<Self, MonitorError> {
        let mut state=store.get(MONITOR_KEY)?.filter(truth).unwrap_or_else(||json!({"version":1,"configRevision":0,"enabled":false,"items":[],"runtime":{},"migrations":[],"lastHeartbeatAt":null,"stoppedAt":null,"interruption":null}));
        let object = state.as_object_mut().ok_or(MonitorError::Invalid)?;
        object.shift_remove("dataRevision");
        let migrations = state["migrations"]
            .as_array_mut()
            .ok_or(MonitorError::Invalid)?;
        let migration = Value::from("triangle-rules-v1");
        if triangles && !migrations.contains(&migration) {
            migrations.push(migration);
            let mut upgraded = false;
            for item in state["items"].as_array_mut().ok_or(MonitorError::Invalid)? {
                let rules = item["rules"].as_array_mut().ok_or(MonitorError::Invalid)?;
                if rules.iter().all(|r| r == "horizontal" || r == "flag")
                    && rules.iter().any(|r| r == "horizontal")
                    && rules.iter().any(|r| r == "flag")
                {
                    rules.push("triangle".into());
                    upgraded = true;
                }
            }
            if upgraded {
                bump(&mut state);
            }
        }
        let previous = state
            .get("stoppedAt")
            .filter(|v| truth(v))
            .or_else(|| state.get("lastHeartbeatAt").filter(|v| truth(v)))
            .cloned();
        if state["enabled"].as_bool() == Some(true) {
            if let Some(previous) = previous {
                state["interruption"] = json!({"fromAt":previous,"resumedAt":stamp(&clock,false),"reason":"server-restarted"});
                for r in state["runtime"]
                    .as_object_mut()
                    .ok_or(MonitorError::Invalid)?
                    .values_mut()
                {
                    r["nextDueAt"] = stamp(&clock, false).into();
                }
            }
        }
        state["stoppedAt"] = Value::Null;
        let svc = Self {
            store,
            state: Mutex::new(state),
            clock,
            triangles,
        };
        svc.save(&lock(&svc.state))?;
        Ok(svc)
    }
    fn save(&self, state: &Value) -> Result<(), MonitorError> {
        let mut s = state.clone();
        s["dataRevision"] = revision(state)?.into();
        self.store.put(MONITOR_KEY, &s)?;
        Ok(())
    }
    pub fn status(&self) -> Result<Value, MonitorError> {
        self.status_of(&lock(&self.state))
    }
    fn status_of(&self, state: &Value) -> Result<Value, MonitorError> {
        let enabled = state["enabled"].as_bool() == Some(true);
        let mut out = state.clone();
        let mut rows = Vec::new();
        for item in state["items"].as_array().ok_or(MonitorError::Invalid)? {
            let symbol = item["symbol"].as_str().ok_or(MonitorError::Invalid)?;
            let r = state["runtime"]
                .get(symbol)
                .cloned()
                .unwrap_or_else(|| json!({}));
            let age = r
                .get("lastSuccessAt")
                .filter(|v| truth(v))
                .and_then(Value::as_str)
                .map(|s| epoch(s).map(|t| (self.clock)() - t))
                .transpose()?;
            let active = enabled && item["enabled"].as_bool() == Some(true);
            let mut row = item.clone();
            row.as_object_mut()
                .ok_or(MonitorError::Invalid)?
                .extend(r.as_object().ok_or(MonitorError::Invalid)?.clone());
            row["sourceAge"] = age
                .map(|a| Value::from(crate::backtest::round(a, 1)))
                .unwrap_or(Value::Null);
            row["provisionalEligible"] = Value::Bool(
                active
                    && r.get("snapshotEligible").is_some_and(truth)
                    && r["status"] == "watching"
                    && age.is_some_and(|a| (0.0..=90.0).contains(&a)),
            );
            row["status"] = if active {
                r.get("status").cloned().unwrap_or_else(|| "waiting".into())
            } else {
                "paused".into()
            };
            rows.push(row);
        }
        let errors = rows.iter().filter(|r| r["status"] == "error").count();
        let last = rows
            .iter()
            .filter_map(|r| {
                r.get("lastSuccessAt")
                    .filter(|v| truth(v))
                    .and_then(Value::as_str)
            })
            .max()
            .map(Value::from)
            .unwrap_or(Value::Null);
        let next = rows
            .iter()
            .filter(|r| enabled && r["enabled"] == true)
            .filter_map(|r| {
                r.get("nextDueAt")
                    .filter(|v| truth(v))
                    .and_then(Value::as_str)
            })
            .min()
            .map(Value::from)
            .unwrap_or(Value::Null);
        let m = out.as_object_mut().ok_or(MonitorError::Invalid)?;
        m.shift_remove("items");
        m.shift_remove("runtime");
        for (k, v) in [
            ("featureEnabled", true.into()),
            (
                "workerState",
                Value::from(if enabled { "waiting-worker" } else { "paused" }),
            ),
            ("items", rows.into()),
            ("limits", json!({"symbols":20,"focus":3})),
            ("policy", "official-all-sessions-plus-30m".into()),
            ("errorCount", errors.into()),
            ("lastSuccessAt", last),
            ("nextDueAt", next),
        ] {
            m.insert(k.into(), v);
        }
        Ok(out)
    }
    pub fn control(&self, action: &str) -> Result<Value, MonitorError> {
        if action != "start" && action != "pause" {
            return Err(MonitorError::Invalid);
        }
        let mut state = lock(&self.state);
        state["enabled"] = (action == "start").into();
        bump(&mut state);
        if action == "start" {
            for r in state["runtime"]
                .as_object_mut()
                .ok_or(MonitorError::Invalid)?
                .values_mut()
            {
                r["nextDueAt"] = stamp(&self.clock, false).into();
                r["failStreak"] = 0.into();
            }
        }
        self.save(&state)?;
        self.status_of(&state)
    }
    pub fn configure(&self, body: &Value) -> Result<Value, MonitorError> {
        let items = body
            .get("items")
            .and_then(Value::as_array)
            .filter(|a| a.len() <= 100)
            .ok_or(MonitorError::Invalid)?;
        let mut rows: Vec<Value> = Vec::new();
        let mut skipped = Vec::new();
        for raw in items {
            let raw = raw.as_object().ok_or(MonitorError::Invalid)?;
            let symbol = raw.get("symbol").and_then(Value::as_str).and_then(stock);
            let Some(symbol) = symbol else {
                skipped.push(
                    raw.get("symbol")
                        .map(py_str)
                        .unwrap_or_default()
                        .chars()
                        .take(40)
                        .collect::<String>(),
                );
                continue;
            };
            let profile = raw
                .get("profile")
                .cloned()
                .unwrap_or_else(|| "normal".into());
            let enabled = raw.get("enabled").cloned().unwrap_or(true.into());
            let rules = raw.get("rules").cloned().unwrap_or_else(|| {
                if self.triangles {
                    json!(["horizontal", "flag", "triangle"])
                } else {
                    json!(["horizontal", "flag"])
                }
            });
            let name = raw
                .get("name")
                .cloned()
                .unwrap_or_else(|| symbol.clone().into());
            let note = raw.get("note").cloned().unwrap_or_else(|| "".into());
            let groups = raw.get("groups").cloned().unwrap_or_else(|| json!([]));
            if !matches!(profile.as_str(), Some("normal" | "focus"))
                || !enabled.is_boolean()
                || !rules.as_array().is_some_and(|r| {
                    !r.is_empty()
                        && r.iter()
                            .all(|v| matches!(v.as_str(), Some("horizontal" | "flag" | "triangle")))
                })
                || !short_str(&name, 80)
                || !short_str(&note, 500)
                || !groups
                    .as_array()
                    .is_some_and(|g| g.len() <= 50 && g.iter().all(|v| short_str(v, 80)))
            {
                return Err(MonitorError::Invalid);
            }
            if let Some(old) = rows.iter_mut().find(|r| r["symbol"] == symbol) {
                old["groups"] = merge_sorted(&old["groups"], &groups);
            } else {
                rows.push(json!({"symbol":symbol,"name":name,"enabled":enabled,"profile":profile,"rules":merge_sorted(&rules,&json!([])),"note":note,"groups":merge_sorted(&groups,&json!([]))}));
            }
        }
        let mode = body
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("replace");
        let migration = body.get("migration").cloned().unwrap_or(Value::Null);
        if !matches!(mode, "replace" | "preview" | "import")
            || !(migration.is_null() || migration == "local-watchlists-v1")
            || mode == "replace" && !skipped.is_empty()
        {
            return Err(MonitorError::Invalid);
        }
        let mut state = lock(&self.state);
        let migrations = state["migrations"]
            .as_array()
            .ok_or(MonitorError::Invalid)?;
        if mode == "import" && migrations.contains(&migration) {
            let mut out = self.status_of(&state)?;
            out["alreadyImported"] = true.into();
            return Ok(out);
        }
        let existing = state["items"].as_array().ok_or(MonitorError::Invalid)?;
        let mut merged = if mode == "preview" || mode == "import" {
            existing.clone()
        } else {
            Vec::new()
        };
        let mut added = 0;
        let mut duplicates = items.len() - rows.len() - skipped.len();
        for mut row in rows {
            if let Some(old) = existing.iter().find(|r| r["symbol"] == row["symbol"]) {
                duplicates += 1;
                if mode == "preview" || mode == "import" {
                    let groups = merge_sorted(&old["groups"], &row["groups"]);
                    row = old.clone();
                    row["groups"] = groups;
                }
            } else {
                added += 1;
            }
            if let Some(old) = merged.iter_mut().find(|r| r["symbol"] == row["symbol"]) {
                *old = row;
            } else {
                merged.push(row);
            }
        }
        if merged.len() > 20
            || merged
                .iter()
                .filter(|r| r["enabled"] == true && r["profile"] == "focus")
                .count()
                > 3
        {
            return Err(MonitorError::Invalid);
        }
        if mode == "preview" {
            return Ok(
                json!({"items":merged,"added":added,"duplicates":duplicates,"skipped":skipped,"configRevision":state["configRevision"],"alreadyImported":migrations.contains(&migration)}),
            );
        }
        if body.get("configRevision") != state.get("configRevision") {
            return Err(MonitorError::Conflict);
        }
        let runtime = state["runtime"]
            .as_object_mut()
            .ok_or(MonitorError::Invalid)?;
        runtime.retain(|k, _| merged.iter().any(|r| r["symbol"] == k.as_str()));
        for row in &merged {
            let symbol = row["symbol"].as_str().ok_or(MonitorError::Invalid)?;
            let r = runtime.entry(symbol).or_insert_with(|| json!({}));
            r["nextDueAt"] = stamp(&self.clock, false).into();
        }
        state["items"] = merged.into();
        if mode == "import" && !migration.is_null() {
            let m = state["migrations"]
                .as_array_mut()
                .ok_or(MonitorError::Invalid)?;
            if !m.contains(&migration) {
                m.push(migration);
            }
        }
        bump(&mut state);
        self.save(&state)?;
        let mut out = self.status_of(&state)?;
        out["skipped"] = skipped.into();
        Ok(out)
    }
    /// 저장 이벤트 중 현재 관심종목·일봉·선택 규칙에 해당하는 행만 읽는다.
    /// 현재 창 가시성은 호출자가 주입한 필터를 사용한다.
    pub fn events(&self, cursor: i64) -> Result<Value, MonitorError> {
        let state = lock(&self.state);
        let rows = self.store.pattern_events(None, cursor, 100, true)?;
        let items = state["items"].as_array().ok_or(MonitorError::Invalid)?;
        let events: Vec<Value> = rows
            .iter()
            .filter(|e| {
                e.get("timeframe").and_then(Value::as_str).unwrap_or("D") == "D"
                    && items.iter().any(|i| {
                        i["symbol"] == e["symbol"]
                            && i["rules"].as_array().is_some_and(|r| {
                                let version = e["ruleVersion"].as_str().unwrap_or("");
                                r.iter().any(|rule| {
                                    rule == if version.starts_with("triangle-") {
                                        "triangle"
                                    } else if version.starts_with("flag-") {
                                        "flag"
                                    } else {
                                        "horizontal"
                                    }
                                })
                            })
                    })
            })
            .cloned()
            .collect();
        let mut windows = serde_json::Map::new();
        let mut visible = Vec::new();
        for event in events {
            let symbol = event["symbol"].as_str().ok_or(MonitorError::Invalid)?;
            let rule = event["ruleVersion"].as_str().unwrap_or("");
            if let Some(family) = if rule.starts_with("triangle-") {
                Some("triangle")
            } else if rule.starts_with("flag-") {
                Some("flag")
            } else {
                None
            } {
                // 원본 result_key의 현재 일봉 규칙은 아래 키로 조회한다.
                let key = format!("{family}|{symbol}|D|{family}-d-v2");
                // 같은 계열의 현재 규칙 결과가 없다면 원본도 버전 제한을 적용하지 않는다.
                if let Some(result) = self.store.pattern_result(&key)? {
                    if result
                        .get("ruleVersion")
                        .filter(|v| truth(v))
                        .is_some_and(|v| v != &event["ruleVersion"])
                    {
                        continue;
                    }
                }
            }
            let reference = if let Some(v) = windows.get(symbol) {
                v.clone()
            } else {
                let v = self
                    .store
                    .pattern_latest_date(symbol, "D")?
                    .unwrap_or(Value::Null);
                windows.insert(symbol.into(), v.clone());
                v
            };
            let first = [
                "poleStartTime",
                "structureStartTime",
                "adjustmentStartTime",
                "anchorTime",
                "confirmedBarTime",
                "barTime",
            ]
            .iter()
            .find_map(|k| event.get(*k).filter(|v| truth(v)));
            let at = event
                .get("confirmedBarTime")
                .filter(|v| truth(v))
                .or_else(|| event.get("barTime").filter(|v| truth(v)))
                .or(first);
            if truth(&reference) {
                let start = chart_market_store::pattern_window_start(&reference)?;
                if let (Some(first), Some(at), Some(start), Some(end)) = (
                    first.and_then(Value::as_str),
                    at.and_then(Value::as_str),
                    start.as_str(),
                    reference.as_str(),
                ) {
                    if start <= first && first <= at && at <= end {
                        visible.push(event);
                    }
                }
            }
        }
        Ok(
            json!({"events":visible,"windowEnds":windows,"nextCursor":rows.last().and_then(|r|r.get("cursor")).cloned().unwrap_or(cursor.into())}),
        )
    }
}
fn bump(state: &mut Value) {
    state["configRevision"] = (state["configRevision"].as_i64().unwrap_or(0) + 1).into();
}
fn short_str(v: &Value, n: usize) -> bool {
    v.as_str().is_some_and(|s| s.chars().count() <= n)
}
fn merge_sorted(a: &Value, b: &Value) -> Value {
    let mut s: Vec<&str> = a
        .as_array()
        .into_iter()
        .flatten()
        .chain(b.as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    s.sort_unstable();
    s.dedup();
    json!(s)
}
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        _ => v.to_string(),
    }
}
fn stock(s: &str) -> Option<String> {
    if !s.is_ascii() {
        return None;
    }
    let s = norm_code(s);
    if s.is_empty() || is_coin(&s) {
        return None;
    }
    let korean = s.len() == 9
        && s.as_bytes()[..6].iter().all(u8::is_ascii_digit)
        && (s.ends_with(".KS") || s.ends_with(".KQ"));
    let us = s.len() <= 15
        && s.as_bytes()[0].is_ascii_uppercase()
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'.' || b == b'-');
    (korean || us).then_some(s)
}
