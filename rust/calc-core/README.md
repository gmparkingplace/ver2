# 순수 Rust 지표·차트 계산

독립 `[workspace]` 라이브러리 `chart-calc-core`와 줄 단위 JSON 명령 `chart-calc`다. Python·pandas·공급처·DB·파일 접근은 제품 실행 경로에 없다. 새 파일은 이 폴더에만 만들었으며 기존 앱에 연결하거나 배포하지 않았다.

## 공개 API

| API | 계산 계약 |
|---|---|
| `indicators::wilder_adx(high, low, close, period)` | Wilder ADX. 결측·동률 DM, TR 시드, 두 단계 재귀 순서 보존 |
| `indicators::cross(a, b, up)` | `up=true`: 상향 교차, `false`: 하향 교차. 이전 값 동률 포함 |
| `indicators::table(value, p5)` | 이미 정렬·선택된 OHLCV 열에서 P2/P5 지표와 A/B/C/F 신호·평가 구간 계산 |
| `indicators::close_stamp(date, timezone)` | P5 한국 마감·기타 시간대 자정 오프셋 문자열. 휴장 판정 아님 |
| `context::trend(close)` | 20/60봉 추세 `undecided/up/down/mixed` |
| `context::cumret(close, n)` | `close/close.shift(n)-1`. 0분모·결측 보존 |
| `context::beta_corr(a, b, window)` | 베타·상관·결정계수·사유의 `BetaCorr` 반환 |
| `context::beta_corr_json(...)` | 위 결과의 무손실 JSON 수송 |
| `candles::merge(old, recent, today)` | 최근 봉 병합 또는 전체 정정 필요 판정. 최대 800봉, 입력 불변 |
| `candles::needs_audit(full_refresh_at, now, reconcile)` | 24시간·정정 기준 시각 경계 |
| `candles::cache_hit(age, force, audit)` | 일반 30초·강제 10초의 반개구간 |
| `candles::pages(value)` | 이미 정규화된 최대 4페이지의 충돌·커서 반복·800봉 제한 |
| `chart::svg_paths(xs, ys)` | `None`에서 경로 단절, 좌표 1자리 Python 서식 |
| `chart::calculate(value)` | P3 좌표·패딩·경로·격자·날짜 눈금·표식·표시 자료 전체 |
| `execute(value)` | 아래 연산을 선택하는 통합 순수 입구 |
| `float`, `floats`, `number`, `numbers` | 실수 무손실 수송 및 복원 |

`execute`의 `op`: `adx`, `cross_up`, `cross_down`, `p2`, `p5`, `trend`, `cumret`, `beta_corr`, `close_stamp`, `svg_paths`, `chart`, `merge`, `pages`, `audit`, `cache`.

### 수송 계약

숫자 배열은 일반 JSON 수치 또는 `{"$float":"3ff0000000000000"}`처럼 배정도 64비트 16진수를 받는다. 반환 실수는 모두 이 태그로 낸다. NaN은 `{"$float":"nan"}`이며 무한수·음수 영도 비트 그대로다. 정수·논리·문자열·누락·`null`은 바꾸지 않는다. 따라서 원본의 `1`과 `1.0`을 같다고 간주하지 않으며 결측을 무조건 `null`로 치환하지 않는다. 출력 객체 키 순서는 의미가 아니지만 모든 필드와 배열 순서는 대조한다. `chart-calc`는 한 줄마다 `{"ok":...}` 또는 `{"error":"..."}`를 낸다.

`p2`/`p5`: `dates`, `close`, `high`, `low`, `volume`, `evalStart`, `gate`를 받는다. **필터·정렬을 하지 않는다.** 날짜는 입력 현지 시각의 앞 10자리로 표기하며 계산 순서는 입력 순서다. 원본 프레임의 `sort_values`가 중복 날짜를 재배열할 수 있으므로 프레임을 호출자가 먼저 구성해야 한다. `p2`는 원본처럼 ATR·거래량 비율·F 열을 내지 않는다.

`chart`: `dates`, `close`, `sma20`, `sma60`, `rsi14`, `signals` 객체를 받는다. 평가 구간 선택은 호출자 책임이다. `lo`, `hi`, `pad`, `n`, `xs`, `yc`, `yc_round`, 세 경로, `grid`, `ticks`, `marks`, `data`를 반환한다. 빈 입력은 원본 `min` 예외, 큰 상수가 패딩을 삼킨 영분모도 원본 예외 문구다.

## 중복 없는 기존 Rust 재사용

SMA·RSI·ATR·Donchian과 거래량 비율의 평균 계산은 기존 `../core/src/producer.rs`를 빌드 시 그대로 읽어 같은 모듈에 얇은 공개 호출부를 붙인다. 기존 함수가 비공개이고 다른 crate 수정이 금지되어 선택한 방식이다. 소스·시험을 복사하여 관리하거나 기존 파일을 수정하지 않는다. 기존 `Bar` 형태만 작은 호환 구조로 제공한다. 기존 생산기의 공개 `produce` 결과는 자릿수가 달라 원자료 계산 대신 호출하지 않는다.

pandas의 창 입력 준비에 한정하여 무한수를 NaN으로 바꾼 뒤 기존 평균·극값을 호출한다. 원본 가격·비교 연산은 그대로다. JSON 문자열 직렬화는 기존 `chart-json-compat`를 재사용한다. 저장소 I/O와 시장 일정표는 이 계산 범위에 없어서 `market-store`·`market-calendar`를 임의로 열거나 링크하지 않았다. `close_stamp`는 휴장 달력이 아니라 시간대 오프셋 계산이므로 캐시된 `chrono-tz`를 쓴다.

## 원본 경계

- `kr_p5.py`는 **numpy와 pandas를 모두 사용**한다. ATR·지표·신호 계산을 옮겼다. `context_p2b.py`의 세 계산 함수도 옮겼다.
- CSV 읽기/쓰기, 심볼 필터, 날짜 정렬, `pivot`·`merge`·`reindex`·`dropna`·집계표 조립은 프레임 조작으로 분리했다. P5의 시장별 공통 날짜 맞춤·자기참조 벤치마크 표 조립은 이 라이브러리가 하지 않는다.
- P5의 설정 변경·수집·스냅샷·지문 파일 읽기·원장·매매·성과·보고서·실험 실행은 범위 밖이다.
- `candle_collection.py`의 공급처 호출·DB·잠금·실제 시계는 제외했다. 정규화가 끝난 행만 받는다. 공급처의 `normalize_candles`는 이식하거나 실행하지 않았다.
- `chart_p3.py`의 SVG 계산·표시 자료만 옮겼다. HTML·거래 표·브라우저 JavaScript·사용자 조작은 제외했다.
- 다른 담당의 `signals.py::to_weekly/to_monthly/to_intraday/to_4h`는 읽거나 수정하지 않았다.

## 실행·검증

```sh
export CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target
cargo build --offline --locked --manifest-path rust/calc-core/Cargo.toml
cargo test --offline --locked --manifest-path rust/calc-core/Cargo.toml
cargo fmt --check --manifest-path rust/calc-core/Cargo.toml
cargo clippy --offline --locked --all-targets --manifest-path rust/calc-core/Cargo.toml -- -D warnings
.venv/bin/python -B rust/calc-core/verification/oracle.py rust/calc-core/verification/expected-a.jsonl
.venv/bin/python -B rust/calc-core/verification/oracle.py rust/calc-core/verification/expected-b.jsonl
.venv/bin/python -B rust/calc-core/verification/compare.py
```

최종 결과와 미검증은 [검증 기록](<VERIFICATION.md>), 전체 파일 지문은 [SHA256SUMS](<SHA256SUMS>)에 있다. 시스템 패키지·npm·새 네트워크 crate 설치는 하지 않았다. `rust-anything gate`는 메타파일 부재 상태이므로 통과라고 주장하지 않는다.
