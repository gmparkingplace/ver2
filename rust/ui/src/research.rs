//! 8d 연구 패널 표시 — 원본 `results/dashboard/research-panel.js`의 표시 계약 이식.
//!
//! `/api/research` 응답의 summary·coverage·metrics·analysis(요약·근거·경고)만 표시한다.
//! 실제 연구 서비스·DB는 호출하지 않으며, 새 계산·추정·가짜 데이터 없음.
//! 작업·가져오기는 원본 표시 상태만 옮긴다. 서비스 POST·가짜 실행은 만들지 않는다.
//! 표시 계약은 원본 페이지 2회 기록(`original-research.json`)과 0 비교한다.

use serde_json::Value;

pub const OFFLINE: &str =
    "분석 도구가 꺼져 있습니다. 터미널에서 python3 scripts/research_service.py --port 8765 를 실행하세요.";

/// 서비스 미연결 시 원본 경로 가져오기 안내. 실제 요청 없이 이 문구를 표시한다.
pub const PATH_OFFLINE: &str = "분석 서비스에 연결할 수 없어 경로 가져오기를 사용할 수 없습니다.";
pub const RUN_HINT: &str = "AI 분석 실행은 수집 자료를 재사용하고 Codex 사용량을 소모합니다(1~3분). 경로에서 불러오기는 기업 폴더의 정제 문서를 추가하며 PDF는 지원하지 않습니다.";
pub const ROOTS_EMPTY: &str = "기업 폴더 경로가 설정되지 않았습니다. tools/configure-import-roots.py로 허용 경로를 먼저 등록하세요.";

/// 원본 `renderJob`의 DOM 표시값. 서비스 연결이나 작업 실행 상태가 아니다.
#[derive(Clone, Debug, PartialEq)]
pub struct JobView {
    pub hidden: bool,
    pub status: String,
    pub run_disabled: bool,
    pub steps: Vec<JobStepView>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JobStepView {
    pub class_name: String,
    pub mark: String,
    pub text: String,
}

/// `renderJob(null)`은 숨기기만 한다. 초기·종목 변경 시 비워진 상태를 기준으로 반환한다.
/// 다른 종목 작업은 원본처럼 무시하며 호출자는 기존 DOM을 그대로 유지해야 한다.
pub fn job_view(job: Option<&Value>, selected_symbol: &str) -> Option<JobView> {
    let Some(job) = job.filter(|value| !value.is_null()) else {
        return Some(JobView {
            hidden: true,
            status: String::new(),
            run_disabled: false,
            steps: vec![],
        });
    };
    let symbol = job
        .get("ticker")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_uppercase();
    if !selected_symbol.is_empty() && symbol != selected_symbol.trim().to_uppercase() {
        return None;
    }
    let status = job.get("status").and_then(Value::as_str).unwrap_or("");
    let steps = job
        .get("steps")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let running = status == "running";
    let message = if status == "failed" {
        let error = job
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("알 수 없는 오류");
        let error = if error.contains("codex-not-installed")
            || error.contains("codex-command-missing")
        {
            "Codex CLI를 찾지 못했습니다. 터미널에서 codex --version으로 확인하거나 CHART_CODEX_COMMAND에 실행 파일 경로를 지정하세요."
        } else {
            error
        };
        format!("분석 실패: {error}")
    } else if running {
        let active = steps
            .iter()
            .find(|step| step.get("status").and_then(Value::as_str) == Some("running"));
        let label = active
            .map(|step| {
                format!(
                    " · {}",
                    step.get("label")
                        .and_then(Value::as_str)
                        .unwrap_or("undefined")
                )
            })
            .unwrap_or_default();
        format!("분석 중{label} …")
    } else {
        let run = job
            .get("runId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|id| format!(" · {id}"))
            .unwrap_or_default();
        format!("분석 완료{run}")
    };
    let steps = steps
        .iter()
        .map(|step| {
            let state = step
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("undefined");
            let mark = match state {
                "pending" => "대기",
                "running" => "진행",
                "done" => "완료",
                "failed" => "실패",
                other => other,
            };
            let label = step
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("undefined");
            JobStepView {
                class_name: format!("researchJobStep researchJobStep-{state}"),
                mark: mark.to_owned(),
                text: format!("{mark} {label}"),
            }
        })
        .collect();
    Some(JobView {
        hidden: false,
        status: message,
        run_disabled: running,
        steps,
    })
}

/// 서비스 동작은 수행하지 않고 원본 문구를 만드는 표시 전이.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OperationState<'a> {
    Offline,
    AnalysisStarting,
    AnalysisError(&'a str),
    FilesReading,
    FilesDone {
        documents: u64,
        excerpts: u64,
    },
    FilesError(&'a str),
    PathReading,
    PathDone {
        folder: &'a str,
        documents: u64,
        excerpts: u64,
    },
    PathError(&'a str),
    TooManyFiles,
    NoSymbol,
    PollError,
}

pub fn operation_status(state: OperationState<'_>) -> String {
    let error = |text: &str| {
        if text.is_empty() {
            "서비스 연결 실패".to_owned()
        } else {
            text.to_owned()
        }
    };
    match state {
        OperationState::Offline => OFFLINE.to_owned(),
        OperationState::AnalysisStarting => "분석을 시작하는 중이에요.".to_owned(),
        OperationState::AnalysisError(message) => {
            format!("분석을 시작하지 못했습니다: {}", error(message))
        }
        OperationState::FilesReading => "개인 자료를 읽는 중이에요.".to_owned(),
        OperationState::FilesDone {
            documents,
            excerpts,
        } => format!("개인 자료 {documents}건 · 문단 {excerpts}개를 불러왔습니다."),
        OperationState::FilesError(message) => {
            format!("개인 자료를 불러오지 못했습니다: {}", error(message))
        }
        OperationState::PathReading => "기업 폴더를 확인하는 중이에요.".to_owned(),
        OperationState::PathDone {
            folder,
            documents,
            excerpts,
        } => {
            format!("기업 폴더 {folder}에서 문서 {documents}건 · 문단 {excerpts}개를 불러왔습니다.")
        }
        OperationState::PathError(message) => {
            format!("기업 폴더를 불러오지 못했습니다: {}", error(message))
        }
        OperationState::TooManyFiles => "한 번에 100개까지만 불러올 수 있습니다.".to_owned(),
        OperationState::NoSymbol => "차트 종목을 먼저 선택하세요.".to_owned(),
        OperationState::PollError => {
            "분석 상태를 확인하지 못했습니다. 잠시 후 새로고침하세요.".to_owned()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MetricCell {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathCard {
    pub title: String,
    pub steps: Vec<String>,
    pub hints: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarketChip {
    pub label: String,
    pub strong: String,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScenarioCard {
    pub title: String,
    pub price: String,
    pub paragraphs: Vec<String>,
    pub multiple: String,
    pub details: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResearchView {
    pub status: String,
    pub as_of: String,
    pub metrics: Vec<MetricCell>,
    pub headline: String,
    pub summary: String,
    pub paths: Vec<PathCard>,
    pub limits: Vec<String>,
    pub hint: String,
    pub sources: String,
    pub body_hidden: bool,
    pub analysis_hidden: bool,
    pub limits_hidden: bool,
    pub market: Vec<MarketChip>,
    pub market_hidden: bool,
    pub zone_lines: Vec<String>,
    pub zone_hints: Vec<String>,
    pub zone_hidden: bool,
    pub scenarios_hidden: bool,
    pub scenarios_note: String,
    pub scenarios: Vec<ScenarioCard>,
    pub history_hidden: bool,
    pub history_lines: Vec<String>,
    pub mode: String,
}

fn text(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

fn number(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

/// JS `Number.toLocaleString('ko-KR',{maximumFractionDigits})` — 정수부 천 단위.
pub fn localized(value: f64, digits: usize) -> String {
    if !value.is_finite() {
        return "-".to_owned();
    }
    let negative = value < 0.0;
    let absolute = value.abs();
    let formatted = format!("{absolute:.digits$}");
    let (integer, fraction) = formatted
        .split_once('.')
        .unwrap_or((formatted.as_str(), ""));
    let mut grouped = String::new();
    for (index, ch) in integer.chars().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let integer: String = grouped.chars().rev().collect();
    let fraction = fraction.trim_end_matches('0');
    let mut out = integer;
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
    if negative {
        out.insert(0, '-');
    }
    out
}

/// 원본 `fmtValue`.
pub fn fmt_value(value: f64, unit: Option<&str>) -> String {
    if !value.is_finite() {
        return "-".to_owned();
    }
    match unit.unwrap_or("") {
        "%" => format!("{}%", localized(value, 2)),
        "USD/shares" => format!("${}", localized(value, 2)),
        "USD" => {
            let abs = value.abs();
            if abs >= 1e12 {
                format!("{}조 달러", localized(value / 1e12, 2))
            } else if abs >= 1e8 {
                format!("{}억 달러", localized(value / 1e8, 1))
            } else {
                format!("${}", localized(value.round(), 0))
            }
        }
        unit => format!("{} {}", localized(value, 2), unit),
    }
}

/// 원본 `fmtTime` — `YYYY-MM-DDTHH:MM`만 'YYYY-MM-DD HH:MM UTC'로 바꾼다.
pub fn fmt_time(value: Option<&Value>) -> String {
    let Some(value) = text(value) else {
        return String::new();
    };
    let bytes = value.as_bytes();
    if bytes.len() >= 16
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && value
            .get(11..13)
            .is_some_and(|part| part.chars().all(|ch| ch.is_ascii_digit()))
        && value.get(13..14) == Some(":")
        && value
            .get(14..16)
            .is_some_and(|part| part.chars().all(|ch| ch.is_ascii_digit()))
    {
        format!("{} {} UTC", &value[..10], &value[11..16])
    } else {
        value.to_owned()
    }
}

fn step_label(status: &str) -> &'static str {
    match status {
        "confirmed" => "확인",
        "assumed" => "가정",
        "missing" => "자료 없음",
        "contradicted" => "반대",
        _ => "",
    }
}

fn fmt_price(value: Option<&Value>) -> String {
    match value.and_then(Value::as_f64) {
        Some(value) => format!("${}", localized(value, 2)),
        None => "-".to_owned(),
    }
}

fn js_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        let text = format!("{value}");
        text
    }
}

fn signed(value: f64) -> String {
    format!(
        "{}{}%p",
        if value > 0.0 { "+" } else { "" },
        localized(value, 2)
    )
}

/// 원본 `renderMarket` + `renderChartSignal` — 응답의 market/chart만 읽는다.
fn market_chips(data: &Value) -> Vec<MarketChip> {
    let mut chips = Vec::new();
    let market = data.get("market");
    let vix_present = market
        .and_then(|market| market.get("vix"))
        .is_some_and(|vix| !vix.is_null());
    let short_present = market
        .and_then(|market| market.get("short_interest"))
        .is_some_and(|short| !short.is_null());
    if let Some(market) = market.filter(|market| market.is_object()) {
        if vix_present || short_present {
            if let Some(vix) = market.get("vix").filter(|vix| vix.is_object()) {
                let mut notes = Vec::new();
                if let Some(change) = vix.get("change_20d").and_then(Value::as_f64) {
                    notes.push(format!(
                        "20거래일 {}{}%",
                        if change > 0.0 { "+" } else { "" },
                        js_number(change)
                    ));
                }
                if let Some(percentile) = vix.get("percentile_1y").and_then(Value::as_f64) {
                    notes.push(format!("1년 {}%", js_number(percentile)));
                }
                chips.push(MarketChip {
                    label: "VIX".to_owned(),
                    strong: vix
                        .get("close")
                        .and_then(Value::as_f64)
                        .map(js_number)
                        .unwrap_or_else(|| "null".to_owned()),
                    note: notes.join(" · "),
                });
            }
            if let Some(relative) = market.get("relative").filter(|value| value.is_object()) {
                if let Some(excess) = relative
                    .get("excess")
                    .and_then(|excess| excess.get("63"))
                    .and_then(Value::as_f64)
                {
                    let year = relative
                        .get("excess")
                        .and_then(|excess| excess.get("252"))
                        .and_then(Value::as_f64);
                    chips.push(MarketChip {
                        label: "S&P 대비 3개월".to_owned(),
                        strong: signed(excess),
                        note: year
                            .map(|value| format!("12개월 {}", signed(value)))
                            .unwrap_or_default(),
                    });
                }
                if let Some(sector) = relative
                    .get("sector_excess")
                    .and_then(|excess| excess.get("63"))
                    .and_then(Value::as_f64)
                {
                    let year = relative
                        .get("sector_excess")
                        .and_then(|excess| excess.get("252"))
                        .and_then(Value::as_f64);
                    let etf = relative
                        .get("sector_etf")
                        .and_then(Value::as_str)
                        .unwrap_or("ETF");
                    chips.push(MarketChip {
                        label: format!("업종({etf}) 대비 3개월"),
                        strong: signed(sector),
                        note: year
                            .map(|value| format!("12개월 {}", signed(value)))
                            .unwrap_or_default(),
                    });
                }
            }
            if let Some(metrics) = market
                .get("valuation")
                .and_then(|valuation| valuation.get("metrics"))
                .and_then(Value::as_array)
            {
                let by_id = |id: &str| {
                    metrics
                        .iter()
                        .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
                };
                if let Some(pe) = by_id("pe-ttm") {
                    chips.push(MarketChip {
                        label: "주가수익비율".to_owned(),
                        strong: format!(
                            "{}배",
                            pe.get("value")
                                .and_then(Value::as_f64)
                                .map(js_number)
                                .unwrap_or_else(|| "null".to_owned())
                        ),
                        note: "최근 12개월".to_owned(),
                    });
                }
                if let Some(fcf) = by_id("fcf-yield-ttm") {
                    chips.push(MarketChip {
                        label: "잉여현금흐름 수익률".to_owned(),
                        strong: format!(
                            "{}%",
                            fcf.get("value")
                                .and_then(Value::as_f64)
                                .map(js_number)
                                .unwrap_or_else(|| "null".to_owned())
                        ),
                        note: "최근 12개월".to_owned(),
                    });
                }
                if let Some(cap) = by_id("market-cap")
                    .and_then(|item| item.get("value"))
                    .and_then(Value::as_f64)
                {
                    let text = if cap >= 1e12 {
                        format!("{}조 달러", localized(cap / 1e12, 2))
                    } else {
                        format!("{}억 달러", localized(cap / 1e8, 1))
                    };
                    chips.push(MarketChip {
                        label: "시가총액(근사)".to_owned(),
                        strong: text,
                        note: String::new(),
                    });
                }
            }
            if let Some(short) = market
                .get("short_interest")
                .filter(|short| short.is_object())
            {
                let shares = short.get("shares").and_then(Value::as_f64).unwrap_or(0.0);
                let strong = if shares >= 1e8 {
                    format!("{}억주", localized(shares / 1e8, 2))
                } else {
                    format!("{}만주", localized(shares / 1e4, 1))
                };
                let settlement = short
                    .get("settlement")
                    .and_then(Value::as_str)
                    .unwrap_or("undefined");
                let mut note = format!("결제일 {settlement}");
                if let Some(days) = short.get("days_to_cover").and_then(Value::as_f64) {
                    note.push_str(&format!(" · 커버 {}일", js_number(days)));
                }
                chips.push(MarketChip {
                    label: "공매도 잔고".to_owned(),
                    strong,
                    note,
                });
            }
        }
    }
    if let Some(chart) = data
        .get("chart")
        .filter(|chart| chart.get("available").and_then(Value::as_bool) == Some(true))
    {
        let verdict = chart.get("verdict").cloned().unwrap_or(Value::Null);
        let code = verdict.get("code").and_then(Value::as_str).unwrap_or("");
        let label = verdict
            .get("label")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty());
        let timeframe = chart.get("timeframe").and_then(Value::as_str).unwrap_or("");
        let as_of = chart.get("as_of").and_then(Value::as_str).unwrap_or("");
        chips.push(MarketChip {
            label: "차트 판단(기술적)".to_owned(),
            strong: format!("{} · {timeframe}", label.unwrap_or(code)),
            note: format!("{} 기준", as_of.get(..10).unwrap_or(as_of)),
        });
    }
    chips
}

fn zone_lines(zone: Option<&Value>) -> (Vec<String>, Vec<String>) {
    let Some(zone) = zone.filter(|zone| zone.is_object()) else {
        return (Vec::new(), Vec::new());
    };
    let mut lines = Vec::new();
    let price = |value: Option<&Value>| fmt_price(value);
    if let Some(technical) = zone.get("technical").filter(|value| value.is_object()) {
        lines.push(format!(
            "기술적 지지 {} ~ {}",
            price(technical.get("low")),
            price(technical.get("high"))
        ));
    }
    if let Some(valuation) = zone.get("valuation").filter(|value| value.is_object()) {
        lines.push(format!(
            "일률 배수 민감도 · 적정가 아님 {} ~ {}",
            price(valuation.get("low")),
            price(valuation.get("high"))
        ));
    }
    if let Some(psr) = zone.get("psr").filter(|value| value.is_object()) {
        if let Some(table) = psr.get("table").and_then(Value::as_array) {
            lines.push(format!(
                "현재 PSR {}",
                match psr.get("current").and_then(Value::as_f64) {
                    Some(current) => format!("{}배", js_number(current)),
                    None => "-".to_owned(),
                }
            ));
            let rows: Vec<String> = table
                .iter()
                .map(|row| {
                    format!(
                        "{}배 {}",
                        js_number(row.get("multiple").and_then(Value::as_f64).unwrap_or(0.0)),
                        price(row.get("price"))
                    )
                })
                .collect();
            lines.push(format!("PSR 배수: {}", rows.join(" · ")));
        }
    }
    if let Some(overlap) = zone.get("overlap").filter(|value| value.is_object()) {
        lines.push(format!(
            "겹치는 구간 {} ~ {}",
            price(overlap.get("low")),
            price(overlap.get("high"))
        ));
    }
    if zone.get("invalidation").and_then(Value::as_f64).is_some() {
        lines.push(format!(
            "무효화 기준 최근 10봉 저점 {} 이탈",
            price(zone.get("invalidation"))
        ));
    }
    let mut hints: Vec<String> = zone
        .get("assumptions")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .take(2)
                .filter_map(Value::as_str)
                .map(|text| format!("가정: {text}"))
                .collect()
        })
        .unwrap_or_default();
    let limitations: Vec<&str> = zone
        .get("limitations")
        .and_then(Value::as_array)
        .map(|items| items.iter().take(2).filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !limitations.is_empty() {
        hints.push(limitations.join(" "));
    }
    (lines, hints)
}

fn metric_text(value: f64, unit: Option<&str>) -> String {
    match unit.unwrap_or("") {
        "%" => format!("{}%", localized(value, 2)),
        "USD" => fmt_value(value, Some("USD")),
        _ => match unit {
            Some(unit) => format!("{} {}", localized(value, 2), unit),
            None => localized(value, 2),
        },
    }
}

fn num(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64)
}

/// 원본 `renderScenarios` — analysis.scenarios만 읽는다.
fn scenarios_view(analysis: &Value) -> (String, Vec<ScenarioCard>, bool) {
    let scenarios = analysis.get("scenarios").cloned().unwrap_or(Value::Null);
    let hidden = false;
    if scenarios.get("status").and_then(Value::as_str) != Some("ready") {
        let note = scenarios
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                "이전 분석에는 금액 시나리오가 없습니다. 저장된 사업 분석은 그대로 표시합니다."
                    .to_owned()
            });
        return (note, Vec::new(), hidden);
    }
    let reason = scenarios
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("");
    let note = format!(
        "미래 입력은 AI가 제시한 조건부 가정이며 사실·확정 목표가가 아닙니다. 산술은 서버가 재계산했습니다. {reason}"
    );
    let names = [("bear", "하락"), ("base", "기준"), ("bull", "상승")];
    let inputs = [
        ("revenue", "예상 연매출"),
        ("multiple", "평가 배수"),
        ("shares", "예상 희석후 주식수"),
        ("net_cash", "예상 순현금"),
        ("net_income", "예상 순이익"),
    ];
    let methods = [
        ("equity-sales", "예상 연매출 × PSR ÷ 희석후 주식수"),
        (
            "ev-sales",
            "(예상 연매출 × EV/매출 + 예상 순현금) ÷ 희석후 주식수",
        ),
        ("earnings", "예상 순이익 × P/E ÷ 희석후 주식수"),
    ];
    let lookup = |table: &[(&str, &str)], key: &str| -> String {
        table
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| (*value).to_owned())
            .unwrap_or_else(|| key.to_owned())
    };
    let cards = scenarios
        .get("cases")
        .and_then(Value::as_array)
        .map(|cases| {
            cases
                .iter()
                .map(|item| {
                    let id = item.get("id").and_then(Value::as_str).unwrap_or("");
                    let computed = item.get("computed").cloned().unwrap_or(Value::Null);
                    let title = format!(
                        "{} · {}",
                        lookup(&names, id),
                        item.get("title").and_then(Value::as_str).unwrap_or("")
                    );
                    let mut price = format!(
                        "{} · {} 평가 가정",
                        fmt_price(computed.get("price")),
                        item.get("horizon").and_then(Value::as_str).unwrap_or("")
                    );
                    if let Some(upside) = num(computed.get("upside_pct")) {
                        price.push_str(&format!(
                            " · 기준 주가 대비 {}{}%",
                            if upside > 0.0 { "+" } else { "" },
                            localized(upside, 1)
                        ));
                    }
                    let mut paragraphs: Vec<String> = Vec::new();
                    if let Some(text) = item.get("narrative").and_then(Value::as_str) {
                        paragraphs.push(text.to_owned());
                    }
                    for driver in item.get("drivers").and_then(Value::as_array).into_iter().flatten() {
                        if let Some(text) = driver.as_str() {
                            paragraphs.push(format!("전달 경로: {text}"));
                        }
                    }
                    if let Some(text) = item.get("method").and_then(Value::as_str) {
                        paragraphs.push(format!("계산: {}", lookup(&methods, text)));
                    }
                    let multiple_value = num(item.get("inputs").and_then(|inputs| inputs.get("multiple")))
                        .map(|value| format!("{}배", localized(value, 2)))
                        .unwrap_or_else(|| "NaN배".to_owned());
                    let current_multiple = num(computed.get("current_multiple"))
                        .map(|value| format!("{}배", localized(value, 2)))
                        .unwrap_or_else(|| "확인 불가".to_owned());
                    let multiple = format!("미래 적용 배수 {multiple_value} · 현재 비교 배수 {current_multiple}");
                    paragraphs.push(multiple.clone());
                    if let Some(counterfactual) = num(computed.get("counterfactual_price")) {
                        paragraphs.push(format!(
                            "같은 미래 실적에 현재 배수 유지 시 {} → 미래 배수 적용 {} · 배수 변화 기여 {}",
                            fmt_price(Some(&serde_json::json!(counterfactual))),
                            fmt_price(computed.get("price")),
                            fmt_price(computed.get("multiple_effect_price"))
                        ));
                    }
                    if let Some(rerating) = item.get("rerating").filter(|value| value.is_object()) {
                        if let Some(rationale) = rerating.get("rationale").and_then(Value::as_str) {
                            paragraphs.push(format!("재평가 가정: {rationale}"));
                        }
                        let catalysts: Vec<&str> = rerating
                            .get("catalysts")
                            .and_then(Value::as_array)
                            .map(|items| items.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        let risks: Vec<&str> = rerating
                            .get("risks")
                            .and_then(Value::as_array)
                            .map(|items| items.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        paragraphs.push(format!(
                            "배수 변화 조건: {} / 위험: {}",
                            catalysts.join(" · "),
                            risks.join(" · ")
                        ));
                    }
                    if let Some(text) = computed.get("rerating_note").and_then(Value::as_str) {
                        paragraphs.push(text.to_owned());
                    }
                    let mut details = Vec::new();
                    if let Some(basis) = computed.get("current_multiple_basis").filter(|value| value.is_object()) {
                        let id = basis.get("id").and_then(Value::as_str).unwrap_or("");
                        let period = basis
                            .get("denominator")
                            .and_then(|denominator| denominator.get("period"))
                            .or_else(|| basis.get("period"))
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!({}));
                        let sources: Vec<&str> = basis
                            .get("sources")
                            .and_then(Value::as_array)
                            .map(|items| items.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        details.push(format!(
                            "현재 배수의 관측 기준: {id} · 분모 기간 {} · 근거 {}",
                            serde_json::to_string(&period).unwrap_or_else(|_| "{}".to_owned()),
                            sources.join(", ")
                        ));
                    }
                    if let Some(rerating) = item.get("rerating").filter(|value| value.is_object()) {
                        let evidence: Vec<&str> = rerating
                            .get("evidence")
                            .and_then(Value::as_array)
                            .map(|items| items.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        details.push(format!("재평가 근거: {}", evidence.join(", ")));
                    }
                    for assumption in item.get("assumptions").and_then(Value::as_array).into_iter().flatten() {
                        let name = assumption.get("name").and_then(Value::as_str).unwrap_or("");
                        let unit = assumption.get("unit").and_then(Value::as_str);
                        let value = num(assumption.get("value")).unwrap_or(0.0);
                        let value_text = match unit {
                            Some("USD") => fmt_value(value, Some("USD")),
                            Some("shares") => format!("{}주", localized(value, 2)),
                            _ => format!("{}배", localized(value, 2)),
                        };
                        let rationale = assumption.get("rationale").and_then(Value::as_str).unwrap_or("");
                        let evidence: Vec<&str> = assumption
                            .get("evidence")
                            .and_then(Value::as_array)
                            .map(|items| items.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        details.push(format!(
                            "{} {value_text} (가정) · {rationale} · 근거 {}",
                            lookup(&inputs, name),
                            evidence.join(", ")
                        ));
                    }
                    let mut tail = Vec::new();
                    if let Some(text) = item.get("invalidation").and_then(Value::as_str) {
                        tail.push(format!("무효화: {text}"));
                    }
                    if let Some(text) = computed.get("note").and_then(Value::as_str) {
                        tail.push(text.to_owned());
                    }
                    let mut all_paragraphs = paragraphs.clone();
                    all_paragraphs.extend(tail.clone());
                    let details_summary = vec![format!("입력 가정과 근거")];
                    let _ = details_summary;
                    ScenarioCard {
                        title,
                        price,
                        paragraphs: all_paragraphs,
                        multiple,
                        details,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    (note, cards, hidden)
}

/// 원본 `renderHistory` — analysis.history만 읽는다.
fn history_view(analysis: &Value) -> (bool, Vec<String>) {
    let Some(history) = analysis.get("history").filter(|value| value.is_object()) else {
        return (true, Vec::new());
    };
    let mut lines = Vec::new();
    if let Some(compare) = history.get("compare").filter(|value| value.is_object()) {
        lines.push(format!(
            "완료 분석 {}회 · 직전 분석 {}",
            history
                .get("run_count")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            compare
                .get("previous_run_id")
                .and_then(Value::as_str)
                .unwrap_or("")
        ));
        if let Some(count) = compare.get("new_event_count").and_then(Value::as_i64) {
            if count != 0 {
                lines.push(format!("새 공시 {count}건"));
            }
        }
        for event in compare
            .get("new_events")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(3)
        {
            let headline = event.get("headline").and_then(Value::as_str).unwrap_or("");
            let published = event
                .get("published_at")
                .and_then(Value::as_str)
                .unwrap_or("");
            lines.push(format!(
                "  · {headline} ({})",
                published.get(..10).unwrap_or(published)
            ));
        }
        for change in compare
            .get("metric_changes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let label = change.get("label").and_then(Value::as_str).unwrap_or("");
            let unit = change.get("unit").and_then(Value::as_str);
            let previous = metric_text(num(change.get("previous")).unwrap_or(0.0), unit);
            let current = metric_text(num(change.get("current")).unwrap_or(0.0), unit);
            let delta_value = num(change.get("delta")).unwrap_or(0.0);
            let delta = metric_text(delta_value, unit);
            lines.push(format!(
                "  · {label}: {previous} → {current} ({}{delta})",
                if delta_value > 0.0 { "+" } else { "" }
            ));
        }
        if compare
            .get("new_event_count")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            == 0
            && compare
                .get("metric_changes")
                .and_then(Value::as_array)
                .map(Vec::is_empty)
                .unwrap_or(true)
        {
            lines.push("  · 직전 분석 이후 바뀐 공시·지표가 없습니다.".to_owned());
        }
    } else {
        lines.push("이전 완료 분석이 없습니다. 다음 분석부터 비교할 수 있습니다.".to_owned());
    }
    if let Some(due) = history
        .get("due_paths")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
    {
        lines.push(format!("검증 시점이 지난 경로 {}개", due.len()));
        for item in due {
            let claim = item.get("claim").and_then(Value::as_str).unwrap_or("");
            let verify_by = item.get("verify_by").and_then(Value::as_str).unwrap_or("");
            lines.push(format!("  · {claim} (기한 {verify_by})"));
        }
    }
    (false, lines)
}

pub fn loading(ticker: &str) -> ResearchView {
    ResearchView {
        status: format!("{ticker} 저장 자료를 확인하는 중이에요."),
        as_of: String::new(),
        metrics: Vec::new(),
        headline: String::new(),
        summary: String::new(),
        paths: Vec::new(),
        limits: Vec::new(),
        hint: String::new(),
        sources: String::new(),
        body_hidden: true,
        analysis_hidden: true,
        limits_hidden: true,
        market: Vec::new(),
        market_hidden: true,
        zone_lines: Vec::new(),
        zone_hints: Vec::new(),
        zone_hidden: true,
        scenarios_hidden: true,
        scenarios_note: String::new(),
        scenarios: Vec::new(),
        history_hidden: true,
        history_lines: Vec::new(),
        mode: "loading".to_owned(),
    }
}

/// `/api/research` 응답 표시. HTTP 오류·비정상 응답은 원본과 같이 OFFLINE 문구로 끝낸다.
pub fn build(payload: Option<&Value>, http_ok: bool, source: &str) -> ResearchView {
    let empty = ResearchView {
        status: OFFLINE.to_owned(),
        as_of: String::new(),
        metrics: Vec::new(),
        headline: String::new(),
        summary: String::new(),
        paths: Vec::new(),
        limits: Vec::new(),
        hint: String::new(),
        sources: String::new(),
        body_hidden: true,
        analysis_hidden: true,
        limits_hidden: true,
        market: Vec::new(),
        market_hidden: true,
        zone_lines: Vec::new(),
        zone_hints: Vec::new(),
        zone_hidden: true,
        scenarios_hidden: true,
        scenarios_note: String::new(),
        scenarios: Vec::new(),
        history_hidden: true,
        history_lines: Vec::new(),
        mode: "offline".to_owned(),
    };
    if !http_ok {
        return empty;
    }
    let Some(data) = payload else {
        return empty;
    };
    if data.get("error").is_some_and(|value| !value.is_null())
        || data.get("available").and_then(Value::as_bool) != Some(true)
    {
        // 원본 validSummary는 error/available:false 응답을 거부해 캐시가 없으면 OFFLINE으로
        // 끝난다. 단 `reason==='no-store'`만 별도 문구다.
        if data.get("reason").and_then(Value::as_str) == Some("no-store") {
            return ResearchView {
                status: "아직 수집된 자료가 없습니다. 터미널에서 공시 수집을 먼저 실행하세요."
                    .to_owned(),
                mode: "empty".to_owned(),
                ..empty
            };
        }
        return empty;
    }
    let ticker = text(data.get("ticker")).unwrap_or("");
    let coverage = data.get("coverage").cloned().unwrap_or(Value::Null);
    let count = |key: &str| coverage.get(key).and_then(Value::as_i64).unwrap_or(0);
    let source_label = match source {
        "service" => " · 분석 서비스",
        "builtin" => " · 내장 경로",
        _ => "",
    };
    let status = format!(
        "공시 {}건 · 사건 {}건 · 수치 {}건 · 발표 자료 {}문단을 확인했습니다.{source_label}",
        count("documents"),
        count("events"),
        count("facts"),
        count("excerpts")
    );
    let analysis = data.get("analysis").cloned().unwrap_or(Value::Null);
    let analysis_time = analysis.get("as_of").or_else(|| analysis.get("created_at"));
    let as_of = format!(
        "{ticker} · 자료 확인 시각 {}{} · 미국 주식 중장기 관점",
        fmt_time(data.get("as_of")),
        if analysis.is_object() {
            format!(" · 저장 분석 기준 {}", fmt_time(analysis_time))
        } else {
            String::new()
        }
    );
    let metrics: Vec<MetricCell> = data
        .get("metrics")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| MetricCell {
                    label: text(item.get("label")).unwrap_or("").to_owned(),
                    value: number(item.get("value"))
                        .map(|value| fmt_value(value, item.get("unit").and_then(Value::as_str)))
                        .unwrap_or_else(|| "-".to_owned()),
                })
                .collect()
        })
        .unwrap_or_default();
    let mut view = ResearchView {
        status,
        as_of,
        metrics,
        headline: String::new(),
        summary: String::new(),
        paths: Vec::new(),
        limits: Vec::new(),
        hint: String::new(),
        sources: String::new(),
        body_hidden: false,
        analysis_hidden: true,
        limits_hidden: true,
        market: Vec::new(),
        market_hidden: true,
        zone_lines: Vec::new(),
        zone_hints: Vec::new(),
        zone_hidden: true,
        scenarios_hidden: true,
        scenarios_note: String::new(),
        scenarios: Vec::new(),
        history_hidden: true,
        history_lines: Vec::new(),
        mode: "normal".to_owned(),
    };
    let mut hints: Vec<String> = Vec::new();
    if analysis.is_object() {
        view.headline = text(analysis.get("headline")).unwrap_or("").to_owned();
        view.summary = text(analysis.get("summary")).unwrap_or("").to_owned();
        for path in analysis
            .get("paths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let steps = path
                .get("steps")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .map(|step| {
                            format!(
                                "{} {}",
                                step_label(text(step.get("status")).unwrap_or("")),
                                text(step.get("step")).unwrap_or("")
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut path_hints = Vec::new();
            let assumptions = path
                .get("assumptions")
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                .unwrap_or_default();
            if !assumptions.is_empty() {
                path_hints.push(format!("가정: {}", assumptions.join(" · ")));
            }
            // 원본은 필드가 없으면 문자열 그대로 'undefined'를 표시한다.
            let verify_by = path
                .get("verify_by")
                .and_then(Value::as_str)
                .unwrap_or("undefined");
            let invalidation = path
                .get("invalidation")
                .and_then(Value::as_str)
                .unwrap_or("undefined");
            path_hints.push(format!("확인 기한 {verify_by} · 무효화: {invalidation}"));
            let index = view.paths.len() + 1;
            view.paths.push(PathCard {
                title: format!("{index}. {}", text(path.get("claim")).unwrap_or("")),
                steps,
                hints: path_hints,
            });
        }
        view.limits = analysis
            .get("limitations")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        view.limits_hidden = view.limits.is_empty();
        if let Some(warnings) = analysis.get("warnings").and_then(Value::as_array) {
            if !warnings.is_empty() {
                hints.push(format!(
                    "근거에 없는 수치 표현 {}건이 있어 검토가 필요합니다.",
                    warnings.len()
                ));
            }
        }
        if analysis
            .get("verification")
            .and_then(|verification| verification.get("ok"))
            .and_then(Value::as_bool)
            != Some(true)
        {
            hints.push("인용 검증에 실패한 분석입니다. 판단에 사용하지 마세요.".to_owned());
        }
        view.analysis_hidden = false;
    } else {
        hints.push("저장된 AI 분석이 없습니다. 근거 지표만 표시합니다.".to_owned());
    }
    if analysis.is_object() {
        let (note, cards, hidden) = scenarios_view(&analysis);
        view.scenarios_note = note;
        view.scenarios = cards;
        view.scenarios_hidden = hidden;
        let (history_hidden, history_lines) = history_view(&analysis);
        view.history_hidden = history_hidden;
        view.history_lines = history_lines;
    }
    view.hint = hints.join(" ");
    let forms: Vec<String> = data
        .get("filings")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let form = item.get("form").and_then(Value::as_str)?;
                    let published = item
                        .get("published_at")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    Some(format!("{} {}", form, published.get(..10).unwrap_or("")))
                })
                .collect()
        })
        .unwrap_or_default();
    view.market = market_chips(data);
    view.market_hidden = view.market.is_empty();
    let (zone_lines, zone_hints) = zone_lines(data.get("priceZone"));
    view.zone_hidden = zone_lines.is_empty();
    view.zone_lines = zone_lines;
    view.zone_hints = zone_hints;
    view.sources = if forms.is_empty() {
        String::new()
    } else {
        format!("최근 공시: {}", forms.join(", "))
    };
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_format_matches_original() {
        assert_eq!(fmt_value(18.42, Some("%")), "18.42%");
        assert_eq!(fmt_value(5120.0, Some("USD/shares")), "$5,120");
        assert_eq!(fmt_value(420_000_000_000.0, Some("USD")), "4,200억 달러");
        assert_eq!(fmt_value(1.2e12, Some("USD")), "1.2조 달러");
        assert_eq!(fmt_value(7.0, Some("USD")), "$7");
        assert_eq!(fmt_value(34.2, Some("%")), "34.2%");
    }

    #[test]
    fn time_format_matches_original() {
        assert_eq!(
            fmt_time(Some(&serde_json::json!("2026-09-03T12:00:00Z"))),
            "2026-09-03 12:00 UTC"
        );
        assert_eq!(
            fmt_time(Some(&serde_json::json!("2026-09-04"))),
            "2026-09-04"
        );
    }

    #[test]
    fn offline_and_empty_messages() {
        assert_eq!(build(None, false, "builtin").status, OFFLINE);
        let empty = build(
            Some(
                &serde_json::json!({"available": false, "reason": "no-store", "ticker": "X", "metrics": [], "analysis": null}),
            ),
            true,
            "builtin",
        );
        assert_eq!(
            empty.status,
            "아직 수집된 자료가 없습니다. 터미널에서 공시 수집을 먼저 실행하세요."
        );
        assert!(empty.body_hidden);
    }
}
