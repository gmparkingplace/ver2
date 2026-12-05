# 네 계열 계산에서 불변 근거 게시까지

`chart-pattern-publish`는 이미 수집·검증된 합성/시장 봉을 받아 패턴 계산, 원천 정정 추적, 사건·스냅샷·계산 결과의 원자 저장을 잇는 독립 Rust 라이브러리다. 자체 `[workspace]`를 사용하며 제품 경로에는 Python 실행이나 중복 계산이 없다.

## 완료 범위

- 주식 `D`, `M5`, `M15`, `M30`, `H1`, `H2`, `H4`의 원본 `pattern_service.evaluate(..., family='horizontal')` 계약. 기존 `HorizontalPublisher::new`·`evaluate`·`prepare`·`publish`·`attach`와 75건 계약은 그대로다.
- 새 단일 게시 경로 `PatternPublisher::with_engines`가 같은 준비·조정·게시·재사용 코드로 `horizontal`·`flag`·`triangle`·`structure`를 처리한다. `FamilyEngines`는 `fn(&Value, JsonParams<'_>) -> Result<Value, String>` 세 개를 필수로 받는다.
- 수평선은 `chart-pattern-engine::analyze_json`, 설정·키·표시 창은 `chart-pattern-api`, 개정 지문·중복 사건·불변 스냅샷·SQLite 트랜잭션은 `chart-market-store`에 직접 경로 의존한다. 새 세 엔진의 파일·락은 이 크레이트가 직접 의존하지 않는다.
- 설정과 이전 결과를 함께 읽고 저장소 잠금 밖에서 계산한다. 게시 직전에 개정과 수집 시각을 다시 대조해 같은 개정의 더 새 결과도 보호한다.
- 이전 사건의 의미상 변경·삭제·복원, 원천 봉 누락, 추적 상태, 미래 봉이 없는 불변 근거, 3개월 표시 창과 전체 저장 이력을 구분한다.
- 동일 입력 최근 8건을 게시자별로 재사용한다. 같은 개정 문자열이어도 봉 내용이 바뀌면 다시 검증한다. 응답 시각·최근 사건은 다시 적용하되 같은 근거를 다시 게시하지 않는다.
- `attach`는 수평선 필드만, `attach_features`는 `chart_pattern_api::Features`의 네 비트대로 결과 필드를 붙이고 실패 때 원래 차트를 보존한다. 비활성은 완전 무동작, 공유 캐시 비활성은 별도 상태, 세션 불명·오류·낡은 입력은 계산하지만 무쓰기다.
- 계열 차이를 단일 코드에 반영했다. 수평선만 설정을 읽고 키에 설정 해시를 넣는다. `flag`·`triangle`·`structure`는 설정과 `levels_override`를 무시하고 `levels={}`를 쓴다. 규칙 버전은 수평선 v1, 나머지는 D~H2 v2·H4 v3다. 재조정 웜업은 horizontal 21, flag 17/54, triangle 14/74, structure 18/60이다.
- 엔진이 주입되지 않은 계열을 계산하면 가짜 성공을 만들지 않고 `Error::Unavailable`(attach에서는 `engine-unavailable`)을 돌려준다.

정확한 함수·입력·경합 반환 주의점은 [API](<API.md>)에 있다. 원본에는 별도 `pattern_service.publish` 함수가 없으며 실제 저장 함수는 `MarketStore.pattern_publish`다.

## 검산

원본 `pattern_service.py`와 네 패턴 모듈을 직접 호출했다. 수집·설정 서비스는 주입하고 `socket.socket`을 거절 함수로 바꾸어 네트워크를 막았다. 실행마다 다른 임시 홈·CWD·SQLite를 사용했다.

- 독립 원본 **두 회 × 75건**의 결과가 동일했다. 기존 Rust API와 새 `Family::Horizontal` 경로가 각각 **75/75** 반환 객체·JSON 본문 UTF-8 바이트 및 매 단계의 **다섯 표 전체 행**을 재현했다. `entries`, `revisions`, `pattern_results`, `pattern_snapshots`, `pattern_events`의 JSON TEXT는 정규화 없이 문자열 그대로 비교한다.
- 새 가족 기록은 실제 원본을 **두 회 × 51건** 실행해 동일함을 확인하고 한 번만 저장했다. 두 실행의 SHA-256은 `oracle/families-report.json`에 같게 남았다. 수평선·설정 행·미지원·공유 캐시 비활성 경로 **16건**을 실제 Rust 수평선 엔진 또는 엔진 없는 지원/비활성 분기로 반환·표까지 재생했다. 계열 엔진이 필요한 **35건**은 건너뛰었다.
- 대체 함수 포인터 시험은 게시·조정·재사용·오류 분류 배관만 확인한다. `flag`·`triangle`·`structure`의 실제 Rust 계산 동등성 증거가 아니며, 세 엔진이 들어오면 51건 기록으로 대조해야 한다.
- 별도 시험으로 **16스레드**의 동시 준비→장벽→게시에서 사건·근거를 하나만 저장하고 재사용 시 쓰기 계수가 늘지 않음을 확인했다. 다른 저장소로 `Prepared`를 넘기는 오류도 거절한다.
- SQLite 스냅샷 삽입 실패 후 사건·결과가 남지 않고 재시도할 수 있다. 비활성·공유 캐시 비활성은 잘못된 빈 입력에서도 저장소 읽기·쓰기를 시작하지 않는다.
- 빌드된 Rust 시험 실행 파일 네 개를 빈 홈·CWD와 `PATH=/nonexistent`에서 실행했다. 전체 통과했고 홈·CWD는 비어 있었다. 이 실행에서는 Python 자식을 호출하지 않는다.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, 문서 경고 금지 검사를 통과했다. 기존 앱 `chart-assistant`도 이 라이브러리의 옛 API로 컴파일된다.

[검증 기록과 한계](<verification/VERIFICATION.md>) · [격리 실행 기록](<verification/isolated.json>) · [원본 기록기](<oracle/record.py>) · [가족 기록기](<oracle/record_families.py>) · [반환·저장 대조 시험](<tests/original.rs>) · [가족·대체 주입 시험](<tests/families.rs>) · [동시 게시 시험](<tests/concurrency.rs>)

## 재현

공통 빌드 폴더를 사용하고 외부 설치·네트워크는 필요 없다.

```sh
export CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target
cargo fmt --manifest-path rust/pattern-publish/Cargo.toml --check
cargo test --offline --locked --manifest-path rust/pattern-publish/Cargo.toml
cargo clippy --offline --locked --manifest-path rust/pattern-publish/Cargo.toml --all-targets -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc --offline --locked --no-deps --manifest-path rust/pattern-publish/Cargo.toml
```

원본 재기록은 검산 전용이다. 제품의 실행 의존성이 아니다. 기존 75건 파일은 새 기록기가 덮어쓰지 않는다.

```sh
python3 -B rust/pattern-publish/oracle/record.py \
  --first rust/pattern-publish/oracle/first.jsonl \
  --second rust/pattern-publish/oracle/second.jsonl
python3 -B rust/pattern-publish/oracle/record_families.py
cargo test --offline --locked --manifest-path rust/pattern-publish/Cargo.toml --no-run --message-format=json \
  > rust/pattern-publish/verification/build.jsonl
python3 -B rust/pattern-publish/verification/isolated.py \
  rust/pattern-publish/verification/build.jsonl rust/pattern-publish/verification/isolated.json
```

## 경계와 미완료

- `flag`·`triangle`·`structure`의 실제 Rust 엔진은 아직 이 크레이트에 연결되지 않았다. 2026-12-03 시점에 `flag-patterns`는 의존하는 `pattern-profiles`가 없어 빌드되지 않았고, `triangle-patterns`·`structure-patterns`의 소스도 준비 중이었다. 따라서 그 세 계열의 계산 동등성은 **미검증**이다. 대체 주입 시험을 실제 계산으로 세지 않는다.
- HTTP 경로, 작업 대기열, 공급처·시장 세션 검증, UI·실제 앱의 네 계열 전환을 이 크레이트의 완료로 세지 않는다. 비동기 상위는 제출 때 고정한 설정을 `evaluate_with_levels`/`prepare_with_levels`에 넘길 수 있다.
- 입력은 원본이 받는 검증된 서비스 객체이며 형식이 깨진 임의 JSON에 대한 CPython 예외형·세부 문자열 전부를 복제하지 않는다. `attach`/`attach_features`는 원본의 안전한 오류 분류를 재현하지만 원본의 로거 호출·코드 위치 로그는 재현하지 않는다.
- 계산기의 f64·날짜 해석 한계는 기존 엔진과 같다. UTC 시각은 마이크로초까지 고정한다. 수치 오차 허용폭은 추가하지 않았다.
- 캐시는 게시자 단위이므로 동일 저장소를 사용하는 상위는 게시자 하나를 공유해야 한다. 원본의 전역 약한 참조 캐시와 수명 관리 방식은 다르다.
- 공식 `rust-anything gate`는 자동 생성 bridge 메타데이터가 없어 종료 코드 2다. 통과로 보고하지 않는다. 원본 두 회·Rust 직접 대조·Cargo 검사와 별도로 구분한다.
- 제품 소스는 `src/lib.rs` 565줄, `src/reconcile.rs` 235줄이다. 계산·저장·표시 창을 복제하지 않았지만 기존 제품 코드를 제거하지 않았으므로 전체 코드 감축을 달성한 변경은 아니다.
- 변경은 이 디렉터리에만 한정했다. 루트 Cargo·다른 크레이트·원본·동결자료·실제 DB/홈·계정/시세/설정·8734/8735 포트·설치/배포는 변경하지 않았다. `pattern-publish/Cargo.lock`은 `pattern-api`의 기존 의존 변경을 반영하려고 오프라인에서 한 번 갱신했고, `chart-market-universe` 경로 의존을 추가했다.
