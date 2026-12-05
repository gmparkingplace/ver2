//! 일봉 네 쪽 전체 재조정과 30초 원천 시각 보존 캐시.
use crate::client::{iso_seconds, lock, normalize_candles};
use crate::{TossClient, TossError};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

type DailyEntry = (Vec<Value>, f64, String);
pub struct CandleStore {
    client: Arc<TossClient>,
    cache: Mutex<BTreeMap<String, DailyEntry>>,
}
impl CandleStore {
    pub fn new(client: Arc<TossClient>) -> Self {
        Self {
            client,
            cache: Mutex::new(BTreeMap::new()),
        }
    }
    pub fn daily(
        &self,
        code: &str,
        timezone: &str,
        force: bool,
    ) -> Result<(Vec<Value>, bool, String), TossError> {
        let symbol = crate::toss_symbol(code)?;
        let mut cache = lock(&self.cache);
        let now = self.client.clock.monotonic();
        if let Some((rows, updated, fetched)) = cache.get(&symbol) {
            if !force && now - updated < 30.0 {
                return Ok((rows.clone(), true, fetched.clone()));
            }
        }
        let mut collected = Vec::new();
        let mut before: Option<String> = None;
        let mut seen = BTreeSet::new();
        for _ in 0..4 {
            let mut params = vec![
                ("symbol".into(), symbol.clone()),
                ("interval".into(), "1d".into()),
                ("count".into(), "200".into()),
                ("adjusted".into(), "true".into()),
            ];
            if let Some(before) = &before {
                params.push(("before".into(), before.clone()));
            }
            let reply = self.client.get("/api/v1/candles", &params)?;
            let rows = reply
                .get("candles")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            collected.extend(rows.clone());
            let cursor = reply
                .get("nextBefore")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty());
            if rows.is_empty() || cursor.is_none_or(|cursor| seen.contains(cursor)) {
                break;
            }
            if let Some(cursor) = cursor {
                seen.insert(cursor.to_owned());
                before = Some(cursor.to_owned());
            }
        }
        let mut data = normalize_candles(&collected, timezone, "1d")?;
        if data.is_empty() {
            return Err(TossError::new("no-candles"));
        }
        if data.len() > 800 {
            data.drain(..data.len() - 800);
        }
        let fetched = iso_seconds(self.client.clock.unix());
        cache.insert(
            symbol,
            (data.clone(), self.client.clock.monotonic(), fetched.clone()),
        );
        Ok((data, false, fetched))
    }
}
