# chart-pattern-engine

`chart-pattern-engine`은 차트 보조기의 수평선 패턴 계산을 순수 Rust로 옮긴
라이브러리다. 원본은 `scripts/horizontal_patterns.py`와 `scripts/pattern_math.py`이며,
Python은 검산 자료를 만드는 데만 쓴다. 제품 경로는 이 크레이트를 직접 호출한다.

## 범위

포함:

- 일봉·분봉 봉 입력 검증과 주기 계약
- 코인·주식 분봉의 연속 구간 재시작과 결측 경고
- 전체 정밀도 ATR(첫 14개 TR 평균, 이후 Wilder)
- 직전 20봉 고점/10봉 저점, 사용자 지지·저항선
- 교차, 10봉 추적, 재시험, 실패 우선, 미확정 상태
- `configId`, `patternId`, `eventId` 개정 지문
- `pattern_math`의 `fit`, `line`, `channel_coverage`, `pivots`,
  `pivot_prefix`, `volume_evidence`, `retest_event`

제외:

- `settings_key`, `result_key`, `window`/표시 창: `rust/pattern-api` 소유
- HTTP·SSE, SQLite 저장, 수집, 공급처 호출, 사용자 설정 파일
- 실제 시장 자료·운영 DB·네트워크

`rust/pattern-engine`은 자체 `[workspace]`를 가진 독립 패키지다. 상위
`rust/Cargo.toml`·`rust/Cargo.lock`·다른 크레이트를 수정하지 않는다.
`chart-market-store`의 `revision`과 `chart-market-universe`의 `is_coin`은
경로 의존성으로 직접 사용한다.

## 모듈

| 모듈 | 내용 |
|---|---|
| `input` | `Timeframe`, `BarTime`, `Candle`, 봉 검증, JSON 해석 |
| `levels` | 사용자 지지·저항 설정과 설정 지문 |
| `math` | ATR·직선·채널·피벗·거래량·재시험 공용 계산 |
| `segment` | 분봉 연속 구간과 `dataWarnings` |
| `horizontal` | 수평선 엔진, 결과·사건·타임라인, JSON 반환 |
| `error` | 원본 예외 문구와 호출자 분류 코드 |

`math`와 `segment`는 flag·triangle·structure 이식에서도 재사용할 수 있게
엔진과 분리했다.

## 빌드와 시험

저장소 루트에서:

```sh
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo test --offline --manifest-path rust/pattern-engine/Cargo.toml
```

릴리스·서식·정적 검사:

```sh
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo test --offline --release --manifest-path rust/pattern-engine/Cargo.toml
( cd rust/pattern-engine && cargo fmt --check )
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo clippy --offline --manifest-path rust/pattern-engine/Cargo.toml --all-targets -- -D warnings
RUSTDOCFLAGS='-D warnings' CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo doc --offline --no-deps --manifest-path rust/pattern-engine/Cargo.toml
```

원본 기준선 재생성(검산 전용, 제품 실행 아님):

```sh
python3 rust/pattern-engine/oracle/record.py \
  --first rust/pattern-engine/verification/baseline-1.jsonl \
  --second rust/pattern-engine/verification/baseline-2.jsonl
```

## 계산 지원 조건

- 일봉 시각은 `YYYY-MM-DD` 정규 표기, 연도 1..9999다.
- 분봉 시각은 양의 정수 초이며 주식은 60초, 코인은 해당 주기 초의 배수다.
- 주식 분봉은 모든 봉에 음이 아닌 정수 `missingBarsBefore`가 필요하다.
- OHLCV는 유한한 JSON 수다. 가격은 0보다 크고 거래량은 0 이상이며
  `high`·`low`가 시가·종가와 모순되지 않아야 한다.
- `confirmedThrough`는 봉 시각 중 하나여야 한다. 분봉에서는 `123.0`처럼
  정수와 같은 값도 원본 동등성 규칙에 따라 받아들이고, JSON 입구는 표기를 보존한다.
- `legacy` 프로필만 분봉 구간 재시작을 끈다. 그 밖의 이름은 원본처럼
  비레거시 경로다.
- 계산 결과가 유한한 f64를 벗어나면 `non-finite-result`로 실패한다.
  `null`로 바꾸어 통과시키지 않는다.
- `fit`·`atr14`·거래량 평균은 CPython 3.14 `sum()`의 float 보상 합산
  (Neumaier)을 따른다. 새 고정 벡터 결과는
  [verification/FIT-SUM-20261204.md](verification/FIT-SUM-20261204.md)에 있다.

정확한 공개 API와 `pattern-api` 연결 계약은 [API.md](API.md)에 있다.
원본 대조 결과와 한계는 [verification/VERIFICATION.md](verification/VERIFICATION.md)에 있다.

## 한계

- CPython `date.fromisoformat`의 예외 메시지 본문은 그대로 복제하지 않는다.
  원본이 `invalid-bar-order`로 바꾸지 않는 일봉 문자열 오류는 `invalid-date`로
  구분하고, 안정된 세 문구(`invalid-bar-order`, `invalid-ohlcv`,
  `invalid-confirmed-cutoff`)는 그대로 유지한다.
- 가격·거래량 산술은 f64다. 2^53을 넘는 정수의 원본 Python 정수 정밀도는
  보장하지 않는다.
- `pattern_math` 함수의 반환은 수치 f64라서 JSON 텍스트의 `3`/`3.0` 표기는
  같지 않을 수 있다. 엔진 분석 결과는 입력 숫자 원문을 보존해 텍스트까지 맞춘다.
