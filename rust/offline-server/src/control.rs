use crate::Runtime;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlError(pub &'static str);
impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for ControlError {}

/// 원본 dict의 삽입 순서가 탭 조회·명령 전달 순서다.
#[derive(Default)]
pub struct ControlStore {
    tabs: Vec<Value>,
    commands: Vec<Value>,
}
impl ControlStore {
    pub fn prune(&mut self, now: f64) {
        self.tabs
            .retain(|tab| number(tab, "seenAt").is_some_and(|seen| now - seen < 120.0));
        self.commands
            .retain(|c| number(c, "createdAt").is_some_and(|created| now - created < 600.0));
        for c in &mut self.commands {
            if pending(c) && number(c, "deadline").is_some_and(|deadline| now > deadline) {
                c["status"] = "expired".into();
            }
        }
    }
    pub fn tabs(&self) -> &[Value] {
        &self.tabs
    }
    pub fn command(&self, id: &str) -> Option<&Value> {
        self.commands.iter().find(|c| c["id"].as_str() == Some(id))
    }
    pub fn register(&mut self, body: &Value, runtime: &dyn Runtime) -> Result<Value, ControlError> {
        let tab = body
            .get("tab")
            .and_then(Value::as_str)
            .ok_or(ControlError("invalid tab"))?;
        if !(8..=80).contains(&tab.len())
            || !tab.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err(ControlError("invalid tab"));
        }
        self.prune(runtime.now());
        let index = self
            .tabs
            .iter()
            .position(|t| t["tab"].as_str() == Some(tab));
        if index.is_none() && self.tabs.len() >= 32 {
            return Err(ControlError("too many tabs"));
        }
        let value = json!({"tab":tab,"seenAt":runtime.now(),"snapshot":body.get("snapshot")});
        match index {
            Some(i) => self.tabs[i] = value,
            None => self.tabs.push(value),
        }
        for c in &mut self.commands {
            if c["tab"].as_str() == Some(tab) && c["status"] == "queued" {
                c["status"] = "running".into();
                return Ok(json!({"command":c.clone()}));
            }
        }
        Ok(json!({"command":null}))
    }
    pub fn submit(&mut self, body: &Value, runtime: &dyn Runtime) -> Result<Value, ControlError> {
        let action = body
            .get("action")
            .and_then(Value::as_str)
            .ok_or(ControlError("unsupported action"))?;
        let allowed: &[&str] = match action {
            "view" => &["symbol", "tf", "period", "asOf"],
            "inspect" => &[],
            "auto" => &["enabled"],
            _ => return Err(ControlError("unsupported action")),
        };
        let empty = json!({});
        let args_value = body.get("args").unwrap_or(&empty);
        let args = args_value.as_object().ok_or(ControlError("invalid args"))?;
        if args.keys().any(|key| !allowed.contains(&key.as_str())) {
            return Err(ControlError("unsupported arguments"));
        }
        if let Some(symbol) = args.get("symbol") {
            let valid = symbol.as_str().is_some_and(|s| {
                !s.is_empty()
                    && s.len() <= 30
                    && s.as_bytes()
                        .first()
                        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'^')
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".^=-".contains(&b))
            });
            if !valid {
                return Err(ControlError("invalid symbol"));
            }
        }
        if args
            .get("tf")
            .is_some_and(|v| !["D", "W", "H4", "M"].iter().any(|s| v == *s))
        {
            return Err(ControlError("invalid timeframe"));
        }
        if args
            .get("period")
            .is_some_and(|v| !["1M", "3M", "6M", "1Y", "ALL"].iter().any(|s| v == *s))
        {
            return Err(ControlError("invalid period"));
        }
        if args
            .get("asOf")
            .is_some_and(|v| !v.is_null() && !v.as_str().is_some_and(valid_date))
        {
            return Err(ControlError("invalid date"));
        }
        if action == "auto" && !args.get("enabled").is_some_and(Value::is_boolean) {
            return Err(ControlError("enabled must be boolean"));
        }
        self.prune(runtime.now());
        let active: Vec<_> = self
            .tabs
            .iter()
            .filter(|v| number(v, "seenAt").is_some_and(|seen| runtime.now() - seen < 15.0))
            .collect();
        let tab = match body.get("tab") {
            None | Some(Value::Null) => {
                if active.len() != 1 {
                    return Err(ControlError(
                        "choose one connected tab with --tab; use tabs first",
                    ));
                }
                active[0]["tab"]
                    .as_str()
                    .ok_or(ControlError("invalid tab"))?
            }
            Some(value) => value
                .as_str()
                .ok_or(ControlError("tab disconnected; open or refresh the chart"))?,
        };
        if !active.iter().any(|v| v["tab"].as_str() == Some(tab)) {
            return Err(ControlError("tab disconnected; open or refresh the chart"));
        }
        if self
            .commands
            .iter()
            .any(|c| c["tab"].as_str() == Some(tab) && pending(c))
        {
            return Err(ControlError("tab busy; inspect previous command result"));
        }
        if self.commands.len() >= 512 {
            return Err(ControlError("command capacity reached"));
        }
        let now = runtime.now();
        let id = runtime
            .command_id()
            .map_err(|_| ControlError("command identifier unavailable"))?;
        let command = json!({"id":id,"tab":tab,"action":action,"args":args_value,"status":"queued","createdAt":now,"deadline":now+45.0});
        self.commands.push(command.clone());
        Ok(command)
    }
    pub fn result(&mut self, body: &Value, runtime: &dyn Runtime) -> Result<Value, ControlError> {
        self.prune(runtime.now());
        let id = body
            .get("id")
            .and_then(Value::as_str)
            .ok_or(ControlError("unknown command"))?;
        let c = self
            .commands
            .iter_mut()
            .find(|c| c["id"].as_str() == Some(id))
            .ok_or(ControlError("unknown command"))?;
        if c.get("tab") != body.get("tab") {
            return Err(ControlError("unknown command"));
        }
        if c["status"] == "running" {
            let error = body.get("error").cloned().unwrap_or(Value::Null);
            c["status"] = if truthy(&error) { "failed" } else { "done" }.into();
            let object = c
                .as_object_mut()
                .ok_or(ControlError("invalid command state"))?;
            object.insert(
                "result".into(),
                body.get("snapshot").cloned().unwrap_or(Value::Null),
            );
            object.insert("error".into(), error);
        }
        Ok(c.clone())
    }
}
fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}
fn pending(value: &Value) -> bool {
    value["status"] == "queued" || value["status"] == "running"
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn valid_date(s: &str) -> bool {
    // 원본 Python 정규식의 \d는 ASCII가 아니라 유니코드 십진 숫자다.
    let chars: Vec<_> = s.chars().collect();
    chars.len() == 10
        && chars[4] == '-'
        && chars[7] == '-'
        && chars
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || decimal_digit(*c))
}
fn decimal_digit(c: char) -> bool {
    // Python 3.14의 Unicode 16.0 Nd 블록. 숫자·분수·위첨자는 포함하지 않는다.
    const STARTS: &[u32] = &[
        0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
        0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10, 0x104a0, 0x10d30, 0x10d40, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450,
        0x114d0, 0x11650, 0x116c0, 0x116d0, 0x116da, 0x11730, 0x118e0, 0x11950, 0x11bf0, 0x11c50,
        0x11d50, 0x11da0, 0x11f50, 0x16130, 0x16a60, 0x16ac0, 0x16b50, 0x1ccf0, 0x1d7ce, 0x1d7d8,
        0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0, 0x1e5f1, 0x1e950, 0x1fbf0,
    ];
    let code = c as u32;
    STARTS
        .iter()
        .any(|start| (*start..*start + 10).contains(&code))
}
