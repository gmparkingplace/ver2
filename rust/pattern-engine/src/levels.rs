//! 수평선 사용자 설정. pattern-api의 저장 키·결과 키는 이 모듈이 만들지 않는다.
use crate::error::Error;
use chart_market_store::revision;
use serde_json::{Map, Number, Value};

/// 원본 `settings()`가 만든 `{support, resistance}` 두 값.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Levels {
    pub support: Option<f64>,
    pub resistance: Option<f64>,
}

impl Levels {
    /// 이미 숫자로 해석된 값을 원본과 같은 범위·순서 규칙으로 검사한다.
    pub fn new(support: Option<f64>, resistance: Option<f64>) -> Result<Self, Error> {
        for value in [support, resistance].into_iter().flatten() {
            if !value.is_finite() || value <= 0.0 {
                return Err(Error::InvalidLevels);
            }
        }
        if support
            .zip(resistance)
            .is_some_and(|(support, resistance)| support >= resistance)
        {
            return Err(Error::SupportMustBeBelowResistance);
        }
        Ok(Self {
            support,
            resistance,
        })
    }

    /// 원본 `horizontal_patterns.settings(value)`와 같은 JSON 검사.
    ///
    /// `None`과 JSON `null`은 빈 설정이다. 객체가 아니거나, 두 키 밖의 키가
    /// 있거나, 불리언·문자열·0 이하·비유한 수는 `invalid-levels`다.
    pub fn from_json(value: Option<&Value>) -> Result<Self, Error> {
        let Some(value) = value.filter(|value| !value.is_null()) else {
            return Ok(Self::default());
        };
        let Value::Object(object) = value else {
            return Err(Error::InvalidLevels);
        };
        if object
            .keys()
            .any(|key| key != "support" && key != "resistance")
        {
            return Err(Error::InvalidLevels);
        }
        let support = read_level(object, "support")?;
        let resistance = read_level(object, "resistance")?;
        Self::new(support, resistance)
    }

    /// 원본 반환 객체와 같은 키 순서·숫자형의 JSON.
    pub fn to_json(self) -> Value {
        let mut object = Map::new();
        object.insert("support".into(), option_number(self.support));
        object.insert("resistance".into(), option_number(self.resistance));
        Value::Object(object)
    }

    /// 원본 `revision(levels)[:16]`과 같은 설정 지문.
    pub fn config_id(self) -> Result<String, Error> {
        let revision =
            revision(&self.to_json()).map_err(|error| Error::Revision(error.to_string()))?;
        Ok(revision[..16].to_string())
    }
}

fn read_level(object: &Map<String, Value>, key: &str) -> Result<Option<f64>, Error> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => {
            let value = number.as_f64().ok_or(Error::InvalidLevels)?;
            if !value.is_finite() || value <= 0.0 {
                return Err(Error::InvalidLevels);
            }
            Ok(Some(value))
        }
        Some(_) => Err(Error::InvalidLevels),
    }
}

fn option_number(value: Option<f64>) -> Value {
    match value.and_then(Number::from_f64) {
        Some(number) => Value::Number(number),
        None => Value::Null,
    }
}
