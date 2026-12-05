# chart-triangle-patterns

`scripts/triangle_patterns.py::analyze`의 상승·하락·대칭 삼각형 계산을 순수 Rust로
옮긴 독립 패키지다. 원본 Python은 검산 자료를 만드는 데만 쓰고, 제품 경로는 이
크레이트의 [`analyze`](src/lib.rs)를 직접 호출한다.

```rust
use chart_pattern_engine::JsonParams;
use chart_triangle_patterns::analyze;

let result = analyze(
    &candles, // serde_json::Value 배열
    JsonParams {
        symbol: "005930.KS",
        timeframe: "D",
        confirmed_through: Some(&last_confirmed_time),
        provisional: false,
        levels: None, // 삼각형은 읽지 않는다.
        profile: "balanced",
    },
)?;
```

## 범위

포함:

- 세 종류(상승·하락·대칭)와 중립/확정/재시험/실패/만료/보류/돌파 대기 상태
- 접점 필터, 두 추세선 적합, 수렴·꼭짓점·60봉 상한, 채널 포함률과 연속 이탈
- `patternId`·`eventId` 개정 지문, 기하·트리거·무효화·RVOL 표시
- 원본과 같은 반환 키 순서와 정수/실수 표기

제외:

- 입력 검증·감도·규칙 문자열·분봉 결측 구간 분할·구간 병합·`confirmedThrough`
  원문 보존: `chart_pattern_profiles::run` 소유
- 봉·주기·ATR·피벗·직선·재시험 공용 계산: `chart-pattern-engine`
- 저장 키·결과 키·표시 창·HTTP: `pattern-api` 소유
- 공급처 호출, 운영 DB, 사용자 설정, 화면·파일 쓰기

## 연결

```text
analyze(candles, params)
  └─ chart_pattern_profiles::run(candles, params, "triangle", compute)
       ├─ 설정·주기·규칙·봉 검증 (공통)
       ├─ 일반/legacy/결측 구간 분할 (공통)
       └─ compute(rows, symbol, tf, cutoff, provisional, cfg, rule)
            ├─ chart_pattern_engine::{atr14, pivots, line, channel_coverage, retest_event}
            ├─ chart_market_store::revision
            └─ 삼각형 후보·표시·사건 계산 (이 크레이트)
```

`Thresholds`는 원본 `pattern_profiles.py`의 키 이름을 그대로 쓴다. 이 크레이트가
읽는 필드는 `fit_atr`, `containment`, `flat_slope`, `trend_slope`,
`triangle_contacts`, `triangle_min`, `convergence`, `max_outside_run`이다.

## 원본 기록

`oracle/record.py`가 기존 합성 생성기(`tests/triangle_fixture.py`)와 시험 사례를
읽어 원본 `analyze`를 **두 번** 실행하고, 두 출력이 바이트 단위로 같은지 확인한 뒤
`inputs.jsonl`·`expected-1.jsonl`·`expected-2.jsonl`·`record-report.json`을 쓴다.
원본 소스·시험 파일은 읽기만 하고 고치지 않는다.

```sh
python3 rust/triangle-patterns/oracle/record.py
```

## 검증

```sh
CARGO_TARGET_DIR=/tmp/chart-triangle-target \
  cargo test --offline --manifest-path rust/triangle-patterns/Cargo.toml
CARGO_TARGET_DIR=/tmp/chart-triangle-target \
  cargo test --offline --release --manifest-path rust/triangle-patterns/Cargo.toml
( cd rust/triangle-patterns && cargo fmt --check )
CARGO_TARGET_DIR=/tmp/chart-triangle-target \
  cargo clippy --offline --manifest-path rust/triangle-patterns/Cargo.toml \
    --all-targets -- -D warnings
```

`tests/original.rs`는 1,224개 사례의 반환 전체 JSON 텍스트를 원본과 비교한다.
숫자 허용 오차는 없고, 키 순서·정수/실수 표기·오류 문구를 그대로 맞춘다.
결과와 남은 점은 [verification/VERIFICATION.md](verification/VERIFICATION.md)에 있다.

## 수치 정합

CPython 3.12+의 `sum()`은 실수 누적에 Neumaier 보정을 쓰고, `x ** 2`는 `x * x`가
아니라 `pow(x, 2.0)`이다. 공통 `chart_pattern_engine::fit`은 단순 f64 합과 제곱을
쓰므로 이 두 규칙에서 마지막 비트가 달라진다. 삼각형 후보의 두 추세선은 원본과
같은 비트를 내야 하므로 `src/lib.rs`의 `model`이 CPython의 누적·제곱 규칙을
재현하고, `Line`·`line`·ATR·피벗·채널·재시험은 공통 엔진 것을 그대로 쓴다.
이 차이는 [verification/VERIFICATION.md](verification/VERIFICATION.md)에 기록했다.

## 한계

- 봉 가격·거래량 산술은 f64다. 2^53을 넘는 정수의 원본 Python 정수 정밀도는
  공통 엔진과 같은 이유로 보장하지 않는다.
- 공통 `run`이 CPython 예외 문구 네 개를 안정 코드로 바꾼다
  (`'close'`/`'time'` → `missing-field:...`, CPython 일봉 파싱 메시지 →
  `invalid-date`). 원본 문구는 기준선에 보존되어 있다.
- 검증 입력은 이 저장소의 합성 봉과 기존 시험 생성기에서만 나왔다. 실제 공급처
  자료·운영 DB·사용자 설정은 읽지 않았다.
