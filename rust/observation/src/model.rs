//! 관찰 판정 결과와 `JSON.stringify` 호환 출력.
//!
//! 근거 행의 키 순서는 원본 객체 리터럴의 삽입 순서를 그대로 따른다.
//! `JSON.stringify`는 `undefined` 값 프로퍼티를 빼므로, `st.time`이 없는 경우
//! `barTime`/`observationAsOf`/`basisTime` 키도 빠진다.

use crate::js::json_text;
use serde_json::{Map, Value};

/// `st ? st.time : null`의 세 상태.
#[derive(Clone, Debug, PartialEq)]
pub enum ObsTime {
    /// `st`는 있지만 `time` 프로퍼티가 없다(JavaScript `undefined`).
    Undefined,
    Null,
    Value(Value),
}

impl ObsTime {
    pub fn from_state(state: Option<&Value>) -> Self {
        if !crate::js::truthy(state) {
            return Self::Null;
        }
        match crate::js::field(state, "time") {
            Some(value) => Self::Value(value.clone()),
            None => Self::Undefined,
        }
    }

    pub fn as_value(&self) -> Option<&Value> {
        match self {
            Self::Value(value) => Some(value),
            Self::Null => Some(&Value::Null),
            Self::Undefined => None,
        }
    }
}

/// 근거 행의 키 순서. 원본 생성 경로마다 다르다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceShape {
    /// `comp`/`within`/`fact`와 대부분의 객체 리터럴:
    /// `id, role, label, observedRaw, referenceRaw, operator, result, unit, basisTime, sourceField, missingReason`
    LiteralRoleFirst,
    /// 거래량 보조의 else 리터럴: `role`이 마지막이다.
    LiteralRoleLast,
    /// `push()` 도우미: 기본 키 다음에 `id, label, observedRaw, referenceRaw`.
    DefaultsFirst,
}

#[derive(Clone, Debug)]
pub struct Evidence {
    pub id: &'static str,
    pub role: &'static str,
    pub label: String,
    pub observed: Value,
    pub reference: Value,
    pub operator: Option<&'static str>,
    pub result: &'static str,
    pub unit: &'static str,
    pub basis_time: ObsTime,
    pub source_field: &'static str,
    pub missing_reason: Option<&'static str>,
    pub shape: EvidenceShape,
}

#[derive(Clone, Debug)]
pub struct MatchedRule {
    pub id: &'static str,
    pub operator: &'static str,
    pub condition_ids: Vec<&'static str>,
}

#[derive(Clone, Debug)]
pub struct ObsModel {
    pub symbol: Value,
    pub timeframe: Value,
    pub source_version: Value,
    pub rule_version: &'static str,
    pub bar_time: ObsTime,
    pub observation_as_of: ObsTime,
    pub confirmed: bool,
    pub status_id: &'static str,
    pub label: String,
    pub reason: String,
    pub next: String,
    pub matched_rule: MatchedRule,
    pub evidence: Vec<Evidence>,
}

impl ObsModel {
    /// `JSON.stringify(model)`과 같은 키 순서의 객체.
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("symbol".to_owned(), self.symbol.clone());
        map.insert("timeframe".to_owned(), self.timeframe.clone());
        map.insert("sourceVersion".to_owned(), self.source_version.clone());
        map.insert(
            "ruleVersion".to_owned(),
            Value::String(self.rule_version.to_owned()),
        );
        insert_time(&mut map, "barTime", &self.bar_time);
        insert_time(&mut map, "observationAsOf", &self.observation_as_of);
        map.insert("confirmed".to_owned(), Value::Bool(self.confirmed));
        map.insert(
            "statusId".to_owned(),
            Value::String(self.status_id.to_owned()),
        );
        map.insert("label".to_owned(), Value::String(self.label.clone()));
        map.insert("reason".to_owned(), Value::String(self.reason.clone()));
        map.insert("next".to_owned(), Value::String(self.next.clone()));
        map.insert("matchedRule".to_owned(), self.matched_rule.to_value());
        map.insert(
            "evidence".to_owned(),
            Value::Array(self.evidence.iter().map(Evidence::to_value).collect()),
        );
        Value::Object(map)
    }

    /// 원본과 같은 텍스트(키 순서·숫자 표기·`undefined` 키 제외).
    pub fn to_js_json(&self) -> String {
        json_text(&self.to_value())
    }
}

impl MatchedRule {
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("id".to_owned(), Value::String(self.id.to_owned()));
        map.insert(
            "operator".to_owned(),
            Value::String(self.operator.to_owned()),
        );
        map.insert(
            "conditionIds".to_owned(),
            Value::Array(
                self.condition_ids
                    .iter()
                    .map(|id| Value::String((*id).to_owned()))
                    .collect(),
            ),
        );
        Value::Object(map)
    }
}

impl Evidence {
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        match self.shape {
            EvidenceShape::DefaultsFirst => {
                insert_defaults(&mut map, self);
                map.insert("id".to_owned(), Value::String(self.id.to_owned()));
                map.insert("label".to_owned(), Value::String(self.label.clone()));
                map.insert("observedRaw".to_owned(), self.observed.clone());
                map.insert("referenceRaw".to_owned(), self.reference.clone());
            }
            EvidenceShape::LiteralRoleFirst => {
                map.insert("id".to_owned(), Value::String(self.id.to_owned()));
                map.insert("role".to_owned(), Value::String(self.role.to_owned()));
                map.insert("label".to_owned(), Value::String(self.label.clone()));
                map.insert("observedRaw".to_owned(), self.observed.clone());
                map.insert("referenceRaw".to_owned(), self.reference.clone());
                insert_operator(&mut map, self.operator);
                map.insert("result".to_owned(), Value::String(self.result.to_owned()));
                map.insert("unit".to_owned(), Value::String(self.unit.to_owned()));
                insert_time(&mut map, "basisTime", &self.basis_time);
                map.insert(
                    "sourceField".to_owned(),
                    Value::String(self.source_field.to_owned()),
                );
                insert_missing(&mut map, self.missing_reason);
            }
            EvidenceShape::LiteralRoleLast => {
                map.insert("id".to_owned(), Value::String(self.id.to_owned()));
                map.insert("label".to_owned(), Value::String(self.label.clone()));
                map.insert("observedRaw".to_owned(), self.observed.clone());
                map.insert("referenceRaw".to_owned(), self.reference.clone());
                insert_operator(&mut map, self.operator);
                map.insert("result".to_owned(), Value::String(self.result.to_owned()));
                map.insert("unit".to_owned(), Value::String(self.unit.to_owned()));
                insert_time(&mut map, "basisTime", &self.basis_time);
                map.insert(
                    "sourceField".to_owned(),
                    Value::String(self.source_field.to_owned()),
                );
                insert_missing(&mut map, self.missing_reason);
                map.insert("role".to_owned(), Value::String(self.role.to_owned()));
            }
        }
        Value::Object(map)
    }
}

fn insert_defaults(map: &mut Map<String, Value>, evidence: &Evidence) {
    map.insert("role".to_owned(), Value::String(evidence.role.to_owned()));
    insert_operator(map, evidence.operator);
    map.insert(
        "result".to_owned(),
        Value::String(evidence.result.to_owned()),
    );
    map.insert("unit".to_owned(), Value::String(evidence.unit.to_owned()));
    insert_time(map, "basisTime", &evidence.basis_time);
    map.insert(
        "sourceField".to_owned(),
        Value::String(evidence.source_field.to_owned()),
    );
    insert_missing(map, evidence.missing_reason);
}

fn insert_operator(map: &mut Map<String, Value>, operator: Option<&'static str>) {
    match operator {
        Some(operator) => {
            map.insert("operator".to_owned(), Value::String(operator.to_owned()));
        }
        None => {
            map.insert("operator".to_owned(), Value::Null);
        }
    }
}

fn insert_missing(map: &mut Map<String, Value>, missing: Option<&'static str>) {
    match missing {
        Some(reason) => {
            map.insert("missingReason".to_owned(), Value::String(reason.to_owned()));
        }
        None => {
            map.insert("missingReason".to_owned(), Value::Null);
        }
    }
}

fn insert_time(map: &mut Map<String, Value>, key: &str, time: &ObsTime) {
    match time {
        ObsTime::Undefined => {}
        ObsTime::Null => {
            map.insert(key.to_owned(), Value::Null);
        }
        ObsTime::Value(value) => {
            map.insert(key.to_owned(), value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(shape: EvidenceShape) -> Evidence {
        Evidence {
            id: "x",
            role: "context",
            label: "라벨".to_owned(),
            observed: json!(1),
            reference: Value::Null,
            operator: None,
            result: "unknown",
            unit: "price",
            basis_time: ObsTime::Undefined,
            source_field: "close",
            missing_reason: None,
            shape,
        }
    }

    #[test]
    fn key_orders_follow_original_literals() {
        assert_eq!(
            json_text(&row(EvidenceShape::LiteralRoleFirst).to_value()),
            "{\"id\":\"x\",\"role\":\"context\",\"label\":\"라벨\",\"observedRaw\":1,\"referenceRaw\":null,\"operator\":null,\"result\":\"unknown\",\"unit\":\"price\",\"sourceField\":\"close\",\"missingReason\":null}"
        );
        assert_eq!(
            json_text(&row(EvidenceShape::LiteralRoleLast).to_value()),
            "{\"id\":\"x\",\"label\":\"라벨\",\"observedRaw\":1,\"referenceRaw\":null,\"operator\":null,\"result\":\"unknown\",\"unit\":\"price\",\"sourceField\":\"close\",\"missingReason\":null,\"role\":\"context\"}"
        );
        assert_eq!(
            json_text(&row(EvidenceShape::DefaultsFirst).to_value()),
            "{\"role\":\"context\",\"operator\":null,\"result\":\"unknown\",\"unit\":\"price\",\"sourceField\":\"close\",\"missingReason\":null,\"id\":\"x\",\"label\":\"라벨\",\"observedRaw\":1,\"referenceRaw\":null}"
        );
    }

    #[test]
    fn undefined_time_keys_are_omitted() {
        let model = ObsModel {
            symbol: json!(""),
            timeframe: json!("D"),
            source_version: json!(""),
            rule_version: "OBS-2026-09-07",
            bar_time: ObsTime::Undefined,
            observation_as_of: ObsTime::Undefined,
            confirmed: false,
            status_id: "unknown",
            label: "확인 불가".to_owned(),
            reason: "이유".to_owned(),
            next: "다음".to_owned(),
            matched_rule: MatchedRule {
                id: "unknown",
                operator: "FALLBACK",
                condition_ids: vec![],
            },
            evidence: vec![],
        };
        let text = model.to_js_json();
        assert!(!text.contains("barTime"));
        assert!(!text.contains("observationAsOf"));
        assert!(text.contains("\"ruleVersion\":\"OBS-2026-09-07\""));
    }
}
