# chart-pattern-async

`scripts/pattern_async.py`(269행)의 유한 비동기 패턴 작업함을 옮긴 독립 Rust 크레이트다.
루트 `Cargo.toml`을 수정하지 않고 자체 `[workspace]`를 쓴다.

## 범위

- `AsyncPatterns`: 작업자 스레드 하나, FIFO 대기열 16, 작업 상한 64, 완료 항목 TTL 300초,
  지문 중복 합치기, `busy`/`closed` 거절, 종료 시 대기 항목 표시.
- 제출 시점 고정: 기능 게이트, 공유 저장소 참조, 수평선 설정의 깊은 복사본.
- `attach` 자리 표시자: `computing`/`ready`/`error`/`unsupported`/`shared-cache-disabled`.
- 원본과 같은 정렬 JSON SHA-256 지문.
- `GET /api/pattern-jobs`: 같은 출처, `parse_qs(keep_blank_values=True)`, 200/400/404/405,
  `Content-Type`/`Content-Length`/`Cache-Control` 순서, CORS 없음.
- 시험·문서는 한국어다.

계산·게시는 `chart-pattern-publish`를 주입해 재사용하고, 구조 근거 v2는 아직 제품
계산기가 없으므로 `EvidenceFn`으로만 연결한다. 네트워크·공급처·개인 설정·운영 DB를
스스로 열지 않는다.

## 빌드와 시험

```sh
cd rust/pattern-async
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo fmt -- --check
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo clippy --offline --all-targets -- -D warnings
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo test --offline
```

원본 두 번 기록은 `verification/data/`에 있고, 재생은 다음 명령이다.

```sh
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo test --offline --test original_parity
```

기록을 다시 만들려면 프로젝트 루트의 가상환경 Python으로 실행한다.

```sh
cd rust/pattern-async
PYTHONDONTWRITEBYTECODE=1 ../../.venv/bin/python verification/record.py --out verification/data/run-a.jsonl
PYTHONDONTWRITEBYTECODE=1 ../../.venv/bin/python verification/record.py --out verification/data/run-b.jsonl
cmp verification/data/run-a.jsonl verification/data/run-b.jsonl
```

두 실행은 103건, SHA-256
`c750378fac6697be2a8cd731ffda6640941e3ee418557031d3d691a642febbdc`로 같다.

## 연결

```rust
use chart_pattern_async::{AsyncPatterns, PatternJobsApi, PatternServices, ServiceStack};

let services: Arc<dyn PatternServices> =
    Arc::new(ServiceStack::new(policy, store.clone(), publisher, evidence));
let jobs = Arc::new(AsyncPatterns::new(services));
let api = PatternJobsApi::new(jobs);
// OfflineServer::with_service(Arc::new(api))
```

자세한 계약과 알려진 차이는 [API.md](API.md), 검증 절차와 줄 수는
[VERIFICATION.md](VERIFICATION.md)에 있다.
