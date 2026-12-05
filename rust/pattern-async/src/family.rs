//! 원본 `FAMILIES`의 다섯 계열과 결과 필드 이름.

use crate::Error;

/// 결과 필드를 붙이는 순서. 원본 `FAMILIES`와 같다.
pub const FAMILIES: [(&str, Family); 5] = [
    ("patternAnalysis", Family::Horizontal),
    ("flagAnalysis", Family::Flag),
    ("triangleAnalysis", Family::Triangle),
    ("structureAnalysis", Family::Structure),
    ("structureEvidenceV2", Family::Evidence),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Horizontal,
    Flag,
    Triangle,
    Structure,
    Evidence,
}

impl Family {
    /// `pattern_service`의 `family` 인자와 `supported` 이름.
    pub fn name(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Flag => "flag",
            Self::Triangle => "triangle",
            Self::Structure => "structure",
            Self::Evidence => "evidence",
        }
    }

    /// `_placeholder`·`attach`가 붙이는 결과 필드.
    pub fn field(self) -> &'static str {
        match self {
            Self::Horizontal => "patternAnalysis",
            Self::Flag => "flagAnalysis",
            Self::Triangle => "triangleAnalysis",
            Self::Structure => "structureAnalysis",
            Self::Evidence => "structureEvidenceV2",
        }
    }

    /// 구조 근거 v2만 공유 저장소 없이 계산한다.
    pub fn is_evidence(self) -> bool {
        self == Self::Evidence
    }

    /// `chart-pattern-publish`가 아는 네 계열. 근거 v2는 별도 경계다.
    pub fn publishable(self) -> Option<chart_pattern_publish::Family> {
        match self {
            Self::Horizontal => Some(chart_pattern_publish::Family::Horizontal),
            Self::Flag => Some(chart_pattern_publish::Family::Flag),
            Self::Triangle => Some(chart_pattern_publish::Family::Triangle),
            Self::Structure => Some(chart_pattern_publish::Family::Structure),
            Self::Evidence => None,
        }
    }
}

/// `_context`가 고정하는 (결과 필드, 계열) 한 쌍.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureSlot {
    pub field: &'static str,
    pub family: Family,
}

impl FeatureSlot {
    pub fn new(field: &'static str, family: Family) -> Self {
        Self { field, family }
    }
}

/// 원본 `FAMILIES`를 게이트가 켜진 순서대로 고른다.
pub fn enabled_features(
    gate: impl Fn(Family) -> Result<bool, Error>,
) -> Result<Vec<FeatureSlot>, Error> {
    let mut slots = Vec::new();
    for (field, family) in FAMILIES {
        if gate(family)? {
            slots.push(FeatureSlot::new(field, family));
        }
    }
    Ok(slots)
}
