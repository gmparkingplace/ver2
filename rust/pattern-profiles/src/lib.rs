//! 차트 보조기 flag·triangle·structure 패턴의 공통 감도와 분석 관문.
//!
//! 원본은 `scripts/pattern_profiles.py`와 `scripts/pattern_math.py`의
//! `validated`·`analyze_contiguous`이며, 세 가족 엔진의 공통 앞·뒷부분을
//! [run] 하나로 모은다. 가족별 기하·사건 계산은 이 크레이트에 없다.
//!
//! - [parameters]·[rule_version]: 두 감도와 `family-tf-vN` 규칙 문자열
//! - [run]: 입력 검증, 일반·legacy·결측 구간 분할, 구간 결과 병합, 원문
//!   `confirmedThrough` 보존, 원본 CPython 예외 문구
//! - [Thresholds]·[StructureThresholds]: Python 키와 같은 공개 필드
//!
//! 네트워크·공급처·사용자 설정·DB·화면·저장 키는 다루지 않는다. 수평선 엔진은
//! 자체 규칙을 쓰므로 [rule_version]의 대상이 아니다.
#![forbid(unsafe_code)]

pub mod harness;
mod original;
pub mod thresholds;

pub use harness::{run, INVALID_RESULT};
pub use thresholds::{
    parameters, rule_version, StructureThresholds, Thresholds, BALANCED, FAMILIES, LEGACY,
    UNKNOWN_PROFILE, UNSUPPORTED_TIMEFRAME,
};
