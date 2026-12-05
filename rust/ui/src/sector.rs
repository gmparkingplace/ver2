//! 7단계 섹터 탐색기(v2) 표시 모델 — 원본 `results/dashboard/sector-explorer.js` 이식.
//!
//! 계산하지 않는다. `/api/sector-explorer/v2/catalog|overview|node` 응답의 필드와
//! 원본 표시 규칙(라벨·상태·정렬·퍼센트·기준선)만 옮긴다. 표시 계약은 원본 페이지
//! 2회 기록(`verification/record-original-sector.py`, `original-sector.json`)과
//! 허용오차 0으로 대조한다.

use serde_json::Value;

use crate::fmt::clock;

pub const SECTOR_FIXTURES: &str = include_str!("../verification/sector-fixtures.json");

pub const DATA_LABELS: [(&str, &str); 9] = [
    ("ready", "확정 자료 있음"),
    ("missing", "저장 일봉 없음"),
    ("stale", "저장 일봉 오래됨"),
    ("unconfirmed", "일봉 확정 대기"),
    ("calendar", "거래일 확인 불가"),
    ("calendar-gap", "거래일 누락"),
    ("unsupported", "Yahoo 일봉 설정 필요"),
    ("cache-error", "저장 자료 오류"),
    ("insufficient", "일봉 이력 부족"),
];

pub const STATE_LABELS: [(&str, &str); 6] = [
    ("leading", "선도"),
    ("recovering", "회복 관찰"),
    ("neutral", "중립"),
    ("weakening", "약화"),
    ("lagging", "부진 지속"),
    ("insufficient", "평가 부족"),
];

fn label(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(name, _)| *name == key).map(|(_, value)| *value)
}

fn number(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|value| value.is_finite())
}

/// 원본 `pct` — `(signed&&v>0?'+':'')+(v*100).toFixed(2)+unit`.
fn pct(value: Option<f64>, unit: &str, signed: bool) -> String {
    match value {
        Some(value) => {
            let sign = if signed && value > 0.0 { "+" } else { "" };
            format!("{sign}{:.2}{unit}", value * 100.0)
        }
        None => "—".to_owned(),
    }
}

fn clock_or_dash(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .map(|text| clock(text))
        .unwrap_or_else(|| "—".to_owned())
}

#[derive(Clone, Debug, PartialEq)]
pub struct SectorRow {
    pub node_id: String,
    pub class: String,
    pub button: String,
    pub aria: String,
    pub status: String,
    pub extra: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SectorList {
    pub basis: String,
    pub notice: String,
    pub quick: String,
    pub rows: Vec<SectorRow>,
    pub empty: String,
}

fn metric_label(etf: Option<&Value>, overview: Option<&Value>) -> String {
    let Some(etf) = etf else {
        return "평가 보류".to_owned();
    };
    if etf.get("metricStatus").and_then(Value::as_str) == Some("ready") {
        return etf
            .get("value")
            .and_then(|value| value.get("state"))
            .and_then(Value::as_str)
            .and_then(|state| label(&STATE_LABELS, state))
            .unwrap_or("평가 보류")
            .to_owned();
    }
    let data_ready = etf.get("dataStatus").and_then(Value::as_str) == Some("ready");
    let benchmark_ready = overview
        .and_then(|overview| overview.get("benchmark"))
        .and_then(|benchmark| benchmark.get("dataStatus"))
        .and_then(Value::as_str)
        == Some("ready");
    if data_ready && !benchmark_ready {
        return "IWM 비교 보류".to_owned();
    }
    match etf.get("reason").and_then(Value::as_str) {
        Some("engine-not-installed") => "Rust 계산기 미설치".to_owned(),
        _ if etf.get("metricStatus").and_then(Value::as_str) == Some("unavailable") => {
            "비교 계산 불가".to_owned()
        }
        _ => "평가 보류".to_owned(),
    }
}

fn row_state(row: Option<&Value>, overview: Option<&Value>) -> String {
    let Some(row) = row else {
        return "자료 미확인".to_owned();
    };
    if row.get("dataStatus").and_then(Value::as_str) != Some("ready") {
        return row
            .get("dataStatus")
            .and_then(Value::as_str)
            .and_then(|status| label(&DATA_LABELS, status))
            .unwrap_or("자료 미확인")
            .to_owned();
    }
    let benchmark_ready = overview
        .and_then(|overview| overview.get("benchmark"))
        .and_then(|benchmark| benchmark.get("dataStatus"))
        .and_then(Value::as_str)
        == Some("ready");
    if !benchmark_ready {
        return "IWM 비교 보류".to_owned();
    }
    metric_label(Some(row), overview)
}

/// 원본 `renderList()`의 표시 부분(검색·펼치기·감시 상태·포커스는 미이식).
pub fn build_list(catalog: Option<&Value>, overview: Option<&Value>, notice: &str) -> SectorList {
    let mut list = SectorList {
        basis: String::new(),
        notice: notice.to_owned(),
        quick: "확인 0/11".to_owned(),
        rows: Vec::new(),
        empty: "등록 목록에서 찾을 수 없어요. 회사·공급처 검색은 하지 않습니다.".to_owned(),
    };
    let Some(catalog) = catalog else {
        return list;
    };
    let Some(nodes) = catalog.get("nodes").and_then(Value::as_array) else {
        return list;
    };
    let sector_rows = overview
        .and_then(|overview| overview.get("sectors"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let industry_rows = overview
        .and_then(|overview| overview.get("industryEtfs"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let rows_pool: Vec<&Value> = sector_rows
        .iter()
        .chain(industry_rows.iter())
        .collect();
    for node in nodes
        .iter()
        .filter(|node| node.get("kind").and_then(Value::as_str) == Some("sector"))
    {
        let row = rows_pool.iter().find(|row| {
            row.get("id") == node.get("id")
                || (node.get("etfSymbol").filter(|value| !value.is_null()).is_some()
                    && row.get("symbol") == node.get("etfSymbol"))
        }).copied();
        let name = node.get("name").and_then(Value::as_str).unwrap_or("");
        let etf = node
            .get("etfSymbol")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(|symbol| format!("{symbol} "))
            .unwrap_or_default();
        let member_count = node.get("memberCount").and_then(Value::as_i64).unwrap_or(0);
        let mut extra = None;
        if node.get("etfSymbol").filter(|value| !value.is_null()).is_some() {
            if row.and_then(|row| row.get("metricStatus")).and_then(Value::as_str) == Some("ready") {
                extra = Some(format!(
                    "5거래일 {} · IWM 대비 {}",
                    pct(number(row.and_then(|row| row.get("value")).and_then(|value| value.get("returnShort"))), "%", true),
                    pct(number(row.and_then(|row| row.get("value")).and_then(|value| value.get("relShort"))), "%p", true),
                ));
            }
        }
        list.rows.push(SectorRow {
            node_id: node.get("id").and_then(Value::as_str).unwrap_or("").to_owned(),
            class: "seNode".to_owned(),
            button: format!("{etf}{name} · 등록 종목 {member_count}개"),
            aria: format!(
                "{} {} 등록 종목 보기 {member_count}개",
                node.get("etfSymbol").and_then(Value::as_str).unwrap_or(""),
                name
            ),
            status: row_state(row, overview),
            extra,
        });
    }
    let sectors = nodes
        .iter()
        .filter(|node| node.get("kind").and_then(Value::as_str) == Some("sector"))
        .count();
    let industries = nodes
        .iter()
        .filter(|node| node.get("kind").and_then(Value::as_str) == Some("industry"))
        .filter(|node| node.get("etfSymbol").filter(|value| !value.is_null()).is_some())
        .count();
    let as_of = overview
        .and_then(|overview| overview.get("asOf"))
        .and_then(Value::as_str)
        .unwrap_or("확인 불가");
    list.basis = format!(
        "광역 섹터 {sectors}개 · 업종 ETF {industries}개 · 비교: IWM 소형주 · 기준 거래일 {as_of} · 저장 자료 확인 {}",
        clock_or_dash(overview.and_then(|overview| overview.get("checkedAt")))
    );
    let checked = sector_rows
        .iter()
        .filter(|row| row.get("metricStatus").and_then(Value::as_str) == Some("ready"))
        .count();
    list.quick = format!("확인 {checked}/11");
    list
}

#[derive(Clone, Debug, PartialEq)]
pub struct SectorDetail {
    pub breadcrumb: Vec<String>,
    pub title: String,
    pub basis: String,
    pub metrics: String,
    pub groups: Vec<String>,
    pub etf_hidden: bool,
    pub etf_title: String,
    pub etf_status: String,
    pub etf_metrics: String,
}

fn member_metrics(payload: &Value, registered: i64) -> String {
    let members = payload.get("members").cloned().unwrap_or(Value::Null);
    let summary = payload
        .get("bundle")
        .and_then(|bundle| bundle.get("summary"))
        .cloned()
        .unwrap_or(Value::Null);
    let issue = registered > 0
        && summary.is_null()
        && payload
            .get("bundleReason")
            .or_else(|| payload.get("engineReason"))
            .is_some();
    let evaluated = if issue {
        None
    } else {
        members
            .get("evaluated")
            .and_then(Value::as_i64)
            .or_else(|| summary.get("evaluated").and_then(Value::as_i64))
    };
    let paired = summary
        .get("pairedEvaluated")
        .and_then(Value::as_i64)
        .map(|paired| format!(" (같은 종목 {paired}개)"))
        .unwrap_or_default();
    let reason = if !issue {
        String::new()
    } else {
        match payload
            .get("bundleReason")
            .or_else(|| payload.get("engineReason"))
            .and_then(Value::as_str)
            .unwrap_or("")
        {
            "bundle-input-too-large" => {
                " · 전체 표본이 계산 한도를 넘어 참여도는 표시하지 않아요.".to_owned()
            }
            "engine-not-installed" => {
                " · Rust 계산기 미설치로 참여도를 계산하지 못했어요.".to_owned()
            }
            _ => " · 참여도 계산에 실패했어요.".to_owned(),
        }
    };
    let breadth = members.get("breadth").or_else(|| summary.get("breadth"));
    let breadth_change = members
        .get("breadthChange")
        .or_else(|| summary.get("breadthChange"));
    let spread = members.get("spread").or_else(|| summary.get("spread"));
    format!(
        "등록 종목 {registered}개 · {} · 참여율 {} · 5거래일 변화 {}{paired} · 업종 확산 {}{reason}",
        match evaluated {
            Some(evaluated) => format!("평가 {evaluated}개"),
            None => "평가 수 미확인".to_owned(),
        },
        pct(number(breadth), "%", false),
        pct(number(breadth_change), "%p", true),
        pct(number(spread), "%", false),
    )
}

/// 원본 `renderDetail()`의 표시 부분(동작 버튼·포커스·준비 요청은 미이식).
/// `path_nodes`는 원본 `current.pathNodes`(없으면 [부모?, 노드]).
pub fn build_detail(payload: &Value) -> Option<SectorDetail> {
    let node = payload.get("node")?;
    let name = node.get("name").and_then(Value::as_str).unwrap_or("");
    let etf_symbol = node.get("etfSymbol").and_then(Value::as_str).unwrap_or("");
    let path: Vec<&Value> = match payload.get("pathNodes").and_then(Value::as_array) {
        Some(nodes) => nodes.iter().collect(),
        None => vec![node],
    };
    let mut breadcrumb = vec!["미국 섹터·업종".to_owned()];
    for part in path {
        breadcrumb.push(" › ".to_owned());
        breadcrumb.push(format!(
            "{} {}",
            part.get("etfSymbol").and_then(Value::as_str).unwrap_or(""),
            part.get("name").and_then(Value::as_str).unwrap_or("")
        ));
    }
    let registered = payload
        .get("members")
        .and_then(|members| members.get("registered"))
        .and_then(Value::as_i64)
        .unwrap_or_else(|| node.get("memberCount").and_then(Value::as_i64).unwrap_or(0));
    let checked_at = payload.get("checkedAt").and_then(Value::as_str);
    let as_of = payload
        .get("asOf")
        .and_then(Value::as_str)
        .unwrap_or("확인 불가");
    let mut detail = SectorDetail {
        breadcrumb,
        title: format!("{name} · 등록 업종·표본"),
        basis: format!("기준 거래일 {as_of} · 저장 확인 {}", clock_or_dash(checked_at.map(Value::from).as_ref())),
        metrics: member_metrics(payload, registered),
        groups: Vec::new(),
        etf_hidden: etf_symbol.is_empty(),
        etf_title: String::new(),
        etf_status: String::new(),
        etf_metrics: String::new(),
    };
    for child in payload
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        detail.groups.push(format!(
            "{} {} · 등록 {}개",
            child.get("etfSymbol").and_then(Value::as_str).unwrap_or(""),
            child.get("name").and_then(Value::as_str).unwrap_or(""),
            child.get("memberCount").and_then(Value::as_i64).unwrap_or(0)
        ));
    }
    if etf_symbol.is_empty() {
        return Some(detail);
    }
    let etf = payload.get("etf").cloned().unwrap_or(Value::Null);
    let benchmark = payload.get("benchmark").cloned().unwrap_or(Value::Null);
    let data_label = |status: Option<&str>, fallback: &str| {
        status
            .and_then(|status| label(&DATA_LABELS, status))
            .unwrap_or(fallback)
            .to_owned()
    };
    detail.etf_title = format!("{etf_symbol} · {name} ETF");
    detail.etf_status = format!(
        "{} · IWM {} · 원천 조회 {}",
        data_label(etf.get("dataStatus").and_then(Value::as_str), "일봉 상태 미확인"),
        data_label(benchmark.get("dataStatus").and_then(Value::as_str), "비교 보류"),
        clock_or_dash(etf.get("fetchedAt"))
    );
    let value = etf.get("value").cloned().unwrap_or(Value::Null);
    detail.etf_metrics = format!(
        "관찰 {} · 5거래일 {} · IWM 대비 {} · 60봉 종가 고점 대비 {}",
        metric_label(Some(&etf), Some(payload)),
        pct(number(value.get("returnShort")), "%", true),
        pct(number(value.get("relShort")), "%p", true),
        pct(number(value.get("drawdown")), "%", false),
    );
    Some(detail)
}

pub fn parse_fixtures() -> Value {
    serde_json::from_str(SECTOR_FIXTURES).unwrap_or(Value::Null)
}

pub fn unavailable_text() -> &'static str {
    "서버 연결 없음 · 섹터 탐색 미연결(내장 자료에서는 섹터 목록을 제공하지 않습니다)"
}

pub fn notice_for_error(error: &str) -> String {
    if error.contains("offline") || error.contains("서버") {
        return error.to_owned();
    }
    format!("목록 설정 또는 연결을 확인할 수 없어요. · {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_matches_recorded_contract_values() {
        let fixtures = parse_fixtures();
        let list = build_list(
            fixtures.get("catalog"),
            fixtures.get("overview"),
            "",
        );
        assert_eq!(list.basis, "광역 섹터 11개 · 업종 ETF 0개 · 비교: IWM 소형주 · 기준 거래일 2026-09-04 · 저장 자료 확인 2026. 9. 5. 9시 20분 0초");
        assert_eq!(list.quick, "확인 11/11");
        assert_eq!(list.rows.len(), 11);
        assert_eq!(list.rows[0].button, "XLK 기술 · 등록 종목 2개");
        assert_eq!(list.rows[0].status, "선도");
        assert_eq!(list.rows[0].extra.as_deref(), Some("5거래일 +5.20% · IWM 대비 +2.10%p"));
    }

    #[test]
    fn detail_matches_recorded_contract_values() {
        let fixtures = parse_fixtures();
        let detail = build_detail(fixtures.get("node").expect("node")).expect("상세");
        assert_eq!(detail.title, "기술 · 등록 업종·표본");
        assert_eq!(detail.breadcrumb, vec!["미국 섹터·업종".to_owned(), " › ".to_owned(), "XLK 기술".to_owned()]);
        assert_eq!(detail.basis, "기준 거래일 2026-09-04 · 저장 확인 2026. 9. 5. 9시 20분 0초");
        assert_eq!(detail.metrics, "등록 종목 2개 · 평가 2개 · 참여율 65.00% · 5거래일 변화 +2.00%p (같은 종목 1개) · 업종 확산 40.00%");
        assert_eq!(detail.etf_status, "확정 자료 있음 · IWM 확정 자료 있음 · 원천 조회 2026. 9. 5. 9시 10분 0초");
        assert_eq!(detail.etf_metrics, "관찰 선도 · 5거래일 +5.00% · IWM 대비 +2.00%p · 60봉 종가 고점 대비 3.00%");
        assert_eq!(detail.etf_title, "XLK · 기술 ETF");
        assert!(!detail.etf_hidden);
    }

    #[test]
    fn missing_overview_is_honest() {
        let fixtures = parse_fixtures();
        let list = build_list(fixtures.get("catalog"), None, "");
        assert_eq!(list.quick, "확인 0/11");
        assert_eq!(list.rows[0].status, "자료 미확인");
        assert_eq!(list.rows[0].extra, None);
        assert!(list.basis.contains("확인 불가"));
    }
}
