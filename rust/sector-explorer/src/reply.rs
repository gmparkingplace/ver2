use crate::{body, Context};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Arc;

struct Entry {
    key: String,
    now: DateTime<Utc>,
    parts: Arc<Vec<Vec<u8>>>,
    size: usize,
}
/// 본문 조각만 세는 원본과 같은 LRU. 시각 문자열은 예산에 포함하지 않는다.
pub struct Replies {
    entries: VecDeque<Entry>,
    pub size: usize,
    budget: usize,
    count: usize,
}
impl Default for Replies {
    fn default() -> Self {
        Self::new(16 * 1024 * 1024, 32)
    }
}
impl Replies {
    pub fn new(budget: usize, count: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            size: 0,
            budget,
            count,
        }
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.size = 0;
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn get(&mut self, key: &str, context: &Context) -> Option<Vec<u8>> {
        self.parts(key, context)
            .map(|parts| join(&parts, context.checked_at().as_bytes()))
    }
    pub(crate) fn parts(&mut self, key: &str, context: &Context) -> Option<Arc<Vec<Vec<u8>>>> {
        let index = self
            .entries
            .iter()
            .position(|v| v.key == key && context.now >= v.now)?;
        let entry = self.entries.remove(index)?;
        let parts = entry.parts.clone();
        self.entries.push_back(entry);
        Some(parts)
    }
    pub fn put(&mut self, key: String, context: &Context, parts: Vec<Vec<u8>>) {
        let size = parts.iter().map(Vec::len).sum();
        if size > self.budget {
            return;
        }
        if let Some(index) = self.entries.iter().position(|v| v.key == key) {
            if let Some(old) = self.entries.remove(index) {
                self.size -= old.size;
            }
        }
        self.entries.push_back(Entry {
            key,
            now: context.now,
            parts: Arc::new(parts),
            size,
        });
        self.size += size;
        while self.size > self.budget || self.entries.len() > self.count {
            if let Some(old) = self.entries.pop_front() {
                self.size -= old.size;
            } else {
                break;
            }
        }
    }
}
pub(crate) fn join(parts: &[Vec<u8>], clock: &[u8]) -> Vec<u8> {
    let length =
        parts.iter().map(Vec::len).sum::<usize>() + parts.len().saturating_sub(1) * clock.len();
    let mut result = Vec::with_capacity(length);
    for (i, part) in parts.iter().enumerate() {
        if i != 0 {
            result.extend(clock);
        }
        result.extend(part);
    }
    result
}
fn session(frame: &mut Value, checked: &Value, mark: &str) -> Result<(), String> {
    if !frame["marketSession"].is_object() || frame["marketSession"]["checkedAt"] != *checked {
        return Err("session-clock-mismatch".into());
    }
    frame["marketSession"]["checkedAt"] = json!(mark);
    Ok(())
}
/// 서버가 만든 열람 시각만 분리한다. 원천 동명 시각·정정 이력은 수정하지 않는다.
pub fn clock_parts(payload: &Value) -> Result<Vec<Vec<u8>>, String> {
    let checked = payload
        .get("checkedAt")
        .filter(|v| v.is_string())
        .ok_or("missing-clock")?;
    // 난수 대신 본문에 없는 결정적 표식을 찾는다. 충돌한 원천 문자열은 그대로 남는다.
    let original = body(payload);
    let mut suffix = 0usize;
    let mark = loop {
        let mark = format!("sector-clock-slot-{suffix}");
        if !original.contains(&mark) {
            break mark;
        }
        suffix += 1;
    };
    let mut value = payload.clone();
    value["checkedAt"] = json!(mark);
    let mut count = 1;
    if payload["mode"] == "node" {
        if !payload["etf"]["reviewFrame"].is_null() {
            session(&mut value["etf"]["reviewFrame"], checked, &mark)?;
            count += 1;
        }
        let rows = value["rows"].as_array_mut().ok_or("missing-rows")?;
        for row in rows {
            if !row["frame"].is_null() {
                session(&mut row["frame"], checked, &mark)?;
                count += 1;
            }
        }
    }
    let raw = body(&value);
    let parts: Vec<Vec<u8>> = raw.split(&mark).map(|v| v.as_bytes().to_vec()).collect();
    if parts.len() != count + 1 {
        return Err("ambiguous-clock-slot".into());
    }
    Ok(parts)
}
