//! 패널 표시 모델: 검증된 계산기 출력(`chart-entry-core`, `chart-observation-core`)을
//! 화면 슬롯 문자열로 배치한다. 계산은 새로 하지 않는다.
//!
//! 원본 대응
//! - 진입 패널: `results/dashboard/entry-panel.js::renderEntryPanel`이
//!   `chart-entry-core::contract`(= `evaluateEntryContext`) 출력의 label·reason·setup·
//!   chaseLimit·signalAge·basis를 표시하던 구조를 옮겼다. 단계 1은 한 줄 조합을
//!   원본 문구 그대로 하되, 기준 봉은 `entryBasis` 슬롯에 원본 값 문자열을 그대로 둔다.
//! - 근거 카드: 원본 `chart-first.html::buildCards`/`evidenceCard`/`cardOne`은
//!   `ObsModel.evidence`를 그대로 카드로 만든다. 여기서도 관찰 모델의 evidence를
//!   그대로 쓰고, 표시 문자열 조합만 [`crate::fmt`]에 둔다.
//! - 상태 줄: 원본 "현재 상태 요약"의 statusLine/reasonLine/nextLine 대신
//!   검증된 관찰 모델의 label/reason/next를 그대로 둔다(원본은 다른 조합).
//!
//! 새 계산을 만들지 않는다. `produce` 출력 프레임은 고정 자료에서 오고, 진입·관찰
//! 결과는 검증된 crate 호출 결과다.

use std::collections::BTreeMap;

use chart_observation_core::{observe_model, Evidence, ObsModel};
use serde_json::{json, Value};

use crate::fmt;
use crate::stage2::{build_stage2_with_low, Stage2};

/// 고정 자료 스키마 이름. `verification/fixture-data.json` 머리에 기록된다.
pub const FIXTURE_SCHEMA: &str = "chart-ui/fixture@1";
/// 고정 자료가 제공하는 주기. 화면은 이 밖의 주기를 "자료 없음"으로 다룬다.
pub const AVAILABLE_PERIODS: [&str; 2] = ["D", "W"];

/// 진입·관찰 패널을 표시하는 주기. 검증된 진입 계약(`chart-entry-core::contract`)이
/// legacy 일봉만 받으므로 일봉만 패널을 계산한다. 다른 주기는 다른 주기로 대신
/// 판단하지 않고 "미이식" 상태를 표시한다.
pub fn supports_entry_panels(tf: &str) -> bool {
    tf == "D"
}

/// 화면이 쓰는 주기 표기(`tfWord`).
pub fn timeframe_word(tf: &str) -> &'static str {
    match tf {
        "W" => "주봉",
        "M" => "월봉",
        "D" => "일봉",
        "H" => "4시간봉",
        "H1" => "1시간봉",
        "H2" => "2시간봉",
        "H4" => "4시간봉",
        "M5" => "5분봉",
        "M15" => "15분봉",
        "M30" => "30분봉",
        _ => "알 수 없는 주기",
    }
}

/// `chart-first.html::paintBasis`가 쓰는 자료 출처 표기 가운데 이 단계에 해당하는 값.
pub const SOURCE_LABEL: &str = "내장";

/// 화면 진입 패널 슬롯. 원본 id를 그대로 쓴다.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryView {
    pub code: String,
    pub title: String,
    pub reason: String,
    pub setup: String,
    pub basis: String,
    pub risk: String,
    pub data_status: String,
    pub data_details: String,
    pub verdict_label: String,
    pub verdict_reason: String,
}

/// 근거 카드 하나. 원본 `evidenceCard`의 필드와 같다.
#[derive(Clone, Debug, PartialEq)]
pub struct CardView {
    pub id: String,
    pub title: String,
    pub role: String,
    pub badge: String,
    pub badge_class: String,
    pub one: String,
    pub rows: Vec<(String, String)>,
    pub source_field: String,
}

/// 관찰 요약. 검증된 `ObsModel`의 label·reason·next.
#[derive(Clone, Debug, PartialEq)]
pub struct ObsView {
    pub label: String,
    pub reason: String,
    pub next: String,
    pub meta: String,
    pub status_id: String,
    pub confirmed: bool,
    pub as_of: String,
}

/// 한 (종목·주기·전략) 조합의 패널 상태.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelState {
    pub symbol: String,
    pub name: String,
    pub tf: String,
    pub strategy: String,
    pub sym_title: String,
    pub basis_line: String,
    pub entry: EntryView,
    pub cards_head: String,
    pub cards: Vec<CardView>,
    pub obs: ObsView,
    /// 2단계 패널(지표·매물대·저점 구조·종합판단). 일봉에서만 만든다.
    pub stage2: Option<Stage2>,
    pub status_line: String,
    pub reason_line: String,
    pub next_line: String,
}

impl PanelState {
    /// DOM id → 표시 문자열. 헤드리스 검증은 이 목록과 DOM의 `textContent`를
    /// 허용오차 없이 비교한다.
    pub fn slots(&self) -> Vec<(String, String)> {
        let mut slots: Vec<(String, String)> = vec![
            ("symTitle".to_owned(), self.sym_title.clone()),
            ("basisLine".to_owned(), self.basis_line.clone()),
            ("entryTitle".to_owned(), self.entry.title.clone()),
            ("entryReason".to_owned(), self.entry.reason.clone()),
            ("entrySetup".to_owned(), self.entry.setup.clone()),
            ("entryBasis".to_owned(), self.entry.basis.clone()),
            ("entryRisk".to_owned(), self.entry.risk.clone()),
            ("entryDataStatus".to_owned(), self.entry.data_status.clone()),
            ("entryDataDetails".to_owned(), self.entry.data_details.clone()),
            ("verdictLabel".to_owned(), self.entry.verdict_label.clone()),
            ("verdictReason".to_owned(), self.entry.verdict_reason.clone()),
            ("cardsHead".to_owned(), self.cards_head.clone()),
            ("obsMeta".to_owned(), self.obs.meta.clone()),
            ("obsT".to_owned(), self.obs.label.clone()),
            ("obsR".to_owned(), self.obs.reason.clone()),
            ("obsN".to_owned(), self.obs.next.clone()),
            ("statusLine".to_owned(), self.status_line.clone()),
            ("reasonLine".to_owned(), self.reason_line.clone()),
            ("nextLine".to_owned(), self.next_line.clone()),
        ];
        // 2단계 슬롯이 같은 id를 덮어쓴다(예: verdictLabel). id는 한 번만 남긴다.
        if let Some(stage2) = &self.stage2 {
            for (id, text) in &stage2.slots {
                match slots.iter_mut().find(|(slot_id, _)| slot_id == id) {
                    Some((_, slot_text)) => *slot_text = text.clone(),
                    None => slots.push((id.clone(), text.clone())),
                }
            }
        }
        slots
    }

    /// 헤드리스 비교용 JSON(카드 목록 포함).
    pub fn to_json(&self) -> Value {
        json!({
            "schema": FIXTURE_SCHEMA,
            "symbol": self.symbol,
            "name": self.name,
            "tf": self.tf,
            "strategy": self.strategy,
            "slots": self.slots().into_iter().map(|(id, text)| json!({"id": id, "text": text})).collect::<Vec<_>>(),
            "cardsHead": self.cards_head,
            "stage2": self.stage2.as_ref().map(|stage2| stage2.to_json()),
            "cards": self.cards.iter().map(|card| json!({
                "id": card.id,
                "title": card.title,
                "role": card.role,
                "badge": card.badge,
                "badgeClass": card.badge_class,
                "one": card.one,
                "rows": card.rows.iter().map(|(key, value)| json!([key, value])).collect::<Vec<_>>(),
                "sourceField": card.source_field,
            })).collect::<Vec<_>>(),
        })
    }
}

/// 고정 자료. `verification/fixture-data.json`을 파싱만 한다.
#[derive(Clone, Debug)]
pub struct Fixture {
    value: Value,
}

impl Fixture {
    pub fn parse(text: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(text).map_err(|error| format!("고정 자료 JSON 오류: {error}"))?;
        if value.get("schema").and_then(Value::as_str) != Some(FIXTURE_SCHEMA) {
            return Err(format!("고정 자료 스키마가 {FIXTURE_SCHEMA}가 아닙니다."));
        }
        Ok(Self { value })
    }

    pub fn now(&self) -> i64 {
        self.value.get("now").and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn fetched_at(&self) -> String {
        self.value
            .get("fetchedAt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    }

    fn symbols(&self) -> impl Iterator<Item = &Value> {
        self.value
            .get("symbols")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    }

    /// 화면의 종목 선택지. (symbol, name, 사용 가능 주기)
    pub fn symbol_list(&self) -> Vec<(String, String, Vec<String>)> {
        self.symbols()
            .filter_map(|value| {
                let symbol = value.get("symbol")?.as_str()?.to_owned();
                let name = value.get("name").and_then(Value::as_str).unwrap_or(&symbol).to_owned();
                let mut periods: Vec<String> = value
                    .get("timeframes")
                    .and_then(Value::as_object)
                    .map(|map| map.keys().cloned().collect())
                    .unwrap_or_default();
                periods.sort();
                Some((symbol, name, periods))
            })
            .collect()
    }

    pub fn symbol_name(&self, symbol: &str) -> String {
        self.symbols()
            .find(|value| value.get("symbol").and_then(Value::as_str) == Some(symbol))
            .and_then(|value| value.get("name").and_then(Value::as_str))
            .unwrap_or(symbol)
            .to_owned()
    }

    /// 네이티브 생성기가 고정한 `chart-low-entry` 패널 출력(일봉 전용).
    pub fn low_entry(&self, symbol: &str) -> Option<&Value> {
        self.symbols()
            .find(|value| value.get("symbol").and_then(Value::as_str) == Some(symbol))?
            .get("lowEntry")
    }

    /// 주기별 프레임. 없으면 `None`(다른 주기로 대신하지 않는다).
    pub fn frame(&self, symbol: &str, tf: &str) -> Option<&Value> {
        self.symbols()
            .find(|value| value.get("symbol").and_then(Value::as_str) == Some(symbol))?
            .get("timeframes")?
            .get(tf)
    }
}

/// 고정 자료의 한 조합에서 패널 상태를 만든다. 해당 주기 자료가 없으면 `None`.
pub fn build_panel(
    fixture: &Fixture,
    symbol: &str,
    tf: &str,
    strategy: &str,
    indicator_kind: &str,
) -> Result<Option<PanelState>, String> {
    let Some(frame) = fixture.frame(symbol, tf) else {
        return Ok(None);
    };
    build_panel_frame(
        frame,
        &fixture.symbol_name(symbol),
        symbol,
        tf,
        strategy,
        indicator_kind,
        fixture.now(),
        fixture.low_entry(symbol),
    )
}

/// 서버 조회 프레임(`/api/lookup` 등)에서 패널을 만든다. 계산은 고정 자료와 같은
/// 검증된 crate를 그대로 쓰고, 저점 자료가 없으면 저점 슬롯만 "대기"가 된다.
#[allow(clippy::too_many_arguments)]
pub fn build_panel_frame(
    frame: &Value,
    name: &str,
    symbol: &str,
    tf: &str,
    strategy: &str,
    indicator_kind: &str,
    now: i64,
    low_entry: Option<&Value>,
) -> Result<Option<PanelState>, String> {
    if !supports_entry_panels(tf) {
        return Ok(None);
    }
    let candles = frame
        .get("candles")
        .and_then(Value::as_array)
        .ok_or("프레임에 candles가 없습니다.")?;
    if candles.is_empty() {
        return Ok(None);
    }
    let index = candles.len() - 1;

    // 진입 판정: 검증된 `chart-entry-core` 계약 호출. 새 계산 없음.
    let context = json!({
        "symbol": symbol,
        "tf": tf,
        "selected": [strategy],
        "mode": "all",
        "maxAtr": 0.5,
        "historical": false,
        "enabled": true,
        "now": now,
    });
    let contract = chart_entry_core::contract(frame, &context)?;
    if contract.is_null() {
        return Ok(None);
    }

    // 관찰 판정: 원본 `currentObs`의 state 조립(`Object.assign` 순서)과 같은 입력.
    let state = observation_state(frame, index);
    let confirmed = frame.get("confirmed").and_then(Value::as_bool).unwrap_or(false);
    let model = observe_model(&json!({
        "st": state,
        "ctx": {
            "symbol": symbol,
            "timeframe": tf,
            "sourceVersion": chart_observation_core::source_version(false),
            "confirmed": confirmed,
            "format": "chart",
        },
    }))?;

    let entry = entry_view(symbol, tf, &contract, name, frame, candles);
    let obs = obs_view(tf, &model, confirmed);
    let stage2 = build_stage2_with_low(frame, symbol, &contract, indicator_kind, strategy, low_entry);
    let cards_head = format!("{} — 판단 근거", model.label);
    let cards: Vec<CardView> = model.evidence.iter().map(|evidence| card_view(symbol, evidence)).collect();

    let close = candles[index].get("close");
    let sym_title = format!("{} · {} · {}", name, symbol, fmt::price(symbol, close));
    let basis_line = format!(
        "시장 자료 {} · {} · {}",
        fmt::time(candles[index].get("time")),
        timeframe_word(tf),
        SOURCE_LABEL
    );

    Ok(Some(PanelState {
        symbol: symbol.to_owned(),
        name: name.to_owned(),
        tf: tf.to_owned(),
        strategy: strategy.to_owned(),
        sym_title,
        basis_line,
        entry,
        cards_head,
        cards,
        obs: obs.clone(),
        stage2: Some(stage2),
        status_line: obs.label.clone(),
        reason_line: obs.reason.clone(),
        next_line: obs.next.clone(),
    }))
}

/// 원본 `buildObservationSeries`의 `Object.assign` 순서.
fn observation_state(frame: &Value, index: usize) -> Value {
    let candles = frame.get("candles").and_then(Value::as_array);
    let states = frame.get("state").and_then(Value::as_array);
    let time = candles
        .and_then(|list| list.get(index))
        .and_then(|candle| candle.get("time"))
        .cloned()
        .unwrap_or(Value::Null);
    let mut state = states
        .and_then(|list| list.get(index))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let candle = candles.and_then(|list| list.get(index)).cloned().unwrap_or(Value::Null);
    state.insert("close".to_owned(), candle.get("close").cloned().unwrap_or(Value::Null));
    state.insert("volume".to_owned(), candle.get("volume").cloned().unwrap_or(Value::Null));
    state.insert("time".to_owned(), time.clone());
    for (key, line) in [("sma20", "sma20"), ("sma60", "sma60")] {
        let value = line_value(frame, line, &time);
        state.insert(key.to_owned(), value);
    }
    Value::Object(state)
}

/// 복기(검색 기준 봉) 관찰 슬롯 — 원본 `currentObs()`와 같은 state·context를 쓴다.
pub fn observation_slots(frame: &Value, symbol: &str, tf: &str) -> Option<(String, String, String)> {
    let candles = frame.get("candles").and_then(Value::as_array)?;
    if candles.is_empty() {
        return None;
    }
    let state = observation_state(frame, candles.len() - 1);
    let confirmed = frame.get("confirmed").and_then(Value::as_bool).unwrap_or(true);
    let model = observe_model(&json!({
        "st": state,
        "ctx": {
            "symbol": symbol,
            "timeframe": tf,
            "sourceVersion": chart_observation_core::source_version(false),
            "confirmed": confirmed,
            "format": "chart",
        },
    }))
    .ok()?;
    Some((model.label.clone(), model.reason.clone(), model.next.clone()))
}

fn line_value(frame: &Value, line: &str, time: &Value) -> Value {
    let Some(points) = frame.get("lines").and_then(|lines| lines.get(line)).and_then(Value::as_array) else {
        return Value::Null;
    };
    points
        .iter()
        .find(|point| point.get("time") == Some(time))
        .and_then(|point| point.get("value"))
        .cloned()
        .unwrap_or(Value::Null)
}

fn entry_view(symbol: &str, tf: &str, contract: &Value, name: &str, frame: &Value, candles: &[Value]) -> EntryView {
    let _ = (name, frame);
    let text = |key: &str| contract.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
    let code = text("code");
    let label = text("label");
    let reason = text("reason");
    let setup = text("setup");
    let basis = match contract.get("basis") {
        Some(Value::String(value)) => value.clone(),
        Some(Value::Null) | None => "—".to_owned(),
        Some(other) => other.to_string(),
    };
    let provisional = contract.get("provisional").and_then(Value::as_bool).unwrap_or(false);
    let data_status = if code == "blocked" {
        "자료 확인 필요"
    } else if provisional {
        "진행봉 · 잠정"
    } else {
        "확정봉 기준"
    };
    let data_details = text("modeMessage");
    let risk = match (contract.get("chaseLimit"), contract.get("signalAge")) {
        (Some(chase), Some(age)) if !chase.is_null() => {
            let age_text = age
                .as_i64()
                .map(|value| value.to_string())
                .or_else(|| age.as_f64().map(|value| format!("{value:.0}")))
                .unwrap_or_else(|| "-".to_owned());
            format!(
                "추격 주의선 {} · 신호 {}봉 경과",
                fmt::price(symbol, Some(chase)),
                age_text
            )
        }
        (Some(chase), _) if !chase.is_null() => {
            format!("추격 주의선 {}", fmt::price(symbol, Some(chase)))
        }
        _ => "추격 주의선 — 조건 대기".to_owned(),
    };
    let _ = (tf, candles);
    EntryView {
        code: code.clone(),
        title: label.clone(),
        reason: reason.clone(),
        setup,
        basis,
        risk,
        data_status: data_status.to_owned(),
        data_details,
        verdict_label: label,
        verdict_reason: reason,
    }
}

fn obs_view(tf: &str, model: &ObsModel, confirmed: bool) -> ObsView {
    let as_of = fmt::time(model.observation_as_of.as_value());
    let mut meta = format!("{} · {} 기준", timeframe_word(tf), as_of);
    if !confirmed {
        meta.push_str(" (현재 봉 잠정 판단)");
    }
    ObsView {
        label: model.label.clone(),
        reason: model.reason.clone(),
        next: model.next.clone(),
        meta,
        status_id: model.status_id.to_owned(),
        confirmed,
        as_of,
    }
}

fn card_view(symbol: &str, evidence: &Evidence) -> CardView {
    let badge = if evidence.role == "decisive" {
        match evidence.result {
            "pass" => "충족",
            "fail" => "미충족",
            _ => "확인 불가",
        }
    } else if evidence.result == "unknown" {
        "확인 불가"
    } else {
        "맥락"
    };
    let badge_class = if evidence.role == "decisive" {
        match evidence.result {
            "pass" => "st-pass",
            "fail" => "st-fail",
            _ => "st-unknown",
        }
    } else {
        "st-unknown"
    };
    let observed = Some(&evidence.observed);
    let reference = Some(&evidence.reference);
    let one = fmt::card_one(
        symbol,
        &evidence.label,
        observed,
        reference,
        evidence.unit,
        evidence.operator,
        evidence.missing_reason,
    );
    let mut rows = vec![
        ("관측값".to_owned(), fmt::evidence_value(symbol, observed, evidence.unit)),
        (
            "기준값".to_owned(),
            if evidence.reference.is_null() {
                "—".to_owned()
            } else {
                fmt::evidence_value(symbol, reference, evidence.unit)
            },
        ),
        ("연산".to_owned(), fmt::operator_word(evidence.operator).to_owned()),
        ("결과".to_owned(), fmt::result_word(evidence.result).to_owned()),
        ("기준봉".to_owned(), fmt::time(evidence.basis_time.as_value())),
        (
            "역할".to_owned(),
            if evidence.role == "decisive" { "판정 근거" } else { "추가 맥락" }.to_owned(),
        ),
    ];
    if let Some(reason) = evidence.missing_reason {
        rows.push(("참고".to_owned(), reason.to_owned()));
    }
    CardView {
        id: evidence.id.to_owned(),
        title: evidence.label.clone(),
        role: evidence.role.to_owned(),
        badge: badge.to_owned(),
        badge_class: badge_class.to_owned(),
        one,
        rows,
        source_field: evidence.source_field.to_owned(),
    }
}

/// 자료 없음 상태의 슬롯 문자열. 원본 `renderEntryPanel`의 자료 없음 분기와
/// "현재 상태 요약"의 문구를 쓴다(다른 주기로 대신 판단하지 않는다는 원칙 포함).
pub fn unavailable_slots(symbol: &str, name: &str, tf: &str, strategy: &str) -> Vec<(String, String)> {
    let _ = (name, strategy);
    vec![
        ("symTitle".to_owned(), format!("{name} · {symbol}")),
        ("basisLine".to_owned(), format!("{} 자료 없음", timeframe_word(tf))),
        ("entryTitle".to_owned(), "자료 없음 · 판단 보류".to_owned()),
        ("entryReason".to_owned(), "선택한 주기의 자료가 필요해요.".to_owned()),
        ("entrySetup".to_owned(), String::new()),
        ("entryBasis".to_owned(), String::new()),
        ("entryRisk".to_owned(), String::new()),
        ("entryDataStatus".to_owned(), "자료 없음".to_owned()),
        ("entryDataDetails".to_owned(), String::new()),
        ("verdictLabel".to_owned(), "판단 보류".to_owned()),
        ("verdictReason".to_owned(), "선택한 주기의 자료가 필요해요.".to_owned()),
        ("cardsHead".to_owned(), "왜 그런가요?".to_owned()),
        ("obsMeta".to_owned(), String::new()),
        ("obsT".to_owned(), String::new()),
        ("obsR".to_owned(), String::new()),
        ("obsN".to_owned(), String::new()),
        ("statusLine".to_owned(), "선택 주기 자료 없음 · 판단 보류".to_owned()),
        ("reasonLine".to_owned(), "다른 주기의 자료로 대신 판단하지 않아요.".to_owned()),
        ("nextLine".to_owned(), "다음 확인: 자료가 있는 주기(일봉·주봉)를 선택하세요.".to_owned()),
    ]
}

/// 주기가 고정 자료에 있지만 진입·관찰 패널을 아직 옮기지 않은 상태의 슬롯 문자열.
///
/// 다른 주기의 판정을 이 주기 판정으로 바꿔 표시하지 않는다.
pub fn unsupported_slots(symbol: &str, name: &str, tf: &str) -> Vec<(String, String)> {
    let mut slots = unavailable_slots(symbol, name, tf, "F");
    for (id, text) in slots.iter_mut() {
        match id.as_str() {
            "entryTitle" => *text = "진입 판정 미이식 · 이 주기".to_owned(),
            "entryReason" => {
                *text = "이 단계는 일봉 진입 판정만 검증해 표시합니다. 주봉 차트는 표시하지만 같은 판정을 주봉에 적용하지 않습니다.".to_owned()
            }
            "entryDataStatus" => *text = "미이식".to_owned(),
            "verdictLabel" => *text = "판단 보류".to_owned(),
            "verdictReason" => *text = "일봉 진입 판정만 이식했습니다.".to_owned(),
            "statusLine" => *text = format!("{} 차트 표시 · 진입 패널 미이식", timeframe_word(tf)),
            "reasonLine" => *text = "다른 주기의 판정을 이 주기 판정으로 바꾸지 않습니다.".to_owned(),
            "nextLine" => *text = "다음 확인: 일봉을 선택하면 진입·관찰 판정을 표시합니다.".to_owned(),
            _ => {}
        }
    }
    slots
}

/// 주기 버튼 상태 문자열: `(aria-pressed, disabled, 안내)`.
pub fn period_state(tf: &str, selected: &str) -> (String, String) {
    (
        if tf == selected { "true" } else { "false" }.to_owned(),
        if AVAILABLE_PERIODS.contains(&tf) { "false" } else { "true" }.to_owned(),
    )
}

/// 주기 버튼에 표시할 안내 문구(자료 없는 주기).
pub fn period_note(tf: &str) -> String {
    format!(
        "{} 자료 없음 · 이 단계 고정 자료는 {}만 있습니다.",
        timeframe_word(tf),
        AVAILABLE_PERIODS
            .iter()
            .map(|value| timeframe_word(value))
            .collect::<Vec<_>>()
            .join("·")
    )
}

/// 고정 자료에서 화면 초기 선택을 고른다: 첫 종목의 첫 주기.
pub fn first_selection(fixture: &Fixture) -> Option<(String, String)> {
    let list = fixture.symbol_list();
    let (symbol, _, periods) = list.first()?;
    let tf = AVAILABLE_PERIODS
        .iter()
        .find(|period| periods.iter().any(|value| value == **period))
        .map(|period| (*period).to_owned())
        .or_else(|| periods.first().cloned())?;
    Some((symbol.clone(), tf))
}

/// 진입·관찰이 계산 가능한 모든 (종목, 주기) 조합.
pub fn cases(fixture: &Fixture, strategy: &str, indicator_kind: &str) -> Result<Vec<PanelState>, String> {
    let mut output = Vec::new();
    for (symbol, _, periods) in fixture.symbol_list() {
        for tf in periods {
            if !supports_entry_panels(&tf) {
                continue;
            }
            if let Some(state) = build_panel(fixture, &symbol, &tf, strategy, indicator_kind)? {
                output.push(state);
            }
        }
    }
    Ok(output)
}

/// 진단용: 근거 카드 id→제목. 테스트에서 원본 evidence와 대조할 때 쓴다.
pub fn card_titles(cards: &[CardView]) -> BTreeMap<String, String> {
    cards
        .iter()
        .map(|card| (card.id.clone(), card.title.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeframe_words_match_page() {
        assert_eq!(timeframe_word("D"), "일봉");
        assert_eq!(timeframe_word("W"), "주봉");
        assert_eq!(timeframe_word("M"), "월봉");
        assert_eq!(timeframe_word("H"), "4시간봉");
        assert_eq!(timeframe_word("X"), "알 수 없는 주기");
    }

    #[test]
    fn fixture_schema_is_enforced() {
        assert!(Fixture::parse("{}").is_err());
        let text = format!(
            r#"{{"schema":"{FIXTURE_SCHEMA}","now":0,"fetchedAt":"","symbols":[]}}"#
        );
        let fixture = Fixture::parse(&text).expect("스키마");
        assert_eq!(fixture.now(), 0);
        assert!(fixture.symbol_list().is_empty());
    }

    #[test]
    fn period_state_marks_missing_periods_disabled() {
        assert_eq!(period_state("D", "D"), ("true".to_owned(), "false".to_owned()));
        assert_eq!(period_state("W", "D"), ("false".to_owned(), "false".to_owned()));
        assert_eq!(period_state("H", "D"), ("false".to_owned(), "true".to_owned()));
    }

    #[test]
    fn unavailable_slots_do_not_substitute_other_period() {
        let slots = unavailable_slots("AAPL", "애플", "M", "F");
        let map: BTreeMap<_, _> = slots.into_iter().collect();
        assert_eq!(map["entryTitle"], "자료 없음 · 판단 보류");
        assert_eq!(map["reasonLine"], "다른 주기의 자료로 대신 판단하지 않아요.");
    }
}
