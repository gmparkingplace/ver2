//! 3단계 패널: 패턴·구조 근거·모니터 상태 표시와 차트 오버레이 입력.
//!
//! 계산은 하지 않는다. 표시 계약은 원본 `results/dashboard`의
//! `pattern-panel.js`·`structure-evidence-panel.js`·`monitor-panel.js`를 옮긴 것이다.
//! 서버 응답은 실제 호출 대신 `verification/stage3-fixtures.json`의 **고정 합성 응답**을
//! 쓴다(실제 서버 연결은 통합 단계).
//!
//! 원본 페이지 DOM 오라클이 불가능한 이유: 페이지의 `S`·`curSym`은 전역 lexical
//! const라 WebDriver execute에서 바꿀 수 없고, patternAnalysis/structureEvidenceV2는
//! 서버 응답으로만 붙는다. 그래서 원본 **모듈을 수정 없이 Node로 두 번 실행**한
//! `original-stage3-modules.json`과 대조한다(치환 목록은 VERIFICATION.md).
//!
//! 오버레이는 렌더러의 공개 frame 스키마 `frame_json.overlays`로만 만든다
//! (픽셀 계산 없음). hatch(20px 대각선)는 이번 스키마 범위가 아니므로 미이식이다.

use serde_json::{json, Value};

use crate::fmt;

/// 3단계 고정 합성 응답.
pub const STAGE3_FIXTURES: &str = include_str!("../verification/stage3-fixtures.json");

pub const PATTERN_LABELS: [(&str, &str); 7] = [
    ("confirmed", "종가 돌파 확인"),
    ("breakout-pending", "장중 돌파 · 잠정"),
    ("forming", "돌파 대기"),
    ("retested", "돌파선 재지지 확인"),
    ("failed", "돌파 실패"),
    ("revised", "원천 정정"),
    ("paused", "자료 보류"),
];

pub const PATTERN_NAMES: [(&str, &str); 9] = [
    ("prior-20-high", "직전 20봉 고점"),
    ("prior-10-low", "직전 10봉 저점"),
    ("user-resistance", "지정 저항"),
    ("user-support", "지정 지지"),
    ("bull-flag", "상승 플래그 (Bull)"),
    ("bear-flag", "하락 플래그 (Bear)"),
    ("ascending-triangle", "상승 삼각형"),
    ("descending-triangle", "하락 삼각형"),
    ("symmetrical-triangle", "대칭 삼각형"),
];

pub const DOWN_LABELS: [(&str, &str); 4] = [
    ("confirmed", "종가 이탈 확인"),
    ("breakout-pending", "장중 이탈 · 잠정"),
    ("retested", "이탈선 재저항 확인"),
    ("failed", "이탈 실패"),
];

pub const STRUCTURE_NAMES: [(&str, &str); 4] = [
    ("double-top", "더블탑"),
    ("double-bottom", "더블바텀"),
    ("head-shoulders", "헤드앤숄더"),
    ("inverse-head-shoulders", "역헤드앤숄더"),
];

pub const STRUCTURE_STATES: [(&str, &str); 7] = [
    ("candidate", "돌파 대기"),
    ("confirmed", "돌파 확인"),
    ("retesting", "기준선 재시험"),
    ("holding", "재시험 후 유지"),
    ("failed", "구조 무효"),
    ("expired", "추적 종료"),
    ("invalidated", "확인 전 무효"),
];

pub const STRUCTURE_EVENTS: [(&str, &str); 8] = [
    ("candidate-detected", "후보 발견"),
    ("breakout-confirmed", "종가 돌파 확인"),
    ("retest-started", "기준선 재시험"),
    ("retest-held", "재시험 후 유지"),
    ("breakout-failed", "구조 무효"),
    ("expired", "추적 종료"),
    ("candidate-invalidated", "확인 전 무효"),
    ("volume-supported", "거래량 동반 재돌파"),
];

pub const MONITOR_ROW_LABELS: [(&str, &str); 13] = [
    ("rules-disabled", "선택한 규칙 꺼짐 · 보류"),
    ("waiting", "수집 대기"),
    ("collecting", "수집 중"),
    ("watching", "최근 일봉 확인 · 잠정"),
    ("confirmed-history", "확정봉 기록 · 현재 가격 미반영"),
    ("waiting-session", "다음 세션 대기"),
    ("calendar-unknown", "시장 일정 미확인 · 보류"),
    ("waiting-confirmation", "마감 자료 확인 대기"),
    ("waiting-rate-limit", "공급처 한도 대기 · 자동 재시도"),
    ("error", "조회 실패 · 새 판단 보류"),
    ("review", "감시 대기"),
    ("paused", "감시 대기"),
    ("offline", "감시 대기"),
];

fn lookup(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(name, _)| *name == key).map(|(_, value)| *value)
}

fn number_text(value: Option<&Value>) -> String {
    match value.and_then(Value::as_f64) {
        Some(value) if value.is_finite() => fmt::localized(value, 4),
        _ => "—".to_owned(),
    }
}

fn price_number(value: f64) -> String {
    fmt::localized(value, 4)
}

/// `'YYYY-MM-DD'`에서 3개월 전 날짜(원본 `PatternWindow.start`의 문자열 분기).
fn window_start(reference: &str) -> Option<String> {
    let bytes = reference.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i32 = reference.get(0..4)?.parse().ok()?;
    let month: i32 = reference.get(5..7)?.parse().ok()?;
    let day: i32 = reference.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // `Date.UTC(y, m-4, min(d, last))` — 목표 월의 마지막 날로 clamp.
    let target_year = year + (month - 4).div_euclid(12);
    let target_month = (month - 4).rem_euclid(12) + 1;
    let last = days_in_month(target_year, target_month);
    let day = day.min(last);
    Some(format!("{target_year:04}-{target_month:02}-{day:02}"))
}

fn days_in_month(year: i32, month: i32) -> i32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 30,
    }
}

/// `PatternWindow.first` — 사건/도형의 시작 시각 우선순위.
fn first_time(value: &Value) -> Option<&Value> {
    for key in [
        "poleStartTime",
        "structureStartTime",
        "adjustmentStartTime",
        "anchorTime",
        "confirmedBarTime",
        "barTime",
    ] {
        if let Some(found) = value.get(key).filter(|found| !found.is_null()) {
            return Some(found);
        }
    }
    None
}

fn as_string(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Number(number)) => number.as_f64().map(fmt::js_number_text),
        _ => None,
    }
}

/// `PatternWindow.within` (문자열 날짜 전용).
fn within(value: &Value, reference: &str) -> bool {
    let Some(from) = window_start(reference) else {
        return false;
    };
    let Some(begin) = as_string(first_time(value)) else {
        return false;
    };
    let end = as_string(
        value
            .get("confirmedBarTime")
            .filter(|v| !v.is_null())
            .or_else(|| value.get("barTime").filter(|v| !v.is_null()))
            .or_else(|| first_time(value)),
    )
    .unwrap_or_else(|| begin.clone());
    from <= begin && begin <= end && end <= reference.to_owned()
}

fn label_for(direction: Option<&str>, state: &str) -> String {
    if direction == Some("down") {
        if let Some(label) = lookup(&DOWN_LABELS, state) {
            return label.to_owned();
        }
    }
    lookup(&PATTERN_LABELS, state).unwrap_or(state).to_owned()
}

#[derive(Clone, Debug, PartialEq)]
pub struct PatternLevelCard {
    pub state: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PatternView {
    pub visible: bool,
    /// 원본 view()가 돌려준 status(표시 문구와 구분해 오라클 대조).
    pub status_id: String,
    /// 원본 view()가 돌려준 필터된 levels/events(오라클 대조용).
    pub levels_raw: Vec<Value>,
    pub events_raw: Vec<Value>,
    pub status: String,
    pub levels: Vec<PatternLevelCard>,
    pub last_event: String,
    pub events: Vec<String>,
    pub empty_events: String,
    /// 렌더러 `frame_json.overlays` 입력(공개 스키마).
    pub overlays: Vec<Value>,
}

fn analysis(fixtures: &Value) -> Option<&Value> {
    fixtures.get("pattern")?.get("analysis").filter(|v| v.get("enabled") != Some(&Value::Bool(false)))
}

/// 패턴 패널 표시 모델. 일봉·합성 응답과 맞을 때만 표시한다.
pub fn pattern_view(fixtures: &Value, symbol: &str, tf: &str) -> PatternView {
    let mut view = PatternView {
        visible: false,
        status_id: String::new(),
        levels_raw: Vec::new(),
        events_raw: Vec::new(),
        status: String::new(),
        levels: Vec::new(),
        last_event: String::new(),
        events: Vec::new(),
        empty_events: "저장된 사건이 없습니다.".to_owned(),
        overlays: Vec::new(),
    };
    let Some(analysis) = analysis(fixtures) else {
        return view;
    };
    if analysis.get("timeframe").and_then(Value::as_str) != Some(tf)
        || analysis.get("symbol").and_then(Value::as_str) != Some(symbol)
    {
        return view;
    }
    let reference = analysis
        .get("window")
        .and_then(|window| window.get("end"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let timeline = analysis.get("timeline").and_then(Value::as_array).cloned().unwrap_or_default();
    let Some(selected) = timeline.last() else {
        return view;
    };
    view.visible = true;
    view.status_id = selected
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    view.status = format!(
        "{} 기준 · 종가 확인 / 장중 잠정 구분",
        as_string(selected.get("barTime")).unwrap_or_else(|| "—".to_owned())
    );
    let source_fetched = analysis.get("sourceFetchedAt").and_then(Value::as_str);
    let _ = source_fetched;
    let levels = selected.get("levels").and_then(Value::as_array).cloned().unwrap_or_default();
    let filtered_levels: Vec<Value> = levels.iter().filter(|level| within(level, &reference)).cloned().collect();
    view.levels_raw = filtered_levels.clone();
    for level in &filtered_levels {
        let name = level
            .get("type")
            .and_then(Value::as_str)
            .and_then(|kind| lookup(&PATTERN_NAMES, kind))
            .unwrap_or("—");
        let state = level.get("status").and_then(Value::as_str).unwrap_or("");
        let direction = level.get("direction").and_then(Value::as_str);
        let boundary = number_text(level.get("boundary"));
        let trigger = number_text(level.get("triggerPrice"));
        let invalidation = number_text(level.get("invalidationPrice"));
        let word = if direction == Some("up") { "위로" } else { "아래로" };
        let volume = if level.get("volumeEvidence").and_then(Value::as_str) == Some("volume-confirmed") {
            "거래량 동반"
        } else {
            "거래량 확인 부족"
        };
        let rvol = number_text(level.get("rvol20Previous"));
        view.levels.push(PatternLevelCard {
            state: state.to_owned(),
            lines: vec![
                format!("{} · {}", name, label_for(direction, state)),
                format!("기준 {boundary} · {word} {trigger} 종가 통과"),
                format!("반대 방향 {invalidation} 종가 통과 시 실패"),
                format!("{volume} · 직전 20봉 대비 {rvol}배"),
            ],
        });
    }
    let events: Vec<Value> = analysis
        .get("recentEvents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|event| within(event, &reference))
        .collect();
    view.events_raw = events.clone();
    if let Some(latest) = events.first() {
        view.last_event = format!(
            "최근 기록: {} · {} · {}",
            as_string(latest.get("confirmedBarTime")).unwrap_or_else(|| "—".to_owned()),
            latest
                .get("type")
                .and_then(Value::as_str)
                .and_then(|kind| lookup(&PATTERN_NAMES, kind))
                .unwrap_or("—"),
            label_for(latest.get("direction").and_then(Value::as_str), latest.get("eventType").and_then(Value::as_str).unwrap_or(latest.get("status").and_then(Value::as_str).unwrap_or("")))
        );
    } else {
        view.last_event = "최근 돌파 기록 없음".to_owned();
    }
    for event in &events {
        view.events.push(format!(
            "{} · {} · {} · 종가 {}",
            as_string(event.get("confirmedBarTime")).unwrap_or_else(|| "—".to_owned()),
            event
                .get("type")
                .and_then(Value::as_str)
                .and_then(|kind| lookup(&PATTERN_NAMES, kind))
                .unwrap_or("—"),
            label_for(event.get("direction").and_then(Value::as_str), event.get("eventType").and_then(Value::as_str).unwrap_or("")),
            number_text(event.get("close"))
        ));
    }
    view.overlays = build_overlays(fixtures);
    view
}

fn point(value: &Value) -> Option<Value> {
    let price = value.get("price")?.as_f64()?;
    let mut object = serde_json::Map::new();
    if let Some(time) = value.get("time").filter(|v| v.is_string()) {
        object.insert("time".to_owned(), time.clone());
    } else if let Some(anchor) = value.get("anchorTime").filter(|v| v.is_string()) {
        object.insert("anchorTime".to_owned(), anchor.clone());
        object.insert(
            "logicalOffset".to_owned(),
            json!(value.get("logicalOffset").and_then(Value::as_f64).unwrap_or(0.0)),
        );
    } else {
        object.insert("index".to_owned(), json!(value.get("index")?.as_f64()?));
    }
    object.insert("price".to_owned(), json!(price));
    Some(Value::Object(object))
}

/// 패턴 오버레이를 렌더러 공개 스키마(`frame_json.overlays`)로 만든다.
/// 렌더러가 아직 `overlays`를 읽지 않아도 frame 파서는 알 수 없는 키를 무시하므로
/// 오류가 나지 않는다. hatch(20px 대각선)는 이번 스키마 범위가 아니라 미이식이다.
pub fn build_overlays(fixtures: &Value) -> Vec<Value> {
    let Some(overlay) = fixtures.get("pattern").and_then(|pattern| pattern.get("overlay")) else {
        return Vec::new();
    };
    let points = |key: &str| -> Vec<Value> {
        overlay
            .get(key)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(point).collect())
            .unwrap_or_default()
    };
    let mut overlays = Vec::new();
    let hatch = overlay.get("hatch").cloned().unwrap_or(Value::Null);
    let polygons = [points("points"), points("flagPoints")];
    for polygon_points in polygons {
        if polygon_points.len() < 3 {
            continue;
        }
        let mut shape = json!({
            "type": "polygon",
            "points": polygon_points,
            "fill": "#dbeafe",
            "opacity": 0.35,
            "border": "#2563eb",
            "width": 2,
            "dash": []
        });
        if !hatch.is_null() {
            shape["hatch"] = hatch.clone();
        }
        overlays.push(shape);
    }
    let pole = points("pole");
    if pole.len() >= 2 {
        overlays.push(json!({
            "type": "polyline",
            "points": pole,
            "color": "#2563eb",
            "width": 3,
            "dash": []
        }));
    }
    if let Some(levels) = overlay.get("levels").and_then(Value::as_array) {
        for level in levels {
            let Some(price) = level.get("price").and_then(Value::as_f64) else {
                continue;
            };
            let Some(from) = level.get("from").and_then(Value::as_str) else {
                continue;
            };
            overlays.push(json!({
                "type": "polyline",
                "points": [{"time": from, "price": price}, {"time": "2026-09-04", "price": price}],
                "color": level.get("color").and_then(Value::as_str).unwrap_or("#69d39b"),
                "width": level.get("width").and_then(Value::as_i64).unwrap_or(1),
                "dash": level.get("dash").cloned().unwrap_or_else(|| json!([5, 4]))
            }));
        }
    }
    overlays
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructureView {
    pub visible: bool,
    /// 원본 view()가 돌려준 필터된 patterns/events(오라클 대조용).
    pub patterns_raw: Vec<Value>,
    pub events_raw: Vec<Value>,
    pub state: String,
    pub choices: Vec<(String, String)>,
    pub selected: String,
    pub card_lines: Vec<String>,
    pub events: Vec<String>,
    pub empty_events: String,
}

/// 구조 근거 패널 표시 모델.
pub fn structure_view(fixtures: &Value, tf: &str) -> StructureView {
    let mut view = StructureView {
        visible: false,
        patterns_raw: Vec::new(),
        events_raw: Vec::new(),
        state: String::new(),
        choices: Vec::new(),
        selected: "auto".to_owned(),
        card_lines: Vec::new(),
        events: Vec::new(),
        empty_events: "기록된 사건 없음".to_owned(),
    };
    let Some(analysis) = fixtures.get("structure").and_then(|value| value.get("analysis")) else {
        return view;
    };
    if analysis.get("enabled") != Some(&Value::Bool(true)) || tf != "D" {
        return view;
    }
    if analysis.get("ruleVersion").and_then(Value::as_str) != Some("structure-evidence-d-v1") {
        return view;
    }
    view.visible = true;
    let reference = analysis.get("evaluatedThrough").and_then(Value::as_str).unwrap_or("");
    let patterns: Vec<Value> = analysis
        .get("patterns")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|pattern| within(pattern, reference))
        .collect();
    view.patterns_raw = patterns.clone();
    view.events_raw = analysis.get("events").and_then(Value::as_array).cloned().unwrap_or_default();
    view.state = if patterns.is_empty() {
        "확인된 후보가 아직 없습니다.".to_owned()
    } else {
        format!(
            "{} 기준 · 후보 {}개 · 기존 진입 판단에는 미반영",
            reference,
            patterns.len()
        )
    };
    view.choices.push(("auto".to_owned(), "최근 유효 구조".to_owned()));
    for pattern in &patterns {
        let name = structure_name(pattern);
        let state = structure_state_label(pattern);
        let historical = pattern.get("historical").and_then(Value::as_bool).unwrap_or(false);
        view.choices.push((
            pattern.get("patternId").and_then(Value::as_str).unwrap_or("").to_owned(),
            format!("{name} · {state}{}", if historical { " · 과거" } else { "" }),
        ));
    }
    let pattern = patterns
        .iter()
        .find(|pattern| {
            let state = pattern.get("lifecycleState").and_then(Value::as_str).unwrap_or("");
            !matches!(state, "failed" | "expired" | "invalidated")
        })
        .or_else(|| patterns.first());
    let Some(pattern) = pattern else {
        view.card_lines.push("이번 범위에서 확인된 구조 후보가 없습니다.".to_owned());
        return view;
    };
    view.selected = pattern.get("patternId").and_then(Value::as_str).unwrap_or("auto").to_owned();
    let evidence = pattern.get("evidence").cloned().unwrap_or(json!({}));
    let trend = evidence.get("priorTrend").cloned().unwrap_or(json!({}));
    let volume = evidence.get("breakoutVolume").cloned().unwrap_or(json!({}));
    let neckline = if pattern
        .get("neckline")
        .and_then(|neckline| neckline.get("flat"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        format!(
            "목선 {}",
            number_text(pattern.get("neckline").and_then(|neckline| neckline.get("atEvaluation")))
        )
    } else {
        let points = pattern
            .get("neckline")
            .and_then(|neckline| neckline.get("points"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let first = points.first().and_then(|point| point.get("price"));
        let second = points.get(1).and_then(|point| point.get("price"));
        format!("목선 {} → {}", number_text(first), number_text(second))
    };
    let state_text = structure_state_label(pattern);
    let historical = pattern.get("historical").and_then(Value::as_bool).unwrap_or(false);
    let paused = pattern.get("paused").and_then(Value::as_bool).unwrap_or(false);
    view.card_lines.push(format!(
        "{}{}{}",
        structure_name(pattern),
        state_text,
        if historical { " · 당시 기준" } else { "" }
    ) + if paused { " · 보류" } else { "" });
    view.card_lines.push(format!(
        "구간 {}봉 · {}",
        pattern
            .get("structureBars")
            .and_then(Value::as_i64)
            .map_or("—".to_owned(), |bars| bars.to_string()),
        neckline
    ));
    view.card_lines.push(format!(
        "확인 기준 {} · 무효 {}",
        number_text(pattern.get("triggerPriceAtEvaluation")),
        number_text(pattern.get("invalidationPrice"))
    ));
    view.card_lines.push(format!(
        "확인봉 거래량 {}배 ({}) · 선행 흐름 {} · 깊이 {}",
        number_text(volume.get("ratio")),
        volume_label(volume.get("status").and_then(Value::as_str)),
        trend_label(trend.get("direction").and_then(Value::as_str)),
        match evidence.get("depth").and_then(|depth| depth.get("pct")).and_then(Value::as_f64) {
            Some(pct) => format!("{:.1}%", pct),
            None => "—".to_owned(),
        }
    ));
    if let (Some(at_event), Some(at_evaluation)) = (
        pattern.get("triggerPriceAtEvent").and_then(Value::as_f64),
        pattern.get("triggerPriceAtEvaluation").and_then(Value::as_f64),
    ) {
        if (at_event - at_evaluation).abs() > f64::EPSILON {
            view.card_lines.push(format!(
                "확인 당시 기준 {} (현재 기준과 다름)",
                price_number(at_event)
            ));
        }
    }
    for reason in pattern
        .get("reasons")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(3)
    {
        view.card_lines.push(format!(
            "· {}",
            reason.get("text").and_then(Value::as_str).unwrap_or("")
        ));
    }
    for event in pattern
        .get("events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        view.events.push(format!(
            "{} · {}",
            as_string(event.get("effectiveBarTime")).unwrap_or_else(|| "—".to_owned()),
            event
                .get("eventType")
                .and_then(Value::as_str)
                .and_then(|kind| lookup(&STRUCTURE_EVENTS, kind))
                .unwrap_or_else(|| event.get("eventType").and_then(Value::as_str).unwrap_or("사건"))
        ));
    }
    view
}

fn structure_name(pattern: &Value) -> &'static str {
    pattern
        .get("type")
        .and_then(Value::as_str)
        .and_then(|kind| lookup(&STRUCTURE_NAMES, kind))
        .unwrap_or("구조 패턴")
}

fn structure_state_label(pattern: &Value) -> &'static str {
    pattern
        .get("lifecycleState")
        .and_then(Value::as_str)
        .and_then(|state| lookup(&STRUCTURE_STATES, state))
        .unwrap_or("상태 미상")
}

fn volume_label(status: Option<&str>) -> &'static str {
    match status {
        Some("supported") => "평균 이상",
        Some("weak") => "평균 이하",
        _ => "자료 부족",
    }
}

fn trend_label(direction: Option<&str>) -> &'static str {
    match direction {
        Some("up") => "상승",
        Some("down") => "하락",
        Some("flat") => "뚜렷하지 않음",
        _ => "자료 부족",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorRow {
    pub symbol: String,
    pub name: String,
    pub label: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorView {
    pub visible: bool,
    pub state: String,
    pub rows: Vec<MonitorRow>,
    pub events: Vec<String>,
    pub empty_events: String,
}

/// `monitor-panel.js::rowLabel`의 Rust 이식.
pub fn monitor_row_label(row: &Value, enabled: bool) -> String {
    if !enabled || row.get("enabled").and_then(Value::as_bool) != Some(true) {
        return "서버 감시 중지".to_owned();
    }
    let status = row.get("status").and_then(Value::as_str).unwrap_or("");
    let label = lookup(&MONITOR_ROW_LABELS, status).unwrap_or("감시 대기");
    let profile = if row.get("profile").and_then(Value::as_str) == Some("focus") {
        "집중 30초"
    } else {
        "일반 5분"
    };
    if status == "watching"
        && row.get("provisionalEligible").and_then(Value::as_bool) != Some(true)
    {
        return format!("{profile} · 이전 일봉 조회 · 현재 판단 보류");
    }
    format!("{profile} · {label}")
}

fn clock(iso: Option<&str>) -> String {
    match iso {
        Some(value) => fmt::clock(value),
        None => "—".to_owned(),
    }
}

/// 모니터 패널 표시 모델(상태·사건 표시만, 제어 호출 없음).
pub fn monitor_view(fixtures: &Value) -> MonitorView {
    let mut view = MonitorView {
        visible: false,
        state: String::new(),
        rows: Vec::new(),
        events: Vec::new(),
        empty_events: "최근 3개월 발생 기록 없음".to_owned(),
    };
    let Some(status) = fixtures.get("monitor").and_then(|monitor| monitor.get("status")) else {
        return view;
    };
    if status.get("enabled").and_then(Value::as_bool).is_none() {
        return view;
    }
    view.visible = true;
    let enabled = status.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let items = status.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut line = format!(
        "{} · {}/20종목 · 오류 {} · 마지막 성공 {} · 다음 예정 {}",
        if enabled { "감시 실행 중" } else { "감시 중지" },
        items.len(),
        status.get("errorCount").and_then(Value::as_i64).unwrap_or(0),
        clock(status.get("lastSuccessAt").and_then(Value::as_str)),
        clock(status.get("nextDueAt").and_then(Value::as_str)),
    );
    if let Some(interruption) = status.get("interruption").filter(|value| !value.is_null()) {
        line.push_str(&format!(
            " · 서버 중단 {} ~ {}",
            clock(interruption.get("fromAt").and_then(Value::as_str)),
            clock(interruption.get("resumedAt").and_then(Value::as_str))
        ));
    }
    view.state = line;
    for row in &items {
        view.rows.push(MonitorRow {
            symbol: row.get("symbol").and_then(Value::as_str).unwrap_or("").to_owned(),
            name: row.get("name").and_then(Value::as_str).unwrap_or("").to_owned(),
            label: monitor_row_label(row, enabled),
            title: format!(
                "원천 조회 {} · 다음 예정 {}",
                clock(row.get("lastSuccessAt").and_then(Value::as_str)),
                clock(row.get("nextDueAt").and_then(Value::as_str))
            ),
        });
    }
    // 사건은 원본처럼 3개월 창(원천 기준일/창 끝 중 늦은 값) 안만 표시한다.
    let events_response = fixtures.get("monitor").and_then(|monitor| monitor.get("events")).cloned().unwrap_or(json!({}));
    let window_ends = events_response.get("windowEnds").cloned().unwrap_or(json!({}));
    for event in events_response.get("events").and_then(Value::as_array).into_iter().flatten() {
        let symbol = event.get("symbol").and_then(Value::as_str).unwrap_or("");
        let item = items.iter().find(|row| row.get("symbol").and_then(Value::as_str) == Some(symbol));
        let source_date = item.and_then(|row| row.get("sourceDate")).and_then(Value::as_str);
        let window_end = window_ends.get(symbol).and_then(Value::as_str);
        let reference = [source_date, window_end]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or("");
        if !within(event, reference) {
            continue;
        }
        let event_type = event.get("type").and_then(Value::as_str).and_then(|kind| lookup(&PATTERN_NAMES, kind)).unwrap_or("—");
        let event_label = match event.get("eventType").and_then(Value::as_str) {
            Some("confirmed") => "종가 확인",
            Some("retested") => "돌파선 재확인",
            Some("failed") => "패턴 실패",
            Some("revised") => "원천 정정",
            other => other.unwrap_or("사건"),
        };
        let origin = if event.get("origin").and_then(Value::as_str) == Some("initial-history") {
            " · 초기 이력"
        } else {
            ""
        };
        view.events.push(format!(
            "{} · {} · {} · {}{origin}",
            symbol,
            event.get("confirmedBarTime").and_then(Value::as_str).unwrap_or(""),
            event_type,
            event_label
        ));
    }
    view
}

/// 3단계 표시 모델 묶음.
#[derive(Clone, Debug, PartialEq)]
pub struct Stage3 {
    pub pattern: PatternView,
    pub structure: StructureView,
    pub monitor: MonitorView,
    pub slots: Vec<(String, String)>,
    pub overlays: Vec<Value>,
}

pub fn parse_fixtures() -> Value {
    serde_json::from_str(STAGE3_FIXTURES).unwrap_or(json!({}))
}

pub fn build_stage3(fixtures: &Value, symbol: &str, tf: &str) -> Stage3 {
    let pattern = pattern_view(fixtures, symbol, tf);
    let structure = structure_view(fixtures, tf);
    let monitor = monitor_view(fixtures);
    let mut slots = Vec::new();
    if pattern.visible {
        slots.push(("patternStatus".to_owned(), pattern.status.clone()));
        slots.push(("patternLastEvent".to_owned(), pattern.last_event.clone()));
    } else {
        slots.push(("patternStatus".to_owned(), "이 주기·종목의 패턴 합성 응답이 없습니다. 실제 서버 연결은 통합 단계입니다.".to_owned()));
        slots.push(("patternLastEvent".to_owned(), "최근 돌파 기록 없음".to_owned()));
    }
    if structure.visible {
        slots.push(("structureEvidenceState".to_owned(), structure.state.clone()));
    } else {
        slots.push(("structureEvidenceState".to_owned(), "이 주기에서 병행 근거 합성 응답이 없습니다.".to_owned()));
    }
    if monitor.visible {
        slots.push(("monitorState".to_owned(), monitor.state.clone()));
    } else {
        slots.push(("monitorState".to_owned(), "모니터 합성 응답이 없습니다.".to_owned()));
    }
    Stage3 {
        overlays: pattern.overlays.clone(),
        pattern,
        structure,
        monitor,
        slots,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_start_matches_pattern_window() {
        assert_eq!(window_start("2026-09-04").as_deref(), Some("2026-06-04"));
        assert_eq!(window_start("2026-05-31").as_deref(), Some("2026-02-28"));
        assert_eq!(window_start("2024-03-31").as_deref(), Some("2023-12-31"));
        assert_eq!(window_start(""), None);
    }

    #[test]
    fn monitor_row_label_matches_original_examples() {
        let rows = parse_fixtures();
        let items = rows["monitor"]["status"]["items"].as_array().expect("items");
        assert_eq!(monitor_row_label(&items[0], true), "집중 30초 · 최근 일봉 확인 · 잠정");
        assert_eq!(monitor_row_label(&items[1], true), "서버 감시 중지");
        assert_eq!(monitor_row_label(&items[2], true), "일반 5분 · 다음 세션 대기");
        assert_eq!(monitor_row_label(&items[0], false), "서버 감시 중지");
    }

    #[test]
    fn overlays_use_public_schema_counts() {
        let fixtures = parse_fixtures();
        let overlays = build_overlays(&fixtures);
        assert_eq!(overlays.len(), 5, "polygon 2개+pole+수평 2개");
        assert_eq!(overlays[0].get("type").and_then(Value::as_str), Some("polygon"));
        assert_eq!(overlays[1].get("type").and_then(Value::as_str), Some("polygon"));
        assert!(overlays[0].get("hatch").is_some());
        assert_eq!(overlays[0]["hatch"]["spacing"], json!(20));
        assert_eq!(overlays[2].get("type").and_then(Value::as_str), Some("polyline"));
        assert!(overlays[0].get("points").is_some());
        assert!(overlays[0].get("fill").is_some());
    }
}
