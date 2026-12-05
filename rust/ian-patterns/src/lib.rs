//! Ian 패턴 1차 배치의 순수 관찰 계산. 파일·네트워크·주문·수익률을 다루지 않는다.
#![forbid(unsafe_code)]

pub mod basecount;
mod common;
pub mod ema_respect;
pub mod oops;
pub mod overheat;
pub mod parabolic;
pub mod tight3;
pub mod vcp;

pub use chart_pattern_engine::{BarTime, Candle, Timeframe};
use common::Context;
pub use common::{Detector, Event, Snapshot};
use serde::Serialize;
use serde_json::{json, Value};

/// 확정 기준이 없으면 모든 봉은 관찰 전용이다. 잠정 봉은 사건을 확정하지 않는다.
#[derive(Clone, Copy, Debug)]
pub struct Params<'a> {
    pub symbol: &'a str,
    pub timeframe: Timeframe,
    pub confirmed_through: Option<BarTime>,
    pub provisional: bool,
    pub levels: &'a [f64],
}

/// 기본값과 다른 모든 임계도 출력과 설정 지문에 보존한다.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub index: bool,
    pub overheat_threshold: Option<f64>,
    pub cool_threshold: f64,
    pub tight_range_atr: f64,
    pub level_tolerance_atr: f64,
    pub contraction_ratio: f64,
    pub min_contractions: usize,
    pub contraction_volume_ratio: f64,
    pub breakout_volume_ratio: f64,
    pub undercut_atr: f64,
    pub recovery_bars: usize,
    pub base_cluster_atr: f64,
    pub ema_tolerance_atr: f64,
    pub ema_min_bounces: usize,
    pub parabolic_bars: usize,
    pub parabolic_total_atr: f64,
    pub parabolic_per_bar_atr: f64,
    pub capitulation_volume_ratio: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            index: false,
            overheat_threshold: None,
            cool_threshold: 5.0,
            tight_range_atr: 0.6,
            level_tolerance_atr: 0.3,
            contraction_ratio: 0.75,
            min_contractions: 3,
            contraction_volume_ratio: 0.7,
            breakout_volume_ratio: 1.5,
            undercut_atr: 0.3,
            recovery_bars: 5,
            base_cluster_atr: 0.5,
            ema_tolerance_atr: 0.3,
            ema_min_bounces: 2,
            parabolic_bars: 8,
            parabolic_total_atr: 15.0,
            parabolic_per_bar_atr: 3.0,
            capitulation_volume_ratio: 2.0,
        }
    }
}

impl Config {
    pub fn overheat_threshold(&self) -> f64 {
        self.overheat_threshold
            .unwrap_or(if self.index { 6.0 } else { 7.0 })
    }

    fn validate(&self) -> Result<(), String> {
        let positive = [
            self.overheat_threshold(),
            self.cool_threshold,
            self.tight_range_atr,
            self.level_tolerance_atr,
            self.contraction_ratio,
            self.contraction_volume_ratio,
            self.breakout_volume_ratio,
            self.undercut_atr,
            self.base_cluster_atr,
            self.ema_tolerance_atr,
            self.parabolic_total_atr,
            self.parabolic_per_bar_atr,
            self.capitulation_volume_ratio,
        ];
        if positive.iter().any(|x| !x.is_finite() || *x <= 0.0)
            || self.cool_threshold >= self.overheat_threshold()
            || self.contraction_ratio >= 1.0
            || self.contraction_volume_ratio > 1.0
            || self.min_contractions < 3
            || !(1..=5).contains(&self.recovery_bars)
            || self.ema_min_bounces < 2
            || self.parabolic_bars == 0
        {
            return Err("패턴 설정 임계가 유효하지 않습니다".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub symbol: String,
    pub timeframe: String,
    pub confirmed_through: Value,
    pub provisional: bool,
    pub config_id: String,
    pub settings: Config,
    pub provenance: Value,
    pub overheat: Detector<overheat::Point>,
    pub tight3: Detector<tight3::Point>,
    pub vcp: Detector<vcp::Point>,
    pub oops: Detector<oops::Point>,
    pub basecount: Detector<basecount::Point>,
    pub ema_respect: Detector<ema_respect::Point>,
    pub parabolic: Detector<parabolic::Point>,
}

/// 각 시점의 지표·피벗은 그 시점까지의 자료만 사용한다.
pub fn analyze(rows: &[Candle], params: Params<'_>, config: &Config) -> Result<Analysis, String> {
    config.validate()?;
    chart_pattern_engine::validate_candles(
        rows,
        params.confirmed_through,
        params.timeframe,
        params.symbol,
    )
    .map_err(|e| e.to_string())?;
    if params.levels.iter().any(|n| !n.is_finite() || *n <= 0.0) {
        return Err("주요 레벨은 유한한 양수여야 합니다".into());
    }
    let config_id =
        chart_market_store::revision(&json!({"settings": config, "levels": params.levels}))
            .map_err(|e| e.to_string())?;
    let ctx = Context::new(rows, params, config, &config_id);
    let overheat = overheat::calculate(&ctx);
    let tight3 = tight3::calculate(&ctx);
    let ema_respect = ema_respect::calculate(&ctx);
    let basecount = basecount::calculate(&ctx, &tight3, &ema_respect)?;
    Ok(Analysis {
        symbol: params.symbol.into(),
        timeframe: params.timeframe.as_str().into(),
        confirmed_through: params
            .confirmed_through
            .map(BarTime::to_value)
            .unwrap_or(Value::Null),
        provisional: params.provisional,
        config_id: config_id.clone(),
        settings: config.clone(),
        provenance: json!({"engine": "chart_ian_patterns", "source": "input-ohlcv",
            "observationOnly": true, "futureBarsUsed": false}),
        overheat,
        tight3,
        vcp: vcp::calculate(&ctx),
        oops: oops::calculate(&ctx),
        basecount,
        ema_respect,
        parabolic: parabolic::calculate(&ctx),
    })
}

pub fn analyze_json(rows: &[Candle], params: Params<'_>, config: &Config) -> Result<Value, String> {
    serde_json::to_value(analyze(rows, params, config)?).map_err(|e| e.to_string())
}
