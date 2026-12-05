//! 8b 스크리너 패널 표시 — 원본 `results/dashboard/screener-panel.js`의 행/헤더/상태 이식.
//!
//! 판정은 8a `screener_model`이 한다. 이 모듈은 모델 결과·`/api/screener/frames` 응답을
//! 원본 DOM 표시 규칙(행 열·헤더 요약·뷰 카운트·정렬·빈/오류/미연결 문구)으로 조립만 한다.
//! 새 계산·추정 없음. 전략 판정은 검증된 `chart-entry-core`(원본 EntryModel 경계)를 호출한다.
//!
//! 미이식: 실제 차트 열기/일봉 받기 동작, 가상 스크롤(8종목 1페이지), 스크린리더 포커스.
//! 화면에는 버튼 텍스트만 원본과 같게 두고 동작은 연결하지 않는다(문서에 기록).

use serde_json::Value;

use crate::screener_model::{self, EntryContext, EntryDecision};

/// `screener-universe.js`의 고정 발굴 목록(8종목, 2026-12-01 기준).
pub const ASSETS: [(&str, &str, &str); 8] = [
    ("AEHR", "Aehr Test Systems", "stock"),
    ("CLMB", "Climb Global Solutions", "stock"),
    ("EVER", "EverQuote", "stock"),
    ("HLIO", "Helios Technologies", "stock"),
    ("TNC", "Tennant Company", "stock"),
    ("UPWK", "Upwork", "stock"),
    ("IJR", "iShares Core S&P Small-Cap ETF", "etf"),
    ("IWM", "iShares Russell 2000 ETF", "etf"),
];

pub const KIND_LABEL: [(&str, &str); 2] = [("stock", "개별 소형주"), ("etf", "소형주 ETF")];
pub const VIEW_LABEL: [(&str, &str); 4] = [
    ("match", "조건 충족"),
    ("pending", "판단 보류"),
    ("miss", "조건 불충족"),
    ("all", "전체"),
];
pub const DATA_ISSUE: [(&str, &str); 7] = [
    ("missing", "저장된 일봉이 없어요."),
    ("stale", "저장 일봉이 최근 마감일보다 오래됐어요."),
    ("unconfirmed", "기대일의 확정 일봉 또는 마감 후 재조회가 확인되지 않았어요."),
    ("calendar", "거래일을 확인할 수 없어요. 종목 판정을 보류합니다."),
    ("unsupported", "이 검색은 차트의 Yahoo 일봉 설정에서만 지원해요."),
    ("calendar-gap", "저장 일봉에 필요한 거래일이 빠져 있어요."),
    ("cache-error", "저장 자료를 읽거나 검증하지 못했어요."),
];
const ACCEPTED_PREPARE: [&str; 5] = ["missing", "stale", "unconfirmed", "cache-error", "calendar-gap"];
const CANDLE_ERRORS: [&str; 2] = ["candles-invalid", "candles-unsorted"];

fn lookup(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(name, _)| *name == key).map(|(_, value)| *value)
}

/// 원본 `priceText(symbol, price)`.
pub fn price_text(symbol: &str, price: Option<f64>) -> String {
    let Some(price) = price.filter(|value| value.is_finite()) else {
        return "—".to_owned();
    };
    let won = symbol.ends_with(".KS")
        || symbol.ends_with(".KQ")
        || matches!(symbol, "^KS11" | "^KQ11");
    let digits = if won {
        2
    } else if price < 10.0 {
        4
    } else {
        2
    };
    let number = format_localized(price, digits);
    if won {
        format!("{number}원")
    } else {
        format!("${number}")
    }
}

/// `toLocaleString('ko-KR',{maximumFractionDigits:n})` — 정수부 천 단위.
fn format_localized(value: f64, digits: usize) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let negative = value < 0.0;
    let absolute = value.abs();
    let formatted = format!("{absolute:.digits$}");
    let (integer, fraction) = formatted.split_once('.').unwrap_or((formatted.as_str(), ""));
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

/// 원본 `fmtClock`(브라우저 `toLocaleString("ko-KR",{hour12:false})`)의 결정적 이식.
/// 원본 오라클과 같은 실행 환경(Asia/Seoul)으로 고정해 오프셋을 +09:00으로 변환한다.
fn clock_local(iso: &str) -> String {
    if iso.is_empty() {
        return "—".to_owned();
    }
    let bytes = iso.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return crate::fmt::clock(iso);
    }
    let parse = |start: usize, end: usize| iso.get(start..end).and_then(|text| text.parse::<i64>().ok());
    let (Some(mut year), Some(mut month), Some(mut day), Some(mut hour), Some(minute), Some(second)) = (
        parse(0, 4), parse(5, 7), parse(8, 10), parse(11, 13), parse(14, 16), parse(17, 19),
    ) else {
        return crate::fmt::clock(iso);
    };
    let offset_minutes = if iso.ends_with('Z') {
        0
    } else if bytes.len() >= 25 && (bytes[19] == b'+' || bytes[19] == b'-') {
        let sign = if bytes[19] == b'-' { -1 } else { 1 };
        let hours = parse(20, 22).unwrap_or(0);
        let minutes = parse(23, 25).unwrap_or(0);
        sign * (hours * 60 + minutes)
    } else {
        0
    };
    let mut total = hour * 60 + minute + (9 * 60 - offset_minutes);
    while total < 0 {
        total += 24 * 60;
        day -= 1;
        if day < 1 {
            month -= 1;
            if month < 1 {
                month = 12;
                year -= 1;
            }
            day = days_in_month(year, month);
        }
    }
    while total >= 24 * 60 {
        total -= 24 * 60;
        day += 1;
        if day > days_in_month(year, month) {
            day = 1;
            month += 1;
            if month > 12 {
                month = 1;
                year += 1;
            }
        }
    }
    hour = total / 60;
    let minute = total % 60;
    format!("{year}. {month}. {day}. {hour}시 {minute}분 {second}초")
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 30,
    }
}

fn valid_code(code: &str) -> bool {
    if code.is_empty() || code.len() > 24 {
        return false;
    }
    let mut chars = code.chars();
    let first = chars.next().unwrap_or(' ');
    let first_ok = first.is_ascii_uppercase();
    first_ok && code.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || matches!(ch, '.' | '-' | '^'))
}

#[derive(Clone, Debug, PartialEq)]
pub struct RowView {
    pub symbol: String,
    pub status: String,
    pub strategy: String,
    pub head_symbol: String,
    pub head_small: String,
    pub price: String,
    pub ratio: String,
    pub basis: String,
    pub basis_small: Vec<String>,
    pub verdict: String,
    pub verdict_small: Vec<String>,
    pub action: String,
    pub review_ready: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ViewButton {
    pub view: String,
    pub text: String,
    pub pressed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelView {
    pub title: String,
    pub status: String,
    pub views: Vec<ViewButton>,
    pub options: String,
    pub notice_hidden: bool,
    pub notice: String,
    pub empty_hidden: bool,
    pub empty: String,
    pub table_hidden: bool,
    pub rows: Vec<RowView>,
    pub mode: String,
}

/// 검증된 `chart-entry-core`(원본 EntryModel 경계) 어댑터.
fn evaluate_entry(context: EntryContext) -> Option<EntryDecision> {
    let frame = context.frame.clone();
    let args = serde_json::json!({
        "index": context.index,
        "symbol": context.symbol,
        "tf": "D",
        "historical": true,
        "selected": context.selected,
        "mode": context.mode,
        "maxAtr": context.max_atr,
        "quote": Value::Null,
        "lastError": Value::Null,
        "enabled": false,
        "now": context.now,
    });
    let out = chart_entry_core::contract(&frame, &args).ok()?;
    let decision = out.get("setupDecision")?;
    Some(EntryDecision {
        code: decision.get("code").and_then(Value::as_str).unwrap_or("blocked").to_owned(),
        label: decision.get("label").and_then(Value::as_str).map(str::to_owned),
        reason: decision.get("reason").and_then(Value::as_str).map(str::to_owned),
    })
}

fn settings_id(settings: &Value) -> String {
    let family = settings.get("family").and_then(Value::as_str).unwrap_or("legacy");
    let selected_key = if family == "low" { "lowSelected" } else { "selected" };
    let mut selected: Vec<String> = settings
        .get(selected_key)
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    selected.sort();
    if family == "low" {
        serde_json::to_string(&serde_json::json!(["low", selected, settings.get("maxAtr").cloned().unwrap_or(serde_json::json!(0.5))])).unwrap_or_default()
    } else {
        serde_json::to_string(&serde_json::json!(["legacy", selected, settings.get("mode").and_then(Value::as_str).unwrap_or("all"), settings.get("maxAtr").cloned().unwrap_or(serde_json::json!(0.5))])).unwrap_or_default()
    }
}

pub fn derive_single(asset: (&str, &str, &str), raw: Option<&Value>, settings: &Value, now: f64, filters: &Value) -> Value {
    derive_row(asset, raw, settings, now, filters)
}

fn derive_row(asset: (&str, &str, &str), raw: Option<&Value>, settings: &Value, now: f64, filters: &Value) -> Value {
    let symbol = asset.0;
    // 요청 코드에 포함됐는데 응답에 없으면 원본 derive는 cache-error로 채운다.
    let raw_value = raw.cloned().unwrap_or_else(|| serde_json::json!({"symbol": symbol, "status": "cache-error", "frame": null}));
    let asset_value = serde_json::json!({"symbol": symbol, "name": asset.1, "kind": asset.2});
    let mut record = screener_model::evaluate(
        Some(&asset_value),
        Some(&raw_value),
        Some(filters),
        Some(settings),
        &mut |context| evaluate_entry(context),
        Some(now),
    );
    let data_status = raw_value.get("status").and_then(Value::as_str).unwrap_or("missing");
    if let Some(explanation) = lookup(&DATA_ISSUE, data_status) {
        record["reason"] = serde_json::json!(explanation);
        record["reasons"] = serde_json::json!([explanation]);
    } else if data_status == "invalid" {
        record["reason"] = serde_json::json!("지원하는 종목 코드 형식이 아니에요.");
        record["reasons"] = serde_json::json!(["지원하는 종목 코드 형식이 아니에요."]);
    }
    let basis = record.get("basis").and_then(Value::as_str).unwrap_or("").to_owned();
    if let Some(review) = record.get_mut("reviewFrame").filter(|value| value.is_object()) {
        review["name"] = serde_json::json!(asset.1);
        review["tf"] = serde_json::json!("D");
        review["confirmed"] = serde_json::json!(true);
        review["snapshotEligible"] = serde_json::json!(false);
        review["sourceDate"] = serde_json::json!(basis);
        review["marketAsOf"] = serde_json::json!(basis);
    }
    record["dataStatus"] = serde_json::json!(data_status);
    record["group"] = Value::Null;
    record
}

fn can_prepare(row: &Value) -> bool {
    let status = row.get("status").and_then(Value::as_str).unwrap_or("");
    let symbol = row.get("symbol").and_then(Value::as_str).unwrap_or("");
    let data_status = row.get("dataStatus").and_then(Value::as_str).unwrap_or("");
    let reason_code = row.get("reasonCode").and_then(Value::as_str).unwrap_or("");
    status == "pending"
        && row.get("reviewFrame").is_none_or(Value::is_null)
        && valid_code(symbol)
        && (ACCEPTED_PREPARE.contains(&data_status)
            || (data_status == "ready" && CANDLE_ERRORS.contains(&reason_code)))
}

fn row_view(row: &Value) -> RowView {
    let symbol = row.get("symbol").and_then(Value::as_str).unwrap_or("").to_owned();
    let name = row.get("name").and_then(Value::as_str).unwrap_or("");
    let kind = row.get("kind").and_then(Value::as_str).unwrap_or("stock");
    let group = row.get("group").and_then(Value::as_str).unwrap_or("");
    let head_small = [name, lookup(&KIND_LABEL, kind).unwrap_or("관심종목"), group]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let close = row.get("close").and_then(Value::as_f64);
    let ratio = row.get("volumeRatio").and_then(Value::as_f64);
    let basis = row.get("basis").and_then(Value::as_str).unwrap_or("");
    let expected = row.get("expectedDate").and_then(Value::as_str).unwrap_or("");
    let source = row.get("source").and_then(Value::as_str).unwrap_or("");
    let fetched = row.get("fetchedAt").and_then(Value::as_str);
    let mut basis_small = Vec::new();
    if !expected.is_empty() && expected != basis {
        basis_small.push(format!("기대일 {expected}"));
    }
    if source == "yfinance" {
        basis_small.push("Yahoo Finance".to_owned());
    }
    if let Some(fetched) = fetched {
        basis_small.push(format!("수집 {}", clock_local(fetched)));
    }
    let status_label = row.get("statusLabel").and_then(Value::as_str).unwrap_or("판단 보류");
    let reasons: Vec<String> = row
        .get("reasons")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let mut verdict_small: Vec<String> = reasons;
    let strategy_active = row
        .get("conditions")
        .and_then(|conditions| conditions.get("strategy"))
        .and_then(|strategy| strategy.get("active"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(label) = row.get("strategyLabel").and_then(Value::as_str) {
        if !strategy_active {
            verdict_small.push(format!("전략 · {label}"));
        }
    }
    let review_ready = row.get("reviewFrame").is_some_and(|value| !value.is_null());
    let action = if review_ready {
        "차트 보기".to_owned()
    } else if can_prepare(row) {
        "일봉 받기".to_owned()
    } else {
        "—".to_owned()
    };
    RowView {
        symbol,
        status: row.get("status").and_then(Value::as_str).unwrap_or("pending").to_owned(),
        strategy: row.get("strategyCode").and_then(Value::as_str).unwrap_or("").to_owned(),
        head_symbol: row.get("symbol").and_then(Value::as_str).unwrap_or("").to_owned(),
        head_small,
        price: price_text(row.get("symbol").and_then(Value::as_str).unwrap_or(""), close),
        ratio: ratio
            .map(|value| format!("{}배", format_localized(value, 4)))
            .unwrap_or_else(|| "—".to_owned()),
        basis: if basis.is_empty() { "—".to_owned() } else { basis.to_owned() },
        basis_small,
        verdict: status_label.to_owned(),
        verdict_small,
        action,
        review_ready,
    }
}

fn rule_text(settings: &Value) -> String {
    let family = settings.get("family").and_then(Value::as_str).unwrap_or("legacy");
    let low = family == "low";
    let selected: Vec<String> = settings
        .get(if low { "lowSelected" } else { "selected" })
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let mode = settings.get("mode").and_then(Value::as_str).unwrap_or("all");
    let relation = if low || mode == "any" { "중 하나" } else { "모두" };
    let max_atr = settings.get("maxAtr").and_then(Value::as_f64).unwrap_or(0.5);
    format!(
        "{} {}{} · 추격 폭 {} ATR",
        if low { "저점 매수" } else { "추세추종" },
        if selected.is_empty() { "선택 없음".to_owned() } else { selected.join("·") },
        if selected.len() > 1 { format!(" {relation}") } else { String::new() },
        screener_model::js_number_text(max_atr)
    )
}

/// 원본 `setResult`/`render`의 표시 부분. `frames`는 `/api/screener/frames` 응답
/// (`{rows, checkedAt}`), `offline`은 서버 미연결, `error`는 오류 봉투(HTTP 상태·종류).
pub fn build(
    settings: &Value,
    frames: Option<&Value>,
    offline: bool,
    error: Option<(u16, Option<String>)>,
    now: f64,
    filters: &Value,
    requested_view: Option<&str>,
    sort_key: &str,
    direction: &str,
) -> PanelView {
    let total_assets = ASSETS.len();
    let mut view = PanelView {
        title: "종목 스크리너".to_owned(),
        status: String::new(),
        views: Vec::new(),
        options: format!(
            "고정 발굴 목록 · 관심종목 제외 후 {total_assets}종목 · 차트 전략: {}",
            rule_text(settings)
        ),
        notice_hidden: true,
        notice: String::new(),
        empty_hidden: false,
        empty: "대상과 조건을 선택하고 검색을 눌러 주세요.".to_owned(),
        table_hidden: true,
        rows: Vec::new(),
        mode: "initial".to_owned(),
    };
    if offline {
        view.mode = "offline".to_owned();
        view.notice_hidden = false;
        view.notice = "로컬 서버에 연결돼야 저장 일봉을 검색할 수 있어요. 앱을 다시 열어 주세요.".to_owned();
        return view;
    }
    if let Some((status, _kind)) = error {
        view.mode = "error".to_owned();
        view.notice_hidden = false;
        view.notice = if status == 404 {
            "스크리너 자료를 읽으려면 차트 보조기를 완전히 종료한 뒤 다시 실행해 주세요.".to_owned()
        } else {
            "저장 일봉을 검색하지 못했어요. 잠시 뒤 검색을 다시 눌러 주세요.".to_owned()
        };
        return view;
    }
    let Some(frames) = frames else {
        return view;
    };
    view.mode = "result".to_owned();
    let checked_at = frames.get("checkedAt").and_then(Value::as_str).unwrap_or("");
    let received: Vec<Value> = frames
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let rows: Vec<Value> = ASSETS
        .iter()
        .map(|asset| {
            let raw = received.iter().find(|row| {
                row.get("symbol").and_then(Value::as_str).map(|symbol| symbol.to_uppercase()) == Some(asset.0.to_owned())
            });
            derive_row(*asset, raw, settings, now, filters)
        })
        .collect();
    let count = |status: &str| rows.iter().filter(|row| row.get("status").and_then(Value::as_str) == Some(status)).count();
    let match_count = count("match");
    let miss_count = count("miss");
    let pending_count = count("pending");
    let total = rows.len();
    let checked = match_count + miss_count;
    view.status = format!(
        "미국 발굴 목록 · 전체 등록 {total}종목 · 현재 페이지 {total}종목 · 판정 {checked} · 충족 {match_count} · 불충족 {miss_count} · 보류 {pending_count} · 검색 {}",
        if checked_at.is_empty() { "—".to_owned() } else { clock_local(checked_at) }
    );
    let auto_view = if match_count > 0 { "match" } else if pending_count > 0 { "pending" } else { "miss" };
    let default_view = requested_view.unwrap_or(auto_view);
    view.views = ["match", "pending", "miss", "all"]
        .iter()
        .map(|key| {
            let label = lookup(&VIEW_LABEL, key).unwrap_or(key);
            let value = if *key == "all" { total } else { count(key) };
            ViewButton { view: (*key).to_owned(), text: format!("{label} {value}"), pressed: *key == default_view }
        })
        .collect();
    let filtered: Vec<Value> = rows
        .iter()
        .filter(|row| row.get("status").and_then(Value::as_str) == Some(default_view))
        .cloned()
        .collect();
    let sorted = screener_model::sort_rows(&filtered, sort_key, direction);
    if sorted.is_empty() {
        view.empty = if default_view == "match" {
            format!("조건을 충족한 종목이 없어요.{}", if pending_count > 0 { " 자료가 없는 종목은 판단 보류에서 확인하세요." } else { "" })
        } else {
            format!("{}에 해당하는 종목이 없어요.", lookup(&VIEW_LABEL, default_view).unwrap_or(default_view))
        };
        view.empty_hidden = false;
    } else {
        view.table_hidden = false;
        view.empty_hidden = true;
        view.rows = sorted.iter().map(row_view).collect();
    }
    let _ = settings_id(settings);
    view
}

#[allow(dead_code)]
fn clock_or_dash(value: &str) -> String {
    if value.is_empty() { "—".to_owned() } else { clock_local(value) }
}

/// 복기 차트 표시 계약(원본 `openScreenerReview`의 표시 문구). 차트 자체는 렌더러
/// 공개 API로 그리고, 이 모듈은 텍스트·기준 인덱스만 계산한다.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewView {
    pub symbol: String,
    pub name: String,
    pub basis: String,
    pub basis_index: usize,
    pub basis_close: Option<f64>,
    pub basis_line: String,
    pub past_text: String,
    pub sym_title: String,
    pub status_line: String,
    pub reason_line: String,
    pub next_line: String,
    pub open_label: String,
    pub candle_count: usize,
    pub lines: Vec<(String, usize)>,
    pub marks: Vec<(String, usize)>,
}

pub fn review_view(name: &str, frame: &Value) -> Option<ReviewView> {
    let symbol = frame.get("symbol").and_then(Value::as_str)?.to_owned();
    let candles = frame.get("candles").and_then(Value::as_array)?;
    if candles.is_empty() {
        return None;
    }
    let basis = frame.get("lastConfirmedTime").and_then(Value::as_str)?.to_owned();
    let basis_index = candles
        .iter()
        .position(|candle| candle.get("time").and_then(Value::as_str) == Some(basis.as_str()))?;
    let basis_close = candles[basis_index].get("close").and_then(Value::as_f64);
    let fetched_at = frame.get("fetchedAt").and_then(Value::as_str).unwrap_or("");
    let (label, reason, next) = crate::panels::observation_slots(frame, &symbol, "D")?;
    let lines = ["sma20", "sma60"]
        .iter()
        .map(|key| {
            let count = frame
                .get("lines")
                .and_then(|lines| lines.get(key))
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            ((*key).to_owned(), count)
        })
        .collect();
    let marks = ["A", "B", "C", "F"]
        .iter()
        .map(|key| {
            let count = frame
                .get("marks")
                .and_then(|marks| marks.get(key))
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            ((*key).to_owned(), count)
        })
        .collect();
    Some(ReviewView {
        symbol: symbol.clone(),
        name: name.to_owned(),
        basis: basis.clone(),
        basis_index,
        basis_close,
        basis_line: format!(
            "스크리너 복기 · 검색 기준 {} · Yahoo 확정 일봉 · 수집 {}",
            crate::fmt::time(frame.get("lastConfirmedTime")),
            clock_local(fetched_at)
        ),
        past_text: format!(
            "스크리너에서 사용한 일봉은 {}까지예요. 현재 판단이 아니에요.",
            crate::fmt::time(frame.get("lastConfirmedTime"))
        ),
        sym_title: name.to_owned(),
        status_line: format!("{label} · 과거 기준 분석 · 당시 조건 비교"),
        reason_line: reason,
        next_line: if next.starts_with("다음 확인:") { next } else { format!("다음 확인: {next}") },
        open_label: "스크리너로 돌아가기".to_owned(),
        candle_count: candles.len(),
        lines,
        marks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_text_matches_recorded_rule() {
        assert_eq!(price_text("AEHR", Some(119.2)), "$119.2");
        assert_eq!(price_text("AEHR", Some(9.87654)), "$9.8765");
        assert_eq!(price_text("005930.KS", Some(257750.0)), "257,750원");
        assert_eq!(price_text("AEHR", None), "—");
    }

    #[test]
    fn localized_ratio_matches_recorded_rule() {
        assert_eq!(format_localized(1.4705882352941178, 4), "1.4706");
        assert_eq!(format_localized(1234.0, 2), "1,234");
    }
}
