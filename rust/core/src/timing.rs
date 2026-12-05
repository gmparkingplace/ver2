//! 원본 `chart-timing.js`의 판정. 외부 시계·네트워크·계좌에 접근하지 않는다.
//!
//! 날짜는 ISO 8601 오프셋/Z 또는 날짜 전용 입력을 지원한다. 오프셋 없는
//! ISO 날짜·시각은 UTC로 해석한다(호스트 시간대에 의존하지 않는 입력 계약).
//! 미국 거래일은 2007년 이후의 현대 미국 DST 규칙만 구현한다. 이 모듈의
//! 정규화 일봉 입력 계약은 2021년 이후이므로 그 이전 시각은 지원하지 않는다.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::{json, Value};

pub(crate) const SNAPSHOT_TTL_MS: f64 = 90_000.0;

pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `Number.isFinite`이며 JS의 암시적 숫자 변환은 하지 않는다.
pub(crate) fn finite(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

/// Date.parse에 넘기는 정규화 ISO 문자열. 숫자는 epoch ms로 간주하지 않는다.
pub(crate) fn parse_time(v: &Value) -> Option<f64> {
    let s = v.as_str()?;
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp_millis() as f64);
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return d
            .and_hms_opt(0, 0, 0)
            .map(|x| x.and_utc().timestamp_millis() as f64);
    }
    // JS는 로컬 시간으로 해석하지만, 여기서는 입력 계약에 따라 UTC로 고정한다.
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s, format) {
            return Some(d.and_utc().timestamp_millis() as f64);
        }
    }
    None
}

fn us_dst_boundary(year: i32, month: u32, sunday: u32, hour: u32) -> Option<DateTime<Utc>> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let first_sunday = 1 + (7 - first.weekday().num_days_from_sunday()) % 7;
    Utc.with_ymd_and_hms(year, month, first_sunday + 7 * (sunday - 1), hour, 0, 0)
        .single()
}

fn market_day(symbol: &str, timestamp: f64) -> Option<String> {
    let utc = DateTime::from_timestamp_millis(timestamp as i64)?;
    let minutes = if symbol.ends_with(".KS") || symbol.ends_with(".KQ") {
        540
    } else {
        if utc.year() < 2021 {
            return None;
        }
        let start = us_dst_boundary(utc.year(), 3, 2, 7)?;
        let end = us_dst_boundary(utc.year(), 11, 1, 6)?;
        if utc >= start && utc < end {
            -240
        } else {
            -300
        }
    };
    Some(
        (utc + Duration::minutes(minutes))
            .format("%Y-%m-%d")
            .to_string(),
    )
}

struct Sync {
    ready: bool,
    reason: &'static str,
}

fn synchronization(x: &Value) -> Sync {
    let blocked = |reason| Sync {
        ready: false,
        reason,
    };
    if truthy(&x["historical"]) {
        return blocked("historical");
    }
    let q = &x["quote"];
    if !truthy(q) || q.get("symbol") != x.get("symbol") {
        return blocked("quote-missing");
    }
    let Some(t) = parse_time(&q["timestamp"]) else {
        return blocked("invalid-time");
    };
    let day = market_day(x["symbol"].as_str().unwrap_or(""), t);
    if x["tf"] == "D" && day.as_deref() != x["basis"].as_str() {
        return blocked("date-mismatch");
    }
    let now = finite(&x["now"]).unwrap_or(f64::NAN);
    let age = (now - t) / 1_000.0;
    // `chart-timing.js`는 15초 정각(15.000)을 이미 지연으로 본다. 14.999초만 통과한다.
    if !age.is_finite()
        || !(0.0..15.0).contains(&age)
        || q["kind"] != "trade"
        || truthy(&q["cached"])
        || q["connection"] != "subscribed"
        || !truthy(&q["enabled"])
    {
        return blocked("not-live");
    }
    let bar = parse_time(&x["barAsOf"]).unwrap_or(f64::NAN);
    // 봉 시각과 판단 시각의 차이도 15,000ms 정각을 허용하지 않는다.
    if x["source"] != "toss" || !bar.is_finite() || bar < t || bar > now || now - bar >= 15_000.0 {
        return blocked("bar-sync-unverified");
    }
    Sync {
        ready: true,
        reason: "aligned",
    }
}

/// 추세와 저점 구조 판단이 함께 사용하는 시장 시각·자료 유효성 판정.
pub fn assess(x: &Value) -> Value {
    let sync = synchronization(x);
    let result = |mode: &str, reason: &str, message: &str| {
        json!({
            "realtimeReady": sync.ready, "syncReason": sync.reason,
            "judgmentMode": mode, "judgmentReady": mode != "blocked", "reason": reason, "message": message
        })
    };
    if truthy(&x["historical"]) {
        return result(
            "historical",
            "historical",
            "과거 기준 분석 · 당시 조건 비교",
        );
    }
    if truthy(&x["lastError"]) {
        return match x["lastError"]["kind"].as_str() {
            Some("stale") => result(
                "blocked",
                "stale",
                "진입 판단 보류 · 이전 저장값 표시 · 최신 조회 진행 중",
            ),
            Some("queue-busy") => result("blocked", "collecting", "진입 판단 보류 · 자료 수집 중"),
            _ => result(
                "blocked",
                "request-error",
                "진입 판단 보류 · 최신 조회 실패",
            ),
        };
    }
    if !truthy(&x["source"]) || !truthy(&x["fetchedAt"]) {
        return result(
            "blocked",
            "data-missing",
            "진입 판단 보류 · 서버 수집 자료 없음",
        );
    }
    let state = x["marketSession"]["state"].as_str().unwrap_or("");
    if !["open", "break", "closed"].contains(&state) {
        return result(
            "blocked",
            "session-unknown",
            "진입 판단 보류 · 시장 운영 정보 미확인",
        );
    }
    // 장 경계를 이미 지난 시장정보는 어느 장 상태에서도 현재 판단 근거로 쓰지 않는다.
    // `nextTransitionAt`이 없거나 해석할 수 없으면 기존 상태 판정을 유지한다.
    if let (Some(now), Some(next)) = (
        finite(&x["now"]),
        parse_time(&x["marketSession"]["nextTransitionAt"]),
    ) {
        if now >= next {
            return result(
                "blocked",
                "session-expired",
                "진입 판단 보류 · 장 상태 경과 · 다음 장 경계 이후 원천 재조회 필요",
            );
        }
    }
    if ["open", "break"].contains(&state) {
        if !truthy(&x["enabled"]) {
            return result(
                "blocked",
                "disabled",
                "진입 판단 보류 · 자동갱신 OFF 또는 숨김 탭",
            );
        }
        let age =
            finite(&x["now"]).unwrap_or(f64::NAN) - parse_time(&x["fetchedAt"]).unwrap_or(f64::NAN);
        if !age.is_finite() || !(0.0..=SNAPSHOT_TTL_MS).contains(&age) {
            return result(
                "blocked",
                "snapshot-expired",
                "진입 판단 보류 · 마지막 조회 후 앱 유효기간 90초 초과",
            );
        }
        if !truthy(&x["snapshotEligible"]) {
            return result(
                "blocked",
                "snapshot-ineligible",
                "진입 판단 보류 · 현재 거래일 스냅샷 미확인",
            );
        }
        return result(
            "live-snapshot",
            "live-snapshot",
            "최신 캔들 기반 잠정 · 공급처 지연 미확인 (앱 유효기간 90초)",
        );
    }
    if truthy(&x["confirmed"]) {
        return result(
            "closed-confirmed",
            "closed-confirmed",
            "확정봉 기준 · 다음 거래 시점 가격 미반영",
        );
    }
    result(
        "blocked",
        "confirmation-missing",
        "진입 판단 보류 · 확정봉과 마감 후 재조회 미확인",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> Value {
        json!({"symbol":"AAPL","tf":"D","basis":"2024-07-01","source":"toss",
            "now":1719849600000_i64,"fetchedAt":"2024-07-01T16:00:00Z","snapshotEligible":true,
            "marketSession":{"state":"open"},"enabled":true,
            "quote":{"symbol":"AAPL","timestamp":"2024-07-01T16:00:00Z","kind":"trade","cached":false,"connection":"subscribed","enabled":true},
            "barAsOf":"2024-07-01T16:00:00Z"})
    }

    #[test]
    fn live_snapshot_and_exact_ttls() {
        let mut x = input();
        assert_eq!(assess(&x)["syncReason"], "aligned");
        // 14.999초는 일치, 15.000초 정각은 지연이다(`chart-timing.js`의 age>=15).
        x["now"] = json!(1719849614999_i64);
        assert_eq!(assess(&x)["syncReason"], "aligned");
        x["now"] = json!(1719849615000_i64);
        assert_eq!(assess(&x)["syncReason"], "not-live");
        x["now"] = json!(1719849690000_i64);
        assert_eq!(assess(&x)["judgmentMode"], "live-snapshot");
        x["now"] = json!(1719849690001_i64);
        assert_eq!(assess(&x)["reason"], "snapshot-expired");
    }

    #[test]
    fn bar_and_trade_age_boundaries_are_half_open() {
        let base = 1719849600000_i64;
        let mut x = input();
        // 체결 14.999초와 봉 14.999초는 일치한다.
        x["now"] = json!(base + 14999);
        assert_eq!(assess(&x)["syncReason"], "aligned");
        // 체결 15.000초 정각은 지연이다.
        x["now"] = json!(base + 15000);
        assert_eq!(assess(&x)["syncReason"], "not-live");
        // 봉이 판단 시각보다 미래이거나 체결보다 이르면 그대로 거절한다.
        x["now"] = json!(base + 1000);
        x["barAsOf"] = json!("2024-07-01T16:00:01.001Z");
        assert_eq!(assess(&x)["syncReason"], "bar-sync-unverified");
        x["barAsOf"] = json!("2024-07-01T15:59:59.999Z");
        assert_eq!(assess(&x)["syncReason"], "bar-sync-unverified");
        x["barAsOf"] = json!("2024-07-01T16:00:00Z");
        assert_eq!(assess(&x)["syncReason"], "aligned");
    }

    #[test]
    fn session_transition_at_or_after_boundary_blocks_every_live_state() {
        let boundary = "2024-07-01T16:00:00Z";
        for state in ["open", "break", "closed"] {
            let mut x = input();
            x["marketSession"] = json!({"state":state,"nextTransitionAt":boundary});
            x["confirmed"] = json!(true);
            x["fetchedAt"] = json!("2024-07-01T15:59:59Z");
            // 경계 1ms 전에는 기존 상태 판정을 유지한다.
            x["now"] = json!(1719849599999_i64);
            assert_eq!(
                assess(&x)["reason"],
                if state == "closed" {
                    "closed-confirmed"
                } else {
                    "live-snapshot"
                }
            );
            // 경계 정각과 그 이후는 시장정보가 낡은 것으로 본다.
            for now in [1719849600000_i64, 1719849600001_i64, 1719936000000_i64] {
                x["now"] = json!(now);
                let out = assess(&x);
                assert_eq!(out["reason"], "session-expired");
                assert_eq!(out["judgmentMode"], "blocked");
                assert_eq!(out["judgmentReady"], false);
            }
            // 과거 기준 비교에는 현재 장 경계를 적용하지 않는다.
            x["historical"] = json!(true);
            assert_eq!(assess(&x)["judgmentMode"], "historical");
        }
        // 상태 확인보다 먼저 장 경계를 보지 않고, 기존 오류·자료 없음 우선순위도 유지한다.
        let mut x = input();
        x["marketSession"] = json!({"state":"unknown","nextTransitionAt":boundary});
        assert_eq!(assess(&x)["reason"], "session-unknown");
        x["marketSession"] = json!({"state":"closed","nextTransitionAt":boundary});
        x["source"] = Value::Null;
        assert_eq!(assess(&x)["reason"], "data-missing");
        x["source"] = json!("toss");
        x["lastError"] = json!({"kind":"stale"});
        assert_eq!(assess(&x)["reason"], "stale");
        // 해석할 수 없는 경계는 기존 판정을 바꾸지 않는다.
        for next in [Value::Null, json!("invalid"), json!(1719849600000_i64)] {
            let mut y = input();
            y["marketSession"] = json!({"state":"closed","nextTransitionAt":next});
            y["confirmed"] = json!(true);
            assert_eq!(assess(&y)["reason"], "closed-confirmed");
        }
    }

    #[test]
    fn historical_and_error_priorities() {
        let mut x = input();
        x["lastError"] = json!({"kind":"stale"});
        assert_eq!(assess(&x)["reason"], "stale");
        x["historical"] = json!(true);
        assert_eq!(assess(&x)["reason"], "historical");
        assert_eq!(assess(&x)["syncReason"], "historical");
    }

    #[test]
    fn seoul_and_new_york_modern_dst_days() {
        for (stamp, symbol, day) in [
            ("2024-07-01T15:00:00Z", "005930.KS", "2024-07-02"),
            ("2024-01-02T04:30:00Z", "AAPL", "2024-01-01"),
            ("2024-07-02T04:30:00Z", "AAPL", "2024-07-02"),
            ("2024-03-10T06:59:59Z", "AAPL", "2024-03-10"),
            ("2024-11-03T06:00:00Z", "AAPL", "2024-11-03"),
        ] {
            assert_eq!(
                market_day(symbol, parse_time(&json!(stamp)).unwrap()).as_deref(),
                Some(day)
            );
        }
        assert_eq!(
            us_dst_boundary(2024, 3, 2, 7).unwrap().to_rfc3339(),
            "2024-03-10T07:00:00+00:00"
        );
        assert_eq!(
            us_dst_boundary(2024, 11, 1, 6).unwrap().to_rfc3339(),
            "2024-11-03T06:00:00+00:00"
        );
    }

    #[test]
    fn session_and_snapshot_blocking_order() {
        let mut x = input();
        x["source"] = Value::Null;
        assert_eq!(assess(&x)["reason"], "data-missing");
        x["source"] = json!("toss");
        x["marketSession"] = Value::Null;
        assert_eq!(assess(&x)["reason"], "session-unknown");
        x["marketSession"] = json!({"state":"break"});
        x["enabled"] = json!(false);
        assert_eq!(assess(&x)["reason"], "disabled");
        x["enabled"] = json!(true);
        x["snapshotEligible"] = json!(false);
        assert_eq!(assess(&x)["reason"], "snapshot-ineligible");
        x["marketSession"] = json!({"state":"closed"});
        assert_eq!(assess(&x)["reason"], "confirmation-missing");
        x["confirmed"] = json!(true);
        assert_eq!(assess(&x)["reason"], "closed-confirmed");
        x["lastError"] = json!({"kind":"queue-busy"});
        assert_eq!(assess(&x)["reason"], "collecting");
        x["lastError"] = json!({"kind":"other"});
        assert_eq!(assess(&x)["reason"], "request-error");
    }

    #[test]
    fn synchronization_cannot_use_fetch_time_as_bar_time() {
        let mut x = input();
        x["quote"]["symbol"] = json!("MSFT");
        assert_eq!(assess(&x)["syncReason"], "quote-missing");
        x["quote"]["symbol"] = json!("AAPL");
        x["quote"]["timestamp"] = json!("invalid");
        assert_eq!(assess(&x)["syncReason"], "invalid-time");
        x["quote"]["timestamp"] = json!("2024-07-01T16:00:00Z");
        x["basis"] = json!("2024-06-30");
        assert_eq!(assess(&x)["syncReason"], "date-mismatch");
        x["basis"] = json!("2024-07-01");
        x["barAsOf"] = Value::Null;
        assert_eq!(assess(&x)["syncReason"], "bar-sync-unverified");
        assert_eq!(assess(&x)["judgmentMode"], "live-snapshot");
        x["barAsOf"] = json!("2024-07-01T15:59:59Z");
        assert_eq!(assess(&x)["syncReason"], "bar-sync-unverified");
        x["barAsOf"] = json!("2024-07-01T16:00:01Z");
        assert_eq!(assess(&x)["syncReason"], "bar-sync-unverified");
    }

    #[test]
    fn iso_offsets_and_invalid_times() {
        assert_eq!(
            parse_time(&json!("2024-07-02T01:00:00+09:00")),
            parse_time(&json!("2024-07-01T16:00:00Z"))
        );
        assert!(parse_time(&json!(null)).is_none());
        assert!(parse_time(&json!(1719849600000_i64)).is_none());
        assert!(parse_time(&json!("invalid")).is_none());
    }
}
