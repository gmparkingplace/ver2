//! 기능 동의·공급처 선택·게이트 조건. 원본 모듈의 전역 상태는 만들지 않는다.

use crate::config::{self, Config, Env};
use crate::json::{JsonKind, Slim};
use std::fmt;
use std::path::{Path, PathBuf};

/// 기본값이 꺼진 기능과 탐색 기능의 스위치.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feature {
    SharedCache,
    ServerMonitor,
    HorizontalPatterns,
    FlagPatterns,
    TrianglePatterns,
    StructurePatterns,
    StructureEvidenceV2,
    SectorExplorerV2,
}

impl Feature {
    pub const ALL: [Feature; 8] = [
        Feature::SharedCache,
        Feature::ServerMonitor,
        Feature::HorizontalPatterns,
        Feature::FlagPatterns,
        Feature::TrianglePatterns,
        Feature::StructurePatterns,
        Feature::StructureEvidenceV2,
        Feature::SectorExplorerV2,
    ];

    pub fn env_key(self) -> &'static str {
        match self {
            Feature::SharedCache => "CHART_SHARED_CACHE",
            Feature::ServerMonitor => "CHART_SERVER_MONITOR",
            Feature::HorizontalPatterns => "CHART_HORIZONTAL_PATTERNS",
            Feature::FlagPatterns => "CHART_FLAG_PATTERNS",
            Feature::TrianglePatterns => "CHART_TRIANGLE_PATTERNS",
            Feature::StructurePatterns => "CHART_STRUCTURE_PATTERNS",
            Feature::StructureEvidenceV2 => "CHART_STRUCTURE_EVIDENCE_V2",
            Feature::SectorExplorerV2 => "CHART_SECTOR_EXPLORER_V2",
        }
    }

    pub fn config_key(self) -> &'static str {
        match self {
            Feature::SharedCache => "sharedMarketCache",
            Feature::ServerMonitor => "serverMonitor",
            Feature::HorizontalPatterns => "horizontalPatterns",
            Feature::FlagPatterns => "flagPatterns",
            Feature::TrianglePatterns => "trianglePatterns",
            Feature::StructurePatterns => "structurePatterns",
            Feature::StructureEvidenceV2 => "structureEvidenceV2",
            Feature::SectorExplorerV2 => "sectorExplorerV2",
        }
    }

    /// 파일이 없을 때 켜지는 유일한 스위치. 읽기 오류·잘못된 JSON에서는 꺼진다.
    pub fn default_on(self) -> bool {
        self == Feature::SectorExplorerV2
    }
}

/// `.local.json`의 `auto | toss | yfinance`. 그 밖의 값은 모두 Yahoo다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Provider {
    Auto,
    Toss,
    #[default]
    Yfinance,
}

impl Provider {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Provider::Auto),
            "toss" => Some(Provider::Toss),
            "yfinance" => Some(Provider::Yfinance),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Auto => "auto",
            Provider::Toss => "toss",
            Provider::Yfinance => "yfinance",
        }
    }
}

/// 원본에서 처리되지 않는 `AttributeError` 하나만 표현한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyError {
    Attribute { kind: JsonKind },
}

impl PolicyError {
    pub fn attribute(kind: JsonKind) -> Self {
        PolicyError::Attribute { kind }
    }

    pub fn kind(self) -> JsonKind {
        match self {
            PolicyError::Attribute { kind } => kind,
        }
    }

    pub fn python_type(self) -> &'static str {
        "AttributeError"
    }

    pub fn message(self) -> String {
        format!(
            "'{}' object has no attribute 'get'",
            self.kind().python_type()
        )
    }
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for PolicyError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatternFamily {
    Horizontal,
    Flag,
    Triangle,
    Structure,
}

/// `sector_watch._gate()`가 돌려주는 세 가지 사유.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectorGate {
    ExplorerDisabled,
    SharedCacheDisabled,
    UnsupportedProviderMode,
}

impl SectorGate {
    pub fn reason(self) -> &'static str {
        match self {
            SectorGate::ExplorerDisabled => "explorer-disabled",
            SectorGate::SharedCacheDisabled => "shared-cache-disabled",
            SectorGate::UnsupportedProviderMode => "unsupported-provider-mode",
        }
    }
}

/// `serve_dashboard._pattern_attachment`가 고르는 부착 함수.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attachment {
    Deferred,
    Shared,
    EvidenceOnly,
}

impl Attachment {
    pub fn module(self) -> &'static str {
        match self {
            Attachment::Deferred => "pattern_async",
            Attachment::Shared | Attachment::EvidenceOnly => "pattern_service",
        }
    }

    pub fn function(self) -> &'static str {
        match self {
            Attachment::Deferred | Attachment::Shared => "attach",
            Attachment::EvidenceOnly => "attach_evidence",
        }
    }
}

pub const DEFAULT_WATCH_RULES: [&str; 2] = ["horizontal", "flag"];
pub const MONITOR_INPUT_LIMIT: usize = 100;
pub const MONITOR_SYMBOL_LIMIT: usize = 20;
pub const MONITOR_FOCUS_LIMIT: usize = 3;

/// 규칙이 없는 감시 항목의 기본값. 원본 `watch_items`는 `sorted(set(...))`을 저장한다.
pub fn default_watch_rules(triangles: bool) -> Vec<&'static str> {
    let mut rules = DEFAULT_WATCH_RULES.to_vec();
    if triangles {
        rules.push("triangle");
    }
    rules.sort_unstable();
    rules
}

/// 명시한 루트와 환경 스냅숏으로만 설정을 읽는다.
#[derive(Clone, Debug)]
pub struct Policy {
    root: PathBuf,
    env: Env,
}

impl Policy {
    pub fn new(root: impl Into<PathBuf>, env: Env) -> Self {
        Self {
            root: root.into(),
            env,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn env(&self) -> &Env {
        &self.env
    }

    fn env_flag(&self, key: &str) -> Option<bool> {
        self.env.get(key).map(|value| value.to_str() == Some("1"))
    }

    /// `opt_in.opted_in(root, env, key)`와 같은 반환·예외.
    pub fn opted_in(&self, env_key: &str, config_key: &str) -> Result<bool, PolicyError> {
        if let Some(value) = self.env_flag(env_key) {
            return Ok(value);
        }
        match config::read(&self.root) {
            Config::Missing | Config::Io | Config::Invalid => Ok(false),
            Config::NonObject(kind) => Err(PolicyError::attribute(kind)),
            Config::Object(pairs) => Ok(config::lookup(&pairs, config_key)
                .is_some_and(|value| matches!(value, Slim::Bool(true)))),
        }
    }

    pub fn feature(&self, feature: Feature) -> Result<bool, PolicyError> {
        if feature == Feature::SectorExplorerV2 {
            Ok(self.sector_explorer_v2())
        } else {
            self.opted_in(feature.env_key(), feature.config_key())
        }
    }

    pub fn shared_cache(&self) -> Result<bool, PolicyError> {
        self.opted_in("CHART_SHARED_CACHE", "sharedMarketCache")
    }

    pub fn server_monitor(&self) -> Result<bool, PolicyError> {
        self.opted_in("CHART_SERVER_MONITOR", "serverMonitor")
    }

    pub fn horizontal_patterns(&self) -> Result<bool, PolicyError> {
        self.opted_in("CHART_HORIZONTAL_PATTERNS", "horizontalPatterns")
    }

    pub fn flag_patterns(&self) -> Result<bool, PolicyError> {
        self.opted_in("CHART_FLAG_PATTERNS", "flagPatterns")
    }

    pub fn triangle_patterns(&self) -> Result<bool, PolicyError> {
        self.opted_in("CHART_TRIANGLE_PATTERNS", "trianglePatterns")
    }

    pub fn structure_patterns(&self) -> Result<bool, PolicyError> {
        self.opted_in("CHART_STRUCTURE_PATTERNS", "structurePatterns")
    }

    pub fn structure_evidence_v2(&self) -> Result<bool, PolicyError> {
        self.opted_in("CHART_STRUCTURE_EVIDENCE_V2", "structureEvidenceV2")
    }

    /// `sector_feature.enabled()`: 파일 없음은 참, 그 밖의 실패·비객체는 거짓.
    pub fn sector_explorer_v2(&self) -> bool {
        if let Some(value) = self.env_flag("CHART_SECTOR_EXPLORER_V2") {
            return value;
        }
        match config::read(&self.root) {
            Config::Missing => true,
            Config::Io | Config::Invalid | Config::NonObject(_) => false,
            Config::Object(pairs) => !config::lookup(&pairs, "sectorExplorerV2")
                .is_some_and(|value| matches!(value, Slim::Bool(false))),
        }
    }

    /// `tf == "H4"`만 H4 정책을 쓰고, 그 밖의 값은 일봉 정책을 쓴다.
    pub fn provider_choice(&self, timeframe: &str) -> Result<Provider, PolicyError> {
        let (env_key, config_key) = if timeframe == "H4" {
            ("CHART_H4_PROVIDER", "h4Provider")
        } else {
            ("CHART_MARKET_PROVIDER", "marketProvider")
        };
        if let Some(raw) = self.env.get(env_key) {
            return Ok(raw
                .to_str()
                .and_then(Provider::parse)
                .unwrap_or(Provider::Yfinance));
        }
        match config::read(&self.root) {
            Config::Missing | Config::Io | Config::Invalid => Ok(Provider::Yfinance),
            Config::NonObject(kind) => Err(PolicyError::attribute(kind)),
            Config::Object(pairs) => Ok(match config::lookup(&pairs, config_key) {
                Some(Slim::String(value)) => Provider::parse(value).unwrap_or(Provider::Yfinance),
                _ => Provider::Yfinance,
            }),
        }
    }

    /// `sector_watch._gate()`의 우선순위를 그대로 평가한다.
    pub fn sector_watch_gate(&self) -> Result<Option<SectorGate>, PolicyError> {
        if !self.sector_explorer_v2() {
            return Ok(Some(SectorGate::ExplorerDisabled));
        }
        if !self.shared_cache()? {
            return Ok(Some(SectorGate::SharedCacheDisabled));
        }
        if self.provider_choice("D")? != Provider::Yfinance {
            return Ok(Some(SectorGate::UnsupportedProviderMode));
        }
        Ok(None)
    }

    /// `monitor_service.start_runtime()`의 조건. 작업자는 시작하지 않는다.
    pub fn monitor_start(&self) -> Result<bool, PolicyError> {
        if !self.server_monitor()? {
            return Ok(false);
        }
        if !self.shared_cache()? {
            return Ok(false);
        }
        if self.horizontal_patterns()? {
            return Ok(true);
        }
        if self.flag_patterns()? {
            return Ok(true);
        }
        self.triangle_patterns()
    }

    /// `monitor_service.handle()`의 503 조건.
    pub fn monitor_http(&self) -> Result<bool, PolicyError> {
        if !self.server_monitor()? {
            return Ok(false);
        }
        self.shared_cache()
    }

    /// `pattern_service.handle()`의 503 조건.
    pub fn patterns_http(&self) -> Result<bool, PolicyError> {
        if self.horizontal_patterns()?
            || self.flag_patterns()?
            || self.triangle_patterns()?
            || self.structure_patterns()?
        {
            self.shared_cache()
        } else {
            Ok(false)
        }
    }

    pub fn pattern_family(&self, family: PatternFamily) -> Result<bool, PolicyError> {
        match family {
            PatternFamily::Horizontal => self.horizontal_patterns(),
            PatternFamily::Flag => self.flag_patterns(),
            PatternFamily::Triangle => self.triangle_patterns(),
            PatternFamily::Structure => self.structure_patterns(),
        }
    }

    /// `pattern_service.attach()`의 조기 반환 조건(병행 근거 포함).
    pub fn pattern_attach_any(&self) -> Result<bool, PolicyError> {
        if self.horizontal_patterns()? {
            return Ok(true);
        }
        if self.flag_patterns()? {
            return Ok(true);
        }
        if self.triangle_patterns()? {
            return Ok(true);
        }
        if self.structure_patterns()? {
            return Ok(true);
        }
        self.structure_evidence_v2()
    }

    /// `prepare_screener`의 409 조건과 같은 Yahoo 일봉 요구.
    pub fn yahoo_daily_required(&self) -> Result<bool, PolicyError> {
        Ok(self.provider_choice("D")? == Provider::Yfinance)
    }

    /// `_pattern_attachment(defer_patterns, shared=...)`의 선택.
    pub fn attachment(&self, defer_patterns: bool, shared: bool) -> Attachment {
        if defer_patterns {
            Attachment::Deferred
        } else if shared {
            Attachment::Shared
        } else {
            Attachment::EvidenceOnly
        }
    }

    /// 규칙이 없는 감시 항목의 기본값을 현재 삼각수렴 스위치로 계산한다.
    pub fn default_watch_rules(&self) -> Result<Vec<&'static str>, PolicyError> {
        Ok(default_watch_rules(self.triangle_patterns()?))
    }
}
