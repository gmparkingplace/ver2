//! `entry-panel.js:1-27`과 단일 legacy `EntryModel`의 순수 Rust 이식.
//! 입력의 숫자는 원천 정규화 값을 그대로 사용하며 지표를 재계산하지 않는다.

use crate::timing::{assess, finite, truthy};
use serde_json::{json, Map, Value};

const IDS: [&str; 4] = ["A", "B", "C", "F"];
const NAMES: [&str; 4] = ["추세 전환", "침체 반등", "고점 돌파", "추세·거래량 돌파"];
const RULES: [&str; 4] = [
    "20봉 평균이 60봉 평균을 아래에서 위로 교차하는 봉",
    "RSI가 직전 봉 30 이하에서 현재 봉 30 위로 회복",
    "종가가 직전 20봉의 최고가를 초과",
    "C 돌파 + 종가·20봉 평균이 60봉 평균 위 + 거래량 비율 > 1 + 돌파 폭 > 0.1 ATR",
];

fn item(v: &Value, index: Option<i64>) -> Option<&Value> {
    usize::try_from(index?)
        .ok()
        .and_then(|i| v.as_array()?.get(i))
}

/// String(time) 비교에 필요한 정규화 원천의 문자열·숫자·null 변환.
fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) => "null".to_owned(),
        Some(v) => v.to_string(),
    }
}

fn js_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => {
            if s.trim().is_empty() {
                0.0
            } else {
                s.trim().parse().unwrap_or(f64::NAN)
            }
        }
        _ => f64::NAN,
    }
}

fn js_json(v: &Value) -> Result<String, String> {
    match v {
        Value::Number(_) => {
            let n = js_number(v);
            if !n.is_finite() {
                return Ok("null".to_owned());
            }
            // settingsId도 출력 문자열이다. JS와 같은 최단 십진수·지수·음의 0 표기를 쓴다.
            Ok(ryu_js::Buffer::new().format_finite(n).to_owned())
        }
        Value::Array(items) => Ok(format!(
            "[{}]",
            items
                .iter()
                .map(js_json)
                .collect::<Result<Vec<_>, _>>()?
                .join(",")
        )),
        _ => serde_json::to_string(v).map_err(|e| e.to_string()),
    }
}

fn number(n: f64) -> Value {
    serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
}

/// JS의 `===`. 누락(undefined)은 누락끼리만 같고, `null`은 누락과 다르다.
/// 객체·배열·함수는 참조 비교이므로 JSON에서 서로 다른 값은 절대 같지 않다.
fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Null), Some(Value::Null)) => true,
        (Some(Value::Bool(x)), Some(Value::Bool(y))) => x == y,
        // serde_json은 정수 1과 실수 1.0을 다른 값으로 보지만 JS는 같은 수로 본다.
        (Some(Value::Number(x)), Some(Value::Number(y))) => {
            x.as_f64().zip(y.as_f64()).is_some_and(|(x, y)| x == y)
        }
        (Some(Value::String(x)), Some(Value::String(y))) => x == y,
        _ => false,
    }
}

/// JS의 속성 읽기. 누락·null·원시값은 undefined가 되고 객체만 값을 꺼낸다.
fn property<'a>(v: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    v.and_then(|v| v.get(key))
}

fn optional(map: &mut Map<String, Value>, key: &str, v: Option<&Value>) {
    if let Some(v) = v {
        map.insert(key.to_owned(), v.clone());
    }
}

struct Model<'a> {
    frame: &'a Value,
    index: Option<i64>,
    numeric_index: i64,
}

struct Readiness {
    ready: Option<bool>,
    missing: Vec<&'static str>,
}

impl Readiness {
    fn json(&self) -> Value {
        json!({"ready":self.ready,"missing":self.missing})
    }
}

impl Model<'_> {
    fn candle(&self, index: Option<i64>) -> Option<&Value> {
        item(&self.frame["candles"], index)
    }

    fn state(&self, index: Option<i64>) -> &Value {
        item(&self.frame["state"], index).unwrap_or(&Value::Null)
    }

    fn basis(&self, index: Option<i64>) -> Option<&Value> {
        self.candle(index).and_then(|c| c.get("time"))
    }

    fn line(&self, key: &str, index: Option<i64>) -> Option<&Value> {
        self.frame["lines"][key]
            .as_array()?
            .iter()
            .find(|p| js_string(p.get("time")) == js_string(self.basis(index)))?
            .get("value")
    }

    fn signal(&self, key: &str, index: Option<i64>) -> Value {
        if let Some(v) = self.state(index).get(format!("sig{key}")) {
            if ["entry", "exit", "none"].iter().any(|s| v == s) {
                return v.clone();
            }
        }
        let Some(marks) = self.frame["marks"][key].as_array() else {
            return json!("missing");
        };
        marks
            .iter()
            .find(|m| m.get("time") == self.basis(index))
            .and_then(|m| m.get("side"))
            .filter(|v| truthy(v))
            .cloned()
            .unwrap_or(json!("none"))
    }

    fn is_signal(&self, key: &str, index: Option<i64>, signal: &str) -> bool {
        self.signal(key, index) == signal
    }

    fn readiness(&self, key: &str, index: Option<i64>) -> Readiness {
        let raw = self.signal(key, index);
        if raw == "entry" || raw == "exit" {
            return Readiness {
                ready: Some(true),
                missing: vec![],
            };
        }
        if raw == "missing" {
            return Readiness {
                ready: Some(false),
                missing: vec!["전략 자료"],
            };
        }
        if !truthy(&self.frame["lines"]) {
            return Readiness {
                ready: None,
                missing: vec![],
            };
        }
        let previous = Some(index.unwrap_or(0) - 1);
        let st = self.state(index);
        let mut requirements = vec![
            ("SMA 60", self.line("sma60", index).and_then(finite)),
            ("RSI", finite(&st["rsi14"])),
            ("20봉 고점", finite(&st["don_hi"])),
            ("10봉 저점", finite(&st["don_lo"])),
        ];
        if key == "A" {
            requirements.extend([
                ("SMA 20", self.line("sma20", index).and_then(finite)),
                ("직전 SMA 20", self.line("sma20", previous).and_then(finite)),
                ("직전 SMA 60", self.line("sma60", previous).and_then(finite)),
            ]);
        }
        if key == "B" {
            requirements.push(("직전 RSI", finite(&self.state(previous)["rsi14"])));
        }
        if key == "F" {
            requirements.extend([
                ("SMA 20", self.line("sma20", index).and_then(finite)),
                ("ATR", finite(&st["atr14"]).filter(|x| *x > 0.0)),
                ("거래량 비율", finite(&st["vol_ratio"])),
            ]);
        }
        let missing: Vec<_> = requirements
            .into_iter()
            .filter(|(_, v)| v.is_none())
            .map(|(name, _)| name)
            .collect();
        Readiness {
            ready: Some(missing.is_empty()),
            missing,
        }
    }

    fn matches(&self, ids: &[String], mode: &Value, index: Option<i64>) -> bool {
        !ids.is_empty()
            && if mode == "any" {
                ids.iter().any(|k| self.is_signal(k, index, "entry"))
            } else {
                ids.iter().all(|k| self.is_signal(k, index, "entry"))
            }
    }

    fn held(&self, key: &str, index: i64) -> bool {
        let idx = Some(index);
        let close = self.candle(idx).and_then(|c| finite(&c["close"]));
        let low = finite(&self.state(idx)["don_lo"]);
        if !close.zip(low).is_some_and(|(c, l)| c >= l) {
            return false;
        }
        if key == "A" {
            self.line("sma20", idx)
                .and_then(finite)
                .zip(self.line("sma60", idx).and_then(finite))
                .is_some_and(|(a, b)| a > b)
        } else {
            finite(&self.state(idx)["rsi14"]).is_some_and(|r| r > 30.0)
        }
    }

    fn held_since(&self, key: &str, index: i64) -> bool {
        (index + 1..=self.numeric_index)
            .all(|j| self.held(key, j) && !self.is_signal(key, Some(j), "exit"))
    }

    fn source_exit_evidence(&self, key: &str) -> Vec<Value> {
        let previous = Some(self.numeric_index - 1);
        let mut cross = json!({"id":"sma-cross-down","label":"20봉 평균이 직전 봉에서는 60봉 평균 이상이었다가 현재 봉에서 아래로 교차","operator":"cross_down"});
        if let Some(c) = cross.as_object_mut() {
            optional(c, "observed", self.line("sma20", self.index));
            optional(c, "reference", self.line("sma60", self.index));
            optional(c, "previousObserved", self.line("sma20", previous));
            optional(c, "previousReference", self.line("sma60", previous));
        }
        let mut rsi = json!({"id":"rsi-cross-down-70","label":"RSI가 직전 봉 70 이상에서 현재 봉 70 미만으로 하락","operator":"cross_down","reference":70,"previousReference":70});
        if let Some(r) = rsi.as_object_mut() {
            optional(r, "observed", self.state(self.index).get("rsi14"));
            optional(r, "previousObserved", self.state(previous).get("rsi14"));
        }
        let mut low = json!({"id":"prior-10-low","label":"종가가 현재 봉을 제외한 직전 10봉 저점 아래로 하락","operator":"<","previousObserved":null,"previousReference":null});
        if let Some(l) = low.as_object_mut() {
            optional(
                l,
                "observed",
                self.candle(self.index).and_then(|c| c.get("close")),
            );
            optional(l, "reference", self.state(self.index).get("don_lo"));
        }
        let candidates = match key {
            "A" => vec![cross],
            "B" => vec![rsi],
            "C" => vec![low],
            _ => vec![low, cross],
        };
        let complete = |e: &Value| {
            finite(&e["observed"]).is_some()
                && finite(&e["reference"]).is_some()
                && (e["operator"] != "cross_down"
                    || (finite(&e["previousObserved"]).is_some()
                        && finite(&e["previousReference"]).is_some()))
        };
        let met = |e: &Value| {
            complete(e)
                && js_number(&e["observed"]) < js_number(&e["reference"])
                && (e["operator"] != "cross_down"
                    || js_number(&e["previousObserved"]) >= js_number(&e["previousReference"]))
        };
        let mut evidence = Vec::new();
        for mut e in candidates.iter().filter(|e| met(e)).cloned() {
            let cross_down = e["operator"] == "cross_down";
            e["strategy"] = json!(key);
            e["status"] = json!("met");
            e["met"] = json!(true);
            e["basis"] = self.basis(self.index).cloned().unwrap_or(Value::Null);
            e["previousBasis"] = if cross_down {
                self.basis(previous).cloned().unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            e["source"] = json!("raw-signal");
            evidence.push(e);
        }
        if evidence.is_empty() {
            evidence.push(json!({"strategy":key,"id":"raw-exit","label":format!("{key} 전략의 원천 이탈 신호 · 세부 수치 근거 미확인"),"operator":"source-exit",
                "observed":null,"reference":null,"previousObserved":null,"previousReference":null,
                "status":if candidates.iter().all(complete) {"unverified"} else {"unavailable"},"met":null,
                "basis":self.basis(self.index),"previousBasis":null,"source":"raw-signal"}));
        }
        evidence
    }
}

/// 원본 `evaluateEntryContext`의 전체 JSON 결과를 반환한다.
///
/// 생략된 문맥값에는 원본 기본값을 적용한다. `null`은 생략과 구별한다.
/// `family=low` 및 R/H는 별도 원천 모델이 필요하므로 명시적으로 거절한다.
pub fn evaluate(frame: &Value, context: &Value) -> Result<Value, String> {
    let family = context.get("family").cloned().unwrap_or(json!("legacy"));
    if family == "low" {
        return Err("저점 R/H family는 지원하지 않습니다. legacy로 대체하지 않습니다.".to_owned());
    }
    let cs = frame["candles"].as_array();
    if cs.is_none_or(Vec::is_empty) {
        return Ok(Value::Null);
    }
    let selected = context.get("selected").cloned().unwrap_or(json!(["F"]));
    let selected = selected.as_array().ok_or("selected는 배열이어야 합니다.")?;
    if selected.iter().any(|s| s == "R" || s == "H") {
        return Err("저점 R/H 전략은 legacy EntryModel에서 지원하지 않습니다.".to_owned());
    }
    let mut ids: Vec<String> = Vec::new();
    for k in selected
        .iter()
        .filter_map(Value::as_str)
        .filter(|k| IDS.contains(k))
    {
        if !ids.iter().any(|id| id == k) {
            ids.push(k.to_owned());
        }
    }
    let historical = context.get("historical").is_some_and(truthy);
    let mut index_value = context
        .get("index")
        .cloned()
        .unwrap_or(json!(cs.map_or(0, Vec::len) as i64 - 1));
    if !historical && frame["marketSession"]["state"] == "closed" {
        let found = cs.and_then(|candles| {
            candles
                .iter()
                .position(|c| c.get("time") == frame.get("lastConfirmedTime"))
        });
        index_value = json!(found.map_or(-1, |i| i as i64));
    }
    let index = if index_value.is_null() {
        None
    } else {
        Some(
            index_value
                .as_i64()
                .or_else(|| {
                    index_value
                        .as_f64()
                        .filter(|v| v.is_finite() && v.fract() == 0.0)
                        .map(|v| v as i64)
                })
                .ok_or("index는 정수 또는 null이어야 합니다.")?,
        )
    };
    let numeric_index = index.unwrap_or(0);
    let m = Model {
        frame,
        index,
        numeric_index,
    };
    let basis = m.basis(index);
    let confirmed = frame.get("lastConfirmedTime").is_some_and(|v| !v.is_null())
        && basis == frame.get("lastConfirmedTime")
        && cs.is_some_and(|candles| {
            candles
                .iter()
                .any(|c| c.get("time") == frame.get("lastConfirmedTime"))
        });
    if !context.is_object() {
        return Err("context는 객체여야 합니다.".to_owned());
    }
    let mut timing_input = json!({});
    let Some(t) = timing_input.as_object_mut() else {
        return Err("시각 문맥을 구성하지 못했습니다.".to_owned());
    };
    for key in ["symbol", "quote", "lastError", "now"] {
        optional(t, key, context.get(key));
    }
    t.insert(
        "tf".to_owned(),
        context.get("tf").cloned().unwrap_or(json!("D")),
    );
    t.insert("historical".to_owned(), json!(historical));
    t.insert(
        "enabled".to_owned(),
        context.get("enabled").cloned().unwrap_or(json!(true)),
    );
    t.insert("confirmed".to_owned(), json!(confirmed));
    t.insert(
        "barAsOf".to_owned(),
        frame
            .get("barAsOf")
            .filter(|v| truthy(v))
            .cloned()
            .unwrap_or(Value::Null),
    );
    optional(t, "basis", basis);
    for key in ["source", "fetchedAt", "marketSession", "snapshotEligible"] {
        optional(t, key, frame.get(key));
    }
    let timing = assess(&timing_input);
    let provisional = timing["judgmentMode"] == "live-snapshot";
    let mode = context.get("mode").cloned().unwrap_or(json!("all"));
    let max_atr = context.get("maxAtr").cloned().unwrap_or(json!(0.5));
    let all_known = !ids.is_empty()
        && ids
            .iter()
            .all(|k| m.readiness(k, index).ready != Some(false));
    let matched = all_known && m.matches(&ids, &mode, index);
    let exit = ids.iter().any(|k| m.is_signal(k, index, "exit"));
    let mut anchor = None;
    for i in ((numeric_index - 20).max(0)..=numeric_index).rev() {
        let idx = if i == numeric_index { index } else { Some(i) };
        if ids.iter().any(|k| m.is_signal(k, idx, "exit")) {
            break;
        }
        if m.matches(&ids, &mode, idx) {
            anchor = idx;
            while let Some(a) = anchor {
                if a > 0 && m.matches(&ids, &mode, Some(a - 1)) && numeric_index - a < 20 {
                    anchor = Some(a - 1);
                } else {
                    break;
                }
            }
            break;
        }
    }
    let mut review_anchor = None;
    for i in ((numeric_index - 3).max(0)..numeric_index).rev() {
        if ids.iter().any(|k| m.is_signal(k, Some(i), "exit")) {
            break;
        }
        if !m.matches(&ids, &mode, Some(i)) {
            continue;
        }
        let qualifies = |k: &String| {
            if ["A", "B"].contains(&k.as_str()) {
                m.is_signal(k, Some(i), "entry") && m.held_since(k, i)
            } else {
                m.is_signal(k, index, "entry")
            }
        };
        if ids.iter().any(|k| {
            ["A", "B"].contains(&k.as_str())
                && m.is_signal(k, Some(i), "entry")
                && m.held_since(k, i)
        }) && if mode == "any" {
            ids.iter().any(qualifies)
        } else {
            ids.iter().all(qualifies)
        } {
            review_anchor = Some(i);
            break;
        }
    }
    let new_event = matched
        && ids
            .iter()
            .any(|k| ["A", "B"].contains(&k.as_str()) && m.is_signal(k, index, "entry"));
    let continuation = !exit && all_known && review_anchor.is_some() && !new_event;
    if new_event {
        anchor = index;
    } else if continuation {
        anchor = review_anchor;
    }
    let review_matched = matched || continuation;
    let atr = anchor.and_then(|a| finite(&m.state(Some(a))["atr14"]));
    let price = m.candle(index).and_then(|c| c.get("close"));
    let breakout = anchor.and_then(|a| finite(&m.state(Some(a))["don_hi"]));
    let breakout_reference = ids.iter().any(|k| k == "C" || k == "F") && breakout.is_some();
    let reference = if let Some(a) = anchor {
        let close = m.candle(Some(a)).and_then(|c| c.get("close"));
        if breakout_reference {
            let close = close.map_or(f64::NAN, js_number);
            let breakout = breakout.unwrap_or(f64::NAN);
            Some(number(if close.is_nan() || breakout.is_nan() {
                f64::NAN
            } else {
                close.min(breakout)
            }))
        } else {
            close.cloned()
        }
    } else {
        Some(Value::Null)
    };
    let limit = atr
        .filter(|a| *a > 0.0)
        .zip(reference.as_ref().and_then(finite))
        .map(|(atr, reference)| reference + js_number(&max_atr) * atr);
    let chase = limit
        .zip(price.and_then(finite))
        .is_some_and(|(limit, price)| price > limit);
    let age = anchor.map(|a| numeric_index - a);
    let review_low_exit = anchor.is_some_and(|a| {
        ids.iter()
            .any(|k| ["A", "B"].contains(&k.as_str()) && m.is_signal(k, Some(a), "entry"))
    }) && age.is_some_and(|a| a > 0 && a <= 3)
        && finite(&m.state(index)["don_lo"])
            .is_some_and(|low| price.map_or(f64::NAN, js_number) < low);
    let mut exit_evidence: Vec<Value> = ids
        .iter()
        .filter(|k| m.is_signal(k, index, "exit"))
        .flat_map(|k| m.source_exit_evidence(k))
        .collect();
    if !exit && review_low_exit {
        for k in ids
            .iter()
            .filter(|k| ["A", "B"].contains(&k.as_str()) && m.is_signal(k, anchor, "entry"))
        {
            let mut e = json!({"strategy":k,"id":"prior-10-low","label":"종가가 현재 봉을 제외한 직전 10봉 저점 아래로 내려가 신호 후 검토 중단","operator":"<",
                "reference":m.state(index)["don_lo"],"previousObserved":null,"previousReference":null,"status":"met","met":true,
                "basis":basis,"previousBasis":null,"source":"review-low"});
            if let Some(e) = e.as_object_mut() {
                optional(e, "observed", price);
            }
            exit_evidence.push(e);
        }
    }
    let rows: Vec<Value> = IDS.iter().enumerate().map(|(n, k)| {
        let readiness = m.readiness(k, index);
        let signal = m.signal(k, index);
        let mut recent = None;
        for i in ((numeric_index - 3).max(0)..=numeric_index).rev() {
            let idx = if i == numeric_index { index } else { Some(i) };
            if m.is_signal(k, idx, "exit") { break; }
            if m.is_signal(k, idx, "entry") { recent = idx; break; }
        }
        let phase = if readiness.ready == Some(false) { "unavailable" }
            else if signal == "exit" { "exit" }
            else if signal == "entry" {
                if ["C", "F"].contains(k) && m.is_signal(k, Some(numeric_index - 1), "entry") { "maintained" } else { "new" }
            } else if ["A", "B"].contains(k) && recent.is_some_and(|r| m.held_since(k, r)) { "tracking" } else { "wait" };
        json!({"id":k,"name":NAMES[n],"rule":RULES[n],"signal":signal,"readiness":readiness.json(),"signalAge":recent.map(|r| numeric_index-r),"phase":phase})
    }).collect();
    let setup = if exit || review_low_exit {
        "이탈 신호".to_owned()
    } else if let Some(a) = review_anchor.filter(|_| continuation) {
        format!("A/B 신호 후 검토 · {}/3봉", numeric_index - a)
    } else if matched {
        if provisional {
            "진입 조건 충족 · 잠정"
        } else {
            "진입 조건 충족"
        }
        .to_owned()
    } else {
        "진입 조건 대기".to_owned()
    };
    let (mut code, mut label, mut reason) = (
        "wait".to_owned(),
        "조건 대기".to_owned(),
        "선택한 전략의 진입 신호가 아직 충족되지 않았어요.".to_owned(),
    );
    if !all_known || m.candle(index).is_none() {
        code = "blocked".to_owned();
        label = "자료 부족 · 판단 보류".to_owned();
        reason = if ids.is_empty() {
            "전략을 선택하세요.".to_owned()
        } else {
            let mut missing = Vec::new();
            for k in &ids {
                for name in m.readiness(k, index).missing {
                    if !missing.contains(&name) {
                        missing.push(name);
                    }
                }
            }
            format!(
                "선택 전략 계산에 필요한 자료 부족: {}. 원래 전략의 공통 준비 조건은 유지합니다.",
                if missing.is_empty() {
                    "기준 봉".to_owned()
                } else {
                    missing.join(" · ")
                }
            )
        };
    } else if exit {
        code = "avoid".to_owned();
        label = "진입 보류 · 이탈 신호".to_owned();
        reason = exit_evidence
            .iter()
            .map(|e| {
                let k = e["strategy"].as_str().unwrap_or("");
                if e["id"] == "raw-exit" {
                    format!(
                        "{k} 전략의 원천 이탈 신호가 있어요. 세부 수치 근거는 확인되지 않았어요."
                    )
                } else {
                    format!("{k} 전략: {}했어요.", e["label"].as_str().unwrap_or(""))
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
    } else if review_low_exit {
        code = "avoid".to_owned();
        label = "진입 보류 · 저점 이탈".to_owned();
        reason = format!("{} 신호 후 검토 중 종가가 현재 봉을 제외한 직전 10봉 저점 아래로 내려가 검토를 중단합니다.", exit_evidence.iter().filter_map(|e| e["strategy"].as_str()).collect::<Vec<_>>().join("/"));
    } else if chase {
        code = "chase".to_owned();
        label = "추격 주의 · 진입 보류".to_owned();
        reason = "신호 발생봉 종가에서 설정한 가격 상한을 넘었어요. 현재 가격을 따라 진입하지 않고 새 조건을 기다려요.".to_owned();
    } else if age.is_some_and(|a| a > 3) {
        reason = "이전 신호에서 3봉 넘게 지났어요. 과거 진입 화살표를 지금의 진입 허가로 사용하지 않아요.".to_owned();
    } else if review_matched && limit.is_none() {
        code = "blocked".to_owned();
        label = "판단 보류".to_owned();
        reason = "추격 여부를 확인할 ATR 자료가 부족해요.".to_owned();
    } else if review_matched {
        code = "candidate".to_owned();
        label = "진입 검토".to_owned();
        reason = if continuation {
            "A/B 신호 후 3봉 이내이며 유지 조건과 추격 상한을 통과했습니다."
        } else {
            "선택 조건과 가격 상한을 충족했어요. 실제 주문·체결을 의미하지 않아요."
        }
        .to_owned();
    }
    let setup_decision = json!({"code":code,"label":label,"reason":reason});
    if historical {
        code = "historical".to_owned();
        label = "당시 조건 비교".to_owned();
        reason = "선택한 과거 봉의 결과예요. 현재 진입 안내가 아니에요.".to_owned();
    } else if !truthy(&timing["judgmentReady"]) {
        code = "blocked".to_owned();
        label = "진입 판단 보류".to_owned();
        reason = timing["message"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("판단 자료를 확인하지 못했어요.")
            .to_owned();
    } else if provisional && code == "candidate" {
        code = "wait".to_owned();
        label = "봉 확정 대기".to_owned();
        reason = "봉 마감 기반 전략이에요. 현재 조건은 잠정 충족이며 마감 전에 사라질 수 있어요."
            .to_owned();
    }
    let mut result = json!({"version":"ENTRY-2026-10-06","selected":ids,"mode":mode,"maxAtr":max_atr,"rows":rows,
        "setup":setup,"matched":matched,"continuation":continuation,"reviewMatched":review_matched,"exitEvidence":exit_evidence,
        "setupDecision":setup_decision,"code":code,"label":label,"reason":reason,
        "judgmentMode":timing["judgmentMode"],"modeMessage":timing["message"],"anchorTime":anchor.and_then(|a|m.basis(Some(a))),"signalAge":age,
        "referenceType":if breakout_reference {"breakout"} else {"signal-close"},"chaseLimit":limit.map(number),"chase":chase,"provisional":provisional,
        "combinationNote":if ids.iter().any(|k| k=="C")&&ids.iter().any(|k|k=="F") {Some("F는 C 조건을 포함해요. 두 신호가 켜져도 독립적인 확인 두 번이나 높은 승률을 뜻하지 않아요.")} else {None},
        "index":index_value,"family":family});
    if let Some(r) = result.as_object_mut() {
        optional(r, "basis", basis);
        optional(r, "observationBasis", basis);
        optional(r, "referencePrice", reference.as_ref());
        optional(r, "fetchedAt", frame.get("fetchedAt"));
        optional(r, "source", frame.get("source"));
    }
    let mut sorted = ids;
    sorted.sort();
    let settings_mode = context
        .get("mode")
        .filter(|v| truthy(v))
        .cloned()
        .unwrap_or(json!("all"));
    let settings_atr = context
        .get("maxAtr")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(json!(0.5));
    let settings_id = json!(js_json(&json!([
        family,
        sorted,
        settings_mode,
        settings_atr
    ]))?);
    result["settingsId"] = settings_id.clone();
    // `evaluateEntryFrame`는 판단 사유를 timingReason으로 보존한다.
    // `evaluateEntryContext`는 같은 과거 검색 조건일 때만 원래 식별자를 되붙인다.
    let data_revision = frame
        .get("dataRevision")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(Value::Null);
    let identity = frame.get("decisionIdentity");
    let same_decision = context.get("historical") == Some(&Value::Bool(true))
        && identity.is_some_and(truthy)
        && strict_eq(property(identity, "symbol"), context.get("symbol"))
        && strict_eq(property(identity, "symbol"), frame.get("symbol"))
        && strict_eq(property(identity, "tf"), context.get("tf"))
        && strict_eq(property(identity, "tf"), frame.get("tf"))
        && strict_eq(property(identity, "source"), frame.get("source"))
        && strict_eq(property(identity, "basis"), basis)
        && strict_eq(property(identity, "basis"), frame.get("lastConfirmedTime"))
        && strict_eq(property(identity, "dataRevision"), Some(&data_revision))
        && strict_eq(property(identity, "settingsId"), Some(&settings_id));
    result["timingReason"] = timing["reason"].clone();
    if same_decision {
        if let Some(identity) = identity {
            result["decisionIdentity"] = identity.clone();
        }
    }
    result["dataRevision"] = data_revision;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(signals: &[&str]) -> Value {
        let candles: Vec<_> = signals
            .iter()
            .enumerate()
            .map(|(i, _)| json!({"time":format!("2024-07-{:02}",i+1),"close":100}))
            .collect();
        let state: Vec<_> = signals
            .iter()
            .map(|sig| {
                json!({"sigA":sig,"sigB":"none","sigC":sig,"sigF":sig,
            "rsi14":50,"don_hi":100,"don_lo":90,"atr14":10,"vol_ratio":2})
            })
            .collect();
        let sma20: Vec<_> = candles
            .iter()
            .map(|c| json!({"time":c["time"],"value":99}))
            .collect();
        let sma60: Vec<_> = candles
            .iter()
            .map(|c| json!({"time":c["time"],"value":95}))
            .collect();
        json!({"candles":candles,"state":state,"lines":{"sma20":sma20,"sma60":sma60},"marks":{"A":[],"B":[],"C":[],"F":[]},
            "source":"toss","fetchedAt":"2024-07-04T16:00:00Z","marketSession":{"state":"open"},"snapshotEligible":true})
    }

    fn context() -> Value {
        json!({"symbol":"AAPL","tf":"D","now":1720108800000_i64})
    }

    #[test]
    fn all_rows_and_provisional_setup_are_preserved() {
        let out = evaluate(&frame(&["none", "entry"]), &context()).unwrap();
        assert_eq!(out["rows"].as_array().unwrap().len(), 4);
        assert_eq!(out["setupDecision"]["code"], "candidate");
        assert_eq!(out["code"], "wait");
        assert_eq!(out["anchorTime"], "2024-07-02");
        assert_eq!(out["referencePrice"], 100.0);
        assert_eq!(out["chaseLimit"], 105.0);
        assert_eq!(out["settingsId"], r#"["legacy",["F"],"all",0.5]"#);
    }

    #[test]
    fn closed_unknown_confirmed_index_is_not_replaced() {
        let mut f = frame(&["entry", "entry"]);
        f["marketSession"]["state"] = json!("closed");
        f["lastConfirmedTime"] = json!("2024-06-30");
        let out = evaluate(&f, &context()).unwrap();
        assert_eq!(out["index"], -1);
        assert!(out.get("basis").is_none());
        assert!(out.get("observationBasis").is_none());
        assert_eq!(out["setupDecision"]["code"], "blocked");
        assert_eq!(out["code"], "blocked");
        f["lastConfirmedTime"] = json!("2024-07-01");
        let out = evaluate(&f, &context()).unwrap();
        assert_eq!(out["index"], 0);
        assert_eq!(out["code"], "candidate");
        assert_eq!(out["judgmentMode"], "closed-confirmed");
    }

    #[test]
    fn ab_continuation_and_review_low_exit() {
        let mut f = frame(&["entry", "none", "none"]);
        let mut c = context();
        c["selected"] = json!(["A"]);
        let out = evaluate(&f, &c).unwrap();
        assert_eq!(out["continuation"], true);
        assert_eq!(out["rows"][0]["phase"], "tracking");
        assert_eq!(out["signalAge"], 2);
        f["candles"][2]["close"] = json!(80);
        let out = evaluate(&f, &c).unwrap();
        assert_eq!(out["setupDecision"]["code"], "avoid");
        assert_eq!(out["exitEvidence"][0]["source"], "review-low");
    }

    #[test]
    fn authoritative_exit_keeps_verified_and_unverified_causes() {
        let mut f = frame(&["none", "exit"]);
        f["candles"][1]["close"] = json!(85);
        f["lines"]["sma20"][1]["value"] = json!(94);
        let out = evaluate(&f, &context()).unwrap();
        assert_eq!(out["exitEvidence"].as_array().unwrap().len(), 2);
        assert_eq!(out["exitEvidence"][0]["id"], "prior-10-low");
        assert_eq!(out["exitEvidence"][1]["id"], "sma-cross-down");
        assert_eq!(out["exitEvidence"][1]["previousBasis"], "2024-07-01");
        f["candles"][1]["close"] = json!(100);
        f["lines"]["sma20"][1]["value"] = json!(99);
        let out = evaluate(&f, &context()).unwrap();
        assert_eq!(out["exitEvidence"][0]["status"], "unverified");
        f["lines"] = Value::Null;
        let out = evaluate(&f, &context()).unwrap();
        assert_eq!(out["exitEvidence"][0]["status"], "unavailable");
    }

    #[test]
    fn missing_legacy_lines_unknown_marks_and_history_do_not_recompute() {
        let f = json!({"candles":[{"time":"2024-07-01","close":100}],"state":[{}],"marks":{"F":[{"time":"2024-07-01","side":"mystery"}]}});
        let out = evaluate(&f, &json!({"historical":true,"index":0})).unwrap();
        assert_eq!(out["rows"][3]["signal"], "mystery");
        assert_eq!(out["rows"][3]["readiness"]["ready"], Value::Null);
        assert_eq!(out["code"], "historical");
        assert!(out.get("fetchedAt").is_none());
        assert!(out.get("source").is_none());
        assert_eq!(
            evaluate(&json!({"candles":[]}), &json!({})).unwrap(),
            Value::Null
        );
        assert!(evaluate(&f, &json!({"family":"low"})).is_err());
        assert!(evaluate(&f, &json!({"selected":["R"]})).is_err());
    }

    #[test]
    fn exact_zero_null_defaults_and_combination_settings() {
        let f = frame(&["entry", "none"]);
        let out = evaluate(&f, &json!({"historical":true,"index":0,"selected":["F","C","F","unknown"],"mode":"any","maxAtr":0})).unwrap();
        assert_eq!(out["index"], 0);
        assert_eq!(out["selected"], json!(["F", "C"]));
        assert_eq!(out["chaseLimit"], 100.0);
        assert_eq!(out["settingsId"], r#"["legacy",["C","F"],"any",0]"#);
        assert!(!out["combinationNote"].is_null());
        let out = evaluate(&f, &json!({"historical":true,"index":null,"maxAtr":null})).unwrap();
        assert!(out.get("basis").is_none());
        assert_eq!(out["index"], Value::Null);
        assert_eq!(out["maxAtr"], Value::Null);
        assert_eq!(out["settingsId"], r#"["legacy",["F"],"all",0.5]"#);
    }

    #[test]
    fn readiness_missing_lists_and_positive_source_gate_are_authoritative() {
        let mut f = json!({"candles":[{"time":"2024-07-01","close":100}],"state":[{}],"lines":{},"marks":{"A":[],"B":[],"C":[],"F":[]}});
        let out = evaluate(&f, &json!({"historical":true})).unwrap();
        assert_eq!(
            out["rows"][3]["readiness"]["missing"],
            json!([
                "SMA 60",
                "RSI",
                "20봉 고점",
                "10봉 저점",
                "SMA 20",
                "ATR",
                "거래량 비율"
            ])
        );
        assert_eq!(out["rows"][0]["phase"], "unavailable");
        f["state"][0]["sigF"] = json!("entry");
        let out = evaluate(&f, &json!({"historical":true})).unwrap();
        assert_eq!(out["rows"][3]["readiness"]["ready"], true);
        assert_eq!(
            out["setupDecision"]["reason"],
            "추격 여부를 확인할 ATR 자료가 부족해요."
        );
        let out = evaluate(&f, &json!({"historical":true,"selected":[]})).unwrap();
        assert_eq!(out["setupDecision"]["reason"], "전략을 선택하세요.");
    }

    #[test]
    fn new_ab_event_owns_or_reference_and_continuation_requires_same_bar_origin() {
        let mut f = frame(&["entry", "entry", "entry"]);
        f["state"][0]["sigA"] = json!("none");
        f["state"][1]["sigA"] = json!("none");
        let c = json!({"historical":true,"selected":["A","F"],"mode":"any"});
        let out = evaluate(&f, &c).unwrap();
        assert_eq!(out["anchorTime"], "2024-07-03");
        assert_eq!(out["signalAge"], 0);
        assert_eq!(out["rows"][3]["phase"], "maintained");
        f["state"][0]["sigA"] = json!("entry");
        f["state"][0]["sigF"] = json!("none");
        f["state"][2]["sigA"] = json!("none");
        let out = evaluate(
            &f,
            &json!({"historical":true,"selected":["A","F"],"mode":"all"}),
        )
        .unwrap();
        assert_eq!(out["continuation"], false);
        assert_eq!(out["setupDecision"]["code"], "wait");
    }

    #[test]
    fn maintained_breakouts_expire_and_chase_precedes_age() {
        let mut f = frame(&["entry", "entry", "entry", "entry", "entry"]);
        let c = json!({"historical":true});
        let out = evaluate(&f, &c).unwrap();
        assert_eq!(out["signalAge"], 4);
        assert_eq!(out["setupDecision"]["code"], "wait");
        f["candles"][4]["close"] = json!(106);
        let out = evaluate(&f, &c).unwrap();
        assert_eq!(out["setupDecision"]["code"], "chase");
        let out = evaluate(&f, &json!({"historical":true,"index":2})).unwrap();
        assert_eq!(out["chase"], false);
        assert_eq!(out["setupDecision"]["code"], "candidate");
    }

    #[test]
    fn js_json_numeric_spelling_is_used_inside_settings_string() {
        for (n, expected) in [
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (1e-7, "1e-7"),
            (1e-6, "0.000001"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
        ] {
            assert_eq!(js_json(&json!(n)).unwrap(), expected);
        }
    }

    fn identified() -> (Value, Value) {
        let mut f = frame(&["none", "entry"]);
        f["symbol"] = json!("AAPL");
        f["tf"] = json!("D");
        f["lastConfirmedTime"] = json!("2024-07-02");
        f["dataRevision"] = json!("rev-1");
        f["decisionIdentity"] = json!({
            "symbol":"AAPL","tf":"D","source":"toss","basis":"2024-07-02",
            "dataRevision":"rev-1","settingsId":r#"["legacy",["F"],"all",0.5]"#,
            "note":"검색 당시 값"
        });
        let mut c = context();
        c["historical"] = json!(true);
        (f, c)
    }

    #[test]
    fn timing_reason_and_data_revision_are_always_reported() {
        // 실시간 판정의 사유는 timingReason으로 나가고, 개정이 없는 프레임도 null로 표시한다.
        let out = evaluate(&frame(&["entry"]), &context()).unwrap();
        assert_eq!(out["timingReason"], "live-snapshot");
        assert_eq!(out["dataRevision"], Value::Null);
        assert!(out.get("decisionIdentity").is_none());
        // 과거 기준 비교는 source가 없어도 historical이 최우선이다.
        let mut f = frame(&["entry"]);
        f.as_object_mut().unwrap().remove("source");
        let out = evaluate(&f, &json!({"historical":true})).unwrap();
        assert_eq!(out["timingReason"], "historical");
        // 그 밖의 차단 사유도 같은 필드로 전달된다.
        let mut blocked = frame(&["entry"]);
        blocked.as_object_mut().unwrap().remove("fetchedAt");
        let out = evaluate(&blocked, &context()).unwrap();
        assert_eq!(out["timingReason"], "data-missing");
    }

    #[test]
    fn prior_search_identity_is_restored_only_for_the_same_past_conditions() {
        let (f, c) = identified();
        let out = evaluate(&f, &c).unwrap();
        assert_eq!(out["timingReason"], "historical");
        assert_eq!(out["dataRevision"], "rev-1");
        assert_eq!(out["decisionIdentity"], f["decisionIdentity"]);
        assert_eq!(out["settingsId"], f["decisionIdentity"]["settingsId"]);

        // historical은 truthy가 아니라 JS의 엄격한 true여야 한다.
        for historical in [Value::Null, json!(false), json!("true"), json!(1)] {
            let mut changed = c.clone();
            changed["historical"] = historical.clone();
            let out = evaluate(&f, &changed).unwrap();
            assert!(
                out.get("decisionIdentity").is_none(),
                "historical={historical}"
            );
        }
        // 다른 봉·설정·종목·주기로 다시 계산한 결과에는 원래 식별자를 붙이지 않는다.
        for (key, value) in [
            ("index", json!(0)),
            ("selected", json!(["A"])),
            ("mode", json!("any")),
            ("maxAtr", json!(1)),
            ("symbol", json!("MSFT")),
            ("tf", json!("W")),
        ] {
            let mut changed = c.clone();
            changed[key] = value;
            let out = evaluate(&f, &changed).unwrap();
            assert!(out.get("decisionIdentity").is_none(), "context {key}");
        }
        for (key, value) in [
            ("symbol", json!("MSFT")),
            ("tf", json!("W")),
            ("source", json!("yfinance")),
            ("dataRevision", json!("rev-2")),
            ("lastConfirmedTime", json!("2024-07-01")),
        ] {
            let mut changed = f.clone();
            changed[key] = value;
            let out = evaluate(&changed, &c).unwrap();
            assert!(out.get("decisionIdentity").is_none(), "frame {key}");
        }
        // 식별자 자체의 기준일·설정·개정이 다르면 원래 검색 판정이 아니다.
        for (key, value) in [
            ("basis", json!("2024-07-01")),
            ("settingsId", json!(r#"["legacy",["F"],"any",0.5]"#)),
            ("dataRevision", json!("rev-2")),
            ("source", json!("yfinance")),
        ] {
            let mut changed = f.clone();
            changed["decisionIdentity"][key] = value;
            let out = evaluate(&changed, &c).unwrap();
            assert!(out.get("decisionIdentity").is_none(), "identity {key}");
        }
        for identity in [Value::Null, json!(false), json!("identity")] {
            let mut changed = f.clone();
            changed["decisionIdentity"] = identity;
            let out = evaluate(&changed, &c).unwrap();
            assert!(out.get("decisionIdentity").is_none());
        }
        let mut changed = f.clone();
        changed.as_object_mut().unwrap().remove("decisionIdentity");
        assert!(evaluate(&changed, &c)
            .unwrap()
            .get("decisionIdentity")
            .is_none());
        let mut changed = f.clone();
        changed.as_object_mut().unwrap().remove("lastConfirmedTime");
        assert!(evaluate(&changed, &c)
            .unwrap()
            .get("decisionIdentity")
            .is_none());
    }

    #[test]
    fn identity_uses_null_revision_and_js_strict_number_equality() {
        let (mut f, c) = identified();
        f["dataRevision"] = Value::Null;
        f["decisionIdentity"]["dataRevision"] = Value::Null;
        assert_eq!(
            evaluate(&f, &c).unwrap()["decisionIdentity"],
            f["decisionIdentity"]
        );
        // 누락(undefined)은 null과 같지 않다.
        f["decisionIdentity"]
            .as_object_mut()
            .unwrap()
            .remove("dataRevision");
        assert!(evaluate(&f, &c).unwrap().get("decisionIdentity").is_none());

        // JS는 5와 5.0을 같은 수로 보지만 serde_json은 다른 표기로 둔다.
        let (mut f, mut c) = identified();
        f["symbol"] = json!(5.0);
        f["tf"] = json!(7.0);
        f["decisionIdentity"]["symbol"] = json!(5);
        f["decisionIdentity"]["tf"] = json!(7);
        c["symbol"] = json!(5.0);
        c["tf"] = json!(7.0);
        assert_eq!(
            evaluate(&f, &c).unwrap()["decisionIdentity"],
            f["decisionIdentity"]
        );
        // 숫자와 문자열, null과 누락은 엄격 비교에서 다르다.
        f["decisionIdentity"]["symbol"] = json!("5");
        assert!(evaluate(&f, &c).unwrap().get("decisionIdentity").is_none());
        f["decisionIdentity"]["symbol"] = json!(5);
        f["decisionIdentity"]["tf"] = Value::Null;
        assert!(evaluate(&f, &c).unwrap().get("decisionIdentity").is_none());
    }
}
