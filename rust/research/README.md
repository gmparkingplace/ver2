# 연구 조회의 순수 Rust 이식

`chart-research`는 `/api/research`의 저장된 근거·재무 지표·시장/상대/가치·가격대·분석 이력을 같은 프로세스에서 계산한다. Python 실행, AI 호출, 자료 수집, 네트워크, 환경변수/사용자 기본 경로 탐색을 하지 않는다. 명시한 SQLite 파일을 읽기 전용으로 열고 메모리 복제에서 조회하며 파일이 없으면 만들지 않는다. 원본 생성자의 누락 테이블 생성 효과는 메모리 복제 안에서만 적용한다.

## 공개 접점

```rust
pub fn normalize_ticker(code: &str) -> String;
pub fn query(path: &Path, code: &str, as_of: &str, served_at: &str, today: &str)
    -> Result<Reply, Error>;
pub fn summary(db: &ResearchStore, ticker: &str, as_of: &str, today: &str)
    -> Result<serde_json::Value, Error>;
pub fn envelope(payload: &serde_json::Value, ticker: Option<&str>) -> serde_json::Value;
pub fn parse(text: &str) -> Result<serde_json::Value, Error>;
pub fn dumps(value: &serde_json::Value) -> Result<String, Error>;
```

- `Reply { status: u16, payload: Value }`, `Reply::body() -> Result<Vec<u8>>`.
- `Error { class: &'static str, message: String }`: 원본 예외 이름과 문구를 분리한다.
- `ResearchStore::open(&Path)`, `snapshot`, `document`, `excerpts`, `latest_run`, `runs`, `result`, `close`.
- `Clock: Send + Sync { fn now(&self) -> String; fn today(&self) -> String; }`.
- `ResearchRoutes::new(PathBuf, Arc<dyn Clock>)`: `chart_offline_server::ServiceRoutes` 구현.
- `ResearchRoutes::response_checked(&Request, path: &str, query: &str) -> Result<Option<ServiceReply>>`: 원본의 열기 예외 전파를 보존하는 앱 연결용 경계.

앱 연결은 별도 담당 범위다. 이 crate는 독립 `[workspace]`와 자체 잠금 파일을 쓰며 상위 작업공간·앱을 수정하지 않는다.

## 오류 경계

원본 대시보드의 `ResearchStore` 생성은 `try` 밖이다. 손상 DB, 권한 거절, 미지원 스키마는 원본처럼 `Err`다. `Handler.api`가 summary 예외를 먼저 잡으므로 잘못된 ticker·부분 행은 대부분 HTTP 400 오류 객체가 된다. 안쪽 예외가 `available:false`로 무조건 포장된다고 해석하면 원본과 다르다. 저장소 없음은 HTTP 200의 `reason:no-store`, 알 수 없는 정상 ticker는 `reason:no-evidence`다.

일반 `ServiceRoutes::response`에는 오류 반환 형식이 없어서 열기 실패 시 빈 HTTP 500을 제공한다. 이것은 원본의 연결 중단을 완전히 재현한 것이 아니다. 정확한 오류 처리가 필요한 앱은 `response_checked`를 호출해 전송 계층에서 처리해야 한다.

원본 JSON은 `NaN`·`Infinity`도 출력한다. 표준 JSON이 아니므로 `parse`와 `dumps`를 짝으로 쓴다. 메모리에서는 내부 전용 객체 표현을 쓰며 `Reply::body`는 원본 숫자 토큰으로 되돌린다. 일반 `serde_json::to_string`으로 직렬화하면 이 계약을 보존하지 않는다.

## 실행

```sh
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo test --offline --locked --manifest-path rust/research/Cargo.toml
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo fmt --manifest-path rust/research/Cargo.toml -- --check
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo clippy --offline --locked --manifest-path rust/research/Cargo.toml --all-targets --no-deps -- -D warnings
```

검증 기록과 미검증 범위는 [VERIFICATION.md](<VERIFICATION.md>)에 둔다. 기존 조사 문서는 변경하지 않았다.
