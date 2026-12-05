//! 원본 `scripts/pattern_profiles.py`의 두 감도와 규칙 식별자.
//!
//! flag·triangle·structure 세 계열이 같은 기준값을 쓴다. 수평선 엔진은 자체
//! `horizontal-<tf>-v1` 규칙을 쓰므로 이 모듈의 대상이 아니다. `legacy`는
//! 읽기 전용 비교용이며 화면 모드가 아니다.
use chart_pattern_engine::Timeframe;

/// `structure` 하위 설정. Python `PROFILES[profile]['structure']`와 같은 키다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StructureThresholds {
    /// 추세선 기울기 허용 배수.
    pub tolerance: f64,
    /// 목선 판정 폭(ATR 배수).
    pub neckline: f64,
    /// 피벗 사이 최소 간격(봉).
    pub min_sep: usize,
    /// 구조 최대 폭(봉).
    pub max_bars: usize,
    /// 머리 초과 폭(ATR 배수).
    pub head_atr: f64,
    /// 목선 이탈 후 표시 봉 수.
    pub confirm_bars: usize,
}

/// 한 감도의 기준값. 필드 이름은 Python 사전 키와 같고, 개수 필드는 `usize`,
/// 나머지는 `f64`다. Python의 `version`·`triangle_contacts`·`triangle_min`·
/// `flag_max`·`max_outside_run`과 `structure`의 세 개수 필드가 `usize`다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    /// 규칙 버전. 분봉 H4·balanced만 `rule_version`이 3으로 올린다.
    pub version: usize,
    /// 추세선 적합 잔차 허용(ATR 배수).
    pub fit_atr: f64,
    /// 채널 내부 봉 비율 하한.
    pub containment: f64,
    /// 평평한 기울기 상한(ATR 배수).
    pub flat_slope: f64,
    /// 추세 기울기 하한(ATR 배수).
    pub trend_slope: f64,
    /// 삼각형 최소 접점 수.
    pub triangle_contacts: usize,
    /// 삼각형 최소 구간(봉).
    pub triangle_min: usize,
    /// 수렴 비율 상한.
    pub convergence: f64,
    /// 깃대 이동 최소(ATR 배수).
    pub pole_atr: f64,
    /// 깃대 조정 기울기 허용(ATR 배수).
    pub flag_slope: f64,
    /// 상·하단 기울기 평행 허용(ATR 배수).
    pub parallel_atr: f64,
    /// 최대 되돌림 비율.
    pub retracement: f64,
    /// 깃대 조정 최대 봉 수.
    pub flag_max: usize,
    /// 채널 이탈 최장 연속 봉 수 상한. 0이면 검사하지 않는다.
    pub max_outside_run: usize,
    /// 구조 패턴 설정.
    pub structure: StructureThresholds,
}

/// 원본 `PROFILES['legacy']` (version 1).
pub const LEGACY: Thresholds = Thresholds {
    version: 1,
    fit_atr: 0.25,
    containment: 0.8,
    flat_slope: 0.02,
    trend_slope: 0.03,
    triangle_contacts: 5,
    triangle_min: 10,
    convergence: 0.6,
    pole_atr: 3.0,
    flag_slope: 0.02,
    parallel_atr: 0.08,
    retracement: 0.5,
    flag_max: 20,
    max_outside_run: 0,
    structure: StructureThresholds {
        tolerance: 0.2,
        neckline: 0.1,
        min_sep: 3,
        max_bars: 60,
        head_atr: 0.3,
        confirm_bars: 10,
    },
};

/// 원본 `PROFILES['balanced']` (version 2).
pub const BALANCED: Thresholds = Thresholds {
    version: 2,
    fit_atr: 0.4,
    containment: 0.7,
    flat_slope: 0.03,
    trend_slope: 0.02,
    triangle_contacts: 5,
    triangle_min: 8,
    convergence: 0.75,
    pole_atr: 2.5,
    flag_slope: 0.03,
    parallel_atr: 0.12,
    retracement: 0.618,
    flag_max: 30,
    max_outside_run: 2,
    structure: StructureThresholds {
        tolerance: 0.25,
        neckline: 0.1,
        min_sep: 3,
        max_bars: 60,
        head_atr: 0.25,
        confirm_bars: 10,
    },
};

/// 원본 `rule_version`이 받는 세 계열.
pub const FAMILIES: [&str; 3] = ["flag", "triangle", "structure"];

/// 원본 `ValueError('unsupported-pattern-timeframe')`.
pub const UNSUPPORTED_TIMEFRAME: &str = "unsupported-pattern-timeframe";
/// 원본 `ValueError('unknown-pattern-profile')`.
pub const UNKNOWN_PROFILE: &str = "unknown-pattern-profile";

/// 원본 `parameters(profile)`.
///
/// `legacy`·`balanced`만 받고 그 밖의 이름은 `unknown-pattern-profile`이다.
/// 반환값은 정적 상수라 호출자가 복사하거나 참조로 보관할 수 있다.
pub fn parameters(profile: &str) -> Result<&'static Thresholds, String> {
    match profile {
        "legacy" => Ok(&LEGACY),
        "balanced" => Ok(&BALANCED),
        _ => Err(UNKNOWN_PROFILE.into()),
    }
}

/// 원본 `rule_version(family, timeframe, profile)`.
///
/// `family`가 세 계열이 아니거나 `timeframe`이 `D`·분봉 집합 밖이면
/// `unsupported-pattern-timeframe`이다. H4·balanced만 버전 3이고, 그 밖에는
/// 감도의 `version`을 쓴다.
pub fn rule_version(family: &str, timeframe: &str, profile: &str) -> Result<String, String> {
    let timeframe = Timeframe::parse(timeframe).map_err(|_| UNSUPPORTED_TIMEFRAME.to_string())?;
    if !is_family(family) {
        return Err(UNSUPPORTED_TIMEFRAME.into());
    }
    let config = parameters(profile)?;
    Ok(rule_name(
        family,
        timeframe,
        version_for(timeframe, profile, config),
    ))
}

/// 원본과 같은 규칙 문자열 `"{family}-{timeframe}-v{version}"`.
pub(crate) fn rule_name(family: &str, timeframe: Timeframe, version: usize) -> String {
    format!(
        "{family}-{}-v{version}",
        timeframe.as_str().to_ascii_lowercase()
    )
}

/// 이미 읽은 감도로 버전만 고른다. H4·balanced는 감도 `version`(2)이 아니라 3이다.
pub(crate) fn version_for(timeframe: Timeframe, profile: &str, config: &Thresholds) -> usize {
    if timeframe == Timeframe::H4 && profile == "balanced" {
        3
    } else {
        config.version
    }
}

/// `rule_version`이 받는 계열인지.
pub(crate) fn is_family(family: &str) -> bool {
    FAMILIES.contains(&family)
}
