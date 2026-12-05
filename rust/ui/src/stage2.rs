//! 2단계 패널: 지표·매물대·저점 구조·종합판단.
//!
//! 계산은 새로 하지 않는다.
//! - 지표 값: `chart-entry-core::produce`의 `state`(원본과 대조된 프레임 출력).
//! - 매물대: `chart-volume-profile`(원본 JS 97건 대조 crate)을 wasm에서 직접 호출.
//! - 저점 구조: `chart-low-entry`(1,593건 대조 crate)의 `LowContext::panel`·`describe`
//!   출력을 네이티브 생성기가 `fixture-data.json`에 고정해 둔 것을 표시만 한다
//!   (rusqlite(bundled) 의존 때문에 wasm 링크 불가 — 화면에서 재계산하지 않는다).
//! - 종합판단: [`crate::verdict`]가 검증된 진입 계약 출력을 라벨로 매핑한다.
//!
//! 원본 표시 문자열 조합은 `results/dashboard`의 `indicator-panel.js`·
//! `volume-profile-panel.js`·`low-structure-panel.js`·`verdict.js`를 옮긴 것이다.
//! 기대값은 원본 페이지 헤드리스 2회 기록(허용오차 0)과 비교한다.

use serde_json::Value;

use crate::fmt;
use crate::panels::Fixture;
use crate::verdict::{verdict_for, PriceFormat, Verdict};

/// 지표 정의(원본 `indicator-panel.js`의 `definitions`).
#[derive(Clone, Copy)]
pub struct IndicatorDefinition {
    pub kind: &'static str,
    pub label: &'static str,
    pub field: Option<&'static str>,
    pub unit: &'static str,
    pub help: &'static str,
}

pub const INDICATOR_DEFINITIONS: [IndicatorDefinition; 5] = [
    IndicatorDefinition {
        kind: "rsi",
        label: "RSI 14",
        field: Some("rsi14"),
        unit: "0–100",
        help: "상승·하락의 상대적 힘입니다. 30·70 기준선은 자동 매수·매도 지시가 아닙니다.",
    },
    IndicatorDefinition {
        kind: "atr",
        label: "ATR 14",
        field: Some("atr14"),
        unit: "price",
        help: "봉의 가격 변동폭입니다. 가격과 같은 단위이며 상승·하락 방향을 뜻하지 않습니다.",
    },
    IndicatorDefinition {
        kind: "volume",
        label: "거래량",
        field: None,
        unit: "volume",
        help: "봉의 누적 거래량입니다. 비율은 현재 봉을 포함한 20봉 평균 대비이며 패턴의 직전 20봉 비율과 다릅니다.",
    },
    IndicatorDefinition {
        kind: "macd",
        label: "MACD 12·26·9",
        field: None,
        unit: "price",
        help: "파랑 MACD · 주황 시그널 · 막대는 두 선의 차이입니다. 가격과 같은 단위이며, 0선과의 위치·차이 변화로 모멘텀을 확인합니다.",
    },
    IndicatorDefinition {
        kind: "obv",
        label: "OBV · 누적 거래량",
        field: None,
        unit: "volume",
        help: "종가가 직전 봉보다 오르면 거래량을 더하고, 내리면 빼며, 같으면 유지합니다. 불러온 첫 봉을 0으로 시작하므로 절대값보다 흐름을 보세요. 거래량·종가 누락 이후는 계산을 보류합니다. 실제 순매수 금액·자동 매수 신호가 아닙니다.",
    },
];

fn definition(kind: &str) -> Option<&'static IndicatorDefinition> {
    INDICATOR_DEFINITIONS.iter().find(|definition| definition.kind == kind)
}

/// 화면이 실제로 표시할 수 있는 지표(원본 JS 계산을 새로 만들지 않는다).
pub fn indicator_supported(kind: &str) -> bool {
    matches!(kind, "rsi" | "atr" | "volume")
}

/// 주기 표기(원본 `tfWord`).
pub fn timeframe_word(tf: &str) -> &'static str {
    match tf {
        "W" => "주봉",
        "M" => "월봉",
        "M5" => "5분봉",
        "M15" => "15분봉",
        "M30" => "30분봉",
        "H1" => "1시간봉",
        "H2" => "2시간봉",
        "H4" => "4시간봉",
        "D" => "일봉",
        _ => "선택한 주기",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct IndicatorView {
    pub kind: String,
    pub label: String,
    pub date: String,
    pub value: String,
    pub status: String,
    pub help: String,
    /// `#indicatorBody` 숨김(none).
    pub body_hidden: bool,
    /// `#indicatorComponents` 숨김(MACD 전용).
    pub components_hidden: bool,
    /// Rust 미이식(MACD/OBV) 여부.
    pub unsupported: bool,
    /// 미니 차트용 시계열 (x=봉 인덱스, y=값). 지원하지 않는 지표는 빈 배열.
    pub series: Vec<(usize, f64)>,
}

impl IndicatorView {
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "kind": self.kind,
            "label": self.label,
            "date": self.date,
            "value": self.value,
            "status": self.status,
            "help": self.help,
            "bodyHidden": self.body_hidden,
            "componentsHidden": self.components_hidden,
            "unsupported": self.unsupported,
            "series": self.series.iter().map(|(index, value)| serde_json::json!([index, value])).collect::<Vec<_>>(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VolumeRow {
    pub price: String,
    pub share: String,
    pub volume: String,
    pub peak: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VolumeView {
    pub summary: String,
    pub basis: String,
    pub rows: Vec<VolumeRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LowView {
    pub status: String,
    pub facts: Vec<(String, String)>,
    pub evidence: Vec<String>,
    pub note: String,
    pub source: String,
    pub has_model: bool,
}

/// 2단계 패널 묶음. `slots`는 DOM id → text이며 기본 진입 슬롯을 덮어쓴다.
#[derive(Clone, Debug, PartialEq)]
pub struct Stage2 {
    pub indicator: IndicatorView,
    pub volume: VolumeView,
    pub low: LowView,
    pub verdict: Verdict,
    pub slots: Vec<(String, String)>,
}

impl Stage2 {
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "indicator": {
                "kind": self.indicator.kind,
                "label": self.indicator.label,
                "date": self.indicator.date,
                "value": self.indicator.value,
                "status": self.indicator.status,
                "help": self.indicator.help,
                "bodyHidden": self.indicator.body_hidden,
                "componentsHidden": self.indicator.components_hidden,
                "unsupported": self.indicator.unsupported,
                "series": self.indicator.series.iter().map(|(index, value)| serde_json::json!([index, value])).collect::<Vec<_>>(),
            },
            "volume": {
                "summary": self.volume.summary,
                "basis": self.volume.basis,
                "rows": self.volume.rows.iter().map(|row| serde_json::json!({
                    "price": row.price,
                    "share": row.share,
                    "volume": row.volume,
                    "peak": row.peak,
                })).collect::<Vec<_>>(),
            },
            "low": {
                "status": self.low.status,
                "facts": self.low.facts.iter().map(|(label, value)| serde_json::json!([label, value])).collect::<Vec<_>>(),
                "evidence": self.low.evidence,
                "note": self.low.note,
                "source": self.low.source,
                "hasModel": self.low.has_model,
            },
            "verdict": self.verdict.to_json(),
        })
    }
}

fn value_f64(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|value| value.is_finite())
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key)
}

/// `fmtP` 표기.
fn price(symbol: &str, value: f64) -> String {
    fmt::price(symbol, Some(&Value::from(value)))
}

/// 원본 `fmtT`(문자열 시각 그대로).
fn time(value: Option<&Value>) -> String {
    fmt::time(value)
}

/// `Number(v).toLocaleString("ko-KR")` — 기본 최대 소수 3자리.
fn locale3(value: f64) -> String {
    fmt::localized(value, 3)
}

fn localize_max(value: f64, digits: usize) -> String {
    fmt::localized(value, digits)
}

/// 지표 패널 표시 모델.
pub fn build_indicator(frame: &Value, kind: &str, symbol: &str) -> IndicatorView {
    let candles = frame.get("candles").and_then(Value::as_array);
    let index = candles.map_or(0, |list| list.len().saturating_sub(1));
    let basis_time = candles.and_then(|list| list.get(index)).and_then(|candle| candle.get("time"));
    let state = frame.get("state").and_then(Value::as_array).and_then(|list| list.get(index));
    let date = time(basis_time);
    if kind == "none" {
        return IndicatorView {
            kind: kind.to_owned(),
            label: String::new(),
            date,
            value: String::new(),
            status: String::new(),
            help: "보조 지표를 숨긴 상태입니다.".to_owned(),
            body_hidden: true,
            components_hidden: true,
            unsupported: false,
            series: Vec::new(),
        };
    }
    let Some(definition) = definition(kind) else {
        return IndicatorView {
            kind: kind.to_owned(),
            label: "—".to_owned(),
            date,
            value: "—".to_owned(),
            status: "알 수 없는 지표".to_owned(),
            help: String::new(),
            body_hidden: false,
            components_hidden: true,
            unsupported: true,
            series: Vec::new(),
        };
    };
    if !indicator_supported(kind) {
        return IndicatorView {
            kind: kind.to_owned(),
            label: definition.label.to_owned(),
            date,
            value: "미이식".to_owned(),
            status: "Rust 이식 없음".to_owned(),
            help: format!(
                "{} 계산은 아직 Rust로 옮기지 않았습니다. 원본 JS 계산을 화면에서 새로 만들지 않습니다.",
                definition.label
            ),
            body_hidden: false,
            components_hidden: true,
            unsupported: true,
            series: Vec::new(),
        };
    }
    let candle = candles.and_then(|list| list.get(index));
    let value = match kind {
        "volume" => value_f64(candle.and_then(|candle| candle.get("volume"))),
        _ => value_f64(state.and_then(|state| field(state, definition.field.unwrap_or("")))),
    };
    let value_text = match (kind, value) {
        (_, None) => "자료 부족".to_owned(),
        ("atr", Some(value)) => price(symbol, value),
        (_, Some(value)) => localize_max(value, 2),
    };
    let ratio = if kind == "volume" {
        state.and_then(|state| state.get("vol_ratio"))
    } else {
        None
    };
    let mut help = definition.help.to_owned();
    if kind == "volume" {
        help.push_str(&match value_f64(ratio) {
            Some(ratio) => format!(" · 현재 봉 {}배", fmt::localized(ratio, 3)),
            None => " · 현재 봉 20봉 비율 자료 부족".to_owned(),
        });
    }
    let status = if value.is_none() {
        "계산 자료 부족".to_owned()
    } else {
        "확정봉 기준".to_owned()
    };
    let series = if candles.is_some() {
        match kind {
            "volume" => candles
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(|(i, candle)| value_f64(candle.get("volume")).map(|value| (i, value)))
                .collect(),
            _ => frame
                .get("state")
                .and_then(Value::as_array)
                .map(|states| {
                    states
                        .iter()
                        .enumerate()
                        .filter_map(|(i, state)| {
                            value_f64(field(state, definition.field.unwrap_or(""))).map(|value| (i, value))
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    } else {
        Vec::new()
    };
    IndicatorView {
        kind: kind.to_owned(),
        label: definition.label.to_owned(),
        date,
        value: value_text,
        status,
        help,
        body_hidden: false,
        components_hidden: true,
        unsupported: false,
        series,
    }
}

/// `%`를 포함한 share 표기: `(share*100).toFixed(1)+'%'`.
fn share_text(share: f64) -> String {
    format!("{}%", fmt::to_fixed(share * 100.0, 1))
}

/// 매물대 패널 표시 모델.
pub fn build_volume(frame: &Value, symbol: &str) -> VolumeView {
    let Some(candles) = frame.get("candles").and_then(Value::as_array) else {
        return VolumeView {
            summary: "매물대 계산에 필요한 봉이 부족해요.".to_owned(),
            basis: "10개 이상의 유효한 봉이 필요해요.".to_owned(),
            rows: Vec::new(),
        };
    };
    let index = candles.len().saturating_sub(1) as f64;
    let profile = match chart_volume_profile::build(candles, index) {
        Ok(Some(profile)) => profile,
        _ => {
            return VolumeView {
                summary: "매물대 계산에 필요한 봉이 부족해요.".to_owned(),
                basis: "10개 이상의 유효한 봉이 필요해요.".to_owned(),
                rows: Vec::new(),
            }
        }
    };
    let peaks: Vec<&chart_volume_profile::Bin> = profile.bins.iter().filter(|bin| bin.peak).collect();
    let summary = if peaks.is_empty() {
        "거래량이 없어 집중 구간을 확인할 수 없어요.".to_owned()
    } else {
        format!(
            "거래 집중 추정 구간: {}",
            peaks
                .iter()
                .map(|bin| format!("{} ~ {}", price(symbol, bin.low), price(symbol, bin.high)))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let basis = format!(
        "{} ~ {} · {}개 {} · 선택일 이전의 불러온 전체 자료 기준. 확대·이동으로 바뀌지 않아요.",
        time(profile.from.as_ref()),
        time(profile.to.as_ref()),
        profile.count,
        timeframe_word(frame.get("tf").and_then(Value::as_str).unwrap_or("D")),
    );
    let rows: Vec<VolumeRow> = profile
        .bins
        .iter()
        .rev()
        .map(|bin| VolumeRow {
            price: format!(
                "{} ~ {}{}",
                price(symbol, bin.low),
                price(symbol, bin.high),
                if bin.peak { " · 거래 집중" } else { "" }
            ),
            share: share_text(bin.share),
            volume: locale3(bin.volume),
            peak: bin.peak,
        })
        .collect();
    VolumeView { summary, basis, rows }
}

/// 원본 `LowEntryModel.names`.
fn low_family_name(family: &str) -> &'static str {
    match family {
        "R" => "저점 회복",
        "H" => "저점 상승",
        _ => "저점",
    }
}

/// 원본 `LowEntryModel.describe(null)` 폴백.
const NO_STRUCTURE_DESCRIBE: (&str, &str, &str) = (
    "저점 확인을 기다리세요",
    "선택한 방식에 맞는 저점과 반등이 아직 확인되지 않았어요.",
    "확인된 저점 없음",
);

/// 저점 구조 패널 표시 모델. 입력은 생성기가 고정한 `chart-low-entry` 출력이다.
pub fn build_low(fixture: &Fixture, symbol: &str, frame: &Value) -> LowView {
    build_low_value(fixture.low_entry(symbol), symbol, frame)
}

/// API 모드처럼 고정 자료가 없을 때는 `low_entry=None`으로 저점 슬롯을 "대기"로 둔다.
pub fn build_low_value(low_entry: Option<&Value>, symbol: &str, frame: &Value) -> LowView {
    let panel = low_entry.and_then(|value| {
        let panel = value.get("panel")?;
        if panel.is_null() {
            None
        } else {
            Some(panel)
        }
    });
    let describe = low_entry.and_then(|value| value.get("describe")).filter(|value| !value.is_null());
    let Some(panel) = panel else {
        return LowView {
            status: "차트 자료 대기".to_owned(),
            facts: vec![("판단 봉".to_owned(), "—".to_owned())],
            evidence: Vec::new(),
            note: format!("{} · 저점 매수 선택 시 차트에 표시", NO_STRUCTURE_DESCRIBE.1),
            source: String::new(),
            has_model: false,
        };
    };
    let status_id = panel.get("status").and_then(Value::as_str).unwrap_or("");
    let selected = panel.get("selected").filter(|value| !value.is_null());
    let manual = panel.get("manual").and_then(Value::as_bool).unwrap_or(false);
    let tf = frame.get("tf").and_then(Value::as_str).unwrap_or("D");
    let status = if status_id == "unsupported" {
        format!("{}에서는 저점 매수를 지원하지 않아요. 일·주·월봉과 4시간봉에서 지원해요.", timeframe_word(tf))
    } else if status_id == "invalid-data" {
        "봉 자료 오류 · 저점 판단 보류".to_owned()
    } else if status_id == "unconfirmed" {
        "확정봉 확인 대기".to_owned()
    } else if let Some(selected) = selected {
        let family = selected.get("family").and_then(Value::as_str).unwrap_or("R");
        let row_label = describe
            .and_then(|describe| describe.get("rowLabel"))
            .and_then(Value::as_str)
            .unwrap_or(NO_STRUCTURE_DESCRIBE.2);
        format!(
            "{}{} · {}",
            if manual { "과거 구조 · 현재 판단과 별도 · " } else { "" },
            low_family_name(family),
            row_label
        )
    } else {
        "선택한 전략의 구조 없음 · 최근 3개월".to_owned()
    };
    let ended = manual
        || selected
            .and_then(|selected| selected.get("phase"))
            .and_then(Value::as_str)
            .is_some_and(|phase| matches!(phase, "invalidated" | "expired" | "superseded"));
    let prefix = if ended { "이전 " } else { "" };
    let decision_basis = panel
        .get("decision")
        .and_then(|decision| decision.get("basis"));
    let fact_value = |key: &str| -> Option<f64> {
        selected
            .and_then(|selected| selected.get(key))
            .and_then(Value::as_f64)
    };
    let facts = vec![
        ("판단 봉".to_owned(), time(decision_basis)),
        (
            format!("{prefix}반등 확인 가격"),
            fact_value("triggerLevel").map(|value| price(symbol, value)).unwrap_or_else(|| "대기".to_owned()),
        ),
        (
            format!("{prefix}지지 하한선"),
            fact_value("invalidationLevel").map(|value| price(symbol, value)).unwrap_or_else(|| "대기".to_owned()),
        ),
        (
            format!("{prefix}매수 상한"),
            fact_value("chaseLimit").map(|value| price(symbol, value)).unwrap_or_else(|| "신호 대기".to_owned()),
        ),
    ];
    let mut evidence = Vec::new();
    if let Some(items) = selected.and_then(|selected| selected.get("evidence")).and_then(Value::as_array) {
        for item in items {
            let label = item.get("label").and_then(Value::as_str).unwrap_or("");
            let result = item.get("result").and_then(Value::as_str).unwrap_or("");
            let result_text = match result {
                "unknown" => "미확인",
                "supportive" => "참고 근거",
                _ => "주의/미충족",
            };
            let observed = value_f64(item.get("observed")).map(|observed| {
                // `Number(e.observed.toFixed(3)).toLocaleString('ko-KR')`
                let fixed = fmt::to_fixed(observed, 3);
                let parsed = fixed.parse::<f64>().unwrap_or(observed);
                locale3(parsed)
            });
            let detail = item.get("detail").and_then(Value::as_str).unwrap_or("");
            let basis = item.get("basisTime");
            let mut line = format!("{label}: {result_text}");
            if let Some(observed) = observed {
                line.push_str(&format!(" · {observed}"));
            }
            line.push_str(&format!(" · {detail} · 기준 {}", time(basis)));
            evidence.push(line);
        }
    }
    let describe_reason = describe
        .and_then(|describe| describe.get("reason"))
        .and_then(Value::as_str)
        .unwrap_or(NO_STRUCTURE_DESCRIBE.1);
    let mut note = describe_reason.to_owned();
    let index = frame
        .get("candles")
        .and_then(Value::as_array)
        .map_or(0, |candles| candles.len().saturating_sub(1));
    let exit_signal = frame
        .get("state")
        .and_then(Value::as_array)
        .and_then(|states| states.get(index))
        .and_then(|state| state.get("sigF"))
        .and_then(Value::as_str)
        == Some("exit");
    if exit_signal {
        note.push_str(" · 돌파 전략 이탈 조건도 확인됨");
    }
    if let (Some(reference), Some(trigger), Some(atr)) = (
        fact_value("referencePrice"),
        fact_value("triggerLevel"),
        fact_value("atrAnchor"),
    ) {
        if atr != 0.0 && (reference - trigger) / atr > 0.5 {
            note.push_str(" · 최초 신호봉 급등 · 가격 위험 확인");
        }
    }
    if panel.get("revision").is_some_and(|value| !value.is_null()) {
        note.push_str(" · 원천 정정 · 재계산");
    }
    // 이 화면의 전략군은 legacy 고정이다(원본은 저점 매수 선택 시에만 차트에 표시).
    note.push_str(" · 저점 매수 선택 시 차트에 표시");
    let source = format!(
        "{} · {} · 수집 {} · 확정 기준 {} · 가격 조정 일관성 미확인",
        panel.get("version").and_then(Value::as_str).unwrap_or(""),
        panel
            .get("decision")
            .and_then(|decision| decision.get("source"))
            .and_then(Value::as_str)
            .unwrap_or("저장 자료"),
        fmt::clock(
            panel
                .get("decision")
                .and_then(|decision| decision.get("fetchedAt"))
                .and_then(Value::as_str)
                .unwrap_or("")
        ),
        time(panel.get("confirmedThrough")),
    );
    LowView {
        status,
        facts,
        evidence,
        note,
        source,
        has_model: true,
    }
}

/// 2단계 패널 만들기. 일봉 자료가 없으면 `None`.
pub fn build_stage2(
    fixture: &Fixture,
    symbol: &str,
    frame: &Value,
    contract: &Value,
    indicator_kind: &str,
    strategy: &str,
) -> Stage2 {
    build_stage2_with_low(
        frame,
        symbol,
        contract,
        indicator_kind,
        strategy,
        fixture.low_entry(symbol),
    )
}

/// 고정 자료 없이 프레임만으로 stage2를 만든다. 저점 자료가 없으면 대기 표시다.
pub fn build_stage2_with_low(
    frame: &Value,
    symbol: &str,
    contract: &Value,
    indicator_kind: &str,
    strategy: &str,
    low_entry: Option<&Value>,
) -> Stage2 {
    let indicator = build_indicator(frame, indicator_kind, symbol);
    let volume = build_volume(frame, symbol);
    let low = build_low_value(low_entry, symbol, frame);
    let verdict = verdict_for(
        Some(contract),
        false,
        None,
        None,
        PriceFormat::FmtP { symbol },
    );
    let mut slots = vec![
        ("indicatorDate".to_owned(), indicator.date.clone()),
        ("indicatorValueLabel".to_owned(), indicator.label.clone()),
        ("indicatorValue".to_owned(), indicator.value.clone()),
        ("indicatorStatus".to_owned(), indicator.status.clone()),
        ("indicatorHelp".to_owned(), indicator.help.clone()),
        ("indicatorSignal".to_owned(), "자료 부족".to_owned()),
        ("indicatorHistogram".to_owned(), "자료 부족".to_owned()),
        ("volumeProfileSummary".to_owned(), volume.summary.clone()),
        ("volumeProfileBasis".to_owned(), volume.basis.clone()),
        ("lowStructureStatus".to_owned(), low.status.clone()),
        ("lowStructureNote".to_owned(), low.note.clone()),
        ("lowStructureSource".to_owned(), low.source.clone()),
        ("verdictLabel".to_owned(), verdict.label.clone()),
        ("verdictReason".to_owned(), verdict.reason.clone()),
        ("verdictEvidence".to_owned(), verdict.evidence_text.clone()),
        ("entryStrategySummary".to_owned(), format!("선택 전략 {strategy} · 조합 all · maxAtr 0.5 · 주기 {}", timeframe_word(frame.get("tf").and_then(Value::as_str).unwrap_or("D")))),
    ];
    if indicator.kind == "macd" || indicator.kind == "obv" {
        slots.push(("indicatorSignal".to_owned(), "미이식".to_owned()));
        slots.push(("indicatorHistogram".to_owned(), "미이식".to_owned()));
    }
    Stage2 {
        indicator,
        volume,
        low,
        verdict,
        slots,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indicator_definitions_match_page() {
        assert_eq!(definition("rsi").expect("rsi").label, "RSI 14");
        assert_eq!(definition("atr").expect("atr").label, "ATR 14");
        assert!(indicator_supported("rsi"));
        assert!(!indicator_supported("macd"));
        assert_eq!(timeframe_word("D"), "일봉");
        assert_eq!(timeframe_word("W"), "주봉");
    }

    #[test]
    fn to_fixed_matches_javascript_samples() {
        assert_eq!(fmt::to_fixed(0.143 * 100.0, 1), "14.3");
        assert_eq!(fmt::to_fixed(14.299999999999999, 1), "14.3");
        assert_eq!(fmt::to_fixed(0.05, 1), "0.1");
        assert_eq!(fmt::to_fixed(-0.05, 1), "-0.1");
        assert_eq!(fmt::to_fixed(10.0, 1), "10.0");
        assert_eq!(fmt::to_fixed(0.0, 0), "0");
    }

    #[test]
    fn clock_matches_korean_locale_sample() {
        assert_eq!(fmt::clock("2026-09-05T09:30:00+09:00"), "2026. 9. 5. 9시 30분 0초");
        assert_eq!(fmt::clock(""), "-");
        assert_eq!(fmt::clock("not-a-date"), "not-a-date");
    }
}
