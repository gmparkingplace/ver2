# 동의형 섹터 자동 갱신 감시

독립 `[workspace]`의 순수 Rust 라이브러리 `chart-sector-watch`다. 원본 상태기계와 HTTP 설정·상태 처리기를 옮겼으며 앱·설치본·기존 crate는 변경하지 않았다. 제품 코드에서 Python·공급처·설정·DB·포트에 접근하지 않는다.

## 공개 API

- `SectorWatch::new(Arc<dyn Callbacks>)`: 저장 상태를 읽는 경계만 호출한다. 기본값은 동의 없음·`off`다.
- `start()`: 동의가 있을 때만 소유권을 확보하고 실행기에 깨우기/시작을 요청한다. 중복 시작을 허용한다.
- `configure(&Value, launch) -> Result<Value, WatchError>`: 정확한 불리언만 허용한다. 변경 시 저장·이전 세대 취소·검증 집합 초기화 순서를 유지한다.
- `status() -> Value`: 전체 공개 상태를 돌려준다. 수집을 시작하지 않는다.
- `step() -> Result<(), WatchError>`: 한 번의 감시 반복이다. 재진입은 무시하며 수집 중에는 상태 잠금을 풀어 끄기·종료 요청을 허용한다.
- `run_iteration() -> Option<Value>`: 원본 `_run`의 오류 포착과 다음 대기값이다. 정수 60과 실수 대기값의 원본 표기를 구별한다. 실제 스레드·대기는 상위 실행기가 맡는다.
- `close()`, `finish_shutdown()`: 세대 취소·깨우기·소유권 반환 경계다. 수집 중이라면 상위 실행기가 작업 종료 뒤 `finish_shutdown()`을 호출한다.
- `persisted()`, `reset()`, `validate()`, `decode_state()`: 원본 저장 상태와 32KiB·중복 키·슬롯 타입·예산 검사다.
- `SourceError`, `is_rate_limited()`, `retry_until()`: 예외 이름·429 속성과 공급처 재시도 힌트를 보존한다. 힌트는 상대 초·절대 시각·HTTP 날짜이며 최댓값을 쓴다.
- `Target`, `Evidence`, `stamp()`, `epoch()`: 주입 경계 자료형과 시각 표기다.
- `calendar_target()`: 기존 `chart-market-calendar`의 확정 기준일·64거래일을 재사용한다.
- `policy_gate()`: 기존 `chart-service-policy::Policy::sector_watch_gate`를 재사용한다.
- `watch_symbols(&Catalog)`: 이미 읽은 기존 `chart-sector-catalog`에서 최대 13종목·IWM 선두·중복 없음 경계를 검사한다. 경로 자동 탐색은 없다.
- `WatchRoutes { watch: Option<Arc<SectorWatch>> }`: 기존 `ServiceRoutes` 구현이다. `handle_request()`는 `(상태, 전체 JSON)`을 반환하고 `response()`는 `Dashboard` 응답을 제공한다. `body_limit()`은 설정 경로에서 64다.

## 주입 규약

`Callbacks`는 시계·난수·카탈로그·게이트·달력·저장 자료 조회·증거 판정·수집·영속 상태·배타 소유권·취소·깨우기를 분리한다.

- `read`: 상태가 없으면 `reset()`, 손상 시 `WatchError`를 반환한다.
- `own`: 프로세스 배타 잠금을 얻은 뒤 최신 저장 상태를 다시 읽는다. `RuntimeError`는 다른 서버 소유, `ValueError`는 소유권 확보 뒤 읽기 실패다.
- `save`: 호출자가 명시한 저장소에 원자적으로 기록한다. 제품에 파일 저장소 구현은 포함하지 않는다.
- `load/evidence`: 기존 캐시 조회와 기존 섹터 탐색의 저장 프레임 판정을 연결한다. 확정 증거가 없는 새 자료로 이전 정상 스냅숏을 교체해서는 안 된다.
- `collect`: 원본의 `cache_ok`·`reserve`·세대 `owner`를 받는다. **원천 직전에만** `reserve()`를 호출하고, 실패하면 공급처를 호출하지 않는다. 캐시 적중·요청 합치기·대기열 거절은 시도 예산을 쓰지 않는다.
- `cancel`: 해당 세대가 소유한 대기 작업만 취소한다. 기존 `chart-market-cache`/대기열을 연결할 때 `background=true`, `priority=3`, 강제 조회, `cache_ok`, 소유자 대응표를 유지한다. 새 수집기나 자동 캐시/DB 생성은 없다.
- `wake(launch)`: 상태 잠금 밖에서 호출한다. `true`이면 기존 작업자를 깨우거나 없을 때 시작한다. 실제 감시 스레드 구현은 이번 범위에 포함하지 않는다.
- 콜백은 패닉 대신 `WatchError`/`SourceError`로 실패를 돌려줘야 한다. `save`, `cancel`, `release`는 상태 잠금 안에서 호출되므로 상태기계로 재진입하지 않는다. `collect`는 잠금 밖에서 실행되어 재진입할 수 있다.

## 유지한 경계

- ETF 최대 13개, 종목당 기준일별 최대 2회, 합계 최대 26회다. 새로운 기준일에서 슬롯 예산만 초기화하며 공급처 제한과 마지막 시도 시각은 유지한다.
- 원천 시도 간격은 최소 6초다. `N-1`에서는 기다리고 정확히 `N`에서는 허용한다.
- 첫 시도를 모든 종목에 먼저 배분한 뒤 재시도한다. 오류 지연은 `30 * 2**max(0, tries-1) + jitter*3`이며 대기열 오류는 6초다.
- 공급처 제한은 `providerUntil > now`일 때만 차단한다. 정확한 만료 시각에는 진행한다. 끄기·켜기·재시작·일자 변경으로 제한을 지우지 않는다.
- `is_rate_limited` 자체에는 윈도 카운터가 없다. 기존 `sector-explorer::BudgetedEngine`의 30회/60초 윈도는 별도 기존 구현이므로 변경하거나 중복 구현하지 않았다.
- 상위 섹터 탐색 기능이 꺼져도 감시 설정·상태 경로는 남는다. 감시 내부 게이트는 `explorer-disabled`, 탐색 v2 경로 자체의 404는 기존 상위 라우터 소관이다.

## 검증

원본 독립 2회 기록과 Rust 기록이 **파일 전체 바이트 동일**이다. 37개 상태 시나리오의 411개 관찰, HTTP 28건, 레이트리밋 함수 26건, 저장 상태 32건이다. 합계 497개 대조점이며 허용오차·필드 제외는 없다. 상세 치환 목록과 지문은 [VERIFICATION.md](./VERIFICATION.md)에 있다.

```sh
export CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target
python3 -B rust/sector-watch/verification/oracle.py
cargo run --offline --locked --manifest-path rust/sector-watch/Cargo.toml --example replay
python3 -B rust/sector-watch/verification/compare.py
cargo test --offline --locked --manifest-path rust/sector-watch/Cargo.toml
cargo fmt --manifest-path rust/sector-watch/Cargo.toml --package chart-sector-watch -- --check
cargo clippy --offline --locked --manifest-path rust/sector-watch/Cargo.toml --all-targets --no-deps -- -D warnings
```

## 미검증·미연결

실제 감시 스레드·벽시계 대기·이벤트 깨우기·2초 합류 시간 제한·프로세스 배타 잠금·원자적 파일 저장·시장 캐시 대기열 취소의 실제 연결·공급처·장중 운영·성능·앱 연결은 검증하지 않았다. 이 crate는 상태기계와 연결 가능한 경계를 제공하며 사용자의 앱 동작을 전환하지 않는다. Rust/원본 모든 가능한 잘못된 날짜·HTTP 헤더의 파서 동등성도 주장하지 않는다. `rust-anything gate`는 메타파일 부재로 종료 코드 2이며 통과가 아니다.
