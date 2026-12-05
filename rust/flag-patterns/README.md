# chart-flag-patterns

`flag_patterns.py::analyze`의 독립 순수 Rust 라이브러리다. 자체 `[workspace]`를 사용하며 상위 Cargo 파일·원본·기존 crate를 수정하지 않는다.

공개 입구는 `analyze(candles: &Value, params: chart_pattern_engine::JsonParams<'_>) -> Result<Value, String>`이다. 입력 검증·프로필·규칙 버전·분봉 구간 재시작은 `chart-pattern-profiles::run`에 맡긴다. ATR·피벗·최소제곱 직선·채널 포함률·거래량·재시험은 `chart-pattern-engine`, 개정 지문은 `chart-market-store::revision`, 파이썬 JSON 표기는 `chart-json-compat`을 사용한다. 제품 경로에는 Python 호출이 없다.

## 계약

- 상승·하락 깃대 선택은 변동폭 내림차순, 동률은 짧은 깃대 우선이다.
- 확정 피벗으로만 후보를 발견하고 방향별 중복 후보를 억제한다.
- 형성·종가 확인·재시험·실패·만료 및 잠정 돌파·일시 정지를 구별한다.
- 구조 무효화는 같은 봉 돌파보다 우선하며 확정 뒤 도형은 확인 봉에 고정한다.
- 모든 사건을 남기고 표시만 방향별 우선순위·최근 시작으로 하나를 선택한다.
- 입력 정수 가격·거래량의 반환 원문과 정수 `poleMove`, `max(0, ...)`의 정수 영을 보존한다. 수치만 같다고 `3`과 `3.0`을 동등하게 취급하지 않는다.
- 전달된 `levels`는 원본처럼 무시하고 반환 `levels`는 빈 객체다.

## 개발 검산

`oracle/record.py`는 저장소의 기존 `tests/flag_fixture.py`를 읽어 합성 사례를 만들고 원본을 두 번 실제 실행했다. 결과 649개가 서로 바이트 단위로 같았다. `oracle/edges.py`는 원본을 바꾸지 않고 꼬리를 보존한 동등·인접 실수 임계선 48개를 추가로 두 번 기록했다. `oracle/segments.py`는 확정 사건 전후 결측·기준 시각·잠정의 병합 40개도 두 번 기록했다. 합계 737개이며 각 실행의 전체 반환·오류를 별도 파일로 보관한다. 원본/입력/기록기/기대값 해시는 `oracle/record-report.json`, `oracle/edges-report.json`, `oracle/segments-report.json`에 있다. 동결 시세 자료나 사용자 DB는 읽지 않았다.

범위는 상승·하락, 모든 접두 구간, 두 감도, 일봉과 6종 분봉, 주식·코인, 형성·확정·재시험·실패·만료, 잠정·일시 정지, 중복 방향, 임계값 동등·인접 실수, 20/21·30/31봉, 결측 구간, 거래량 영, 정수·실수 표기, 잘못된 주기/프로필/봉/확정 기준, 유니코드 식별자다. 기존 시험의 합성 입력을 사용하지만 SQLite·HTTP·공급처 시험을 이 라이브러리 검증으로 세지 않는다.

`tests/original.rs`는 원본 JSON 문자열 안의 `result` 원문과 Rust 전체 반환 문자열을 직접 비교한다. 키를 정렬하거나 수치를 정규화하거나 오차를 허용하지 않는다. 접두 구간 불변성과 방향별 표시·사건 식별자 중복 억제도 별도 검사한다.

```sh
CARGO_TARGET_DIR="$PWD/rust/flag-patterns/target" cargo test --offline --manifest-path rust/flag-patterns/Cargo.toml
cargo fmt --manifest-path rust/flag-patterns/Cargo.toml --check
CARGO_TARGET_DIR="$PWD/rust/flag-patterns/target" cargo clippy --offline --manifest-path rust/flag-patterns/Cargo.toml --all-targets -- -D warnings
```

검증 결과와 남은 제한은 `VERIFICATION.md`에 기록한다. 설치·배포·실제 공급처·사용자 설정·홈·사용자 DB 접근은 하지 않는다.
