//! 원본 `scripts/horizontal_patterns.py`의 일봉·분봉 수평선 교차 엔진.
use crate::error::Error;
use crate::input::{
    decode_candles, decode_confirmed, validate_candles, BarTime, Candle, Direction, Timeframe,
};
use crate::levels::Levels;
use crate::math::{atr14, compensated_sum, retest_event, Displayed, Retest, RetestPattern};
use crate::segment::{split_segments, DataWarning};
use chart_market_store::revision;
use serde_json::{Map, Number, Value};
use std::collections::HashMap;

/// 일봉 규칙 식별자.
pub const RULE: &str = "horizontal-d-v1";

/// 원본 `pattern_profiles`의 두 프로필과, 원본이 거부하지 않는 기타 이름.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    #[default]
    Balanced,
    Legacy,
    Other,
}

impl Profile {
    /// 원본 수평선 엔진은 `legacy`만 특별히 보고 나머지 이름은 모두 같은
    /// 비레거시 경로로 보낸다.
    pub fn from_name(name: &str) -> Self {
        match name {
            "legacy" => Self::Legacy,
            "balanced" => Self::Balanced,
            _ => Self::Other,
        }
    }

    pub fn is_legacy(self) -> bool {
        self == Self::Legacy
    }
}

/// 원본 `horizontal_patterns.rule_version(timeframe)`.
pub fn rule_version(timeframe: Timeframe) -> String {
    if timeframe == Timeframe::D {
        RULE.into()
    } else {
        format!("horizontal-{}-v1", timeframe.as_str().to_ascii_lowercase())
    }
}

/// 원본 `horizontal_patterns.settings`.
pub fn settings(value: Option<&Value>) -> Result<Levels, Error> {
    Levels::from_json(value)
}

/// 원본 `revision(levels)[:16]`.
pub fn config_id(levels: &Levels) -> Result<String, Error> {
    levels.config_id()
}

/// 엔진 계산 입력. levels는 이미 검증된 값이어야 하며 `analyze`가 한 번 더 검사한다.
#[derive(Clone, Debug)]
pub struct Params<'a> {
    pub symbol: &'a str,
    pub timeframe: Timeframe,
    pub confirmed_through: Option<BarTime>,
    pub provisional: bool,
    pub levels: Levels,
    pub profile: Profile,
}

impl<'a> Params<'a> {
    pub fn new(
        symbol: &'a str,
        timeframe: Timeframe,
        confirmed_through: Option<BarTime>,
        provisional: bool,
        levels: Levels,
        profile: Profile,
    ) -> Self {
        Self {
            symbol,
            timeframe,
            confirmed_through,
            provisional,
            levels,
            profile,
        }
    }
}

/// JSON 입구. 원본 `analyze(candles, symbol, confirmed_through, provisional,
/// levels, timeframe, profile)`와 같은 값 순서와 오류 우선순위를 쓴다.
#[derive(Clone, Debug)]
pub struct JsonParams<'a> {
    pub symbol: &'a str,
    pub timeframe: &'a str,
    pub confirmed_through: Option<&'a Value>,
    pub provisional: bool,
    pub levels: Option<&'a Value>,
    pub profile: &'a str,
}

/// 원본 반환 객체와 같은 필드의 분석 결과.
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub symbol: String,
    pub timeframe: Timeframe,
    pub rule_version: String,
    pub levels: Levels,
    pub config_id: String,
    pub confirmed_through: Option<BarTime>,
    /// 호출자가 준 `confirmedThrough` 원문. 분봉의 123.0 같은 동등 표기를 보존한다.
    pub confirmed_through_value: Option<Value>,
    pub timeline: Vec<TimelineRow>,
    pub events: Vec<Event>,
    pub segment_count: Option<usize>,
    pub data_warnings: Vec<DataWarning>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineStatus {
    Ready,
    InsufficientData,
}

impl TimelineStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::InsufficientData => "insufficient-data",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimelineRow {
    pub bar_time: BarTime,
    pub confirmed: bool,
    pub status: TimelineStatus,
    pub levels: Vec<LevelView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LevelStatus {
    Forming,
    Confirmed,
    Paused,
    BreakoutPending,
}

impl LevelStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Forming => "forming",
            Self::Confirmed => "confirmed",
            Self::Paused => "paused",
            Self::BreakoutPending => "breakout-pending",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeEvidence {
    Confirmed,
    Insufficient,
}

impl VolumeEvidence {
    fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "volume-confirmed",
            Self::Insufficient => "volume-insufficient",
        }
    }
}

/// 타임라인의 수평선 한 줄. `patternId`는 교차가 있은 봉에만 붙는다.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelView {
    pub kind: &'static str,
    pub direction: Direction,
    pub boundary: Number,
    pub trigger_price: f64,
    pub invalidation_price: f64,
    pub atr14_previous: f64,
    pub rvol20_previous: Option<f64>,
    pub volume_evidence: VolumeEvidence,
    pub bar_time: BarTime,
    pub close: Number,
    pub status: LevelStatus,
    pub pattern_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Confirmed,
    Retested,
    Failed,
}

impl EventKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Retested => "retested",
            Self::Failed => "failed",
        }
    }
}

/// 확정·재시험·실패 사건. 원본처럼 `status`와 `eventType`이 같은 문자열이다.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub kind: &'static str,
    pub direction: Direction,
    pub boundary: Number,
    pub trigger_price: f64,
    pub invalidation_price: f64,
    pub atr14_previous: f64,
    pub rvol20_previous: Option<f64>,
    pub volume_evidence: VolumeEvidence,
    pub bar_time: BarTime,
    pub close: Number,
    pub status: EventKind,
    pub pattern_id: String,
    pub event_type: EventKind,
    pub confirmed_bar_time: BarTime,
    pub anchor_time: BarTime,
    pub rule_version: String,
    pub timeframe: Option<Timeframe>,
    pub event_id: String,
}

impl TimelineRow {
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("barTime".into(), self.bar_time.to_value());
        object.insert("confirmed".into(), Value::Bool(self.confirmed));
        object.insert("status".into(), Value::String(self.status.as_str().into()));
        object.insert(
            "levels".into(),
            Value::Array(self.levels.iter().map(LevelView::to_json).collect()),
        );
        Value::Object(object)
    }
}

impl LevelView {
    pub fn to_json(&self) -> Value {
        Value::Object(level_object_parts(
            self.kind,
            self.direction,
            &self.boundary,
            self.trigger_price,
            self.invalidation_price,
            self.atr14_previous,
            self.rvol20_previous,
            self.volume_evidence,
            self.bar_time,
            &self.close,
            self.status.as_str(),
            self.pattern_id.as_deref(),
        ))
    }
}

impl Event {
    pub fn to_json(&self) -> Value {
        let mut object = level_object_parts(
            self.kind,
            self.direction,
            &self.boundary,
            self.trigger_price,
            self.invalidation_price,
            self.atr14_previous,
            self.rvol20_previous,
            self.volume_evidence,
            self.bar_time,
            &self.close,
            self.status.as_str(),
            Some(&self.pattern_id),
        );
        object.insert(
            "eventType".into(),
            Value::String(self.event_type.as_str().into()),
        );
        object.insert(
            "confirmedBarTime".into(),
            self.confirmed_bar_time.to_value(),
        );
        object.insert("anchorTime".into(), self.anchor_time.to_value());
        object.insert(
            "ruleVersion".into(),
            Value::String(self.rule_version.clone()),
        );
        if let Some(timeframe) = self.timeframe {
            object.insert("timeframe".into(), Value::String(timeframe.as_str().into()));
        }
        object.insert("eventId".into(), Value::String(self.event_id.clone()));
        Value::Object(object)
    }

    fn from_template(
        template: &EventTemplate,
        kind: EventKind,
        bar_time: BarTime,
        close: Number,
        anchor_time: BarTime,
        rule: &str,
        timeframe: Timeframe,
    ) -> Result<Self, Error> {
        let event_id = digest(&Value::Array(vec![
            Value::String(template.pattern_id.clone()),
            Value::String(kind.as_str().into()),
            bar_time.to_value(),
            Value::String(rule.into()),
        ]))?;
        Ok(Self {
            kind: template.kind,
            direction: template.direction,
            boundary: template.boundary.clone(),
            trigger_price: template.trigger_price,
            invalidation_price: template.invalidation_price,
            atr14_previous: template.atr14_previous,
            rvol20_previous: template.rvol20_previous,
            volume_evidence: template.volume_evidence,
            bar_time,
            close,
            status: kind,
            pattern_id: template.pattern_id.clone(),
            event_type: kind,
            confirmed_bar_time: bar_time,
            anchor_time,
            rule_version: rule.into(),
            timeframe: (timeframe != Timeframe::D).then_some(timeframe),
            event_id,
        })
    }
}

impl Analysis {
    /// 원본 반환 객체와 같은 키 순서의 JSON.
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("symbol".into(), Value::String(self.symbol.clone()));
        object.insert(
            "timeframe".into(),
            Value::String(self.timeframe.as_str().into()),
        );
        object.insert(
            "ruleVersion".into(),
            Value::String(self.rule_version.clone()),
        );
        object.insert("levels".into(), self.levels.to_json());
        object.insert("configId".into(), Value::String(self.config_id.clone()));
        object.insert(
            "confirmedThrough".into(),
            self.confirmed_through_value.clone().unwrap_or_else(|| {
                self.confirmed_through
                    .map_or(Value::Null, BarTime::to_value)
            }),
        );
        object.insert(
            "timeline".into(),
            Value::Array(self.timeline.iter().map(TimelineRow::to_json).collect()),
        );
        object.insert(
            "events".into(),
            Value::Array(self.events.iter().map(Event::to_json).collect()),
        );
        if let Some(segment_count) = self.segment_count {
            object.insert("segmentCount".into(), Value::from(segment_count));
            object.insert(
                "dataWarnings".into(),
                Value::Array(
                    self.data_warnings
                        .iter()
                        .map(DataWarning::to_json)
                        .collect(),
                ),
            );
        }
        Value::Object(object)
    }
}

/// 원본 `analyze`의 순수 계산 입구.
pub fn analyze(candles: &[Candle], params: &Params<'_>) -> Result<Analysis, Error> {
    let levels = Levels::new(params.levels.support, params.levels.resistance)?;
    validate_candles(
        candles,
        params.confirmed_through,
        params.timeframe,
        params.symbol,
    )?;
    let rule = rule_version(params.timeframe);
    let config = levels.config_id()?;
    if let Some(set) = split_segments(
        candles,
        params.symbol,
        params.timeframe,
        params.confirmed_through,
        params.provisional,
        params.profile.is_legacy(),
    ) {
        let mut timeline = Vec::new();
        let mut events = Vec::new();
        let mut last = None;
        for segment in &set.segments {
            let mut part = analyze_core(
                &candles[segment.start..segment.end],
                params.symbol,
                segment.cutoff,
                segment.provisional,
                levels,
                params.timeframe,
                &rule,
                &config,
            )?;
            timeline.append(&mut part.timeline);
            events.append(&mut part.events);
            last = Some(part);
        }
        let mut output = last.ok_or(Error::IndexOutOfRange("segments"))?;
        output.confirmed_through = params.confirmed_through;
        output.confirmed_through_value = params.confirmed_through.map(BarTime::to_value);
        output.timeline = timeline;
        output.events = events;
        output.segment_count = Some(set.segments.len());
        output.data_warnings = set.warnings;
        Ok(output)
    } else {
        analyze_core(
            candles,
            params.symbol,
            params.confirmed_through,
            params.provisional,
            levels,
            params.timeframe,
            &rule,
            &config,
        )
    }
}

/// 원본 `analyze(candles, symbol, confirmed_through, provisional, levels,
/// timeframe, profile)`와 같은 위치 인자 순서의 얇은 입구.
pub fn analyze_values(
    candles: &[Value],
    symbol: &str,
    confirmed_through: Option<&Value>,
    provisional: bool,
    levels: Option<&Value>,
    timeframe: &str,
    profile: &str,
) -> Result<Value, Error> {
    analyze_json(
        candles,
        JsonParams {
            symbol,
            timeframe,
            confirmed_through,
            provisional,
            levels,
            profile,
        },
    )
}

/// JSON 봉·설정을 받아 원본과 같은 결과 객체를 반환한다.
pub fn analyze_json(candles: &[Value], params: JsonParams<'_>) -> Result<Value, Error> {
    let levels = Levels::from_json(params.levels)?;
    let timeframe = Timeframe::parse(params.timeframe)?;
    let rows = decode_candles(candles, timeframe, params.symbol)?;
    let confirmed_through = decode_confirmed(params.confirmed_through, timeframe)?;
    let mut analysis = analyze(
        &rows,
        &Params::new(
            params.symbol,
            timeframe,
            confirmed_through,
            params.provisional,
            levels,
            Profile::from_name(params.profile),
        ),
    )?;
    analysis.confirmed_through_value = params
        .confirmed_through
        .filter(|value| !value.is_null())
        .cloned();
    Ok(analysis.to_json())
}

#[derive(Clone, Debug)]
struct EventTemplate {
    kind: &'static str,
    direction: Direction,
    boundary: Number,
    boundary_f64: f64,
    trigger_price: f64,
    invalidation_price: f64,
    atr14_previous: f64,
    rvol20_previous: Option<f64>,
    volume_evidence: VolumeEvidence,
    bar_time: BarTime,
    pattern_id: String,
}

impl EventTemplate {
    fn from_view(view: &LevelView, boundary_f64: f64) -> Self {
        Self {
            kind: view.kind,
            direction: view.direction,
            boundary: view.boundary.clone(),
            boundary_f64,
            trigger_price: view.trigger_price,
            invalidation_price: view.invalidation_price,
            atr14_previous: view.atr14_previous,
            rvol20_previous: view.rvol20_previous,
            volume_evidence: view.volume_evidence,
            bar_time: view.bar_time,
            pattern_id: view
                .pattern_id
                .clone()
                .expect("확정된 수평선은 patternId를 가진다"),
        }
    }
}

#[derive(Clone, Debug)]
struct Active {
    template: EventTemplate,
    index: usize,
    retested: bool,
    failed: bool,
}

#[derive(Clone, Debug)]
struct Bound {
    kind: &'static str,
    direction: Direction,
    boundary: Number,
    line: f64,
}

#[allow(clippy::too_many_arguments)]
fn analyze_core(
    rows: &[Candle],
    symbol: &str,
    confirmed_through: Option<BarTime>,
    provisional: bool,
    levels: Levels,
    timeframe: Timeframe,
    rule: &str,
    config: &str,
) -> Result<Analysis, Error> {
    let atr = atr14(rows);
    let mut events = Vec::new();
    let mut active: Vec<Active> = Vec::new();
    let mut timeline = Vec::with_capacity(rows.len());
    let mut previous_triggers: HashMap<&'static str, f64> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        let time = row.time;
        let close = row.close_f64();
        let previous_close = if index == 0 {
            close
        } else {
            rows[index - 1].close_f64()
        };
        let confirmed = confirmed_through.is_some_and(|cutoff| time <= cutoff);
        let ready = index >= 20;
        let mut current = Vec::new();
        if ready {
            let atr_previous = atr[index - 1].ok_or(Error::InvalidOhlcv)?;
            if !atr_previous.is_finite() {
                return Err(Error::NonFiniteResult);
            }
            let mean =
                compensated_sum(rows[index - 20..index].iter().map(Candle::volume_f64)) / 20.0;
            let rvol = if mean > 0.0 {
                Some(row.volume_f64() / mean)
            } else {
                None
            };
            let volume_evidence = if rvol.is_some_and(|ratio| ratio >= 1.2) {
                VolumeEvidence::Confirmed
            } else {
                VolumeEvidence::Insufficient
            };
            let mut bounds = Vec::with_capacity(4);
            let (high_number, high_value) = window_high(&rows[index - 20..index]);
            bounds.push(Bound {
                kind: "prior-20-high",
                direction: Direction::Up,
                boundary: high_number,
                line: high_value,
            });
            let (low_number, low_value) = window_low(&rows[index - 10..index]);
            bounds.push(Bound {
                kind: "prior-10-low",
                direction: Direction::Down,
                boundary: low_number,
                line: low_value,
            });
            if let Some(resistance) = levels.resistance {
                bounds.push(Bound {
                    kind: "user-resistance",
                    direction: Direction::Up,
                    boundary: Number::from_f64(resistance).ok_or(Error::InvalidLevels)?,
                    line: resistance,
                });
            }
            if let Some(support) = levels.support {
                bounds.push(Bound {
                    kind: "user-support",
                    direction: Direction::Down,
                    boundary: Number::from_f64(support).ok_or(Error::InvalidLevels)?,
                    line: support,
                });
            }
            for bound in bounds {
                let sign = bound.direction.sign();
                let trigger_price = bound.line + sign * 0.1 * atr_previous;
                let invalidation_price = bound.line - sign * 0.1 * atr_previous;
                if !trigger_price.is_finite()
                    || !invalidation_price.is_finite()
                    || rvol.is_some_and(|ratio| !ratio.is_finite())
                {
                    return Err(Error::NonFiniteResult);
                }
                let crossed = previous_triggers.get(bound.kind).is_some_and(|old| {
                    sign * (close - trigger_price) > 0.0
                        && sign * (previous_close - trigger_price) <= 0.0
                        && sign * (previous_close - old) <= 0.0
                });
                let mut status = LevelStatus::Forming;
                let mut pattern_id = None;
                if crossed {
                    status = if confirmed {
                        LevelStatus::Confirmed
                    } else if provisional && index + 1 == rows.len() {
                        LevelStatus::BreakoutPending
                    } else {
                        LevelStatus::Paused
                    };
                    pattern_id = Some(digest(&Value::Array(vec![
                        Value::String(symbol.into()),
                        Value::String(timeframe.as_str().into()),
                        Value::String(bound.kind.into()),
                        Value::String(rule.into()),
                        if bound.kind.starts_with("user-") {
                            Value::Number(bound.boundary.clone())
                        } else {
                            Value::Null
                        },
                        time.to_value(),
                    ]))?);
                }
                let view = LevelView {
                    kind: bound.kind,
                    direction: bound.direction,
                    boundary: bound.boundary.clone(),
                    trigger_price,
                    invalidation_price,
                    atr14_previous: atr_previous,
                    rvol20_previous: rvol,
                    volume_evidence,
                    bar_time: time,
                    close: row.close.clone(),
                    status,
                    pattern_id: pattern_id.clone(),
                };
                if confirmed && pattern_id.is_some() {
                    let template = EventTemplate::from_view(&view, bound.line);
                    active.push(Active {
                        template: template.clone(),
                        index,
                        retested: false,
                        failed: false,
                    });
                    events.push(Event::from_template(
                        &template,
                        EventKind::Confirmed,
                        time,
                        row.close.clone(),
                        time,
                        rule,
                        timeframe,
                    )?);
                }
                current.push(view);
            }
            let mut next_triggers = HashMap::with_capacity(current.len());
            for view in &current {
                next_triggers.insert(view.kind, view.trigger_price);
            }
            previous_triggers = next_triggers;
        }
        if confirmed {
            for pattern in active.iter_mut() {
                let age = index - pattern.index;
                if !(1..=10).contains(&age) || pattern.failed {
                    continue;
                }
                let Some(retest) = retest_event(
                    RetestPattern {
                        direction: pattern.template.direction,
                        atr14_previous: pattern.template.atr14_previous,
                        retested: pattern.retested,
                    },
                    row,
                    Displayed {
                        boundary: pattern.template.boundary_f64,
                        trigger_price: pattern.template.trigger_price,
                        invalidation_price: pattern.template.invalidation_price,
                    },
                ) else {
                    continue;
                };
                let kind = match retest {
                    Retest::Failed => {
                        pattern.failed = true;
                        EventKind::Failed
                    }
                    Retest::Retested => {
                        pattern.retested = true;
                        EventKind::Retested
                    }
                };
                events.push(Event::from_template(
                    &pattern.template,
                    kind,
                    time,
                    row.close.clone(),
                    pattern.template.bar_time,
                    rule,
                    timeframe,
                )?);
            }
        }
        timeline.push(TimelineRow {
            bar_time: time,
            confirmed,
            status: if index >= 21 {
                TimelineStatus::Ready
            } else {
                TimelineStatus::InsufficientData
            },
            levels: current,
        });
    }
    Ok(Analysis {
        symbol: symbol.into(),
        timeframe,
        rule_version: rule.into(),
        levels,
        config_id: config.into(),
        confirmed_through,
        confirmed_through_value: confirmed_through.map(BarTime::to_value),
        timeline,
        events,
        segment_count: None,
        data_warnings: Vec::new(),
    })
}

fn window_high(rows: &[Candle]) -> (Number, f64) {
    let mut best = rows[0].high_f64();
    let mut selected = 0;
    for (index, row) in rows.iter().enumerate().skip(1) {
        let value = row.high_f64();
        if value > best {
            best = value;
            selected = index;
        }
    }
    (rows[selected].high.clone(), best)
}

fn window_low(rows: &[Candle]) -> (Number, f64) {
    let mut best = rows[0].low_f64();
    let mut selected = 0;
    for (index, row) in rows.iter().enumerate().skip(1) {
        let value = row.low_f64();
        if value < best {
            best = value;
            selected = index;
        }
    }
    (rows[selected].low.clone(), best)
}

fn digest(value: &Value) -> Result<String, Error> {
    revision(value).map_err(|error| Error::Revision(error.to_string()))
}

#[allow(clippy::too_many_arguments)]
fn level_object_parts(
    kind: &str,
    direction: Direction,
    boundary: &Number,
    trigger_price: f64,
    invalidation_price: f64,
    atr14_previous: f64,
    rvol20_previous: Option<f64>,
    volume_evidence: VolumeEvidence,
    bar_time: BarTime,
    close: &Number,
    status: &str,
    pattern_id: Option<&str>,
) -> Map<String, Value> {
    let mut object = Map::new();
    object.insert("type".into(), Value::String(kind.into()));
    object.insert("direction".into(), Value::String(direction.as_str().into()));
    object.insert("boundary".into(), Value::Number(boundary.clone()));
    object.insert("triggerPrice".into(), number_value(trigger_price));
    object.insert("invalidationPrice".into(), number_value(invalidation_price));
    object.insert("atr14Previous".into(), number_value(atr14_previous));
    object.insert(
        "rvol20Previous".into(),
        rvol20_previous.map_or(Value::Null, number_value),
    );
    object.insert(
        "volumeEvidence".into(),
        Value::String(volume_evidence.as_str().into()),
    );
    object.insert("barTime".into(), bar_time.to_value());
    object.insert("close".into(), Value::Number(close.clone()));
    object.insert("status".into(), Value::String(status.into()));
    if let Some(pattern_id) = pattern_id {
        object.insert("patternId".into(), Value::String(pattern_id.into()));
    }
    object
}

fn number_value(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}
