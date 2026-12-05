# chart-pattern-profiles

차트 보조기 flag·triangle·structure 패턴의 **공통 관문**을 순수 Rust로 옮긴
라이브러리다. 원본은 `scripts/pattern_profiles.py`와 `scripts/pattern_math.py`의
`validated`·`analyze_contiguous`이며, 세 가족 `analyze` 함수의 공통 앞·뒷부분을
[`run`](src/harness.rs) 하나로 모은다.

가족별 기하·사건 계산(깃대, 삼각형, 구조 목선)은 **이 크레이트에 없다.** 각 가족
담당자가 [`run`]의 `compute`에 자기 계산기를 넘긴다. 수평선 엔진은 자체
`horizontal-<tf>-v1` 규칙을 쓰므로 이 크레이트의 대상이 아니다.

## 범위

포함:

- `legacy`·`balanced` 두 감도와 `structure` 하위 설정
- `family-timeframe-vN` 규칙 문자열(`H4`·`balanced`만 v3)
- 봉 시각·순서·OHLCV·확정 기준 검증(원본 `pattern_math.validated`)과 그 자리에서
  나는 **원본 CPython 예외 문구**
- 일봉·legacy의 단일 경로, 분봉 비레거시의 결측 구간 분할
- 구간별 `compute` 호출, `timeline`·`events` 병합, `segmentCount`·`dataWarnings`
- 호출자가 준 `confirmedThrough` **원문 표기** 보존

제외:

- 가족별 패턴 후보·사건·타임라인 계산과 결과 키 구성
- 수평선 엔진, `settings_key`·`result_key`·표시 창(`pattern-api` 소유)
- HTTP·SSE·SQLite·공급처·사용자 설정·화면·배포
- CLI 동등성, 공식 `rust-anything gate` 통과

## 접점

```rust
pub fn run(
    candles: &serde_json::Value,
    params: chart_pattern_engine::JsonParams<'_>,
    family: &str,
    compute: impl FnMut(
        &[chart_pattern_engine::Candle],
        &str,
        chart_pattern_engine::Timeframe,
        Option<chart_pattern_engine::BarTime>,
        bool,
        &Thresholds,
        &str,
    ) -> Result<serde_json::Value, String>,
) -> Result<serde_json::Value, String>
```

`compute`가 받는 순서는 `rows, symbol, timeframe, cutoff, provisional, config, rule`이다.

- `rows`: 이미 검증된 **이 구간**의 봉. 인덱스는 구간 기준이다.
- `cutoff`: 이 구간에서 확정된 마지막 봉 시각. 없으면 `None`.
- `provisional`: 마지막 구간에만 원본 `provisional`이 전달된다.
- `config`: `legacy` 또는 `balanced` 감도. `&'static` 상수를 가리킨다.
- `rule`: `flag-d-v2`, `structure-h4-v3` 같은 규칙 문자열.

`params.levels`는 원본 세 가족이 읽지 않으므로 **검사하지도 전달하지도 않는다.**

`compute`의 반환 객체는 `timeline`·`events` 배열을 가져야 한다(병합 경로).
`run`은 두 경로 모두에서 다음을 소유한다.

- `confirmedThrough`: 호출자가 준 JSON 원문(예: `123.0`, `"2026-01-05"`, `null`)
- 병합 경로: `timeline`·`events` 연결, `segmentCount`, `dataWarnings`
- 나머지 키: 마지막 구간 객체의 값과 키 순서를 그대로 둔다.

예:

```rust
let result = chart_pattern_profiles::run(
    &candles,
    chart_pattern_engine::JsonParams {
        symbol,
        timeframe: "D",
        confirmed_through: Some(&cutoff),
        provisional: false,
        levels: None,
        profile: "balanced",
    },
    "flag",
    |rows, symbol, timeframe, cutoff, provisional, config, rule| {
        // 여기서 가족 기하를 계산한다. rows는 재검증할 필요가 없다.
        Ok(flag_engine(rows, symbol, timeframe, cutoff, provisional, config, rule))
    },
)?;
```

## 감도

| 필드 | `legacy` | `balanced` |
|---|---:|---:|
| `version` | 1 | 2 |
| `fit_atr` | 0.25 | 0.4 |
| `containment` | 0.8 | 0.7 |
| `flat_slope` | 0.02 | 0.03 |
| `trend_slope` | 0.03 | 0.02 |
| `triangle_contacts` | 5 | 5 |
| `triangle_min` | 10 | 8 |
| `convergence` | 0.6 | 0.75 |
| `pole_atr` | 3.0 | 2.5 |
| `flag_slope` | 0.02 | 0.03 |
| `parallel_atr` | 0.08 | 0.12 |
| `retracement` | 0.5 | 0.618 |
| `flag_max` | 20 | 30 |
| `max_outside_run` | 0 | 2 |
| `structure.tolerance` | 0.2 | 0.25 |
| `structure.neckline` | 0.1 | 0.1 |
| `structure.min_sep` | 3 | 3 |
| `structure.max_bars` | 60 | 60 |
| `structure.head_atr` | 0.3 | 0.25 |
| `structure.confirm_bars` | 10 | 10 |

Python 키와 같은 `snake_case` 공개 필드다. 개수 필드는 `usize`, 나머지는
`f64`다. Python의 `legacy.pole_atr`은 정수 `3`이지만 수치가 같다.

`parameters(profile)`은 두 이름만 받고 그 밖에는
`unknown-pattern-profile`이다. `rule_version(family, timeframe, profile)`은
`family`가 세 계열이 아니거나 `timeframe`이 `D`·`M5`·`M15`·`M30`·`H1`·`H2`·`H4`
밖이면 `unsupported-pattern-timeframe`이다.

## 동작 순서

1. `timeframe` 검사
2. `family` 검사(`flag`·`triangle`·`structure`)
3. `profile` 검사
4. 봉 검사(원본 `validated`와 같은 순서)
5. 확정 기준 시각 검사
6. 분봉 비레거시 결측 구간 분할
7. 구간별 `compute` 호출과 병합

`compute`가 `Err`를 돌려주면 그대로 전달한다. 구간 분할은 원본과 같다.

- 일봉 또는 `legacy`: 나누지 않는다.
- 코인 분봉: 연속 봉의 시각 간격이 주기와 다를 때 새 구간.
- 주식 분봉: `missingBarsBefore > 0`인 봉에서 새 구간.
- 결측 경고: `missing-h4-bars` 또는 `missing-intraday-bars`,
  `previous`·`next`·`missingBars`.
- 확정 시각은 구간마다 그 구간의 마지막 `cutoff` 이하 봉이다.
- `provisional`은 마지막 구간에만 참이다.

## 오류

입력 오류는 **원본 CPython 예외 문구를 그대로** 돌려준다. 정규화하지 않는다.

> 2026-12-04 정정: 이전 판은 CPython 날짜 메시지를 `invalid-date`, `KeyError`를
> `missing-field:<이름>`, 비객체 봉 `TypeError`를 `invalid-row`로 바꿨고
> `tests/oracle.rs`도 비교 전에 같은 표기로 정규화했다. 지금은 바꾸지 않는다.
> `tests/oracle.rs`는 기준선의 `type`/`message`를 문자열 그대로 비교한다.

| 반환 문자열 | 원본 |
|---|---|
| `unsupported-pattern-timeframe` | `ValueError`(안정 문구) |
| `unknown-pattern-profile` | `ValueError`(안정 문구) |
| `invalid-bar-order` | `ValueError`(안정 문구) |
| `invalid-ohlcv` | `ValueError`(안정 문구) |
| `invalid-confirmed-cutoff` | `ValueError`(안정 문구) |
| `'time'`·`'close'` 등 | `KeyError` — `str(KeyError(키))`는 키의 `repr`이다 |
| `'int' object is not subscriptable` 등 | 비객체 봉 `TypeError`(JSON 타입별) |
| `Invalid isoformat string: '2026-1-1'` | CPython `date.fromisoformat` `ValueError` |
| `year must be in 1..9999, not 0` | 같은 함수, 연도 범위 |
| `month must be in 1..12, not 13` | 같은 함수, 월 범위 |
| `day 30 must be in range 1..28 for month 2 in year 2026` | 같은 함수, 일 범위 |
| `'NoneType' object is not iterable` 등 | 최상위 값이 배열이 아닐 때의 `TypeError` |
| `invalid-segment-result`·`missing-field:<이름>` | Rust 쪽 계약 검사(원본 대응 없음) |

`missing-field:<이름>`은 이제 **병합 계약**에만 남는다. `compute`가 `timeline`·
`events`가 없는 객체를 돌려줄 때이며, 원본 가족 함수는 두 키를 항상 돌려주므로
원본 대응 예외가 없다. 봉 필드 누락은 원본과 같이 `'open'` 같은 `KeyError`다.

문구 복원은 `src/original.rs`가 맡는다. 원본 `pattern_math.validated`와 같은
순서로 봉을 훑어 첫 예외 문구를 만들고, 엔진이 오류를 보고한 뒤에만 호출한다.
안정 문구(`invalid-bar-order` 등)도 원본 판정을 따른다. 엔진의 일봉 표기 해석이
CPython보다 좁아 `2022-W10`·`2026010100`처럼 원본이 정상 파싱 뒤 비정규로 보는
표기를 엔진은 날짜 오류로 보는데, 이때도 원본 문구는 `invalid-bar-order`다.

`date.fromisoformat` 문구는 CPython 판본에 따라 달라진다. 이 크레이트는 3.14.4의
동작을 옮겼고, `verification/date-messages.jsonl`(1276건)이 그 근거다.

남은 차이:

- 최상위 `''`·`{}`: 원본은 반복할 것이 없어 **정상 결과**를 내지만, 이 관문은
  배열만 받으므로 `invalid-row`를 낸다. 배열 아닌 입력을 받지 않는 계약이다.
- `repr`의 인쇄 가능 판정: ASCII는 정확하고, 비ASCII는 제어·구분자·자주 쓰는
  서식 문자만 제외하는 근사다. 사유 영역·미할당 문자는 원본과 다를 수 있다.

## 숫자 표기

- 분봉 `time`은 양의 정수만 받는다. `300.0`은 `invalid-bar-order`다.
- `confirmedThrough`는 분봉에서 `123.0`처럼 정수값과 같은 실수도 받는다.
- 결과의 `confirmedThrough`는 **입력 JSON 원문**을 보존한다. `123.0`은
  `123.0`, `123`은 `123`, 없으면 `null`이다.
- 봉의 OHLCV는 `serde_json::Number` 원문을 보존해 `100`과 `100.0`을 구분한다.
- `Value`는 JSON 텍스트의 숫자 리터럴을 보존한다. 다만 `serde_json`의 기본
  직렬화는 `1e2`를 `1e+2`로 쓰고 Python은 `100.0`으로 쓴다. Python과 같은
  바이트가 필요하면 `chart-json-compat`의 `Layout::Body`처럼 수치 표기를
  정규화하는 직렬화를 쓴다.
- 가격·거래량 산술은 `f64`다. 2^53을 넘는 Python 정수의 정밀도는 보장하지 않는다.

## 의존

- `chart-pattern-engine`(경로): 공용 타입·검증·구간 분할·경고·오류 코드
- `serde_json` 1.0.154(`preserve_order`, `arbitrary_precision`): 원문 숫자 보존
- 개발용 `chart-json-compat`(경로): 원본 JSON 텍스트 대조

새 외부 의존성은 없다. 이 크레이트는 자체 `[workspace]`를 가진 독립 패키지이며
상위 `rust/Cargo.toml`·`Cargo.lock`을 바꾸지 않는다.

## 빌드와 시험

```sh
CARGO_TARGET_DIR=/tmp/chart-pattern-profiles-target \
  cargo test --offline
CARGO_TARGET_DIR=/tmp/chart-pattern-profiles-target \
  cargo test --offline --release
( cd rust/pattern-profiles && cargo fmt --check )
CARGO_TARGET_DIR=/tmp/chart-pattern-profiles-target \
  cargo clippy --offline --all-targets -- -D warnings
RUSTDOCFLAGS='-D warnings' CARGO_TARGET_DIR=/tmp/chart-pattern-profiles-target \
  cargo doc --offline --no-deps
```

원본 기준선 재생성(검산 전용):

```sh
PYTHONDONTWRITEBYTECODE=1 python3 rust/pattern-profiles/oracle/record.py \
  --first rust/pattern-profiles/verification/baseline-1.jsonl \
  --second rust/pattern-profiles/verification/baseline-2.jsonl
```

날짜 문구 기준선 재생성(검산 전용, CPython 3.14.4):

```sh
.venv/bin/python -I -B rust/pattern-profiles/verification/date_messages.py \
  > rust/pattern-profiles/verification/date-messages.jsonl
```

## 검증

원본 두 회 기록 147사례와 네이티브 대조 결과는
[verification/VERIFICATION.md](verification/VERIFICATION.md)에 있다.
`tests/native.rs`는 계약 시험 17개와 `date-messages.jsonl` 1276건의 원문 대조를
돈다. 이 크레이트는 `rust-anything bridge`로 만든 것이 아니므로
`rust-anything gate`는 `rust-anything.json` 부재로 종료 코드 2다. 공식 관문
합격을 주장하지 않는다.
