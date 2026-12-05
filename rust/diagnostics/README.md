# 요청 지표와 보조 진단의 순수 Rust 경계

이 crate는 요청 지표, 구간 측정, 라이브 검증 보고서, 관련 종목과 진단 응답을 조립한다. 제품 코드에서 Python·JavaScript·외부 공급처를 실행하지 않는다. 독립 `[workspace]`로 구성해 상위 Cargo와 앱을 바꾸지 않는다.

## 공개 API

| API | 계약 |
|---|---|
| `Clock` | `monotonic() -> f64`, `utc_now() -> String` 주입. UTC 문자열은 원본의 초 단위 `+00:00` 표기를 호출자가 제공한다. |
| `RequestMetrics::{new,start,finish,snapshot}` | 연산별 호출·진행·실패·캐시 적중·상태·총지연·마지막 완료 정보를 삽입 순서로 보존한다. 시작하지 않은 연산 완료는 `KeyError` 문자열 오류다. |
| `RequestMetrics::latency_buckets` | 원본과 분리한 확장 지연 계수. `[0,10)`, `[10,50)`, `[50,100)`, `[100,500)`, `[500,1000)`, `[1000,∞)` ms. 정확한 경계는 뒤 버킷에 들어간다. |
| `PerfProbe::{new,record,snapshot,reset,span}` | 최대 64개 키, 정렬된 출력, 건수·누적·최대·최근·실패·평균. `record`의 정수/실수 자료형을 `serde_json::Value`로 보존한다. |
| `Span::finish(failed)` | 생성 시 측정을 시작하고 명시적 종료 시 성공·실패를 기록한다. 원본 예외 전파를 삼키지 않는다. |
| `related(code)` | `chart-market-universe`의 정규화·이름·코인/주식 목록을 그대로 재사용한다. 빈 코드·미지 코드도 원본대로 맨 앞에 남는다. |
| `diagnostics(api,toss,perf,enabled,cache)` | `api`, `toss`, `perf`, `scope`, `collection` 순서. `chart-market-cache::diagnostics`를 직접 호출한다. 설정 탐색·캐시 인스턴스 생성은 하지 않는다. |
| `DiagnosticRoutes` | `ServiceRoutes::response`에 붙일 수 있는 GET `/api/diagnostics`, `/api/related` 처리기. 주입 인스턴스만 사용하며 `servedAt`을 마지막에 붙인다. |
| `LiveCheck::run`, `LiveCheckIo` | 명령 결과·Pine 원문·CSV에 해당하는 행을 주입받아 원본의 표준출력·보고서·종료코드·실패 목록을 조립한다. 실제 명령·CSV 읽기·파일 저장은 하지 않는다. |
| `CheckOutput`, `IndicatorRow`, `LiveCheckResult` | 주입 자료와 결과. 날짜·종가 표기는 호출자 경계가 원본 CSV 표시 계약대로 제공한다. 빈 최신봉은 원본 `IndexError`와 부분 표준출력을 보존한다. |

## 원본에 없는 것과 의도적으로 분리한 것

- 원본 `request_metrics.py`에는 **지연 버킷이 없다**. 따라서 `snapshot()` 및 `/api/diagnostics`에는 새 필드를 넣지 않았고, 요구된 버킷은 `latency_buckets()`로만 제공한다. 원본 대조에 버킷 기대값을 만들어 넣지 않았다.
- 원본 `live_check.py`는 HTTP 실시간 상태점검기가 아니다. 기존 검증 명령 7개, Pine 확인표 4개, 저장 CSV 마지막 5봉의 보고서 생성기다. 그 동작을 이식했으며 임의의 실시간 건강 상태를 만들지 않는다.
- `DiagnosticRoutes`는 응답 **조립** 경계다. 전송 후 연결 끊김에 따른 499 계수 갱신은 `ServiceRoutes`에 완료 통지가 없어 미연결이다. 실제 앱 전송 계층에서 `RequestMetrics::finish`를 호출하는 통합 작업이 별도로 필요하다.
- 오류가 포함된 구간은 `Span::finish(true)`를 명시해야 한다. 암묵적 소멸 시 실패 판정이나 Python 예외를 흉내 내지 않는다.

## 검증

원본을 독립 프로세스에서 두 번 실행한 **135사례 전부**를 허용오차 0, 필드 제외 0으로 대조한다. 숫자 값뿐 아니라 `0`/`0.0`, 키 순서, 유니코드, 공백, 전체 문자열 바이트를 비교한다. 세부 사례·치환 목록·지문은 `VERIFICATION.md`와 `verification/SHA256SUMS`에 있다.

```sh
PYTHONDONTWRITEBYTECODE=1 .venv/bin/python -B rust/diagnostics/verification/oracle.py rust/diagnostics/verification/original-1.jsonl
PYTHONDONTWRITEBYTECODE=1 .venv/bin/python -B rust/diagnostics/verification/oracle.py rust/diagnostics/verification/original-2.jsonl
cmp rust/diagnostics/verification/original-1.jsonl rust/diagnostics/verification/original-2.jsonl
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo test --offline --locked --manifest-path rust/diagnostics/Cargo.toml
cargo fmt --manifest-path rust/diagnostics/Cargo.toml -- --check
CARGO_TARGET_DIR=/tmp/chart-rust-whole-scope-x8pnmmua/target cargo clippy --offline --locked --manifest-path rust/diagnostics/Cargo.toml --all-targets -- -D warnings
```

실제 감시 스레드·공급처·장중·성능·앱 연결·운영 DB는 **미검증**이다. 설치·배포·커밋을 하지 않았다. `rust-anything gate`는 메타파일이 없어 종료코드 2이며 통과로 주장하지 않는다.
