use serde::Deserialize;
use serde_json::Value;

/// 창은 거래일 수이며 비율은 백분율이 아닌 소수로 받는다.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Config {
    pub drawdown_window: usize,
    pub ma_window: usize,
    pub short_window: usize,
    pub mid_window: usize,
    pub long_window: usize,
    pub breadth_window: usize,
    pub breadth_change_window: usize,
    pub deep_drawdown: f64,
    pub behind: f64,
    pub improve: f64,
    pub lead: f64,
    pub breadth_min: f64,
    pub spread_min: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            drawdown_window: 60,
            ma_window: 60,
            short_window: 5,
            mid_window: 21,
            long_window: 63,
            breadth_window: 20,
            breadth_change_window: 5,
            deep_drawdown: -0.10,
            behind: -0.05,
            improve: 0.02,
            lead: 0.05,
            breadth_min: 0.5,
            spread_min: 0.5,
        }
    }
}

impl Config {
    pub fn parse(value: Option<&Value>) -> Result<Self, String> {
        let config: Self = match value {
            None => Self::default(),
            Some(v) => {
                let obj = v.as_object().ok_or("config는 객체여야 합니다.")?;
                for key in obj.keys() {
                    if !matches!(
                        key.as_str(),
                        "drawdownWindow"
                            | "maWindow"
                            | "shortWindow"
                            | "midWindow"
                            | "longWindow"
                            | "breadthWindow"
                            | "breadthChangeWindow"
                            | "deepDrawdown"
                            | "behind"
                            | "improve"
                            | "lead"
                            | "breadthMin"
                            | "spreadMin"
                    ) {
                        return Err(format!("알 수 없는 config 설정: {key}"));
                    }
                }
                serde_json::from_value(v.clone())
                    .map_err(|_| "config의 창은 정수, 비율은 유한한 숫자여야 합니다.".to_owned())?
            }
        };
        for w in [
            config.drawdown_window,
            config.ma_window,
            config.short_window,
            config.mid_window,
            config.long_window,
            config.breadth_window,
            config.breadth_change_window,
        ] {
            if !(1..=2500).contains(&w) {
                return Err("config의 창은 1 이상 2500 이하의 정수여야 합니다.".into());
            }
        }
        if config.drawdown_window < 2 {
            return Err("config의 drawdownWindow는 2 이상이어야 합니다.".into());
        }
        if config.ma_window < 2 {
            return Err("config의 maWindow는 2 이상이어야 합니다.".into());
        }
        if config.short_window > config.mid_window || config.mid_window > config.long_window {
            return Err(
                "config의 창은 shortWindow <= midWindow <= longWindow 순서여야 합니다.".into(),
            );
        }
        if [
            config.deep_drawdown,
            config.behind,
            config.improve,
            config.lead,
            config.breadth_min,
            config.spread_min,
        ]
        .iter()
        .any(|v| !v.is_finite())
        {
            return Err("config의 비율은 유한한 숫자여야 합니다.".into());
        }
        if !(0.0..=1.0).contains(&config.spread_min) {
            return Err("config의 spreadMin은 0 이상 1 이하여야 합니다.".into());
        }
        Ok(config)
    }
}
