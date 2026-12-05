use crate::{lock, query, stamp, truth, Clock, SNAPSHOT_BODY_LIMIT};
use chart_offline_server::{parse_length, Request};
use serde_json::{json, Value};
use std::sync::Mutex;

/// 원본과 같은 순서로 누적한 계약 오류. bool은 Python의 int 하위형과 같이 숫자로 허용한다.
pub fn validate_signal(p: &Value) -> Vec<String> {
    if !p.is_object() {
        return vec!["signal-not-object".into()];
    }
    let mut errors = Vec::new();
    let mut add = |s: &str| errors.push(s.to_owned());
    if p.get("contract").and_then(Value::as_str) != Some("momentum-v1") {
        add("contract-mismatch");
    }
    if !p.get("ticker").is_some_and(truth) {
        add("ticker-missing");
    }
    if !matches!(
        p.get("timeframe").and_then(Value::as_str),
        Some("D" | "W" | "M" | "M5" | "M15" | "M30" | "H1" | "H2" | "H4")
    ) {
        add("timeframe-invalid");
    }
    if !p
        .get("as_of")
        .and_then(Value::as_str)
        .is_some_and(|s| s.ends_with('Z') && s.contains('T'))
    {
        add("as-of-invalid");
    }
    let numeric = |v: &Value| v.is_number() || v.is_boolean();
    if let Some(levels) = p.get("levels").filter(|v| !v.is_null()) {
        if !levels.is_object() {
            add("levels-not-object");
        } else {
            for k in ["low10", "high20", "sma20", "sma60"] {
                if levels.get(k).is_some_and(|v| !v.is_null() && !numeric(v)) {
                    add(&format!("level-invalid:{k}"));
                }
            }
        }
    }
    if !p
        .get("price")
        .filter(|v| v.is_object())
        .and_then(|v| v.get("value"))
        .is_some_and(numeric)
    {
        add("price-missing");
    }
    if let Some(v) = p.get("verdict").filter(|v| v.is_object()) {
        if !matches!(
            v.get("code").and_then(Value::as_str),
            Some("buy" | "hold" | "sell" | "wait" | "blocked")
        ) {
            add("verdict-code-invalid");
        }
        if !v.get("ruleVersion").is_some_and(truth) {
            add("rule-version-missing");
        }
    } else {
        add("verdict-missing");
    }
    errors
}

/// 메모리 전용, 종목 대문자 키, 삽입 순서에 따른 같은 시각 축출을 보존한다.
pub struct SnapshotStore {
    items: Mutex<Vec<(String, Value)>>,
    limit: usize,
    clock: Clock,
}
impl SnapshotStore {
    pub fn new(limit: usize, clock: Clock) -> Self {
        Self {
            items: Mutex::new(Vec::new()),
            limit,
            clock,
        }
    }
    pub fn clear(&self) {
        lock(&self.items).clear();
    }
    pub fn put(&self, p: &Value) -> Result<Value, String> {
        let errors = validate_signal(p);
        if !errors.is_empty() {
            return Err(errors.join(","));
        }
        let Some(ticker) = p.get("ticker").and_then(Value::as_str) else {
            return Err("ticker-not-string".into());
        };
        let key = ticker.to_uppercase();
        let mut data = p.clone();
        data["savedAt"] = stamp(&self.clock, true).into();
        let mut items = lock(&self.items);
        if let Some((_, v)) = items.iter_mut().find(|(k, _)| k == &key) {
            *v = data.clone();
        } else {
            items.push((key, data.clone()));
        }
        if items.len() > self.limit {
            if let Some((i, _)) = items
                .iter()
                .enumerate()
                .min_by_key(|(_, (_, v))| v["savedAt"].as_str().unwrap_or(""))
            {
                items.remove(i);
            }
        }
        Ok(data)
    }
    pub fn get(&self, ticker: &str, tf: Option<&str>) -> Option<Value> {
        lock(&self.items)
            .iter()
            .find(|(k, _)| k == &ticker.to_uppercase())
            .map(|(_, v)| v.clone())
            .filter(|v| {
                tf.filter(|t| !t.is_empty())
                    .is_none_or(|t| v.get("timeframe").and_then(Value::as_str) == Some(t))
            })
    }
    pub(crate) fn route(&self, r: &Request, q: &str) -> Option<(u16, Value)> {
        let err = |s, e: &str| Some((s, json!({"ok":false,"error":e})));
        if r.method == "GET" {
            let ticker = query(q, "code")
                .trim()
                .to_uppercase()
                .chars()
                .take(12)
                .collect::<String>();
            let tf = query(q, "tf").trim().chars().take(4).collect::<String>();
            if ticker.is_empty() {
                return err(400, "code-required");
            }
            return Some(match self.get(&ticker, Some(&tf)) {
                Some(v) => (200, v),
                None => (
                    404,
                    json!({"ok":false,"error":"no-snapshot","ticker":ticker}),
                ),
            });
        }
        if !matches!(r.method.as_str(), "POST" | "PUT") {
            return None;
        }
        let n = r
            .header("Content-Length")
            .and_then(parse_length)
            .unwrap_or(0);
        if n == 0 || n > SNAPSHOT_BODY_LIMIT {
            return err(400, "body-size");
        }
        let raw = &r.body[..n.min(r.body.len())];
        let text = match std::str::from_utf8(raw) {
            Ok(s) => s,
            Err(e) => return err(400, &format!("utf-8-invalid:{}", e.valid_up_to())),
        };
        let p = match crate::parse_python_json(text) {
            Ok(p) => p,
            Err(_) => {
                let message = if text.trim_start().starts_with('{') && text.trim() == "{" {
                    "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)"
                        .to_string()
                } else {
                    let pos = text.chars().take_while(|c| c.is_whitespace()).count();
                    format!("Expecting value: line 1 column {} (char {pos})", pos + 1)
                };
                return err(400, &message);
            }
        };
        match self.put(&p) {
            Ok(_) => Some((200, json!({"ok":true,"savedAt":stamp(&self.clock,true)}))),
            Err(e) => err(400, &e.chars().take(200).collect::<String>()),
        }
    }
}
