use crate::{BarTime, Candle, Config, Params};
use chart_pattern_engine::{atr14, pivots, split_segments, volume_evidence};
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detector<T> {
    pub rule_version: &'static str,
    pub points: Vec<T>,
    pub events: Vec<Event>,
}

impl<T> Detector<T> {
    pub(crate) fn new(rule_version: &'static str) -> Self {
        Self {
            rule_version,
            points: Vec::new(),
            events: Vec::new(),
        }
    }
}

/// 사건 발생 순간의 복사본. 후속 봉으로 기준·거래량·형상을 덮어쓰지 않는다.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub bar_time: Value,
    pub open: serde_json::Number,
    pub high: serde_json::Number,
    pub low: serde_json::Number,
    pub close: serde_json::Number,
    pub volume: serde_json::Number,
    pub atr14_previous: Option<f64>,
    pub atr14: Option<f64>,
    pub rvol20_previous: Option<f64>,
    pub volume_evidence: &'static str,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub event_id: String,
    pub rule_version: &'static str,
    pub kind: &'static str,
    pub bar_time: Value,
    pub status: &'static str,
    pub snapshot: Snapshot,
    pub evidence: Value,
    pub provenance: Value,
}

pub(crate) struct Context<'a> {
    pub rows: &'a [Candle],
    pub params: Params<'a>,
    pub cfg: &'a Config,
    pub config_id: &'a str,
    pub atr: Vec<Option<f64>>,
    pub starts: Vec<usize>,
}

impl<'a> Context<'a> {
    pub fn new(
        rows: &'a [Candle],
        params: Params<'a>,
        cfg: &'a Config,
        config_id: &'a str,
    ) -> Self {
        let mut starts = vec![0; rows.len()];
        let mut atr = vec![None; rows.len()];
        let segments = split_segments(
            rows,
            params.symbol,
            params.timeframe,
            params.confirmed_through,
            params.provisional,
            false,
        );
        let spans = segments
            .map(|s| {
                s.segments
                    .iter()
                    .map(|s| (s.start, s.end))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| vec![(0, rows.len())]);
        for (start, end) in spans {
            starts[start..end].fill(start);
            atr[start..end].clone_from_slice(&atr14(&rows[start..end]));
        }
        Self {
            rows,
            params,
            cfg,
            config_id,
            atr,
            starts,
        }
    }

    pub fn confirmed(&self, i: usize) -> bool {
        self.params
            .confirmed_through
            .is_some_and(|t| self.rows[i].time <= t)
            && !(self.params.provisional && i + 1 == self.rows.len())
    }

    pub fn previous_atr(&self, i: usize) -> Option<f64> {
        (i > self.starts[i])
            .then(|| self.atr[i - 1])
            .flatten()
            .filter(|a| *a > 0.0)
    }

    pub fn pivots(&self, i: usize) -> chart_pattern_engine::PivotSet {
        let start = self.starts[i];
        let (high, low) = pivots(&self.rows[start..=i], i - start).unwrap_or_default();
        let shift =
            |points: Vec<(usize, f64)>| points.into_iter().map(|(j, v)| (j + start, v)).collect();
        (shift(high), shift(low))
    }

    /// 사용자 경계가 없으면 현재까지 확정된 동종 피벗 두 개 이상을 묶는다.
    pub fn levels(&self, i: usize) -> Vec<f64> {
        if !self.params.levels.is_empty() {
            return self.params.levels.to_vec();
        }
        let Some(a) = self.previous_atr(i) else {
            return Vec::new();
        };
        let (high, low) = self.pivots(i);
        let mut levels = Vec::new();
        for points in [high, low] {
            for (position, (_, price)) in points.iter().enumerate() {
                let peers: Vec<_> = points[..position]
                    .iter()
                    .filter(|(_, p)| (price - p).abs() <= self.cfg.level_tolerance_atr * a)
                    .collect();
                if !peers.is_empty() {
                    levels.push(
                        (price + peers.iter().map(|(_, p)| p).sum::<f64>())
                            / (peers.len() + 1) as f64,
                    );
                }
            }
        }
        levels
    }

    pub fn rvol(&self, i: usize) -> Option<f64> {
        volume_evidence(&self.rows[self.starts[i]..=i], i - self.starts[i])
            .ok()
            .and_then(|(r, _)| r)
    }

    pub fn snapshot(&self, i: usize) -> Snapshot {
        let row = &self.rows[i];
        let rvol = self.rvol(i);
        Snapshot {
            bar_time: row.time.to_value(),
            open: row.open.clone(),
            high: row.high.clone(),
            low: row.low.clone(),
            close: row.close.clone(),
            volume: row.volume.clone(),
            atr14_previous: self.previous_atr(i),
            atr14: self.atr[i],
            rvol20_previous: rvol,
            volume_evidence: chart_pattern_engine::volume_evidence_label(rvol),
        }
    }

    pub fn event(
        &self,
        rule: &'static str,
        kind: &'static str,
        i: usize,
        evidence: Value,
    ) -> Event {
        let identity = json!([
            self.params.symbol,
            self.params.timeframe.as_str(),
            rule,
            self.config_id,
            kind,
            self.rows[i].time.to_value(),
            evidence
        ]);
        Event {
            event_id: chart_market_store::revision(&identity).expect("유한 JSON의 지문 계산"),
            rule_version: rule,
            kind,
            bar_time: self.rows[i].time.to_value(),
            status: "confirmed",
            snapshot: self.snapshot(i),
            evidence,
            provenance: json!({"symbol": self.params.symbol, "timeframe": self.params.timeframe.as_str(),
                "configId": self.config_id, "observationOnly": true}),
        }
    }
}

pub(crate) fn mean_volume(rows: &[Candle]) -> f64 {
    rows.iter().map(Candle::volume_f64).sum::<f64>() / rows.len().max(1) as f64
}

/// 첫 기간의 단순평균으로 시작하며 그 전 값은 노출하지 않는다.
pub(crate) fn ema(ctx: &Context<'_>, period: usize) -> Vec<Option<f64>> {
    let mut result = vec![None; ctx.rows.len()];
    let alpha = 2.0 / (period + 1) as f64;
    for i in 0..ctx.rows.len() {
        let count = i - ctx.starts[i] + 1;
        if count == period {
            result[i] = Some(
                ctx.rows[ctx.starts[i]..=i]
                    .iter()
                    .map(Candle::close_f64)
                    .sum::<f64>()
                    / period as f64,
            );
        } else if count > period {
            result[i] = result[i - 1].map(|p| alpha * ctx.rows[i].close_f64() + (1.0 - alpha) * p);
        }
    }
    result
}

pub(crate) fn time(time: BarTime) -> Value {
    time.to_value()
}
