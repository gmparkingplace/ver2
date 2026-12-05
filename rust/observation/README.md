# 관찰 판정 Rust 이식 (`chart-observation-core`)

`results/dashboard/obs-model.js`의 `judgeObs` 전체와 `results/dashboard/chart-first.html`의
`obsCtx` 표시 문맥(가격·ATR·주기별 평균 이름·출처·확정)을 독립 Rust 라이브러리로 옮긴 것이다.
제품 코드는 JavaScript 설정이나 콜백을 받지 않는다. 호출부는 Rust 값(`st`, `ctx`)만 넘긴다.

기준 원본(작업 시작 시점 개발본):

| 파일 | SHA-256 | 줄 |
|---|---|---|
| `results/dashboard/obs-model.js` | `be1be06c243aa498d6a4154ded44ed73ab298c0a7a6e567f4211552aadbabb31` | 234 |
| `results/dashboard/chart-first.html` | `798374fa72e1de52d10c1ffebb1f897d48b23ffbde77d665d77cfbc56b618b74` | 2446 |

`tests/source_contract.rs`가 위 파일의 규칙 상수·분기 조건·`fmtP`/`avgWord`/`obsCtx` 정의를
정규화 문자열로 대조한다. 원본이 바뀌면 이 시험이 먼저 실패한다.

## `chart-assistant observe` API

| 이름 | 계약 |
|---|---|
| `chart_observation_core::observe(&Value) -> Result<Value, String>` | 요청 1건 → 판정 객체(키 순서 보존) |
| `chart_observation_core::observe_json(&Value) -> Result<String, String>` | 요청 1건 → `JSON.stringify`와 같은 텍스트 |
| `chart_observation_core::observe_model(&Value) -> Result<ObsModel, String>` | 타입 있는 판정 |
| `chart_observation_core::judge_obs(Option<&Value>, &ObsContext) -> ObsModel` | 원본 `judgeObs(st, ctx)` |
| `chart_observation_core::ObsContext::chart(symbol, timeframe, source_version, confirmed)` | `obsCtx(confirmed)` |
| `chart_observation_core::ObsContext::model()` | `judgeObs(st, {})` |
| `chart_observation_core::OBS`, `RULE_VERSION`, `FIELD_LABEL`, `source_version(is_live)` | 원본 상수 |
| 실행 파일 `chart-observe` | JSONL stdin/stdout. 기본 `{"ok":...}` 봉투, `--raw`는 판정 텍스트만 |

요청 한 줄(JSONL):

```json
{"st": {"close": 198, "don_hi": 200, "atr14": 5, "sma20": 185, "sma60": 190, "time": "2026-09-03"},
 "ctx": {"symbol": "AAPL", "timeframe": "D", "sourceVersion": "data.js-exp008",
         "confirmed": true, "format": "chart"}}
```

- `st`: 객체 또는 `null`/없음. 없으면 JavaScript `undefined`와 같다.
- `ctx.format`: `"chart"`이면 `chart-first.html`의 실제 화면 표시, `"model"`(기본)이면
  `judgeObs(st, {})`의 기본 표시다.
- `ctx.symbol`, `ctx.timeframe`, `ctx.sourceVersion`: 문자열·`null`·없음.
  `sourceKind === "live"`는 `source_version(true)`가 `"server-live"`로 바꾼다.
- `ctx.confirmed`: JavaScript truthiness.

응답은 원본 객체와 같은 키 순서다. `st.time`이 없으면 `barTime`·`observationAsOf`·`evidence[].basisTime`
키가 `JSON.stringify`처럼 빠진다.

## 실제 화면 표시

`format: "chart"`일 때:

- 가격 `fmtP`: `005930.KS`·`068270.KQ`·`^KS11`·`^KQ11`은 `72,000원`,
  그 외는 `$4.63`. `null`·`NaN`은 `-`.
- Intl 표기는 double의 **최단 십진 표기**를 halfExpand로 반올림한다(이 환경의 Node와 대조:
  `1.005 → 1.01`, `2.675 → 2.68`, `999.995 → 1,000`, `-0.4(0자리) → -0`, `1e21 → 1,000,000,000,000,000,000,000`).
- 평균 이름 `avgWord`: `D → 20일 평균`, `W → 20주 평균`, `M → 20개월 평균`,
  `M5/M15/M30/H1/H2/H4 → 최근 20개 5분봉/…/4시간봉 평균`, 그 외 `20일 평균`.
- ATR은 `obsCtx`가 `atr`를 넘기지 않으므로 두 문맥 모두 모델 기본값
  `Math.round(v*100)/100 + " ATR"`이다.
- `format: "model"`의 가격은 `String(Math.round(v*100)/100)`, 평균 이름은 `20기간 평균`이다.

`Math.round`는 JavaScript 규칙(정확히 .5는 +∞ 방향, `-0.5 → -0`)을 그대로 옮겼다.
부동소수 연산 순서·나눗셈은 원본과 같다.

## 숫자 0 / null / 없는 키

- `null`·없는 키는 `== null`로 같게 다루고, `0`은 실제 값이다. 거래량 `0`은 `missingReason: null`,
  없는 거래량은 `"거래량 입력 부족"`이다.
- ATR은 `atr14 > 0`일 때만 거리 계산에 쓴다. `0`·`null`·없음은 `"ATR 입력 부족"`.
- `st.time`은 세 상태다.
  - 없음 → `barTime`/`observationAsOf`/`basisTime` 키 자체가 빠진다(JavaScript `undefined`).
  - `null` → 키가 `null`로 남는다.
  - 문자열·숫자 → 그대로 남는다.
- 실제 호출은 숫자·`null`·없는 키지만, 문자열·불리언·배열의 JavaScript 강제 변환도
  오라클 경계 사례로 고정했다(예: `"90" < 95`, `[90] → 90`, `"abc" → NaN`).

## 판정 규칙

우선순위와 근거는 원본 그대로다.

| 순 | `statusId` | 조건 | `decisive` 근거 | `matchedRule` |
|---|---|---|---|---|
| 1 | `breaklow` | 종가 < 직전 저점 | `breaklow_low` | AND, `breaklow_low` |
| 2 | `rebound` | RSI 30~50 + 종가 > 단기 평균 | `rebound_rsi`, `rebound_close_sma20` | AND, 두 조건 |
| 3 | `uptrend` | 종가 > 장기 평균 + 단기 > 장기 | `uptrend_close_sma60`, `uptrend_sma20_sma60` | AND, 두 조건 |
| 4 | `watch` | 고점까지 거리 0 < d/ATR ≤ 0.5 | `watch_close_hi`, `watch_dist_hi` | AND, 두 조건 |
| 5 | `support` | 저점 위 거리 0 ≤ d/ATR ≤ 1.0 | `support_close_lo`, `support_dist_lo` | AND, 두 조건 |
| 6 | `flat` | 그 외 | `flat_close` + 평균/거래량 맥락 | FALLBACK, `[]` |
| — | `unknown` | 종가 없음 / 판단 입력 없음 | 제공된 종가 + 부족 항목 | FALLBACK, `[]` |

- 거래량은 항상 `role: "context"`이고 `conditionIds`에 들어가지 않는다.
- fallback 제목은 약세 증거(`종가 < 장기 평균`)가 있을 때만 `관망 · 장기 평균 아래`,
  없으면 `관망 · 추가 조건 확인 중`이다. `흐름 약세` 단정은 없다.
- 근거 배열 순서, `decisive`/`context` 구분, 각 행의 키 순서(객체 리터럴별 3종)를 유지한다.

## 검증

```sh
# 오프라인 빌드
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo build --manifest-path rust/observation/Cargo.toml --offline --locked
cargo test --manifest-path rust/observation/Cargo.toml --offline --locked
cargo clippy --manifest-path rust/observation/Cargo.toml --offline --all-targets -- -D warnings
cargo fmt --manifest-path rust/observation/Cargo.toml -- --check

# 원본 오라클 두 번 + 전체 의미 차이
node rust/observation/oracle/gen_cases.cjs
node rust/observation/oracle/capture.cjs   # 같은 입력 두 번, 다르면 실패
node rust/observation/oracle/diff.cjs      # 481/481, 절대 허용오차 0, 키 순서 포함
```

2026-12-03 결과:

- 코퍼스 481건: 7개 상태 전부, `관망` 두 제목, 결측·`null`·`0`, 경계값, 우선순위 충돌,
  종목·주기·출처·확정 조합, 가격 반올림(1e300·5e-324 포함), JavaScript 강제 변환 경계, 시드 난수 250건.
- 원본 두 번 실행 결과 동일.
- Rust와 원본 `JSON.stringify` 텍스트 **481/481 바이트 일치**, 의미 차이 0,
  숫자 절대 허용오차 0.
- Rust 시험 30개: 단위 22, CLI 3, 오라클 2, 원본 계약 2, 문서 1.
- 분기별 근거 순서·우선순위·fallback 제목·`null`/`0`·시간 키 제외를 Rust 단위시험으로도 고정했다.

## 앱 통합

[상위 작업공간](../Cargo.toml)과 [앱의 입력 처리](../app/src/lib.rs)에서 라이브러리를 직접 호출한다. `chart-assistant observe`는 표준 입력에서 관찰 요청을 한 줄씩 받아 `{"ok":true,"value":...}` 또는 오류 한 줄을 쓴다. 관찰 응답만 원본 JS의 숫자·키 순서로 직렬화한다. [실제 실행기 대조](../app/tests/observation_flow.rs)는 원본 두 번으로 고정한 사례 전체를 사용한다. 차트 렌더러나 매수 신호는 이 명령의 결과가 아니다.

## 이번 범위 밖

- `observationTiming`(`ChartTiming.assess`), 화면 카드·마커·강조선·타이밍 문구: 별도 단위.
- 프레임에서 `st`를 조립하는 `stateAt`/`buildObservationSeries`(봉·state·sma line 결합):
  앱의 프레임 타입이 정한다. 이 crate는 `st` 계약만 고정한다.
- 실제 브라우저 화면, 실데이터·공급처·사용자 설정: 지시대로 접근하지 않았다.
- 비유한 계산값은 JSON이 담지 못하므로 `null`로 나간다(`JSON.stringify`와 같다).

## 파일

| 파일 | 내용 |
|---|---|
| `src/js.rs` | `Number()`, `String()`, `== null`, truthiness, 관계 비교, `Math.round`, `JSON.stringify` |
| `src/format.rs` | 모델 기본 `fmtP`/`fmtA`, 화면 `fmtP`, Intl 최단 십진 halfExpand, `avgWord` |
| `src/judge.rs` | `judgeObs` 전체 분기·문구·근거·`matchedRule` |
| `src/model.rs` | 판정 타입, 근거 키 순서 3종, `undefined` 키 제외 |
| `src/request.rs` | `{"st","ctx"}` 해석 |
| `src/bin/chart-observe.rs` | JSONL 실행기 |
| `oracle/` | 사례·기대값·생성기·차이 검사 |
| `tests/` | 오라클, 원본 계약, CLI |
