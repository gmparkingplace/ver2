# 매매 계산·신호 원장 순수 Rust 이식

독립 `[workspace]`를 갖는 `chart-trades-journal` 라이브러리와 JSONL 계산 명령이다. **새 코드의 쓰기 범위는 이 디렉터리뿐**이며 상위 앱·HTTP 서버·화면에는 연결하지 않았다. 루트 Cargo와 다른 crate도 바꾸지 않았다.

## 실제 계약

- 백테스트 기준은 [원본 거래 계산](<../../scripts/trades_p3.py>)의 `build_sized`와 [서버 분기:255–291](<../../scripts/serve_dashboard.py#L255-L291>)다. 별개인 `backtest_p4.py`를 대신 쓰지 않았다.
- 진입 수량은 `equity * risk / (k * ATR)`, 트레일은 **현재까지 최고 종가 - k × 진입 시 ATR**이다. 엄격한 `<`일 때만 다음 봉 시가에 청산한다. 신호가 `exit`이면 트레일이 동시에 걸려도 청산 사유는 `signal`이다.
- 최고 종가·평가자본·보유 여부는 원본과 같은 순서로 계산한다. 신호 봉에서 다음 시가로 자금·수량을 갱신하고 다음 반복부터 보유로 표시하는 순서를 보존한다. 원본에 없는 자금 상한·가격 검사·레버리지 제한을 추가하지 않았다.
- 계산에는 반올림하지 않은 수량을 쓰고 표시 열만 `entry_price/exit_price=4`, `shares=6`, `pnl/fees=2`, `ret_pct=3`자리로 반올림한다. `round`는 CPython 십진 자릿수 반올림과 동점 짝수·음수 영을 유지한다.
- 실제 API는 초기자본 `1.0`, 위험 `0.01`, 배수 `2.0`, 비용 `0`을 쓴다. 같은 시각에 여러 표식이 있으면 **첫 신호**만 쓰며, 중복 봉을 정렬하거나 제거하지 않는다. BH 분모는 두 번째 봉 시가다. 0~1봉의 원본 오류도 보존한다.
- [원본 신호 원장](<../../scripts/journal_p2c.py>)은 **체결·손익 원장이 아니다**. `execution=None`인 A/B/C 근거 이벤트다. 체결·손익은 거래 계산에서 반환하며 근거 원장에 임의 결합하지 않는다.
- 원본에는 목표가 청산이나 주문 일부만 체결되는 규칙이 없다. 목표가 도달 시 자동 청산을 추가하지 않는다. 소수 수량은 허용하지만 이는 실제 거래소의 부분 체결을 검증한 것이 아니다.

## 공개 API

구현은 [거래 계산](<src/trades.rs>), [신호 원장](<src/journal.rs>), [포트폴리오](<src/portfolio.rs>), [해설](<src/commentary.rs>), [공통 입구](<src/lib.rs>)에 있다.

| API | 입력과 반환 |
|---|---|
| `trades::Options` | 초기자본·비용·위험·배수·ATR 열 이름을 주입. 기본 초기자본 10000.0 |
| `trades::build_sized(rows, sig_col, options)` | RangeIndex에 해당하는 순서의 행 → `[trades, stats, eq, held]` |
| `trades::build(rows, sig_col, options, sized)` | `sized=false`는 원본 전액 진입 `build` → `[trades, stats]` |
| `trades::backtest(frame)` | 조회가 끝난 `symbol/name/candles/state/marks` → 실제 API 반환 전체 객체 |
| `journal::build(input)` | 병합이 끝난 `rows`, `code_hash`, `data_hash`, 선택 `target/eval_start/seen` → `events/new/table/summary` |
| `journal::clean(value)` | NaN만 null로 변환. 무한대는 남기는 원본 정리 동작 |
| `portfolio::evaluate(series, strategy)` | 종목별 `{date,equity}` 행 → 원본 CSV 열의 `rows` 및 원본 출력 `summary` |
| `commentary::fmt_ind(indicators)` | 지표 삽입 순서대로 한국어 표시 |
| `commentary::template(event)` | 근거 이벤트만 사용하는 규칙 해설 |
| `commentary::record(event, generated_at)` | 호출자가 주입한 생성시각으로 해설 레코드 조립 |
| `round/float/number/text/repr` | Python 수치·반올림·표시와 비유한수 수송 경계 |
| `calculate(request)` | `op`별 공통 결정적 입구. `produce_backtest`는 기존 `chart-entry-core` producer를 사용 |

모든 계산은 `Result<Value, String>`으로 결과 또는 `예외형: 원본 문구`를 반환한다. `clean`, 표시 보조 함수 등 오류가 없는 함수는 해당 값을 직접 반환한다. JSON은 객체 삽입 순서·정수와 실수·음수 영을 보존한다. 비유한수는 JSON 표준을 어기거나 null로 숨기지 않고 `{"__float__":"NaN"}`, `{"__float__":"Infinity"}`, `{"__float__":"-Infinity"}`로 왕복한다. 이 태그는 입출력 수송 표현일 뿐 계산은 `f64`다.

### 주입 경계

- 파일 읽기·CSV 해석·날짜 병합·소스 해시 계산·기존 원장 식별자 조회는 호출자 책임이다. 동일 실행의 중복 `event_id`는 제거하지 않으며 기존 `seen`과의 대조만 한다.
- [맥락 원본](<../../scripts/context_p2b.py>)의 `beta_corr/trend/cumret` 함수는 대상 모듈들이 직접 호출하지 않는다. 신호 원장이 실제 사용하는 완성된 `trend_*`, `beta_*`, `corr_*`, `r2_*`, `rel_*`, `na_*` 필드를 주입받아 그대로 보존한다. 맥락 시계열 전체 계산을 새로 구현했다고 주장하지 않는다.
- `chart-json-compat`를 재사용해 Python 부동소수 표기를 보존하고 `chart-entry-core`를 재사용해 선택적 producer 경계를 제공한다. 원장 DB가 필요한 상위 호출자는 기존 `chart-market-store`로 조회한 행을 전달할 수 있지만 이 crate는 DB나 `chart-offline-server`를 열지 않는다.
- 외부 모델 해설은 범위 밖이다. 네트워크·계좌·시계·설정·홈·파일 경로 자동 탐색이 제품 계산 코드에 없다.

## 실행과 검증

기존 캐시만 사용한다. [잠금 파일](<Cargo.lock>)을 제공한다. 최초 잠금 파일 생성만 `cargo generate-lockfile --offline`으로 수행했으며 이후 빌드·시험·clippy는 `--offline --locked`였다.

```sh
export CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target
cargo build --offline --locked --manifest-path rust/trades-journal/Cargo.toml
cargo test --offline --locked --manifest-path rust/trades-journal/Cargo.toml
cargo fmt --check --manifest-path rust/trades-journal/Cargo.toml
cargo clippy --offline --locked --manifest-path rust/trades-journal/Cargo.toml --all-targets -- -D warnings
.venv/bin/python -B rust/trades-journal/verification/oracle.py
.venv/bin/python -B rust/trades-journal/verification/compare.py
```

JSONL 명령은 표준입력 한 줄마다 `{"ok":...}` 또는 `{"error":...}`를 출력한다. 예:

```json
{"op":"build_sized","rows":[{"date_s":"2024-01-01","open":100.0,"close":100.0,"atr14":2.0,"sig":"entry"},{"date_s":"2024-01-02","open":101.0,"close":102.0,"atr14":2.0,"sig":"none"}],"sig_col":"sig","options":{"initial_capital":1.0}}
```

**490/490 일치, 허용오차 0, 필드 제외 0, Rust 시험 11개 통과**다. 자세한 범위와 한계는 [검증 기록](<VERIFICATION.md>), 파일별 지문은 [SHA-256 목록](<SHA256SUMS>)에 있다. `rust-anything gate`는 메타파일 부재로 종료 코드 **2**이며 통과가 아니다.
