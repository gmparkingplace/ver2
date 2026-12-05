//! 분봉 페이지 체크포인트·이어받기와 일봉 전체/최근 30봉 정정 병합.
use crate::client::{iso_seconds, lock, normalize_candles, TossClient, TossError};
use chrono::TimeZone;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

pub trait CheckpointStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Value>, TossError>;
    fn put(&self, key: &str, value: &Value) -> Result<(), TossError>;
}
#[derive(Default)]
pub struct MemoryStore(Mutex<BTreeMap<String, Value>>);
impl CheckpointStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<Value>, TossError> {
        Ok(lock(&self.0).get(key).cloned())
    }
    fn put(&self, key: &str, value: &Value) -> Result<(), TossError> {
        lock(&self.0).insert(key.to_owned(), value.clone());
        Ok(())
    }
}
impl CheckpointStore for chart_market_store::MarketStore {
    fn get(&self, key: &str) -> Result<Option<Value>, TossError> {
        self.get(key)
            .map_err(|_| TossError::new("checkpoint-store-error"))
    }
    fn put(&self, key: &str, value: &Value) -> Result<(), TossError> {
        self.put(key, value)
            .map_err(|_| TossError::new("checkpoint-store-error"))
    }
}

#[derive(Debug)]
pub enum CollectionError {
    Toss(TossError),
    Deferred,
}
impl From<TossError> for CollectionError {
    fn from(value: TossError) -> Self {
        Self::Toss(value)
    }
}
impl From<&'static str> for CollectionError {
    fn from(value: &'static str) -> Self {
        Self::Toss(TossError::new(value))
    }
}
impl std::fmt::Display for CollectionError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Toss(error) => error.fmt(out),
            Self::Deferred => out.write_str("수집 페이지 체크포인트에서 양보"),
        }
    }
}
impl std::error::Error for CollectionError {}
impl CollectionError {
    pub fn into_job(self) -> chart_request_scheduler::JobError {
        match self {
            Self::Deferred => chart_request_scheduler::JobError::Deferred(
                chart_request_scheduler::CollectionDeferred::new(),
            ),
            Self::Toss(error) => chart_request_scheduler::JobError::from_error(error),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CollectionResult {
    pub rows: Vec<Value>,
    pub cached: bool,
    pub fetched_at: String,
    pub data_revision: String,
    pub history: Value,
}
impl CollectionResult {
    /// `chart_market_cache::Source`에 필요한 최소 페이로드. 부분 백필은 이 형식으로 발행하지 않는다.
    pub fn cache_payload(&self) -> Value {
        json!({"candles":self.rows,"source":"toss","fetchedAt":self.fetched_at,"dataRevision":self.data_revision,"history":self.history})
    }
}

pub struct MinuteCollection {
    client: Arc<TossClient>,
    store: Arc<dyn CheckpointStore>,
    lock: Mutex<()>,
    progress: Mutex<BTreeMap<String, Value>>,
    pub target_bars: usize,
    pub max_pages: usize,
}
impl MinuteCollection {
    pub fn new(client: Arc<TossClient>, store: Arc<dyn CheckpointStore>) -> Self {
        Self {
            client,
            store,
            lock: Mutex::new(()),
            progress: Mutex::new(BTreeMap::new()),
            target_bars: 260,
            max_pages: 512,
        }
    }
    pub fn key(code: &str, tz: &str) -> Result<String, TossError> {
        Ok(format!(
            "candles|{}|1m|adjusted|{tz}|v1",
            crate::symbol::toss_symbol(code)?
        ))
    }
    fn report(
        &self,
        symbol: &str,
        tz: &str,
        status: &str,
        indexed: Option<&BTreeMap<i64, Value>>,
        complete: bool,
        fields: Value,
    ) -> Result<Value, TossError> {
        let key = Self::key(symbol, tz)?;
        let mut progress = lock(&self.progress);
        let value = progress.entry(key).or_insert(json!({}));
        if let Some(fields) = fields.as_object() {
            for (key, field) in fields {
                value[key] = field.clone();
            }
        }
        if let Some(indexed) = indexed {
            value["rows"] = json!(indexed.len());
            value["bars"] = json!(bar_count(indexed, tz, complete)?);
        }
        value["status"] = json!(status);
        value["updatedAt"] = json!(iso_seconds(self.client.clock.unix()));
        if status != "error" {
            if let Some(object) = value.as_object_mut() {
                object.remove("error");
            }
        }
        Ok(value.clone())
    }
    pub fn status(&self, code: &str, tz: &str, timeframe: &str) -> Result<Value, TossError> {
        let key = Self::key(code, tz)?;
        let value = lock(&self.progress).get(&key).cloned().unwrap_or(json!({}));
        let mut result = json!({"symbol":crate::symbol::toss_symbol(code)?,"timeframe":timeframe,
            "status":value.get("status").cloned().unwrap_or(json!("unknown")),"pages":value.get("pages").cloned().unwrap_or(json!(0)),
            "rows":value.get("rows").cloned().unwrap_or(json!(0)),"bars":value.get("bars").cloned().unwrap_or(json!(0)),
            "targetBars":self.target_bars,"updatedAt":value.get("updatedAt"),"cacheAvailable":self.store.get(&key)?.is_some_and(|value|value.as_object().is_some_and(|v|!v.is_empty()))});
        if let Some(error) = value.get("error") {
            result["error"] = error.clone();
        }
        Ok(result)
    }
    fn page(
        &self,
        symbol: &str,
        tz: &str,
        before: Option<&str>,
    ) -> Result<(Vec<Value>, Option<String>), TossError> {
        let mut params = vec![
            ("symbol".into(), symbol.into()),
            ("interval".into(), "1m".into()),
            ("count".into(), "200".into()),
            ("adjusted".into(), "true".into()),
        ];
        if let Some(before) = before {
            params.push(("before".into(), before.into()));
        }
        let reply = self.client.get("/api/v1/candles", &params)?;
        let rows = normalize_candles(
            reply
                .get("candles")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            tz,
            "1m",
        )?;
        if let Some(before) = before {
            let boundary = epoch(before)?;
            if rows
                .iter()
                .any(|row| row["t"].as_i64().is_some_and(|time| time as f64 > boundary))
            {
                return Err(TossError::new("history-page-out-of-range"));
            }
        }
        Ok((
            rows,
            reply
                .get("nextBefore")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
        ))
    }
    fn checkpoint(
        &self,
        key: &str,
        indexed: &BTreeMap<i64, Value>,
        cursor: &Option<String>,
        seen: &BTreeSet<String>,
        pages: usize,
    ) -> Result<(), TossError> {
        let rows: Vec<_> = indexed.values().cloned().collect();
        self.store.put(
            key,
            &json!({"rows":rows,"cursor":cursor,"seen":seen,"pages":pages}),
        )
    }
    fn clear_stage(&self, key: &str) -> Result<(), TossError> {
        self.store
            .put(key, &json!({"rows":[],"cursor":null,"seen":[],"pages":0}))
    }
    fn full(
        &self,
        symbol: &str,
        tz: &str,
        stage_key: &str,
        yield_check: &mut dyn FnMut() -> bool,
    ) -> Result<(Vec<Value>, Value), CollectionError> {
        let stage = self.store.get(stage_key)?.unwrap_or(json!({}));
        let mut indexed = index_rows(
            stage
                .get("rows")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
        )?;
        let mut before = stage
            .get("cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut seen: BTreeSet<String> = stage
            .get("seen")
            .and_then(Value::as_array)
            .map(|v| {
                v.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let mut pages = stage.get("pages").and_then(Value::as_u64).unwrap_or(0) as usize;
        let cutoff = self.client.clock.unix() - 186.0 * 86400.0;
        let mut exhausted = false;
        self.report(
            symbol,
            tz,
            "collecting",
            Some(&indexed),
            false,
            json!({"pages":pages}),
        )?;
        let paging = (|| -> Result<(), CollectionError> {
            while pages < self.max_pages {
                let (rows, cursor) = self.page(symbol, tz, before.as_deref())?;
                for row in rows.iter() {
                    let time = row_time(row)?;
                    if indexed.get(&time).is_some_and(|old| old != row) {
                        return Err("adjusted-history-conflict".into());
                    }
                    indexed.insert(time, row.clone());
                }
                pages += 1;
                let progress = self.report(
                    symbol,
                    tz,
                    "collecting",
                    Some(&indexed),
                    false,
                    json!({"pages":pages}),
                )?;
                exhausted = rows.is_empty() || cursor.is_none();
                if exhausted {
                    break;
                }
                let cursor = cursor.ok_or("history-cursor-repeated")?;
                if seen.contains(&cursor)
                    || before
                        .as_ref()
                        .is_some_and(|before| epoch(&cursor).ok() >= epoch(before).ok())
                {
                    return Err("history-cursor-repeated".into());
                }
                seen.insert(cursor.clone());
                before = Some(cursor);
                if indexed
                    .first_key_value()
                    .is_some_and(|(time, _)| *time as f64 <= cutoff)
                    || progress["bars"].as_u64().unwrap_or(0) >= self.target_bars as u64
                {
                    break;
                }
                if pages.is_multiple_of(8) {
                    self.checkpoint(stage_key, &indexed, &before, &seen, pages)?;
                }
                if yield_check() {
                    self.checkpoint(stage_key, &indexed, &before, &seen, pages)?;
                    return Err(CollectionError::Deferred);
                }
            }
            Ok(())
        })();
        if let Err(error) = paging {
            if let CollectionError::Toss(error) = &error {
                if !indexed.is_empty()
                    && matches!(
                        error.code.as_str(),
                        "rate-limited"
                            | "network-or-timeout"
                            | "upstream-error"
                            | "authentication-failed"
                            | "permission-or-ip-denied"
                    )
                {
                    self.checkpoint(stage_key, &indexed, &before, &seen, pages)?;
                } else {
                    self.clear_stage(stage_key)?;
                }
            }
            return Err(error);
        }
        let Some((&head, _)) = indexed.last_key_value() else {
            return Err("no-candles".into());
        };
        let (latest, _) = self.page(symbol, tz, None)?;
        if latest
            .last()
            .map(row_time)
            .transpose()?
            .is_none_or(|time| time < head)
        {
            return Err("history-head-regressed".into());
        }
        if latest
            .first()
            .map(row_time)
            .transpose()?
            .is_some_and(|time| time > head)
        {
            return Err("history-head-gap".into());
        }
        for row in &latest {
            let time = row_time(row)?;
            if time < head - 600
                && indexed
                    .get(&time)
                    .is_some_and(|old| prices_differ(old, row))
            {
                self.clear_stage(stage_key)?;
                return Err("adjusted-history-conflict".into());
            }
            indexed.insert(time, row.clone());
        }
        let mut data: Vec<_> = indexed
            .into_iter()
            .filter(|(time, _)| *time as f64 >= cutoff)
            .map(|(_, row)| row)
            .collect();
        if !exhausted {
            trim_first_day(&mut data, tz)?;
        }
        if data.is_empty() {
            return Err("no-complete-history-day".into());
        }
        Ok((
            data,
            json!({"pages":pages,"limited":pages>=self.max_pages,"exhausted":exhausted,"targetBars":self.target_bars}),
        ))
    }
    fn recent(&self, symbol: &str, tz: &str, old: &Value) -> Result<Option<Vec<Value>>, TossError> {
        let mut indexed = index_rows(
            old["rows"]
                .as_array()
                .ok_or_else(|| TossError::new("invalid-candle"))?,
        )?;
        let head = *indexed
            .last_key_value()
            .ok_or_else(|| TossError::new("no-candles"))?
            .0;
        let mut recent = BTreeMap::new();
        let mut before: Option<String> = None;
        let mut seen = BTreeSet::new();
        let mut ended = false;
        self.report(
            symbol,
            tz,
            "collecting",
            Some(&indexed),
            false,
            json!({"pages":0}),
        )?;
        for page in 0..self.max_pages {
            let (rows, cursor) = self.page(symbol, tz, before.as_deref())?;
            for row in &rows {
                let time = row_time(row)?;
                if recent.get(&time).is_some_and(|old| old != row) {
                    return Err(TossError::new("adjusted-history-conflict"));
                }
                recent.insert(time, row.clone());
            }
            let mut merged = indexed.clone();
            merged.extend(recent.clone());
            self.report(
                symbol,
                tz,
                "collecting",
                Some(&merged),
                false,
                json!({"pages":page+1}),
            )?;
            if rows.is_empty() {
                return Err(TossError::new("no-candles"));
            }
            let overlaps = recent.keys().any(|time| indexed.contains_key(time));
            if recent
                .first_key_value()
                .is_some_and(|(time, _)| *time <= head - 4 * 3600)
                && overlaps
            {
                ended = true;
                break;
            }
            let Some(cursor) = cursor else {
                if overlaps {
                    ended = true;
                    break;
                }
                return Ok(None);
            };
            if seen.contains(&cursor)
                || before
                    .as_ref()
                    .is_some_and(|before| epoch(&cursor).ok() >= epoch(before).ok())
            {
                return Err(TossError::new("history-cursor-repeated"));
            }
            seen.insert(cursor.clone());
            before = Some(cursor);
        }
        if !ended {
            return Err(TossError::new("history-page-limit"));
        }
        if recent
            .last_key_value()
            .is_some_and(|(time, _)| *time < head)
        {
            return Err(TossError::new("history-head-regressed"));
        }
        if recent.iter().any(|(time, row)| {
            *time < head - 600 && indexed.get(time).is_some_and(|old| prices_differ(old, row))
        }) {
            return Ok(None);
        }
        indexed.extend(recent);
        let cutoff = self.client.clock.unix() - 186.0 * 86400.0;
        let old_before = indexed
            .first_key_value()
            .is_some_and(|(time, _)| (*time as f64) < cutoff);
        let mut data: Vec<_> = indexed
            .into_iter()
            .filter(|(time, _)| *time as f64 >= cutoff)
            .map(|(_, row)| row)
            .collect();
        if old_before {
            trim_first_day(&mut data, tz)?;
        }
        Ok((!data.is_empty()).then_some(data))
    }
    pub fn needs_audit(&self, code: &str, tz: &str) -> Result<bool, TossError> {
        let _guard = lock(&self.lock);
        Ok(self.store.get(&Self::key(code, tz)?)?.is_some_and(|old| {
            self.client.clock.unix() - old["fullRefreshAt"].as_f64().unwrap_or(0.0) >= 86400.0
        }))
    }
    pub fn minute(
        &self,
        code: &str,
        tz: &str,
        force: bool,
        audit: bool,
        mut yield_check: impl FnMut() -> bool,
    ) -> Result<CollectionResult, CollectionError> {
        let _guard = lock(&self.lock);
        let symbol = crate::symbol::toss_symbol(code)?;
        let key = Self::key(code, tz)?;
        let stage_key = format!("{key}|backfill");
        let old = self.store.get(&key)?;
        let now = self.client.clock.unix();
        if let Some(old) = &old {
            let age = now - epoch(old["fetchedAt"].as_str().unwrap_or(""))?;
            if (0.0..if force { 10.0 } else { 30.0 }).contains(&age) {
                let rows = old["rows"].as_array().cloned().unwrap_or_default();
                self.report(
                    &symbol,
                    tz,
                    "ready",
                    Some(&index_rows(&rows)?),
                    true,
                    json!({"pages":old["history"].get("pages").cloned().unwrap_or(json!(0))}),
                )?;
                return result_from(old, true);
            }
        }
        self.report(
            &symbol,
            tz,
            "collecting",
            None,
            false,
            json!({"pages":0,"rows":0,"bars":0}),
        )?;
        let collected = (|| -> Result<CollectionResult, CollectionError> {
            let mut full = audit || old.is_none();
            let recent = if full {
                None
            } else {
                self.recent(&symbol, tz, old.as_ref().ok_or("no-candles")?)?
            };
            let (data, history) = if let Some(data) = recent {
                (data, old.as_ref().ok_or("no-candles")?["history"].clone())
            } else {
                full = true;
                self.full(&symbol, tz, &stage_key, &mut yield_check)?
            };
            let fetched = iso_seconds(self.client.clock.unix());
            let revision = chart_market_store::revision(&json!(data))
                .map_err(|_| TossError::new("revision-error"))?;
            let value = json!({"rows":data,"fetchedAt":fetched,"dataRevision":revision,"history":history,
                "fullRefreshAt":if full{self.client.clock.unix()}else{old.as_ref().and_then(|old|old["fullRefreshAt"].as_f64()).unwrap_or(now)}});
            self.store.put(&key, &value)?;
            self.clear_stage(&stage_key)?;
            self.report(
                &symbol,
                tz,
                "ready",
                Some(&index_rows(value["rows"].as_array().ok_or("no-candles")?)?),
                true,
                json!({}),
            )?;
            result_from(&value, false)
        })();
        if let Err(error) = &collected {
            match error {
                CollectionError::Deferred => {
                    self.report(&symbol, tz, "collecting", None, false, json!({}))?;
                }
                CollectionError::Toss(error) => {
                    let code = if recognized(&error.code) {
                        error.code.as_str()
                    } else {
                        "collection-failed"
                    };
                    self.report(&symbol, tz, "error", None, false, json!({"error":code}))?;
                }
            }
        }
        collected
    }
}
fn result_from(value: &Value, cached: bool) -> Result<CollectionResult, CollectionError> {
    Ok(CollectionResult {
        rows: value["rows"].as_array().cloned().ok_or("invalid-candle")?,
        cached,
        fetched_at: value["fetchedAt"]
            .as_str()
            .ok_or("market-response-invalid")?
            .into(),
        data_revision: value["dataRevision"]
            .as_str()
            .ok_or("market-response-invalid")?
            .into(),
        history: value["history"].clone(),
    })
}
fn row_time(row: &Value) -> Result<i64, TossError> {
    row["t"]
        .as_i64()
        .ok_or_else(|| TossError::new("invalid-candle"))
}
fn index_rows(rows: &[Value]) -> Result<BTreeMap<i64, Value>, TossError> {
    rows.iter()
        .map(|row| Ok((row_time(row)?, row.clone())))
        .collect()
}
fn epoch(value: &str) -> Result<f64, TossError> {
    chart_market_store::epoch(value).map_err(|_| TossError::new("invalid-candle"))
}
fn prices_differ(old: &Value, new: &Value) -> bool {
    ["open", "high", "low", "close"]
        .iter()
        .any(|key| old[*key] != new[*key])
}
fn day(time: i64, tz: &str) -> Result<chrono::NaiveDate, TossError> {
    let zone: chrono_tz::Tz = tz.parse().map_err(|_| TossError::new("invalid-candle"))?;
    Ok(zone
        .timestamp_opt(time, 0)
        .single()
        .ok_or_else(|| TossError::new("invalid-candle"))?
        .date_naive())
}
fn trim_first_day(rows: &mut Vec<Value>, tz: &str) -> Result<(), TossError> {
    if let Some(first) = rows.first() {
        let first_day = day(row_time(first)?, tz)?;
        let mut retained = Vec::new();
        for row in rows.iter() {
            if day(row_time(row)?, tz)? != first_day {
                retained.push(row.clone());
            }
        }
        *rows = retained;
    }
    Ok(())
}
fn bar_count(indexed: &BTreeMap<i64, Value>, tz: &str, complete: bool) -> Result<usize, TossError> {
    let mut days: BTreeMap<chrono::NaiveDate, (i64, BTreeSet<i64>)> = BTreeMap::new();
    for time in indexed.keys() {
        let value = days
            .entry(day(*time, tz)?)
            .or_insert((*time, BTreeSet::new()));
        value.1.insert((time - value.0) / 14400);
    }
    let first = days.first_key_value().map(|(day, _)| *day);
    Ok(days
        .iter()
        .filter(|(day, _)| complete || Some(**day) != first)
        .map(|(_, (_, buckets))| buckets.len())
        .sum())
}
fn recognized(code: &str) -> bool {
    matches!(
        code,
        "rate-limited"
            | "network-or-timeout"
            | "upstream-error"
            | "authentication-failed"
            | "permission-or-ip-denied"
            | "credentials-file-missing"
            | "credentials-format"
            | "token-response-invalid"
            | "market-response-invalid"
            | "invalid-candle"
            | "endpoint-not-enabled"
            | "history-page-out-of-range"
            | "adjusted-history-conflict"
            | "history-cursor-repeated"
            | "history-head-regressed"
            | "history-head-gap"
            | "history-page-limit"
            | "no-candles"
            | "no-complete-history-day"
    )
}

/// 일봉 최근 정정은 이전 끝 30봉과 겹치는 새 봉만 병합한다. 전체 감사는 완전히 교체한다.
pub fn merge_daily(old: &[Value], fresh: &[Value], full_replace: bool) -> Vec<Value> {
    if full_replace {
        return fresh.to_vec();
    }
    let mut indexed: BTreeMap<String, Value> = old
        .iter()
        .filter_map(|row| row["t"].as_str().map(|t| (t.to_owned(), row.clone())))
        .collect();
    let boundary = old
        .get(old.len().saturating_sub(30))
        .and_then(|row| row["t"].as_str())
        .unwrap_or("");
    for row in fresh {
        if let Some(time) = row["t"].as_str() {
            if time >= boundary {
                indexed.insert(time.to_owned(), row.clone());
            }
        }
    }
    indexed.into_values().collect()
}
