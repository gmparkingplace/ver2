# chart-structure-patterns

`scripts/structure_patterns.py`(189줄)의 순수 Rust 이식이다. 자체 `[workspace]`를 쓰며 상위
Cargo 파일·원본·다른 단위를 수정하지 않는다.

공개 입구는 `analyze(candles: &Value, params: chart_pattern_engine::JsonParams<'_>) -> Result<Value, String>`
하나다. 입력 검증·감도·규칙 버전·분봉 결측 구간 재시작은
`chart-pattern-profiles::run`에 맡기고, 이 크레이트는 확정 피벗에서 쌍봉·머리어깨를 찾고
목선 이탈을 판정한다. ATR·피벗·거래량·개정 지문은 `chart-pattern-engine`과
`chart-market-store`를 그대로 쓴다. 제품 경로에 Python·JS 호출은 없다.
`structure_evidence_v2`는 이 단위에 포함하지 않는다.

## 계약

- 확정 피벗만 쓴다. 피벗 후보는 오른쪽 두 봉이 확정된 뒤에만 후보 목록에 들어간다.
- 쌍봉은 같은 방향 극점 두 개의 가격 차가 `tolerance × ATR` 이하이고 간격이
  `min_sep`~`max_bars`일 때만 본다. 머리어깨는 양 어깨 차가 같은 한도 이하이고 머리가
  양 어깨보다 `head_atr × ATR` 이상 높아야(역패턴은 낮아야) 한다.
- 목선은 두 극점 사이의 같은 쪽 극값 하나를 잇는 수평선이다. 동률이면 먼저 나온 봉을
  쓴다. 쌍봉·머리어깨는 저점, 쌍바닥·역머리어깨는 고점 사이에서 찾는다.
- 확인은 확정 봉 종가가 목선을 **엄격히** 넘을 때뿐이다(`sign × (close − neckline) > 0`).
  같은 값이면 사건이 없다. 확인 전 형성 상태·실패·만료 상태는 원본에 없으므로 만들지 않는다.
- 확인 사건은 한 번만 만들고, 이후 봉에서는 `confirm_bars`(10) 동안 확정 봉의 시각·종가·
  기준가에 고정해 표시한다. 타임라인은 매 봉 진행하며 유형별로 하나만 고른다.
- 사건 식별자는 `revision([symbol, timeframe, kind, rule, ...극점 시각])`, 사건 ID는
  `revision([patternId, "confirmed", 확인 봉 시각, rule])`이다. 가격·시각은 원문 숫자와
  시각 표기를 보존한다.
- 결과 키 순서는 원본과 같다: `symbol, timeframe, ruleVersion, levels, configId,
  confirmedThrough, timeline, events`(+ 결측 구간이면 `segmentCount, dataWarnings`).
- `levels`는 원본처럼 읽지 않고 반환값은 빈 객체다. 잠정(`provisional`)은 원본처럼
  계산에 쓰지 않는다.
- H4·balanced만 규칙 버전이 3이고 나머지는 감도 버전(1·2)을 쓴다. legacy 분봉은
  원본처럼 결측 구간을 나누지 않는다.

## 사용

```rust
use chart_pattern_engine::JsonParams;
use chart_structure_patterns::analyze;

let result = analyze(
    &candles, // serde_json::Value 봉 배열
    JsonParams {
        symbol: "AAPL",
        timeframe: "D",
        confirmed_through: Some(&last_time),
        provisional: false,
        levels: None,
        profile: "balanced",
    },
)?;
```

전체 계약과 오류는 [API.md](API.md), 원본 대조 방법·차이는 [VERIFICATION.md](VERIFICATION.md)에
있다.

## 개발 검산

`oracle/record.py`는 저장소의 `tests/structure_fixture.py`와 `scripts/structure_patterns.py`를
읽어 합성 사례 438개를 만들고 원본을 두 번 실행했다. 두 출력은 바이트 단위로 같다.
입력·기대값·기록기·원본 해시는 `oracle/record-report.json`에 있다. 동결 시세·사용자 DB·
네트워크는 읽지 않았다. 기록을 다시 만들 때는 저장소 루트에서 다음을 실행한다.

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -B rust/structure-patterns/oracle/record.py
```


`tests/original.rs`는 기대값의 `result` 원문과 Rust 반환 문자열을 키 정렬·수치 정규화 없이
직접 비교한다. 성공 424건이 일치했고, 오류 11건은 원본 문구와 같다. CPython 문구를 공용
입구가 다른 표기로 옮기는 3건은 `shared_error_mapping` 시험에서 원본 문구와 공용 표기 둘 중
하나만 허용하도록 분리했다. 검증 시점의 실제 표기는 [VERIFICATION.md](VERIFICATION.md)에 있다.

```sh
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo test --offline --manifest-path rust/structure-patterns/Cargo.toml
cargo fmt --manifest-path rust/structure-patterns/Cargo.toml --check
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target \
  cargo clippy --offline --manifest-path rust/structure-patterns/Cargo.toml --all-targets -- -D warnings
```

설치·배포·실제 공급처·사용자 설정·홈·사용자 DB 접근은 하지 않는다. 이 단위의 통과는
서비스·화면·전체 이식 완료를 뜻하지 않는다.
