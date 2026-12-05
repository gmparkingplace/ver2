//! 원본 모듈 전역(`pattern_service`, `market_cache`)을 주입 가능한 경계로 바꾼다.
//! 이 파일은 실제 설정·저장소를 스스로 열지 않는다.

use crate::family::{Family, FeatureSlot};
use crate::Error;
use chart_market_store::MarketStore;
use chart_pattern_publish::PatternPublisher;
use chart_service_policy::{Feature, Policy};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::sync::Arc;
use std::time::SystemTime;

/// 계산·게시 경계. 실제 구현은 `chart-pattern-publish`가 맡는다.
pub trait PatternExecutor: Send + Sync {
    fn evaluate(
        &self,
        family: Family,
        payload: &Value,
        levels: Option<&Value>,
    ) -> Result<Value, Error>;
}

/// 구조 근거 v2 계산기 주입. 아직 제품 계산기가 없으면 `None`이다.
pub type EvidenceFn = Arc<dyn Fn(&Value) -> Result<Value, Error> + Send + Sync>;

/// 원본 `_context`·`_placeholder`·`_attach_frozen`이 읽는 여섯 경계.
pub trait PatternServices: Send + Sync {
    fn gate(&self, family: Family) -> Result<bool, Error>;
    fn shared_enabled(&self) -> Result<bool, Error>;
    fn supported(&self, symbol: &str, timeframe: &str, family: Family) -> bool;
    fn evidence_supported(&self, symbol: &str, timeframe: &str) -> bool;
    /// 제출 시점의 저장소 참조를 고정한다. 반환한 실행기는 그 저장소만 쓴다.
    fn freeze(&self) -> Result<Arc<dyn PatternExecutor>, Error>;
    /// `store.lock` 안에서 읽은 설정의 깊은 복사본.
    fn settings(&self, symbol: &str, timeframe: &str) -> Result<Value, Error>;
    fn evaluate_evidence(&self, payload: &Value) -> Result<Value, Error>;
}

/// 제출 시점에 고정한 기능 목록·저장소·설정.
pub struct Context {
    pub features: Vec<FeatureSlot>,
    pub shared: bool,
    pub executor: Option<Arc<dyn PatternExecutor>>,
    pub levels: Option<Value>,
}

impl Clone for Context {
    fn clone(&self) -> Self {
        Self {
            features: self.features.clone(),
            shared: self.shared,
            executor: self.executor.as_ref().map(Arc::clone),
            levels: self.levels.clone(),
        }
    }
}

/// `chart-pattern-publish::PatternPublisher`를 실행기로 감싼다.
pub struct PublisherExecutor {
    publisher: Arc<PatternPublisher>,
}

impl PublisherExecutor {
    pub fn new(publisher: Arc<PatternPublisher>) -> Self {
        Self { publisher }
    }
}

impl PatternExecutor for PublisherExecutor {
    fn evaluate(
        &self,
        family: Family,
        payload: &Value,
        levels: Option<&Value>,
    ) -> Result<Value, Error> {
        let family = family.publishable().ok_or(Error::EvidenceUnavailable)?;
        self.publisher
            .evaluate_family_with_levels(
                family,
                payload,
                DateTime::<Utc>::from(SystemTime::now()),
                levels,
            )
            .map_err(Error::Publisher)
    }
}

/// 실제 제품 연결. `publisher`와 `store`가 같은 저장소를 가리켜야 한다.
pub struct ServiceStack {
    policy: Arc<Policy>,
    store: Arc<MarketStore>,
    executor: Arc<dyn PatternExecutor>,
    evidence: Option<EvidenceFn>,
}

impl ServiceStack {
    pub fn new(
        policy: Arc<Policy>,
        store: Arc<MarketStore>,
        publisher: Arc<PatternPublisher>,
        evidence: Option<EvidenceFn>,
    ) -> Self {
        let executor: Arc<dyn PatternExecutor> =
            Arc::new(PublisherExecutor::new(Arc::clone(&publisher)));
        Self {
            policy,
            store,
            executor,
            evidence,
        }
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    fn feature(family: Family) -> Feature {
        match family {
            Family::Horizontal => Feature::HorizontalPatterns,
            Family::Flag => Feature::FlagPatterns,
            Family::Triangle => Feature::TrianglePatterns,
            Family::Structure => Feature::StructurePatterns,
            Family::Evidence => Feature::StructureEvidenceV2,
        }
    }
}

impl PatternServices for ServiceStack {
    fn gate(&self, family: Family) -> Result<bool, Error> {
        self.policy
            .feature(Self::feature(family))
            .map_err(|error| Error::Policy(error.to_string()))
    }

    fn shared_enabled(&self) -> Result<bool, Error> {
        self.policy
            .shared_cache()
            .map_err(|error| Error::Policy(error.to_string()))
    }

    fn supported(&self, symbol: &str, timeframe: &str, family: Family) -> bool {
        !family.is_evidence() && chart_pattern_api::supported(symbol, timeframe, family.name())
    }

    fn evidence_supported(&self, symbol: &str, timeframe: &str) -> bool {
        timeframe == "D" && !symbol.starts_with('^') && !chart_market_universe::is_coin(symbol)
    }

    fn freeze(&self) -> Result<Arc<dyn PatternExecutor>, Error> {
        Ok(Arc::clone(&self.executor))
    }

    fn settings(&self, symbol: &str, timeframe: &str) -> Result<Value, Error> {
        let value = self
            .store
            .get(&chart_pattern_api::settings_key(symbol, timeframe))?;
        let saved = value
            .as_ref()
            .and_then(Value::as_object)
            .and_then(|map| map.get("levels"));
        chart_pattern_api::settings(saved).map_err(Error::Store)
    }

    fn evaluate_evidence(&self, payload: &Value) -> Result<Value, Error> {
        match &self.evidence {
            Some(calculate) => calculate(payload),
            None => Err(Error::EvidenceUnavailable),
        }
    }
}
