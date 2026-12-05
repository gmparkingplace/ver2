# 구조 근거 v2 — 독립 Rust 계산기

원본 구조 근거 엔진 네 모듈을 순수 Rust로 이식한 라이브러리다. 쓰기는 이 폴더 안에만 했으며 기존 앱·화면·원본·설정·DB·설치본은 변경하지 않았다. 독립 `[workspace]`를 사용하므로 루트 Cargo 수정 없이 시험한다.

## 공개 API

```rust
pub use chart_pattern_engine::JsonParams;

pub fn analyze(candles: &serde_json::Value, params: JsonParams<'_>)
    -> Result<serde_json::Value, String>;

pub fn analyze_with_context(
    candles: &serde_json::Value,
    params: JsonParams<'_>,
    data_revision: Option<&serde_json::Value>,
    adjustment_policy: &str,
) -> Result<serde_json::Value, String>;

pub fn parameters(profile: &str) -> Result<serde_json::Value, String>;
pub fn config_id(profile: &str) -> Result<String, String>;
pub fn rule_version(timeframe: &str, profile: &str) -> Result<&'static str, String>;
pub fn describe(code: &str) -> &str;
```

`analyze`는 `fn(&Value, JsonParams) -> Result<Value, String>` 함수 포인터로 주입할 수 있다. 기본 자료 개정은 `null`, 조정 정책은 `provider-adjusted`다. `analyze_with_context`는 원본의 자료 개정·조정 정책까지 받는다. `JsonParams.provisional`·`levels`는 v2 원본에 없는 값이므로 사용하지 않는다. 원본과 마찬가지로 확정 기준이 없는 경우에도 전체 입력 봉을 먼저 검증한다.

```rust
use chart_structure_evidence::{analyze, JsonParams};
use serde_json::json;
let candles = json!([]);
let result = analyze(&candles, JsonParams {
    symbol: "AAPL", timeframe: "D", confirmed_through: None,
    provisional: false, levels: None, profile: "baseline",
})?;
# Ok::<(), String>(())
```

`PROFILES`는 `baseline` 하나이며 `RULE_VERSION`은 `structure-evidence-d-v1`이다. `config_id`는 원본 프로필의 정렬 JSON을 SHA-256으로 계산한 앞 10자리를 사용한다. **원본 v2에는 balanced·legacy가 없다.** 두 이름은 원본과 똑같이 `unknown-structure-evidence-profile` 오류이며, 임의로 다른 엔진의 프로필을 추가하지 않았다. D 이외 주기는 `unsupported-structure-evidence-timeframe`이다.

## 계산과 보존 계약

- 공통 `chart-pattern-engine`의 봉 검증·ATR·`PivotPrefix`를 재사용한다. 자체 후보 기하·목선·프로필·수명·근거를 계산하며 다른 가족의 감도는 사용하지 않는다.
- `chart-market-store::revision`만 호출하며 저장소를 만들거나 열지 않는다. 사건 식별자는 `[patternId, eventType, time, 기존 사건 수]`로 계산한다.
- 원본 가격·목선·정수 깊이·확정 기준 문자열, 삽입 키 순서·안정 정렬 순서·사건 추가 순서를 보존한다. 반환 전체 원문 검사는 `chart-json-compat::dumps(Layout::Body)`를 사용한다.
- CPython 3.14 입력 예외 복원은 기존 공통 오류 모듈을 읽기 복사한 `src/original.rs`에 분리했다. 공통 프로필 crate에는 의존하지 않는다.
- `REASONS` 22개와 알 수 없는 코드의 자기 자신 반환을 그대로 옮겼다.
- 시계·시간대·환경변수·파일·네트워크 조회가 없다. 날짜는 입력 봉의 정규 문자열만 사용한다. `observedAt`과 `effectiveBarTime`도 입력 봉 시각이다.

## 검증

원본 두 번 기록 **848/848 전체 원문 일치**, 허용오차 0, 제외 필드 0이다. 성공 707건·동일 오류 141건이며, Rust 통합 시험 5개가 통과한다. 자세한 사례·해시·미검증 범위는 [VERIFICATION.md](<VERIFICATION.md>)를 참고한다.

```sh
export CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target
cargo test --offline --locked --manifest-path rust/structure-evidence/Cargo.toml
cargo fmt --manifest-path rust/structure-evidence/Cargo.toml --check
cargo clippy --offline --locked --manifest-path rust/structure-evidence/Cargo.toml --all-targets -- -D warnings
```

원본 기록은 `python3 -B verification/oracle.py first`와 `second`로 각각 다시 실행한다. 이 기록기는 프로젝트 상대 경로의 원본 소스만 읽고 합성 봉만 사용하며 원본이나 사용자 DB·설정에는 쓰지 않는다. 기대값 생성기는 Rust 결과를 읽지 않는다.

## 미연결·미검증

실제 시장 자료, HTTP, 게시·비동기 작업함 실제 연결, 화면, 공급처, 성능은 검증하지 않았다. 이 라이브러리를 기존 앱에 연결하거나 설치·배포하지 않았다. 합성 사례 밖의 극단적인 큰 정수·유한수 계산 오버플로·모든 유니코드 오류 표기까지 완전 동일하다고 주장하지 않는다. `rust-anything gate`는 메타파일이 없어 종료 코드 2이며 통과가 아니다.
