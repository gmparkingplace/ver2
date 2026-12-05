# SQLite 시장 저장소 단위

`chart-market-store`는 명시적으로 전달받은 경로만 연다. 운영 경로·홈·설정·로그·네트워크를 탐색하지 않으며 제품 코드에서 Python 소스를 읽거나 Python을 실행하지 않는다. 원본 호출은 시험 전용 대조기에만 있다.

## 공개 접점

```rust
pub fn read_snapshot(
    path: &std::path::Path,
    provider: &str,
    symbol: &str,
    timeframe: &str,
) -> Result<Option<serde_json::Value>, StoreError>;
```

- `snapshot_key(provider, symbol, timeframe)`는 `provider|symbol|timeframe|adjusted|19d78485acc29f2f`다. `CALCULATION_VERSION`은 원본에서 검증한 기존 키를 고정한 값이다. 계산 계약을 바꿀 때 버전 결정을 명시적으로 해야 한다.
- `read_snapshot`은 없는 파일·디렉터리에 `None`, 기존 v2에 정확히 일치하는 키만 반환한다. v0·v1·미지원 버전은 오류이고 생성·이관하지 않는다. 손상된 DB·저장 JSON도 오류다.
- `MarketStore::open`은 v0·v1·v2를 지원하고 나머지는 `market-cache-schema-unsupported; backup required`로 거부한다. v1은 SQLite 백업 API로 WAL까지 보존한 백업을 먼저 완료한 뒤 v2로 이관한다. 기존 `.schema1.bak`가 있으면 덮어쓰지 않고 다른 `.schema1.*.bak`를 원자적으로 예약한다. 백업 이름의 시각 표기는 Python과 다르며 내용·버전·기존 파일 보존이 계약이다.
- `get`, `put`: 전체 발행의 단일 트랜잭션과 키마다 최신 개정 10개를 유지한다. 이미 있는 개정의 재저장도 가장 최근 개정이 된다.
- `transaction`은 잠금 안에서 `rusqlite::Transaction`을 전달한다. 읽기·조정·게시를 같은 트랜잭션으로 묶으려면 공개 `pattern_publish(tx, ...)`를 호출한다. 해당 콜백 안에서 같은 `MarketStore` 메서드를 다시 호출하면 잠금을 재취득하려 하므로 호출하지 않는다.
- `MarketStore::pattern_publish`는 사건·불변 스냅샷·최종 결과를 함께 발행한다. 중복 사건은 기존 사건을 `pairs`와 `result.events`에 되돌려 보존된 근거를 가리킨다. Python의 공유 객체 참조를 Rust에서는 명시적 갱신으로 대신한다. 별도 복제한 임의의 중첩 필드는 자동 갱신하지 않는다.
- `pattern_events`, `pattern_recent`, `pattern_event`, `pattern_snapshot`, `pattern_result`, `pattern_latest_date`는 원본 SQL의 순서·커서·주기·규칙·기간 필터를 따른다. 최근 목록의 시작 시각은 원본처럼 `COALESCE`이므로 0과 null을 같은 값으로 바꾸지 않는다.
- `pattern_window_start`는 날짜 문자열 또는 정수 UTC 초에서 달력 3개월을 빼고 월말을 보정한다. 정상 `YYYY-MM-DD`와 `YYYYMMDD`, 음수 UTC 초, 윤년을 지원한다.
- `publication_stamp`는 연결별 식별자·`total_changes`·`data_version`이다. 내부 쓰기와 외부 커밋을 모두 감지한다. 롤백 시에도 SQLite의 `total_changes`가 증가할 수 있으며 원본과 같은 보수적 무효화다.
- `SnapshotReader::snapshot_stamp`는 같은 읽기 연결의 `data_version`과 파일 식별자를 유지한다. 파일 없음·제거·교체도 구별하며 DB를 만들거나 이관하지 않는다. 유닉스에서는 장치·아이노드를 사용한다.
- `revision`은 정렬한 JSON 키, ASCII 이스케이프, Python 실수 지수 표기와 SHA-256을 사용한다. 한국어·보충 문자·제어 문자·유한 실수 4,094개를 원본에 대조했다.

## 검산

```sh
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo test --offline --manifest-path rust/market-store/Cargo.toml -- --nocapture
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo clippy --offline --manifest-path rust/market-store/Cargo.toml --all-targets -- -D warnings
rustfmt --check --edition 2021 rust/market-store/src/lib.rs rust/market-store/tests/contract.rs
```

2026-12-03 결과: 저장소 시험 6개 통과, 경고 오류 처리 검사 통과. 모두 새 임시 폴더의 합성 DB다. 연산 54개를 원본의 독립 합성 DB 두 개와 Rust DB에 각각 적용해 반환 JSON·5개 테이블의 내용·JSON TEXT 원문 바이트·개정 순서를 대조했다. 실패 5종에는 SQLite 정수 범위를 넘은 키가 기존 값을 손상시키지 않는지도 포함했다. 원본 소스 세 개의 전후 바이트가 같고, Python이 작성한 DB를 Rust가 읽은 뒤 원본 DB 바이트가 같았다. Rust DB를 Python이 읽고, 재시작 뒤 사건과 저장 봉도 복원했다. 트리거·중복 스냅샷 실패, WAL 외부 커밋, 파일 교체, 기존 백업 보존과 v1 WAL 백업의 데이터·버전도 확인했다.

## 미지원·미검증 경계

- `epoch`, `epoch_micros`, `seconds_from_micros`를 캐시와 저장 패턴 조회가 공유한다. 시간대 누락과 형식 오류를 구별한다. [시각 원본](tests/source-times.json)의 ISO 주차일·간략 표기·자정 24시·소수 UTC 편차 등 981개와 달력 창 39개, [추가 306개](tests/clock-rounding.json)의 부동소수 비트를 대조했다. 검산한 범위가 Python의 모든 예외 문자열이나 모든 시각 문자열을 뜻하지 않는다.
- 수집·메모리 캐시·스케줄러·서비스·패턴 계산과 이력 조정 정책은 이 단위 밖이다. JSON 안의 큰 정수는 보존하고 SQLite 정수 바인딩만 64비트 범위를 요구한다. 단독 서로게이트·비유한 실수는 검증하지 않았다.
- 테이블에 보관하는 JSON은 [공통 본문 직렬화](../json-compat/src/lib.rs)로 순서·기본 공백·UTF-8을 보존한다. DB 두 개를 각각 생성할 때 파일 전체 바이트 일치는 요구하지 않는다.
- 오류 분류와 주요 스키마 오류 코드는 유지하지만 Python 예외 종류·모든 오류 문자열의 바이트 일치는 주장하지 않는다.
- 파일 교체 감지는 유닉스에서 검산했다. 다른 플랫폼의 대체 파일 식별자는 생성 시각이며 아직 검산하지 않았다. 실제 운영 DB·설정·로그·외부 저장소·네트워크는 열지 않았다.
- `rust-anything gate rust/market-store`는 자동 생성 명세인 `rust-anything.json`이 없어 종료 코드 2다. Python 연결을 생성하지 않는 독립 crate이므로 자동 관문 통과로 보고하지 않는다. 수동 원본 대조와 Cargo 검증만 통과했다. 별도 성능 측정은 하지 않았다.
