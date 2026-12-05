# 공개 API

패키지 `chart-pattern-engine`, 라이브러리 `chart_pattern_engine`이다.
오류는 모두 `Result<_, chart_pattern_engine::Error>`다.

## 빠른 입구

```rust
use chart_pattern_engine::{analyze_json, JsonParams};

let result = analyze_json(
    &candles, // serde_json::Value 배열
    JsonParams {
        symbol: "005930.KS",
        timeframe: "D",
        confirmed_through: Some(&last_confirmed_time),
        provisional: false,
        levels: None, // 또는 {"support": 90000, "resistance": 95000}
        profile: "balanced",
    },
)?;
// result는 원본 horizontal_patterns.analyze 반환과 같은 키 순서의 객체다.
```

원본과 같은 위치 인자 입구:

```rust
let result = analyze_values(
    &candles,
    symbol,
    Some(&last_confirmed_time),
    false,
    levels.as_ref(),
    timeframe,
    "balanced",
)?;
```

타입 입구:

```rust
use chart_pattern_engine::{analyze, Levels, Params, Profile, Timeframe};

let analysis = analyze(
    &candles, // &[Candle]
    &Params::new(
        symbol,
        Timeframe::parse(timeframe)?,
        Some(cutoff),
        false,
        Levels::new(Some(90.0), Some(110.0))?,
        Profile::Balanced,
    ),
)?;
let json = analysis.to_json();
```

`analyze_json`은 원본 함수와 같은 순서로 설정 → 주기 → 봉 → 확정 기준을
검증한다. `Params.levels`는 `Levels::new`로 한 번 더 검사한다.

## 결과

`Analysis::to_json()`은 다음 키 순서를 쓴다.

```text
symbol, timeframe, ruleVersion, levels, configId, confirmedThrough,
timeline, events[, segmentCount, dataWarnings]
```

- `levels`: `support`, `resistance` (없으면 `null`)
- `timeline[]`: `barTime`, `confirmed`, `status`, `levels[]`
- `timeline[].levels[]`: `type`, `direction`, `boundary`, `triggerPrice`,
  `invalidationPrice`, `atr14Previous`, `rvol20Previous`, `volumeEvidence`,
  `barTime`, `close`, `status`[, `patternId`]
- `events[]`: 위 수평선 필드와 `status`, `patternId`, `eventType`,
  `confirmedBarTime`, `anchorTime`, `ruleVersion`[, `timeframe`], `eventId`

`status`는 `forming`, `confirmed`, `paused`, `breakout-pending` 중 하나이며,
사건의 `status`와 `eventType`은 `confirmed`, `retested`, `failed` 중 하나다.

## 주요 타입

| 타입 | 설명 |
|---|---|
| `Timeframe` | `D`, `M5`, `M15`, `M30`, `H1`, `H2`, `H4` |
| `BarTime` | `Daily(NaiveDate)` 또는 `Intraday(i64)` |
| `Candle` | 시각, OHLCV, `missingBarsBefore` |
| `Levels` | 검증된 지지·저항 설정 |
| `Profile` | `Legacy`, `Balanced`, `Other`(원본의 기타 이름) |
| `Analysis` | 계산 결과와 `to_json`. `confirmed_through_value`는 JSON 입구가 받은 확정 시각 원문 표기 |
| `Event`, `TimelineRow`, `LevelView` | 결과 구성 요소 |
| `Segment`, `SegmentSet`, `DataWarning` | 분봉 연속 구간 |
| `Line`, `PivotPrefix`, `RetestPattern` | 공용 기하 계산 |

## 공용 함수

```rust
pub fn atr14(rows: &[Candle]) -> Vec<Option<f64>>;
pub fn fit(points: &[(f64, f64)]) -> Result<Line, Error>;
pub fn line(model: &Line, index: f64) -> f64;
pub fn channel_coverage(rows: &[Candle], start: usize, end: usize,
                        upper: &Line, lower: &Line, tolerance: f64)
    -> Result<(f64, usize), Error>;
pub fn pivots(rows: &[Candle], through: usize) -> Result<PivotSet, Error>;
pub fn split_segments(rows: &[Candle], symbol: &str, timeframe: Timeframe,
                      confirmed_through: Option<BarTime>, provisional: bool,
                      legacy: bool) -> Option<SegmentSet>;
pub fn segment_cutoff(rows: &[Candle], confirmed_through: Option<BarTime>)
    -> Option<BarTime>;
pub fn volume_evidence(rows: &[Candle], end: usize)
    -> Result<(Option<f64>, &'static str), Error>;
pub fn retest_event(pattern: RetestPattern, row: &Candle, displayed: Displayed)
    -> Option<Retest>;
```

`split_segments`는 원본 `analyze_contiguous`의 경계·확정 시각·경고를 만들고,
엔진별 결과 병합은 호출자가 맡는다. `horizontal::analyze`가 이 함수를 쓴다.

## 오류 코드

| `Error::code()` | 원본 대응 |
|---|---|
| `invalid-levels` | `ValueError` |
| `support-must-be-below-resistance` | `ValueError` |
| `unsupported-pattern-timeframe` | `ValueError` |
| `invalid-row` | 비객체 봉 `TypeError` |
| `invalid-bar-order` | `ValueError` |
| `invalid-ohlcv` | `ValueError` |
| `missing-field` | `KeyError` (필드 이름은 `missing_field()`) |
| `invalid-confirmed-cutoff` | `ValueError` |
| `invalid-date` | `date.fromisoformat`의 `ValueError` |
| `zero-division` | `ZeroDivisionError` |
| `index-out-of-range` | `IndexError` 계열 |
| `non-finite-result` | `allow_nan=False` 직렬화 실패 계열 |
| `revision-error` | 개정 지문 계산 실패 |

`invalid-date`의 표시 문자열은 일반화되어 있다. 원본 CPython 메시지 원문은
검산 기준선에 보관한다.

## pattern-api 연결

`rust/pattern-api`가 다음을 계속 소유한다.

- `settings_key`: 종목·주기별 설정 저장 키
- `result_key`: 결과 저장 키
- `window::project`: 3개월 표시 창과 사건 필터
- HTTP 경로·인증·오류 봉투

중복을 피하는 연결 방법:

1. `pattern-api::settings(...)`가 만든 `Value`를
   `chart_pattern_engine::Levels::from_json(Some(&value))`로 해석한다.
2. `levels.config_id()`가 `revision(levels)[..16]`과 같은 설정 지문을 준다.
   `result_key`의 설정 지문 부분은 이 값을 써도 된다.
3. 같은 `Value` 봉 배열을 `analyze_json`에 넘기고, 반환 객체에
   `sourceFetchedAt`·`sourceStatus` 같은 서비스 필드를 덧붙인다.
4. `Timeframe::parse`가 `valid_timeframe`과 같은 주기 집합을 제공한다.
5. 표시 창·최근 사건 필터는 엔진 결과에 적용하지 않고 `pattern-api`의
   `window::project`가 맡는다.

이 크레이트에는 `settings_key`, `result_key`, `window`에 해당하는 함수가 없다.
