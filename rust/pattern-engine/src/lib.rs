//! 차트 보조기의 수평선 패턴 계산 순수 Rust 라이브러리.
//!
//! 원본은 `scripts/horizontal_patterns.py`와 `scripts/pattern_math.py`다. 이 크레이트는
//! 입력 검증, 연속 분봉 구간, ATR, 수평선 교차·재시험·이탈, 패턴·사건 식별자만
//! 계산한다. 네트워크·사용자 설정 저장·공급처·운영 DB·SQLite 조회는 하지 않는다.
//! 저장 키·결과 키·표시 창은 `pattern-api`가 맡고, 이 크레이트는 금액·시각·식별자
//! 계산 결과만 돌려준다.
#![forbid(unsafe_code)]

mod error;
pub mod horizontal;
pub mod input;
pub mod levels;
pub mod math;
pub mod segment;

pub use error::Error;
pub use horizontal::{
    analyze, analyze_json, analyze_values, config_id, settings, Analysis, Event, EventKind,
    JsonParams, LevelStatus, LevelView, Params, Profile, TimelineRow, TimelineStatus,
    VolumeEvidence, RULE,
};
pub use input::{
    decode_candles, decode_confirmed, parse_daily_stamp, validate_candles, BarTime, Candle,
    Direction, Timeframe,
};
pub use levels::Levels;
pub use math::{
    atr14, channel_coverage, fit, line, pivots, retest_event, volume_evidence,
    volume_evidence_label, Displayed, Line, PivotPrefix, PivotSet, Retest, RetestPattern,
};
pub use segment::{segment_cutoff, split_segments, DataWarning, Segment, SegmentSet};
