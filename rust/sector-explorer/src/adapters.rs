//! 담당 라이브러리의 공개 API만 호출한다. 저장·확정 알고리즘을 복제하지 않는다.
use crate::{Context, SharedSource, Source};
use chrono::{DateTime, Utc};
use serde_json::Value;

/// 같은 `ScreenerData` 인스턴스를 준비 API와 공유한다.
pub struct MemorySource<'a> {
    pub data: &'a chart_screener_data::ScreenerData,
}
impl Source for MemorySource<'_> {
    fn rows(
        &mut self,
        codes: &[String],
        provider: &str,
        context: &Context,
    ) -> Result<Vec<Value>, String> {
        SharedSource::rows(self, codes, provider, context)
    }
    fn publication_stamp(&mut self, codes: &[String]) -> Option<Value> {
        SharedSource::publication_stamp(self, codes)
    }
}
impl SharedSource for MemorySource<'_> {
    fn rows(
        &self,
        codes: &[String],
        provider: &str,
        context: &Context,
    ) -> Result<Vec<Value>, String> {
        self.data.frames_memory(codes, provider, context.now)["rows"]
            .as_array()
            .cloned()
            .ok_or_else(|| "invalid-rows".into())
    }
    fn publication_stamp(&self, codes: &[String]) -> Option<Value> {
        serde_json::to_value(self.data.publication_stamp(codes).ok()?).ok()
    }
}
impl Context {
    /// 내장 달력의 기대 확정일·XNYS 64거래일·장 상태를 같은 고정 시각으로 호출한다.
    /// 달력 범위 밖은 추측하지 않고 기준일 없음으로 보류한다.
    pub fn from_calendar(now: DateTime<Utc>) -> Self {
        Self::for_provider(now, "yfinance")
    }
    pub fn for_provider(now: DateTime<Utc>, provider: &str) -> Self {
        let window = chart_market_calendar::expected_date("IWM", now)
            .and_then(|date| chart_market_calendar::sector_sessions(date).map(|days| (date, days)));
        let (as_of, sessions) = match window {
            Ok((date, days)) => (
                Some(date.to_string()),
                days.into_iter().map(|d| d.to_string()).collect(),
            ),
            Err(_) => (None, vec![]),
        };
        let mut session =
            chart_market_calendar::market_session("IWM", now, Some(provider)).to_json();
        if let Some(map) = session.as_object_mut() {
            map.shift_remove("checkedAt");
        }
        Self {
            now,
            as_of,
            sessions,
            session,
        }
    }
}
